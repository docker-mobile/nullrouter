//! Loopback client for `nullrouter-state`'s internal endpoints.
//!
//! Credential selection, cooldown bookkeeping, and usage recording live in the
//! state service; the runtime reaches them over loopback HTTP so the two
//! services stay independently deployable.

use std::collections::BTreeMap;
use std::time::Duration;

use nullrouter_contracts::UsageReport;
use nullrouter_execute::Credentials;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::combo::ModelSignal;

/// State calls are loopback and must never stall a provider request for long.
const STATE_TIMEOUT: Duration = Duration::from_secs(5);

/// Outcome of asking state for credentials.
#[derive(Debug)]
pub(crate) enum Selection {
    Selected(Box<Credentials>),
    /// No active connection is configured for the provider.
    NoCredentials {
        message: String,
    },
    /// Every connection is cooling down.
    AllRateLimited {
        retry_at_ms: u64,
        last_error: Option<String>,
        last_error_code: Option<u16>,
    },
    /// Every connection was already tried in this request.
    Exhausted,
    /// State itself is unreachable or failed.
    Unavailable {
        message: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SelectionResponse {
    status: String,
    #[serde(default)]
    credentials: Option<Credentials>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    retry_at_ms: Option<u64>,
    #[serde(default)]
    last_error: Option<String>,
    #[serde(default)]
    last_error_code: Option<u16>,
}

/// Routing inputs owned by state: combos, connections, routing settings, and the model
/// ids held back per provider alias.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RoutingContext {
    #[serde(default)]
    pub combos: Vec<Combo>,
    /// Active connections, used to scope `/v1/models` to reachable providers.
    #[serde(default)]
    pub connections: Vec<ConnectionSummary>,
    #[serde(default)]
    pub settings: RoutingSettings,
    /// Live per-model signals projected from state's usage log and connections.
    ///
    /// Older state services do not send this field; the empty map means "no
    /// reason to prefer one model over another", which keeps every ordering at
    /// its configured default.
    #[serde(default)]
    pub signals: BTreeMap<String, ModelSignal>,
    /// Model ids held back per provider alias, hidden from client catalogs.
    ///
    /// Older state services do not send this field; the empty map hides nothing, which
    /// keeps `/v1/models` complete for a state service that predates it.
    #[serde(default)]
    pub disabled_models: BTreeMap<String, Vec<String>>,
    /// Models an operator added by hand to a provider's catalog.
    ///
    /// Older state services do not send this field; the empty vec adds nothing to
    /// the client catalogs.
    #[serde(default)]
    pub custom_models: Vec<CustomModelEntry>,
}

/// A combo: one name fronting several models.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Combo {
    pub name: String,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub kind: Option<String>,
}

/// The non-secret shape of a connection, for model-list construction.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConnectionSummary {
    pub provider: String,
    #[serde(default)]
    pub prefix: Option<String>,
    #[serde(default)]
    pub enabled_models: Vec<String>,
}

/// One operator-declared model row, projected from state's custom models.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CustomModelEntry {
    pub provider_alias: String,
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    /// The operator's declared kind for the model (`type` on the wire, matching
    /// the `/api/models/custom` surface).
    #[serde(default, rename = "type")]
    pub model_type: Option<String>,
}

/// Routing-relevant settings.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RoutingSettings {
    /// How a combo picks among its models: `fallback`, `round-robin`, `fusion`.
    ///
    /// Absent or unrecognised reads as `fallback`, the upstream default, so a
    /// state service that predates this field does not change routing.
    #[serde(default)]
    pub combo_strategy: Option<String>,
    /// Requests to keep on one combo model before rotating.
    #[serde(default)]
    pub combo_sticky_round_robin_limit: Option<u32>,
    /// Whether the PXPIPE token saver is on.
    #[serde(default)]
    pub pxpipe_enabled: bool,
    /// Whether a missing PXPIPE package may be installed on demand.
    #[serde(default)]
    pub pxpipe_auto_install: bool,
    /// Body size below which PXPIPE compression is not attempted.
    #[serde(default)]
    pub pxpipe_min_chars: u64,
    /// Budget for one PXPIPE transform.
    #[serde(default)]
    pub pxpipe_timeout_ms: u64,
    /// Per-combo strategy overrides, keyed by combo name.
    ///
    /// A combo with an entry ignores [`Self::combo_strategy`] for itself alone.
    #[serde(default)]
    pub combo_strategies: std::collections::BTreeMap<String, ComboStrategyOverride>,
    /// Timeout for one provider call when the registry declares none (0 = the boot constant).
    #[serde(default)]
    pub exec_connect_timeout_ms: u64,
    /// Timeout for one token exchange (0 = the boot constant).
    #[serde(default)]
    pub exec_refresh_timeout_ms: u64,
    /// Delay between same-URL retries when an entry specifies none (0 = the boot constant).
    #[serde(default)]
    pub exec_retry_delay_ms: u64,
    /// Same-URL retries allowed on a 502 (0 = the boot constant).
    #[serde(default)]
    pub exec_retry_502_max: u32,
    /// Delay between 502 retries (0 = the boot constant).
    #[serde(default)]
    pub exec_retry_502_delay_ms: u64,
    /// Same-URL retries allowed on a 503 (0 = the boot constant).
    #[serde(default)]
    pub exec_retry_503_max: u32,
    /// Delay between 503 retries (0 = the boot constant).
    #[serde(default)]
    pub exec_retry_503_delay_ms: u64,
    /// Same-URL retries allowed on a 504 (0 = the boot constant).
    #[serde(default)]
    pub exec_retry_504_max: u32,
    /// Delay between 504 retries (0 = the boot constant).
    #[serde(default)]
    pub exec_retry_504_delay_ms: u64,
    /// Exponential backoff base for quota cooldowns (0 = the boot constant).
    #[serde(default)]
    pub exec_backoff_base_ms: u64,
    /// Backoff ceiling (0 = the boot constant).
    #[serde(default)]
    pub exec_backoff_max_ms: u64,
    /// Highest backoff level tracked (0 = the boot constant).
    #[serde(default)]
    pub exec_backoff_level: u32,
    /// Cooldown for transient/unmatched errors (0 = the boot constant).
    #[serde(default)]
    pub exec_transient_timeout_ms: u64,
    /// How long to wait for one model probe (0 = the boot constant).
    #[serde(default)]
    pub exec_probe_ttl_ms: u64,
    /// How long a probe result is reused (0 = the boot constant).
    #[serde(default)]
    pub exec_probe_max_age_ms: u64,
}

/// One combo's strategy override, as state reports it.
///
/// Every field optional: upstream persists only what the user changed, so an absent
/// tuning value means "use the default", not "reset to the default".
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ComboStrategyOverride {
    #[serde(default)]
    pub fallback_strategy: Option<String>,
    #[serde(default)]
    pub min_panel: Option<u32>,
    #[serde(default)]
    pub straggler_grace_ms: Option<u64>,
    #[serde(default)]
    pub panel_hard_timeout_ms: Option<u64>,
}

/// One account-cooldown report.
#[derive(Debug)]
pub(crate) struct Cooldown<'a> {
    pub connection_id: &'a str,
    /// Model that failed, for a per-model lock.
    pub model: Option<&'a str>,
    pub status: u16,
    pub reason: &'a str,
    pub duration_ms: u64,
    /// Present when the failure was quota-style.
    pub backoff_level: Option<u32>,
}

/// Client for the state service.
///
/// Maximum usage reports allowed to be awaiting a state-service POST.
///
/// Usage is best-effort and must not turn a five-second state timeout into an unbounded task queue
/// under load. Once the limit is reached, new reports are dropped with a warning rather than
/// retaining their payloads and timers until state comes back.
const MAX_INFLIGHT_USAGE_REPORTS: usize = 1024;

#[derive(Debug)]
struct UsageQueue {
    permits: std::sync::Arc<tokio::sync::Semaphore>,
}

impl UsageQueue {
    fn new() -> Self {
        Self {
            permits: std::sync::Arc::new(tokio::sync::Semaphore::new(MAX_INFLIGHT_USAGE_REPORTS)),
        }
    }

    fn try_acquire(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        self.permits.clone().try_acquire_owned().ok()
    }
}

impl Clone for UsageQueue {
    fn clone(&self) -> Self {
        Self {
            permits: self.permits.clone(),
        }
    }
}

type CachedContext = Option<(std::time::Instant, std::sync::Arc<RoutingContext>)>;

/// Coalesce repeated success bookkeeping and keep slow state writes bounded.
const MAX_PENDING_COOLDOWN_CLEARS: usize = 1024;
type CooldownClearKey = (String, Option<String>);

#[derive(Debug, Default)]
struct CooldownClearQueue {
    pending: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<CooldownClearKey>>>,
}

impl Clone for CooldownClearQueue {
    fn clone(&self) -> Self {
        Self {
            pending: std::sync::Arc::clone(&self.pending),
        }
    }
}

impl CooldownClearQueue {
    fn try_insert(&self, key: CooldownClearKey) -> bool {
        let Ok(mut pending) = self.pending.lock() else {
            return false;
        };
        if pending.contains(&key) || pending.len() >= MAX_PENDING_COOLDOWN_CLEARS {
            return false;
        }
        pending.insert(key)
    }

    fn remove(&self, key: &CooldownClearKey) {
        if let Ok(mut pending) = self.pending.lock() {
            pending.remove(key);
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.pending.lock().map_or(0, |pending| pending.len())
    }
}

#[derive(Debug, Clone)]
pub(crate) struct StateClient {
    client: reqwest::Client,
    base: String,
    cooldown_clears: CooldownClearQueue,
    /// Last routing context read, with the instant it was read.
    ///
    /// One non-streaming request reads the routing context three times — once to decide whether an
    /// API key is required, once for the PXPIPE settings, once to resolve the target — and gets
    /// identical bytes each time. At ~1.7ms a round trip that was ~3.4ms of pure waste per request,
    /// against a total router overhead of 14.3ms.
    ///
    /// A short TTL rather than invalidation-on-write: the three reads happen microseconds apart, so
    /// any TTL above a millisecond collapses them. 250ms bounds how long a dashboard change takes to
    /// take effect, which is below the point a user would notice, and it needs no invalidation
    /// wiring between services to stay correct.
    context: std::sync::Arc<std::sync::RwLock<CachedContext>>,
    /// Bounds how many spawned usage POSTs can be awaiting state at once.
    ///
    /// Usage recording is fire-and-forget, and each POST can block for the five-second state
    /// timeout. Without a bound, a state outage under load accumulates one task and one retained
    /// report per request for the whole timeout window.
    usage_slots: UsageQueue,
}

/// How long a cached routing context stays usable.
const CONTEXT_TTL: std::time::Duration = std::time::Duration::from_millis(250);

impl Default for StateClient {
    fn default() -> Self {
        Self::from_env()
    }
}

impl StateClient {
    /// Client pointed at `NULLROUTER_STATE_ADDR`, or the default loopback port.
    pub(crate) fn from_env() -> Self {
        let addr = state_addr(|name| std::env::var(name).ok());
        Self::new(&addr)
    }

    /// Client for an explicit `host:port`.
    pub(crate) fn new(addr: &str) -> Self {
        Self {
            client: reqwest::Client::builder()
                .timeout(STATE_TIMEOUT)
                .build()
                .unwrap_or_default(),
            base: format!("http://{addr}"),
            cooldown_clears: CooldownClearQueue::default(),
            context: std::sync::Arc::default(),
            usage_slots: UsageQueue::new(),
        }
    }

    /// Ask state for the next connection to try.
    pub(crate) async fn select_credentials(
        &self,
        provider: &str,
        model: Option<&str>,
        exclude: &[String],
    ) -> Selection {
        self.select_credentials_pinned(provider, model, exclude, None)
            .await
    }

    /// [`Self::select_credentials`], optionally pinned to one connection.
    ///
    /// The pin is honoured only when that connection is available; state falls back
    /// to its normal strategy otherwise. Used by the async video endpoints, where a
    /// job can only be polled by the account that created it.
    pub(crate) async fn select_credentials_pinned(
        &self,
        provider: &str,
        model: Option<&str>,
        exclude: &[String],
        preferred: Option<&str>,
    ) -> Selection {
        let url = format!("{}/internal/v1/credentials/select", self.base);
        let payload = json!({
            "provider": provider,
            "model": model,
            "exclude": exclude,
            "preferredConnectionId": preferred,
        });

        let response = match self.client.post(&url).json(&payload).send().await {
            Ok(response) => response,
            Err(error) => {
                return Selection::Unavailable {
                    message: format!("state service unreachable: {error}"),
                };
            }
        };

        let parsed = match response.json::<SelectionResponse>().await {
            Ok(parsed) => parsed,
            Err(error) => {
                return Selection::Unavailable {
                    message: format!("state service returned an unreadable response: {error}"),
                };
            }
        };

        match parsed.status.as_str() {
            "selected" => parsed.credentials.map_or_else(
                || Selection::Unavailable {
                    message: "state reported a selection without credentials".to_owned(),
                },
                |credentials| Selection::Selected(Box::new(credentials)),
            ),
            "no_credentials" => Selection::NoCredentials {
                message: parsed
                    .message
                    .unwrap_or_else(|| format!("No active credentials for provider: {provider}")),
            },
            "all_rate_limited" => Selection::AllRateLimited {
                retry_at_ms: parsed.retry_at_ms.unwrap_or_default(),
                last_error: parsed.last_error,
                last_error_code: parsed.last_error_code,
            },
            "exhausted" => Selection::Exhausted,
            other => Selection::Unavailable {
                message: format!("state returned an unknown selection status: {other}"),
            },
        }
    }

    /// Lock a connection after a failure. Best-effort: a failure here must not
    /// mask the provider error being reported.
    pub(crate) async fn mark_unavailable(&self, cooldown: &Cooldown<'_>) {
        let url = format!("{}/internal/v1/credentials/unavailable", self.base);
        let payload = json!({
            "connectionId": cooldown.connection_id,
            "model": cooldown.model,
            "status": cooldown.status,
            "reason": cooldown.reason,
            "cooldownMs": cooldown.duration_ms,
            "backoffLevel": cooldown.backoff_level,
        });
        if let Err(error) = self.client.post(&url).json(&payload).send().await {
            tracing::warn!(
                %error,
                connection_id = cooldown.connection_id,
                "failed to record account cooldown"
            );
        }
    }

    /// Clear a connection's error state after a success. Best-effort.
    pub(crate) async fn clear_error(&self, connection_id: &str, model: Option<&str>) {
        let url = format!("{}/internal/v1/credentials/clear-error", self.base);
        let payload = json!({ "connectionId": connection_id, "model": model });
        if let Err(error) = self.client.post(&url).json(&payload).send().await {
            tracing::warn!(%error, connection_id, "failed to clear account error");
        }
    }

    /// Best-effort cooldown clearing after success, without adding a state round trip to the
    /// response path. Repeated successes for one connection/model coalesce while the write is
    /// pending; the queue is capped so a slow state service cannot create unbounded tasks.
    pub(crate) fn defer_clear_error(&self, connection_id: &str, model: Option<&str>) {
        let key = (connection_id.to_owned(), model.map(str::to_owned));
        if !self.cooldown_clears.try_insert(key.clone()) {
            return;
        }
        let client = self.clone();
        tokio::spawn(async move {
            client.clear_error(&key.0, key.1.as_deref()).await;
            client.cooldown_clears.remove(&key);
        });
    }

    /// Persist a refreshed OAuth credential.
    ///
    /// `false` when the write did not land, so the caller can say the new token is
    /// in memory only — the next process to serve this connection will refresh
    /// again rather than reuse a token it never saw.
    pub(crate) async fn store_refreshed(&self, payload: &Value) -> bool {
        let url = format!("{}/internal/v1/credentials/refresh", self.base);
        match self.client.post(&url).json(payload).send().await {
            Ok(response) => response.status().is_success(),
            Err(error) => {
                tracing::warn!(%error, "failed to persist refreshed credentials");
                false
            }
        }
    }

    /// Reserve a bounded slot for a spawned usage POST.
    ///
    /// The returned permit is held by the task until its POST completes or times out. `None` means
    /// state is already slow enough that retaining another best-effort report would be worse than
    /// dropping it.
    pub(crate) fn try_reserve_usage_slot(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        self.usage_slots.try_acquire()
    }

    /// Record usage. Best-effort: telemetry must never fail a request.
    pub(crate) async fn record_usage(&self, report: &UsageReport) {
        let url = format!("{}/internal/v1/usage", self.base);
        if let Err(error) = self.client.post(&url).json(report).send().await {
            tracing::warn!(%error, "failed to record usage");
        }
    }

    /// Ask state for one live `/v1` admission decision.
    ///
    /// The required setting and key verdict must be read atomically from state. Neither belongs in
    /// the routing-context cache: stale `requireApiKey=false` is an authorization bypass, and a
    /// cached valid key would accept a revocation during its TTL.
    pub(crate) async fn api_key_gate(
        &self,
        api_key: Option<&str>,
    ) -> Option<nullrouter_contracts::ApiKeyGateResponse> {
        let url = format!(
            "{}{}",
            self.base,
            nullrouter_contracts::INTERNAL_API_KEY_GATE_PATH
        );
        let payload = json!({ "apiKey": api_key });
        match self.client.post(&url).json(&payload).send().await {
            Ok(response) => match response.json().await {
                Ok(gate) => Some(gate),
                Err(error) => {
                    tracing::warn!(%error, "API-key gate response was invalid; denying request");
                    None
                }
            },
            Err(error) => {
                tracing::warn!(%error, "API-key gate request failed; denying request");
                None
            }
        }
    }

    /// Fetch combos and routing settings.
    ///
    /// Falls back to defaults when state is unreachable, so a state outage
    /// degrades routing rather than failing every request.
    /// Cached for [`CONTEXT_TTL`]; see the field comment on [`StateClient::context`].
    pub(crate) async fn routing_context(&self) -> std::sync::Arc<RoutingContext> {
        if let Some(cached) = self.cached_context() {
            return cached;
        }
        let fresh = std::sync::Arc::new(self.fetch_routing_context().await);
        if let Ok(mut slot) = self.context.write() {
            *slot = Some((std::time::Instant::now(), std::sync::Arc::clone(&fresh)));
        }
        fresh
    }

    /// The cached context, if it is still within the TTL.
    ///
    /// A poisoned lock is treated as a miss rather than a panic: the cost is a round trip.
    fn cached_context(&self) -> Option<std::sync::Arc<RoutingContext>> {
        let slot = self.context.read().ok()?;
        let (read_at, context) = slot.as_ref()?;
        let cached = (read_at.elapsed() < CONTEXT_TTL).then(|| std::sync::Arc::clone(context));
        drop(slot);
        cached
    }

    async fn fetch_routing_context(&self) -> RoutingContext {
        let url = format!("{}/internal/v1/routing-context", self.base);
        match self.client.get(&url).send().await {
            Ok(response) => response.json::<RoutingContext>().await.unwrap_or_default(),
            Err(error) => {
                tracing::warn!(%error, "failed to read routing context; using defaults");
                RoutingContext::default()
            }
        }
    }

    /// Credentials for the connections whose model list must be asked for.
    ///
    /// One call for all of them, and read-only: `credentials/select` advances
    /// round-robin under a write lock, so probing through it would let listing models
    /// change which connection the next real request uses.
    ///
    /// An empty list on failure means `/v1/models` reports what it can from the
    /// registry instead of failing outright.
    pub(crate) async fn probe_targets(&self) -> Vec<ProbeTarget> {
        let url = format!("{}/internal/v1/probe-targets", self.base);
        match self.client.get(&url).send().await {
            Ok(response) => response
                .json::<ProbeTargetsResponse>()
                .await
                .map(|parsed| parsed.targets)
                .unwrap_or_default(),
            Err(error) => {
                tracing::warn!(%error, "failed to read probe targets; not probing");
                Vec::new()
            }
        }
    }
}

/// The probe targets state reported.
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct ProbeTargetsResponse {
    #[serde(default)]
    pub targets: Vec<ProbeTarget>,
}

/// One connection whose provider can be asked for a model list.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProbeTarget {
    pub connection_id: String,
    pub provider: String,
    pub credentials: Credentials,
}

#[cfg(test)]
mod usage_queue_tests {
    use super::{MAX_INFLIGHT_USAGE_REPORTS, UsageQueue};

    #[test]
    fn usage_queue_is_bounded_and_recovers_when_permits_drop() {
        // A state outage must not create unbounded five-second usage POST tasks. Every permit
        // corresponds to exactly one such task; the next report is dropped until one completes.
        let queue = UsageQueue::new();
        let mut held = Vec::with_capacity(MAX_INFLIGHT_USAGE_REPORTS);
        for _ in 0..MAX_INFLIGHT_USAGE_REPORTS {
            held.push(queue.try_acquire().expect("capacity should remain"));
        }
        assert!(
            queue.try_acquire().is_none(),
            "the queue must have a hard ceiling"
        );
        let permit = held.pop();
        drop(permit);
        assert!(
            queue.try_acquire().is_some(),
            "a completed POST should free its slot"
        );
    }
}

#[cfg(test)]
mod cooldown_clear_queue_tests {
    use super::{CooldownClearQueue, MAX_PENDING_COOLDOWN_CLEARS};

    #[test]
    fn duplicate_successes_for_one_connection_model_are_coalesced() {
        let queue = CooldownClearQueue::default();
        let key = ("connection-a".to_owned(), Some("model-a".to_owned()));
        assert!(queue.try_insert(key.clone()));
        assert!(!queue.try_insert(key.clone()));
        assert_eq!(queue.len(), 1);
        queue.remove(&key);
        assert!(queue.try_insert(key));
    }

    #[test]
    fn cooldown_clear_queue_is_bounded_and_recovers_after_completion() {
        let queue = CooldownClearQueue::default();
        let held: Vec<_> = (0..MAX_PENDING_COOLDOWN_CLEARS)
            .map(|index| (format!("connection-{index}"), None))
            .collect();
        for key in &held {
            assert!(queue.try_insert(key.clone()));
        }
        assert_eq!(queue.len(), MAX_PENDING_COOLDOWN_CLEARS);
        assert!(!queue.try_insert(("overflow".to_owned(), None)));
        if let Some(key) = held.first() {
            queue.remove(key);
        }
        assert!(queue.try_insert(("after-completion".to_owned(), None)));
        assert_eq!(queue.len(), MAX_PENDING_COOLDOWN_CLEARS);
    }
}

fn state_addr(get: impl Fn(&str) -> Option<String>) -> String {
    get("NULLROUTER_STATE_ADDR")
        .filter(|addr| !addr.trim().is_empty())
        .unwrap_or_else(|| {
            let base = get("NULLROUTER_BASE_PORT")
                .and_then(|value| value.parse::<u16>().ok())
                .or_else(|| {
                    get("PORT")
                        .or_else(|| get("NULLROUTER_RUNTIME_PORT"))
                        .and_then(|value| value.parse::<u16>().ok())
                        .and_then(|port| port.checked_sub(4))
                })
                .unwrap_or(20128);
            format!("127.0.0.1:{}", u32::from(base) + 6)
        })
}

#[cfg(test)]
mod state_endpoint_tests {
    use super::state_addr;

    #[test]
    fn state_address_follows_stack_and_prefers_explicit_override() {
        let settings = [
            ("NULLROUTER_RUNTIME_PORT", "40004"),
            ("PORT", "40504"),
            ("NULLROUTER_BASE_PORT", "41000"),
            ("NULLROUTER_STATE_ADDR", "localhost:42000"),
        ];
        let expected = [
            "127.0.0.1:20134",
            "127.0.0.1:40006",
            "127.0.0.1:40506",
            "127.0.0.1:41006",
            "localhost:42000",
        ];
        for (count, expected) in expected.into_iter().enumerate() {
            let addr = state_addr(|key| {
                settings
                    .iter()
                    .take(count)
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| (*v).to_owned())
            });
            assert_eq!(addr, expected);
        }
    }
}
