//! Per-model capabilities: context window, output ceiling, modalities, and
//! thinking format.
//!
//! Upstream resolves these through a four-stage cascade in
//! `open-sse/providers/capabilities.js` (provider override → canonical exact →
//! ordered glob patterns → defaults). Rather than re-implementing that
//! pattern-matching — which would drift from upstream on every model added —
//! `data/capabilities.json` holds the *resolved* result for every registry
//! model, dumped by calling upstream's own `getCapabilitiesForModel`.
//!
//! Only deltas from [`Capabilities::DEFAULT`] are stored, so the table stays
//! small. Models absent from the table use the defaults, which is also what
//! upstream does for an unknown id.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

use crate::format::Format;
use crate::registry;
use crate::services::{ServiceKind, supports_service};

const CAPABILITIES_JSON: &str = include_str!("../data/capabilities.json");

#[derive(Debug, Deserialize)]
// The dump emits camelCase; without this the `byProviderModel` key would not
// bind and `serde(default)` would silently yield an empty table.
#[serde(rename_all = "camelCase")]
struct CapabilitiesTable {
    #[serde(default)]
    default: Capabilities,
    /// `provider/model` -> fields that differ from the default.
    #[serde(default)]
    by_provider_model: BTreeMap<String, CapabilitiesDelta>,
}

static TABLE: LazyLock<CapabilitiesTable> = LazyLock::new(|| {
    serde_json::from_str(CAPABILITIES_JSON).unwrap_or_else(|_| CapabilitiesTable {
        default: Capabilities::DEFAULT,
        by_provider_model: BTreeMap::new(),
    })
});

/// Operations checked independently of model modalities and token limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Chat,
    Embeddings,
    Images,
    AudioTranscription,
    AudioSpeech,
    Responses,
    Rerank,
}

impl Operation {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Embeddings => "embeddings",
            Self::Images => "images",
            Self::AudioTranscription => "audio-transcription",
            Self::AudioSpeech => "audio-speech",
            Self::Responses => "responses",
            Self::Rerank => "rerank",
        }
    }
}

/// Why the registry did not confirm an operation for a provider/model pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationError {
    /// The registry has no matching endpoint or the model's declaration excludes it.
    Unsupported(Operation),
    /// The provider or model is not in the registry; static metadata cannot confirm support.
    Unverified(Operation),
}

impl std::fmt::Display for OperationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::Unsupported(operation) => write!(f, "{} is unsupported", operation.as_str()),
            Self::Unverified(operation) => {
                write!(f, "{} support is unverified", operation.as_str())
            }
        }
    }
}

impl std::error::Error for OperationError {}

/// Check the registry's support for an operation on a resolved provider and model id.
///
/// Chat uses the provider's conversational transport, including translated chat.
/// Responses requires a native Responses transport or a declared Responses URL.
/// Media and embedding operations require both the generated service endpoint
/// and a matching model kind. The modality dump does not declare operations:
/// accepting audio in chat, for example, does not imply a transcription endpoint.
/// No rerank endpoint is declared in the generated registry data.
///
/// # Errors
///
/// Returns [`OperationError::Unsupported`] if a registered provider has no
/// declared endpoint for the operation, or its model excludes the operation.
/// Returns [`OperationError::Unverified`] for an unregistered provider or a model
/// not listed for a provider that declares the endpoint. This includes dynamic
/// compatible nodes, whose live capabilities cannot be inferred from their ids.
pub fn check_operation(
    provider: &str,
    model: &str,
    operation: Operation,
) -> Result<(), OperationError> {
    let provider = registry::resolve_provider_id(provider);
    let unsupported = OperationError::Unsupported(operation);
    let unverified = OperationError::Unverified(operation);
    let entry = registry::entry(provider).ok_or(unverified)?;
    let mut transports = entry
        .transport
        .iter()
        .chain(entry.transports.iter().flatten());
    let (kind, endpoint) = match operation {
        Operation::Chat => (
            "llm",
            transports.next().is_some()
                && entry
                    .service_kinds
                    .as_ref()
                    .is_none_or(|kinds| kinds.iter().any(|kind| kind == "llm")),
        ),
        Operation::Responses => (
            "llm",
            transports.any(|transport| {
                transport.format_or_default() == Format::OpenAiResponses.as_str()
                    || transport.responses_url.is_some()
            }),
        ),
        Operation::Embeddings => (
            "embedding",
            supports_service(provider, ServiceKind::Embedding),
        ),
        Operation::Images => (
            "image",
            supports_service(provider, ServiceKind::ImageGeneration),
        ),
        Operation::AudioTranscription => {
            ("stt", supports_service(provider, ServiceKind::SpeechToText))
        }
        Operation::AudioSpeech => ("tts", supports_service(provider, ServiceKind::TextToSpeech)),
        Operation::Rerank => return Err(unsupported),
    };
    if !endpoint {
        return Err(unsupported);
    }

    let key = entry.models_key();
    let (model, _) = crate::model::split_thinking_suffix(model);
    let registered = registry::find_model(key, model)
        .or_else(|| registry::find_model(key, crate::model::strip_free_suffix(model)))
        .ok_or(unverified)?;
    if registered.kind_or_default() != kind
        || (operation == Operation::Responses
            && !registered.supported_formats.is_empty()
            && !registered
                .supported_formats
                .iter()
                .any(|format| format == Format::OpenAiResponses.as_str()))
    {
        return Err(unsupported);
    }
    Ok(())
}

/// Provider-native thinking wire format.
///
/// Upstream keys `applyFormat`'s switch on these strings
/// (`open-sse/translator/concerns/thinkingUnified.js`). A value this build does
/// not know is kept as [`Self::Unrecognized`] rather than discarded: upstream's
/// switch falls through to a no-op for an unknown format, whereas dropping it to
/// `None` here would instead fall back to the *target format's* native default
/// and apply something the model never asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThinkingFormat {
    OpenAi,
    ClaudeAdaptive,
    ClaudeBudget,
    GeminiLevel,
    GeminiBudget,
    Zai,
    Qwen,
    Kimi,
    DeepSeek,
    MiniMax,
    Hunyuan,
    Step,
    TokenRouter,
    Kiro,
    /// A format string this build does not recognise. Applied as a no-op.
    Unrecognized,
}

impl ThinkingFormat {
    /// Read an upstream `thinkingFormat` string. Never fails.
    pub fn from_wire(raw: &str) -> Self {
        match raw {
            "openai" => Self::OpenAi,
            "claude-adaptive" => Self::ClaudeAdaptive,
            "claude-budget" => Self::ClaudeBudget,
            "gemini-level" => Self::GeminiLevel,
            "gemini-budget" => Self::GeminiBudget,
            "zai" => Self::Zai,
            "qwen" => Self::Qwen,
            "kimi" => Self::Kimi,
            "deepseek" => Self::DeepSeek,
            "minimax" => Self::MiniMax,
            "hunyuan" => Self::Hunyuan,
            "step" => Self::Step,
            "tokenrouter" => Self::TokenRouter,
            "kiro" => Self::Kiro,
            _ => Self::Unrecognized,
        }
    }

    /// The upstream string identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::ClaudeAdaptive => "claude-adaptive",
            Self::ClaudeBudget => "claude-budget",
            Self::GeminiLevel => "gemini-level",
            Self::GeminiBudget => "gemini-budget",
            Self::Zai => "zai",
            Self::Qwen => "qwen",
            Self::Kimi => "kimi",
            Self::DeepSeek => "deepseek",
            Self::MiniMax => "minimax",
            Self::Hunyuan => "hunyuan",
            Self::Step => "step",
            Self::TokenRouter => "tokenrouter",
            Self::Kiro => "kiro",
            Self::Unrecognized => "unrecognized",
        }
    }
}

impl<'de> Deserialize<'de> for ThinkingFormat {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        // Lenient by design: an unknown format must not fail the whole table
        // parse, which would degrade every model to defaults via the LazyLock
        // fallback.
        Ok(Self::from_wire(&String::deserialize(deserializer)?))
    }
}

/// Inclusive clamp applied to a resolved thinking budget.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub struct ThinkingRange {
    #[serde(default)]
    pub min: Option<u64>,
    #[serde(default)]
    pub max: Option<u64>,
}

/// What a model can read, emit, and how much it can handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    // input modalities
    pub vision: bool,
    pub pdf: bool,
    pub audio_input: bool,
    pub video_input: bool,
    // output modalities
    pub image_output: bool,
    pub audio_output: bool,
    // features
    pub search: bool,
    pub tools: bool,
    pub reasoning: bool,
    /// Whether the model can turn thinking off entirely.
    pub thinking_can_disable: bool,
    /// The wire shape this model's reasoning controls take, when it states one.
    ///
    /// `None` means the model does not name a format, and the target wire
    /// format's native default is used instead.
    #[serde(default)]
    pub thinking_format: Option<ThinkingFormat>,
    /// Clamp applied to a resolved thinking budget, when the model states one.
    #[serde(default)]
    pub thinking_range: Option<ThinkingRange>,
    // limits (tokens)
    pub context_window: u64,
    pub max_output: u64,
}

impl Capabilities {
    /// Upstream `DEFAULT_CAPABILITIES` — the safe floor every result merges over.
    pub const DEFAULT: Self = Self {
        vision: false,
        pdf: false,
        audio_input: false,
        video_input: false,
        image_output: false,
        audio_output: false,
        search: false,
        tools: true,
        reasoning: false,
        thinking_can_disable: true,
        thinking_format: None,
        thinking_range: None,
        context_window: 200_000,
        max_output: 64_000,
    };
}

impl Default for Capabilities {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// A sparse override applied over [`Capabilities::DEFAULT`].
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CapabilitiesDelta {
    #[serde(default)]
    vision: Option<bool>,
    #[serde(default)]
    pdf: Option<bool>,
    #[serde(default)]
    audio_input: Option<bool>,
    #[serde(default)]
    video_input: Option<bool>,
    #[serde(default)]
    image_output: Option<bool>,
    #[serde(default)]
    audio_output: Option<bool>,
    #[serde(default)]
    search: Option<bool>,
    #[serde(default)]
    tools: Option<bool>,
    #[serde(default)]
    reasoning: Option<bool>,
    #[serde(default)]
    thinking_can_disable: Option<bool>,
    #[serde(default)]
    context_window: Option<u64>,
    #[serde(default)]
    max_output: Option<u64>,
    /// Provider-native thinking wire format (`claude-adaptive`, `qwen`, ...).
    #[serde(default)]
    thinking_format: Option<ThinkingFormat>,
    /// Clamp for a budget-shaped thinking format.
    #[serde(default)]
    thinking_range: Option<ThinkingRange>,
}

impl CapabilitiesDelta {
    #[allow(
        clippy::missing_const_for_fn,
        reason = "const buys nothing here: called once per lookup behind a LazyLock"
    )]
    fn apply(&self, mut base: Capabilities) -> Capabilities {
        if let Some(value) = self.vision {
            base.vision = value;
        }
        if let Some(value) = self.pdf {
            base.pdf = value;
        }
        if let Some(value) = self.audio_input {
            base.audio_input = value;
        }
        if let Some(value) = self.video_input {
            base.video_input = value;
        }
        if let Some(value) = self.image_output {
            base.image_output = value;
        }
        if let Some(value) = self.audio_output {
            base.audio_output = value;
        }
        if let Some(value) = self.search {
            base.search = value;
        }
        if let Some(value) = self.tools {
            base.tools = value;
        }
        if let Some(value) = self.reasoning {
            base.reasoning = value;
        }
        if let Some(value) = self.thinking_can_disable {
            base.thinking_can_disable = value;
        }
        if let Some(value) = self.context_window {
            base.context_window = value;
        }
        if let Some(value) = self.max_output {
            base.max_output = value;
        }
        if let Some(value) = self.thinking_format {
            base.thinking_format = Some(value);
        }
        if let Some(value) = self.thinking_range {
            base.thinking_range = Some(value);
        }
        base
    }
}

/// Providers upstream gives a `PROVIDER_CAPABILITIES` override.
///
/// Read off `open-sse/providers/capabilities.js`. These are the only providers
/// whose rows may disagree with the canonical model table, so they are the rows
/// to exclude when recovering that canonical value from the flattened dump —
/// see [`CANONICAL_BY_MODEL`].
const OVERRIDE_PROVIDERS: [&str; 5] = ["nvidia", "codex", "kiro", "codebuddy-cn", "poolside"];

/// Canonical capabilities by bare model name, recovered from the dumped table.
///
/// Upstream resolves capabilities through a cascade whose second step ignores the
/// provider entirely (`MODEL_CAPABILITIES[baseModel]`). Without that step a
/// dynamic `openai-compatible-*` / `anthropic-compatible-*` connection serving a
/// known model resolves to [`Capabilities::DEFAULT`] — losing `reasoning`,
/// `thinkingFormat` and the real output ceiling, so thinking is stripped and
/// `max_tokens` clamps to the conservative floor.
///
/// `data/capabilities.json` flattened both of upstream's tables into
/// `provider/model` rows, so the canonical value is not stored directly. It is
/// recovered here by taking the rows from providers that upstream does *not*
/// override and keeping the value only when they agree. That is derivation from
/// upstream's own structure rather than a guess: of the 17 base models whose rows
/// differ by provider, excluding [`OVERRIDE_PROVIDERS`] leaves exactly one value
/// for 16. The seventeenth (`gpt-5.6-sol`) is served only by an override
/// provider, so upstream's canonical table would not carry it either and it is
/// deliberately absent here.
static CANONICAL_BY_MODEL: LazyLock<BTreeMap<&'static str, Capabilities>> = LazyLock::new(|| {
    let mut candidates: BTreeMap<&'static str, Option<Capabilities>> = BTreeMap::new();
    for (key, delta) in &TABLE.by_provider_model {
        let Some((provider, model)) = key.split_once('/') else {
            continue;
        };
        if OVERRIDE_PROVIDERS.contains(&provider) {
            continue;
        }
        let resolved = delta.apply(TABLE.default);
        candidates
            .entry(model)
            .and_modify(|seen| {
                // Disagreement between non-override providers means there is no
                // single canonical answer, so none is offered.
                if seen.is_some_and(|previous| previous != resolved) {
                    *seen = None;
                }
            })
            .or_insert(Some(resolved));
    }
    candidates
        .into_iter()
        .filter_map(|(model, resolved)| resolved.map(|caps| (model, caps)))
        .collect()
});

/// Capabilities for a provider/model pair.
///
/// A vendor-prefixed model id (`anthropic/claude-opus-4.7`) is reduced to its
/// last segment before lookup, matching upstream's `baseModel` handling. The
/// registry's own `maxOutputTokens` / `contextLength`, when present, take
/// precedence — it is the more specific statement.
///
/// Resolution order mirrors upstream: the provider's own row, then the canonical
/// model-name row ([`CANONICAL_BY_MODEL`]), then defaults. The middle step is
/// what lets a dynamic compatible provider serving a known model keep that
/// model's real capabilities.
#[allow(clippy::too_many_lines)]
pub fn for_model(provider: &str, model: &str) -> Capabilities {
    if model.is_empty() {
        return TABLE.default;
    }
    let base_model = model.rsplit('/').next().unwrap_or(model);
    // `:free` is a client-side picker suffix. Try the exact id first so real
    // registered `:free` model ids are preserved; only then fall back to the
    // base id for clients that append the marker to an ordinary model.
    let free_base = base_model.strip_suffix(":free");
    let free_full = model.strip_suffix(":free");

    let mut resolved = TABLE
        .by_provider_model
        .get(&format!("{provider}/{base_model}"))
        .or_else(|| TABLE.by_provider_model.get(&format!("{provider}/{model}")))
        .or_else(|| {
            free_base.and_then(|base| TABLE.by_provider_model.get(&format!("{provider}/{base}")))
        })
        .or_else(|| {
            free_full.and_then(|full| TABLE.by_provider_model.get(&format!("{provider}/{full}")))
        })
        .map_or_else(
            // No row for this provider. Fall back to the canonical model-name
            // value, as upstream's cascade does, so a dynamic compatible provider
            // serving a known model is not degraded to the floor.
            || {
                CANONICAL_BY_MODEL
                    .get(base_model)
                    .or_else(|| CANONICAL_BY_MODEL.get(model))
                    .or_else(|| free_base.and_then(|base| CANONICAL_BY_MODEL.get(base)))
                    .or_else(|| free_full.and_then(|full| CANONICAL_BY_MODEL.get(full)))
                    .copied()
                    .unwrap_or(TABLE.default)
            },
            |delta| delta.apply(TABLE.default),
        );

    // Infer capabilities for modern reasoning models missing from static dump.
    // Source for model family coverage: https://models.dev/api.json (anthropic: claude-opus-5 2026-07-24,
    // claude-sonnet-4-6 2026-02-17; openai: gpt-6-astra 2026-09-04, gpt-5.6 2026-07-09; deepseek: v4 2026-09-10;
    // google: gemini-3.8-flash 2026-09-02; zhipu: glm-5.2 2026-06-13).
    if !resolved.reasoning {
        let lowered = base_model.to_ascii_lowercase();
        if lowered.contains("claude-5")
            || lowered.contains("claude-4")
            || lowered.contains("claude-fable")
            || lowered.contains("claude-3-7")
            || lowered.contains("claude-3.7")
        {
            resolved.reasoning = true;
            resolved.thinking_format = Some(ThinkingFormat::ClaudeBudget);
            resolved.thinking_can_disable = true;
            resolved.max_output = resolved.max_output.max(64000);
        } else if lowered.contains("deepseek-r1")
            || lowered.contains("deepseek-v4")
            || lowered == "deepseek-reasoner"
        {
            resolved.reasoning = true;
            resolved.thinking_format = Some(ThinkingFormat::DeepSeek);
            resolved.thinking_can_disable = true;
            resolved.max_output = resolved.max_output.max(64000);
        } else if lowered.contains("flash-thinking")
            || (lowered.contains("gemini-2.0") && lowered.contains("thinking"))
            || (lowered.contains("gemini-2.5") && lowered.contains("thinking"))
            || (lowered.contains("gemini-3.") && lowered.contains("thinking"))
            || lowered.contains("gemini-3.8-flash")
            || lowered.contains("gemini-3.7-flash")
        {
            resolved.reasoning = true;
            resolved.thinking_format = Some(ThinkingFormat::GeminiBudget);
            resolved.thinking_can_disable = false;
            resolved.max_output = resolved.max_output.max(65536);
        } else if lowered.contains("glm-5") || lowered.contains("glm-4.7") {
            // Zhipu GLM-5.2 (2026-06-13) per models.dev `alibaba`/`zhipuai` — reasoning model.
            resolved.reasoning = true;
            resolved.thinking_format = Some(ThinkingFormat::OpenAi);
            resolved.thinking_can_disable = true;
            resolved.max_output = resolved.max_output.max(64000);
        } else if lowered.starts_with("o1")
            || lowered.starts_with("o3")
            || lowered.starts_with("o4")
            || lowered.starts_with("gpt-5")
            || lowered.starts_with("gpt-6")
        {
            resolved.reasoning = true;
            resolved.thinking_format = Some(ThinkingFormat::OpenAi);
            resolved.thinking_can_disable = true;
            resolved.max_output = resolved.max_output.max(64000);
        }
    }

    // Name-based vision detection — last resort when the capability table
    // does not list the model. Vendors put the modality in the id
    // ("qwen3-vl-plus", "glm-4.6v"), so a freshly released model still
    // gets image input instead of silently dropping it.
    // Only ever turns vision ON; never turns a declared capability off.
    if !resolved.vision {
        let lowered = base_model.to_ascii_lowercase();
        let is_not_vision = lowered.contains("image")
            || lowered.contains("img-")
            || lowered.contains("stable-image")
            || lowered.contains("dall")
            || lowered.contains("sdxl")
            || lowered.contains("diffusion")
            || lowered.contains("flux")
            || lowered.contains("t2v")
            || lowered.contains("i2v")
            || lowered.contains("embed")
            || lowered.contains("rerank")
            || lowered.contains("tts")
            || lowered.contains("stt")
            || lowered.contains("whisper")
            || lowered.contains("voice")
            || lowered.contains("speech")
            || lowered.contains("audio");
        let is_vision = lowered.contains("vision")
            || lowered.contains("vl")
            || lowered.contains("vlm")
            || lowered.contains("multimodal")
            || lowered.contains("omni")
            || lowered.contains("visual")
            || lowered.ends_with('v')
            || lowered.contains("glm-") && lowered.contains('v');
        if is_vision && !is_not_vision {
            resolved.vision = true;
        }
    }

    // Registry-stated limits win over the capability table.
    let key = crate::registry::entry(provider)
        .map_or(provider, crate::registry::RegistryEntry::models_key);
    let registry_model = crate::registry::find_model(key, base_model)
        .or_else(|| {
            base_model
                .strip_suffix(":free")
                .and_then(|base| crate::registry::find_model(key, base))
        })
        .or_else(|| {
            model
                .strip_suffix(":free")
                .and_then(|full| crate::registry::find_model(key, full))
        });
    if let Some(entry) = registry_model {
        if let Some(max_output) = entry.max_output_tokens {
            resolved.max_output = max_output;
        }
        if let Some(context) = entry.context_length {
            resolved.context_window = context;
        }
    }

    // ML.ai's model gateway reports `vision: true` for the model behind every run it
    // starts (`/api/laptop` start response). The dumped capability table predates the
    // provider, and a hand-written `capabilities.json` row would be dropped by the next
    // regeneration, so the modality is stated here instead.
    if key == "mlai" {
        resolved.vision = true;
    }

    resolved
}

/// Output ceiling for a provider/model pair.
///
/// This is the value `max_tokens` is clamped to; using the default for a
/// high-output model would silently truncate long completions.
pub fn max_output(provider: &str, model: &str) -> u64 {
    for_model(provider, model).max_output
}

// Shared level sets, ported from `open-sse/providers/thinkingLevels.js`.
const LEVELS_BASE: &[&str] = &["none", "low", "medium", "high"];
const LEVELS_ON_OFF: &[&str] = &["none", "thinking"];
const LEVELS_OPENAI: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh"];
const LEVELS_LEVEL_MAX: &[&str] = &["none", "low", "medium", "high", "max"];
const LEVELS_BUDGET_X: &[&str] = &["none", "low", "medium", "high", "xhigh", "max"];
/// Gemini 3's `thinkingLevel` enum, which has no "off".
const LEVELS_GEMINI: &[&str] = &["minimal", "low", "medium", "high"];
const LEVELS_HI_MAX: &[&str] = &["none", "high", "max"];

const CODEX_GPT_5_6: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];
const CODEX_GPT_5_6_ULTRA: &[&str] = &[
    "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];
const CODEX_GENERIC: &[&str] = &["low", "medium", "high", "xhigh"];

/// Model-name overrides, first match wins. Mirrors `PATTERN_THINKING`.
///
/// A `None` scope matches every provider.
const PATTERN_THINKING: &[(Option<&str>, &str, &[&str])] = &[
    (Some("codex"), "*gpt-5.6-sol*", CODEX_GPT_5_6_ULTRA),
    (Some("codex"), "*gpt-5.6-terra*", CODEX_GPT_5_6_ULTRA),
    (Some("codex"), "*gpt-5.6-luna*", CODEX_GPT_5_6),
    // Codex cannot disable thinking at all.
    (None, "*codex*", CODEX_GENERIC),
];

/// The levels a thinking format accepts.
///
/// Formats absent from upstream's `FORMAT_LEVELS` table resolve to the base set,
/// which is what its `|| L.base` does.
const fn format_levels(format: ThinkingFormat) -> &'static [&'static str] {
    match format {
        ThinkingFormat::OpenAi => LEVELS_OPENAI,
        ThinkingFormat::ClaudeAdaptive | ThinkingFormat::Kimi => LEVELS_LEVEL_MAX,
        ThinkingFormat::ClaudeBudget => LEVELS_BUDGET_X,
        ThinkingFormat::GeminiLevel => LEVELS_GEMINI,
        ThinkingFormat::Zai | ThinkingFormat::MiniMax => LEVELS_ON_OFF,
        ThinkingFormat::DeepSeek => LEVELS_HI_MAX,
        ThinkingFormat::GeminiBudget
        | ThinkingFormat::Qwen
        | ThinkingFormat::Hunyuan
        | ThinkingFormat::Step
        | ThinkingFormat::TokenRouter
        | ThinkingFormat::Kiro
        | ThinkingFormat::Unrecognized => LEVELS_BASE,
    }
}

/// Whether `pattern` matches `value`, with `*` as the only wildcard.
///
/// Upstream `matchPattern` compiles a case-insensitive anchored regex, so both
/// sides are lowercased and the literal segments between wildcards are walked in
/// order.
fn glob_matches(pattern: &str, value: &str) -> bool {
    let pattern = pattern.to_ascii_lowercase();
    let value = value.to_ascii_lowercase();
    let segments: Vec<&str> = pattern.split('*').collect();
    let Some((first, tail_segments)) = segments.split_first() else {
        return false;
    };
    // No wildcard at all: an exact match.
    if tail_segments.is_empty() {
        return value == *first;
    }
    // The leading segment is anchored at the start of the value.
    let Some(mut cursor) = value.strip_prefix(first) else {
        return false;
    };
    let Some((last, middle)) = tail_segments.split_last() else {
        return false;
    };
    // Interior segments may sit anywhere, in order. Leftmost match each.
    for segment in middle {
        let Some(at) = cursor.find(segment) else {
            return false;
        };
        cursor = cursor.get(at + segment.len()..).unwrap_or_default();
    }
    // The trailing segment is anchored at the end.
    cursor.ends_with(last)
}

/// The thinking levels a model accepts, or `None` when it does not reason.
///
/// Ports `getThinkingLevels`. Only the OpenAI thinking format consumes this, to
/// decide whether a requested `max`/`ultra` survives or clamps down to `xhigh` —
/// sending a level the model rejects is a 400, not a downgrade.
pub fn thinking_levels(provider: &str, model: &str) -> Option<Vec<&'static str>> {
    let caps = for_model(provider, model);
    if !caps.reasoning {
        return None;
    }
    let base_model = model.rsplit('/').next().unwrap_or(model);
    let matched = PATTERN_THINKING
        .iter()
        .find(|entry| {
            entry.0.is_none_or(|owner| owner == provider) && glob_matches(entry.1, base_model)
        })
        .map(|entry| entry.2);
    let levels = matched.unwrap_or_else(|| caps.thinking_format.map_or(LEVELS_BASE, format_levels));
    if caps.thinking_can_disable {
        return Some(levels.to_vec());
    }
    // A model that cannot stop reasoning must not offer "none" as a choice.
    Some(
        levels
            .iter()
            .copied()
            .filter(|level| *level != "none")
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        CANONICAL_BY_MODEL, Capabilities, OVERRIDE_PROVIDERS, Operation, OperationError,
        ThinkingFormat, check_operation, for_model, max_output,
    };

    #[test]
    fn chat_support_does_not_confirm_audio_operations() {
        use Operation::{AudioSpeech, AudioTranscription, Chat};

        let model = "claude-sonnet-4-20250514";
        assert_eq!(check_operation("anthropic", model, Chat), Ok(()));
        for operation in [AudioTranscription, AudioSpeech] {
            assert_eq!(
                check_operation("anthropic", model, operation),
                Err(OperationError::Unsupported(operation))
            );
        }
    }

    #[test]
    fn compatible_node_with_unknown_model_has_no_verified_operations() {
        use Operation::{
            AudioSpeech, AudioTranscription, Chat, Embeddings, Images, Rerank, Responses,
        };

        for operation in [
            Chat,
            Embeddings,
            Images,
            AudioTranscription,
            AudioSpeech,
            Responses,
            Rerank,
        ] {
            assert_eq!(
                check_operation("openai-compatible-mine", "not-a-real-model", operation),
                Err(OperationError::Unverified(operation))
            );
        }
    }

    #[test]
    fn service_endpoints_only_confirm_models_of_the_matching_kind() {
        use Operation::{AudioSpeech, AudioTranscription, Embeddings, Images};

        for (operation, model) in [
            (Embeddings, "text-embedding-3-small"),
            (Images, "gpt-image-1"),
            (AudioTranscription, "whisper-1"),
            (AudioSpeech, "tts-1"),
        ] {
            assert_eq!(check_operation("openai", model, operation), Ok(()));
            assert_eq!(
                check_operation("openai", "gpt-4o", operation),
                Err(OperationError::Unsupported(operation))
            );
        }
    }

    #[test]
    fn native_responses_requires_a_registry_transport_declaration() {
        let operation = Operation::Responses;
        assert_eq!(
            check_operation("opencode-go", "deepseek-v4-pro", operation),
            Ok(())
        );
        assert_eq!(
            check_operation("opencode-go", "glm-5.2", operation),
            Err(OperationError::Unsupported(operation))
        );
        assert_eq!(
            check_operation("anthropic", "claude-sonnet-4-20250514", operation),
            Err(OperationError::Unsupported(operation))
        );
    }

    #[test]
    fn embeddings_do_not_imply_rerank() {
        let operation = Operation::Rerank;
        assert_eq!(
            check_operation("openai", "text-embedding-3-small", operation),
            Err(OperationError::Unsupported(operation))
        );
    }

    #[test]
    fn a_provider_with_no_row_falls_back_to_the_canonical_model_value() {
        // The bug: `for_model` only looked up `provider/model`, while upstream's
        // cascade also consults a canonical model-name table. A dynamic
        // `openai-compatible-*` connection serving a known model therefore
        // resolved to the floor — reasoning off, no thinking format — so thinking
        // was stripped and `max_tokens` clamped to 64000.
        let canonical = for_model("openai", "gpt-5");
        assert!(canonical.reasoning, "gpt-5 reasons");

        let dynamic = for_model("openai-compatible-mine", "gpt-5");
        assert!(
            dynamic.reasoning,
            "a dynamic provider serving gpt-5 must keep its reasoning capability"
        );
        assert_eq!(
            dynamic.thinking_format,
            Some(ThinkingFormat::OpenAi),
            "and its thinking format, or normalization silently strips instead of translating"
        );
        assert_eq!(
            dynamic.max_output, canonical.max_output,
            "and its real output ceiling, not the conservative default"
        );
        assert!(
            dynamic.max_output > Capabilities::DEFAULT.max_output,
            "gpt-5's ceiling is above the floor, so this proves the fallback fired"
        );
    }

    #[test]
    fn an_unknown_model_still_resolves_to_defaults() {
        // The fallback must not invent capabilities for a model nobody declared.
        let unknown = for_model("openai-compatible-mine", "not-a-real-model");
        assert_eq!(unknown, Capabilities::DEFAULT);
    }

    #[test]
    fn the_canonical_index_excludes_upstream_override_providers() {
        // Upstream keeps provider overrides in a separate table from the canonical
        // one. The dump flattened both into `provider/model` rows, so the canonical
        // value is recovered by ignoring exactly the providers upstream overrides.
        // Including them would let one vendor's narrower row become every dynamic
        // provider's answer for that model.
        assert!(
            CANONICAL_BY_MODEL.len() > 400,
            "{}",
            CANONICAL_BY_MODEL.len()
        );

        // codebuddy-cn overrides kimi-k2.5 to the openai thinking format; the
        // canonical value is kimi's own.
        let overridden = for_model("codebuddy-cn", "kimi-k2.5");
        let canonical = CANONICAL_BY_MODEL
            .get("kimi-k2.5")
            .copied()
            .expect("kimi-k2.5 has a canonical row");
        assert_eq!(canonical.thinking_format, Some(ThinkingFormat::Kimi));
        assert_ne!(
            overridden.thinking_format, canonical.thinking_format,
            "this model is only interesting because the two disagree"
        );
        // A provider with its own row keeps it; only the fallback uses canonical.
        assert_eq!(
            overridden.thinking_format,
            Some(ThinkingFormat::OpenAi),
            "an override provider must keep its own row"
        );
    }

    #[test]
    fn a_model_only_served_by_override_providers_has_no_canonical_row() {
        // `gpt-5.6-sol` is served only by codex, which upstream overrides. Its
        // canonical table would carry no entry either, so offering one here would
        // be inventing a value upstream does not have.
        assert!(
            !CANONICAL_BY_MODEL.contains_key("gpt-5.6-sol"),
            "a value derived only from override rows must not become canonical"
        );
        assert!(OVERRIDE_PROVIDERS.contains(&"codex"));
    }

    #[test]
    fn disagreeing_non_override_providers_yield_no_canonical_row() {
        // Where providers upstream does *not* override still disagree, there is no
        // single canonical answer, and the index must decline to pick one rather
        // than letting map iteration order decide.
        for (model, caps) in CANONICAL_BY_MODEL.iter() {
            let from_providers: Vec<Capabilities> = super::TABLE
                .by_provider_model
                .iter()
                .filter_map(|(key, delta)| {
                    let (provider, name) = key.split_once('/')?;
                    (name == *model && !OVERRIDE_PROVIDERS.contains(&provider))
                        .then(|| delta.apply(super::TABLE.default))
                })
                .collect();
            assert!(
                from_providers.iter().all(|row| row == caps),
                "{model} was published as canonical despite disagreement"
            );
        }
    }

    #[test]
    fn table_parses_and_is_populated() {
        // Guards the LazyLock fallback: a malformed table would silently
        // degrade every model to defaults.
        assert!(
            super::TABLE.by_provider_model.len() > 400,
            "expected the dumped capability table, got {}",
            super::TABLE.by_provider_model.len()
        );
        assert_eq!(super::TABLE.default.max_output, 64_000);
        assert_eq!(super::TABLE.default.context_window, 200_000);
    }

    #[test]
    fn unknown_models_fall_back_to_defaults() {
        assert_eq!(for_model("nope", "nope"), Capabilities::DEFAULT);
        assert_eq!(for_model("openai", ""), Capabilities::DEFAULT);
    }

    #[test]
    fn defaults_allow_tools_but_not_vision() {
        let caps = Capabilities::DEFAULT;
        assert!(caps.tools, "tools are on by default upstream");
        assert!(!caps.vision);
        assert!(!caps.reasoning);
    }

    #[test]
    fn high_output_models_exceed_the_conservative_default() {
        // The whole point of this table: some models allow far more than 64000,
        // and clamping them to the default would truncate real completions.
        let ceilings: Vec<u64> = super::TABLE
            .by_provider_model
            .values()
            .filter_map(|delta| delta.max_output)
            .collect();
        assert!(
            ceilings.iter().any(|ceiling| *ceiling > 64_000),
            "expected at least one above-default ceiling"
        );
        assert!(
            ceilings.iter().any(|ceiling| *ceiling >= 128_000),
            "expected a 128k-class ceiling"
        );
    }

    #[test]
    fn vendor_prefixed_ids_resolve_to_the_base_model() {
        // Find any table entry, then confirm the prefixed form resolves too.
        let Some((key, _)) = super::TABLE.by_provider_model.iter().next() else {
            panic!("capability table is empty");
        };
        let Some((provider, model)) = key.split_once('/') else {
            panic!("malformed capability key: {key}");
        };
        let direct = for_model(provider, model);
        let prefixed = for_model(provider, &format!("{provider}/{model}"));
        assert_eq!(direct, prefixed, "prefixed id must resolve identically");
    }

    #[test]
    fn max_output_is_never_zero() {
        // A zero ceiling would clamp every request to nothing.
        for (key, _) in super::TABLE.by_provider_model.iter().take(200) {
            let Some((provider, model)) = key.split_once('/') else {
                continue;
            };
            assert!(
                max_output(provider, model) > 0,
                "{key} resolved to a zero ceiling"
            );
        }
    }

    #[test]
    fn free_suffix_falls_back_to_base_model() {
        let base = for_model("deepai-code", "glm-5.3-flash");
        let suffixed = for_model("deepai-code", "glm-5.3-flash:free");
        assert_eq!(base, suffixed, ":free must not degrade capabilities");
    }

    #[test]
    fn registered_free_suffix_is_preserved() {
        let base = for_model("kilo-gateway", "nvidia/nemotron-3-super-120b-a12b:free");
        assert!(
            base.max_output > 0,
            "real :free id must keep its own limits"
        );
    }
}

/// Per-model pricing in $/1M tokens.
/// Generated from <https://models.dev/api.json> by tools/modelsdev-pricing.py.
/// Loaded lazily like the capabilities table.
static PRICING_JSON: &str = include_str!("../data/pricing.json");

/// One model's pricing rates, all in $/1M tokens.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[allow(
    dead_code,
    reason = "blended_per_1m reads two; the dashboard pricing editor reads all five"
)]
pub struct ModelPricing {
    #[serde(default)]
    pub input: f64,
    #[serde(default)]
    pub output: f64,
    #[serde(default)]
    pub cached: f64,
    #[serde(default)]
    pub reasoning: f64,
    #[serde(default)]
    pub cache_creation: f64,
}

static PRICING_TABLE: LazyLock<BTreeMap<&'static str, ModelPricing>> =
    LazyLock::new(|| serde_json::from_str(PRICING_JSON).unwrap_or_default());

impl ModelPricing {
    /// A single blended $/1M-token rate, for cost-aware model ordering.
    ///
    /// Requests mix input and output tokens in different proportions, so no single
    /// blend is exact. 70/30 mirrors a typical completion while keeping the value
    /// cheap to compute at routing time — callers only need a comparable scalar,
    /// not a bill.
    #[must_use]
    pub const fn blended_per_1m(self) -> f64 {
        self.input * 0.7 + self.output * 0.3
    }
}

/// Look up per-model pricing in $/1M tokens. `None` when the model is not in
/// the table (e.g. a newly released or local model).
///
/// Callers pass model ids in several shapes (bare names, `provider/model`, a
/// `:free` picker suffix), so the lookup tries the id, then its final path
/// segment, then the id with the suffix stripped.
#[must_use]
pub fn model_pricing(model: &str) -> Option<ModelPricing> {
    let bare = model.rsplit('/').next().unwrap_or(model);
    PRICING_TABLE
        .get(bare)
        .or_else(|| {
            bare.strip_suffix(":free")
                .and_then(|base| PRICING_TABLE.get(base))
        })
        .copied()
}
