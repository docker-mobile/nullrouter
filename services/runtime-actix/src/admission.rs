//! Process-wide limits for chat upstream attempts. `NULLROUTER_PROVIDER_ADMISSION`
//! is a JSON object keyed by resolved provider ID, e.g.
//! `{"openai":{"maxInFlight":8,"maxPending":4}}`. Unlisted providers are
//! unlimited. Omit `maxPending` (or set it to zero) to reject instead of wait.
//! Read once per runtime process; no state lookup on the dispatch path.

use std::collections::BTreeMap;
use std::num::NonZeroUsize;
use std::sync::LazyLock;

use serde::Deserialize;
use tokio::sync::Semaphore;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Limits {
    max_in_flight: NonZeroUsize,
    #[serde(default)]
    max_pending: usize,
}

struct Gate {
    running: Semaphore,
    pending: Semaphore,
}

type Gates = BTreeMap<String, Gate>;

fn parse(config: &str) -> Result<Gates, &'static str> {
    let limits: BTreeMap<String, Limits> =
        serde_json::from_str(config).map_err(|_| "invalid provider admission configuration")?;
    limits
        .into_iter()
        .map(|(id, limits)| {
            if limits.max_in_flight.get() > Semaphore::MAX_PERMITS
                || limits.max_pending > Semaphore::MAX_PERMITS
            {
                return Err("provider admission limit is too large");
            }
            Ok((
                id,
                Gate {
                    running: Semaphore::new(limits.max_in_flight.get()),
                    pending: Semaphore::new(limits.max_pending),
                },
            ))
        })
        .collect()
}

static PROVIDERS: LazyLock<Result<Gates, &'static str>> =
    LazyLock::new(|| match std::env::var("NULLROUTER_PROVIDER_ADMISSION") {
        Ok(config) => parse(&config),
        Err(std::env::VarError::NotPresent) => Ok(Gates::new()),
        Err(std::env::VarError::NotUnicode(_)) => Err("invalid provider admission configuration"),
    });

pub(crate) struct Permit<'a>(Option<tokio::sync::SemaphorePermit<'a>>);

impl Permit<'_> {
    /// Stop the upstream reader on disconnect even if it is waiting for its
    /// next byte. Release before telemetry I/O, not when the detached task ends.
    pub(crate) async fn read<T>(
        self,
        closed: impl Future<Output = ()>,
        pipe: impl Future<Output = T>,
    ) -> Option<T> {
        let Some(_slot) = self.0 else {
            return Some(pipe.await);
        };
        tokio::select! {
            biased;
            () = closed => None,
            result = pipe => Some(result),
        }
    }
}

pub(crate) async fn acquire(provider: &str) -> Result<Permit<'static>, &'static str> {
    let providers = PROVIDERS.as_ref().map_err(|&message| message)?;
    acquire_in(providers, provider).await
}

async fn acquire_in<'a>(providers: &'a Gates, provider: &str) -> Result<Permit<'a>, &'static str> {
    const BUSY: &str = "Provider admission limit reached";
    let Some(gate) = providers.get(provider) else {
        return Ok(Permit(None));
    };
    if let Ok(slot) = gate.running.try_acquire() {
        return Ok(Permit(Some(slot)));
    }
    // A queued future owns its pending slot. Dropping it gives back both the
    // slot and its place in the running semaphore's FIFO without a cleanup task.
    let _pending = gate.pending.try_acquire().map_err(|_| BUSY)?;
    let slot = gate.running.acquire().await.map_err(|_| BUSY)?;
    Ok(Permit(Some(slot)))
}

#[cfg(test)]
mod tests {
    use super::{acquire_in, parse};
    use futures_util::{FutureExt, poll};
    use std::future::{pending, ready};
    use tokio::sync::mpsc;

    #[tokio::test]
    async fn saturated_provider_a_does_not_delay_provider_b() {
        let gates = parse(r#"{"a":{"maxInFlight":1,"maxPending":1},"b":{"maxInFlight":2}}"#)
            .expect("valid limits");
        let _active = acquire_in(&gates, "a").await.expect("first A");
        let mut waiting = Box::pin(acquire_in(&gates, "a"));
        assert!(poll!(&mut waiting).is_pending());

        let _b1 = acquire_in(&gates, "b")
            .now_or_never()
            .expect("B must not wait")
            .expect("first B");
        let _b2 = acquire_in(&gates, "b")
            .now_or_never()
            .expect("B must not wait")
            .expect("second B");
        assert!(
            acquire_in(&gates, "b")
                .now_or_never()
                .expect("reject without waiting")
                .is_err()
        );
    }

    #[tokio::test]
    async fn cancelled_waiter_frees_its_pending_slot() {
        let gates = parse(r#"{"a":{"maxInFlight":1,"maxPending":1}}"#).expect("valid limits");
        let active = acquire_in(&gates, "a").await.expect("first A");
        let mut cancelled = Box::pin(acquire_in(&gates, "a"));
        assert!(poll!(&mut cancelled).is_pending());
        assert!(
            acquire_in(&gates, "a")
                .now_or_never()
                .expect("queue full")
                .is_err()
        );

        drop(cancelled);
        let mut replacement = Box::pin(acquire_in(&gates, "a"));
        assert!(poll!(&mut replacement).is_pending());
        drop(active);
        assert!(
            replacement
                .now_or_never()
                .expect("woken replacement")
                .is_ok()
        );
    }

    #[tokio::test]
    async fn stream_abort_releases_a_stalled_provider_without_another_frame() {
        let gates = parse(r#"{"a":{"maxInFlight":1}}"#).expect("valid limits");
        let active = acquire_in(&gates, "a").await.expect("first A");
        let (tx, rx) = mpsc::channel::<String>(1);
        let mut stream = Box::pin(active.read(tx.closed(), pending::<()>()));
        assert!(poll!(&mut stream).is_pending());
        assert!(
            acquire_in(&gates, "a")
                .now_or_never()
                .expect("reject while streaming")
                .is_err()
        );

        drop(rx);
        assert_eq!(stream.now_or_never(), Some(None));
        assert!(
            acquire_in(&gates, "a")
                .now_or_never()
                .expect("freed on abort")
                .is_ok()
        );
    }

    #[tokio::test]
    async fn stream_completion_or_error_releases_before_reader_cleanup() {
        let gates = parse(r#"{"a":{"maxInFlight":1}}"#).expect("valid limits");
        for result in [Ok(()), Err("upstream failed")] {
            let permit = acquire_in(&gates, "a").await.expect("admitted");
            assert_eq!(permit.read(pending(), ready(result)).await, Some(result));
        }
        assert!(
            acquire_in(&gates, "a")
                .now_or_never()
                .expect("released")
                .is_ok()
        );
    }

    #[tokio::test]
    async fn unconfigured_provider_remains_unlimited_and_reads_normally() {
        let gates = parse("{}").expect("empty config");
        let _first = acquire_in(&gates, "a").await.expect("unlimited");
        let second = acquire_in(&gates, "a")
            .now_or_never()
            .expect("no wait")
            .expect("unlimited");
        assert_eq!(second.read(pending(), ready(7)).await, Some(7));
    }
}
