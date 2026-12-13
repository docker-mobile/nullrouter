use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::{
    api_keys::{ApiKeyRecord, migrate_legacy_records},
    provider_nodes::ProviderNode,
};

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("state lock is poisoned")]
    Poisoned,
    #[error("state io failed: {0}")]
    Io(#[from] std::io::Error),
    /// Encryption at rest could not be applied or reversed. Surfaced rather than folded into `Io`
    /// so an operator with a mismatched key gets the message that names the variable to fix.
    #[error(transparent)]
    AtRest(#[from] crate::at_rest::AtRestError),
    #[error("state json failed: {0}")]
    Json(#[from] serde_json::Error),
    #[error("secure random generation failed")]
    Random,
}

#[derive(Debug, Clone)]
pub struct StateStore {
    inner: Arc<StoreInner>,
}

#[derive(Debug)]
struct StoreInner {
    path: Option<PathBuf>,
    snapshot: RwLock<StateSnapshot>,
    #[cfg(test)]
    persist_pause: std::sync::Mutex<Option<Arc<PersistPause>>>,
    /// Serialises file snapshots independently of the in-memory state lock.
    ///
    /// A durable save and the background flush can otherwise write their snapshots out of order:
    /// flush clones A, durable writes newer B and clears `dirty`, then flush writes stale A after it.
    /// The process then believes B is durable while the disk contains A. Both persistence paths take
    /// this lock *before* the snapshot lock, so a flush cannot overtake a durable save and there is
    /// no inverse lock order to deadlock on.
    persist: std::sync::Mutex<()>,
    /// Set when the in-memory snapshot has changes not yet on disk.
    ///
    /// Every mutation used to serialise and write the whole state file inline — 490KB of JSON,
    /// twice per request, because round-robin credential selection advances a cursor and usage
    /// recording appends a row. Neither is worth a synchronous disk write on the request path.
    ///
    /// What is given up: a crash loses at most [`FLUSH_INTERVAL`] of writes. For the two hot
    /// mutations that is a round-robin cursor position (worthless) and usage rows (best-effort by
    /// construction — the runtime already logs and moves on when recording fails). Anything a user
    /// initiates, such as saving a connection, is flushed immediately by
    /// [`write_snapshot_durable`](StateStore::write_snapshot_durable).
    dirty: std::sync::atomic::AtomicBool,
}

/// How often the background flush writes a dirty snapshot to disk.
pub const FLUSH_INTERVAL: std::time::Duration = std::time::Duration::from_millis(250);

/// A deterministic persistence barrier for the lost-update regression test.
///
/// It is deliberately compiled only into the state crate's unit tests. The barrier pauses after
/// `write_snapshot` has acquired both production locks and reached `persist`; a deferred mutation
/// must therefore stay blocked until the durable snapshot reaches disk.
#[cfg(test)]
#[derive(Debug)]
struct PersistPause {
    started: std::sync::Barrier,
    resume: std::sync::Barrier,
}

#[cfg(test)]
impl PersistPause {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            started: std::sync::Barrier::new(2),
            resume: std::sync::Barrier::new(2),
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StateSnapshot {
    pub(crate) api_keys: Vec<ApiKeyRecord>,
    pub(crate) provider_connections: Vec<ProviderConnection>,
    #[serde(default)]
    pub(crate) provider_nodes: Vec<ProviderNode>,
    // `pub(crate)` so `with_snapshot` callers can project these without a clone. They were private
    // when every reader went through an accessor that cloned the whole snapshot.
    pub(crate) combos: Vec<Combo>,
    proxy_pools: Vec<ProxyPool>,
    pub(crate) settings: Settings,
    #[serde(default)]
    pub(crate) usage: crate::usage::UsageLog,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) pricing_overrides: crate::pricing::PricingCatalog,
    /// The translator inspector's saved panes, keyed by upstream's file name.
    ///
    /// Upstream writes these to `logs/translator/*` on the app's own working directory. They
    /// live in state here instead, because the API service that serves them has no writable
    /// directory of its own and, in a multi-service layout, no guarantee of sharing one with
    /// whoever reads them back.
    #[serde(default)]
    pub(crate) translator_logs: BTreeMap<String, String>,
    /// Model ids an operator has held back, keyed by provider alias.
    ///
    /// Persisted rather than kept per-process: disabling a model is a decision about the install, and
    /// one that came back on the next restart would be worse than not offering the control at all.
    #[serde(default)]
    pub(crate) disabled_models: BTreeMap<String, Vec<String>>,
    /// Models an operator has declared on a provider that does not advertise them.
    #[serde(default)]
    pub(crate) custom_models: Vec<CustomModel>,
    /// Alternative names for a model, as `alias -> model`.
    ///
    /// Keyed by alias because that is the direction every lookup goes: a request arrives naming the
    /// alias and has to resolve to the real model. One model may have several aliases.
    #[serde(default)]
    pub(crate) model_aliases: BTreeMap<String, String>,
    /// Accounts that can sign in to the dashboard.
    ///
    /// Empty on an install that has never created one, which is what keeps the legacy shared password
    /// working: there would otherwise be no way in after an upgrade.
    #[serde(default)]
    pub(crate) users: Vec<crate::users::UserRecord>,
}

/// A model an operator added by hand to a provider's catalogue.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CustomModel {
    pub provider_alias: String,
    pub id: String,
    /// Upstream's `type`, free-form: `chat`, `embedding`, and others appear in the wild.
    ///
    /// Renamed explicitly because `camelCase` would make this `modelType`, and the wire name a client
    /// sends is `type` -- a rename here is the difference between reading the field and silently
    /// defaulting it.
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub model_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConnection {
    pub id: String,
    pub provider: String,
    pub auth_type: String,
    pub name: String,
    pub priority: u32,
    pub is_active: bool,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub global_priority: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_specific_data: Option<BTreeMap<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    // ── runtime execution fields ──
    // Added for provider execution; all default so existing state files load
    // unchanged. Never returned by the public API surface.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// Last selection time, driving round-robin ordering.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<String>,
    /// Consecutive selections, for sticky round-robin.
    #[serde(default)]
    pub consecutive_use_count: u32,
    /// Exponential backoff level for quota errors.
    #[serde(default)]
    pub backoff_level: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<u16>,
    /// Per-model cooldown expiries (RFC3339). Upstream stores these as flat
    /// `modelLock_${model}` fields; a typed map is used here since this port
    /// owns its own state file. `__all` is the account-level lock.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub model_locks: BTreeMap<String, String>,
}

/// Account-level lock key (upstream `modelLock___all`).
pub(crate) const MODEL_LOCK_ALL: &str = "__all";

/// Per-pane cap on a saved translator log.
///
/// These hold whatever a user pasted into the inspector, including a full SSE capture. The
/// whole snapshot is read into memory and rewritten on every mutation, so an uncapped pane
/// would make one paste a permanent tax on every state write.
const MAX_TRANSLATOR_LOG_BYTES: usize = 1024 * 1024;

impl ProviderConnection {
    /// `true` when this connection is cooling down for `model`.
    ///
    /// The account-level lock applies to every model. Visible to `internal` so
    /// the routing-context projection can report cooldowns without copying the
    /// whole snapshot.
    pub(crate) fn is_locked(&self, model: Option<&str>, now_ms: u64) -> bool {
        let expiry = model
            .and_then(|model| self.model_locks.get(model))
            .or_else(|| self.model_locks.get(MODEL_LOCK_ALL));
        expiry
            .and_then(|expiry| iso_to_millis(expiry))
            .is_some_and(|expiry| expiry > now_ms)
    }

    /// Earliest still-active lock expiry, for retry hints.
    fn earliest_lock_ms(&self, now_ms: u64) -> Option<u64> {
        self.model_locks
            .values()
            .filter_map(|expiry| iso_to_millis(expiry))
            .filter(|expiry| *expiry > now_ms)
            .min()
    }
}

/// Account-selection strategy (upstream `settings.fallbackStrategy`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum FallbackStrategy {
    /// Lowest priority number first.
    #[default]
    FillFirst,
    /// Rotate, sticking with an account for a bounded number of calls.
    RoundRobin,
}

/// Inputs for [`StateStore::select_connection`].
#[derive(Debug)]
pub(crate) struct SelectConnectionRequest<'a> {
    pub provider: &'a str,
    /// Model being requested, for per-model cooldowns.
    pub model: Option<&'a str>,
    /// Connections already tried and failed in this request.
    pub exclude: &'a [String],
    /// Pin to this connection when it is available, skipping the strategy.
    ///
    /// Async video jobs are account-bound upstream: the account that created a job
    /// is the only one that can poll it, so the client echoes the creating
    /// connection back and selection must honour it.
    pub preferred: Option<&'a str>,
    pub strategy: FallbackStrategy,
    pub sticky_limit: u32,
}

/// Outcome of a selection attempt.
#[derive(Debug)]
pub(crate) enum ConnectionSelection {
    Selected(Box<ProviderConnection>),
    /// No active connection exists for this provider at all.
    NoCredentials,
    /// Every connection is cooling down; retry is possible later.
    AllRateLimited {
        retry_at_ms: u64,
        last_error: Option<String>,
        last_error_code: Option<u16>,
    },
    /// Every connection was already tried in this request.
    Exhausted,
}

/// Inputs for [`StateStore::mark_connection_unavailable`].
#[derive(Debug)]
pub(crate) struct MarkUnavailableRequest<'a> {
    pub connection_id: &'a str,
    pub model: Option<&'a str>,
    pub status: u16,
    pub reason: &'a str,
    pub cooldown_ms: u64,
    pub backoff_level: Option<u32>,
}

/// Refreshed OAuth credentials to persist.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CredentialUpdate {
    #[serde(default)]
    pub access_token: Option<String>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
    /// Keys to merge into the connection's settings, not replace them with.
    ///
    /// A refresh carries `lastRefreshAt` and sometimes an `idToken`. Replacing the
    /// whole map would drop the connection's `baseUrl`, region, and proxy
    /// configuration on the first token rotation.
    #[serde(default)]
    pub provider_specific_data: Option<BTreeMap<String, Value>>,
}

/// Milliseconds since the Unix epoch.
pub(crate) fn now_millis() -> u64 {
    u64::try_from(current_millis()).unwrap_or(u64::MAX)
}

/// Current time in this store's timestamp format.
fn now_iso() -> String {
    timestamp()
}

/// Format epoch millis using this store's `unix-ms:` timestamp convention.
fn millis_to_iso(millis: u64) -> String {
    format!("unix-ms:{millis}")
}

/// Parse a stored timestamp back to epoch millis.
///
/// Accepts this store's `unix-ms:` form and a bare integer, so timestamps
/// written by an older build still parse.
fn iso_to_millis(value: &str) -> Option<u64> {
    value
        .strip_prefix("unix-ms:")
        .unwrap_or(value)
        .trim()
        .parse::<u64>()
        .ok()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Combo {
    pub id: String,
    pub name: String,
    pub kind: Option<String>,
    pub models: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProxyPool {
    pub id: String,
    pub name: String,
    pub proxy_url: String,
    pub no_proxy: String,
    #[serde(rename = "type")]
    pub proxy_type: String,
    pub is_active: bool,
    pub strict_proxy: bool,
    pub test_status: String,
    pub last_tested_at: Option<String>,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Settings {
    pub tunnel_dashboard_access: bool,
    pub tunnel_url: String,
    pub tailscale_url: String,
    #[serde(default)]
    pub outbound_proxy_enabled: bool,
    #[serde(default)]
    pub outbound_proxy_url: String,
    #[serde(default)]
    pub outbound_no_proxy: String,
    // ── OIDC dashboard login ──
    // All default so a state file written before these existed still loads.
    // Empty means "not configured"; normalisation of scopes and the login label
    // happens in `nullrouter-auth`, which owns the flow.
    #[serde(default)]
    pub oidc_issuer_url: String,
    #[serde(default)]
    pub oidc_client_id: String,
    /// Secret. Never leaves this service through the public API — `SettingsView`
    /// reports only `oidcClientSecretSet`.
    #[serde(default)]
    pub oidc_client_secret: String,
    #[serde(default)]
    pub oidc_scopes: String,
    #[serde(default)]
    pub oidc_login_label: String,
    // ── SAML dashboard login ──
    #[serde(default)]
    pub saml_entry_point: String,
    #[serde(default)]
    pub saml_issuer: String,
    /// The IdP's X.509 signing certificate. Held to the same discipline as
    /// `oidc_client_secret`: `SettingsView` reports only `samlCertSet`.
    #[serde(default)]
    pub saml_cert: String,
    #[serde(default)]
    pub saml_attribute_email: String,
    #[serde(default)]
    pub saml_attribute_name: String,
    // ── PXPIPE token saver ──
    // Read by the runtime through `/internal/v1/routing-context`, and reported on
    // the public `/api/settings` as upstream reports them: the dashboard's Token
    // Saver page is the only place they are set.
    /// Whether bulky Claude-format context is rendered to images before dispatch.
    ///
    /// Off by default, as upstream: it changes what the provider is sent, and a
    /// token saver that turns itself on is not one a user chose.
    #[serde(default)]
    pub pxpipe_enabled: bool,
    /// Whether a missing package may be installed on demand.
    #[serde(default = "default_true")]
    pub pxpipe_auto_install: bool,
    /// Body size below which compression is not attempted (0 = the default).
    #[serde(default = "default_pxpipe_min_chars")]
    pub pxpipe_min_chars: u64,
    /// Budget for one transform (0 = the default).
    #[serde(default = "default_pxpipe_timeout_ms")]
    pub pxpipe_timeout_ms: u64,
    // ── routing settings ──
    // Reported on — and writable through — the public `/api/settings`, and read
    // by the runtime through `/internal/v1/routing-context`.
    /// `fill-first` (default) or `round-robin`.
    #[serde(default = "default_fallback_strategy")]
    pub fallback_strategy: String,
    /// Calls to keep on one account before rotating (upstream default 3).
    #[serde(default = "default_sticky_limit")]
    pub sticky_round_robin_limit: u32,
    /// How a combo picks among its models: `fallback` (default), `round-robin`,
    /// or `fusion`.
    ///
    /// Distinct from [`Self::fallback_strategy`], which chooses among *accounts*
    /// for one model. A combo chooses among *models*.
    #[serde(default = "default_combo_strategy")]
    pub combo_strategy: String,
    /// Requests to keep on one combo model before rotating (upstream default 1).
    #[serde(default = "default_combo_sticky_limit")]
    pub combo_sticky_round_robin_limit: u32,
    /// Per-combo strategy overrides, keyed by the combo's own name.
    ///
    /// Upstream `settings.comboStrategies`. A combo with no entry uses
    /// [`Self::combo_strategy`]; an entry overrides it for that combo alone, and may
    /// also carry fusion tuning. Upstream's dashboard prunes an entry back to nothing
    /// when it returns to the default, so an absent key and a key naming the default
    /// mean the same thing.
    #[serde(default)]
    pub combo_strategies: BTreeMap<String, ComboStrategyOverride>,
    /// Require a managed API key on `/v1` calls.
    #[serde(default)]
    pub require_api_key: bool,
    // ── auth service knobs ──
    // Read by `nullrouter-auth` through `/internal/v1/auth-settings`, and reported on
    // the public `/api/settings`. 0/unset falls back to the env var, then the boot
    // constant, so a deployment configured by environment keeps working until a value
    // is saved here. All default so a state file written before these existed loads.
    /// Dashboard session lifetime in seconds (0 = the env var, else 86400).
    #[serde(default)]
    pub auth_session_ttl_seconds: u64,
    /// Failed sign-ins before a lockout (0 = the env var, else 5).
    #[serde(default)]
    pub auth_lockout_threshold: u32,
    /// Sliding window that counts lockout failures, in seconds (0 = the env var, else 900).
    #[serde(default)]
    pub auth_lockout_window_seconds: u64,
    /// How long a lockout lasts, in seconds (0 = the env var, else 900).
    #[serde(default)]
    pub auth_lockout_duration_seconds: u64,
    /// Distinct peers the lockout tracks (0 = the env var, else 4096).
    #[serde(default)]
    pub auth_lockout_capacity: u64,
    /// Whether the session cookie is marked `Secure`.
    ///
    /// `None` keeps the production guard: the boot value, which defaults to secure
    /// under `NULLROUTER_ENV=production`. An explicit `true`/`false` overrides it.
    #[serde(default)]
    pub auth_secure_cookie: Option<bool>,
    /// The origin used to build OIDC redirect URIs and the SAML ACS URL
    /// (empty = unset; the env var or the request's own host decides).
    #[serde(default)]
    pub auth_public_origin: String,
    // ── edge knobs ──
    // Read by `nullrouter-gateway` through `/internal/v1/settings`, with the same
    // fallback semantics: 0 falls back to the env var, then "off".
    /// Control-plane requests per second on `/api/*` (0 = the env var, else off).
    #[serde(default)]
    pub api_rate_limit_per_second: f64,
    /// Requests one caller may spend at once on `/api/*` (0 = one second's worth of the rate).
    #[serde(default)]
    pub api_rate_limit_burst: f64,
    // ── execution knobs ──
    // Read by the runtime through `/internal/v1/routing-context`, with the same
    // fallback semantics: 0 falls back to the boot constant.
    /// Timeout for one provider call, milliseconds (0 = the boot constant 60000).
    #[serde(default)]
    pub exec_connect_timeout_ms: u64,
    /// Timeout for one token exchange, milliseconds (0 = the boot constant 30000).
    #[serde(default)]
    pub exec_refresh_timeout_ms: u64,
    /// Delay between same-URL retries, milliseconds (0 = the boot constant 2000).
    #[serde(default)]
    pub exec_retry_delay_ms: u64,
    /// Same-URL retries allowed on a 502 (0 = the boot constant 3).
    #[serde(default)]
    pub exec_retry_502_max: u32,
    /// Delay between 502 retries, milliseconds (0 = the boot constant 3000).
    #[serde(default)]
    pub exec_retry_502_delay_ms: u64,
    /// Same-URL retries allowed on a 503 (0 = the boot constant 3).
    #[serde(default)]
    pub exec_retry_503_max: u32,
    /// Delay between 503 retries, milliseconds (0 = the boot constant 2000).
    #[serde(default)]
    pub exec_retry_503_delay_ms: u64,
    /// Same-URL retries allowed on a 504 (0 = the boot constant 2).
    #[serde(default)]
    pub exec_retry_504_max: u32,
    /// Delay between 504 retries, milliseconds (0 = the boot constant 3000).
    #[serde(default)]
    pub exec_retry_504_delay_ms: u64,
    /// Exponential backoff base for quota cooldowns, milliseconds (0 = the boot constant 2000).
    #[serde(default)]
    pub exec_backoff_base_ms: u64,
    /// Backoff ceiling, milliseconds (0 = the boot constant 300000).
    #[serde(default)]
    pub exec_backoff_max_ms: u64,
    /// Highest backoff level tracked (0 = the boot constant 15).
    #[serde(default)]
    pub exec_backoff_level: u32,
    /// Cooldown for transient/unmatched errors, milliseconds (0 = the boot constant 30000).
    #[serde(default)]
    pub exec_transient_timeout_ms: u64,
    /// How long to wait for one model probe, milliseconds (0 = the boot constant 5000).
    #[serde(default)]
    pub exec_probe_ttl_ms: u64,
    /// How long a probe result is reused, milliseconds (0 = the boot constant 300000).
    #[serde(default)]
    pub exec_probe_max_age_ms: u64,
}

/// The public `/api/settings` projection.
///
/// Separate from [`Settings`] so the persisted shape and the wire shape can
/// differ: the view reports the two secrets as `...Set` booleans and carries
/// nothing else the store does not.
///
/// Secrets are never projected. `oidc_client_secret` and `saml_cert` are
/// reported as the booleans `oidcClientSecretSet` / `samlCertSet`, the same
/// discipline `ProviderConnection::public` applies to provider API keys: the
/// dashboard can render "configured" without the value crossing the wire.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SettingsView {
    /// Whether `/v1` requires a managed API key.
    ///
    /// Reported because it is now writable: a dashboard toggle needs to render its current state,
    /// and upstream's `GET /api/settings` returns every setting except the password hash and the
    /// OIDC client secret. Not a secret — it says whether a gate is on, not what opens it.
    pub require_api_key: bool,
    pub tunnel_dashboard_access: bool,
    pub tunnel_url: String,
    pub tailscale_url: String,
    pub outbound_proxy_enabled: bool,
    pub outbound_proxy_url: String,
    pub outbound_no_proxy: String,
    pub oidc_issuer_url: String,
    pub oidc_client_id: String,
    pub oidc_client_secret_set: bool,
    pub oidc_scopes: String,
    pub oidc_login_label: String,
    pub saml_entry_point: String,
    pub saml_issuer: String,
    pub saml_cert_set: bool,
    pub saml_attribute_email: String,
    pub saml_attribute_name: String,
    pub pxpipe_enabled: bool,
    pub pxpipe_auto_install: bool,
    pub pxpipe_min_chars: u64,
    pub pxpipe_timeout_ms: u64,
    /// `fill-first` (default) or `round-robin`.
    pub fallback_strategy: String,
    /// Calls to keep on one account before rotating (upstream default 3).
    pub sticky_round_robin_limit: u32,
    /// How a combo picks among its models: `fallback` (default), `round-robin`,
    /// or `fusion`.
    ///
    /// Distinct from `fallback_strategy`, which chooses among *accounts* for one
    /// model; a combo chooses among *models*.
    pub combo_strategy: String,
    /// Requests to keep on one combo model before rotating (upstream default 1).
    pub combo_sticky_round_robin_limit: u32,
    /// Per-combo strategy overrides, as upstream reports them on `/api/settings`.
    pub combo_strategies: BTreeMap<String, ComboStrategyOverride>,
    // ── auth service knobs ──
    /// Dashboard session lifetime in seconds (0 = inherit the env var or 86400).
    pub auth_session_ttl_seconds: u64,
    /// Failed sign-ins before a lockout (0 = inherit).
    pub auth_lockout_threshold: u32,
    /// Sliding window that counts lockout failures, in seconds (0 = inherit).
    pub auth_lockout_window_seconds: u64,
    /// How long a lockout lasts, in seconds (0 = inherit).
    pub auth_lockout_duration_seconds: u64,
    /// Distinct peers the lockout tracks (0 = inherit).
    pub auth_lockout_capacity: u64,
    /// `null` keeps the production guard; an explicit `true`/`false` overrides it.
    pub auth_secure_cookie: Option<bool>,
    /// The origin used to build redirect URIs (empty = unset).
    pub auth_public_origin: String,
    // ── edge + execution knobs ──
    /// Control-plane requests per second on `/api/*` (0 = off, unless the env var is set).
    pub api_rate_limit_per_second: f64,
    /// Requests one caller may spend at once (0 = one second's worth of the rate).
    pub api_rate_limit_burst: f64,
    /// Per-request provider timeout, milliseconds (0 = the boot constant).
    pub exec_connect_timeout_ms: u64,
    pub exec_refresh_timeout_ms: u64,
    pub exec_retry_delay_ms: u64,
    pub exec_retry_502_max: u32,
    pub exec_retry_502_delay_ms: u64,
    pub exec_retry_503_max: u32,
    pub exec_retry_503_delay_ms: u64,
    pub exec_retry_504_max: u32,
    pub exec_retry_504_delay_ms: u64,
    pub exec_backoff_base_ms: u64,
    pub exec_backoff_max_ms: u64,
    pub exec_backoff_level: u32,
    pub exec_transient_timeout_ms: u64,
    pub exec_probe_ttl_ms: u64,
    pub exec_probe_max_age_ms: u64,
}

impl From<Settings> for SettingsView {
    fn from(settings: Settings) -> Self {
        Self {
            require_api_key: settings.require_api_key,
            tunnel_dashboard_access: settings.tunnel_dashboard_access,
            tunnel_url: settings.tunnel_url,
            tailscale_url: settings.tailscale_url,
            outbound_proxy_enabled: settings.outbound_proxy_enabled,
            outbound_proxy_url: settings.outbound_proxy_url,
            outbound_no_proxy: settings.outbound_no_proxy,
            oidc_issuer_url: settings.oidc_issuer_url,
            oidc_client_id: settings.oidc_client_id,
            oidc_client_secret_set: !settings.oidc_client_secret.is_empty(),
            oidc_scopes: settings.oidc_scopes,
            oidc_login_label: settings.oidc_login_label,
            saml_entry_point: settings.saml_entry_point,
            saml_issuer: settings.saml_issuer,
            saml_cert_set: !settings.saml_cert.is_empty(),
            saml_attribute_email: settings.saml_attribute_email,
            saml_attribute_name: settings.saml_attribute_name,
            pxpipe_enabled: settings.pxpipe_enabled,
            pxpipe_auto_install: settings.pxpipe_auto_install,
            pxpipe_min_chars: settings.pxpipe_min_chars,
            pxpipe_timeout_ms: settings.pxpipe_timeout_ms,
            fallback_strategy: settings.fallback_strategy,
            sticky_round_robin_limit: settings.sticky_round_robin_limit,
            combo_strategy: settings.combo_strategy,
            combo_sticky_round_robin_limit: settings.combo_sticky_round_robin_limit,
            combo_strategies: settings.combo_strategies,
            auth_session_ttl_seconds: settings.auth_session_ttl_seconds,
            auth_lockout_threshold: settings.auth_lockout_threshold,
            auth_lockout_window_seconds: settings.auth_lockout_window_seconds,
            auth_lockout_duration_seconds: settings.auth_lockout_duration_seconds,
            auth_lockout_capacity: settings.auth_lockout_capacity,
            auth_secure_cookie: settings.auth_secure_cookie,
            auth_public_origin: settings.auth_public_origin,
            api_rate_limit_per_second: settings.api_rate_limit_per_second,
            api_rate_limit_burst: settings.api_rate_limit_burst,
            exec_connect_timeout_ms: settings.exec_connect_timeout_ms,
            exec_refresh_timeout_ms: settings.exec_refresh_timeout_ms,
            exec_retry_delay_ms: settings.exec_retry_delay_ms,
            exec_retry_502_max: settings.exec_retry_502_max,
            exec_retry_502_delay_ms: settings.exec_retry_502_delay_ms,
            exec_retry_503_max: settings.exec_retry_503_max,
            exec_retry_503_delay_ms: settings.exec_retry_503_delay_ms,
            exec_retry_504_max: settings.exec_retry_504_max,
            exec_retry_504_delay_ms: settings.exec_retry_504_delay_ms,
            exec_backoff_base_ms: settings.exec_backoff_base_ms,
            exec_backoff_max_ms: settings.exec_backoff_max_ms,
            exec_backoff_level: settings.exec_backoff_level,
            exec_transient_timeout_ms: settings.exec_transient_timeout_ms,
            exec_probe_ttl_ms: settings.exec_probe_ttl_ms,
            exec_probe_max_age_ms: settings.exec_probe_max_age_ms,
        }
    }
}

/// One combo's strategy override.
///
/// Every field is optional: upstream writes only what the user changed, and a patch
/// that leaves fusion tuning alone must not reset it to the defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ComboStrategyOverride {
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

const fn default_true() -> bool {
    true
}

/// Upstream's `pxpipeMinChars` default.
const fn default_pxpipe_min_chars() -> u64 {
    25_000
}

/// Upstream's `pxpipeTimeoutMs` default.
const fn default_pxpipe_timeout_ms() -> u64 {
    15_000
}

fn default_fallback_strategy() -> String {
    "fill-first".to_owned()
}

const fn default_sticky_limit() -> u32 {
    3
}

fn default_combo_strategy() -> String {
    "fallback".to_owned()
}

/// Upstream's `comboStickyRoundRobinLimit` default: switch model every request.
const fn default_combo_sticky_limit() -> u32 {
    1
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            tunnel_dashboard_access: false,
            tunnel_url: String::new(),
            tailscale_url: String::new(),
            outbound_proxy_enabled: false,
            outbound_proxy_url: String::new(),
            outbound_no_proxy: String::new(),
            oidc_issuer_url: String::new(),
            oidc_client_id: String::new(),
            oidc_client_secret: String::new(),
            oidc_scopes: String::new(),
            oidc_login_label: String::new(),
            saml_entry_point: String::new(),
            saml_issuer: String::new(),
            saml_cert: String::new(),
            saml_attribute_email: String::new(),
            saml_attribute_name: String::new(),
            pxpipe_enabled: false,
            pxpipe_auto_install: default_true(),
            pxpipe_min_chars: default_pxpipe_min_chars(),
            pxpipe_timeout_ms: default_pxpipe_timeout_ms(),
            fallback_strategy: default_fallback_strategy(),
            sticky_round_robin_limit: default_sticky_limit(),
            combo_strategy: default_combo_strategy(),
            combo_sticky_round_robin_limit: default_combo_sticky_limit(),
            combo_strategies: BTreeMap::new(),
            require_api_key: false,
            // Every knob below defaults to unset, and a consumer falls back to its
            // env var, then its boot constant — the fallback each field documents.
            auth_session_ttl_seconds: 0,
            auth_lockout_threshold: 0,
            auth_lockout_window_seconds: 0,
            auth_lockout_duration_seconds: 0,
            auth_lockout_capacity: 0,
            auth_secure_cookie: None,
            auth_public_origin: String::new(),
            api_rate_limit_per_second: 0.0,
            api_rate_limit_burst: 0.0,
            exec_connect_timeout_ms: 0,
            exec_refresh_timeout_ms: 0,
            exec_retry_delay_ms: 0,
            exec_retry_502_max: 0,
            exec_retry_502_delay_ms: 0,
            exec_retry_503_max: 0,
            exec_retry_503_delay_ms: 0,
            exec_retry_504_max: 0,
            exec_retry_504_delay_ms: 0,
            exec_backoff_base_ms: 0,
            exec_backoff_max_ms: 0,
            exec_backoff_level: 0,
            exec_transient_timeout_ms: 0,
            exec_probe_ttl_ms: 0,
            exec_probe_max_age_ms: 0,
        }
    }
}

impl StateStore {
    pub fn memory() -> Self {
        Self::from_snapshot(None, StateSnapshot::default())
    }

    pub fn file(path: &Path) -> Result<Self, StoreError> {
        let mut snapshot = if path.exists() {
            let bytes = std::fs::read(path)?;
            // Decrypted only when the bytes are actually ciphertext, decided by the file's own magic
            // prefix rather than by whether a key happens to be configured. That is what lets an
            // existing cleartext deployment set a key and have its next save encrypt the file, with
            // no migration step and no flag day.
            let plain = crate::at_rest::open(&bytes)?;
            serde_json::from_slice(&plain)?
        } else {
            StateSnapshot::default()
        };
        let migrated = migrate_legacy_records(&mut snapshot.api_keys);
        let store = Self::from_snapshot(Some(path.to_owned()), snapshot.clone());
        if migrated {
            store.persist(&snapshot)?;
        }
        Ok(store)
    }

    fn from_snapshot(path: Option<PathBuf>, snapshot: StateSnapshot) -> Self {
        Self {
            inner: Arc::new(StoreInner {
                path,
                snapshot: RwLock::new(snapshot),
                #[cfg(test)]
                persist_pause: std::sync::Mutex::new(None),
                persist: std::sync::Mutex::new(()),
                dirty: std::sync::atomic::AtomicBool::new(false),
            }),
        }
    }

    pub(crate) fn health(&self) -> Result<serde_json::Value, StoreError> {
        // Counts only, so there is no reason to clone anything: `/health` is polled by supervisors
        // and was cloning the entire state, usage log included, to report six integers.
        self.with_snapshot(|snapshot| {
            serde_json::json!({
                "ok": true,
                "service": crate::SERVICE_NAME,
                "keys": snapshot.api_keys.len(),
                "connections": snapshot.provider_connections.len(),
                "providerNodes": snapshot.provider_nodes.len(),
                "combos": snapshot.combos.len(),
                "proxyPools": snapshot.proxy_pools.len(),
            })
        })
    }

    pub(crate) fn list_connections(&self) -> Result<Vec<ProviderConnection>, StoreError> {
        let mut connections = self.with_snapshot(|snapshot| {
            snapshot
                .provider_connections
                .iter()
                .cloned()
                .map(ProviderConnection::public)
                .collect::<Vec<_>>()
        })?;
        connections.sort_by_key(|connection| connection.priority);
        Ok(connections)
    }

    /// One saved translator pane, if it has been written.
    pub(crate) fn translator_log(&self, file: &str) -> Result<Option<String>, StoreError> {
        Ok(self.read_snapshot()?.translator_logs.get(file).cloned())
    }

    /// Save one translator pane.
    ///
    /// Size-capped per pane. These hold whatever the user pasted into the inspector, and a
    /// 2000-frame SSE capture pasted into a pane would otherwise be persisted in full and
    /// reloaded into memory on every state read.
    pub(crate) fn save_translator_log(&self, file: &str, content: &str) -> Result<(), StoreError> {
        let trimmed = if content.len() > MAX_TRANSLATOR_LOG_BYTES {
            let mut end = MAX_TRANSLATOR_LOG_BYTES;
            while end > 0 && !content.is_char_boundary(end) {
                end -= 1;
            }
            let mut capped = content.get(..end).unwrap_or_default().to_owned();
            capped.push_str("\n… truncated by nullrouter-state at 1 MiB");
            capped
        } else {
            content.to_owned()
        };
        self.write_snapshot(|snapshot| {
            snapshot.translator_logs.insert(file.to_owned(), trimmed);
        })
    }

    /// Active connections **with their secrets**, for the internal probe-targets route.
    ///
    /// [`Self::list_connections`] redacts via [`ProviderConnection::public`], which is the
    /// right default and is why this needs its own name: a probe has to present the same
    /// credentials a completion would, or it reports a model list the router cannot then
    /// use. Named so that a reader can see at the call site that secrets are leaving the
    /// store, and reachable only under `/internal/*`, which the gateway always refuses.
    ///
    /// Takes a read lock only — unlike credential *selection*, which writes `lastUsedAt`
    /// to advance round-robin. Probing must not move that cursor: listing models would
    /// otherwise change which connection the next real request uses.
    pub(crate) fn list_connections_with_secrets(
        &self,
    ) -> Result<Vec<ProviderConnection>, StoreError> {
        // Filter under the lock so only the active connections are cloned, and the usage log is
        // not cloned at all.
        let mut connections = self.with_snapshot(|snapshot| {
            snapshot
                .provider_connections
                .iter()
                .filter(|connection| connection.is_active)
                .cloned()
                .collect::<Vec<_>>()
        })?;
        connections.sort_by_key(|connection| connection.priority);
        Ok(connections)
    }

    pub(crate) fn get_connection(
        &self,
        id: &str,
    ) -> Result<Option<ProviderConnection>, StoreError> {
        Ok(self
            .read_snapshot()?
            .provider_connections
            .into_iter()
            .find(|connection| connection.id == id)
            .map(ProviderConnection::public))
    }

    pub(crate) fn create_connection(
        &self,
        mut request: ProviderConnectionInput,
    ) -> Result<ProviderConnection, StoreError> {
        self.write_snapshot(|snapshot| {
            let now = timestamp();
            let provider_count = snapshot
                .provider_connections
                .iter()
                .filter(|connection| connection.provider == request.provider)
                .count();
            let priority = request
                .priority
                .take()
                .unwrap_or_else(|| u32::try_from(provider_count + 1).unwrap_or(u32::MAX));
            let id = next_id("conn", snapshot.provider_connections.len());
            let connection = ProviderConnection {
                id,
                provider: request.provider,
                auth_type: request.auth_type.unwrap_or_else(|| "apikey".to_owned()),
                name: request.name,
                priority,
                is_active: request.is_active.unwrap_or(true),
                created_at: now.clone(),
                updated_at: now,
                email: request.email,
                global_priority: request.global_priority,
                default_model: request.default_model,
                test_status: request.test_status.or_else(|| Some("unknown".to_owned())),
                last_error: request.last_error,
                last_error_at: request.last_error_at,
                provider_specific_data: request.provider_specific_data,
                api_key: request.api_key,
                access_token: request.access_token,
                refresh_token: request.refresh_token,
                expires_at: request.expires_at,
                last_used_at: None,
                consecutive_use_count: 0,
                backoff_level: 0,
                error_code: None,
                model_locks: BTreeMap::new(),
            };
            if let Some(existing) = snapshot.provider_connections.iter_mut().find(|existing| {
                existing.provider == connection.provider
                    && existing.auth_type == "apikey"
                    && existing.name == connection.name
            }) {
                let updated = merge_connection(existing.clone(), connection);
                *existing = updated.clone();
                return updated.public();
            }
            snapshot.provider_connections.push(connection.clone());
            connection.public()
        })
    }

    pub(crate) fn update_connection(
        &self,
        id: &str,
        input: ProviderConnectionUpdate,
    ) -> Result<Option<ProviderConnection>, StoreError> {
        self.write_snapshot(|snapshot| {
            let connection = snapshot
                .provider_connections
                .iter_mut()
                .find(|connection| connection.id == id)?;
            if let Some(name) = input.name {
                connection.name = name;
            }
            if let Some(priority) = input.priority {
                connection.priority = priority;
            }
            if let Some(global_priority) = input.global_priority {
                connection.global_priority = Some(global_priority);
            }
            if let Some(default_model) = input.default_model {
                connection.default_model = Some(default_model);
            }
            if let Some(is_active) = input.is_active {
                connection.is_active = is_active;
            }
            if let Some(api_key) = input.api_key {
                connection.api_key = Some(api_key);
            }
            if let Some(test_status) = input.test_status {
                connection.test_status = Some(test_status);
            }
            if let Some(last_error) = input.last_error {
                connection.last_error = Some(last_error);
            }
            if let Some(last_error_at) = input.last_error_at {
                connection.last_error_at = Some(last_error_at);
            }
            if let Some(provider_specific_data) = input.provider_specific_data {
                connection.provider_specific_data = Some(provider_specific_data);
            }
            connection.updated_at = timestamp();
            Some(connection.clone().public())
        })
    }

    pub(crate) fn delete_connection(&self, id: &str) -> Result<bool, StoreError> {
        self.write_snapshot(|snapshot| {
            let original_len = snapshot.provider_connections.len();
            snapshot
                .provider_connections
                .retain(|connection| connection.id != id);
            snapshot.provider_connections.len() != original_len
        })
    }

    pub(crate) fn proxy_pool_exists(&self, id: &str) -> Result<bool, StoreError> {
        Ok(self
            .read_snapshot()?
            .proxy_pools
            .iter()
            .any(|pool| pool.id == id))
    }

    pub(crate) fn list_combos(&self) -> Result<Vec<Combo>, StoreError> {
        self.with_snapshot(|snapshot| snapshot.combos.clone())
    }

    pub(crate) fn get_combo(&self, id: &str) -> Result<Option<Combo>, StoreError> {
        self.with_snapshot(|snapshot| snapshot.combos.iter().find(|combo| combo.id == id).cloned())
    }

    pub(crate) fn combo_name_exists(
        &self,
        name: &str,
        except_id: Option<&str>,
    ) -> Result<bool, StoreError> {
        Ok(self.read_snapshot()?.combos.iter().any(|combo| {
            combo.name == name && except_id.is_none_or(|except_id| combo.id != except_id)
        }))
    }

    pub(crate) fn create_combo(
        &self,
        name: String,
        kind: Option<String>,
        models: Vec<String>,
    ) -> Result<Combo, StoreError> {
        self.write_snapshot(|snapshot| {
            let now = timestamp();
            let combo = Combo {
                id: next_combo_id(&snapshot.combos),
                name,
                kind,
                models,
                created_at: now.clone(),
                updated_at: now,
            };
            snapshot.combos.push(combo.clone());
            combo
        })
    }

    pub(crate) fn update_combo(
        &self,
        id: &str,
        update: ComboUpdate,
    ) -> Result<Option<Combo>, StoreError> {
        self.write_snapshot(|snapshot| {
            let combo = snapshot.combos.iter_mut().find(|combo| combo.id == id)?;
            if let Some(name) = update.name {
                combo.name = name;
            }
            if update.kind_set {
                combo.kind = update.kind;
            }
            if let Some(models) = update.models {
                combo.models = models;
            }
            combo.updated_at = timestamp();
            Some(combo.clone())
        })
    }

    pub(crate) fn delete_combo(&self, id: &str) -> Result<bool, StoreError> {
        self.write_snapshot(|snapshot| {
            let original_len = snapshot.combos.len();
            snapshot.combos.retain(|combo| combo.id != id);
            snapshot.combos.len() != original_len
        })
    }

    /// Every provider's held-back model ids.
    pub(crate) fn disabled_models(&self) -> Result<BTreeMap<String, Vec<String>>, StoreError> {
        self.with_snapshot(|snapshot| snapshot.disabled_models.clone())
    }

    /// One provider's held-back model ids, empty when it has none.
    pub(crate) fn disabled_models_for(
        &self,
        provider_alias: &str,
    ) -> Result<Vec<String>, StoreError> {
        self.with_snapshot(|snapshot| {
            snapshot
                .disabled_models
                .get(provider_alias)
                .cloned()
                .unwrap_or_default()
        })
    }

    /// Replace one provider's held-back set.
    ///
    /// A replace rather than a merge, because the caller sends the whole set: with a merge there
    /// would be no way to re-enable a model except by naming it in a separate delete, and the UI
    /// edits the list as a list.
    ///
    /// An empty list removes the key instead of storing an empty vector, so a provider with nothing
    /// disabled does not appear in the map at all -- the same shape it had before it was ever set.
    pub(crate) fn set_disabled_models(
        &self,
        provider_alias: &str,
        ids: Vec<String>,
    ) -> Result<Vec<String>, StoreError> {
        self.write_snapshot(|snapshot| {
            let mut ids: Vec<String> = ids
                .into_iter()
                .map(|id| id.trim().to_owned())
                .filter(|id| !id.is_empty())
                .collect();
            ids.sort();
            ids.dedup();
            if ids.is_empty() {
                snapshot.disabled_models.remove(provider_alias);
            } else {
                snapshot
                    .disabled_models
                    .insert(provider_alias.to_owned(), ids.clone());
            }
            ids
        })
    }

    /// Re-enable everything for one provider. `false` when it had nothing disabled.
    pub(crate) fn clear_disabled_models(&self, provider_alias: &str) -> Result<bool, StoreError> {
        self.write_snapshot(|snapshot| snapshot.disabled_models.remove(provider_alias).is_some())
    }

    pub(crate) fn custom_models(&self) -> Result<Vec<CustomModel>, StoreError> {
        self.with_snapshot(|snapshot| snapshot.custom_models.clone())
    }

    /// Add a model, or update the one already at this `(provider_alias, id)`.
    ///
    /// Returns whether a new entry was added, which is what upstream's `added` field reports. The
    /// pair is the identity: the same id on two providers is two different models, and re-adding the
    /// same pair with a new name is an edit rather than a duplicate.
    pub(crate) fn add_custom_model(
        &self,
        provider_alias: String,
        id: String,
        model_type: Option<String>,
        name: Option<String>,
    ) -> Result<(CustomModel, bool), StoreError> {
        self.write_snapshot(|snapshot| {
            let existing = snapshot
                .custom_models
                .iter_mut()
                .find(|model| model.provider_alias == provider_alias && model.id == id);
            if let Some(model) = existing {
                model.model_type = model_type;
                model.name = name;
                return (model.clone(), false);
            }
            let model = CustomModel {
                provider_alias,
                id,
                model_type,
                name,
                created_at: timestamp(),
            };
            snapshot.custom_models.push(model.clone());
            (model, true)
        })
    }

    /// Remove one model. `false` when the pair was not present.
    pub(crate) fn delete_custom_model(
        &self,
        provider_alias: &str,
        id: &str,
    ) -> Result<bool, StoreError> {
        self.write_snapshot(|snapshot| {
            let before = snapshot.custom_models.len();
            snapshot
                .custom_models
                .retain(|model| !(model.provider_alias == provider_alias && model.id == id));
            snapshot.custom_models.len() != before
        })
    }

    pub(crate) fn model_aliases(&self) -> Result<BTreeMap<String, String>, StoreError> {
        self.with_snapshot(|snapshot| snapshot.model_aliases.clone())
    }

    /// Point `alias` at `model`, replacing any earlier target.
    pub(crate) fn set_model_alias(&self, alias: String, model: String) -> Result<(), StoreError> {
        self.write_snapshot(|snapshot| {
            snapshot.model_aliases.insert(alias, model);
        })
    }

    /// Remove one alias. `false` when it was not set.
    pub(crate) fn delete_model_alias(&self, alias: &str) -> Result<bool, StoreError> {
        self.write_snapshot(|snapshot| snapshot.model_aliases.remove(alias).is_some())
    }

    pub(crate) fn list_proxy_pools(
        &self,
        is_active: Option<bool>,
        include_usage: bool,
    ) -> Result<Vec<Value>, StoreError> {
        let snapshot = self.read_snapshot()?;
        let mut pools = snapshot.proxy_pools;
        pools.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
        let values = pools
            .into_iter()
            .filter(|pool| is_active.is_none_or(|is_active| pool.is_active == is_active))
            .map(|pool| {
                let mut value = serde_json::to_value(&pool).unwrap_or(Value::Null);
                if include_usage {
                    let count = bound_connection_count(&snapshot.provider_connections, &pool.id);
                    if let Value::Object(ref mut object) = value {
                        object.insert("boundConnectionCount".to_owned(), Value::from(count));
                    }
                }
                value
            })
            .collect();
        Ok(values)
    }

    pub(crate) fn get_proxy_pool(&self, id: &str) -> Result<Option<ProxyPool>, StoreError> {
        Ok(self
            .read_snapshot()?
            .proxy_pools
            .into_iter()
            .find(|pool| pool.id == id))
    }

    pub(crate) fn create_proxy_pool(&self, input: ProxyPoolInput) -> Result<ProxyPool, StoreError> {
        self.write_snapshot(|snapshot| {
            let now = timestamp();
            let pool = ProxyPool {
                id: next_id("proxy_pool", snapshot.proxy_pools.len()),
                name: input.name,
                proxy_url: input.proxy_url,
                no_proxy: input.no_proxy.unwrap_or_default(),
                proxy_type: input.proxy_type.unwrap_or_else(|| "http".to_owned()),
                is_active: input.is_active.unwrap_or(true),
                strict_proxy: input.strict_proxy.unwrap_or(false),
                test_status: input.test_status.unwrap_or_else(|| "unknown".to_owned()),
                last_tested_at: None,
                last_error: None,
                created_at: now.clone(),
                updated_at: now,
            };
            snapshot.proxy_pools.push(pool.clone());
            pool
        })
    }

    pub(crate) fn update_proxy_pool(
        &self,
        id: &str,
        input: ProxyPoolUpdate,
    ) -> Result<Option<ProxyPool>, StoreError> {
        self.write_snapshot(|snapshot| {
            let pool = snapshot.proxy_pools.iter_mut().find(|pool| pool.id == id)?;
            if let Some(name) = input.name {
                pool.name = name;
            }
            if let Some(proxy_url) = input.proxy_url {
                pool.proxy_url = proxy_url;
            }
            if let Some(no_proxy) = input.no_proxy {
                pool.no_proxy = no_proxy;
            }
            if let Some(is_active) = input.is_active {
                pool.is_active = is_active;
            }
            if let Some(strict_proxy) = input.strict_proxy {
                pool.strict_proxy = strict_proxy;
            }
            if let Some(proxy_type) = input.proxy_type {
                pool.proxy_type = proxy_type;
            }
            if let Some(test_status) = input.test_status {
                pool.test_status = test_status;
            }
            if let Some(last_tested_at) = input.last_tested_at {
                pool.last_tested_at = Some(last_tested_at);
            }
            if let Some(last_error) = input.last_error {
                pool.last_error = last_error;
            }
            pool.updated_at = timestamp();
            Some(pool.clone())
        })
    }

    pub(crate) fn delete_proxy_pool(&self, id: &str) -> Result<DeleteProxyPoolResult, StoreError> {
        self.write_snapshot(|snapshot| {
            let bound_connection_count = bound_connection_count(&snapshot.provider_connections, id);
            if bound_connection_count > 0 {
                return DeleteProxyPoolResult::InUse {
                    bound_connection_count,
                };
            }
            let original_len = snapshot.proxy_pools.len();
            snapshot.proxy_pools.retain(|pool| pool.id != id);
            if snapshot.proxy_pools.len() == original_len {
                DeleteProxyPoolResult::NotFound
            } else {
                DeleteProxyPoolResult::Deleted
            }
        })
    }

    pub(crate) fn settings(&self) -> Result<Settings, StoreError> {
        // Projected, not cloned-then-discarded: this is on the credential-selection path, which is
        // on the request path, and the full snapshot carries a 350KB usage log.
        self.with_snapshot(|snapshot| snapshot.settings.clone())
    }

    /// Apply a settings patch.
    ///
    /// Every field is `Option`, and `None` means "not in the request body", so a
    /// `PUT` carrying one key leaves the rest alone. That is what keeps a
    /// settings write from clearing a stored secret it never mentioned; see
    /// [`SettingsUpdate`].
    #[allow(
        clippy::too_many_lines,
        reason = "mechanical field-by-field merge; splitting it would hide the one-key shape"
    )]
    pub(crate) fn update_settings(&self, update: SettingsUpdate) -> Result<Settings, StoreError> {
        self.write_snapshot(|snapshot| {
            if let Some(require_api_key) = update.require_api_key {
                snapshot.settings.require_api_key = require_api_key;
            }
            if let Some(tunnel_dashboard_access) = update.tunnel_dashboard_access {
                snapshot.settings.tunnel_dashboard_access = tunnel_dashboard_access;
            }
            if let Some(tunnel_url) = update.tunnel_url {
                snapshot.settings.tunnel_url = tunnel_url;
            }
            if let Some(tailscale_url) = update.tailscale_url {
                snapshot.settings.tailscale_url = tailscale_url;
            }
            if let Some(outbound_proxy_enabled) = update.outbound_proxy_enabled {
                snapshot.settings.outbound_proxy_enabled = outbound_proxy_enabled;
            }
            if let Some(outbound_proxy_url) = update.outbound_proxy_url {
                snapshot.settings.outbound_proxy_url = outbound_proxy_url;
            }
            if let Some(outbound_no_proxy) = update.outbound_no_proxy {
                snapshot.settings.outbound_no_proxy = outbound_no_proxy;
            }
            if let Some(oidc_issuer_url) = update.oidc_issuer_url {
                snapshot.settings.oidc_issuer_url = oidc_issuer_url;
            }
            if let Some(oidc_client_id) = update.oidc_client_id {
                snapshot.settings.oidc_client_id = oidc_client_id;
            }
            if let Some(oidc_client_secret) = update.oidc_client_secret {
                snapshot.settings.oidc_client_secret = oidc_client_secret;
            }
            if let Some(oidc_scopes) = update.oidc_scopes {
                snapshot.settings.oidc_scopes = oidc_scopes;
            }
            if let Some(oidc_login_label) = update.oidc_login_label {
                snapshot.settings.oidc_login_label = oidc_login_label;
            }
            if let Some(saml_entry_point) = update.saml_entry_point {
                snapshot.settings.saml_entry_point = saml_entry_point;
            }
            if let Some(saml_issuer) = update.saml_issuer {
                snapshot.settings.saml_issuer = saml_issuer;
            }
            if let Some(saml_cert) = update.saml_cert {
                snapshot.settings.saml_cert = saml_cert;
            }
            if let Some(saml_attribute_email) = update.saml_attribute_email {
                snapshot.settings.saml_attribute_email = saml_attribute_email;
            }
            if let Some(saml_attribute_name) = update.saml_attribute_name {
                snapshot.settings.saml_attribute_name = saml_attribute_name;
            }
            if let Some(pxpipe_enabled) = update.pxpipe_enabled {
                snapshot.settings.pxpipe_enabled = pxpipe_enabled;
            }
            if let Some(pxpipe_auto_install) = update.pxpipe_auto_install {
                snapshot.settings.pxpipe_auto_install = pxpipe_auto_install;
            }
            if let Some(pxpipe_min_chars) = update.pxpipe_min_chars {
                snapshot.settings.pxpipe_min_chars = pxpipe_min_chars;
            }
            if let Some(pxpipe_timeout_ms) = update.pxpipe_timeout_ms {
                snapshot.settings.pxpipe_timeout_ms = pxpipe_timeout_ms;
            }
            if let Some(fallback_strategy) = update.fallback_strategy {
                snapshot.settings.fallback_strategy = fallback_strategy;
            }
            if let Some(sticky_round_robin_limit) = update.sticky_round_robin_limit {
                snapshot.settings.sticky_round_robin_limit = sticky_round_robin_limit;
            }
            if let Some(combo_strategy) = update.combo_strategy {
                snapshot.settings.combo_strategy = combo_strategy;
            }
            if let Some(combo_sticky_round_robin_limit) = update.combo_sticky_round_robin_limit {
                snapshot.settings.combo_sticky_round_robin_limit = combo_sticky_round_robin_limit;
            }
            if let Some(combo_strategies) = update.combo_strategies {
                snapshot.settings.combo_strategies = combo_strategies;
            }
            if let Some(auth_session_ttl_seconds) = update.auth_session_ttl_seconds {
                snapshot.settings.auth_session_ttl_seconds = auth_session_ttl_seconds;
            }
            if let Some(auth_lockout_threshold) = update.auth_lockout_threshold {
                snapshot.settings.auth_lockout_threshold = auth_lockout_threshold;
            }
            if let Some(auth_lockout_window_seconds) = update.auth_lockout_window_seconds {
                snapshot.settings.auth_lockout_window_seconds = auth_lockout_window_seconds;
            }
            if let Some(auth_lockout_duration_seconds) = update.auth_lockout_duration_seconds {
                snapshot.settings.auth_lockout_duration_seconds = auth_lockout_duration_seconds;
            }
            if let Some(auth_lockout_capacity) = update.auth_lockout_capacity {
                snapshot.settings.auth_lockout_capacity = auth_lockout_capacity;
            }
            if let Some(auth_secure_cookie) = update.auth_secure_cookie {
                snapshot.settings.auth_secure_cookie = auth_secure_cookie;
            }
            if let Some(auth_public_origin) = update.auth_public_origin {
                snapshot.settings.auth_public_origin = auth_public_origin;
            }
            if let Some(api_rate_limit_per_second) = update.api_rate_limit_per_second {
                snapshot.settings.api_rate_limit_per_second = api_rate_limit_per_second;
            }
            if let Some(api_rate_limit_burst) = update.api_rate_limit_burst {
                snapshot.settings.api_rate_limit_burst = api_rate_limit_burst;
            }
            if let Some(exec_connect_timeout_ms) = update.exec_connect_timeout_ms {
                snapshot.settings.exec_connect_timeout_ms = exec_connect_timeout_ms;
            }
            if let Some(exec_refresh_timeout_ms) = update.exec_refresh_timeout_ms {
                snapshot.settings.exec_refresh_timeout_ms = exec_refresh_timeout_ms;
            }
            if let Some(exec_retry_delay_ms) = update.exec_retry_delay_ms {
                snapshot.settings.exec_retry_delay_ms = exec_retry_delay_ms;
            }
            if let Some(exec_retry_502_max) = update.exec_retry_502_max {
                snapshot.settings.exec_retry_502_max = exec_retry_502_max;
            }
            if let Some(exec_retry_502_delay_ms) = update.exec_retry_502_delay_ms {
                snapshot.settings.exec_retry_502_delay_ms = exec_retry_502_delay_ms;
            }
            if let Some(exec_retry_503_max) = update.exec_retry_503_max {
                snapshot.settings.exec_retry_503_max = exec_retry_503_max;
            }
            if let Some(exec_retry_503_delay_ms) = update.exec_retry_503_delay_ms {
                snapshot.settings.exec_retry_503_delay_ms = exec_retry_503_delay_ms;
            }
            if let Some(exec_retry_504_max) = update.exec_retry_504_max {
                snapshot.settings.exec_retry_504_max = exec_retry_504_max;
            }
            if let Some(exec_retry_504_delay_ms) = update.exec_retry_504_delay_ms {
                snapshot.settings.exec_retry_504_delay_ms = exec_retry_504_delay_ms;
            }
            if let Some(exec_backoff_base_ms) = update.exec_backoff_base_ms {
                snapshot.settings.exec_backoff_base_ms = exec_backoff_base_ms;
            }
            if let Some(exec_backoff_max_ms) = update.exec_backoff_max_ms {
                snapshot.settings.exec_backoff_max_ms = exec_backoff_max_ms;
            }
            if let Some(exec_backoff_level) = update.exec_backoff_level {
                snapshot.settings.exec_backoff_level = exec_backoff_level;
            }
            if let Some(exec_transient_timeout_ms) = update.exec_transient_timeout_ms {
                snapshot.settings.exec_transient_timeout_ms = exec_transient_timeout_ms;
            }
            if let Some(exec_probe_ttl_ms) = update.exec_probe_ttl_ms {
                snapshot.settings.exec_probe_ttl_ms = exec_probe_ttl_ms;
            }
            if let Some(exec_probe_max_age_ms) = update.exec_probe_max_age_ms {
                snapshot.settings.exec_probe_max_age_ms = exec_probe_max_age_ms;
            }
            snapshot.settings.clone()
        })
    }

    /// Select a connection to execute against, honoring the configured
    /// fallback strategy and per-model cooldowns.
    ///
    /// Ports `getProviderCredentials` from `src/sse/services/auth.js`. Secrets
    /// are returned unredacted, so this is loopback-internal only.
    pub(crate) fn select_connection(
        &self,
        request: &SelectConnectionRequest<'_>,
    ) -> Result<ConnectionSelection, StoreError> {
        let now_ms = now_millis();
        // Selection mutates lastUsedAt for round-robin, so it takes the write
        // lock: two concurrent requests must not pick the same sticky slot.
        self.write_snapshot_deferred(|snapshot| {
            let matching: Vec<usize> = snapshot
                .provider_connections
                .iter()
                .enumerate()
                .filter(|(_, connection)| {
                    connection.provider == request.provider && connection.is_active
                })
                .map(|(index, _)| index)
                .collect();

            if matching.is_empty() {
                return ConnectionSelection::NoCredentials;
            }

            let available: Vec<usize> = matching
                .iter()
                .copied()
                .filter(|index| {
                    snapshot
                        .provider_connections
                        .get(*index)
                        .is_some_and(|connection| {
                            !request.exclude.iter().any(|id| id == &connection.id)
                                && !connection.is_locked(request.model, now_ms)
                        })
                })
                .collect();

            if available.is_empty() {
                // Distinguish "all locked" (retryable later) from "all excluded".
                let earliest = matching
                    .iter()
                    .filter_map(|index| snapshot.provider_connections.get(*index))
                    .filter(|connection| connection.is_locked(request.model, now_ms))
                    .filter_map(|connection| connection.earliest_lock_ms(now_ms))
                    .min();
                return earliest.map_or(ConnectionSelection::Exhausted, |retry_at_ms| {
                    let last = matching
                        .iter()
                        .filter_map(|index| snapshot.provider_connections.get(*index))
                        .find(|connection| connection.is_locked(request.model, now_ms));
                    ConnectionSelection::AllRateLimited {
                        retry_at_ms,
                        last_error: last.and_then(|connection| connection.last_error.clone()),
                        last_error_code: last.and_then(|connection| connection.error_code),
                    }
                });
            }

            // A preferred connection wins over the strategy, but only if it is in
            // the available set: pinning to a locked or excluded account would
            // defeat the cooldown that locked it.
            let pinned = request.preferred.and_then(|wanted| {
                available.iter().copied().find(|index| {
                    snapshot
                        .provider_connections
                        .get(*index)
                        .is_some_and(|connection| connection.id == wanted)
                })
            });
            let chosen = if let Some(pinned) = pinned {
                pinned
            } else if request.strategy == FallbackStrategy::RoundRobin {
                Self::pick_round_robin(snapshot, &available, request.sticky_limit, &now_iso())
            } else {
                // fill-first: lowest priority number wins.
                available
                    .iter()
                    .copied()
                    .min_by_key(|index| {
                        snapshot
                            .provider_connections
                            .get(*index)
                            .map_or(u32::MAX, |connection| connection.priority)
                    })
                    .unwrap_or_default()
            };

            snapshot
                .provider_connections
                .get(chosen)
                .cloned()
                .map_or(ConnectionSelection::NoCredentials, |connection| {
                    ConnectionSelection::Selected(Box::new(connection))
                })
        })
    }

    /// Sticky round-robin: stay on the most recent account until it has been
    /// used `sticky_limit` times, then move to the least recently used.
    fn pick_round_robin(
        snapshot: &mut StateSnapshot,
        available: &[usize],
        sticky_limit: u32,
        now: &str,
    ) -> usize {
        let most_recent = available
            .iter()
            .copied()
            .filter(|index| {
                snapshot
                    .provider_connections
                    .get(*index)
                    .is_some_and(|connection| connection.last_used_at.is_some())
            })
            .max_by(|left, right| {
                let key = |index: &usize| {
                    snapshot
                        .provider_connections
                        .get(*index)
                        .and_then(|connection| connection.last_used_at.clone())
                        .unwrap_or_default()
                };
                key(left).cmp(&key(right))
            });

        let stay = most_recent.filter(|index| {
            snapshot
                .provider_connections
                .get(*index)
                .is_some_and(|connection| connection.consecutive_use_count < sticky_limit)
        });

        let chosen = stay.unwrap_or_else(|| {
            // Least recently used; never-used accounts sort first.
            available
                .iter()
                .copied()
                .min_by(|left, right| {
                    let key = |index: &usize| {
                        snapshot.provider_connections.get(*index).map_or(
                            (true, String::new(), u32::MAX),
                            |connection| {
                                (
                                    connection.last_used_at.is_some(),
                                    connection.last_used_at.clone().unwrap_or_default(),
                                    connection.priority,
                                )
                            },
                        )
                    };
                    key(left).cmp(&key(right))
                })
                .unwrap_or_default()
        });

        if let Some(connection) = snapshot.provider_connections.get_mut(chosen) {
            connection.consecutive_use_count = if stay.is_some() {
                connection.consecutive_use_count.saturating_add(1)
            } else {
                1
            };
            now.clone_into(connection.last_used_at.insert(String::new()));
        }
        chosen
    }

    /// Lock a connection after a failure (upstream `markAccountUnavailable`).
    pub(crate) fn mark_connection_unavailable(
        &self,
        update: &MarkUnavailableRequest<'_>,
    ) -> Result<bool, StoreError> {
        let now_ms = now_millis();
        self.write_snapshot_deferred(|snapshot| {
            let Some(connection) = snapshot
                .provider_connections
                .iter_mut()
                .find(|connection| connection.id == update.connection_id)
            else {
                return false;
            };

            let lock_key = update.model.unwrap_or(MODEL_LOCK_ALL);
            connection.model_locks.insert(
                lock_key.to_owned(),
                millis_to_iso(now_ms.saturating_add(update.cooldown_ms)),
            );
            connection.test_status = Some("unavailable".to_owned());
            connection.last_error = Some(update.reason.chars().take(100).collect());
            connection.error_code = Some(update.status);
            connection.last_error_at = Some(millis_to_iso(now_ms));
            if let Some(level) = update.backoff_level {
                connection.backoff_level = level;
            }
            true
        })
    }

    /// Clear locks after a success (upstream `clearAccountError`).
    ///
    /// Clears the succeeding model's lock plus any expired locks, and resets
    /// error state only when no active lock remains.
    pub(crate) fn clear_connection_error(
        &self,
        connection_id: &str,
        model: Option<&str>,
    ) -> Result<bool, StoreError> {
        let now_ms = now_millis();
        self.write_snapshot_deferred(|snapshot| {
            let Some(connection) = snapshot
                .provider_connections
                .iter_mut()
                .find(|connection| connection.id == connection_id)
            else {
                return false;
            };

            connection.model_locks.retain(|key, expiry| {
                if model.is_some_and(|model| key == model) || key == MODEL_LOCK_ALL {
                    return false;
                }
                // Drop locks that have already expired.
                iso_to_millis(expiry).is_some_and(|expiry| expiry > now_ms)
            });

            if connection.model_locks.is_empty() {
                connection.test_status = Some("active".to_owned());
                connection.last_error = None;
                connection.last_error_at = None;
                connection.error_code = None;
                connection.backoff_level = 0;
            }
            true
        })
    }

    /// Create a combo during a legacy import, preserving its original name.
    ///
    /// Separate from `create_combo` so an import can carry the `kind` and model
    /// list it read verbatim, without going through request validation. An
    /// imported combo is existing configuration, not a new request: rejecting it
    /// would drop a working combo rather than correct it.
    pub(crate) fn create_combo_from_import(
        &self,
        name: &str,
        kind: Option<String>,
        models: Vec<String>,
    ) -> Result<Combo, StoreError> {
        self.write_snapshot(|snapshot| {
            let now = timestamp();
            let combo = Combo {
                id: next_combo_id(&snapshot.combos),
                name: name.to_owned(),
                kind,
                models,
                created_at: now.clone(),
                updated_at: now,
            };
            snapshot.combos.push(combo.clone());
            combo
        })
    }

    /// Apply settings read from a legacy install.
    ///
    /// Only keys with a nullrouter equivalent are taken; anything else is
    /// ignored rather than guessed at.
    pub(crate) fn apply_imported_settings(
        &self,
        imported: &BTreeMap<String, Value>,
    ) -> Result<(), StoreError> {
        let boolean = |key: &str| imported.get(key).and_then(Value::as_bool);
        let text = |key: &str| imported.get(key).and_then(Value::as_str).map(str::to_owned);
        // The source stores this as a JSON number, but the same value arrives as
        // text when it came out of a SQLite settings row, so both are read.
        let count = |key: &str| {
            imported
                .get(key)
                .and_then(|value| {
                    value
                        .as_u64()
                        .or_else(|| value.as_str().and_then(|raw| raw.parse().ok()))
                })
                .and_then(|value| u32::try_from(value).ok())
        };

        self.write_snapshot(|snapshot| {
            // `requireLogin` is deliberately not imported: nullrouter always
            // requires dashboard login, so there is no field to import it into.
            if let Some(value) = boolean("requireApiKey") {
                snapshot.settings.require_api_key = value;
            }
            if let Some(value) = boolean("tunnelDashboardAccess") {
                snapshot.settings.tunnel_dashboard_access = value;
            }
            if let Some(value) = text("tunnelUrl") {
                snapshot.settings.tunnel_url = value;
            }
            if let Some(value) = text("tailscaleUrl") {
                snapshot.settings.tailscale_url = value;
            }
            if let Some(value) = boolean("outboundProxyEnabled") {
                snapshot.settings.outbound_proxy_enabled = value;
            }
            if let Some(value) = text("outboundProxyUrl") {
                snapshot.settings.outbound_proxy_url = value;
            }
            if let Some(value) = text("outboundNoProxy") {
                snapshot.settings.outbound_no_proxy = value;
            }
            if let Some(value) = text("fallbackStrategy") {
                snapshot.settings.fallback_strategy = value;
            }
            // Combo routing. Dropping these would silently downgrade an imported
            // round-robin combo to fallback: it would still answer, so nothing
            // would look broken while only the first model was ever used.
            if let Some(value) = text("comboStrategy") {
                snapshot.settings.combo_strategy = value;
            }
            if let Some(value) = count("comboStickyRoundRobinLimit") {
                snapshot.settings.combo_sticky_round_robin_limit = value;
            }
            if let Some(value) = count("stickyRoundRobinLimit") {
                snapshot.settings.sticky_round_robin_limit = value;
            }
            // Dashboard SSO configuration. These key spellings are the imported
            // settings blob's own, so they are matched as-is.
            for (key, target) in [
                ("oidcIssuerUrl", &mut snapshot.settings.oidc_issuer_url),
                ("oidcClientId", &mut snapshot.settings.oidc_client_id),
                (
                    "oidcClientSecret",
                    &mut snapshot.settings.oidc_client_secret,
                ),
                ("oidcScopes", &mut snapshot.settings.oidc_scopes),
                ("oidcLoginLabel", &mut snapshot.settings.oidc_login_label),
                ("samlEntryPoint", &mut snapshot.settings.saml_entry_point),
                ("samlIssuer", &mut snapshot.settings.saml_issuer),
                ("samlCert", &mut snapshot.settings.saml_cert),
                (
                    "samlAttributeEmail",
                    &mut snapshot.settings.saml_attribute_email,
                ),
                (
                    "samlAttributeName",
                    &mut snapshot.settings.saml_attribute_name,
                ),
            ] {
                if let Some(value) = text(key) {
                    *target = value;
                }
            }
            if let Some(value) = imported
                .get("stickyRoundRobinLimit")
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
            {
                snapshot.settings.sticky_round_robin_limit = value;
            }
        })
    }

    /// Record a completed request for the usage dashboard.
    pub(crate) fn record_usage(
        &self,
        input: crate::usage::UsageInput,
    ) -> Result<crate::usage::UsageRecord, StoreError> {
        let now_ms = now_millis();
        self.write_snapshot_deferred(|snapshot| {
            let rate = crate::pricing::blended_rate(
                &snapshot.pricing_overrides,
                &input.provider,
                &input.model,
            );
            snapshot.usage.record_at_rate(input, now_ms, rate)
        })
    }

    /// Aggregate usage stats.
    pub(crate) fn usage_stats(&self) -> Result<Value, StoreError> {
        let now_ms = now_millis();
        Ok(self.read_snapshot()?.usage.stats(now_ms))
    }

    /// Recent request records, newest first.
    pub(crate) fn usage_records(
        &self,
        since_ms: u64,
        limit: usize,
    ) -> Result<Vec<crate::usage::UsageRecord>, StoreError> {
        Ok(self
            .read_snapshot()?
            .usage
            .recent(since_ms, limit)
            .into_iter()
            .cloned()
            .collect())
    }

    /// Persist refreshed OAuth credentials for a connection.
    pub(crate) fn update_connection_credentials(
        &self,
        connection_id: &str,
        update: &CredentialUpdate,
    ) -> Result<bool, StoreError> {
        self.write_snapshot(|snapshot| {
            let Some(connection) = snapshot
                .provider_connections
                .iter_mut()
                .find(|connection| connection.id == connection_id)
            else {
                return false;
            };
            if update.access_token.is_some() {
                connection.access_token.clone_from(&update.access_token);
            }
            if update.refresh_token.is_some() {
                connection.refresh_token.clone_from(&update.refresh_token);
            }
            if update.expires_at.is_some() {
                connection.expires_at.clone_from(&update.expires_at);
            }
            if let Some(incoming) = update.provider_specific_data.as_ref() {
                let settings = connection
                    .provider_specific_data
                    .get_or_insert_with(BTreeMap::new);
                for (key, value) in incoming {
                    settings.insert(key.clone(), value.clone());
                }
            }
            connection.updated_at = timestamp();
            true
        })
    }

    /// Unredacted connections, for tests that must prove secrets round-tripped.
    ///
    /// Not part of the service surface: the public API always redacts.
    #[doc(hidden)]
    pub fn list_connections_for_test(&self) -> Vec<ProviderConnection> {
        self.read_snapshot()
            .map(|snapshot| snapshot.provider_connections)
            .unwrap_or_default()
    }

    pub(crate) fn read_snapshot(&self) -> Result<StateSnapshot, StoreError> {
        self.inner
            .snapshot
            .read()
            .map_err(|_| StoreError::Poisoned)
            .map(|snapshot| snapshot.clone())
    }

    /// Read part of the snapshot under the lock, without cloning the whole thing.
    ///
    /// [`read_snapshot`](Self::read_snapshot) clones every field, and the usage log alone is 350KB
    /// at its 1000-record cap — so a handler wanting only `settings` paid for the log, the API
    /// keys and the translator panes as well. `/internal/v1/routing-context` called three such
    /// accessors and so cloned the entire state three times per request, discarding ~1MB of it
    /// untouched. That was most of the endpoint's 1.7ms.
    ///
    /// The closure runs while the read lock is held, so it must not block or take another state
    /// lock. Projecting the fields it needs and returning owned data is the intended use.
    pub(crate) fn with_snapshot<T>(
        &self,
        project: impl FnOnce(&StateSnapshot) -> T,
    ) -> Result<T, StoreError> {
        self.inner
            .snapshot
            .read()
            .map_err(|_| StoreError::Poisoned)
            .map(|snapshot| project(&snapshot))
    }

    /// Mutate the snapshot and write it to disk before returning.
    ///
    /// For anything a user initiated: they pressed save, so the write must survive a crash a
    /// moment later. Costs a 490KB serialise-and-write, which is why the hot paths use
    /// [`write_snapshot`](Self::write_snapshot) instead.
    #[allow(clippy::significant_drop_tightening)]
    pub(crate) fn write_snapshot<T>(
        &self,
        mutate: impl FnOnce(&mut StateSnapshot) -> T,
    ) -> Result<T, StoreError> {
        // Persist and snapshot locks are always taken in this order; see StoreInner::persist.
        let _persist = self
            .inner
            .persist
            .lock()
            .map_err(|_| StoreError::Poisoned)?;
        let mut snapshot = self
            .inner
            .snapshot
            .write()
            .map_err(|_| StoreError::Poisoned)?;
        let result = mutate(&mut snapshot);
        self.persist(&snapshot)?;
        self.inner
            .dirty
            .store(false, std::sync::atomic::Ordering::Release);
        Ok(result)
    }

    /// Mutate the snapshot and leave the disk write to the background flush.
    ///
    /// The in-memory snapshot is the source of truth for reads, so a caller sees its own write
    /// immediately; only durability is deferred. See the `dirty` field for what that costs.
    pub(crate) fn write_snapshot_deferred<T>(
        &self,
        mutate: impl FnOnce(&mut StateSnapshot) -> T,
    ) -> Result<T, StoreError> {
        let result = {
            let mut snapshot = self
                .inner
                .snapshot
                .write()
                .map_err(|_| StoreError::Poisoned)?;
            mutate(&mut snapshot)
        };
        self.inner
            .dirty
            .store(true, std::sync::atomic::Ordering::Release);
        Ok(result)
    }

    /// Write the snapshot to disk if it has unflushed changes.
    ///
    /// Returns whether a write happened, so the flush task and the tests can tell the difference
    /// between "nothing to do" and "written".
    pub fn flush_if_dirty(&self) -> Result<bool, StoreError> {
        // Cleared before the write, not after: a mutation landing during the write sets it again,
        // so the next tick picks that up. Clearing afterwards could drop it.
        if !self
            .inner
            .dirty
            .swap(false, std::sync::atomic::Ordering::AcqRel)
        {
            return Ok(false);
        }
        // Serialize snapshots with durable writes. The snapshot is cloned only after that lock is
        // held, so a later durable save cannot reach disk before this older flush.
        let _persist = self
            .inner
            .persist
            .lock()
            .map_err(|_| StoreError::Poisoned)?;
        let snapshot = self.read_snapshot()?;
        match self.persist(&snapshot) {
            Ok(()) => Ok(true),
            Err(error) => {
                // Put the flag back so the failure is retried rather than silently dropping the
                // only copy of these changes.
                self.inner
                    .dirty
                    .store(true, std::sync::atomic::Ordering::Release);
                Err(error)
            }
        }
    }

    #[cfg(test)]
    fn pause_persist_for_test(&self) -> Result<Arc<PersistPause>, StoreError> {
        let pause = PersistPause::new();
        let mut slot = self
            .inner
            .persist_pause
            .lock()
            .map_err(|_| StoreError::Poisoned)?;
        *slot = Some(pause.clone());
        Ok(pause)
    }

    fn persist(&self, snapshot: &StateSnapshot) -> Result<(), StoreError> {
        #[cfg(test)]
        let pause = self
            .inner
            .persist_pause
            .lock()
            .map_err(|_| StoreError::Poisoned)?
            .take();
        #[cfg(test)]
        if let Some(pause) = pause {
            pause.started.wait();
            pause.resume.wait();
        }

        let Some(path) = self.inner.path.as_ref() else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let payload = serde_json::to_vec_pretty(snapshot)?;
        // Sealed when a key is configured, written as-is otherwise. The mode-600 write below applies
        // either way: encryption protects the bytes once they leave this host in a backup or a
        // support bundle, and the file mode protects them while they sit here.
        let payload = crate::at_rest::seal(&payload)?;
        write_private(path, &payload)?;
        Ok(())
    }
}

/// Write `payload` to `path` so that only the owner can read it, and so a crash cannot truncate it.
///
/// This file holds provider API keys and OAuth refresh tokens in cleartext. `fs::write` creates with
/// `0o666 & !umask`, which on a stock Linux image is `0o644` -- every local account can read the
/// credentials. It is also not atomic: `fs::write` truncates first, so a crash between truncate and
/// the final byte leaves a half-written file that fails to parse on the next start, losing every
/// connection the operator had configured.
///
/// The mode is set on the temporary file's own descriptor before the rename, not on `path` after it.
/// Setting it afterwards leaves a window in which the real path exists world-readable, and `chmod`
/// by path can follow something else into place. `rename` carries the mode with it and replaces the
/// target atomically, so a reader sees either the whole previous file or the whole new one.
fn write_private(path: &std::path::Path, payload: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;

    // Alongside the target, not in a temp dir: `rename` is only atomic within one filesystem.
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    let temp = std::path::PathBuf::from(temp);

    let mut file = std::fs::File::create(&temp)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    // On failure the temporary is removed rather than left behind: a stale `.tmp` next to the state
    // file looks like a partial write that someone should investigate.
    let written = file
        .write_all(payload)
        .and_then(|()| file.sync_all())
        .and_then(|()| std::fs::rename(&temp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

#[derive(Debug, Clone)]
pub(crate) struct ProviderConnectionInput {
    pub provider: String,
    pub auth_type: Option<String>,
    pub name: String,
    pub api_key: Option<String>,
    pub priority: Option<u32>,
    pub global_priority: Option<u32>,
    pub default_model: Option<String>,
    pub is_active: Option<bool>,
    pub test_status: Option<String>,
    pub email: Option<String>,
    pub last_error: Option<String>,
    pub last_error_at: Option<String>,
    pub provider_specific_data: Option<BTreeMap<String, Value>>,
    /// OAuth secrets, set when a connection is created from a token import.
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ProviderConnectionUpdate {
    pub name: Option<String>,
    pub api_key: Option<String>,
    pub priority: Option<u32>,
    pub global_priority: Option<u32>,
    pub default_model: Option<String>,
    pub is_active: Option<bool>,
    pub test_status: Option<String>,
    pub last_error: Option<String>,
    pub last_error_at: Option<String>,
    pub provider_specific_data: Option<BTreeMap<String, Value>>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ComboUpdate {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub kind_set: bool,
    pub models: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
pub(crate) struct ProxyPoolInput {
    pub name: String,
    pub proxy_url: String,
    pub no_proxy: Option<String>,
    pub proxy_type: Option<String>,
    pub is_active: Option<bool>,
    pub strict_proxy: Option<bool>,
    pub test_status: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ProxyPoolUpdate {
    pub name: Option<String>,
    pub proxy_url: Option<String>,
    pub no_proxy: Option<String>,
    pub proxy_type: Option<String>,
    pub is_active: Option<bool>,
    pub strict_proxy: Option<bool>,
    pub test_status: Option<String>,
    pub last_tested_at: Option<String>,
    pub last_error: Option<Option<String>>,
}

/// A settings patch: `None` means the request did not mention the field.
///
/// The distinction matters most for the two secrets. A `PUT` that omits
/// `oidcClientSecret` must leave the stored secret intact, because the dashboard
/// never reads a secret back and so can never echo one — if omission cleared it,
/// saving any other row would silently destroy the credential. An explicit `""`
/// is a different request and does clear it.
#[derive(Debug, Clone, Default)]
pub(crate) struct SettingsUpdate {
    /// Whether `/v1` requires a managed API key.
    ///
    /// Was missing here, which meant `PUT /api/settings` accepted `{"requireApiKey": true}`,
    /// answered 200, and changed nothing — the only way to set it was a legacy import. A dashboard
    /// switch that silently does nothing is worse than one that is absent, so every settable
    /// setting needs its field here.
    pub require_api_key: Option<bool>,
    pub tunnel_dashboard_access: Option<bool>,
    pub tunnel_url: Option<String>,
    pub tailscale_url: Option<String>,
    pub outbound_proxy_enabled: Option<bool>,
    pub outbound_proxy_url: Option<String>,
    pub outbound_no_proxy: Option<String>,
    pub oidc_issuer_url: Option<String>,
    pub oidc_client_id: Option<String>,
    pub oidc_client_secret: Option<String>,
    pub oidc_scopes: Option<String>,
    pub oidc_login_label: Option<String>,
    pub saml_entry_point: Option<String>,
    pub saml_issuer: Option<String>,
    pub saml_cert: Option<String>,
    pub saml_attribute_email: Option<String>,
    pub saml_attribute_name: Option<String>,
    pub pxpipe_enabled: Option<bool>,
    pub pxpipe_auto_install: Option<bool>,
    pub pxpipe_min_chars: Option<u64>,
    pub pxpipe_timeout_ms: Option<u64>,
    /// `fill-first` (default) or `round-robin`.
    pub fallback_strategy: Option<String>,
    /// Calls to keep on one account before rotating (upstream default 3).
    pub sticky_round_robin_limit: Option<u32>,
    /// How a combo picks among its models: `fallback` (default), `round-robin`,
    /// or `fusion`.
    ///
    /// Distinct from `fallback_strategy`, which chooses among *accounts* for one
    /// model; a combo chooses among *models*.
    pub combo_strategy: Option<String>,
    /// Requests to keep on one combo model before rotating (upstream default 1).
    pub combo_sticky_round_robin_limit: Option<u32>,
    /// A whole-map replacement, as upstream's dashboard sends it.
    ///
    /// Replaced rather than merged deliberately: the dashboard prunes an entry when a
    /// combo returns to the default strategy, and a merge would make deletion
    /// impossible — a combo could be given an override but never have it removed.
    pub combo_strategies: Option<BTreeMap<String, ComboStrategyOverride>>,
    // ── auth service knobs ──
    pub auth_session_ttl_seconds: Option<u64>,
    pub auth_lockout_threshold: Option<u32>,
    pub auth_lockout_window_seconds: Option<u64>,
    pub auth_lockout_duration_seconds: Option<u64>,
    pub auth_lockout_capacity: Option<u64>,
    /// `Some(None)` clears the override back to inherit; `Some(Some(secure))` sets it.
    pub auth_secure_cookie: Option<Option<bool>>,
    pub auth_public_origin: Option<String>,
    // ── edge + execution knobs ──
    pub api_rate_limit_per_second: Option<f64>,
    pub api_rate_limit_burst: Option<f64>,
    pub exec_connect_timeout_ms: Option<u64>,
    pub exec_refresh_timeout_ms: Option<u64>,
    pub exec_retry_delay_ms: Option<u64>,
    pub exec_retry_502_max: Option<u32>,
    pub exec_retry_502_delay_ms: Option<u64>,
    pub exec_retry_503_max: Option<u32>,
    pub exec_retry_503_delay_ms: Option<u64>,
    pub exec_retry_504_max: Option<u32>,
    pub exec_retry_504_delay_ms: Option<u64>,
    pub exec_backoff_base_ms: Option<u64>,
    pub exec_backoff_max_ms: Option<u64>,
    pub exec_backoff_level: Option<u32>,
    pub exec_transient_timeout_ms: Option<u64>,
    pub exec_probe_ttl_ms: Option<u64>,
    pub exec_probe_max_age_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeleteProxyPoolResult {
    Deleted,
    NotFound,
    InUse { bound_connection_count: usize },
}

impl ProviderConnection {
    /// Strip every secret before the record crosses the public API surface.
    fn public(mut self) -> Self {
        self.api_key = None;
        self.access_token = None;
        self.refresh_token = None;
        self
    }
}

fn merge_connection(
    mut existing: ProviderConnection,
    incoming: ProviderConnection,
) -> ProviderConnection {
    existing.priority = incoming.priority;
    existing.is_active = incoming.is_active;
    existing.updated_at = incoming.updated_at;
    existing.global_priority = incoming.global_priority;
    existing.default_model = incoming.default_model;
    existing.test_status = incoming.test_status;
    existing.last_error = incoming.last_error;
    existing.last_error_at = incoming.last_error_at;
    existing.provider_specific_data = incoming.provider_specific_data;
    existing.api_key = incoming.api_key;
    existing
}

fn bound_connection_count(connections: &[ProviderConnection], proxy_pool_id: &str) -> usize {
    connections
        .iter()
        .filter(|connection| {
            connection
                .provider_specific_data
                .as_ref()
                .and_then(|data| data.get("proxyPoolId"))
                .and_then(Value::as_str)
                == Some(proxy_pool_id)
        })
        .count()
}

pub(crate) fn next_id(prefix: &str, index: usize) -> String {
    format!("{prefix}_{}_{}", current_millis(), index + 1)
}

pub(crate) fn timestamp() -> String {
    format!("unix-ms:{}", current_millis())
}

fn next_combo_id(combos: &[Combo]) -> String {
    let mut index = combos.len() + 1;
    loop {
        let candidate = format!("combo_{index}");
        if !combos.iter().any(|combo| combo.id == candidate) {
            return candidate;
        }
        index += 1;
    }
}

fn current_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis())
}

#[cfg(test)]
mod persistence_tests {
    use std::{sync::mpsc, time::Duration};

    use super::StateStore;

    #[test]
    fn durable_save_cannot_clear_a_deferred_write_that_arrives_during_persist() {
        // Regression for a real lost-update race. The old durable path cloned A, released the
        // snapshot lock, then wrote A and cleared `dirty`. A deferred B could land while A was
        // being written, set dirty=true, and have that bit cleared afterwards — leaving B only in
        // memory forever. Pause durable persistence at exactly that point. With the production
        // lock order, the deferred writer cannot obtain the snapshot lock until A is durable.
        //
        // The guard is held because this case inspects the file as text. It asserts no key of its
        // own, but it has to be sure no *other* case's key is in force while it reads: with one set,
        // the bytes on disk are ciphertext and `read_to_string` fails on invalid UTF-8, which is how
        // this case first started failing intermittently once sealing existed.
        let _key = crate::at_rest::KeyGuard::set(None);
        let tempdir = tempfile::tempdir().expect("temporary state directory");
        let path = tempdir.path().join("state.json");
        let store = StateStore::file(&path).expect("state store");
        let pause = store
            .pause_persist_for_test()
            .expect("install persistence pause");

        let durable = store.clone();
        let durable_save = std::thread::spawn(move || {
            durable.write_snapshot(|snapshot| {
                snapshot.settings.tunnel_url = "durable".to_owned();
            })
        });
        pause.started.wait();

        let deferred = store.clone();
        let (deferred_done, deferred_finished) = mpsc::channel();
        let deferred_save = std::thread::spawn(move || {
            let result = deferred.write_snapshot_deferred(|snapshot| {
                snapshot.settings.tailscale_url = "deferred".to_owned();
            });
            let _ = deferred_done.send(());
            result
        });

        assert!(
            deferred_finished
                .recv_timeout(Duration::from_millis(50))
                .is_err(),
            "a deferred mutation must wait for the paused durable snapshot; otherwise a durable              write can clear its dirty bit after persisting an older clone"
        );

        pause.resume.wait();
        durable_save
            .join()
            .expect("durable writer thread")
            .expect("durable writer succeeds");
        deferred_save
            .join()
            .expect("deferred writer thread")
            .expect("deferred writer succeeds");

        let after_durable = std::fs::read_to_string(&path).expect("durable snapshot exists");
        assert!(after_durable.contains("durable"));
        assert!(
            !after_durable.contains("deferred"),
            "the deferred mutation happened after the durable file write"
        );
        assert!(store.flush_if_dirty().expect("flush deferred write"));
        let after_flush = std::fs::read_to_string(&path).expect("flushed snapshot exists");
        assert!(after_flush.contains("deferred"));
    }
}

#[cfg(all(test, unix))]
mod persist_permission_tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::write_private;

    /// Set a permissive umask for the duration of a write, then restore it.
    ///
    /// Without this the assertion would pass on a host whose umask already forbids group and other
    /// access, proving nothing. `0o000` is the most permissive setting there is, so a mode of
    /// `0o600` afterwards can only have come from the code setting it deliberately.
    struct PermissiveUmask(libc::mode_t);

    impl PermissiveUmask {
        fn apply() -> Self {
            // SAFETY: `umask` cannot fail and touches only this process's file-creation mask. It is
            // restored on drop, and these cases write from one thread.
            Self(unsafe { libc::umask(0o000) })
        }
    }

    impl Drop for PermissiveUmask {
        fn drop(&mut self) {
            // SAFETY: as above, restoring what was replaced.
            unsafe { libc::umask(self.0) };
        }
    }

    fn mode_of(path: &std::path::Path) -> u32 {
        std::fs::metadata(path)
            .map(|meta| meta.permissions().mode() & 0o777)
            .unwrap_or(0)
    }

    #[test]
    fn a_written_state_file_is_readable_only_by_its_owner() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("nullrouter-state.json");
        let _umask = PermissiveUmask::apply();

        write_private(&path, b"{}").expect("first write");
        assert_eq!(
            mode_of(&path),
            0o600,
            "mode is {:o}; other local accounts can read stored credentials",
            mode_of(&path)
        );

        // The first write creates; every later one replaces by rename. A rename that dropped the
        // mode would expose the file from the second save onward, which one write cannot catch.
        write_private(&path, b"{\"a\":1}").expect("second write");
        assert_eq!(
            mode_of(&path),
            0o600,
            "mode after rewrite is {:o}",
            mode_of(&path)
        );
        assert_eq!(
            std::fs::read(&path).expect("read back"),
            b"{\"a\":1}",
            "the rename must publish the new content, not the old"
        );
    }

    #[test]
    fn no_temporary_survives_a_successful_write() {
        // A leftover `.tmp` is a second copy of the same credentials sitting beside the real file.
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("nullrouter-state.json");
        write_private(&path, b"{}").expect("write");

        let entries: Vec<_> = std::fs::read_dir(dir.path())
            .expect("read dir")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            entries,
            vec!["nullrouter-state.json".to_owned()],
            "{entries:?}"
        );
    }
}
#[cfg(all(test, unix))]
mod at_rest_wiring_tests {
    use super::StateStore;
    // The crate-wide guard, not a local copy: the key is process-global and these cases run in
    // parallel with the ones in `at_rest` and in `persistence_tests`, so isolation requires all three
    // to serialise on one lock.
    use crate::at_rest::KeyGuard as Key;

    /// End-to-end rather than against `at_rest` alone: the module being correct says nothing about
    /// whether `persist` and `file` actually call it. This is the test that would have caught the
    /// wiring being absent.
    #[test]
    fn a_stored_secret_is_not_readable_on_disk_and_survives_a_reload() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("nullrouter-state.json");
        let secret = "sk-live-must-not-appear-on-disk";

        {
            let _key = Key::set(Some("operator-key-from-a-secret-manager"));
            let store = StateStore::file(&path).expect("open store");
            store
                .save_translator_log("1_req_client.json", secret)
                .expect("write a secret into state");
            store.flush_if_dirty().expect("flush");

            let raw = std::fs::read(&path).expect("read the file back");
            assert!(
                crate::at_rest::is_sealed(&raw),
                "the file on disk is not sealed"
            );
            assert!(
                !String::from_utf8_lossy(&raw).contains(secret),
                "the secret is readable in the state file"
            );

            // Reopening with the same key must return it, or encryption has cost the operator their
            // data rather than protected it.
            let reopened = StateStore::file(&path).expect("reopen with the key");
            assert_eq!(
                reopened
                    .translator_log("1_req_client.json")
                    .expect("read back")
                    .as_deref(),
                Some(secret)
            );
        }

        // Without the key, opening must fail loudly rather than silently starting empty -- an empty
        // start would overwrite the sealed file on the next save and destroy every credential.
        let _no_key = Key::set(None);
        assert!(
            StateStore::file(&path).is_err(),
            "a sealed file opened without the key must refuse, not read as empty"
        );
    }

    #[test]
    fn an_existing_cleartext_file_is_adopted_without_a_migration_step() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("nullrouter-state.json");
        let secret = "carried-across-from-cleartext";

        // Written with no key configured, as an existing deployment would have.
        {
            let _no_key = Key::set(None);
            let store = StateStore::file(&path).expect("open store");
            store
                .save_translator_log("2_req_source.json", secret)
                .expect("write");
            store.flush_if_dirty().expect("flush");
            let raw = std::fs::read(&path).expect("read");
            assert!(
                !crate::at_rest::is_sealed(&raw),
                "should still be cleartext"
            );
        }

        // The operator now sets a key. The existing file must load, and the next save must seal it.
        let _key = Key::set(Some("newly-adopted-key"));
        let store = StateStore::file(&path).expect("cleartext must still load once a key is set");
        assert_eq!(
            store
                .translator_log("2_req_source.json")
                .expect("read back")
                .as_deref(),
            Some(secret)
        );
        store
            .save_translator_log("3_req_openai.json", "another")
            .expect("write");
        store.flush_if_dirty().expect("flush");

        let raw = std::fs::read(&path).expect("read");
        assert!(
            crate::at_rest::is_sealed(&raw),
            "the next save after adopting a key must seal the file"
        );
    }
}
