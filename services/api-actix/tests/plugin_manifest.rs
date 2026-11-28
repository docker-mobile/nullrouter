//! `GET /api/v1/provider-plugin-manifest` — the OmniRoute provider plugin
//! manifest.
//!
//! One test binary per route family: manifest shape, ETag stability,
//! conditional `If-None-Match` handling, advertisement headers, and the
//! OPTIONS route.

#![allow(
    clippy::future_not_send,
    reason = "actix test services drive !Send futures"
)]

use actix_web::{
    App,
    body::to_bytes,
    http::{Method, StatusCode, header},
    test, web,
};
use serde_json::Value;

use nullrouter_api::{AppConfig, RuntimeClient, StateClient, TunnelManager, configure};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// A closed loopback port: the manifest is compile-time data, so these tests
/// need no state service.
const UNREACHABLE_STATE_ADDR: &str = "127.0.0.1:1";

const MANIFEST_PATH: &str = "/api/v1/provider-plugin-manifest";

/// The capability vocabulary the contract allows, verbatim.
const KNOWN_CAPABILITY_TAGS: [&str; 6] = [
    "apikey",
    "custom-executor",
    "oauth",
    "passthrough-models",
    "responses",
    "sidecar-candidate",
];

const fn app_config() -> AppConfig {
    AppConfig::new("0.5.20")
}

/// One manifest reply: status plus the headers a sidecar consumes.
struct Reply {
    status: StatusCode,
    content_type: Option<String>,
    etag: Option<String>,
    cache_control: Option<String>,
    manifest_url: Option<String>,
    body: String,
}

async fn get_manifest(if_none_match: Option<&str>) -> TestResult<Reply> {
    let request_builder = test::TestRequest::get().uri(MANIFEST_PATH);
    let request_builder = match if_none_match {
        Some(etag) => request_builder.insert_header((header::IF_NONE_MATCH, etag)),
        None => request_builder,
    };
    let app = test::init_service(
        App::new()
            .app_data(web::Data::new(app_config()))
            .app_data(web::Data::new(StateClient::new(UNREACHABLE_STATE_ADDR)))
            .app_data(web::Data::new(RuntimeClient::new(UNREACHABLE_STATE_ADDR)))
            .app_data(web::Data::new(TunnelManager::new()))
            .configure(configure),
    )
    .await;
    let response = test::call_service(&app, request_builder.to_request()).await;

    let status = response.status();
    let header_value = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    let content_type = header_value(header::CONTENT_TYPE.as_str());
    let etag = header_value(header::ETAG.as_str());
    let cache_control = header_value(header::CACHE_CONTROL.as_str());
    let manifest_url = header_value("x-omniroute-provider-manifest-url");
    let body_bytes = to_bytes(response.into_body()).await?.to_vec();
    let body = String::from_utf8(body_bytes)?;
    Ok(Reply {
        status,
        content_type,
        etag,
        cache_control,
        manifest_url,
        body,
    })
}

fn field<'a>(json: &'a Value, name: &str) -> TestResult<&'a Value> {
    json.get(name)
        .ok_or_else(|| test_error(format!("missing field {name}")))
}

fn nested_field<'a>(json: &'a Value, first: &str, second: &str) -> TestResult<&'a Value> {
    field(field(json, first)?, second)
}

fn string_list<'a>(value: &'a Value, label: &str) -> TestResult<Vec<&'a str>> {
    let items = value
        .as_array()
        .ok_or_else(|| test_error(format!("{label} must be an array")))?;
    items
        .iter()
        .map(|item| {
            item.as_str()
                .ok_or_else(|| test_error(format!("{label} must hold strings")))
        })
        .collect()
}

fn test_error(message: String) -> Box<dyn std::error::Error> {
    message.into()
}

fn find_provider<'a>(manifest: &'a Value, id: &str) -> TestResult<&'a Value> {
    let providers = field(manifest, "providers")?
        .as_array()
        .ok_or_else(|| test_error(String::from("providers must be an array")))?;
    providers
        .iter()
        .find(|provider| provider.get("id").and_then(Value::as_str) == Some(id))
        .ok_or_else(|| test_error(format!("{id} missing from the manifest")))
}

fn validate_entry(provider: &Value) -> TestResult {
    for name in [
        "id",
        "displayName",
        "auth",
        "endpoints",
        "models",
        "capabilities",
        "sidecar",
    ] {
        field(provider, name)?;
    }

    let capabilities = string_list(field(provider, "capabilities")?, "capabilities")?;
    for tag in &capabilities {
        assert!(
            KNOWN_CAPABILITY_TAGS.contains(tag),
            "unknown capability tag {tag}"
        );
    }

    let eligible = nested_field(provider, "sidecar", "eligible")?
        .as_bool()
        .ok_or_else(|| test_error(String::from("sidecar.eligible must be a boolean")))?;
    let reasons = string_list(
        nested_field(provider, "sidecar", "reasons")?,
        "sidecar.reasons",
    )?;
    assert_eq!(
        eligible,
        capabilities.contains(&"sidecar-candidate"),
        "{}: sidecar-candidate must mirror sidecar.eligible",
        field(provider, "id")?
    );
    if eligible {
        assert!(
            reasons.is_empty(),
            "an eligible provider carries no reasons: {reasons:?}"
        );
    }
    Ok(())
}

#[actix_rt::test]
async fn manifest_serves_the_contract_shape() -> TestResult {
    // Given: the manifest built from the compile-time registry.
    let reply = get_manifest(None).await?;

    // When: it is fetched unconditionally.
    //
    // Then: JSON with the contract skeleton and populated providers.
    assert_eq!(reply.status, StatusCode::OK);
    assert!(
        reply
            .content_type
            .as_deref()
            .is_some_and(|value| value.starts_with("application/json")),
        "content type {:?} must be application/json",
        reply.content_type
    );
    let manifest = serde_json::from_str::<Value>(&reply.body)?;
    assert_eq!(field(&manifest, "schemaVersion")?, &Value::from(1));
    assert!(
        field(&manifest, "generatedAt")?
            .as_str()
            .is_some_and(|stamp| stamp.ends_with('Z') && stamp.len() == 20),
        "generatedAt must be an RFC 3339 UTC stamp"
    );
    assert!(
        field(&manifest, "generatedFrom")?
            .as_str()
            .is_some_and(|from| !from.is_empty()),
        "generatedFrom must name the data source"
    );

    let providers = field(&manifest, "providers")?
        .as_array()
        .ok_or_else(|| test_error(String::from("providers must be an array")))?;
    assert!(
        !providers.is_empty(),
        "the compile-time registry must populate the manifest"
    );
    for provider in providers {
        validate_entry(provider)?;
    }
    Ok(())
}

#[actix_rt::test]
async fn etag_is_a_quoted_digest_stable_across_calls() -> TestResult {
    // Given: two consecutive fetches of the same compile-time data.
    let first = get_manifest(None).await?;
    let second = get_manifest(None).await?;

    // When: both replies carry a strong ETag.
    //
    // Then: it is a quoted 16-hex-digit digest and identical on both calls.
    assert_eq!(second.status, StatusCode::OK);
    let etag = first
        .etag
        .clone()
        .ok_or_else(|| test_error(String::from("missing ETag")))?;
    assert_eq!(first.etag, second.etag, "ETag must be stable");
    assert!(
        etag.starts_with('"') && etag.ends_with('"'),
        "a strong ETag is quoted: {etag}"
    );
    assert_eq!(etag.len(), 18, "quoted 64-bit hex digest: {etag}");
    Ok(())
}

#[actix_rt::test]
async fn if_none_match_with_the_exact_etag_answers_304() -> TestResult {
    // Given: the manifest's ETag from an initial fetch.
    let first = get_manifest(None).await?;
    let etag = first
        .etag
        .clone()
        .ok_or_else(|| test_error(String::from("missing ETag")))?;

    // When: revalidating with that exact ETag.
    //
    // Then: 304 with no body and the ETag restated.
    let revalidated = get_manifest(Some(&etag)).await?;
    assert_eq!(revalidated.status, StatusCode::NOT_MODIFIED);
    assert!(revalidated.body.is_empty(), "a 304 carries no body");
    assert_eq!(revalidated.etag.as_deref(), Some(etag.as_str()));

    // And: a validator that does not match re-serves the body.
    let different = get_manifest(Some("\"not-the-current-digest\"")).await?;
    assert_eq!(different.status, StatusCode::OK);
    assert!(!different.body.is_empty());
    Ok(())
}

#[actix_rt::test]
async fn headers_publish_caching_and_self_location() -> TestResult {
    // Given: an unconditional fetch.
    let reply = get_manifest(None).await?;

    // When: reading the contract's caching and advertisement headers.
    //
    // Then: the contract Cache-Control, and the manifest URL header pointing
    // at this very endpoint.
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.cache_control.as_deref(), Some("public, max-age=60"));
    let url = reply
        .manifest_url
        .ok_or_else(|| test_error(String::from("missing manifest url header")))?;
    assert!(url.starts_with("http://"), "absolute URL: {url}");
    assert!(url.ends_with(MANIFEST_PATH), "points at itself: {url}");
    Ok(())
}

#[actix_rt::test]
async fn openai_entry_is_a_sidecar_candidate() -> TestResult {
    // Given: the manifest from the compile-time registry.
    let reply = get_manifest(None).await?;
    let manifest = serde_json::from_str::<Value>(&reply.body)?;

    // When: reading the openai entry — the contract's phase-1 import target.
    //
    // Then: API-key auth on the default executor with a static endpoint, hence
    // an eligible sidecar candidate.
    let openai = find_provider(&manifest, "openai")?;
    assert_eq!(field(openai, "displayName")?, &Value::from("OpenAI"));
    assert_eq!(field(openai, "format")?, &Value::from("openai"));
    assert_eq!(field(openai, "executor")?, &Value::from("default"));
    assert_eq!(
        nested_field(openai, "auth", "type")?,
        &Value::from("apikey")
    );
    assert_eq!(
        nested_field(openai, "sidecar", "eligible")?,
        &Value::Bool(true)
    );
    let capabilities = string_list(field(openai, "capabilities")?, "capabilities")?;
    assert!(capabilities.contains(&"apikey"));
    assert!(capabilities.contains(&"sidecar-candidate"));
    assert!(
        !field(openai, "models")?
            .as_array()
            .ok_or_else(|| test_error(String::from("models must be an array")))?
            .is_empty(),
        "openai's static model table travels with the entry"
    );
    Ok(())
}

#[actix_rt::test]
async fn free_tier_hints_surface_where_the_registry_states_them() -> TestResult {
    // Given: providers that publish a free-tier-filtered catalogue
    // (`openrouter-free`, `opencode-free`, `mimo-free`).
    let reply = get_manifest(None).await?;
    let manifest = serde_json::from_str::<Value>(&reply.body)?;
    let providers = field(&manifest, "providers")?
        .as_array()
        .ok_or_else(|| test_error(String::from("providers must be an array")))?;

    // When: scanning every entry.
    //
    // Then: at least one carries a freeTierHint, and every hint names a
    // free-tier filter.
    let mut hints = 0;
    for provider in providers {
        if let Some(hint) = provider.get("freeTierHint").and_then(Value::as_str) {
            assert!(
                hint.contains("free"),
                "a free-tier hint names the filter: {hint}"
            );
            hints += 1;
        }
    }
    assert!(
        hints > 0,
        "the registry's free-tier catalogues must surface"
    );
    Ok(())
}

#[actix_rt::test]
async fn options_answers_no_content() -> TestResult {
    // Given: the manifest resource registered in the route table.
    let app = test::init_service(
        App::new()
            .app_data(web::Data::new(app_config()))
            .app_data(web::Data::new(StateClient::new(UNREACHABLE_STATE_ADDR)))
            .app_data(web::Data::new(RuntimeClient::new(UNREACHABLE_STATE_ADDR)))
            .app_data(web::Data::new(TunnelManager::new()))
            .configure(configure),
    )
    .await;
    let response = test::call_service(
        &app,
        test::TestRequest::default()
            .method(Method::OPTIONS)
            .uri(MANIFEST_PATH)
            .to_request(),
    )
    .await;

    // When: preflighting it.
    //
    // Then: the same 204 every resource answers.
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    Ok(())
}
