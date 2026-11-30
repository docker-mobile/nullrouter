use actix_web::{
    HttpResponse,
    dev::PeerAddr,
    http::{StatusCode, header},
    web,
};
use nullrouter_contracts::{
    ApiKeyGateRequest, ApiKeyGateResponse, INTERNAL_API_KEY_GATE_PATH,
    INTERNAL_API_KEY_VALIDATE_PATH, SecretString, ValidateApiKeyRequest,
};
use serde::{Deserialize, Serialize};

use crate::{StateStore, StoreError, responses};

pub(crate) fn configure(config: &mut web::ServiceConfig) {
    config
        .service(
            web::resource("/api/keys")
                .route(web::get().to(list_keys))
                .route(web::post().to(create_key))
                .route(web::method(actix_web::http::Method::OPTIONS).to(options)),
        )
        .service(
            web::resource("/api/keys/{id}")
                .route(web::get().to(get_key))
                .route(web::put().to(update_key))
                .route(web::delete().to(delete_key))
                .route(web::method(actix_web::http::Method::OPTIONS).to(options)),
        )
        .service(
            web::resource(INTERNAL_API_KEY_VALIDATE_PATH)
                .route(web::post().to(validate_key))
                .route(web::route().to(method_not_allowed)),
        )
        .service(
            web::resource(INTERNAL_API_KEY_GATE_PATH)
                .route(web::post().to(gate))
                .route(web::route().to(method_not_allowed)),
        );
}

#[derive(Debug, Serialize)]
struct KeysResponse<T> {
    keys: T,
}

#[derive(Debug, Serialize)]
struct KeyResponse<T> {
    key: T,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateKeyRequest {
    name: Option<String>,
    allowed_models: Option<Vec<String>>,
    allowed_combos: Option<Vec<String>>,
    #[serde(default)]
    quota_tpm: Option<u64>,
    #[serde(default)]
    quota_rpm: Option<u64>,
    #[serde(default)]
    quota_monthly_usd: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateKeyRequest {
    is_active: Option<bool>,
    allowed_models: Option<Vec<String>>,
    allowed_combos: Option<Vec<String>>,
    #[serde(default)]
    quota_tpm: Option<u64>,
    #[serde(default)]
    quota_rpm: Option<u64>,
    #[serde(default)]
    quota_monthly_usd: Option<f64>,
}

async fn options() -> HttpResponse {
    responses::no_content()
}

async fn list_keys(store: web::Data<StateStore>) -> HttpResponse {
    public_store_json(
        StatusCode::OK,
        store.list_keys().map(|keys| KeysResponse { keys }),
    )
}

async fn create_key(store: web::Data<StateStore>, body: web::Bytes) -> HttpResponse {
    let request = match parse_public_json::<CreateKeyRequest>(&body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    let Some(name) = request
        .name
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
    else {
        return public_error(StatusCode::BAD_REQUEST, "Name is required");
    };
    let monthly_usd = match normalize_monthly_usd(request.quota_monthly_usd) {
        Ok(monthly_usd) => monthly_usd,
        Err(message) => return public_error(StatusCode::BAD_REQUEST, message),
    };
    public_store_json(
        StatusCode::CREATED,
        store.create_key(
            name,
            request
                .allowed_models
                .map_or_else(Vec::new, normalize_entries),
            request
                .allowed_combos
                .map_or_else(Vec::new, normalize_entries),
            super::model::KeyQuotaCaps {
                tpm: request.quota_tpm,
                rpm: request.quota_rpm,
                monthly_usd,
            },
        ),
    )
}

async fn get_key(store: web::Data<StateStore>, path: web::Path<String>) -> HttpResponse {
    match store.get_key(&path) {
        Ok(Some(key)) => responses::json(StatusCode::OK, &KeyResponse { key }),
        Ok(None) => public_error(StatusCode::NOT_FOUND, "Key not found"),
        Err(_) => public_error(StatusCode::INTERNAL_SERVER_ERROR, "State service error"),
    }
}

async fn update_key(
    store: web::Data<StateStore>,
    path: web::Path<String>,
    body: web::Bytes,
) -> HttpResponse {
    let request = match parse_public_json::<UpdateKeyRequest>(&body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    let monthly_usd = match normalize_monthly_usd(request.quota_monthly_usd) {
        Ok(monthly_usd) => monthly_usd,
        Err(message) => return public_error(StatusCode::BAD_REQUEST, message),
    };
    match store.update_key(
        &path,
        request.is_active,
        request.allowed_models.map(normalize_entries),
        request.allowed_combos.map(normalize_entries),
        super::model::KeyQuotaCaps {
            tpm: request.quota_tpm,
            rpm: request.quota_rpm,
            monthly_usd,
        },
    ) {
        Ok(Some(key)) => responses::json(StatusCode::OK, &KeyResponse { key }),
        Ok(None) => public_error(StatusCode::NOT_FOUND, "Key not found"),
        Err(_) => public_error(StatusCode::INTERNAL_SERVER_ERROR, "State service error"),
    }
}

async fn delete_key(store: web::Data<StateStore>, path: web::Path<String>) -> HttpResponse {
    match store.delete_key(&path) {
        Ok(true) => responses::json(
            StatusCode::OK,
            &serde_json::json!({ "message": "Key deleted successfully" }),
        ),
        Ok(false) => public_error(StatusCode::NOT_FOUND, "Key not found"),
        Err(_) => public_error(StatusCode::INTERNAL_SERVER_ERROR, "State service error"),
    }
}

async fn validate_key(
    peer_addr: Option<PeerAddr>,
    content_type: Option<web::Header<header::ContentType>>,
    store: web::Data<StateStore>,
    body: web::Bytes,
) -> HttpResponse {
    if !is_loopback(peer_addr) {
        return internal_error(
            StatusCode::FORBIDDEN,
            "Internal route requires loopback peer",
        );
    }
    if !is_json(content_type.as_ref()) {
        return internal_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Content-Type must be application/json",
        );
    }
    let Ok(request) = serde_json::from_slice::<ValidateApiKeyRequest>(&body) else {
        return internal_error(StatusCode::BAD_REQUEST, "Invalid JSON body");
    };
    store
        .validate_managed_key(request.api_key.expose_secret())
        .map_or_else(
            |_| internal_error(StatusCode::INTERNAL_SERVER_ERROR, "State service error"),
            |response| internal_json(StatusCode::OK, &response),
        )
}

/// Read the live gate setting and validate the presented key under one snapshot lock.
async fn gate(
    peer_addr: Option<PeerAddr>,
    content_type: Option<web::Header<header::ContentType>>,
    store: web::Data<StateStore>,
    body: web::Bytes,
) -> HttpResponse {
    if !is_loopback(peer_addr) {
        return internal_error(
            StatusCode::FORBIDDEN,
            "Internal route requires loopback peer",
        );
    }
    if !is_json(content_type.as_ref()) {
        return internal_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Content-Type must be application/json",
        );
    }
    let Ok(request) = serde_json::from_slice::<ApiKeyGateRequest>(&body) else {
        return internal_error(StatusCode::BAD_REQUEST, "Invalid JSON body");
    };
    let result = store.with_snapshot(|snapshot| {
        evaluate_gate(
            snapshot,
            request.api_key.as_ref(),
            crate::store::now_millis(),
        )
    });
    result.map_or_else(
        |_| internal_error(StatusCode::INTERNAL_SERVER_ERROR, "State service error"),
        |response| internal_json(StatusCode::OK, &response),
    )
}

/// One key's admission decision plus its quota projection, from a single state
/// snapshot.
///
/// Extracted from the handler so the quota side is unit-testable without actix.
/// The loop still visits every key after a match instead of breaking early —
/// the same timing-leak avoidance `validate_managed_key` documents.
fn evaluate_gate(
    snapshot: &crate::store::StateSnapshot,
    api_key: Option<&SecretString>,
    now_ms: u64,
) -> ApiKeyGateResponse {
    let candidate = api_key.map(|key| crate::api_keys::digest_secret(key.expose_secret()));
    let mut matched = None;
    if let Some(candidate) = candidate.as_ref() {
        for key in &snapshot.api_keys {
            if key.matches_digest(candidate) {
                matched = Some(key);
            }
        }
    }
    match matched {
        Some(key) => {
            let caps = key.quota_caps();
            let quota_usage = caps
                .any()
                .then(|| snapshot.usage.window_usage(&key.id, now_ms));
            ApiKeyGateResponse {
                require_api_key: snapshot.settings.require_api_key,
                valid: true,
                active: key.is_active,
                key_id: Some(key.id.clone()),
                allowed_models: key.allowed_models.clone(),
                allowed_combos: key.allowed_combos.clone(),
                quota_tpm: caps.tpm,
                quota_rpm: caps.rpm,
                quota_monthly_usd: caps.monthly_usd,
                quota_usage,
            }
        }
        None => ApiKeyGateResponse {
            require_api_key: snapshot.settings.require_api_key,
            valid: false,
            active: false,
            key_id: None,
            allowed_models: Vec::new(),
            allowed_combos: Vec::new(),
            quota_tpm: None,
            quota_rpm: None,
            quota_monthly_usd: None,
            quota_usage: None,
        },
    }
}

async fn method_not_allowed(peer_addr: Option<PeerAddr>) -> HttpResponse {
    if !is_loopback(peer_addr) {
        return internal_error(
            StatusCode::FORBIDDEN,
            "Internal route requires loopback peer",
        );
    }
    internal_error(StatusCode::METHOD_NOT_ALLOWED, "Method not allowed")
}

fn is_loopback(peer_addr: Option<PeerAddr>) -> bool {
    peer_addr.is_some_and(|PeerAddr(address)| address.ip().is_loopback())
}

fn is_json(content_type: Option<&web::Header<header::ContentType>>) -> bool {
    content_type
        .map(ToString::to_string)
        .as_deref()
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"))
}

/// Scope entries trimmed and blanks dropped; an all-blank list reads as unrestricted.
fn normalize_entries(entries: Vec<String>) -> Vec<String> {
    entries
        .into_iter()
        .map(|entry| entry.trim().to_owned())
        .filter(|entry| !entry.is_empty())
        .collect()
}

/// A monthly spend cap as sent: finite and non-negative.
///
/// A negative or non-finite cap would silently make the key unusable (always
/// over limit), so it is rejected at the boundary rather than stored.
fn normalize_monthly_usd(value: Option<f64>) -> Result<Option<f64>, &'static str> {
    match value {
        Some(monthly_usd) if monthly_usd.is_finite() && monthly_usd >= 0.0 => Ok(Some(monthly_usd)),
        Some(_) => Err("Invalid monthly quota"),
        None => Ok(None),
    }
}

fn parse_public_json<T>(body: &[u8]) -> Result<T, HttpResponse>
where
    T: for<'de> Deserialize<'de>,
{
    serde_json::from_slice(body)
        .map_err(|_| public_error(StatusCode::BAD_REQUEST, "Invalid JSON body"))
}

fn public_store_json<T>(status: StatusCode, result: Result<T, StoreError>) -> HttpResponse
where
    T: Serialize,
{
    result.map_or_else(
        |_| public_error(StatusCode::INTERNAL_SERVER_ERROR, "State service error"),
        |body| responses::json(status, &body),
    )
}

fn public_error(status: StatusCode, message: &'static str) -> HttpResponse {
    responses::json(status, &responses::error(message))
}

fn internal_json<T>(status: StatusCode, body: &T) -> HttpResponse
where
    T: Serialize,
{
    HttpResponse::build(status).json(body)
}

fn internal_error(status: StatusCode, message: &'static str) -> HttpResponse {
    internal_json(status, &responses::error(message))
}

#[cfg(test)]
mod tests {
    use super::evaluate_gate;
    use crate::api_keys::model::{ApiKeyRecord, KeyQuotaCaps};
    use crate::store::StateSnapshot;
    use crate::usage::{UsageInput, UsageLog};
    use nullrouter_contracts::SecretString;

    const SECRET: &str = "nr_nullrouter_state_test_secret";

    fn keyed_record(caps: KeyQuotaCaps) -> ApiKeyRecord {
        ApiKeyRecord::new(
            "key_1".to_owned(),
            "shared".to_owned(),
            "2026-01-01T00:00:00Z".to_owned(),
            SECRET,
            Vec::new(),
            Vec::new(),
            caps,
        )
    }

    fn snapshot_with(record: ApiKeyRecord, usage: UsageLog) -> StateSnapshot {
        // Field-update syntax would need every snapshot field visible;
        // `Default::default()` constructs inside the impl, where they are not.
        let mut snapshot = StateSnapshot::default();
        snapshot.api_keys = vec![record];
        snapshot.usage = usage;
        snapshot
    }

    fn keyed_usage(now_ms: u64, prompt: u64, completion: u64) -> UsageLog {
        let mut log = UsageLog::default();
        let mut input = UsageInput {
            provider: "openai".to_owned(),
            model: "gpt-5".to_owned(),
            prompt_tokens: prompt,
            completion_tokens: completion,
            ..UsageInput::default()
        };
        input.api_key_id = Some("key_1".to_owned());
        log.record(input, now_ms);
        log
    }

    #[test]
    fn gate_projects_caps_and_window_usage_for_a_capped_key() {
        // Well inside the hour so the record sits in the minute window.
        let now = 60 * 60 * 1000;
        let record = keyed_record(KeyQuotaCaps {
            tpm: Some(1_000),
            rpm: Some(5),
            monthly_usd: Some(10.0),
        });
        let snapshot = snapshot_with(record, keyed_usage(now, 100, 50));

        let gate = evaluate_gate(&snapshot, Some(&SecretString::new(SECRET)), now);

        assert!(gate.valid);
        assert!(gate.active);
        assert_eq!(gate.quota_tpm, Some(1_000));
        assert_eq!(gate.quota_rpm, Some(5));
        assert_eq!(gate.quota_monthly_usd, Some(10.0));
        let usage = gate.quota_usage;
        assert_eq!(usage.map(|usage| usage.minute_tokens), Some(150));
        assert_eq!(usage.map(|usage| usage.minute_requests), Some(1));
        // The oldest in-window record plus one minute.
        assert_eq!(usage.map(|usage| usage.minute_reset_ms), Some(now + 60_000));
        assert!(usage.is_some_and(|usage| usage.month_usd > 0.0));
    }

    #[test]
    fn gate_reads_a_legacy_key_as_uncapped() {
        let now = 60 * 60 * 1000;
        let record = keyed_record(KeyQuotaCaps::default());
        let snapshot = snapshot_with(record, keyed_usage(now, 100, 50));

        let gate = evaluate_gate(&snapshot, Some(&SecretString::new(SECRET)), now);

        assert!(gate.valid);
        assert_eq!(gate.quota_tpm, None);
        assert_eq!(gate.quota_rpm, None);
        assert_eq!(gate.quota_monthly_usd, None);
        assert!(gate.quota_usage.is_none());
    }

    #[test]
    fn gate_reads_an_unknown_key_as_uncapped() {
        let now = 60 * 60 * 1000;
        let record = keyed_record(KeyQuotaCaps {
            tpm: Some(1_000),
            ..KeyQuotaCaps::default()
        });
        let snapshot = snapshot_with(record, UsageLog::default());

        let gate = evaluate_gate(&snapshot, Some(&SecretString::new("wrong")), now);
        assert!(!gate.valid);
        assert_eq!(gate.quota_tpm, None);
        assert!(gate.quota_usage.is_none());

        let absent = evaluate_gate(&snapshot, None, now);
        assert!(!absent.valid);
        assert!(absent.quota_usage.is_none());
    }

    #[test]
    fn gate_projects_usage_only_within_the_minute_window() {
        let now = 60 * 60 * 1000;
        let record = keyed_record(KeyQuotaCaps {
            tpm: Some(1_000),
            ..KeyQuotaCaps::default()
        });
        // The only record is 61 seconds old: out of the sliding window.
        let snapshot = snapshot_with(record, keyed_usage(now - 61_000, 100, 50));

        let gate = evaluate_gate(&snapshot, Some(&SecretString::new(SECRET)), now);

        assert!(gate.quota_tpm.is_some());
        let usage = gate.quota_usage;
        assert_eq!(usage.map(|usage| usage.minute_tokens), Some(0));
        assert_eq!(usage.map(|usage| usage.minute_requests), Some(0));
    }
}
