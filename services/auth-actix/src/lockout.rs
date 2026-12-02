use std::{collections::BTreeMap, net::IpAddr};

use crate::LockoutConfig;

#[derive(Debug)]
pub(crate) struct LockoutStore {
    config: LockoutConfig,
    entries: BTreeMap<IpAddr, LockoutEntry>,
}

#[derive(Debug, Clone, Copy)]
struct LockoutEntry {
    failures: u32,
    first_failure: u64,
    last_seen: u64,
    locked_until: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LockState {
    Allowed,
    Locked { retry_after: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FailureState {
    pub(crate) remaining_before_lock: u32,
    pub(crate) lock_state: LockState,
}

impl LockoutStore {
    pub(crate) const fn new(config: LockoutConfig) -> Self {
        Self {
            config,
            entries: BTreeMap::new(),
        }
    }

    /// Swap the limits, keeping the entries.
    ///
    /// A reconfigure must not wipe the failures the new threshold is about to
    /// be judged against: resetting the map would also reset every attacker's
    /// count mid-attack.
    pub(crate) const fn set_config(&mut self, config: LockoutConfig) {
        self.config = config;
    }

    pub(crate) fn check(&mut self, peer: IpAddr, now: u64) -> LockState {
        self.prune(now);
        self.entries
            .get(&peer)
            .and_then(|entry| entry.locked_until)
            .filter(|locked_until| *locked_until > now)
            .map_or(LockState::Allowed, |locked_until| LockState::Locked {
                retry_after: locked_until.saturating_sub(now),
            })
    }

    pub(crate) fn record_failure(&mut self, peer: IpAddr, now: u64) -> FailureState {
        self.prune(now);
        if !self.entries.contains_key(&peer) && self.entries.len() >= self.config.capacity {
            self.evict_oldest();
        }
        let entry = self.entries.entry(peer).or_insert(LockoutEntry {
            failures: 0,
            first_failure: now,
            last_seen: now,
            locked_until: None,
        });
        if now.saturating_sub(entry.first_failure) >= self.config.window.as_secs() {
            *entry = LockoutEntry {
                failures: 0,
                first_failure: now,
                last_seen: now,
                locked_until: None,
            };
        }
        entry.failures = entry.failures.saturating_add(1);
        entry.last_seen = now;
        if entry.failures >= self.config.threshold {
            let locked_until = now.saturating_add(self.config.lock_duration.as_secs());
            entry.locked_until = Some(locked_until);
            return FailureState {
                remaining_before_lock: 0,
                lock_state: LockState::Locked {
                    retry_after: locked_until.saturating_sub(now),
                },
            };
        }
        FailureState {
            remaining_before_lock: self.config.threshold.saturating_sub(entry.failures),
            lock_state: LockState::Allowed,
        }
    }

    pub(crate) fn record_success(&mut self, peer: IpAddr) {
        self.entries.remove(&peer);
    }

    fn prune(&mut self, now: u64) {
        let window = self.config.window.as_secs();
        self.entries.retain(|_, entry| match entry.locked_until {
            Some(locked_until) => locked_until > now,
            None => now.saturating_sub(entry.first_failure) < window,
        });
    }

    fn evict_oldest(&mut self) {
        let oldest = self
            .entries
            .iter()
            .min_by_key(|(peer, entry)| (entry.last_seen, **peer))
            .map(|(peer, _)| *peer);
        if let Some(peer) = oldest {
            self.entries.remove(&peer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{LockState, LockoutStore};
    use crate::LockoutConfig;
    use std::net::IpAddr;
    use std::time::Duration;

    fn config(threshold: u32, lock_secs: u64) -> LockoutConfig {
        LockoutConfig {
            threshold,
            window: Duration::from_secs(900),
            lock_duration: Duration::from_secs(lock_secs),
            capacity: 4_096,
        }
    }

    fn peer(octet: u8) -> IpAddr {
        format!("203.0.113.{octet}").parse().expect("parses")
    }

    #[test]
    fn a_reconfigure_keeps_the_entries() {
        let mut store = LockoutStore::new(config(2, 900));
        store.record_failure(peer(9), 1_000);
        store.record_failure(peer(9), 1_001);
        assert!(matches!(
            store.check(peer(9), 1_002),
            LockState::Locked { .. }
        ));

        store.set_config(config(5, 60));
        assert!(
            matches!(store.check(peer(9), 1_003), LockState::Locked { .. }),
            "the reconfigure wiped the lock the failures earned"
        );
    }

    #[test]
    fn a_reconfigure_changes_the_threshold_for_new_failures() {
        let mut store = LockoutStore::new(config(5, 900));
        store.record_failure(peer(10), 1_000);
        store.set_config(config(1, 900));
        store.record_failure(peer(10), 1_001);
        assert!(
            matches!(store.check(peer(10), 1_002), LockState::Locked { .. }),
            "the new threshold did not reach the failure count"
        );
    }
}
