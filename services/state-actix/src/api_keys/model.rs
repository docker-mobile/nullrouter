use std::fmt;

use nullrouter_contracts::SecretString;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::StoreError;

pub(crate) const PUBLIC_KEY_MASK: &str = "nr_nullrouter_state_...redacted";
const SECRET_PREFIX: &str = "nr_nullrouter_state_";
const RANDOM_BYTES: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ApiKeyRecord {
    pub(super) id: String,
    #[serde(default, rename = "key", skip_serializing)]
    pub(super) legacy_key: Option<SecretString>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) verification: Option<VerificationRecord>,
    pub(super) name: String,
    pub(super) machine_id: String,
    pub(super) is_active: bool,
    pub(super) created_at: String,
    /// Models this key may call, as `provider/model` ids; empty = unrestricted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) allowed_models: Vec<String>,
    /// Combos this key may call by name; empty = unrestricted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) allowed_combos: Vec<String>,
    /// Tokens-per-minute cap; `None` = unlimited.
    ///
    /// Follows the `allowedModels` precedent: defaulted on load so legacy keys
    /// read unchanged, and skipped on serialization so keys without caps keep
    /// the pre-quota wire shape byte for byte.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) quota_tpm: Option<u64>,
    /// Requests-per-minute cap; `None` = unlimited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) quota_rpm: Option<u64>,
    /// Calendar-month spend cap in USD; `None` = unlimited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) quota_monthly_usd: Option<f64>,
}

/// Operator-set quota caps for one key; every `None` = unlimited.
///
/// One parameter's worth of fields, so the constructors and store mutators that
/// take them stay under the argument-count gate.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct KeyQuotaCaps {
    pub(crate) tpm: Option<u64>,
    pub(crate) rpm: Option<u64>,
    pub(crate) monthly_usd: Option<f64>,
}

impl KeyQuotaCaps {
    /// `true` when any cap is set, i.e. this key's requests carry quota usage.
    pub(crate) const fn any(self) -> bool {
        self.tpm.is_some() || self.rpm.is_some() || self.monthly_usd.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct VerificationRecord {
    algorithm: VerificationAlgorithm,
    digest: [u8; RANDOM_BYTES],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum VerificationAlgorithm {
    #[serde(rename = "sha256-v1")]
    Sha256V1,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PublicApiKey {
    id: String,
    key: &'static str,
    name: String,
    machine_id: String,
    is_active: bool,
    created_at: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    allowed_models: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    allowed_combos: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quota_tpm: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quota_rpm: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quota_monthly_usd: Option<f64>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreatedApiKey {
    id: String,
    key: String,
    name: String,
    machine_id: String,
    is_active: bool,
    created_at: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    allowed_models: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    allowed_combos: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quota_tpm: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quota_rpm: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quota_monthly_usd: Option<f64>,
}

impl fmt::Debug for CreatedApiKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CreatedApiKey")
            .field("id", &self.id)
            .field("key", &"[REDACTED]")
            .field("name", &self.name)
            .field("machine_id", &self.machine_id)
            .field("is_active", &self.is_active)
            .field("created_at", &self.created_at)
            .field("allowed_models", &self.allowed_models)
            .field("allowed_combos", &self.allowed_combos)
            .field("quota_tpm", &self.quota_tpm)
            .field("quota_rpm", &self.quota_rpm)
            .field("quota_monthly_usd", &self.quota_monthly_usd)
            .finish()
    }
}

impl ApiKeyRecord {
    #[allow(
        clippy::too_many_arguments,
        reason = "one API-key record's worth of fields, mirroring the create-key wire shape"
    )]
    pub(super) fn new(
        id: String,
        name: String,
        created_at: String,
        secret: &str,
        allowed_models: Vec<String>,
        allowed_combos: Vec<String>,
        caps: KeyQuotaCaps,
    ) -> Self {
        Self {
            id,
            legacy_key: None,
            verification: Some(VerificationRecord::for_secret(secret)),
            name,
            machine_id: "nullrouter-state".to_owned(),
            is_active: true,
            created_at,
            allowed_models,
            allowed_combos,
            quota_tpm: caps.tpm,
            quota_rpm: caps.rpm,
            quota_monthly_usd: caps.monthly_usd,
        }
    }

    pub(super) fn public(&self) -> PublicApiKey {
        PublicApiKey {
            id: self.id.clone(),
            key: PUBLIC_KEY_MASK,
            name: self.name.clone(),
            machine_id: self.machine_id.clone(),
            is_active: self.is_active,
            created_at: self.created_at.clone(),
            allowed_models: self.allowed_models.clone(),
            allowed_combos: self.allowed_combos.clone(),
            quota_tpm: self.quota_tpm,
            quota_rpm: self.quota_rpm,
            quota_monthly_usd: self.quota_monthly_usd,
        }
    }

    pub(super) fn created(&self, secret: String) -> CreatedApiKey {
        CreatedApiKey {
            id: self.id.clone(),
            key: secret,
            name: self.name.clone(),
            machine_id: self.machine_id.clone(),
            is_active: self.is_active,
            created_at: self.created_at.clone(),
            allowed_models: self.allowed_models.clone(),
            allowed_combos: self.allowed_combos.clone(),
            quota_tpm: self.quota_tpm,
            quota_rpm: self.quota_rpm,
            quota_monthly_usd: self.quota_monthly_usd,
        }
    }

    /// The caps this key carries, for the gate projection.
    pub(super) const fn quota_caps(&self) -> KeyQuotaCaps {
        KeyQuotaCaps {
            tpm: self.quota_tpm,
            rpm: self.quota_rpm,
            monthly_usd: self.quota_monthly_usd,
        }
    }

    pub(super) fn matches_digest(&self, candidate: &[u8; RANDOM_BYTES]) -> bool {
        self.verification
            .as_ref()
            .is_some_and(|verification| verification.matches_digest(candidate))
    }
}

impl VerificationRecord {
    fn for_secret(secret: &str) -> Self {
        Self {
            algorithm: VerificationAlgorithm::Sha256V1,
            digest: digest_secret(secret),
        }
    }

    fn matches_digest(&self, candidate: &[u8; RANDOM_BYTES]) -> bool {
        match self.algorithm {
            VerificationAlgorithm::Sha256V1 => bool::from(self.digest.ct_eq(candidate)),
        }
    }
}

pub(crate) fn migrate_legacy_records(records: &mut [ApiKeyRecord]) -> bool {
    let mut migrated = false;
    for record in records {
        if let Some(secret) = record.legacy_key.take() {
            if record.verification.is_none() {
                record.verification = Some(VerificationRecord::for_secret(secret.expose_secret()));
            }
            migrated = true;
        }
    }
    migrated
}

pub(super) fn generate_secret() -> Result<String, StoreError> {
    let mut random = [0_u8; RANDOM_BYTES];
    getrandom::fill(&mut random).map_err(|_| StoreError::Random)?;
    let mut secret = String::with_capacity(SECRET_PREFIX.len() + (RANDOM_BYTES * 2));
    secret.push_str(SECRET_PREFIX);
    for byte in random {
        secret.push(hex_digit(byte >> 4));
        secret.push(hex_digit(byte & 0x0f));
    }
    random.fill(0);
    Ok(secret)
}

pub(crate) fn digest_secret(secret: &str) -> [u8; RANDOM_BYTES] {
    Sha256::digest(secret.as_bytes()).into()
}

fn hex_digit(value: u8) -> char {
    match value {
        0..=9 => char::from(b'0' + value),
        10..=15 => char::from(b'a' + (value - 10)),
        _ => '0',
    }
}

#[cfg(test)]
mod tests {
    use super::{ApiKeyRecord, KeyQuotaCaps};

    fn legacy_record_json() -> String {
        // The pre-quota on-disk shape: no quota keys at all.
        r#"{"id":"key_1","name":"shared","machineId":"nullrouter-state","isActive":true,"createdAt":"2026-01-01T00:00:00Z"}"#.to_owned()
    }

    #[test]
    fn legacy_record_without_quota_fields_loads_unchanged() {
        let record: ApiKeyRecord = serde_json::from_str(&legacy_record_json()).unwrap();

        assert_eq!(record.quota_tpm, None);
        assert_eq!(record.quota_rpm, None);
        assert_eq!(record.quota_monthly_usd, None);
        assert!(!record.quota_caps().any());
        assert!(record.is_active);
    }

    #[test]
    fn legacy_record_serializes_exactly_like_before_quotas() {
        let record: ApiKeyRecord = serde_json::from_str(&legacy_record_json()).unwrap();
        let json = serde_json::to_value(&record).unwrap();

        assert!(json.get("quotaTpm").is_none());
        assert!(json.get("quotaRpm").is_none());
        assert!(json.get("quotaMonthlyUsd").is_none());
        assert_eq!(json.get("id"), Some(&serde_json::json!("key_1")));
    }

    #[test]
    fn quota_record_round_trips_all_caps() {
        let record: ApiKeyRecord = serde_json::from_str(&legacy_record_json().replace(
            "\"isActive\":true",
            "\"isActive\":true,\"quotaTpm\":100000,\"quotaRpm\":60,\"quotaMonthlyUsd\":25.5",
        ))
        .unwrap();

        assert_eq!(record.quota_tpm, Some(100_000));
        assert_eq!(record.quota_rpm, Some(60));
        assert_eq!(record.quota_monthly_usd, Some(25.5));
        assert!(record.quota_caps().any());

        let json = serde_json::to_value(&record).unwrap();
        assert_eq!(json.get("quotaTpm"), Some(&serde_json::json!(100_000)));
        assert_eq!(json.get("quotaRpm"), Some(&serde_json::json!(60)));
        assert_eq!(json.get("quotaMonthlyUsd"), Some(&serde_json::json!(25.5)));

        let parsed: ApiKeyRecord = serde_json::from_value(json).unwrap();
        assert_eq!(parsed.quota_caps(), record.quota_caps());
    }

    #[test]
    fn key_quota_caps_any_reads_all_none_as_unlimited() {
        assert!(!KeyQuotaCaps::default().any());
        assert!(
            KeyQuotaCaps {
                tpm: Some(1),
                ..KeyQuotaCaps::default()
            }
            .any()
        );
        assert!(
            KeyQuotaCaps {
                monthly_usd: Some(1.0),
                ..KeyQuotaCaps::default()
            }
            .any()
        );
    }
}
