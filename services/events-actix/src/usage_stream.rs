//! Live usage SSE.
//!
//! Replaces the single static frame that `/api/usage/stream` previously
//! returned: this polls `nullrouter-state` and streams a fresh `usage` event on
//! each tick, so the dashboard's telemetry updates without a page reload.
//! Mirrors the event names upstream's `/api/usage/stream` emits.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// How often to re-read usage. Matches upstream's dashboard cadence closely
/// enough to feel live without hammering the state service.
const POLL_INTERVAL: Duration = Duration::from_secs(2);
/// A single read must not stall the stream.
const READ_TIMEOUT: Duration = Duration::from_secs(3);
/// Recent requests carried in each frame.
const RECENT_LIMIT: usize = 20;

/// The `usage` event payload.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UsageFrame {
    /// `true` once real telemetry is flowing, so the UI can distinguish an
    /// empty dashboard from an unwired one.
    pub live_telemetry: bool,
    pub requests_today: u64,
    pub tokens_today: u64,
    /// The recorded cost estimate for today, or empty when nothing was recorded.
    pub estimated_cost: String,
    /// State's usage records, forwarded without projecting away `apiKeyId` or optional `costUsd`.
    pub recent_requests: Vec<Value>,
}

impl UsageFrame {
    /// The frame sent when state cannot be read.
    pub(crate) const fn offline() -> Self {
        Self {
            live_telemetry: false,
            requests_today: 0,
            tokens_today: 0,
            estimated_cost: String::new(),
            recent_requests: Vec::new(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct RecordsResponse {
    #[serde(default)]
    records: Vec<Value>,
}

/// Reads usage snapshots from the state service.
#[derive(Debug, Clone)]
pub struct UsageReader {
    client: reqwest::Client,
    base: String,
}

impl Default for UsageReader {
    fn default() -> Self {
        Self::from_env()
    }
}

impl UsageReader {
    /// Reader pointed at `NULLROUTER_STATE_ADDR`, or the default loopback port.
    pub fn from_env() -> Self {
        let addr = crate::console_logs::state_addr(|name| std::env::var(name).ok());
        Self::new(&addr)
    }

    /// Reader for an explicit `host:port`.
    pub fn new(addr: &str) -> Self {
        Self {
            client: reqwest::Client::builder()
                .timeout(READ_TIMEOUT)
                .build()
                .unwrap_or_default(),
            base: format!("http://{addr}"),
        }
    }

    /// Current usage snapshot, or the offline frame when state is unreachable.
    pub(crate) async fn snapshot(&self) -> UsageFrame {
        let stats = self.read_json("/internal/v1/usage/stats").await;
        let Some(stats) = stats else {
            return UsageFrame::offline();
        };

        let records = self
            .read_json(&format!(
                "/internal/v1/usage/records?sinceMs=0&limit={RECENT_LIMIT}"
            ))
            .await
            .and_then(|value| serde_json::from_value::<RecordsResponse>(value).ok())
            .map(|parsed| parsed.records)
            .unwrap_or_default();

        // The today window comes from state's own aggregate, which sums the
        // retained ring — not the since-inception counters.
        let read = |key: &str| stats.get(key).and_then(Value::as_u64).unwrap_or(0);
        let cost_today = stats.get("costToday").and_then(Value::as_f64);

        UsageFrame {
            // State answered, so telemetry is wired even at zero volume.
            live_telemetry: true,
            requests_today: read("requestsToday"),
            tokens_today: read("tokensToday"),
            estimated_cost: cost_today
                .map(|cost| format!("${cost:.2}"))
                .unwrap_or_default(),
            recent_requests: records,
        }
    }

    async fn read_json(&self, path: &str) -> Option<Value> {
        let url = format!("{}{path}", self.base);
        match self.client.get(&url).send().await {
            Ok(response) => response.json::<Value>().await.ok(),
            Err(error) => {
                tracing::debug!(%error, path, "usage read failed");
                None
            }
        }
    }
}

/// Serialize one SSE event.
pub(crate) fn sse_event<T: Serialize>(event: &str, data: &T) -> String {
    let payload = serde_json::to_string(data).unwrap_or_else(|_| "{}".to_owned());
    format!("event: {event}\ndata: {payload}\n\n")
}

/// The opening `connected` frame.
pub(crate) fn connected_frame(service: &str) -> String {
    sse_event(
        "connected",
        &json!({ "service": service, "stream": "usage", "connected": true }),
    )
}

/// Poll interval for the live stream.
pub(crate) const fn poll_interval() -> Duration {
    POLL_INTERVAL
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use actix_web::{App, HttpServer, web};
    use serde_json::{Value, json};

    use super::{UsageFrame, UsageReader, connected_frame, sse_event};

    #[test]
    fn offline_frame_marks_telemetry_unavailable() {
        let frame = UsageFrame::offline();
        assert!(!frame.live_telemetry);
        assert_eq!(frame.requests_today, 0);
        assert_eq!(frame.estimated_cost, "");
        assert!(frame.recent_requests.is_empty());
    }

    #[test]
    fn frames_are_sse_encoded_with_event_names() {
        let frame = sse_event("usage", &json!({ "a": 1 }));
        assert_eq!(frame, "event: usage\ndata: {\"a\":1}\n\n");

        let connected = connected_frame("nullrouter-events");
        assert!(connected.starts_with("event: connected\n"), "{connected}");
        assert!(connected.contains("\"stream\":\"usage\""), "{connected}");
        assert!(connected.ends_with("\n\n"));
    }

    #[test]
    fn usage_frame_serializes_camel_case() {
        let frame = UsageFrame::offline();
        let value = serde_json::to_value(&frame).expect("serializes");
        assert!(value.get("liveTelemetry").is_some());
        assert!(value.get("requestsToday").is_some());
        assert!(value.get("recentRequests").is_some());
        // snake_case keys must not leak into the wire shape.
        assert!(value.get("live_telemetry").is_none());
    }

    #[actix_rt::test]
    async fn usage_event_preserves_key_ids_and_optional_costs()
    -> Result<(), Box<dyn std::error::Error>> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        let server = HttpServer::new(|| {
            App::new()
                .route(
                    "/internal/v1/usage/stats",
                    web::get().to(|| async {
                        web::Json(json!({"requestsToday": 1, "tokensToday": 9, "costToday": null}))
                    }),
                )
                .route(
                    "/internal/v1/usage/records",
                    web::get().to(|| async {
                        web::Json(json!({"records": [
                            {"apiKeyId": "key_today", "totalTokens": 9},
                            {"apiKeyId": "key_yesterday", "totalTokens": 0, "costUsd": 0.0},
                        ]}))
                    }),
                )
        })
        .workers(1)
        .listen(listener)?
        .run();
        let handle = server.handle();
        actix_web::rt::spawn(server);

        let snapshot = UsageReader::new(&addr.to_string()).snapshot().await;
        handle.stop(false).await;
        let event = sse_event("usage", &snapshot);
        let data = event
            .lines()
            .find_map(|line| line.strip_prefix("data: "))
            .ok_or("missing SSE data")?;
        let data: Value = serde_json::from_str(data)?;
        assert_eq!(data.get("estimatedCost"), Some(&json!("")));
        assert_eq!(
            data.pointer("/recentRequests/0/apiKeyId"),
            Some(&json!("key_today"))
        );
        assert!(data.pointer("/recentRequests/0/costUsd").is_none());
        assert_eq!(
            data.pointer("/recentRequests/1/apiKeyId"),
            Some(&json!("key_yesterday"))
        );
        assert_eq!(data.pointer("/recentRequests/1/costUsd"), Some(&json!(0.0)));
        Ok(())
    }
}
