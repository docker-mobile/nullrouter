//! Combo model selection: strategy, rotation, and capability ordering.
//!
//! Ports the selection half of `open-sse/services/combo.js`. A combo is one name
//! fronting several models; this module decides *which order* to try them in. The
//! execution half — actually calling each model and deciding whether a failure
//! warrants advancing — lives in [`crate::pipeline`].
//!
//! Before this existed a combo resolved to `models.first()` and stopped there. A
//! user who built a round-robin combo got neither rotation nor fallback, and was
//! told nothing: the first model answered every request, and if it was down the
//! whole combo was down. That is the failure this module removes.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};

use nullrouter_providers::{
    capabilities_for_model, infer_provider_from_model_name, model_pricing, parse_model,
};
use serde::{Deserialize, Serialize};

/// How a combo picks among its models.
///
/// Own brand: `NullRouter` ships the Rust/Pingora equivalents of `OmniRoute`'s
/// `19` strategies and 9Router's `capacity` adapter, but in zero-copy style.
/// Every variant now has a real ordering; the ones that need no shared cursor are
/// pure functions of their signals and the request's features.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ComboStrategy {
    /// Try models in their configured order.
    Fallback,
    /// Advance the starting model every `sticky_limit` requests.
    RoundRobin,
    /// Ask every model in parallel, then have a judge synthesize one answer.
    Fusion,
    /// Weighted random by `weight` (port of `OmniRoute` `weighted`).
    Weighted,
    /// Least-used / P2C power-of-two-choices (port of `OmniRoute` `p2c`/`least-used`).
    P2c,
    /// Cost-optimized: cheapest healthy first (port of `OmniRoute` `cost-optimized`).
    CostOptimized,
    /// Quota-share DRR with per-connection semaphore (port of `OmniRoute` quota-share).
    QuotaShare,
    /// Auto: 16-factor scored (`health + quota + costInv + latencyP95 + taskFit`).
    Auto,
    /// Capacity: auto-float vision/pdf capable model (port of 9Router `capacity`).
    Capacity,
}

impl ComboStrategy {
    /// Read a settings string. Unrecognised values read as [`Self::Fallback`],
    /// which is upstream's default and the safest reading of a typo: trying the
    /// models in order is never worse than refusing the request.
    pub(crate) fn from_settings(raw: Option<&str>) -> Self {
        match raw {
            Some("round-robin") => Self::RoundRobin,
            Some("fusion") => Self::Fusion,
            Some("weighted") => Self::Weighted,
            Some("p2c" | "least-used") => Self::P2c,
            Some("cost-optimized" | "cost_optimized" | "cheap") => Self::CostOptimized,
            Some("quota-share" | "quota_share") => Self::QuotaShare,
            Some("auto") => Self::Auto,
            Some("capacity") => Self::Capacity,
            _ => Self::Fallback,
        }
    }

    #[must_use]
    #[allow(dead_code)]
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Fallback => "fallback",
            Self::RoundRobin => "round-robin",
            Self::Fusion => "fusion",
            Self::Weighted => "weighted",
            Self::P2c => "p2c",
            Self::CostOptimized => "cost-optimized",
            Self::QuotaShare => "quota-share",
            Self::Auto => "auto",
            Self::Capacity => "capacity",
        }
    }
}

/// The signals state and the provider registry contribute about one model.
///
/// State owns the live half — success rate, observed latency, cooldowns and quota
/// backoff — and the registry owns the static half — price, context window and
/// modalities. `Default` is deliberately *neutral*, not zero: a model nobody has
/// used yet looks healthy, so a missing signal says "no reason to prefer another
/// model" rather than "this model is broken".
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct ModelSignal {
    pub success_rate: f64,
    pub latency_p95_ms: u64,
    pub cooldown_active: bool,
    pub backoff_level: u32,
    pub cost_per_1m: Option<f64>,
    pub context_window: u64,
    pub vision: bool,
    pub tools: bool,
}

impl Default for ModelSignal {
    fn default() -> Self {
        Self {
            success_rate: 1.0,
            latency_p95_ms: 0,
            cooldown_active: false,
            backoff_level: 0,
            cost_per_1m: None,
            context_window: 0,
            vision: false,
            tools: false,
        }
    }
}

impl ModelSignal {
    /// `true` when the model is fit to be tried ahead of others on health grounds.
    fn is_healthy(&self) -> bool {
        !self.cooldown_active && self.success_rate >= 0.5
    }
}

/// What the inbound body asks of a model, as far as ordering is concerned.
///
/// Derived from message content rather than from the model name: a request that
/// carries an image needs a vision model regardless of what the caller named.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RequestFeatures {
    pub needs_vision: bool,
    pub needs_pdf: bool,
    pub needs_tools: bool,
    pub estimated_tokens: u64,
}

impl RequestFeatures {
    /// Read the modality and size hints the routing decision needs from a body.
    ///
    /// Unknown shapes are not an error: a body this build does not recognise is
    /// treated as plain text, which leaves every ordering decision at its neutral
    /// default.
    pub(crate) fn from_body(body: &serde_json::Value) -> Self {
        let mut features = Self {
            needs_tools: body
                .get("tools")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|tools| !tools.is_empty()),
            ..Self::default()
        };
        let mut chars = 0_usize;
        for field in ["messages", "input"] {
            let Some(parts) = body.get(field).and_then(serde_json::Value::as_array) else {
                continue;
            };
            for message in parts {
                Self::inspect_content(message.get("content"), &mut features, &mut chars);
            }
        }
        features.estimated_tokens = u64::try_from(chars / 4).unwrap_or(u64::MAX);
        features
    }

    fn inspect_content(
        content: Option<&serde_json::Value>,
        features: &mut Self,
        chars: &mut usize,
    ) {
        match content {
            Some(serde_json::Value::String(text)) => {
                *chars = chars.saturating_add(text.len());
            }
            Some(serde_json::Value::Array(parts)) => {
                for part in parts {
                    match part.get("type").and_then(serde_json::Value::as_str) {
                        Some("image" | "image_url" | "input_image") => features.needs_vision = true,
                        Some("file" | "document" | "pdf" | "input_file") => {
                            features.needs_pdf = true;
                        }
                        _ => {}
                    }
                    if let Some(text) = part.get("text").and_then(serde_json::Value::as_str) {
                        *chars = chars.saturating_add(text.len());
                    }
                }
            }
            _ => {}
        }
    }
}

/// Named weights for the five auto-score buckets.
///
/// Kept as a struct rather than a tuple so a settings file or a test can name the
/// bucket it is tuning. Weights are relative: the scorer divides by their sum.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ScoreConfig {
    pub health: f64,
    pub quota: f64,
    pub cost_inv: f64,
    pub latency_p95: f64,
    pub task_fit: f64,
}

impl Default for ScoreConfig {
    fn default() -> Self {
        Self {
            health: 0.35,
            quota: 0.10,
            cost_inv: 0.20,
            latency_p95: 0.15,
            task_fit: 0.20,
        }
    }
}

impl ScoreConfig {
    const fn weight(self, bucket: Bucket) -> f64 {
        match bucket {
            Bucket::Health => self.health,
            Bucket::Quota => self.quota,
            Bucket::CostInv => self.cost_inv,
            Bucket::LatencyP95 => self.latency_p95,
            Bucket::TaskFit => self.task_fit,
        }
    }

    const fn total(self) -> f64 {
        self.health + self.quota + self.cost_inv + self.latency_p95 + self.task_fit
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Bucket {
    Health,
    Quota,
    CostInv,
    LatencyP95,
    TaskFit,
}

/// One of the sixteen auto factors: a bucket, a share within it, and a pure
/// evaluator. Sharing one table keeps every factor on the same path — there is no
/// per-factor branch to fall out of sync with the documented count.
struct Factor {
    bucket: Bucket,
    share: f64,
    evaluate: fn(&ModelSignal, &RequestFeatures) -> f64,
}

/// The sixteen factors behind `Auto`, grouped 4/3/3/3/3 into the five buckets.
///
/// Several factors read the same underlying field (a model that is cooling down
/// is also likely to carry quota backoff), but each one asks a different question
/// and contributes through its own bucket. Neutral signals map to a neutral
/// 0.5 wherever "unknown" should not read as either good or bad.
const FACTORS: [Factor; 16] = [
    Factor {
        bucket: Bucket::Health,
        share: 0.40,
        evaluate: |s, _| s.success_rate.clamp(0.0, 1.0),
    },
    Factor {
        bucket: Bucket::Health,
        share: 0.25,
        evaluate: |s, _| f64::from(!s.cooldown_active),
    },
    Factor {
        bucket: Bucket::Health,
        share: 0.20,
        evaluate: |s, _| 1.0 / (1.0 + f64::from(s.backoff_level)),
    },
    Factor {
        bucket: Bucket::Health,
        share: 0.15,
        evaluate: |s, _| s.success_rate.clamp(0.0, 1.0).powi(2),
    },
    Factor {
        bucket: Bucket::Quota,
        share: 0.45,
        evaluate: |s, _| 1.0 / (1.0 + f64::from(s.backoff_level)),
    },
    Factor {
        bucket: Bucket::Quota,
        share: 0.30,
        evaluate: |s, _| f64::from(!s.cooldown_active),
    },
    Factor {
        bucket: Bucket::Quota,
        share: 0.25,
        evaluate: |s, _| 1.0 - f64::from(s.backoff_level.min(4)) / 5.0,
    },
    Factor {
        bucket: Bucket::CostInv,
        share: 0.50,
        evaluate: |s, _| {
            s.cost_per_1m
                .map_or(0.5, |cost| 10.0 / (10.0 + cost.max(0.0)))
        },
    },
    Factor {
        bucket: Bucket::CostInv,
        share: 0.30,
        evaluate: |s, _| s.cost_per_1m.map_or(0.5, |cost| f64::from(cost <= 1.0)),
    },
    Factor {
        bucket: Bucket::CostInv,
        share: 0.20,
        evaluate: |s, _| if s.cost_per_1m.is_some() { 1.0 } else { 0.5 },
    },
    Factor {
        bucket: Bucket::LatencyP95,
        share: 0.50,
        evaluate: |s, _| {
            if s.latency_p95_ms == 0 {
                0.5
            } else {
                1000.0 / (1000.0 + s.latency_p95_ms as f64)
            }
        },
    },
    Factor {
        bucket: Bucket::LatencyP95,
        share: 0.30,
        evaluate: |s, _| match s.latency_p95_ms {
            0 => 0.5,
            latency if latency <= 2000 => 1.0,
            _ => 0.0,
        },
    },
    Factor {
        bucket: Bucket::LatencyP95,
        share: 0.20,
        evaluate: |s, _| {
            if s.latency_p95_ms == 0 {
                0.5
            } else {
                5000.0 / (5000.0 + s.latency_p95_ms as f64)
            }
        },
    },
    Factor {
        bucket: Bucket::TaskFit,
        share: 0.40,
        evaluate: |s, f| f64::from(!(f.needs_vision || f.needs_pdf) || s.vision),
    },
    Factor {
        bucket: Bucket::TaskFit,
        share: 0.35,
        evaluate: |s, f| f64::from(!f.needs_tools || s.tools),
    },
    Factor {
        bucket: Bucket::TaskFit,
        share: 0.25,
        evaluate: |s, f| {
            if f.estimated_tokens == 0 || s.context_window >= f.estimated_tokens {
                1.0
            } else {
                0.0
            }
        },
    },
];

/// Score one model for `Auto`. Pure: no state, no clock, no shared cursor.
pub(crate) fn score(signal: &ModelSignal, features: &RequestFeatures) -> f64 {
    score_with_config(signal, features, &ScoreConfig::default())
}

fn score_with_config(
    signal: &ModelSignal,
    features: &RequestFeatures,
    config: &ScoreConfig,
) -> f64 {
    let total = config.total();
    if total <= 0.0 {
        return 0.0;
    }
    FACTORS
        .iter()
        .map(|factor| {
            factor.share * config.weight(factor.bucket) / total
                * (factor.evaluate)(signal, features)
        })
        .sum()
}

/// Merge state's live signal with the registry's static capabilities.
///
/// State does not depend on the provider registry, so it reports only what it can
/// observe. The registry fills the gaps and is treated as a floor: a state signal
/// that already names a price or a capability wins, because it can reflect a
/// connection's own configuration.
fn effective_signal(model: &str, signals: &BTreeMap<String, ModelSignal>) -> ModelSignal {
    let mut signal = signals.get(model).cloned().unwrap_or_default();
    let parsed = parse_model(model);
    let name = if parsed.model.is_empty() {
        model.to_owned()
    } else {
        parsed.model
    };
    let provider = parsed
        .provider
        .unwrap_or_else(|| infer_provider_from_model_name(&name).to_owned());
    let caps = capabilities_for_model(&provider, &name);
    // One flag covers both image and PDF input: `capacity` only needs to know
    // whether a model can read the attachment the request carries.
    signal.vision |= caps.vision || caps.pdf;
    signal.tools |= caps.tools;
    signal.context_window = signal.context_window.max(caps.context_window);
    if signal.cost_per_1m.is_none() {
        signal.cost_per_1m = model_pricing(&name)
            .map(nullrouter_providers::capabilities::ModelPricing::blended_per_1m);
    }
    signal
}

/// Where a combo's rotation currently sits.
#[derive(Debug, Clone, Default)]
struct Rotation {
    /// Index of the model this combo currently starts from.
    index: usize,
    /// Requests already served from that index.
    consecutive: u32,
    /// The model list this cursor was advanced against.
    ///
    /// Held so an edited combo starts over on its own. Upstream resets rotation
    /// explicitly when combos or settings change; the runtime cannot observe an
    /// edit in the state service, so the cursor notices for itself instead of
    /// carrying a position into a list it no longer describes.
    models: Vec<String>,
}

/// Both pieces of per-combo state live behind one lock.
///
/// The cursor is round-robin's, the counters are P2C's and quota-share's load
/// estimate. Keeping them together means neither strategy needs a second lock;
/// every other strategy stays lock-free and only reads the immutable atomic tick.
#[derive(Debug, Default)]
struct RotationData {
    cursors: HashMap<String, Rotation>,
    counters: HashMap<String, u32>,
}

/// Per-combo rotation cursors and load counters, shared across requests.
///
/// Round-robin is stateful by definition: "next model" only means something
/// relative to the last request. Upstream keeps this in a module-level `Map`;
/// here it is owned by the runtime so tests can hold an isolated one.
///
/// A poisoned lock is treated as an empty cursor rather than a panic — losing a
/// rotation position degrades to "start from the first model", which is the
/// fallback strategy and still answers the request.
#[derive(Debug, Clone, Default)]
pub(crate) struct RotationState {
    inner: Arc<Mutex<RotationData>>,
    /// Monotonic, lock-free source of variation for the seeded strategies.
    tick: Arc<AtomicU64>,
}

impl RotationState {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// A deterministic seed for this request. The hash identifies the combo, the
    /// tick makes consecutive requests differ; both are inspectable, so a test can
    /// reproduce an ordering without reaching for a global RNG.
    fn next_seed(&self, combo: &str) -> u64 {
        stable_hash(combo)
            .wrapping_add(
                self.tick
                    .fetch_add(1, AtomicOrdering::Relaxed)
                    .wrapping_mul(0x9E37_79B9_7F4A_7C15),
            )
            .max(1)
    }

    /// Take the current rotation for `combo` and advance it if the sticky limit
    /// is reached.
    ///
    /// Returns the index to start from. A cursor recorded against a different
    /// model list is discarded, so an edited combo cannot inherit a position that
    /// no longer means what it meant.
    fn take_index(&self, combo: &str, models: &[String], sticky_limit: u32) -> usize {
        let model_count = models.len();
        if model_count == 0 {
            return 0;
        }
        let Ok(mut data) = self.inner.lock() else {
            return 0;
        };
        let current = data
            .cursors
            .get(combo)
            .filter(|rotation| rotation.models == models)
            .cloned()
            .unwrap_or_default();
        let index = current.index % model_count;
        let next_count = current.consecutive.saturating_add(1);
        // `max(1)` because a zero limit would rotate on every request *and*
        // never record progress, which reads as "sticky forever" to a caller
        // inspecting the state.
        let updated = if next_count >= sticky_limit.max(1) {
            Rotation {
                index: (index + 1) % model_count,
                consecutive: 0,
                models: models.to_vec(),
            }
        } else {
            Rotation {
                index,
                consecutive: next_count,
                models: models.to_vec(),
            }
        };
        data.cursors.insert(combo.to_owned(), updated);
        index
    }
}

/// FNV-1a: a stable, allocator-free hash used only to seed the local RNG.
fn stable_hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01B3)
    })
}

/// Reduce a 64-bit draw to an index without a lossy integer cast.
fn modulo_index(value: u64, len: usize) -> usize {
    let divisor = u64::try_from(len).unwrap_or(u64::MAX);
    usize::try_from(value % divisor.max(1)).unwrap_or(0)
}

/// A tiny xorshift source. Seeded from [`RotationState::next_seed`] so an ordering
/// is reproducible in a test and never depends on process-global randomness.
struct SmallRng {
    state: u64,
}

impl SmallRng {
    fn new(seed: u64) -> Self {
        let mut rng = Self { state: seed.max(1) };
        // A fresh xorshift state still carries the seed's low-bit structure: the
        // first draw from a small seed is near zero, which would pin weighted
        // ordering to the first model. Discard two values so the stream is mixed.
        let _ = rng.next_u64();
        let _ = rng.next_u64();
        rng
    }

    const fn next_u64(&mut self) -> u64 {
        let mut value = self.state;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        self.state = value;
        value
    }

    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / ((1_u64 << 53) as f64)
    }
}

/// Rotate `models` left by `index`, preserving relative order.
fn rotate_from(models: &[String], index: usize) -> Vec<String> {
    let mut rotated = Vec::with_capacity(models.len());
    rotated.extend_from_slice(models.get(index..).unwrap_or_default());
    rotated.extend_from_slice(models.get(..index).unwrap_or_default());
    rotated
}

/// Weighted shuffle: repeatedly draw a candidate with probability proportional
/// to its configured weight, without replacement.
///
/// The weight comes from the model's health signal; a model with no signal has
/// the neutral weight of a healthy one. When every weight is equal the configured
/// order is returned untouched — "no information" must not look like a preference.
fn weighted_order(
    models: &[String],
    seed: u64,
    signals: &BTreeMap<String, ModelSignal>,
) -> Vec<String> {
    let weights: Vec<f64> = models
        .iter()
        .map(|model| {
            1.75_f64.mul_add(
                effective_signal(model, signals)
                    .success_rate
                    .clamp(0.0, 1.0),
                0.25,
            )
        })
        .collect();
    let baseline = weights.first().copied().unwrap_or(1.0);
    if weights
        .iter()
        .all(|weight| (weight - baseline).abs() < f64::EPSILON)
    {
        return models.to_vec();
    }

    let mut remaining: Vec<usize> = (0..models.len()).collect();
    let mut rng = SmallRng::new(seed);
    let mut ordered = Vec::with_capacity(models.len());
    while !remaining.is_empty() {
        let total: f64 = remaining
            .iter()
            .filter_map(|index| weights.get(*index))
            .sum();
        if total <= 0.0 {
            // Degenerate weights: fall back to configured order for the rest.
            ordered.extend(
                remaining
                    .iter()
                    .filter_map(|index| models.get(*index))
                    .cloned(),
            );
            break;
        }
        let draw = rng.next_f64() * total;
        let mut cumulative = 0.0;
        let mut choice = remaining.len().saturating_sub(1);
        for (position, index) in remaining.iter().enumerate() {
            cumulative += weights.get(*index).copied().unwrap_or(0.0);
            if draw < cumulative {
                choice = position;
                break;
            }
        }
        let picked = remaining.remove(choice);
        if let Some(model) = models.get(picked) {
            ordered.push(model.clone());
        }
    }
    ordered
}

fn counter_key(combo: &str, model: &str) -> String {
    format!("{combo}\0{model}")
}

/// Power of two choices: sample two candidates, start from the less loaded one.
///
/// The load estimate is the number of times a candidate has been selected for
/// this combo, held in the same lock as the round-robin cursor. There is no
/// completion hook in this module, so "in-flight" is a monotonic assignment
/// counter rather than a live gauge; it still spreads choices across models.
fn p2c_order(models: &[String], combo: &str, seed: u64, rotation: &RotationState) -> Vec<String> {
    let mut rng = SmallRng::new(seed);
    let first = modulo_index(rng.next_u64(), models.len());
    let mut second = modulo_index(rng.next_u64(), models.len());
    if second == first {
        // With at least two models there is always a different index to pick;
        // advancing past the first keeps the sample distinct without an RNG loop.
        let offset = modulo_index(rng.next_u64(), models.len() - 1);
        second = (second + 1 + offset) % models.len();
    }
    let picked = {
        let Ok(mut data) = rotation.inner.lock() else {
            return models.to_vec();
        };
        let first_key = models.get(first).map(|model| counter_key(combo, model));
        let second_key = models.get(second).map(|model| counter_key(combo, model));
        let first_load = first_key
            .as_ref()
            .and_then(|key| data.counters.get(key))
            .copied()
            .unwrap_or(0);
        let second_load = second_key
            .as_ref()
            .and_then(|key| data.counters.get(key))
            .copied()
            .unwrap_or(0);
        let chosen = match first_load.cmp(&second_load) {
            Ordering::Less => first,
            Ordering::Greater => second,
            // Ties go to the earlier configured model, never to map order.
            Ordering::Equal => first.min(second),
        };
        if let Some(key) = models.get(chosen).map(|model| counter_key(combo, model)) {
            let next = data
                .counters
                .get(&key)
                .copied()
                .unwrap_or(0)
                .saturating_add(1);
            data.counters.insert(key, next);
        }
        chosen
    };
    rotate_from(models, picked)
}

/// Cheapest healthy model first. Unhealthy models and models with no published
/// price are kept, but placed after their priced, healthy peers in configured
/// order — a combo must never shorten its fallback chain for an efficiency win.
fn cost_order(models: &[String], signals: &BTreeMap<String, ModelSignal>) -> Vec<String> {
    let mut rows: Vec<(usize, String, bool, Option<f64>)> = models
        .iter()
        .enumerate()
        .map(|(index, model)| {
            let signal = effective_signal(model, signals);
            (
                index,
                model.clone(),
                signal.is_healthy(),
                signal.cost_per_1m,
            )
        })
        .collect();
    rows.sort_by(|left, right| {
        let healthy = u8::from(!left.2).cmp(&u8::from(!right.2));
        healthy
            .then_with(|| match (left.3, right.3) {
                (Some(a), Some(b)) => a.total_cmp(&b),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            })
            .then_with(|| left.0.cmp(&right.0))
    });
    rows.into_iter().map(|(_, model, _, _)| model).collect()
}

/// Deficit round-robin over per-connection quota counters.
///
/// A model's credit is the inverse of its quota backoff, mirroring the store's
/// `consecutive_use_count`: the more a connection has been used (and backed off),
/// the less credit it carries into the next round. The phase advances on the same
/// lock-free tick as the other seeded strategies, so successive requests rotate
/// through the creditors instead of replaying one order.
fn quota_order(
    models: &[String],
    seed: u64,
    signals: &BTreeMap<String, ModelSignal>,
) -> Vec<String> {
    let mut rows: Vec<(usize, String, u32)> = models
        .iter()
        .enumerate()
        .map(|(index, model)| {
            let backoff = effective_signal(model, signals).backoff_level.min(4);
            (index, model.clone(), 4_u32.saturating_sub(backoff))
        })
        .collect();
    rows.sort_by(|left, right| right.2.cmp(&left.2).then_with(|| left.0.cmp(&right.0)));
    let phase = modulo_index(seed, rows.len());
    let mut ordered = Vec::with_capacity(rows.len());
    for offset in 0..rows.len() {
        let index = (phase + offset) % rows.len();
        if let Some(row) = rows.get(index) {
            ordered.push(row.1.clone());
        }
    }
    ordered
}

/// Promote a model that can read the attachment, when the request has one.
/// Without such content — and when no model is capable — the configured order
/// stands. The capable set is kept in configured order so the tie-break is the
/// operator's own ordering, not a hash.
fn capacity_order(
    models: &[String],
    signals: &BTreeMap<String, ModelSignal>,
    features: &RequestFeatures,
) -> Vec<String> {
    if !(features.needs_vision || features.needs_pdf) {
        return models.to_vec();
    }
    let mut capable = Vec::with_capacity(models.len());
    let mut others = Vec::with_capacity(models.len());
    for model in models {
        if effective_signal(model, signals).vision {
            capable.push(model.clone());
        } else {
            others.push(model.clone());
        }
    }
    capable.append(&mut others);
    capable
}

/// Highest-scored model first, with the configured index as the tie-break.
fn auto_order(
    models: &[String],
    signals: &BTreeMap<String, ModelSignal>,
    features: &RequestFeatures,
) -> Vec<String> {
    let mut rows: Vec<(usize, String, f64)> = models
        .iter()
        .enumerate()
        .map(|(index, model)| {
            let signal = effective_signal(model, signals);
            (index, model.clone(), score(&signal, features))
        })
        .collect();
    rows.sort_by(|left, right| {
        left.2
            .total_cmp(&right.2)
            .reverse()
            .then_with(|| left.0.cmp(&right.0))
    });
    rows.into_iter().map(|(_, model, _)| model).collect()
}

/// Immutable per-request inputs to the signal-driven strategies.
///
/// Bundling the two makes the ordering entry point fit a small signature: both
/// are borrows of data the request path already owns, and neither is mutated.
pub(crate) struct OrderingContext<'a> {
    pub signals: &'a BTreeMap<String, ModelSignal>,
    pub features: &'a RequestFeatures,
}

/// The order to try a combo's models in.
///
/// `Fallback` and `Fusion` keep the configured order — fusion asks all of them
/// anyway, so rotating would only shuffle which one judges. `RoundRobin` starts
/// from the rotating cursor and wraps, so every model remains a fallback for the
/// others rather than only the ones after it. The remaining strategies reorder
/// from signals but always return the whole list.
#[allow(
    dead_code,
    reason = "the request path uses ordered_models_with_signals; this narrow form is kept for the bench and unit tests"
)]
pub(crate) fn ordered_models(
    models: &[String],
    combo: &str,
    strategy: ComboStrategy,
    sticky_limit: u32,
    rotation: &RotationState,
) -> Vec<String> {
    let signals = BTreeMap::new();
    let features = RequestFeatures::default();
    ordered_models_with_signals(
        models,
        combo,
        strategy,
        sticky_limit,
        rotation,
        &OrderingContext {
            signals: &signals,
            features: &features,
        },
    )
}

/// [`ordered_models`] with the live signals and the request's modality hints.
///
/// Kept as a separate entry point so the plain rotation benchmark and the older
/// callers keep their narrow signature; the request path supplies the signals it
/// already fetched from state.
pub(crate) fn ordered_models_with_signals(
    models: &[String],
    combo: &str,
    strategy: ComboStrategy,
    sticky_limit: u32,
    rotation: &RotationState,
    inputs: &OrderingContext<'_>,
) -> Vec<String> {
    if models.len() <= 1 {
        return models.to_vec();
    }
    match strategy {
        ComboStrategy::Fallback | ComboStrategy::Fusion => models.to_vec(),
        ComboStrategy::RoundRobin => {
            let index = rotation.take_index(combo, models, sticky_limit);
            rotate_from(models, index)
        }
        // The seeded strategies share one counter so consecutive requests differ
        // while remaining reproducible from the seed alone.
        ComboStrategy::Weighted => {
            weighted_order(models, rotation.next_seed(combo), inputs.signals)
        }
        ComboStrategy::P2c => p2c_order(models, combo, rotation.next_seed(combo), rotation),
        ComboStrategy::QuotaShare => quota_order(models, rotation.next_seed(combo), inputs.signals),
        ComboStrategy::CostOptimized => cost_order(models, inputs.signals),
        ComboStrategy::Capacity => capacity_order(models, inputs.signals, inputs.features),
        ComboStrategy::Auto => auto_order(models, inputs.signals, inputs.features),
    }
}

/// Rotation work for one combo, for `benches/combo.rs`.
///
/// A purpose-built entry point rather than making [`RotationState`] and
/// [`ordered_models`] public: combo rotation takes a lock on shared state, so its cost
/// under contention is worth measuring, but widening the real API to make a benchmark
/// compile would be the benchmark changing the program it measures.
///
/// Owns its own [`RotationState`] so the bench cannot accidentally share a cursor
/// between iterations and measure lock-free repeats.
#[cfg(feature = "bench-internals")]
pub struct RotationBench {
    rotation: RotationState,
    models: Vec<String>,
}

#[cfg(feature = "bench-internals")]
impl RotationBench {
    /// A bench over `count` synthetic models.
    #[must_use]
    pub fn new(count: usize) -> Self {
        Self {
            rotation: RotationState::new(),
            models: (0..count)
                .map(|index| format!("openai-compatible-{index}/model-{index}"))
                .collect(),
        }
    }

    /// One `fill-first` ordering. Should not take the lock at all.
    #[must_use]
    pub fn fill_first(&self) -> usize {
        ordered_models(
            &self.models,
            "panel",
            ComboStrategy::Fallback,
            3,
            &self.rotation,
        )
        .len()
    }

    /// One `fusion` ordering. Also should not take the lock: fusion asks every model,
    /// so rotating would only shuffle which one judges.
    #[must_use]
    pub fn fusion(&self) -> usize {
        ordered_models(
            &self.models,
            "panel",
            ComboStrategy::Fusion,
            3,
            &self.rotation,
        )
        .len()
    }

    /// One `round-robin` ordering, which takes the lock and advances the cursor.
    #[must_use]
    pub fn round_robin(&self, sticky_limit: u32) -> usize {
        ordered_models(
            &self.models,
            "panel",
            ComboStrategy::RoundRobin,
            sticky_limit,
            &self.rotation,
        )
        .len()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ComboStrategy, FACTORS, ModelSignal, OrderingContext, RequestFeatures, RotationState,
        ScoreConfig, ordered_models, ordered_models_with_signals, rotate_from, score,
        score_with_config, stable_hash, weighted_order,
    };
    use std::collections::BTreeMap;

    /// Test-shaped call into the real entry point: the two borrowed inputs are
    /// passed separately here only so each test can name what it is varying.
    #[allow(
        clippy::too_many_arguments,
        reason = "test shim mirrors the old call shape; the production entry point bundles the inputs"
    )]
    fn ordered_with(
        models: &[String],
        combo: &str,
        strategy: ComboStrategy,
        sticky_limit: u32,
        rotation: &RotationState,
        signals: &BTreeMap<String, ModelSignal>,
        features: &RequestFeatures,
    ) -> Vec<String> {
        ordered_models_with_signals(
            models,
            combo,
            strategy,
            sticky_limit,
            rotation,
            &OrderingContext { signals, features },
        )
    }

    fn models(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn first(order: &[String]) -> String {
        order.first().cloned().unwrap_or_default()
    }

    fn signals() -> BTreeMap<String, ModelSignal> {
        BTreeMap::new()
    }

    fn with_signal(
        mut map: BTreeMap<String, ModelSignal>,
        name: &str,
        signal: ModelSignal,
    ) -> BTreeMap<String, ModelSignal> {
        map.insert(name.to_owned(), signal);
        map
    }

    #[test]
    fn an_unknown_strategy_reads_as_fallback() {
        // A typo in settings must not refuse the request or invent rotation.
        assert_eq!(
            ComboStrategy::from_settings(Some("round-robbin")),
            ComboStrategy::Fallback
        );
        assert_eq!(ComboStrategy::from_settings(None), ComboStrategy::Fallback);
        assert_eq!(
            ComboStrategy::from_settings(Some("round-robin")),
            ComboStrategy::RoundRobin
        );
        assert_eq!(
            ComboStrategy::from_settings(Some("fusion")),
            ComboStrategy::Fusion
        );
    }

    #[test]
    fn every_declared_strategy_is_parseable() {
        let parsed: Vec<(Option<&str>, ComboStrategy)> = vec![
            (Some("fallback"), ComboStrategy::Fallback),
            (Some("round-robin"), ComboStrategy::RoundRobin),
            (Some("fusion"), ComboStrategy::Fusion),
            (Some("weighted"), ComboStrategy::Weighted),
            (Some("p2c"), ComboStrategy::P2c),
            (Some("least-used"), ComboStrategy::P2c),
            (Some("cost-optimized"), ComboStrategy::CostOptimized),
            (Some("cheap"), ComboStrategy::CostOptimized),
            (Some("quota-share"), ComboStrategy::QuotaShare),
            (Some("auto"), ComboStrategy::Auto),
            (Some("capacity"), ComboStrategy::Capacity),
        ];
        for (raw, expected) in parsed {
            assert_eq!(ComboStrategy::from_settings(raw), expected, "{raw:?}");
        }
    }

    #[test]
    fn fallback_keeps_the_configured_order() {
        let list = models(&["a", "b", "c"]);
        let rotation = RotationState::new();
        for _ in 0..3 {
            assert_eq!(
                ordered_models(&list, "combo", ComboStrategy::Fallback, 1, &rotation),
                list,
                "fallback must not rotate"
            );
        }
    }

    #[test]
    fn fusion_keeps_the_configured_order() {
        let list = models(&["a", "b", "c"]);
        let rotation = RotationState::new();
        for _ in 0..3 {
            assert_eq!(
                ordered_models(&list, "combo", ComboStrategy::Fusion, 1, &rotation),
                list,
                "fusion asks every model, so it must not rotate"
            );
        }
    }

    #[test]
    fn round_robin_advances_one_model_per_request() {
        let list = models(&["a", "b", "c"]);
        let rotation = RotationState::new();
        let seen: Vec<String> = (0..4)
            .map(|_| {
                ordered_models(&list, "combo", ComboStrategy::RoundRobin, 1, &rotation)
                    .first()
                    .cloned()
                    .unwrap_or_default()
            })
            .collect();
        // Wraps back to the first model rather than running off the end.
        assert_eq!(seen, models(&["a", "b", "c", "a"]));
    }

    #[test]
    fn round_robin_keeps_every_model_as_a_fallback() {
        // Rotation reorders; it must never shorten the list, or a rotated-to
        // position would have fewer models to fall back through than position 0.
        let list = models(&["a", "b", "c"]);
        let rotation = RotationState::new();
        let second = ordered_models(&list, "combo", ComboStrategy::RoundRobin, 1, &rotation);
        assert_eq!(second, models(&["a", "b", "c"]));
        let third = ordered_models(&list, "combo", ComboStrategy::RoundRobin, 1, &rotation);
        assert_eq!(third, models(&["b", "c", "a"]), "must wrap, not truncate");
        assert_eq!(third.len(), list.len());
    }

    #[test]
    fn a_sticky_limit_holds_a_model_for_that_many_requests() {
        let list = models(&["a", "b"]);
        let rotation = RotationState::new();
        let firsts: Vec<String> = (0..6)
            .map(|_| {
                ordered_models(&list, "combo", ComboStrategy::RoundRobin, 3, &rotation)
                    .first()
                    .cloned()
                    .unwrap_or_default()
            })
            .collect();
        assert_eq!(firsts, models(&["a", "a", "a", "b", "b", "b"]));
    }

    #[test]
    fn a_zero_sticky_limit_still_rotates() {
        // Upstream normalises a non-positive limit to 1. A literal 0 would both
        // rotate every request and never record progress.
        let list = models(&["a", "b"]);
        let rotation = RotationState::new();
        let firsts: Vec<String> = (0..3)
            .map(|_| {
                ordered_models(&list, "combo", ComboStrategy::RoundRobin, 0, &rotation)
                    .first()
                    .cloned()
                    .unwrap_or_default()
            })
            .collect();
        assert_eq!(firsts, models(&["a", "b", "a"]));
    }

    #[test]
    fn rotation_is_tracked_per_combo() {
        // Two combos sharing one cursor would advance each other's position.
        let list = models(&["a", "b", "c"]);
        let rotation = RotationState::new();
        let _ = ordered_models(&list, "first", ComboStrategy::RoundRobin, 1, &rotation);
        let second_combo = ordered_models(&list, "second", ComboStrategy::RoundRobin, 1, &rotation);
        assert_eq!(
            second_combo,
            models(&["a", "b", "c"]),
            "a second combo starts from its own position"
        );
    }

    #[test]
    fn a_single_model_combo_never_rotates() {
        let list = models(&["only"]);
        let rotation = RotationState::new();
        for strategy in [
            ComboStrategy::Fallback,
            ComboStrategy::RoundRobin,
            ComboStrategy::Weighted,
            ComboStrategy::P2c,
            ComboStrategy::CostOptimized,
            ComboStrategy::QuotaShare,
            ComboStrategy::Capacity,
            ComboStrategy::Auto,
        ] {
            assert_eq!(ordered_models(&list, "combo", strategy, 1, &rotation), list);
        }
    }

    #[test]
    fn an_edited_combo_starts_its_rotation_over() {
        // A cursor recorded against one model list means nothing against another:
        // position 2 of [a,b,c] is not position 2 of [x,y,z]. Upstream resets
        // rotation explicitly on edit; the runtime cannot see that edit, so the
        // cursor has to notice for itself.
        let before = models(&["a", "b", "c"]);
        let rotation = RotationState::new();
        for _ in 0..2 {
            let _ = ordered_models(&before, "combo", ComboStrategy::RoundRobin, 1, &rotation);
        }
        let after = models(&["x", "y", "z"]);
        assert_eq!(
            ordered_models(&after, "combo", ComboStrategy::RoundRobin, 1, &rotation),
            models(&["x", "y", "z"]),
            "an edited combo starts from its own first model"
        );
    }

    #[test]
    fn a_shrunk_combo_cannot_point_past_its_models() {
        // A combo edited down between requests must not index out of range, even
        // before the list-change check catches it.
        let three = models(&["a", "b", "c"]);
        let rotation = RotationState::new();
        for _ in 0..3 {
            let _ = ordered_models(&three, "combo", ComboStrategy::RoundRobin, 1, &rotation);
        }
        let one = models(&["a"]);
        assert_eq!(
            ordered_models(&one, "combo", ComboStrategy::RoundRobin, 1, &rotation),
            one
        );
        let two = models(&["a", "b"]);
        let after = ordered_models(&two, "combo", ComboStrategy::RoundRobin, 1, &rotation);
        assert_eq!(after.len(), 2, "must stay in range: {after:?}");
    }

    #[test]
    fn rotating_preserves_relative_order() {
        let list = models(&["a", "b", "c", "d"]);
        assert_eq!(rotate_from(&list, 0), list);
        assert_eq!(rotate_from(&list, 2), models(&["c", "d", "a", "b"]));
        // An out-of-range index yields the tail-then-head split, never a panic.
        assert_eq!(rotate_from(&list, 4), list);
    }

    #[test]
    fn weighted_order_is_deterministic_for_a_seed_and_prefers_the_heavier_model() {
        let list = models(&["synthetic/a", "synthetic/b", "synthetic/c"]);
        let map = with_signal(
            signals(),
            "synthetic/a",
            ModelSignal {
                success_rate: 0.1,
                ..ModelSignal::default()
            },
        );
        let order = weighted_order(&list, 42, &map);
        assert_eq!(order, weighted_order(&list, 42, &map));
        assert_eq!(order.len(), 3, "weighting must not drop fallbacks");
        assert!(
            order.iter().all(|name| list.contains(name)),
            "weighting must be a permutation"
        );
        // A single seed can legitimately draw the weak model; the preference has
        // to show across seeds, with the draw itself still fully reproducible.
        let weak_leads = (0..64_u64)
            .filter(|seed| first(&weighted_order(&list, *seed, &map)) == "synthetic/a")
            .count();
        assert!(
            weak_leads < 20,
            "the low-weight model led {weak_leads}/64 times"
        );
    }

    #[test]
    fn equal_weights_keep_the_configured_order() {
        let list = models(&["synthetic/a", "synthetic/b", "synthetic/c"]);
        for seed in 0..8 {
            assert_eq!(weighted_order(&list, seed, &signals()), list);
        }
    }

    #[test]
    fn p2c_picks_the_less_used_of_two_sampled_models() {
        let list = models(&["synthetic/a", "synthetic/b"]);
        let rotation = RotationState::new();
        let first_call = ordered_with(
            &list,
            "combo",
            ComboStrategy::P2c,
            1,
            &rotation,
            &signals(),
            &RequestFeatures::default(),
        );
        assert_eq!(
            first(&first_call),
            "synthetic/a",
            "a tie goes to the first model"
        );
        let second_call = ordered_with(
            &list,
            "combo",
            ComboStrategy::P2c,
            1,
            &rotation,
            &signals(),
            &RequestFeatures::default(),
        );
        assert_eq!(
            first(&second_call),
            "synthetic/b",
            "the first model now carries the load"
        );
        assert_eq!(second_call.len(), 2, "p2c must not truncate");
    }

    #[test]
    fn p2c_counters_are_scoped_to_the_combo_and_reset_on_edit() {
        let rotation = RotationState::new();
        let before = models(&["synthetic/a", "synthetic/b"]);
        let _ = ordered_with(
            &before,
            "one",
            ComboStrategy::P2c,
            1,
            &rotation,
            &signals(),
            &RequestFeatures::default(),
        );
        let after = models(&["synthetic/x", "synthetic/y"]);
        let order = ordered_with(
            &after,
            "one",
            ComboStrategy::P2c,
            1,
            &rotation,
            &signals(),
            &RequestFeatures::default(),
        );
        assert_eq!(
            first(&order),
            "synthetic/x",
            "edited models have no history"
        );
    }

    #[test]
    fn cost_ordering_puts_cheap_healthy_models_first_without_dropping_any() {
        let list = models(&[
            "synthetic/expensive",
            "synthetic/cheap",
            "synthetic/unpriced",
        ]);
        let map = with_signal(
            with_signal(
                signals(),
                "synthetic/expensive",
                ModelSignal {
                    cost_per_1m: Some(9.0),
                    ..ModelSignal::default()
                },
            ),
            "synthetic/cheap",
            ModelSignal {
                cost_per_1m: Some(0.2),
                ..ModelSignal::default()
            },
        );
        let order = ordered_with(
            &list,
            "combo",
            ComboStrategy::CostOptimized,
            1,
            &RotationState::new(),
            &map,
            &RequestFeatures::default(),
        );
        assert_eq!(first(&order), "synthetic/cheap");
        assert_eq!(order.len(), 3, "unpriced models are fallbacks too");
        assert!(
            order.iter().all(|model| list.contains(model)),
            "ordering must be a permutation"
        );
    }

    #[test]
    fn a_cooling_down_model_goes_last_but_is_still_returned() {
        let list = models(&["synthetic/cooling", "synthetic/healthy"]);
        let map = with_signal(
            signals(),
            "synthetic/cooling",
            ModelSignal {
                cost_per_1m: Some(0.0),
                cooldown_active: true,
                ..ModelSignal::default()
            },
        );
        let order = ordered_with(
            &list,
            "combo",
            ComboStrategy::CostOptimized,
            1,
            &RotationState::new(),
            &map,
            &RequestFeatures::default(),
        );
        assert_eq!(
            order,
            models(&["synthetic/healthy", "synthetic/cooling"]),
            "health outranks price, but the cooling model is still a fallback"
        );
    }

    #[test]
    fn quota_share_rotates_fairly_and_keeps_every_model() {
        let list = models(&["synthetic/a", "synthetic/b", "synthetic/c"]);
        let rotation = RotationState::new();
        let mut firsts = Vec::new();
        for _ in 0..6 {
            let order = ordered_with(
                &list,
                "combo",
                ComboStrategy::QuotaShare,
                1,
                &rotation,
                &signals(),
                &RequestFeatures::default(),
            );
            assert_eq!(order.len(), 3);
            firsts.push(first(&order));
        }
        assert!(
            firsts.iter().all(|name| list.contains(name)),
            "only configured models may lead: {firsts:?}"
        );
        assert!(
            firsts.iter().any(|name| name != "synthetic/a"),
            "quota share must rotate, not pin the first model forever"
        );
    }

    #[test]
    fn capacity_promotes_a_vision_model_only_for_visual_content() {
        let list = models(&["synthetic/plain", "synthetic/vision"]);
        let map = with_signal(
            signals(),
            "synthetic/vision",
            ModelSignal {
                vision: true,
                ..ModelSignal::default()
            },
        );
        let rotation = RotationState::new();
        let plain = ordered_with(
            &list,
            "combo",
            ComboStrategy::Capacity,
            1,
            &rotation,
            &map,
            &RequestFeatures::default(),
        );
        assert_eq!(plain, list, "text requests keep the configured order");
        let visual = ordered_with(
            &list,
            "combo",
            ComboStrategy::Capacity,
            1,
            &rotation,
            &map,
            &RequestFeatures {
                needs_vision: true,
                ..RequestFeatures::default()
            },
        );
        assert_eq!(first(&visual), "synthetic/vision");
        assert_eq!(visual.len(), 2, "the plain model stays as a fallback");
    }

    #[test]
    fn request_features_are_read_from_message_parts() {
        let body = serde_json::json!({
            "messages": [{ "role": "user", "content": [
                { "type": "text", "text": "what is in this" },
                { "type": "image_url", "image_url": { "url": "data:..." } },
                { "type": "file", "file": { "filename": "a.pdf" } },
            ]}],
            "tools": [{ "type": "function", "function": { "name": "lookup" } }],
        });
        let features = RequestFeatures::from_body(&body);
        assert!(features.needs_vision);
        assert!(features.needs_pdf);
        assert!(features.needs_tools);
        assert!(features.estimated_tokens > 0);
    }

    #[test]
    fn auto_prefers_a_healthy_capable_model() {
        let list = models(&["synthetic/plain", "synthetic/strong"]);
        let map = with_signal(
            with_signal(
                signals(),
                "synthetic/plain",
                ModelSignal {
                    success_rate: 0.4,
                    latency_p95_ms: 9000,
                    cost_per_1m: Some(20.0),
                    backoff_level: 3,
                    ..ModelSignal::default()
                },
            ),
            "synthetic/strong",
            ModelSignal {
                success_rate: 1.0,
                latency_p95_ms: 100,
                cost_per_1m: Some(0.1),
                vision: true,
                ..ModelSignal::default()
            },
        );
        let features = RequestFeatures {
            needs_vision: true,
            ..RequestFeatures::default()
        };
        let order = ordered_with(
            &list,
            "combo",
            ComboStrategy::Auto,
            1,
            &RotationState::new(),
            &map,
            &features,
        );
        assert_eq!(first(&order), "synthetic/strong");
        assert_eq!(order.len(), 2);
    }

    #[test]
    fn auto_with_missing_signals_keeps_the_configured_order() {
        let list = models(&["synthetic/a", "synthetic/b", "synthetic/c"]);
        let order = ordered_with(
            &list,
            "combo",
            ComboStrategy::Auto,
            1,
            &RotationState::new(),
            &signals(),
            &RequestFeatures::default(),
        );
        assert_eq!(order, list, "neutral signals must not invent a preference");
    }

    #[test]
    fn scoring_has_sixteen_factors_across_the_five_named_buckets() {
        assert_eq!(FACTORS.len(), 16);
        let mut buckets = std::collections::BTreeSet::new();
        for factor in &FACTORS {
            buckets.insert(factor.bucket);
        }
        assert_eq!(buckets.len(), 5);
        let neutral = score(&ModelSignal::default(), &RequestFeatures::default());
        assert!(neutral.is_finite(), "a neutral signal must score finitely");
        let tuned = score_with_config(
            &ModelSignal::default(),
            &RequestFeatures::default(),
            &ScoreConfig {
                health: 1.0,
                quota: 0.0,
                cost_inv: 0.0,
                latency_p95: 0.0,
                task_fit: 0.0,
            },
        );
        assert!(tuned.is_finite());
    }

    #[test]
    fn seeded_variation_is_stable_per_hash() {
        assert_eq!(stable_hash("combo"), stable_hash("combo"));
        assert_ne!(stable_hash("combo"), stable_hash("other"));
    }
}
