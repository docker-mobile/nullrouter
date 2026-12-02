//! Usage recording and aggregation.
//!
//! Backs the `/api/usage/*` dashboard surface, which previously returned
//! hardcoded zeros. Ports the shape of `inspire/src/lib/usageDb.js` without its
//! `SQLite` storage: records live in the same JSON snapshot as the rest of state,
//! with a bounded ring of recent requests.

use std::collections::BTreeMap;

use nullrouter_contracts::QuotaWindowUsage;
use nullrouter_providers::model_pricing;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::internal::usage_query::{civil_from_days, days_from_civil};

/// Cap on retained request records, so the state file cannot grow without
/// bound. Aggregate totals are kept separately and are never trimmed.
pub(crate) const MAX_REQUEST_LOG: usize = 1000;

/// One sliding-window minute, in milliseconds.
pub(crate) const MINUTE_MS: u64 = 60 * 1000;

/// One calendar day, in milliseconds.
const DAY_MS: u64 = 24 * 60 * MINUTE_MS;

/// One completed (or failed) request.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UsageRecord {
    pub id: String,
    /// Epoch millis.
    pub timestamp: u64,
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// `success` or `error`.
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_code: Option<u16>,
    #[serde(default)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
    #[serde(default)]
    pub cached_tokens: u64,
    #[serde(default)]
    pub total_tokens: u64,
    /// Total wall-clock duration in milliseconds.
    #[serde(default)]
    pub latency_ms: u64,
    /// Estimated cost of the request in USD, from the registry's pricing
    /// table; absent when the model is unpriced (local or free), i.e. it has
    /// no bill the spend windows could count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What the runtime reports after a request finishes.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UsageInput {
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub connection_id: Option<String>,
    #[serde(default)]
    pub api_key_id: Option<String>,
    #[serde(default)]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub status_code: Option<u16>,
    #[serde(default)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
    #[serde(default)]
    pub cached_tokens: u64,
    #[serde(default)]
    pub latency_ms: u64,
    #[serde(default)]
    pub error: Option<String>,
}

/// Running totals plus the recent-request ring.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UsageLog {
    #[serde(default)]
    pub records: Vec<UsageRecord>,
    /// Requests recorded since inception, including trimmed ones.
    #[serde(default)]
    pub total_requests: u64,
    #[serde(default)]
    pub total_prompt_tokens: u64,
    #[serde(default)]
    pub total_completion_tokens: u64,
    #[serde(default)]
    pub total_cached_tokens: u64,
    /// Monotonic counter backing record ids.
    #[serde(default)]
    pub sequence: u64,
    /// Per-key calendar-month spend accumulated at record time, keyed by
    /// month (`YYYY-MM`), in USD.
    ///
    /// The record ring is capped at [`MAX_REQUEST_LOG`], so a month's spend
    /// cannot be recomputed from it once the month outgrows the ring. This
    /// counter survives trimming and restarts, which is what makes a monthly
    /// spend cap enforceable; months older than the newest record are pruned,
    /// so the map stays bounded.
    #[serde(default)]
    pub monthly_spend_by_key: BTreeMap<String, BTreeMap<String, f64>>,
}

impl UsageLog {
    /// Append a record, trimming the oldest once the cap is reached.
    pub(crate) fn record(&mut self, input: UsageInput, now_ms: u64) -> UsageRecord {
        self.sequence = self.sequence.saturating_add(1);
        let total_tokens = input.prompt_tokens.saturating_add(input.completion_tokens);
        // Estimated before the struct literal: the literal moves `input.model`.
        let cost_usd = estimate_cost_usd(&input.model, total_tokens);

        let record = UsageRecord {
            id: format!("req_{}", self.sequence),
            timestamp: now_ms,
            provider: input.provider,
            model: input.model,
            connection_id: input.connection_id,
            api_key_id: input.api_key_id,
            endpoint: input.endpoint,
            status: input.status.unwrap_or_else(|| "success".to_owned()),
            status_code: input.status_code,
            prompt_tokens: input.prompt_tokens,
            completion_tokens: input.completion_tokens,
            cached_tokens: input.cached_tokens,
            total_tokens,
            latency_ms: input.latency_ms,
            cost_usd,
            error: input.error,
        };

        self.total_requests = self.total_requests.saturating_add(1);
        self.total_prompt_tokens = self
            .total_prompt_tokens
            .saturating_add(record.prompt_tokens);
        self.total_completion_tokens = self
            .total_completion_tokens
            .saturating_add(record.completion_tokens);
        self.total_cached_tokens = self
            .total_cached_tokens
            .saturating_add(record.cached_tokens);

        self.records.push(record.clone());
        if self.records.len() > MAX_REQUEST_LOG {
            let excess = self.records.len() - MAX_REQUEST_LOG;
            self.records.drain(..excess);
        }
        self.accumulate_month_spend(&record, now_ms);
        record
    }

    /// Add one record's cost to its key's month window, pruning months older
    /// than the record's own.
    ///
    /// Records are stamped with the current time, so the record's month is the
    /// live one: anything older in the map is dead weight and dropped. `YYYY-MM`
    /// is zero-padded, so lexicographic order is chronological order.
    fn accumulate_month_spend(&mut self, record: &UsageRecord, now_ms: u64) {
        let Some(cost) = record.cost_usd else {
            return;
        };
        let Some(key) = record.api_key_id.as_deref() else {
            return;
        };
        let month = month_key(now_ms);
        let months = self.monthly_spend_by_key.entry(key.to_owned()).or_default();
        months.retain(|recorded, _| recorded.as_str() >= month.as_str());
        *months.entry(month).or_insert(0.0) += cost;
    }

    /// The quota windows for one key, from the same snapshot the gate verdict
    /// reads.
    ///
    /// The minute windows sum the retained ring: a window spanning more requests
    /// than [`MAX_REQUEST_LOG`] reads low, but a per-key minute rate that large
    /// is past every cap the feature is for. The month window reads the
    /// accumulated counter, which survives ring trims and restarts.
    pub(crate) fn window_usage(&self, api_key_id: &str, now_ms: u64) -> QuotaWindowUsage {
        let window_start = now_ms.saturating_sub(MINUTE_MS);
        let mut minute_tokens = 0_u64;
        let mut minute_requests = 0_u64;
        let mut oldest_in_window: Option<u64> = None;
        for record in &self.records {
            if record.api_key_id.as_deref() != Some(api_key_id) || record.timestamp <= window_start
            {
                continue;
            }
            minute_tokens = minute_tokens.saturating_add(record.total_tokens);
            minute_requests = minute_requests.saturating_add(1);
            oldest_in_window = Some(
                oldest_in_window.map_or(record.timestamp, |oldest| oldest.min(record.timestamp)),
            );
        }
        let month = month_key(now_ms);
        let month_usd = self
            .monthly_spend_by_key
            .get(api_key_id)
            .and_then(|months| months.get(&month))
            .copied()
            .unwrap_or(0.0);

        QuotaWindowUsage {
            minute_tokens,
            minute_requests,
            minute_reset_ms: oldest_in_window.map_or(now_ms, |oldest| oldest + MINUTE_MS),
            month_usd,
            month_reset_ms: next_month_start_ms(now_ms),
        }
    }

    /// Records newer than `since_ms`, newest first.
    pub(crate) fn recent(&self, since_ms: u64, limit: usize) -> Vec<&UsageRecord> {
        let mut recent: Vec<&UsageRecord> = self
            .records
            .iter()
            .filter(|record| record.timestamp >= since_ms)
            .collect();
        // Newest first.
        recent.sort_by_key(|record| std::cmp::Reverse(record.timestamp));
        recent.truncate(limit);
        recent
    }

    /// Aggregate stats in the dashboard's expected shape.
    ///
    /// The today window sums the retained ring: a day spanning more requests than
    /// [`MAX_REQUEST_LOG`] reads low, which the retention bound documents. The
    /// recorded cost reads the retained ring the same way — trimmed records' costs
    /// are gone, so the number is "cost recorded in the retained window".
    pub(crate) fn stats(&self, now_ms: u64) -> Value {
        let mut by_provider: BTreeMap<&str, Buckets> = BTreeMap::new();
        let mut by_model: BTreeMap<&str, Buckets> = BTreeMap::new();
        let mut by_account: BTreeMap<&str, Buckets> = BTreeMap::new();
        let mut by_api_key: BTreeMap<&str, Buckets> = BTreeMap::new();
        let mut by_endpoint: BTreeMap<&str, Buckets> = BTreeMap::new();

        for record in &self.records {
            by_provider.entry(&record.provider).or_default().add(record);
            by_model.entry(&record.model).or_default().add(record);
            if let Some(connection) = record.connection_id.as_deref() {
                by_account.entry(connection).or_default().add(record);
            }
            if let Some(key) = record.api_key_id.as_deref() {
                by_api_key.entry(key).or_default().add(record);
            }
            if let Some(endpoint) = record.endpoint.as_deref() {
                by_endpoint.entry(endpoint).or_default().add(record);
            }
        }

        let today_start = now_ms.saturating_sub(now_ms % DAY_MS);
        let mut today_requests = 0_u64;
        let mut today_tokens = 0_u64;
        let mut recorded_cost = 0.0_f64;
        for record in &self.records {
            if let Some(cost) = record.cost_usd {
                recorded_cost += cost;
            }
            if record.timestamp >= today_start {
                today_requests = today_requests.saturating_add(1);
                today_tokens = today_tokens.saturating_add(record.total_tokens);
            }
        }

        json!({
            "totalRequests": self.total_requests,
            "totalPromptTokens": self.total_prompt_tokens,
            "totalCompletionTokens": self.total_completion_tokens,
            "totalCachedTokens": self.total_cached_tokens,
            "totalCost": recorded_cost,
            "requestsToday": today_requests,
            "tokensToday": today_tokens,
            "costToday": self
                .records
                .iter()
                .filter(|record| record.timestamp >= today_start)
                .filter_map(|record| record.cost_usd)
                .sum::<f64>(),
            "byProvider": buckets_to_value(&by_provider),
            "byModel": buckets_to_value(&by_model),
            "byAccount": buckets_to_value(&by_account),
            "byApiKey": buckets_to_value(&by_api_key),
            "byEndpoint": buckets_to_value(&by_endpoint),
            "last10Minutes": self.last_ten_minutes(now_ms),
        })
    }

    /// Per-minute request counts over the last 10 minutes, oldest first.
    fn last_ten_minutes(&self, now_ms: u64) -> Vec<Value> {
        let window_start = now_ms.saturating_sub(10 * MINUTE_MS);
        let mut buckets = vec![(0_u64, 0_u64); 10];

        for record in &self.records {
            if record.timestamp < window_start {
                continue;
            }
            let offset = (record.timestamp.saturating_sub(window_start)) / MINUTE_MS;
            let index = usize::try_from(offset).unwrap_or(9).min(9);
            if let Some(bucket) = buckets.get_mut(index) {
                bucket.0 = bucket.0.saturating_add(1);
                bucket.1 = bucket.1.saturating_add(record.total_tokens);
            }
        }

        buckets
            .into_iter()
            .enumerate()
            .map(|(index, (requests, tokens))| {
                let minute_offset = u64::try_from(index).unwrap_or(0);
                json!({
                    "timestamp": window_start.saturating_add(minute_offset * MINUTE_MS),
                    "requests": requests,
                    "tokens": tokens,
                })
            })
            .collect()
    }
}

/// Per-dimension counters.
#[derive(Debug, Default, Clone, Copy)]
struct Buckets {
    requests: u64,
    prompt_tokens: u64,
    completion_tokens: u64,
    cached_tokens: u64,
    errors: u64,
    cost: f64,
}

impl Buckets {
    fn add(&mut self, record: &UsageRecord) {
        self.requests = self.requests.saturating_add(1);
        self.prompt_tokens = self.prompt_tokens.saturating_add(record.prompt_tokens);
        self.completion_tokens = self
            .completion_tokens
            .saturating_add(record.completion_tokens);
        self.cached_tokens = self.cached_tokens.saturating_add(record.cached_tokens);
        if record.status != "success" {
            self.errors = self.errors.saturating_add(1);
        }
        self.cost += record.cost_usd.unwrap_or(0.0);
    }

    fn to_value(self) -> Value {
        json!({
            "requests": self.requests,
            "promptTokens": self.prompt_tokens,
            "completionTokens": self.completion_tokens,
            "cachedTokens": self.cached_tokens,
            "totalTokens": self.prompt_tokens.saturating_add(self.completion_tokens),
            "errors": self.errors,
            "cost": self.cost,
        })
    }
}

fn buckets_to_value(buckets: &BTreeMap<&str, Buckets>) -> Value {
    Value::Object(
        buckets
            .iter()
            .map(|(key, bucket)| ((*key).to_owned(), bucket.to_value()))
            .collect(),
    )
}

/// Blended-rate estimate of one request's cost, from the registry's pricing
/// table.
///
/// `None` when the model is unpriced (local or free): the spend windows count
/// only what pricing can bill. The blended rate is the same 70/30 input/output
/// blend the cost-aware ordering pass uses, so the estimate is comparable, not
/// an invoice.
fn estimate_cost_usd(model: &str, total_tokens: u64) -> Option<f64> {
    let pricing = model_pricing(model)?;
    // The ring holds at most 1000 rows per key-window read, and no single
    // request approaches u32::MAX tokens; saturating keeps a corrupt row from
    // wrapping the estimate negative-ward.
    let tokens = f64::from(u32::try_from(total_tokens).unwrap_or(u32::MAX));
    Some(pricing.blended_per_1m() * tokens / 1_000_000.0)
}

/// The current calendar month as `YYYY-MM` (UTC), from epoch millis.
fn month_key(now_ms: u64) -> String {
    let (year, month) = civil_from_days(i64::try_from(now_ms / DAY_MS).unwrap_or(i64::MAX));
    format!("{year:04}-{month:02}")
}

/// The first millisecond of the calendar month after `now_ms`'s, in UTC.
fn next_month_start_ms(now_ms: u64) -> u64 {
    let days = i64::try_from(now_ms / DAY_MS).unwrap_or(i64::MAX);
    let (year, month) = civil_from_days(days);
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    u64::try_from(days_from_civil(next_year, next_month, 1))
        .unwrap_or(u64::MAX)
        .saturating_mul(DAY_MS)
}

#[cfg(test)]
mod tests {
    use super::{MAX_REQUEST_LOG, MINUTE_MS, UsageInput, UsageLog, month_key, next_month_start_ms};
    use crate::internal::usage_query::days_from_civil;
    use nullrouter_providers::capabilities::ModelPricing;
    use nullrouter_providers::model_pricing;
    use serde_json::json;

    const PRICED_MODEL: &str = "claude-sonnet-4-5-20250929";

    fn input(provider: &str, model: &str, prompt: u64, completion: u64) -> UsageInput {
        UsageInput {
            provider: provider.to_owned(),
            model: model.to_owned(),
            prompt_tokens: prompt,
            completion_tokens: completion,
            ..UsageInput::default()
        }
    }

    fn day_ms(year: i64, month: u32, day: u32) -> u64 {
        u64::try_from(days_from_civil(year, month, day))
            .unwrap_or(0)
            .saturating_mul(24 * 60 * MINUTE_MS)
    }

    #[test]
    fn recording_accumulates_totals() {
        let mut log = UsageLog::default();
        log.record(input("openai", "gpt-5", 10, 5), 1000);
        log.record(input("openai", "gpt-5", 20, 7), 2000);

        assert_eq!(log.total_requests, 2);
        assert_eq!(log.total_prompt_tokens, 30);
        assert_eq!(log.total_completion_tokens, 12);
        assert_eq!(log.records.len(), 2);
        // Ids are stable and sequential.
        assert_eq!(log.records.first().map(|r| r.id.as_str()), Some("req_1"));
        assert_eq!(log.records.get(1).map(|r| r.id.as_str()), Some("req_2"));
        assert_eq!(log.records.first().map(|r| r.total_tokens), Some(15));
    }

    #[test]
    fn stats_group_by_every_dimension() {
        let mut log = UsageLog::default();
        log.record(
            UsageInput {
                connection_id: Some("conn_1".to_owned()),
                api_key_id: Some("key_1".to_owned()),
                endpoint: Some("/v1/chat/completions".to_owned()),
                ..input("openai", "gpt-5", 10, 5)
            },
            1000,
        );
        log.record(
            UsageInput {
                connection_id: Some("conn_2".to_owned()),
                status: Some("error".to_owned()),
                ..input("anthropic", "claude-sonnet-4.5", 3, 0)
            },
            2000,
        );

        let stats = log.stats(3000);
        assert_eq!(stats.get("totalRequests"), Some(&json!(2)));
        assert_eq!(
            stats.pointer("/byProvider/openai/requests"),
            Some(&json!(1))
        );
        assert_eq!(
            stats.pointer("/byProvider/anthropic/errors"),
            Some(&json!(1))
        );
        assert_eq!(
            stats.pointer("/byModel/gpt-5/totalTokens"),
            Some(&json!(15))
        );
        assert_eq!(stats.pointer("/byAccount/conn_1/requests"), Some(&json!(1)));
        assert_eq!(stats.pointer("/byApiKey/key_1/requests"), Some(&json!(1)));
        assert_eq!(
            stats.pointer("/byEndpoint/~1v1~1chat~1completions/requests"),
            Some(&json!(1))
        );
    }

    #[test]
    fn records_are_trimmed_but_totals_are_not() {
        let mut log = UsageLog::default();
        for index in 0..(MAX_REQUEST_LOG + 50) {
            log.record(input("openai", "gpt-5", 1, 1), 1000 + index as u64);
        }
        assert_eq!(log.records.len(), MAX_REQUEST_LOG);
        // Lifetime totals survive trimming.
        assert_eq!(log.total_requests, (MAX_REQUEST_LOG + 50) as u64);
        // The oldest records were dropped, not the newest.
        assert_eq!(log.records.first().map(|r| r.id.as_str()), Some("req_51"));
    }

    #[test]
    fn recent_returns_newest_first_within_the_window() {
        let mut log = UsageLog::default();
        log.record(input("openai", "old", 1, 1), 1000);
        log.record(input("openai", "new", 1, 1), 5000);

        let recent = log.recent(2000, 10);
        assert_eq!(recent.len(), 1);
        assert_eq!(recent.first().map(|r| r.model.as_str()), Some("new"));

        let all = log.recent(0, 10);
        assert_eq!(all.len(), 2);
        // Newest first.
        assert_eq!(all.first().map(|r| r.model.as_str()), Some("new"));
    }

    #[test]
    fn ten_minute_window_buckets_by_minute() {
        // Well past the 10-minute mark, so the window start is not clamped to 0
        // by saturating_sub and "outside the window" is unambiguous.
        let now = 60 * 60 * 1000;
        let mut log = UsageLog::default();
        // Inside the window.
        log.record(input("openai", "gpt-5", 1, 1), now - 30_000);
        // Well outside the window.
        log.record(input("openai", "gpt-5", 1, 1), now - 40 * 60 * 1000);

        let stats = log.stats(now);
        let series = stats
            .get("last10Minutes")
            .and_then(|value| value.as_array())
            .expect("series");
        assert_eq!(series.len(), 10);
        let counted: u64 = series
            .iter()
            .filter_map(|entry| entry.get("requests").and_then(serde_json::Value::as_u64))
            .sum();
        assert_eq!(counted, 1, "only the in-window record is bucketed");
    }

    #[test]
    fn priced_models_carry_an_estimated_cost() {
        let mut log = UsageLog::default();
        let record = log.record(input("anthropic", PRICED_MODEL, 600_000, 400_000), 1000);

        let pricing = model_pricing(PRICED_MODEL);
        let blended = pricing.map_or(0.0, ModelPricing::blended_per_1m);
        let expected = blended * 1_000_000.0 / 1_000_000.0;
        assert_eq!(record.cost_usd, Some(expected));
        assert_eq!(record.cost_usd, Some(blended));
    }

    #[test]
    fn unpriced_models_carry_no_cost() {
        let mut log = UsageLog::default();
        let record = log.record(input("local", "llama-local", 10, 5), 1000);

        assert!(model_pricing("llama-local").is_none());
        assert_eq!(record.cost_usd, None);
    }

    #[test]
    fn month_spend_accumulates_per_key() {
        let now = day_ms(2026, 11, 15) + 12 * 60 * MINUTE_MS;
        let mut log = UsageLog::default();
        let mut keyed = input("openai", PRICED_MODEL, 1_000_000, 0);
        keyed.api_key_id = Some("key_1".to_owned());
        log.record(keyed, now);
        let mut other_key = input("openai", PRICED_MODEL, 500_000, 0);
        other_key.api_key_id = Some("key_2".to_owned());
        log.record(other_key, now);
        // An unkeyed row lands on no key's window.
        log.record(input("openai", PRICED_MODEL, 999_999, 0), now);

        let blended = model_pricing(PRICED_MODEL).map_or(0.0, ModelPricing::blended_per_1m);
        let months = log.monthly_spend_by_key.get("key_1");
        assert_eq!(
            months.map(|months| months.get("2026-11").copied()),
            Some(Some(blended))
        );
        assert_eq!(
            log.monthly_spend_by_key
                .get("key_2")
                .map(|months| months.get("2026-11").copied()),
            Some(Some(blended * 0.5))
        );
        // Every key holds exactly one month: the live one.
        assert!(
            log.monthly_spend_by_key
                .values()
                .all(|months| months.len() == 1)
        );
    }

    #[test]
    fn month_spend_prunes_months_older_than_the_newest_record() {
        let october = day_ms(2026, 10, 15);
        let november = day_ms(2026, 11, 15);
        let mut log = UsageLog::default();
        let mut keyed = input("openai", PRICED_MODEL, 1_000_000, 0);
        keyed.api_key_id = Some("key_1".to_owned());
        log.record(keyed.clone(), october);
        log.record(keyed, november);

        let months = log.monthly_spend_by_key.get("key_1");
        assert_eq!(months.map(std::collections::BTreeMap::len), Some(1));
        assert_eq!(
            months.map(|months| months.contains_key("2026-10")),
            Some(false)
        );
    }

    #[test]
    fn window_usage_sums_one_key_s_minute_windows() {
        // Well past the window-start clamp, so "outside the window" is
        // unambiguous. The model is unpriced, so the month window reads zero
        // and the minute assertions stay the only live ones.
        let now = 60 * 60 * 1000;
        let mut log = UsageLog::default();
        let mut in_window = input("openai", "llama-local", 100, 50);
        in_window.api_key_id = Some("key_1".to_owned());
        log.record(in_window, now - 30_000);
        let mut second = input("openai", "llama-local", 10, 0);
        second.api_key_id = Some("key_1".to_owned());
        log.record(second, now - 10_000);
        // Other key, same window: not counted for key_1.
        let mut other = input("openai", "llama-local", 500, 0);
        other.api_key_id = Some("key_2".to_owned());
        log.record(other, now - 20_000);
        // Same key, outside the window (at the reset boundary itself).
        let mut stale = input("openai", "llama-local", 500, 0);
        stale.api_key_id = Some("key_1".to_owned());
        log.record(stale, now - MINUTE_MS);

        let usage = log.window_usage("key_1", now);
        assert_eq!(usage.minute_tokens, 160);
        assert_eq!(usage.minute_requests, 2);
        // The oldest in-window record plus one minute.
        assert_eq!(usage.minute_reset_ms, now - 30_000 + MINUTE_MS);
        assert_eq!(
            usage.month_usd, 0.0,
            "the model is unpriced, so no spend accrues"
        );

        let other = log.window_usage("key_2", now);
        assert_eq!(other.minute_tokens, 500);
        assert_eq!(other.minute_requests, 1);
    }

    #[test]
    fn window_usage_reads_empty_windows_as_reset_now() {
        let now = 60 * 60 * 1000;
        let log = UsageLog::default();

        let usage = log.window_usage("key_1", now);
        assert_eq!(usage.minute_tokens, 0);
        assert_eq!(usage.minute_requests, 0);
        assert_eq!(usage.minute_reset_ms, now);
        assert_eq!(usage.month_usd, 0.0);
        assert_eq!(usage.month_reset_ms, next_month_start_ms(now));
    }

    #[test]
    fn window_usage_reports_month_spend_from_the_counter() {
        let now = day_ms(2026, 11, 15);
        let mut log = UsageLog::default();
        let mut keyed = input("openai", PRICED_MODEL, 1_000_000, 0);
        keyed.api_key_id = Some("key_1".to_owned());
        log.record(keyed, now);

        let blended = model_pricing(PRICED_MODEL).map_or(0.0, ModelPricing::blended_per_1m);
        assert_eq!(log.window_usage("key_1", now).month_usd, blended);
        assert_eq!(log.window_usage("key_9", now).month_usd, 0.0);
    }

    #[test]
    fn month_keys_and_resets_are_calendar_exact() {
        assert_eq!(month_key(0), "1970-01");
        assert_eq!(
            month_key(day_ms(2026, 11, 30) + 23 * 60 * MINUTE_MS),
            "2026-11"
        );

        // A mid-November timestamp resets to the first millisecond of December.
        let mid_november = day_ms(2026, 11, 15);
        assert_eq!(next_month_start_ms(mid_november), day_ms(2026, 12, 1));
        // December rolls the year.
        assert_eq!(
            next_month_start_ms(day_ms(2026, 12, 15)),
            day_ms(2027, 1, 1)
        );
        // A leap year: February has 29 days.
        assert_eq!(next_month_start_ms(day_ms(2028, 2, 15)), day_ms(2028, 3, 1));
    }
}
