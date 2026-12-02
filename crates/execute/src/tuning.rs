//! Operator-tunable execution scalars.
//!
//! The persisted settings (services/state-actix `store.rs` exec_* keys) carry 0 as
//! the unset marker; every consumer resolves 0 back to its boot constant, so a 0
//! never disables a timeout, a retry budget, or a cooldown ceiling.

/// One operator-tunable execution scalar set.
///
/// `Default` reproduces today's boot constants exactly, so a runtime that never
/// reads settings behaves as before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tuning {
    /// Timeout for one provider call when the registry declares none.
    pub connect_timeout_ms: u64,
    /// Timeout for one token exchange (a stalled refresh stalls the request behind it).
    pub refresh_timeout_ms: u64,
    /// Delay between same-URL retries when an entry specifies none.
    pub retry_delay_ms: u64,
    /// Same-URL retries allowed on a 502.
    pub retry_502_max: u32,
    /// Delay between 502 retries.
    pub retry_502_delay_ms: u64,
    /// Same-URL retries allowed on a 503.
    pub retry_503_max: u32,
    /// Delay between 503 retries.
    pub retry_503_delay_ms: u64,
    /// Same-URL retries allowed on a 504.
    pub retry_504_max: u32,
    /// Delay between 504 retries.
    pub retry_504_delay_ms: u64,
    /// Exponential backoff base for quota cooldowns.
    pub backoff_base_ms: u64,
    /// Backoff ceiling.
    pub backoff_max_ms: u64,
    /// Highest backoff level tracked.
    pub backoff_max_level: u32,
    /// Cooldown for transient/unmatched errors.
    pub transient_cooldown_ms: u64,
    /// How long to wait for one model probe.
    pub probe_timeout_ms: u64,
    /// How long a probe result is reused.
    pub probe_ttl_ms: u64,
}

impl Tuning {
    /// Resolve 0 to a fallback (the state schema's unset marker).
    #[must_use]
    pub const fn resolve(value: u64, fallback: u64) -> u64 {
        if value == 0 { fallback } else { value }
    }

    /// Resolve 0 to a fallback for a `u32` budget.
    #[must_use]
    pub const fn resolve_u32(value: u32, fallback: u32) -> u32 {
        if value == 0 { fallback } else { value }
    }

    /// The delay between same-URL retries for one status.
    #[must_use]
    pub const fn retry_delay_for(&self, status: u16) -> Option<(u32, u64)> {
        match status {
            // A rate limit is never retried in place; it walks fallback URLs
            // (today's fixed 429 row). No operator key exists for it.
            429 => Some((0, 0)),
            502 => Some((self.retry_502_max, self.retry_502_delay_ms)),
            503 => Some((self.retry_503_max, self.retry_503_delay_ms)),
            504 => Some((self.retry_504_max, self.retry_504_delay_ms)),
            _ => None,
        }
    }
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            connect_timeout_ms: 60 * 1000,
            refresh_timeout_ms: 30 * 1000,
            retry_delay_ms: 2000,
            retry_502_max: 3,
            retry_502_delay_ms: 3000,
            retry_503_max: 3,
            retry_503_delay_ms: 2000,
            retry_504_max: 2,
            retry_504_delay_ms: 3000,
            backoff_base_ms: 2000,
            backoff_max_ms: 5 * 60 * 1000,
            backoff_max_level: 15,
            transient_cooldown_ms: 30 * 1000,
            probe_timeout_ms: 5000,
            probe_ttl_ms: 5 * 60 * 1000,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Tuning;

    #[test]
    fn default_matches_the_boot_constants() {
        let tuning = Tuning::default();
        assert_eq!(tuning.connect_timeout_ms, 60_000);
        assert_eq!(tuning.refresh_timeout_ms, 30_000);
        assert_eq!(tuning.retry_delay_ms, 2000);
        assert_eq!(
            tuning.retry_delay_for(502),
            Some((3, 3000)),
            "today's 502 policy"
        );
        assert_eq!(
            tuning.retry_delay_for(503),
            Some((3, 2000)),
            "today's 503 policy"
        );
        assert_eq!(
            tuning.retry_delay_for(504),
            Some((2, 3000)),
            "today's 504 policy"
        );
        assert_eq!(tuning.retry_delay_for(500), None);
        assert_eq!(tuning.backoff_base_ms, 2000);
        assert_eq!(tuning.backoff_max_ms, 300_000);
        assert_eq!(tuning.backoff_max_level, 15);
        assert_eq!(tuning.transient_cooldown_ms, 30_000);
        assert_eq!(tuning.probe_timeout_ms, 5000);
        assert_eq!(tuning.probe_ttl_ms, 300_000);
    }

    #[test]
    fn resolve_maps_zero_to_the_fallback() {
        assert_eq!(Tuning::resolve(0, 1234), 1234);
        assert_eq!(Tuning::resolve(5, 1234), 5);
        assert_eq!(Tuning::resolve_u32(0, 3), 3);
        assert_eq!(Tuning::resolve_u32(7, 3), 7);
    }

    #[test]
    fn set_tuning_changes_the_retry_math() {
        let tuning = Tuning {
            retry_502_max: 9,
            retry_502_delay_ms: 40_000,
            ..Tuning::default()
        };
        assert_eq!(
            tuning.retry_delay_for(502),
            Some((9, 40_000)),
            "an operator override must reach the retry decision"
        );
    }
}
