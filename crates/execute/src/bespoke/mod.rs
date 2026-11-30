//! Per-provider request shaping that the generic executor cannot express.
//!
//! Most providers differ only in their URL, auth descriptor, and wire format, all
//! of which the registry describes. A few need something the registry has no field
//! for — an envelope around the body, a per-request header, a URL whose path
//! depends on whether the request streams. Upstream expresses those as executor
//! subclasses (`open-sse/executors/*.js`); here they are three small hooks applied
//! by [`crate::Executor::execute`], so the shared retry, fallback, and streaming
//! machinery stays in one place.

use std::fmt::Write as _;
use std::time::Duration;

use nullrouter_providers::{Format, registry, target_format};
use serde_json::{Value, json};

use crate::credentials::Credentials;

pub(crate) mod antigravity;
pub(crate) mod codex;
pub mod cursor;
pub(crate) mod deepai;
pub(crate) mod grok_web;
pub(crate) mod kiro;
pub(crate) mod mlai;
pub(crate) mod perplexity_web;
pub(crate) mod session;

/// The `x-session-id` header `CommandCode` expects on every request.
const SESSION_HEADER: &str = "x-session-id";

/// The bytes a provider sends instead of a serialised JSON body.
///
/// Returns `None` for every provider whose wire format is JSON, which is all of them but one. Cursor's API
/// is Connect-RPC carrying protobuf, so its request cannot be expressed as a `Value` at all — hence a
/// separate hook rather than another arm of [`envelope`].
pub(crate) fn binary_body(
    provider: &str,
    body: &Value,
    _credentials: &Credentials,
) -> Option<Vec<u8>> {
    if target_format(provider) != Format::Cursor {
        return None;
    }
    let message_count = body
        .get("messages")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let ids = cursor::request::Ids::generate(message_count, now_millis());
    Some(cursor::body(body, &ids))
}

/// Whether this provider's *response* is a binary protocol rather than SSE or NDJSON.
///
/// Cursor is binary in both directions; Kiro sends a JSON body and receives CRC-framed
/// `vnd.amazon.eventstream`, so it is binary only here.
pub fn is_binary_protocol(provider: &str) -> bool {
    matches!(target_format(provider), Format::Cursor | Format::Kiro)
}

/// Milliseconds since the Unix epoch.
fn now_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis())
}

/// Wrap a request body in the envelope its provider requires.
///
/// Returns `None` when the body goes out as-is, which is the common case.
pub(crate) fn envelope(provider: &str, body: &Value, credentials: &Credentials) -> Option<Value> {
    // The service keys thread capacity and prompt caching off `prompt_cache_key` in the
    // body, and silently truncates any single message past ~60k tokens. The desktop
    // app's proxy writes the key from `X-Session-Affinity`; this router talks to the
    // service directly, so `body_with_affinity` writes it and splits oversized turns.
    if provider == "deepai-code" {
        return deepai::body_with_affinity(body);
    }
    // grok.com takes a payload of its own rather than a chat-completions body, so it replaces the
    // body outright instead of wrapping it.
    if target_format(provider) == Format::MlAi {
        let model = body
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let route = mlai::Route::for_model(model);
        // The model gateway is an ordinary OpenAI endpoint: its body is the client's body, and only
        // its credential is special.
        if route == mlai::Route::Chat {
            return None;
        }
        return Some(mlai::body(route, body));
    }
    if target_format(provider) == Format::GrokWeb {
        let messages = body
            .get("messages")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let model = body
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mapping = grok_web::model_for(model);
        return Some(grok_web::payload(
            &mapping,
            &grok_web::flatten_messages(messages),
        ));
    }
    // Perplexity takes a query document in one string field plus a params block, so its body is also
    // replaced rather than wrapped. The conversation is split, the thread cache consulted for a
    // server-side follow-up, and the whole thing encoded.
    if target_format(provider) == Format::PerplexityWeb {
        let messages = body
            .get("messages")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let model = body
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let (mode, preference) =
            perplexity_web::resolve_model(model, perplexity_web::wants_thinking(body));
        let conversation = perplexity_web::parse_messages(messages);
        let follow_up = perplexity_web::session_lookup(&conversation.history);
        let query =
            perplexity_web::build_query(&conversation, follow_up.as_deref(), body.get("tools"));
        return Some(perplexity_web::payload(
            &query,
            &mode,
            &preference,
            follow_up.as_deref(),
        ));
    }
    // Codex resolves to `OpenAiResponses` — the registry routes it correctly and the generic executor
    // can already reach it. What it cannot do is meet the backend's body requirements, which are strict
    // enough that an unshaped request is refused rather than merely uncached. Keyed off the provider id
    // rather than the format, because every other `openai-responses` provider must be left alone.
    if provider == "codex" {
        let session = session::resolve(
            "codex",
            body,
            credentials.setting("workspaceId"),
            &credentials.connection_id,
        );
        return Some(codex::shape_body(body, &session));
    }
    // Kiro's body is a CodeWhisperer `conversationState` document, which shares nothing with a
    // chat-completions body, so it replaces it outright. Its *response* is binary, but that is a separate
    // hook — this one is still JSON.
    if target_format(provider) == Format::Kiro {
        let ids = kiro::Ids::for_connection(&credentials.connection_id, now_millis());
        return Some(kiro::body(body, credentials, &ids));
    }
    // Antigravity is Cloud Code Assist reached as the Antigravity IDE reaches it: the same wrap plus an
    // IDE-shaped request id, per-turn content fixes, and a strict field blacklist. Its envelope is
    // rebuilt on every call rather than skipped when one is already present, because the fixes are
    // idempotent and a retry must not send a body the first attempt already had rejected.
    if target_format(provider) == Format::Antigravity {
        let session = session::resolve(
            "antigravity",
            body,
            credentials.setting("workspaceId"),
            &credentials.connection_id,
        );
        // The project id is per-connection: it appears in Google's own logs against this account, so a
        // fresh one per request would scatter one user's traffic across many project names.
        let project = credentials
            .setting("projectId")
            .map(str::to_owned)
            .or_else(|| {
                body.get("project")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| antigravity::project_id(&credentials.connection_id));
        return Some(antigravity::envelope(body, &session, &project));
    }
    if target_format(provider) != Format::GeminiCli {
        return None;
    }
    // Cloud Code Assist wraps the Gemini payload: `{ project, model, request }`.
    // A body already in that shape is left alone, so a retry does not double-wrap.
    if body.get("request").is_some() && body.get("model").is_some() {
        return None;
    }
    let model = body.get("model").cloned().unwrap_or(Value::Null);
    let project = credentials
        .setting("projectId")
        .map(|project| json!(project))
        .or_else(|| body.get("project").cloned())
        .unwrap_or(Value::Null);
    Some(json!({ "project": project, "model": model, "request": body }))
}

/// Remember a finished perplexity thread, so the next request continues it server-side.
///
/// Called once a stream is drained, because the thread id and the answer are both only known then.
/// Without this every request starts a new thread: perplexity would re-read the whole conversation from
/// the query document each time, which is slower and loses the context it was already holding.
///
/// The request body is re-parsed rather than threaded through the executor: `pipe_stream` does not carry
/// it, and parsing a body that was already parsed once is cheaper than widening that signature for one
/// provider.
pub fn remember_thread(provider: &str, request_body: &Value, backend_uuid: &str, answer: &str) {
    if target_format(provider) != Format::PerplexityWeb || backend_uuid.is_empty() {
        return;
    }
    let messages = request_body
        .get("messages")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let conversation = perplexity_web::parse_messages(messages);
    perplexity_web::session_store(
        &conversation.history,
        &conversation.current,
        answer,
        backend_uuid,
    );
}

/// Headers that replace the registry's auth for providers whose credential is not a header token.
///
/// Returns `None` for every provider whose auth a descriptor can express, which is nearly all of them.
/// A `Some` result causes the caller to strip `Authorization` and `x-api-key` first: a web endpoint
/// authenticated by cookie rejects a request that also carries a bearer token.
pub(crate) fn auth_override(
    provider: &str,
    credentials: &Credentials,
    model: &str,
) -> Option<Vec<(String, String)>> {
    match target_format(provider) {
        // ML.ai's desktop app authenticates with a short-lived device token obtained through its
        // PKCE loopback login, not with a static API key. Resolve it the same way the app does.
        //
        // The model gateway is the exception: it takes a run token, which the pipeline mints for the
        // attempt and stores in `api_key`. Falling back to the device token there would send a
        // credential the gateway can only reject, so the arm is strict.
        Format::MlAi => {
            if mlai::Route::for_model(model) == mlai::Route::Chat {
                let token = credentials
                    .api_key
                    .as_deref()
                    .filter(|token| !token.trim().is_empty())?;
                return Some(vec![(
                    "Authorization".to_owned(),
                    format!("Bearer {token}"),
                )]);
            }
            let token = mlai::token(credentials)?;
            Some(vec![(
                "Authorization".to_owned(),
                format!("Bearer {token}"),
            )])
        }
        // grok.com authenticates with the `sso` cookie from a signed-in browser session. The user
        // pastes it as an API key because that is the field a panel offers, but it is a cookie on the
        // wire.
        Format::GrokWeb => {
            let token = credentials
                .api_key
                .as_deref()
                .or(credentials.access_token.as_deref())?;
            Some(vec![("Cookie".to_owned(), grok_web::cookie_header(token))])
        }
        // Perplexity accepts either shape. The access token is preferred, as upstream does: it is what
        // the site's own API layer expects, and the cookie is the fallback for a user who could only
        // copy that out of a browser. Note this is the opposite preference to grok's, where the panel's
        // "API key" field is the cookie.
        Format::PerplexityWeb => {
            if let Some(token) = credentials
                .access_token
                .as_deref()
                .filter(|token| !token.trim().is_empty())
            {
                return Some(vec![(
                    "Authorization".to_owned(),
                    format!("Bearer {token}"),
                )]);
            }
            let cookie = credentials
                .api_key
                .as_deref()
                .filter(|cookie| !cookie.trim().is_empty())?;
            Some(vec![(
                "Cookie".to_owned(),
                perplexity_web::cookie_header(cookie),
            )])
        }
        _other => None,
    }
}

/// Extra headers a provider needs that depend on its credentials.
///
/// Separate from [`extra_headers`] because that hook has no access to credentials, and separate from
/// [`auth_override`] because these do not replace the auth header. Codex is the only user: its account
/// binding and session id both come from the connection.
pub(crate) fn credential_headers(
    provider: &str,
    credentials: &Credentials,
) -> Vec<(String, String)> {
    // Kiro's auth headers depend on how the credential was obtained: an API key needs `TokenType: API_KEY`
    // or CodeWhisperer reads it as an OIDC token and refuses it. The URL matters too, so the target header
    // is added at the dispatch site where the chosen endpoint is known.
    if target_format(provider) == Format::Kiro {
        return kiro::request_headers(credentials, "", &session_id());
    }
    // Cursor's whole header set is derived from the credential: the bearer token, a device id, and a
    // checksum over both. `auth_override` cannot serve because these do not replace the auth header — the
    // bearer is one of them.
    if target_format(provider) == Format::Cursor {
        return cursor::request_headers(credentials, &cursor::Nonces::generate(), now_millis());
    }
    if provider != "codex" {
        return Vec::new();
    }
    // The session id is resolved from the connection alone here. A client-supplied one in the body
    // reaches `prompt_cache_key` through `envelope`; this header only has to be stable per connection,
    // and Codex reads the cache key from the body rather than from the header.
    let session = session::for_connection("codex", &credentials.connection_id);
    codex::headers(&session, codex::account_id(credentials).as_deref())
}

/// Headers derived from the request body, applied after [`extra_headers`].
///
/// Most providers need nothing here. DeepAI Code pins each conversation with
/// `X-Session-Affinity` (the app's proxy turns it into `prompt_cache_key` upstream);
/// without it every OpenCode session shares the process-wide instance id and the
/// service merges their contexts. The value has to come from the body because that is
/// where the conversation identity lives — the generic header hooks never see it.
pub(crate) fn body_headers(provider: &str, body: &Value) -> Vec<(String, String)> {
    if provider == "deepai-code" {
        return deepai::session_affinity(body)
            .map(|affinity| vec![("X-Session-Affinity".to_owned(), affinity)])
            .unwrap_or_default();
    }
    Vec::new()
}

/// Headers this provider needs beyond the registry's own.
///
/// Applied after `build_headers`, so these win: a provider that needs a specific
/// `User-Agent` is not served by the generic one.
pub(crate) fn extra_headers(provider: &str, model: &str, stream: bool) -> Vec<(String, String)> {
    // DeepAI Code is OpenAI-shaped, so the registry routes it as `openai`; only its identity
    // headers are bespoke. Keyed off the provider id rather than a format for exactly that
    // reason — a new format would also oblige the translator to learn it for no gain.
    if provider == "deepai-code" {
        return deepai::headers(stream);
    }
    match target_format(provider) {
        Format::GeminiCli => {
            let transport = registry::transport(provider);
            let cli_version = transport
                .and_then(|transport| transport.cli_version.as_deref())
                .unwrap_or("0.0.0");
            let api_client = transport
                .and_then(|transport| transport.api_client.as_deref())
                .unwrap_or_default();
            let mut headers = vec![
                // Cloud Code Assist keys quota off the CLI's own user agent, so the
                // generic reqwest one is not interchangeable.
                (
                    "User-Agent".to_owned(),
                    format!("GeminiCLI/{cli_version} (model: {model})"),
                ),
                (
                    "Accept".to_owned(),
                    if stream {
                        "text/event-stream".to_owned()
                    } else {
                        "application/json".to_owned()
                    },
                ),
            ];
            if !api_client.is_empty() {
                headers.push(("X-Goog-Api-Client".to_owned(), api_client.to_owned()));
            }
            headers
        }
        // A correlation id per request. Upstream sends a fresh UUID on every call,
        // so one is minted rather than reused across a connection.
        Format::CommandCode => vec![(SESSION_HEADER.to_owned(), session_id())],
        // ML.ai identifies the calling surface and pins its protocol version on every quick route.
        // Its Accept header belongs to the route, not to the caller's stream preference.
        Format::MlAi => mlai::headers(mlai::Route::for_model(model)),
        // grok.com needs the browser headers its own front end sends. The credential is a session
        // cookie rather than a bearer token, so it is added by `auth_override` instead of here — this
        // hook has no access to credentials.
        Format::GrokWeb => grok_web::headers(None),
        // Perplexity's front-end headers. Its credential is applied by `auth_override`, which can be
        // either a bearer token or a session cookie.
        Format::PerplexityWeb => perplexity_web::headers(),
        // The IDE's own user agent. Unlike gemini-cli's, the model does not appear in it — Antigravity
        // sends a fixed IDE build string, and the registry supplies the version.
        Format::Antigravity => {
            let version = registry::transport(provider)
                .and_then(|transport| transport.cli_version.clone())
                .unwrap_or_else(|| "2.1.1".to_owned());
            vec![
                (
                    "User-Agent".to_owned(),
                    format!("antigravity/ide/{version} darwin/arm64"),
                ),
                (
                    "Accept".to_owned(),
                    if stream && !antigravity::is_image_model(model) {
                        "text/event-stream".to_owned()
                    } else {
                        "application/json".to_owned()
                    },
                ),
            ]
        }
        _ => Vec::new(),
    }
}

/// The suffix appended to a provider's base URL for this request.
///
/// Cloud Code Assist selects the method in the URL, and the streaming method needs
/// `alt=sse` or it answers with a single JSON blob.
///
/// The model is needed because Antigravity's image models cannot stream, so the method depends on it
/// rather than on the request's own `stream` flag alone.
pub(crate) fn url_suffix(provider: &str, model: &str, stream: bool) -> Option<&'static str> {
    match target_format(provider) {
        Format::GeminiCli => Some(if stream {
            ":streamGenerateContent?alt=sse"
        } else {
            ":generateContent"
        }),
        // Antigravity's method lives under `/v1internal`, so it carries its own leading path rather
        // than appending to a version the registry already declared.
        Format::Antigravity => Some(antigravity::url_suffix(model, stream)),
        // Cursor's endpoint is an RPC method named in the registry's `chatPath`. Returned as `None` here
        // because this hook hands back a `&'static str` and that value is owned; `chat_path` supplies it
        // at the dispatch site instead.
        _other => None,
    }
}

/// Reorder a provider's fallback endpoints for this connection.
///
/// Returns `None` when the registry's own order stands, which is every provider but one. Kiro exposes three
/// endpoints of one service that are not interchangeable: which accepts a credential depends on how that
/// credential was obtained, and one of them rejects a valid body with a *terminal* 400 — so trying it first
/// means the working endpoint is never reached.
pub(crate) fn ordered_urls(
    provider: &str,
    credentials: &Credentials,
    urls: &[&'static str],
) -> Option<Vec<String>> {
    if target_format(provider) != Format::Kiro {
        return None;
    }
    let owned: Vec<String> = urls.iter().map(|url| (*url).to_owned()).collect();
    kiro::ordered_urls(credentials, &owned)
}

/// Whether this status should advance to the next endpoint for this provider.
///
/// Beyond the shared 429 rule. Kiro's three endpoints are alternate auth surfaces rather than replicas, so a
/// 401/403/404 from one means the credential belongs to another — not that the request failed.
pub fn advances_on_status(provider: &str, status: u16) -> bool {
    target_format(provider) == Format::Kiro && kiro::is_endpoint_fallback_status(status)
}

/// Headers that depend on which endpoint was chosen, rather than only on the credential.
///
/// Applied at the dispatch site because `prepare` has not picked a URL yet. Kiro is the only user: its
/// `X-Amz-Target` names an RPC method that one of its three surfaces serves and the others do not.
pub(crate) fn url_headers(provider: &str, url: &str) -> Vec<(String, String)> {
    if target_format(provider) != Format::Kiro {
        return Vec::new();
    }
    kiro::url_headers(url)
}

/// The RPC path a provider's request posts to, replacing the base URL's own path.
///
/// Separate from [`url_suffix`] because it is owned rather than static: it comes from the registry.
pub(crate) fn chat_path(provider: &str, body: &Value) -> Option<String> {
    if target_format(provider) == Format::MlAi {
        // `prepare` passes the original request here, so an `mlai-*` model id is authoritative.
        // A shaped body has no such id (the envelope drops NullRouter's own route prefix), so
        // fall back to the route-defining fields: only complete carries `prefix`, only
        // commit-message carries `diff`.
        let model = body
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let route = model
            .starts_with("mlai-")
            .then(|| mlai::Route::for_model(model))
            .or_else(|| {
                if body.get("diff").is_some() {
                    Some(mlai::Route::CommitMessage)
                } else if body.get("prefix").is_some() {
                    Some(mlai::Route::Complete)
                } else {
                    None
                }
            })
            .unwrap_or_else(|| mlai::Route::for_model(model));
        return Some(route.path().to_owned());
    }
    if target_format(provider) != Format::Cursor {
        return None;
    }
    if cursor::prefers_agent_service(body) {
        return Some(cursor::agent::RUN_PATH.to_owned());
    }
    registry::transport(provider).and_then(|transport| transport.chat_path.clone())
}

/// A provider-specific request timeout, when the shared registry value is too coarse.
///
/// ML.ai's three quick routes have different upstream budgets (8s / 30s / 120s). The generated
/// registry can only carry one value, so the route's own budget is applied here instead of making
/// completions wait for the edit route's much longer timeout.
pub(crate) fn timeout(provider: &str, body: &Value) -> Option<Duration> {
    if target_format(provider) != Format::MlAi {
        return None;
    }
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default();
    Some(Duration::from_millis(
        mlai::Route::for_model(model).timeout_ms(),
    ))
}

/// A random v4 UUID.
///
/// A counter would be cheaper, but a session id that collides across processes
/// makes two users' requests indistinguishable in a provider's own logs, which is
/// exactly what the header exists to prevent.
fn session_id() -> String {
    let mut bytes = [0_u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        // No entropy source: fall back to a time-derived id rather than sending a
        // fixed one, which would make every request look like the same session.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        bytes = nanos.to_be_bytes();
    }
    // Version 4, variant 1, per RFC 4122.
    if let Some(byte) = bytes.get_mut(6) {
        *byte = (*byte & 0x0F) | 0x40;
    }
    if let Some(byte) = bytes.get_mut(8) {
        *byte = (*byte & 0x3F) | 0x80;
    }
    let hex = bytes
        .iter()
        .fold(String::with_capacity(32), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        });
    [
        hex.get(..8),
        hex.get(8..12),
        hex.get(12..16),
        hex.get(16..20),
        hex.get(20..32),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("-")
}

#[cfg(test)]
mod tests {
    use super::{
        auth_override, chat_path, envelope, extra_headers, session_id, timeout, url_suffix,
    };
    use crate::credentials::Credentials;
    use serde_json::json;

    fn with_project(project: &str) -> Credentials {
        let mut credentials = Credentials::default();
        credentials
            .provider_specific_data
            .insert("projectId".to_owned(), json!(project));
        credentials
    }

    #[test]
    fn gemini_cli_bodies_are_wrapped_in_the_cloud_code_envelope() {
        let body = json!({ "model": "gemini-2.5-pro", "contents": [] });
        let wrapped = envelope("gemini-cli", &body, &with_project("proj-1")).expect("wrapped");

        assert_eq!(wrapped.get("project"), Some(&json!("proj-1")));
        assert_eq!(wrapped.get("model"), Some(&json!("gemini-2.5-pro")));
        // The original payload becomes `request`, untouched.
        assert_eq!(wrapped.get("request"), Some(&body));
    }

    #[test]
    fn an_already_wrapped_body_is_not_wrapped_again() {
        // A retry must not produce `{ request: { request: … } }`.
        let wrapped = json!({ "project": "p", "model": "m", "request": { "contents": [] } });
        assert!(envelope("gemini-cli", &wrapped, &Credentials::default()).is_none());
    }

    #[test]
    fn a_project_falls_back_to_the_body_when_the_connection_names_none() {
        let body = json!({ "model": "m", "project": "from-body" });
        let wrapped = envelope("gemini-cli", &body, &Credentials::default()).expect("wrapped");
        assert_eq!(wrapped.get("project"), Some(&json!("from-body")));
    }

    #[test]
    fn other_providers_are_not_enveloped() {
        let body = json!({ "model": "gpt-5" });
        assert!(envelope("openai", &body, &Credentials::default()).is_none());
        assert!(envelope("anthropic", &body, &Credentials::default()).is_none());
        assert!(envelope("commandcode", &body, &Credentials::default()).is_none());
    }

    #[test]
    fn gemini_cli_sends_the_cli_user_agent_and_api_client() {
        let headers = extra_headers("gemini-cli", "gemini-2.5-pro", true);
        let agent = headers
            .iter()
            .find(|(name, _)| name == "User-Agent")
            .map(|(_, value)| value.clone())
            .expect("a user agent");
        // Quota is keyed off this, so the model has to appear in it.
        assert!(agent.starts_with("GeminiCLI/"), "got {agent}");
        assert!(agent.contains("gemini-2.5-pro"), "got {agent}");
        assert!(
            headers.iter().any(|(name, _)| name == "X-Goog-Api-Client"),
            "got {headers:?}"
        );
        // Streaming and non-streaming ask for different content types.
        assert!(
            headers
                .iter()
                .any(|(name, value)| name == "Accept" && value == "text/event-stream")
        );
        assert!(
            extra_headers("gemini-cli", "m", false)
                .iter()
                .any(|(name, value)| name == "Accept" && value == "application/json")
        );
    }

    #[test]
    fn commandcode_gets_a_fresh_session_id_per_request() {
        let first = extra_headers("commandcode", "cc", true);
        let second = extra_headers("commandcode", "cc", true);
        let read = |headers: &[(String, String)]| {
            headers
                .iter()
                .find(|(name, _)| name == "x-session-id")
                .map(|(_, value)| value.clone())
                .expect("a session id")
        };
        let (a, b) = (read(&first), read(&second));
        // A reused id makes two requests indistinguishable in the provider's logs.
        assert_ne!(a, b, "the session id must not be reused");
        // v4 UUID shape.
        assert_eq!(a.len(), 36, "got {a}");
        assert_eq!(a.split('-').count(), 5, "got {a}");
    }

    #[test]
    fn mlai_routes_the_shaped_body_to_the_right_quick_route() {
        let request = json!({
            "model": "mlai-edit",
            "messages": [{ "role": "user", "content": "change this" }]
        });
        let shaped = envelope("mlai", &request, &Credentials::default()).expect("shaped edit");
        assert_eq!(chat_path("mlai", &shaped).as_deref(), Some("/api/ide/edit"));

        let request = json!({
            "model": "mlai-complete",
            "messages": [{ "role": "user", "content": "finish this" }]
        });
        let shaped = envelope("mlai", &request, &Credentials::default()).expect("shaped complete");
        assert_eq!(
            chat_path("mlai", &shaped).as_deref(),
            Some("/api/ide/complete")
        );

        let request = json!({
            "model": "mlai-commit-message",
            "messages": [{ "role": "user", "content": "diff --git a/x b/x" }]
        });
        let shaped = envelope("mlai", &request, &Credentials::default()).expect("shaped commit");
        assert_eq!(
            chat_path("mlai", &shaped).as_deref(),
            Some("/api/ide/commit-message")
        );
    }

    #[test]
    fn mlai_route_controls_accept_and_timeout_not_the_client_stream_flag() {
        let accept = |model: &str, stream: bool| {
            extra_headers("mlai", model, stream)
                .into_iter()
                .find(|(name, _)| name == "Accept")
                .map(|(_, value)| value)
        };
        assert_eq!(
            accept("mlai-edit", false),
            Some("text/event-stream".to_owned())
        );
        assert_eq!(
            accept("mlai-complete", true),
            Some("application/json".to_owned())
        );
        assert_eq!(
            timeout("mlai", &json!({ "model": "mlai-complete" })),
            Some(std::time::Duration::from_millis(8_000))
        );
        assert_eq!(timeout("openai", &json!({ "model": "gpt-5" })), None);
    }

    #[test]
    fn mlai_gateway_models_keep_the_clients_body_and_take_the_run_token() {
        let request = json!({
            "model": "pixis",
            "messages": [{ "role": "user", "content": "hello" }]
        });
        // The gateway is an OpenAI endpoint: reshaping the body would send ML.ai a schema it does not
        // read, so the envelope hook must decline it.
        assert!(envelope("mlai", &request, &Credentials::default()).is_none());
        assert_eq!(
            chat_path("mlai", &request).as_deref(),
            Some("/api/model/v1/chat/completions")
        );
        assert_eq!(
            timeout("mlai", &request),
            Some(std::time::Duration::from_millis(280_000))
        );
        // Its `Accept` is the caller's, like any OpenAI provider.
        assert!(
            extra_headers("mlai", "pixis", true)
                .iter()
                .all(|(name, _)| name != "Accept")
        );

        let run_token = Credentials {
            api_key: Some("mlrun_fresh".to_owned()),
            ..Credentials::default()
        };
        assert_eq!(
            auth_override("mlai", &run_token, "pixis"),
            Some(vec![(
                "Authorization".to_owned(),
                "Bearer mlrun_fresh".to_owned()
            )])
        );
        // A gateway dispatch without a minted token must not fall back to the device token: the
        // gateway would reject it, and the request has to fail where the cause is clear.
        assert!(auth_override("mlai", &Credentials::default(), "pixis").is_none());
    }

    #[test]
    fn deepai_code_gets_its_identity_headers_not_the_generic_ones() {
        let headers = extra_headers("deepai-code", "glm-5.3-flash", true);
        let has = |name: &str| headers.iter().any(|(key, _)| key == name);
        assert!(has("X-DeepAI-Code-Theos"));
        assert!(has("X-DeepAI-Code-Instance"));
        assert!(has("User-Agent"));
        // A streaming call asks for SSE rather than inheriting the JSON default.
        assert!(
            headers
                .iter()
                .any(|(key, value)| key == "Accept" && value == "text/event-stream")
        );
        // A non-streaming call flips it back.
        assert!(
            extra_headers("deepai-code", "glm-5.3-flash", false)
                .iter()
                .any(|(key, value)| key == "Accept" && value == "application/json")
        );
    }

    #[test]
    fn deepai_code_is_plain_openai_otherwise() {
        // The endpoint is OpenAI-compatible: the body must pass through untouched.
        let body = json!({ "model": "glm-5.3-flash", "messages": [] });
        assert!(envelope("deepai-code", &body, &Credentials::default()).is_none());
        assert!(chat_path("deepai-code", &body).is_none());
        assert!(timeout("deepai-code", &body).is_none());
        assert!(auth_override("deepai-code", &Credentials::default(), "glm-5.3-flash").is_none());
    }

    #[test]
    fn providers_with_no_hook_get_no_extra_headers() {
        assert!(extra_headers("openai", "gpt-5", true).is_empty());
        assert!(extra_headers("anthropic", "claude-sonnet-4-5", false).is_empty());
    }

    #[test]
    fn gemini_cli_selects_its_method_in_the_url() {
        // Without `alt=sse` the streaming method answers with one JSON blob.
        assert_eq!(
            url_suffix("gemini-cli", "gemini-2.5-pro", true),
            Some(":streamGenerateContent?alt=sse")
        );
        assert_eq!(
            url_suffix("gemini-cli", "gemini-2.5-pro", false),
            Some(":generateContent")
        );
        assert_eq!(url_suffix("openai", "gpt-5", true), None);
    }

    #[test]
    fn session_ids_are_v4_shaped() {
        let id = session_id();
        let fields: Vec<&str> = id.split('-').collect();
        assert_eq!(
            fields.iter().map(|field| field.len()).collect::<Vec<_>>(),
            vec![8, 4, 4, 4, 12],
            "got {id}"
        );
        // Version nibble.
        assert!(
            fields.get(2).is_some_and(|field| field.starts_with('4')),
            "got {id}"
        );
        // Variant nibble.
        assert!(
            fields.get(3).is_some_and(|field| matches!(
                field.as_bytes().first(),
                Some(b'8' | b'9' | b'a' | b'b')
            )),
            "got {id}"
        );
        assert!(id.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
    }
}
