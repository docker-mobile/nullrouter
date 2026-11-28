//! OmniRoute-compatible provider plugin manifest.
//!
//! Serves `GET /api/v1/provider-plugin-manifest`, the JSON-safe provider plugin
//! contract of OmniRoute's `docs/reference/PROVIDER_PLUGIN_MANIFEST.md`
//! (`open-sse/config/providerPluginManifest.ts`). Sidecars such as Bifrost,
//! CLIProxyAPI, or a sibling router read this manifest and plug into this
//! deployment without importing executor code, OAuth defaults, or process
//! environment state. NullRouter is the adopter that contract names.
//!
//! The data is the compile-time provider registry (`crates/providers`), the
//! same stance `nullrouter-catalog` takes for its provider tables: generated
//! data served without a store, so a response cannot drift and the strong
//! `ETag` is stable for the life of the process. Nothing here reads
//! `nullrouter-state`: connections and credentials live there, and a manifest
//! that echoed any of them would leak credentials. Only public registry
//! metadata is emitted — URLs, header names, schemes; the contract's
//! intentional exclusions (OAuth secrets, request headers, dynamic URL
//! builders, executor functions, pool internals) are omitted by construction.
//!
//! Where the two registries differ, the eligibility mapping is:
//!
//! | Reference (TS registry)      | Here                                              |
//! |------------------------------|---------------------------------------------------|
//! | `executor != "default"`      | wire format outside `CORE_FORMATS` (bespoke protocol hooks) |
//! | `urlBuilder` / `poolConfig`  | n/a — registry URLs are static by construction     |
//! | OAuth-only session flows     | an `oauth` auth branch with no api-key alternative |
//! | custom auth hooks            | `Auth.hooks` (server-side header injection)        |
//!
//! One documented deviation from the TS registry: upstream vetoes candidacy
//! for any entry carrying `oauth`. Here top-level `oauth` is refresh-grant
//! plumbing attached to providers (claude, gemini, `openai`) that also serve
//! plain API keys, so it surfaces as the `oauth` capability tag and never
//! vetoes on its own; the veto applies only when OAuth is the sole auth path.
//! `sidecar.eligible` stays a conservative candidate signal either way, per
//! the contract.

use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use actix_web::{
    HttpRequest, HttpResponse,
    http::{
        Method, StatusCode,
        header::{self, HeaderName, HeaderValue},
    },
    web,
};
use nullrouter_providers::{Model, RegistryEntry, Transport, capabilities_for_model, entries};
use serde_json::{Value, json};

/// Path of the manifest endpoint, as the contract documents it.
const MANIFEST_PATH: &str = "/api/v1/provider-plugin-manifest";

/// Response header advertising this endpoint to sidecars.
const MANIFEST_URL_HEADER: &str = "x-omniroute-provider-manifest-url";

/// Contract caching posture: short public TTL plus the strong `ETag`.
const CACHE_POLICY: &str = "public, max-age=60";

/// Wire formats riding the shared chat pipeline (`crates/translate` +
/// `crates/execute`'s default transport). Anything else goes through bespoke
/// protocol hooks and is a custom executor in the contract's vocabulary.
const CORE_FORMATS: [&str; 4] = ["openai", "openai-responses", "claude", "gemini"];

/// Where the registry data comes from, echoed as `generatedFrom`.
const GENERATED_FROM: &str = "crates/providers/data/registry.json";

/// The body and its strong entity tag, built once: the manifest describes
/// compile-time registry data, so the digest is stable for the life of the
/// process and `If-None-Match` revalidation is exact.
struct CachedManifest {
    body: String,
    etag: String,
}

static MANIFEST: LazyLock<CachedManifest> = LazyLock::new(|| {
    let value = manifest_value();
    // Serializing a plain `Value` cannot fail; mirror the crate's one
    // precedent for the impossible case (`responses::serialize_sse_payload`)
    // rather than panicking over it.
    let body = serde_json::to_string(&value).unwrap_or_else(|_| String::from("{}"));
    CachedManifest {
        etag: etag_for(&body),
        body,
    }
});

/// FNV-1a 64: deterministic and dependency-free, which is all an ETag content
/// digest needs for a body this size.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Strong entity tag: the quoted content digest of the exact bytes served.
fn etag_for(body: &str) -> String {
    format!("\"{:016x}\"", fnv1a64(body.as_bytes()))
}

/// Current UTC instant as an RFC 3339 timestamp (`YYYY-MM-DDTHH:MM:SSZ`).
///
/// No calendar dependency ships in this service, so the civil-date conversion
/// is Howard Hinnant's `civil_from_days` algorithm inlined: arithmetic only,
/// no panicking path, and a clock behind the epoch degrades to the epoch
/// rather than underflowing.
fn rfc3339_now() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let (year, month, day) = civil_from_days((seconds / 86_400) as i64);
    let rest = seconds % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        (rest % 3_600) / 60,
        rest % 60
    )
}

/// Civil date from days since 1970-01-01 (`civil_from_days`).
const fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = (shifted - era * 146_097) as u64; // [0, 146_096]
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_pattern = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_pattern + 2) / 5 + 1) as u32;
    let month = if month_pattern < 10 {
        month_pattern + 3
    } else {
        month_pattern - 9
    };
    let year = if month <= 2 { year + 1 } else { year };
    (year, month as u32, day)
}

/// The whole manifest: contract skeleton over the compile-time registry,
/// providers sorted lexicographically so the body is deterministic.
fn manifest_value() -> Value {
    let mut providers: Vec<(String, Value)> = entries().iter().map(provider_entry).collect();
    providers.sort_by(|left, right| left.0.cmp(&right.0));
    json!({
        "schemaVersion": 1,
        "generatedAt": rfc3339_now(),
        "generatedFrom": GENERATED_FROM,
        "providers": providers
            .into_iter()
            .map(|(_, provider)| provider)
            .collect::<Vec<Value>>(),
    })
}

/// One provider entry in the contract's shape.
fn provider_entry(entry: &RegistryEntry) -> (String, Value) {
    let transport = primary_transport(entry);
    let format = transport.map(Transport::format_or_default);
    let descriptor = auth_descriptor(transport);
    let (eligible, reasons) = eligibility(entry, transport, format, descriptor);
    let capabilities = capability_tags(entry, transport, format, descriptor, eligible);

    let mut object = json!({
        "id": entry.id.as_str(),
        "displayName": display_name(entry),
        "auth": auth_object(transport, descriptor),
        "endpoints": endpoints_object(transport),
        "capabilities": capabilities,
        "passthroughModels": entry.models.is_empty(),
        "models": entry
            .models
            .iter()
            .map(|model| model_object(&entry.id, model))
            .collect::<Vec<Value>>(),
        "sidecar": {
            "eligible": eligible,
            "reasons": reasons,
        },
    });

    if let Some(alias) = &entry.alias {
        crate::responses::insert_key(&mut object, "alias", json!(alias.as_str()));
    }
    if let Some(format) = format {
        crate::responses::insert_key(&mut object, "format", json!(format));
        crate::responses::insert_key(&mut object, "executor", json!(executor_name(format)));
    }
    if let Some(timeout) = transport.and_then(|transport| transport.timeout_ms) {
        crate::responses::insert_key(&mut object, "timeoutMs", json!(timeout));
    }
    if let Some(hint) = free_tier_hint(entry) {
        crate::responses::insert_key(&mut object, "freeTierHint", json!(hint));
    }
    (entry.id.clone(), object)
}

/// The transport a sidecar should talk to: the primary, or the first declared
/// alternative for multi-endpoint providers.
fn primary_transport(entry: &RegistryEntry) -> Option<&Transport> {
    entry
        .transport
        .as_ref()
        .or_else(|| entry.transports.as_ref().and_then(|alts| alts.first()))
}

/// Coarse auth classification: `apikey` (explicit combined/api-key descriptor,
/// or no descriptor at all — the credential is then supplied per connection,
/// the registry's API-key default), `none`, or `oauth` (a descriptor naming
/// only an OAuth branch). `None` means no recognizable scheme; the caller
/// turns that into a sidecar reason.
fn auth_descriptor(transport: Option<&Transport>) -> Option<&'static str> {
    let transport = transport?;
    if transport.no_auth == Some(true) {
        return Some("none");
    }
    let auth = transport.auth.as_ref();
    if auth.is_some_and(|auth| auth.combined.is_some() || auth.api_key.is_some()) {
        return Some("apikey");
    }
    if auth.is_none() {
        return Some("apikey");
    }
    if auth.is_some_and(|auth| auth.oauth.is_some()) {
        return Some("oauth");
    }
    None
}

/// `true` when the entry carries OAuth plumbing at all (top-level refresh
/// grant or an `oauth` auth branch). Tags the entry; vetoes candidacy only in
/// the sole-auth-path case, see [`eligibility`].
fn has_oauth(entry: &RegistryEntry, transport: &Transport) -> bool {
    entry.oauth.is_some()
        || transport
            .auth
            .as_ref()
            .is_some_and(|auth| auth.oauth.is_some())
}

/// Sidecar eligibility and explicit reasons a provider should stay on the
/// full pipeline. `sidecar.eligible` is a conservative candidate signal, per
/// the contract: the first import target is api-key, static-endpoint
/// providers on the default executor.
fn eligibility(
    entry: &RegistryEntry,
    transport: Option<&Transport>,
    format: Option<&str>,
    descriptor: Option<&str>,
) -> (bool, Vec<String>) {
    let mut reasons: Vec<String> = Vec::new();

    if let Some(format) = format
        && !CORE_FORMATS.contains(&format)
    {
        reasons.push(format!("custom executor: {format}"));
    }

    let hooks: &[String] = transport
        .and_then(|transport| transport.auth.as_ref())
        .map_or(&[][..], |auth| auth.hooks.as_slice());
    if !hooks.is_empty() {
        reasons.push(format!("custom auth hooks: {}", hooks.join(", ")));
    }

    if transport.is_some() && descriptor.is_none() {
        // A transport whose auth descriptor names no recognizable scheme.
        reasons.push(String::from("auth requires sidecar handling"));
    }

    let has_endpoints = entry.transport.is_some()
        || entry
            .transports
            .as_ref()
            .is_some_and(|alternatives| !alternatives.is_empty());
    if !has_endpoints {
        reasons.push(String::from("no static upstream endpoint"));
    }

    if descriptor == Some("oauth") {
        reasons.push(String::from("oauth metadata"));
    }

    (reasons.is_empty(), reasons)
}

/// Capability tags in the contract's vocabulary, sorted like the reference.
fn capability_tags(
    entry: &RegistryEntry,
    transport: Option<&Transport>,
    format: Option<&str>,
    descriptor: Option<&str>,
    eligible: bool,
) -> Vec<Value> {
    let mut tags: Vec<&str> = Vec::new();
    if descriptor == Some("apikey") {
        tags.push("apikey");
    }
    if transport.is_some_and(|transport| has_oauth(entry, transport)) {
        tags.push("oauth");
    }
    if transport.is_some_and(|transport| transport.responses_url.is_some()) {
        tags.push("responses");
    }
    if entry.models.is_empty() {
        tags.push("passthrough-models");
    }
    if format.is_some_and(|format| !CORE_FORMATS.contains(&format)) {
        tags.push("custom-executor");
    }
    if eligible {
        tags.push("sidecar-candidate");
    }
    tags.sort_unstable();
    tags.into_iter().map(|tag| json!(tag)).collect()
}

/// Executor name in the contract's vocabulary: `default` when the wire format
/// rides the shared pipeline, the format name when it needs bespoke handling.
fn executor_name(format: &str) -> &str {
    if CORE_FORMATS.contains(&format) {
        "default"
    } else {
        format
    }
}

/// The registry's free-tier hint: the provider publishes a model catalogue
/// already filtered to its free tier (`openrouter-free`, `opencode-free`,
/// `mimo-free`).
fn free_tier_hint(entry: &RegistryEntry) -> Option<&str> {
    let filter = entry.models_fetcher.as_ref()?.filter.as_str();
    filter.contains("free").then_some(filter)
}

/// Dashboard-facing name, falling back to the id.
fn display_name(entry: &RegistryEntry) -> String {
    entry
        .display
        .as_ref()
        .and_then(|display| display.name.as_deref())
        .unwrap_or(&entry.id)
        .to_owned()
}

/// Auth descriptor: type, header name, and optional prefix. Header names and
/// schemes are public metadata; no credential value ever enters this object.
fn auth_object(transport: Option<&Transport>, descriptor: Option<&str>) -> Value {
    let mut object = json!({});
    if let Some(kind) = descriptor {
        crate::responses::insert_key(&mut object, "type", json!(kind));
    }
    let Some(transport) = transport else {
        return object;
    };
    let auth = transport.auth.as_ref();
    let header = auth.and_then(|auth| {
        auth.header
            .as_deref()
            .or(auth.api_key.as_ref().map(|spec| spec.header.as_str()))
            .or(auth.oauth.as_ref().map(|spec| spec.header.as_str()))
    });
    if let Some(header) = header {
        crate::responses::insert_key(&mut object, "header", json!(header));
    }
    let scheme = auth.and_then(|auth| {
        auth.scheme.as_deref().or(auth
            .api_key
            .as_ref()
            .and_then(|spec| spec.scheme.as_deref()))
    });
    if let Some(scheme) = scheme
        && scheme != "raw"
    {
        crate::responses::insert_key(&mut object, "prefix", json!(scheme));
    }
    object
}

/// Static endpoint metadata, compact: only the keys the registry states.
fn endpoints_object(transport: Option<&Transport>) -> Value {
    let mut endpoints = json!({});
    let Some(transport) = transport else {
        return endpoints;
    };
    if let Some(url) = &transport.base_url {
        crate::responses::insert_key(&mut endpoints, "baseUrl", json!(url.as_str()));
    }
    if let Some(urls) = &transport.base_urls {
        crate::responses::insert_key(&mut endpoints, "baseUrls", json!(urls));
    }
    if let Some(url) = &transport.responses_url {
        crate::responses::insert_key(&mut endpoints, "responsesBaseUrl", json!(url.as_str()));
    }
    if let Some(path) = &transport.chat_path {
        crate::responses::insert_key(&mut endpoints, "chatPath", json!(path.as_str()));
    }
    if let Some(url) = &transport.models_url {
        crate::responses::insert_key(&mut endpoints, "modelsUrl", json!(url.as_str()));
    }
    endpoints
}

/// One model row: registry-stated fields plus the resolved capability flags
/// (`crates/providers::capabilities_for_model`, the resolved form of
/// upstream's capability cascade).
fn model_object(provider: &str, model: &Model) -> Value {
    let capabilities = capabilities_for_model(provider, &model.id);
    let mut object = json!({
        "id": model.id.as_str(),
        "name": model.name.as_str(),
        "toolCalling": capabilities.tools,
        "supportsReasoning": capabilities.reasoning,
        "supportsVision": capabilities.vision,
    });
    if let Some(context) = model.context_length {
        crate::responses::insert_key(&mut object, "contextLength", json!(context));
    }
    if let Some(output) = model.max_output_tokens {
        crate::responses::insert_key(&mut object, "maxOutputTokens", json!(output));
    }
    if let Some(target) = &model.target_format {
        crate::responses::insert_key(&mut object, "targetFormat", json!(target.as_str()));
    }
    object
}

/// Attach the caching headers and the self-location header to either reply.
fn decorate(mut response: HttpResponse, request: &HttpRequest) -> HttpResponse {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(CACHE_POLICY),
    );
    if let Ok(tag) = HeaderValue::from_str(&MANIFEST.etag) {
        response.headers_mut().insert(header::ETAG, tag);
    }
    let info = request.connection_info();
    let location = format!("{}://{}{}", info.scheme(), info.host(), request.path());
    if let (Ok(name), Ok(value)) = (
        HeaderName::try_from(MANIFEST_URL_HEADER),
        HeaderValue::from_str(&location),
    ) {
        response.headers_mut().insert(name, value);
    }
    response
}

/// `If-None-Match` matching: comma-separated validators, `*` matches any
/// current representation, and a weakness marker is tolerated on the echo
/// (a strong etag still satisfies a weak-looking revalidation).
fn if_none_match_hits(header_value: &str, etag: &str) -> bool {
    header_value.split(',').any(|candidate| {
        let candidate = candidate.trim();
        candidate == "*"
            || candidate == etag
            || candidate
                .strip_prefix("W/")
                .is_some_and(|weak| weak == etag)
    })
}

pub(super) async fn manifest(request: HttpRequest) -> HttpResponse {
    let cached = &*MANIFEST;
    let not_modified = request
        .headers()
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|candidates| if_none_match_hits(candidates, &cached.etag));

    let response = if not_modified {
        crate::responses::empty(StatusCode::NOT_MODIFIED)
    } else {
        crate::responses::passthrough(StatusCode::OK, "application/json", cached.body.clone())
    };
    decorate(response, &request)
}

pub(super) fn configure(config: &mut web::ServiceConfig) {
    config.service(
        web::resource(MANIFEST_PATH)
            .route(web::get().to(manifest))
            .route(web::method(Method::OPTIONS).to(crate::handlers::no_content)),
    );
}
