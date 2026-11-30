use std::fmt;

use serde::{Deserialize, Serialize};

pub const INTERNAL_AUTHORIZE_PATH: &str = "/internal/v1/authorize";
pub const INTERNAL_API_KEY_VALIDATE_PATH: &str = "/internal/v1/keys/validate";
/// One-round-trip `/v1` admission decision: is a key required, and is this one good?
///
/// Exists because the two questions have to be answered together and neither may be cached.
/// `requireApiKey` is a live dashboard setting, so a stale `false` is an authorization bypass;
/// key validity is equally live, because a revoked key must stop working at once. Asking
/// separately meant two loopback round trips on the hottest path in the router.
pub const INTERNAL_API_KEY_GATE_PATH: &str = "/internal/v1/keys/gate";

/// Typed 429 code for a key whose request hit one of its quota caps. The
/// envelope names the cap (`quota`) and when it frees up (`resetAtMs`).
pub const KEY_QUOTA_EXCEEDED: &str = "key_quota_exceeded";

/// Quota name in a quota denial: the tokens-per-minute cap.
pub const KEY_QUOTA_TOKENS_PER_MINUTE: &str = "tokensPerMinute";

/// Quota name in a quota denial: the requests-per-minute cap.
pub const KEY_QUOTA_REQUESTS_PER_MINUTE: &str = "requestsPerMinute";

/// Quota name in a quota denial: the calendar-month spend cap.
pub const KEY_QUOTA_MONTHLY_USD: &str = "monthlyUsd";

/// The state service's console-log buffer: `POST` a batch, `GET` since a cursor, `DELETE` to clear.
///
/// Internal, so the gateway refuses it from outside. Anything able to write here can put arbitrary
/// text in front of an operator reading what they believe are their own router's logs.
pub const INTERNAL_CONSOLE_LOGS_PATH: &str = "/internal/v1/console-logs";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub const fn expose_secret(&self) -> &str {
        self.0.as_str()
    }

    pub fn into_inner(self) -> String {
        self.0
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("SecretString")
            .field(&"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AuthorizeRequest {
    Dashboard {
        #[serde(rename = "sessionToken", skip_serializing_if = "Option::is_none")]
        session_token: Option<SecretString>,
    },
    Runtime {
        #[serde(rename = "apiKey", skip_serializing_if = "Option::is_none")]
        api_key: Option<SecretString>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorizeResponse {
    pub authorized: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub principal: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// What the principal may do: `admin`, `operator` or `viewer`.
    ///
    /// Absent for a runtime API key, which has no dashboard role, and for a dashboard session minted
    /// before managed users existed. The gateway reads an absent role as the legacy full-access
    /// principal, so an un-migrated install and every `/v1` key keep working.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidateApiKeyRequest {
    pub api_key: SecretString,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidateApiKeyResponse {
    pub valid: bool,
    pub active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
}

/// Ask whether a `/v1` request may proceed.
///
/// The key is optional because the caller does not yet know whether one is needed: it sends
/// whatever the client presented, including nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiKeyGateRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<SecretString>,
}

/// The window usage a quota decision reads, projected from the same state
/// snapshot as the verdict so the runtime enforces in one round trip.
///
/// Zeroes and an empty month read as "nothing recorded yet"; a key without
/// caps never carries this, so unrestricted keys keep the pre-quota wire shape.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWindowUsage {
    /// Tokens this key recorded in the last 60 seconds.
    pub minute_tokens: u64,
    /// Requests this key recorded in the last 60 seconds.
    pub minute_requests: u64,
    /// When the minute window fully drains: the oldest in-window record plus
    /// one minute; the query time itself when the window is empty.
    pub minute_reset_ms: u64,
    /// Spend this key recorded in the current calendar month, USD.
    pub month_usd: f64,
    /// When the monthly window resets: the first millisecond of the next month.
    pub month_reset_ms: u64,
}

/// The admission decision, read from one snapshot of state.
///
/// `requireApiKey` and the key verdict come from the same read, so they cannot disagree — a
/// gate that turned on between two separate calls used to be answerable "not required" and
/// "not a valid key" at once.
///
/// The derive is `PartialEq` only: the projected quota usage carries USD spend, and a float
/// has no `Eq`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiKeyGateResponse {
    /// Whether `/v1` currently requires a managed key at all.
    pub require_api_key: bool,
    /// Whether the presented key exists. False when none was presented.
    pub valid: bool,
    /// Whether that key is also enabled. Only meaningful with `valid`.
    pub active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    /// Models this key may call, as `provider/model` ids; empty = unrestricted.
    ///
    /// Absent on gate responses from a state service predating scoped keys; the
    /// missing field reads as the legacy all-access behaviour, so old payloads
    /// keep loading and unrestricted keys serialize exactly as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_models: Vec<String>,
    /// Combos this key may call by name; empty = unrestricted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_combos: Vec<String>,
    /// Tokens-per-minute cap for this key; absent = unlimited.
    ///
    /// Absent on gate responses from a state service predating quotas and for
    /// keys without caps, so every existing payload keeps its wire shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_tpm: Option<u64>,
    /// Requests-per-minute cap for this key; absent = unlimited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_rpm: Option<u64>,
    /// Calendar-month spend cap in USD for this key; absent = unlimited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_monthly_usd: Option<f64>,
    /// Current window usage for the caps above; absent when the key sets none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_usage: Option<QuotaWindowUsage>,
}

#[cfg(test)]
mod tests {
    use super::{ApiKeyGateResponse, QuotaWindowUsage};

    #[test]
    fn gate_response_without_scope_fields_loads_as_unrestricted() {
        // Gate responses serialized before scoped keys existed carry neither list;
        // both must read as empty, i.e. the legacy all-access behaviour.
        let legacy = r#"{"requireApiKey":true,"valid":true,"active":true,"keyId":"key_1"}"#;
        let gate: ApiKeyGateResponse = serde_json::from_str(legacy).unwrap();

        assert_eq!(gate.allowed_models, Vec::<String>::new());
        assert_eq!(gate.allowed_combos, Vec::<String>::new());
        // Quota fields predate scoped keys' successors; a pre-quota payload reads
        // them as unlimited.
        assert_eq!(gate.quota_tpm, None);
        assert_eq!(gate.quota_rpm, None);
        assert_eq!(gate.quota_monthly_usd, None);
        assert!(gate.quota_usage.is_none());
        assert_eq!(gate.key_id.as_deref(), Some("key_1"));
        assert!(gate.valid);
        assert!(gate.active);
    }

    #[test]
    fn unrestricted_gate_response_serializes_exactly_like_before_scopes() {
        // Empty allow-lists are skipped on serialization, so a response for a key
        // without scopes keeps the pre-scopes wire shape byte for byte.
        let gate = ApiKeyGateResponse {
            require_api_key: true,
            valid: false,
            active: false,
            key_id: None,
            allowed_models: Vec::new(),
            allowed_combos: Vec::new(),
            quota_tpm: None,
            quota_rpm: None,
            quota_monthly_usd: None,
            quota_usage: None,
        };
        let json = serde_json::to_value(&gate).unwrap();

        assert!(json.get("allowedModels").is_none());
        assert!(json.get("allowedCombos").is_none());
        // Quota fields are skipped too, so a key without caps keeps the
        // pre-quota wire shape byte for byte.
        assert!(json.get("quotaTpm").is_none());
        assert!(json.get("quotaRpm").is_none());
        assert!(json.get("quotaMonthlyUsd").is_none());
        assert!(json.get("quotaUsage").is_none());
    }

    #[test]
    fn quota_gate_response_round_trips_caps_and_usage() {
        let gate = ApiKeyGateResponse {
            require_api_key: true,
            valid: true,
            active: true,
            key_id: Some("key_1".to_owned()),
            allowed_models: Vec::new(),
            allowed_combos: Vec::new(),
            quota_tpm: Some(100_000),
            quota_rpm: Some(60),
            quota_monthly_usd: Some(25.0),
            quota_usage: Some(QuotaWindowUsage {
                minute_tokens: 40_000,
                minute_requests: 12,
                minute_reset_ms: 1_760_000_060_000,
                month_usd: 3.5,
                month_reset_ms: 1_762_291_200_000,
            }),
        };
        let json = serde_json::to_value(&gate).unwrap();

        assert_eq!(json.get("quotaTpm"), Some(&serde_json::json!(100_000)));
        assert_eq!(json.get("quotaRpm"), Some(&serde_json::json!(60)));
        assert_eq!(json.get("quotaMonthlyUsd"), Some(&serde_json::json!(25.0)));
        assert_eq!(
            json.pointer("/quotaUsage/minuteTokens"),
            Some(&serde_json::json!(40_000))
        );
        assert_eq!(
            json.pointer("/quotaUsage/monthUsd"),
            Some(&serde_json::json!(3.5))
        );

        let parsed: ApiKeyGateResponse = serde_json::from_value(json).unwrap();
        assert_eq!(parsed, gate);
    }

    #[test]
    fn scoped_gate_response_round_trips_both_allow_lists() {
        let gate = ApiKeyGateResponse {
            require_api_key: true,
            valid: true,
            active: true,
            key_id: Some("key_1".to_owned()),
            allowed_models: vec!["openai/gpt-5".to_owned()],
            allowed_combos: vec!["Main".to_owned()],
            quota_tpm: None,
            quota_rpm: None,
            quota_monthly_usd: None,
            quota_usage: None,
        };
        let json = serde_json::to_value(&gate).unwrap();

        assert_eq!(
            json.get("allowedModels"),
            Some(&serde_json::json!(["openai/gpt-5"]))
        );
        assert_eq!(
            json.get("allowedCombos"),
            Some(&serde_json::json!(["Main"]))
        );

        let parsed: ApiKeyGateResponse = serde_json::from_value(json).unwrap();
        assert_eq!(parsed, gate);
    }
}
