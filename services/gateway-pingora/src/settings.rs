//! The state service's settings projection for the request path.
//!
//! The gateway reads only the knobs it enforces — the control-plane rate limit
//! — and caches the projection for 250ms: a per-request state round trip would
//! put the state service on the hot path of every `/api/*` call. A failed
//! refresh serves the last good projection, so a state blip must not flap the
//! limit to its boot default mid-attack.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use thiserror::Error;

use crate::auth::AuthClientError;
use crate::throttle::ThrottleConfig;

const SETTINGS_TIMEOUT: Duration = Duration::from_secs(2);
const SETTINGS_TTL: Duration = Duration::from_millis(250);

/// A client the proxy needs could not be built.
#[derive(Debug, Error)]
pub enum ProxyClientError {
    #[error("failed to construct the Auth HTTP client")]
    Auth(#[from] AuthClientError),
    #[error("failed to construct the settings HTTP client")]
    Settings(#[from] SettingsClientError),
}

#[derive(Debug, Error)]
pub enum SettingsClientError {
    #[error("failed to construct the settings HTTP client")]
    ClientBuild(#[source] reqwest::Error),
    #[error("settings returned HTTP status {status}")]
    Status { status: u16 },
    #[error("settings transport failed")]
    Transport(#[source] reqwest::Error),
}

/// The settings the edge enforces, as the projection reports them.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GatewaySettings {
    /// Control-plane requests per second on `/api/*` (0 = the env var, else off).
    #[serde(default)]
    pub api_rate_limit_per_second: f64,
    /// Requests one caller may spend at once (0 = one second's worth of the rate).
    #[serde(default)]
    pub api_rate_limit_burst: f64,
}

impl GatewaySettings {
    /// The throttle config these settings describe.
    ///
    /// A positive persisted rate wins; 0 falls back to the boot environment
    /// (off when that is unset too). A burst of 0 reads as one second's worth,
    /// the same default the environment applies, so a click that fires several
    /// requests is never refused.
    pub(crate) fn throttle(&self, from_env: Option<ThrottleConfig>) -> Option<ThrottleConfig> {
        let per_second = self.api_rate_limit_per_second;
        if per_second <= 0.0 || !per_second.is_finite() {
            return from_env;
        }
        let burst = if self.api_rate_limit_burst > 0.0 && self.api_rate_limit_burst.is_finite() {
            self.api_rate_limit_burst
        } else {
            per_second
        };
        Some(ThrottleConfig { per_second, burst })
    }
}

/// The settings reader, shared by the proxy's workers.
#[derive(Debug, Clone)]
pub(crate) struct SettingsClient {
    client: reqwest::Client,
    endpoint: String,
    ttl: Duration,
    cache: Arc<Mutex<Option<CacheEntry>>>,
}

/// One cached settings projection: when it was read and what it said.
type CacheEntry = (Instant, Arc<GatewaySettings>);

impl SettingsClient {
    pub(crate) fn new(addr: SocketAddr) -> Result<Self, SettingsClientError> {
        let client = reqwest::Client::builder()
            .connect_timeout(SETTINGS_TIMEOUT)
            .timeout(SETTINGS_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(SettingsClientError::ClientBuild)?;
        Ok(Self {
            client,
            endpoint: format!("http://{addr}/internal/v1/settings"),
            ttl: SETTINGS_TTL,
            cache: Arc::default(),
        })
    }

    /// A test constructor with a short TTL, so expiry is observable without waiting.
    #[cfg(test)]
    fn with_ttl(addr: SocketAddr, ttl: Duration) -> Result<Self, SettingsClientError> {
        let mut client = Self::new(addr)?;
        client.ttl = ttl;
        Ok(client)
    }

    /// The cached settings, refreshed when the TTL has elapsed.
    ///
    /// A transport failure serves the last good projection; with none cached,
    /// the defaults (zeros) are returned, which read as "the boot environment
    /// decides".
    pub(crate) async fn settings(&self) -> Arc<GatewaySettings> {
        if let Some(cached) = self.cached() {
            return cached;
        }
        match self.fetch().await {
            Ok(settings) => {
                let settings = Arc::new(settings);
                if let Ok(mut slot) = self.cache.lock() {
                    *slot = Some((Instant::now(), Arc::clone(&settings)));
                }
                settings
            }
            Err(error) => {
                tracing::warn!(%error, "settings read failed; using the boot environment");
                self.stale().unwrap_or_default()
            }
        }
    }

    fn cached(&self) -> Option<Arc<GatewaySettings>> {
        let slot = self.cache.lock().ok()?;
        let (read_at, settings) = slot.as_ref()?;
        let cached = (read_at.elapsed() <= self.ttl).then(|| Arc::clone(settings));
        drop(slot);
        cached
    }

    fn stale(&self) -> Option<Arc<GatewaySettings>> {
        let slot = self.cache.lock().ok()?;
        let (_, settings) = slot.as_ref()?;
        Some(Arc::clone(settings))
    }

    async fn fetch(&self) -> Result<GatewaySettings, SettingsClientError> {
        let response = self
            .client
            .get(&self.endpoint)
            .send()
            .await
            .map_err(SettingsClientError::Transport)?;
        let status = response.status();
        if !status.is_success() {
            return Err(SettingsClientError::Status {
                status: status.as_u16(),
            });
        }
        response
            .json::<GatewaySettings>()
            .await
            .map_err(SettingsClientError::Transport)
    }
}

#[cfg(test)]
mod tests {
    use super::{GatewaySettings, SettingsClient};
    use crate::throttle::ThrottleConfig;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    const BODY: &str = r#"{"apiRateLimitPerSecond":10.5,"apiRateLimitBurst":30}"#;

    /// A loopback responder that answers every connection with `body` and counts
    /// them. `Connection: close` forces one connection per fetch, so the count is
    /// the fetch count.
    fn mock_settings(body: &str) -> (SocketAddr, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&hits);
        let body = body.to_owned();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                counter.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len(),
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        (addr, hits)
    }

    #[tokio::test]
    async fn the_client_caches_within_the_ttl() {
        let (addr, hits) = mock_settings(BODY);
        let client = SettingsClient::with_ttl(addr, Duration::from_millis(40)).expect("client");

        let first = client.settings().await;
        let second = client.settings().await;
        assert!((first.api_rate_limit_per_second - 10.5).abs() < f64::EPSILON);
        assert!((second.api_rate_limit_burst - 30.0).abs() < f64::EPSILON);
        assert_eq!(hits.load(Ordering::SeqCst), 1, "the second read re-fetched");

        // Past the TTL the projection is read again.
        std::thread::sleep(Duration::from_millis(60));
        client.settings().await;
        assert_eq!(hits.load(Ordering::SeqCst), 2, "the stale read was served");
    }

    #[test]
    fn a_positive_rate_wins_over_the_environment() {
        let settings = GatewaySettings {
            api_rate_limit_per_second: 20.0,
            api_rate_limit_burst: 40.0,
        };
        let boot = ThrottleConfig {
            per_second: 5.0,
            burst: 5.0,
        };
        let config = settings.throttle(Some(boot)).expect("a limit");
        assert!((config.per_second - 20.0).abs() < f64::EPSILON);
        assert!((config.burst - 40.0).abs() < f64::EPSILON);
    }

    #[test]
    fn an_unset_rate_falls_back_to_the_environment() {
        let settings = GatewaySettings::default();
        let boot = ThrottleConfig {
            per_second: 5.0,
            burst: 5.0,
        };
        let config = settings.throttle(Some(boot)).expect("the boot limit");
        assert!((config.per_second - 5.0).abs() < f64::EPSILON);

        // With no boot limit either, the edge stays unthrottled.
        assert!(settings.throttle(None).is_none());
    }

    #[test]
    fn a_zero_burst_reads_as_one_seconds_worth() {
        let settings = GatewaySettings {
            api_rate_limit_per_second: 10.0,
            api_rate_limit_burst: 0.0,
        };
        let config = settings.throttle(None).expect("a limit");
        assert!((config.burst - 10.0).abs() < f64::EPSILON);
    }
}
