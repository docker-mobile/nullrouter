//! Wire shapes the dashboard reads. Fields are the server's; unknown extras are ignored.

use crate::t;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiKeyRow {
    pub id: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub machine_id: String,
    #[serde(default)]
    pub is_active: bool,
    #[serde(default)]
    pub created_at: String,
    /// Operator-set caps, absent on a key stored without one. The state service omits
    /// the fields rather than sending null, so absence and uncapped are the same thing
    /// and neither reads as a zero -- zero is a real cap on this surface.
    #[serde(default)]
    pub quota_tpm: Option<u64>,
    #[serde(default)]
    pub quota_rpm: Option<u64>,
    #[serde(default)]
    pub quota_monthly_usd: Option<f64>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct KeysList {
    #[serde(default)]
    pub keys: Vec<ApiKeyRow>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CreatedKey {
    pub key: ApiKeyRow,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateKeyBody<'a> {
    pub name: &'a str,
    /// Optional caps: a field left off the wire leaves the key uncapped, the way the
    /// create form's empty fields mean uncapped. The names are the state service's
    /// (`quotaTpm`/`quotaRpm`/`quotaMonthlyUsd`); a `snake_case` name would deserialize
    /// to `None` server-side and the cap would silently never land.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_tpm: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_rpm: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_monthly_usd: Option<f64>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateKeyBody {
    /// Optional so a quota-only edit does not touch the key's active state: the store
    /// treats a present key as "set this", including to the value it already holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_active: Option<bool>,
    /// Caps as the store applies them: a present field sets the cap, an absent one
    /// leaves it unchanged. There is no "unset" on this surface, so an emptied field
    /// in the edit form keeps the cap it was showing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_tpm: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_rpm: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_monthly_usd: Option<f64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRow {
    pub id: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub auth_type: String,
    #[serde(default)]
    pub is_active: bool,
    #[serde(default)]
    pub test_status: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ProvidersList {
    #[serde(default)]
    pub connections: Vec<ProviderRow>,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UsageStats {
    #[serde(default)]
    pub total_requests: u64,
    #[serde(default)]
    pub total_prompt_tokens: u64,
    #[serde(default)]
    pub total_completion_tokens: u64,
    #[serde(default)]
    pub total_cached_tokens: u64,
    #[serde(default)]
    pub total_cost: u64,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UsageLive {
    #[serde(default)]
    pub live_telemetry: bool,
    #[serde(default)]
    pub active_requests: u64,
    #[serde(default)]
    pub requests_today: u64,
    #[serde(default)]
    pub tokens_today: u64,
    #[serde(default)]
    pub estimated_cost: String,
}

/// PartialEq only: the rate-limit knobs are `f64` on the wire, and `f64` is not `Eq`.
#[derive(Clone, Debug, Deserialize, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    #[serde(default)]
    pub require_api_key: bool,
    #[serde(default)]
    pub tunnel_dashboard_access: bool,
    #[serde(default)]
    pub tunnel_url: String,
    #[serde(default)]
    pub tailscale_url: String,
    #[serde(default)]
    pub outbound_proxy_enabled: bool,
    #[serde(default)]
    pub outbound_proxy_url: String,
    #[serde(default)]
    pub outbound_no_proxy: String,
    #[serde(default)]
    pub oidc_issuer_url: String,
    #[serde(default)]
    pub oidc_client_id: String,
    #[serde(default)]
    pub oidc_client_secret_set: bool,
    #[serde(default)]
    pub oidc_scopes: String,
    #[serde(default)]
    pub oidc_login_label: String,
    #[serde(default)]
    pub saml_entry_point: String,
    #[serde(default)]
    pub saml_issuer: String,
    /// Whether a certificate is stored. The certificate itself is never returned, the same way the
    /// client secret is not: both are write-only from this panel's side.
    #[serde(default)]
    pub saml_cert_set: bool,
    #[serde(default)]
    pub saml_attribute_email: String,
    #[serde(default)]
    pub saml_attribute_name: String,
    #[serde(default)]
    pub pxpipe_enabled: bool,
    #[serde(default)]
    pub pxpipe_auto_install: bool,
    #[serde(default)]
    pub pxpipe_min_chars: u64,
    #[serde(default)]
    pub pxpipe_timeout_ms: u64,
    /// Per-combo strategy overrides, keyed by the combo's own name. The combos page owns
    /// the map and saves it whole (`PUT /api/settings` replaces it whenever the key is
    /// present); the settings page carries it and links there rather than editing it.
    #[serde(default)]
    pub combo_strategies: std::collections::BTreeMap<String, ComboStrategyOverride>,
    // ── the four routing scalars ──
    //
    // `None` on a router whose `/api/settings` predates making them writable. Absence must
    // stay absence: a defaulted value would read as the router's setting, and a save would
    // then send it -- the store sets every key that arrives, so a defaulted 0 would
    // silently rewrite a limit the page never saw.
    #[serde(default)]
    pub fallback_strategy: Option<String>,
    #[serde(default)]
    pub sticky_round_robin_limit: Option<u32>,
    #[serde(default)]
    pub combo_strategy: Option<String>,
    #[serde(default)]
    pub combo_sticky_round_robin_limit: Option<u32>,
    // ── the deeper knobs (auth, edge rate limit, execution tuning) ──
    //
    // Every numeric arrives from the projection with its boot constant resolved by the
    // store; 0 on the wire means "the consumer falls back", and a save sends back what
    // the page showed, never a guessed default.
    #[serde(default)]
    pub auth_session_ttl_seconds: u64,
    #[serde(default)]
    pub auth_lockout_threshold: u32,
    #[serde(default)]
    pub auth_lockout_window_seconds: u64,
    #[serde(default)]
    pub auth_lockout_duration_seconds: u64,
    #[serde(default)]
    pub auth_lockout_capacity: u64,
    /// `None` keeps the production guard; an explicit `true`/`false` overrides it.
    #[serde(default)]
    pub auth_secure_cookie: Option<bool>,
    #[serde(default)]
    pub auth_public_origin: String,
    #[serde(default)]
    pub api_rate_limit_per_second: f64,
    #[serde(default)]
    pub api_rate_limit_burst: f64,
    #[serde(default)]
    pub exec_connect_timeout_ms: u64,
    #[serde(default)]
    pub exec_refresh_timeout_ms: u64,
    #[serde(default)]
    pub exec_retry_delay_ms: u64,
    #[serde(default)]
    pub exec_retry_502_max: u32,
    #[serde(default)]
    pub exec_retry_502_delay_ms: u64,
    #[serde(default)]
    pub exec_retry_503_max: u32,
    #[serde(default)]
    pub exec_retry_503_delay_ms: u64,
    #[serde(default)]
    pub exec_retry_504_max: u32,
    #[serde(default)]
    pub exec_retry_504_delay_ms: u64,
    #[serde(default)]
    pub exec_backoff_base_ms: u64,
    #[serde(default)]
    pub exec_backoff_max_ms: u64,
    #[serde(default)]
    pub exec_backoff_level: u32,
    #[serde(default)]
    pub exec_transient_timeout_ms: u64,
    #[serde(default)]
    pub exec_probe_ttl_ms: u64,
    #[serde(default)]
    pub exec_probe_max_age_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    #[serde(default)]
    pub authenticated: bool,
    #[serde(default)]
    pub require_login: bool,
    #[serde(default)]
    pub has_password: bool,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub login_method: String,
    /// The signed-in account, absent on a shared-password session.
    #[serde(default)]
    pub user_id: Option<String>,
    /// `admin`, `operator` or `viewer`. Defaults to admin when the field is absent, which is what a
    /// shared-password session is: the legacy full-access principal.
    #[serde(default = "default_role")]
    pub role: String,
    /// Whether any managed account exists.
    #[serde(default)]
    pub users_configured: bool,
}

fn default_role() -> String {
    "admin".to_owned()
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LoginSuccess {
    #[serde(default)]
    pub success: bool,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LoginDenied {
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub remaining_before_lock: u32,
}

#[derive(Debug, Serialize)]
pub struct LoginBody<'a> {
    /// The account to sign in as.
    ///
    /// Optional on the wire because an install with no accounts still signs in with the shared
    /// password alone; once an account exists the auth service refuses a credential without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<&'a str>,
    pub password: &'a str,
}

#[derive(Default, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub require_api_key: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tunnel_dashboard_access: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outbound_proxy_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outbound_proxy_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outbound_no_proxy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pxpipe_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pxpipe_auto_install: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pxpipe_min_chars: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pxpipe_timeout_ms: Option<u64>,
    // ── routing scalars ──
    //
    // Writable on routers whose `/api/settings` carries them; an older router's request
    // parser ignores unknown keys, so sending them is safe against either build.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_strategy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sticky_round_robin_limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub combo_strategy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub combo_sticky_round_robin_limit: Option<u32>,
    // ── SSO ──
    //
    // Every field is optional and omitted when unchanged, because the store treats a key being
    // present as "set this". Sending an empty secret would clear a working one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oidc_issuer_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oidc_client_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oidc_client_secret: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oidc_scopes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oidc_login_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saml_entry_point: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saml_issuer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saml_cert: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saml_attribute_email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saml_attribute_name: Option<String>,
    // ── the deeper knobs ──
    //
    // Every field optional and omitted when unchanged, because the store treats a key
    // being present as "set this". Sending a 0 would resolve to the consumer's boot
    // constant, so a card sends only what its controls showed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_session_ttl_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_lockout_threshold: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_lockout_window_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_lockout_duration_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_lockout_capacity: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_secure_cookie: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_public_origin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_rate_limit_per_second: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_rate_limit_burst: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exec_connect_timeout_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exec_refresh_timeout_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exec_retry_delay_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exec_retry_502_max: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exec_retry_502_delay_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exec_retry_503_max: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exec_retry_503_delay_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exec_retry_504_max: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exec_retry_504_delay_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exec_backoff_base_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exec_backoff_max_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exec_backoff_level: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exec_transient_timeout_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exec_probe_ttl_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exec_probe_max_age_ms: Option<u64>,
}

/// One combo's stored strategy override, round-tripped whole.
///
/// Mirrors the store's `ComboStrategyOverride` field for field. A strategy change must not drop the
/// fusion tuning an entry already carries, so every field is decoded and re-encoded; `None` fields
/// are omitted again (`skip_serializing_if`), the same omission the store itself writes.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComboStrategyOverride {
    /// `fallback`, `round-robin` or `fusion` for this combo alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_strategy: Option<String>,
    /// Answers needed before stragglers are put on a clock (fusion only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_panel: Option<u32>,
    /// How long the remaining panel models get once quorum is reached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub straggler_grace_ms: Option<u64>,
    /// Absolute cap on the panel, so one hung model cannot stall the request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel_hard_timeout_ms: Option<u64>,
}

/// The combo strategies the runtime parses, as `(value, label)` pairs in spelling order.
///
/// One list for the two pages that offer it: the combos page prepends the unset choice
/// ("follow the router-wide default"), the settings page offers the router-wide default
/// itself. The first four labels are localized; the rest are plain literals because the
/// locale catalogue is outside this crate's write scope (`UI-API.md`), and should become
/// `t!("…")` keys when that tree is open.
pub fn combo_strategy_options() -> Vec<(String, String)> {
    vec![
        ("fallback".to_owned(), t!("combos.strategy_fallback")),
        ("round-robin".to_owned(), t!("combos.strategy_round_robin")),
        ("fusion".to_owned(), t!("combos.strategy_fusion")),
        ("weighted".to_owned(), "Weighted".to_owned()),
        ("random".to_owned(), "Random".to_owned()),
        ("strict-random".to_owned(), "Strict random".to_owned()),
        ("p2c".to_owned(), "P2C".to_owned()),
        ("cost-optimized".to_owned(), "Cost optimized".to_owned()),
        (
            "context-optimized".to_owned(),
            "Context optimized".to_owned(),
        ),
        ("quota-share".to_owned(), "Quota share".to_owned()),
        ("auto".to_owned(), "Auto".to_owned()),
        ("capacity".to_owned(), "Capacity".to_owned()),
        ("reset-aware".to_owned(), "Reset aware".to_owned()),
        ("reset-window".to_owned(), "Reset window".to_owned()),
        ("lkgp".to_owned(), "Last known good".to_owned()),
    ]
}

/// What a model can do, as the catalogue reports it.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub struct ModelCaps {
    #[serde(default)]
    pub vision: bool,
    #[serde(default)]
    pub search: bool,
    #[serde(default)]
    pub reasoning: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRow {
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: String,
    /// `provider/model`, which is the name a request has to use.
    #[serde(default)]
    pub full_model: String,
    #[serde(default)]
    pub alias: String,
    #[serde(default)]
    pub caps: ModelCaps,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ModelsList {
    #[serde(default)]
    pub models: Vec<ModelRow>,
}

/// One model the router is holding back, and why.
///
/// Only `provider` and `model` are read. Those two are the pair `POST /api/models/availability`
/// takes to clear a cooldown, so they are the entry's identity; anything else the row carries is
/// left alone rather than guessed at, because this build always answers with an empty list and
/// there is no observed row to model the rest of the shape on.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct AvailabilityRow {
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Availability {
    #[serde(default)]
    pub models: Vec<AvailabilityRow>,
    #[serde(default)]
    pub unavailable_count: u32,
}

/// A model added by hand rather than discovered from a provider.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomModel {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub provider_alias: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, rename = "type")]
    pub model_type: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct CustomModels {
    #[serde(default)]
    pub models: Vec<CustomModel>,
}

/// Models switched off, keyed by provider alias.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct DisabledModels {
    #[serde(default)]
    pub disabled: std::collections::BTreeMap<String, Vec<String>>,
}

/// Alternative names for a model, as `alias -> model`.
///
/// Keyed by alias because that is the direction every lookup goes. The store uses the same shape.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ModelAliases {
    #[serde(default)]
    pub aliases: std::collections::BTreeMap<String, String>,
}

/// The outcome of `POST /api/models/test`.
///
/// The route answers `200` even when the model did not work, with `ok` carrying the verdict, so
/// this is decoded on success rather than treated as a failed request. `error` is the provider's
/// own wording, which is the part worth showing.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelTestResult {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub latency_ms: u64,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub finish_reason: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ModelTestBody<'a> {
    pub model: &'a str,
    pub kind: &'a str,
}

/// A dashboard view model joining connections from `GET /api/providers` with combos from
/// `GET /api/combos`. There is no `/api/state` endpoint; this shape is assembled in the UI from
/// the two live reads (see `routes::overview::combine_state`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateView {
    #[serde(default)]
    pub connections: Vec<ProviderRow>,
    #[serde(default)]
    pub combos: Vec<ComboRow>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComboRow {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// Absent on combos stored without one, so not flattened to a string.
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct CombosList {
    #[serde(default)]
    pub combos: Vec<ComboRow>,
}

/// A combo write. `kind` is omitted when empty so a `PUT` does not clear it by accident: the state
/// service treats the key being *present* as "set this", including to null.
#[derive(Debug, Serialize)]
pub struct ComboBody {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub models: Vec<String>,
}

/// The per-model prices the router bills against.
///
/// Every field is optional because the catalogue only carries what a provider published: a model
/// priced for input and output but not for cached reads has three of these absent, and a zero there
/// would be a claim that reading cache is free.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct PriceFields {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_creation: Option<f64>,
}

/// One priced model, flattened out of the two-level map the endpoint returns.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PriceRow {
    pub provider: String,
    pub model: String,
    pub fields: PriceFields,
}

pub fn display_name(entry: &nullrouter_providers::RegistryEntry) -> String {
    entry
        .display
        .as_ref()
        .and_then(|display| display.name.clone())
        .unwrap_or_else(|| entry.id.clone())
}

/// Flatten `GET /api/pricing` into rows.
///
/// The endpoint answers a two-level map keyed by provider then model, with no envelope. Ordering
/// comes from `BTreeMap`, so the table is stable across reloads instead of reshuffling on every
/// fetch the way a `HashMap` would.
pub fn price_rows(body: &str) -> Result<Vec<PriceRow>, crate::api::ApiError> {
    type Catalog =
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, PriceFields>>;

    let catalog: Catalog = crate::api::decode(body)?;
    Ok(catalog
        .into_iter()
        .flat_map(|(provider, models)| {
            models.into_iter().map(move |(model, fields)| PriceRow {
                provider: provider.clone(),
                model,
                fields,
            })
        })
        .collect())
}

/// A store timestamp, rendered for display.
///
/// The state service writes `unix-ms:1788527311412` rather than an ISO string, so showing the
/// field verbatim would put raw milliseconds on screen. A parseable value renders as a relative
/// age — a recent sign-in reads as "5m ago", an older one as its UTC civil date — and anything
/// that does not parse passes through unchanged: an older build's bare integer or a future ISO
/// string is still more informative than a blank cell.
pub fn timestamp_label(value: &str) -> String {
    timestamp_label_at(value, now_ms())
}

/// [`Self::timestamp_label`] against an explicit clock, so the rendering is testable.
pub fn timestamp_label_at(value: &str, now: i64) -> String {
    let Some(raw) = value.strip_prefix("unix-ms:") else {
        return value.to_owned();
    };
    let Ok(ms) = raw.parse::<i64>() else {
        return raw.to_owned();
    };
    let delta = (now - ms).max(0);
    if delta < 60_000 {
        return "just now".to_owned();
    }
    if delta < 3_600_000 {
        return format!("{}m ago", delta / 60_000);
    }
    if delta < 86_400_000 {
        return format!("{}h ago", delta / 3_600_000);
    }
    if delta < 30 * 86_400_000 {
        return format!("{}d ago", delta / 86_400_000);
    }
    civil_label(ms)
}

#[cfg(target_arch = "wasm32")]
fn now_ms() -> i64 {
    js_sys::Date::now() as i64
}

#[cfg(not(target_arch = "wasm32"))]
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// UTC civil date from epoch milliseconds (Howard Hinnant's civil_from_days), so the label works
/// identically on wasm32 and the native test target without a date dependency.
fn civil_label(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let secs_of_day = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        secs_of_day / 3600,
        (secs_of_day % 3600) / 60
    )
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Whether the state service will accept this combo name.
///
/// Mirrors `is_valid_combo_name` in `services/state-actix`. Checked here so the common typo is
/// caught before a round trip, not to replace the server's check: the duplicate-name rule needs the
/// stored set, so a refusal still has to be surfaced.
pub fn is_valid_combo_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

/// Percent-encode a query parameter value.
///
/// The reset below identifies a model by query string, and the names are not this panel's to choose:
/// the override form accepts whatever the user types, and the endpoint stores it verbatim. A name
/// carrying a space or an `&` would otherwise build a request that resets the wrong entry, or none.
///
/// Only the unreserved set from RFC 3986 is passed through; everything else, non-ASCII included, is
/// encoded byte by byte.
pub fn encode_query(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(hex_digit(byte >> 4));
            out.push(hex_digit(byte & 0x0F));
        }
    }
    out
}

/// One uppercase hex digit for the low nibble of `value`.
fn hex_digit(value: u8) -> char {
    char::from_digit(u32::from(value & 0x0F), 16).map_or('0', |digit| digit.to_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::{
        Availability, CombosList, CreateKeyBody, CustomModels, DisabledModels, KeysList,
        ModelTestResult, ModelsList, SettingsView, UpdateKeyBody, is_valid_combo_name, price_rows,
        timestamp_label, timestamp_label_at,
    };

    /// `GET /api/models`, captured from the running router.
    const MODELS_BODY: &str = r#"{"models":[
        {"provider":"openai","model":"gpt-5","fullModel":"openai/gpt-5","alias":"gpt-5",
         "caps":{"vision":false,"search":false,"reasoning":false}},
        {"provider":"anthropic","model":"claude-sonnet-4.5",
         "fullModel":"anthropic/claude-sonnet-4.5","alias":"claude-sonnet-4.5",
         "caps":{"vision":true,"search":false,"reasoning":true}}
    ]}"#;

    #[test]
    fn the_live_model_list_decodes_with_its_capabilities() {
        let parsed: ModelsList = serde_json::from_str(MODELS_BODY).expect("decodes");
        assert_eq!(parsed.models.len(), 2);
        let second = parsed.models.get(1).expect("two rows");
        // `fullModel` is the name a request has to use, so a rename upstream must not go unnoticed.
        assert_eq!(second.full_model, "anthropic/claude-sonnet-4.5");
        assert!(second.caps.vision);
        assert!(second.caps.reasoning);
        assert!(!second.caps.search);
    }

    #[test]
    fn an_empty_availability_response_is_not_read_as_a_cooldown() {
        let parsed: Availability =
            serde_json::from_str(r#"{"models":[],"unavailableCount":0}"#).expect("decodes");
        assert!(parsed.models.is_empty());
        assert_eq!(parsed.unavailable_count, 0);
    }

    #[test]
    fn an_availability_row_keeps_the_pair_that_identifies_it() {
        let parsed: Availability = serde_json::from_str(
            r#"{"models":[{"provider":"openai","model":"gpt-5","until":"soon"}],
                "unavailableCount":1}"#,
        )
        .expect("decodes");
        assert_eq!(parsed.unavailable_count, 1);
        let row = parsed.models.first().expect("one row");
        assert_eq!(row.provider, "openai");
        assert_eq!(row.model, "gpt-5");
    }

    #[test]
    fn the_empty_custom_and_disabled_responses_decode() {
        let custom: CustomModels = serde_json::from_str(r#"{"models":[]}"#).expect("decodes");
        assert!(custom.models.is_empty());
        let disabled: DisabledModels = serde_json::from_str(r#"{"disabled":{}}"#).expect("decodes");
        assert!(disabled.disabled.is_empty());
    }

    #[test]
    fn a_populated_disabled_map_keeps_its_provider_keys() {
        let parsed: DisabledModels =
            serde_json::from_str(r#"{"disabled":{"openai":["gpt-4","gpt-4o"]}}"#).expect("decodes");
        assert_eq!(
            parsed.disabled.get("openai").map(Vec::len),
            Some(2),
            "the ids must stay grouped under their provider"
        );
    }

    #[test]
    fn a_failed_model_test_is_not_read_as_a_pass() {
        // The route answers 200 with `ok: false`, so treating a 200 as success would report a
        // model with no credentials as working.
        let body = r#"{"error":"No active credentials for provider: openai","kind":"llm",
                       "latencyMs":4,"model":"openai/gpt-5","ok":false,"status":404}"#;
        let parsed: ModelTestResult = serde_json::from_str(body).expect("decodes");
        assert!(!parsed.ok);
        assert_eq!(parsed.error, "No active credentials for provider: openai");
        assert_eq!(parsed.latency_ms, 4);
    }

    #[test]
    fn a_passing_model_test_carries_its_finish_reason() {
        let body = r#"{"ok":true,"model":"openai/gpt-5","kind":"llm","latencyMs":812,
                       "finishReason":"length","usage":{"total_tokens":9}}"#;
        let parsed: ModelTestResult = serde_json::from_str(body).expect("decodes");
        assert!(parsed.ok);
        assert_eq!(parsed.finish_reason.as_deref(), Some("length"));
        assert!(parsed.error.is_empty());
    }

    /// `GET /api/combos` after creating one, captured from the running router.
    const COMBOS_BODY: &str = r#"{"combos":[{"id":"combo_1","name":"probe-combo","kind":"llm",
        "models":["openai/gpt-5"],"createdAt":"unix-ms:1788527311412",
        "updatedAt":"unix-ms:1788527311412"}]}"#;

    #[test]
    fn the_live_combo_list_decodes_with_its_models() {
        let parsed: CombosList = serde_json::from_str(COMBOS_BODY).expect("decodes");
        let combo = parsed.combos.first().expect("one combo");
        assert_eq!(combo.id, "combo_1");
        assert_eq!(combo.models, vec!["openai/gpt-5".to_owned()]);
        assert_eq!(combo.kind.as_deref(), Some("llm"));
    }

    #[test]
    fn a_combo_without_a_kind_stays_absent_rather_than_empty() {
        // A combo stored with `kind: null` must not read as one whose kind is the empty string.
        let parsed: CombosList = serde_json::from_str(
            r#"{"combos":[{"id":"combo_2","name":"x","kind":null,"models":[]}]}"#,
        )
        .expect("decodes");
        assert_eq!(parsed.combos.first().and_then(|c| c.kind.clone()), None);
    }

    /// `GET /api/pricing`, captured from the running router. No envelope, two levels of map.
    const PRICING_BODY: &str = r#"{
        "gh":{"gpt-5.3-codex":{"cache_creation":1.75,"cached":0.175,"input":1.75,
                               "output":14.0,"reasoning":14.0}},
        "openai":{"gpt-5":{"input":2.5,"output":10}}
    }"#;

    #[test]
    fn the_live_pricing_body_flattens_into_ordered_rows() {
        let rows = price_rows(PRICING_BODY).expect("decodes");
        assert_eq!(rows.len(), 2);
        // BTreeMap ordering: `gh` before `openai`, so the table does not reshuffle per fetch.
        let first = rows.first().expect("two rows");
        assert_eq!(first.provider, "gh");
        assert_eq!(first.model, "gpt-5.3-codex");
        assert_eq!(first.fields.input, Some(1.75));
        assert_eq!(first.fields.cache_creation, Some(1.75));
    }

    #[test]
    fn a_partially_priced_model_leaves_the_absent_fields_absent() {
        // Defaulting these to 0.0 would claim cached reads are free.
        let rows =
            price_rows(r#"{"openai":{"gpt-5":{"input":2.5,"output":10}}}"#).expect("decodes");
        let row = rows.first().expect("one row");
        assert_eq!(row.fields.input, Some(2.5));
        assert_eq!(row.fields.cached, None);
        assert_eq!(row.fields.reasoning, None);
    }

    #[test]
    fn an_empty_pricing_catalogue_is_no_rows_rather_than_an_error() {
        assert!(price_rows("{}").expect("decodes").is_empty());
    }

    #[test]
    fn a_pricing_shape_change_becomes_a_visible_failure() {
        // Not an empty table, which would read as "nothing is priced".
        assert!(price_rows(r#"{"openai":["gpt-5"]}"#).is_err());
        assert!(price_rows("truncated").is_err());
    }

    #[test]
    fn a_store_timestamp_reads_as_a_relative_age() {
        let now = 1_788_527_311_412i64;
        assert_eq!(timestamp_label_at("unix-ms:1788527311412", now), "just now");
        assert_eq!(
            timestamp_label_at("unix-ms:1788527311412", now + 300_000),
            "5m ago"
        );
        assert_eq!(
            timestamp_label_at("unix-ms:1788527311412", now + 7_200_000),
            "2h ago"
        );
        assert_eq!(
            timestamp_label_at("unix-ms:1788527311412", now + 3 * 86_400_000),
            "3d ago"
        );
        // Older than the relative window: the UTC civil date, format-pinned.
        let label = timestamp_label_at("unix-ms:1788527311412", now + 60 * 86_400_000);
        assert_eq!(label.len(), 16, "{label}");
        assert_eq!(&label[4..5], "-", "{label}");
        assert_eq!(&label[7..8], "-", "{label}");
        assert_eq!(&label[10..11], " ", "{label}");
        assert_eq!(&label[13..14], ":", "{label}");
    }

    #[test]
    fn an_unprefixed_timestamp_is_shown_as_it_arrived() {
        // An older build's bare integer, or an ISO string, is still worth showing.
        assert_eq!(timestamp_label("1788527311412"), "1788527311412");
        assert_eq!(
            timestamp_label("2026-09-04T00:00:00Z"),
            "2026-09-04T00:00:00Z"
        );
        assert_eq!(timestamp_label(""), "");
    }

    #[test]
    fn combo_names_follow_the_state_services_rule() {
        for name in ["combo", "fast-3", "a_b.c", "ABC123"] {
            assert!(is_valid_combo_name(name), "{name} should be accepted");
        }
        for name in ["", "has space", "slash/es", "bang!", "über"] {
            assert!(!is_valid_combo_name(name), "{name} should be refused");
        }
    }

    /// `GET /api/keys` with one capped key, in the state service's response shape: the
    /// caps are camelCase and omitted entirely on an uncapped key.
    const KEYS_BODY: &str = r#"{"keys":[
        {"id":"key_1","key":"nr_nullrouter_state_...redacted","name":"probe",
         "machineId":"nullrouter-state","isActive":true,"createdAt":"unix-ms:1788527311412",
         "quotaTpm":12000,"quotaRpm":60,"quotaMonthlyUsd":25.5},
        {"id":"key_2","key":"nr_nullrouter_state_...redacted","name":"legacy",
         "machineId":"nullrouter-state","isActive":true,"createdAt":"unix-ms:1788527311412"}
    ]}"#;

    #[test]
    fn the_keys_list_decodes_its_quota_caps() {
        let parsed: KeysList = serde_json::from_str(KEYS_BODY).expect("decodes");
        let capped = parsed.keys.first().expect("two keys");
        assert_eq!(capped.quota_tpm, Some(12_000));
        assert_eq!(capped.quota_rpm, Some(60));
        assert_eq!(capped.quota_monthly_usd, Some(25.5));

        // A key stored without caps must not read as capped at zero: zero is a real cap
        // on this surface, and uncapped is the absence of one.
        let legacy = parsed.keys.get(1).expect("two keys");
        assert_eq!(legacy.quota_tpm, None);
        assert_eq!(legacy.quota_rpm, None);
        assert_eq!(legacy.quota_monthly_usd, None);
    }

    #[test]
    fn a_create_body_sends_the_quota_names_the_state_service_reads() {
        // The handlers read `quotaTpm`/`quotaRpm`/`quotaMonthlyUsd`. A snake_case name
        // would deserialize to `None` server-side and the cap would silently never land.
        let body = serde_json::to_string(&CreateKeyBody {
            name: "probe",
            quota_tpm: Some(12_000),
            quota_rpm: None,
            quota_monthly_usd: Some(25.5),
        })
        .expect("encodes");
        assert!(body.contains("\"quotaTpm\":12000"), "{body}");
        assert!(body.contains("\"quotaMonthlyUsd\":25.5"), "{body}");
        assert!(!body.contains("quotaRpm"), "{body}");
        assert!(!body.contains("quota_tpm"), "{body}");

        // Empty fields mean uncapped, so nothing is sent rather than a zero.
        let uncapped = serde_json::to_string(&CreateKeyBody {
            name: "probe",
            quota_tpm: None,
            quota_rpm: None,
            quota_monthly_usd: None,
        })
        .expect("encodes");
        assert!(!uncapped.contains("quota"), "{uncapped}");
    }

    #[test]
    fn an_update_body_sends_only_what_it_sets() {
        // The store treats a present key as "set this", so a quota-only edit must not
        // carry `isActive` and a raise must not carry the caps that stayed empty.
        let body = serde_json::to_string(&UpdateKeyBody {
            is_active: None,
            quota_tpm: Some(60),
            quota_rpm: None,
            quota_monthly_usd: None,
        })
        .expect("encodes");
        assert!(body.contains("\"quotaTpm\":60"), "{body}");
        assert!(!body.contains("isActive"), "{body}");
        assert!(!body.contains("quotaRpm"), "{body}");

        let toggle = serde_json::to_string(&UpdateKeyBody {
            is_active: Some(false),
            quota_tpm: None,
            quota_rpm: None,
            quota_monthly_usd: None,
        })
        .expect("encodes");
        assert!(toggle.contains("\"isActive\":false"), "{toggle}");
        assert!(!toggle.contains("quota"), "{toggle}");
    }

    /// `GET /api/settings`, in the state service's projection shape, with every persisted
    /// knob the settings page renders, including the per-combo overrides map.
    const SETTINGS_BODY: &str = r#"{
        "requireApiKey": true,
        "tunnelDashboardAccess": false,
        "tunnelUrl": "",
        "tailscaleUrl": "",
        "outboundProxyEnabled": false,
        "outboundProxyUrl": "",
        "outboundNoProxy": "",
        "oidcIssuerUrl": "",
        "oidcClientId": "",
        "oidcClientSecretSet": true,
        "oidcScopes": "",
        "oidcLoginLabel": "",
        "samlEntryPoint": "",
        "samlIssuer": "",
        "samlCertSet": false,
        "samlAttributeEmail": "",
        "samlAttributeName": "",
        "pxpipeEnabled": true,
        "pxpipeAutoInstall": true,
        "pxpipeMinChars": 25000,
        "pxpipeTimeoutMs": 15000,
        "fallbackStrategy": "fill-first",
        "stickyRoundRobinLimit": 3,
        "comboStrategy": "fallback",
        "comboStickyRoundRobinLimit": 1,
        "comboStrategies": {"fast-pair": {"fallbackStrategy": "fusion", "minPanel": 3}}
    }"#;

    #[test]
    fn the_settings_projection_decodes_its_persisted_knobs() {
        let parsed: SettingsView = serde_json::from_str(SETTINGS_BODY).expect("decodes");
        assert!(parsed.require_api_key);
        assert!(parsed.pxpipe_enabled);
        assert!(parsed.pxpipe_auto_install);
        assert_eq!(parsed.pxpipe_min_chars, 25_000);
        assert_eq!(parsed.pxpipe_timeout_ms, 15_000);
        assert_eq!(parsed.fallback_strategy.as_deref(), Some("fill-first"));
        assert_eq!(parsed.sticky_round_robin_limit, Some(3));
        assert_eq!(parsed.combo_strategy.as_deref(), Some("fallback"));
        assert_eq!(parsed.combo_sticky_round_robin_limit, Some(1));
        let entry = parsed.combo_strategies.get("fast-pair").expect("entry");
        assert_eq!(entry.fallback_strategy.as_deref(), Some("fusion"));
        assert_eq!(entry.min_panel, Some(3));
    }

    #[test]
    fn a_settings_projection_without_the_routing_scalars_decodes_to_absence() {
        // A router whose /api/settings predates the writable scalars sends none of them:
        // absence must decode to None, not to a default that reads as the router's value
        // and would then be sent back on save.
        let parsed: SettingsView = serde_json::from_str(
            r#"{"requireApiKey":true,"pxpipeEnabled":true,"comboStrategies":{}}"#,
        )
        .expect("decodes");
        assert!(parsed.require_api_key);
        assert!(parsed.pxpipe_enabled);
        assert_eq!(
            parsed.pxpipe_min_chars, 0,
            "the store always sends the value"
        );
        assert_eq!(parsed.fallback_strategy, None);
        assert_eq!(parsed.sticky_round_robin_limit, None);
        assert_eq!(parsed.combo_strategy, None);
        assert_eq!(parsed.combo_sticky_round_robin_limit, None);
        assert!(parsed.combo_strategies.is_empty());
    }
}
