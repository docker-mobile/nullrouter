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

/// The admission decision, read from one snapshot of state.
///
/// `requireApiKey` and the key verdict come from the same read, so they cannot disagree — a
/// gate that turned on between two separate calls used to be answerable "not required" and
/// "not a valid key" at once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
}

#[cfg(test)]
mod tests {
    use super::ApiKeyGateResponse;

    #[test]
    fn gate_response_without_scope_fields_loads_as_unrestricted() {
        // Gate responses serialized before scoped keys existed carry neither list;
        // both must read as empty, i.e. the legacy all-access behaviour.
        let legacy = r#"{"requireApiKey":true,"valid":true,"active":true,"keyId":"key_1"}"#;
        let gate: ApiKeyGateResponse = serde_json::from_str(legacy).unwrap();

        assert_eq!(gate.allowed_models, Vec::<String>::new());
        assert_eq!(gate.allowed_combos, Vec::<String>::new());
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
        };
        let json = serde_json::to_value(&gate).unwrap();

        assert!(json.get("allowedModels").is_none());
        assert!(json.get("allowedCombos").is_none());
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
