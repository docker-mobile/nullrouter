use nullrouter_providers::models_for_provider;
use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize)]
pub(crate) struct Health {
    ok: bool,
    service: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ModelInfo {
    id: String,
    name: String,
    kind: &'static str,
    owned_by: String,
    endpoint: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct GeminiModelList {
    models: Vec<GeminiModel>,
}

#[derive(Debug, Clone, Serialize)]
struct GeminiModel {
    name: String,
    #[serde(rename = "displayName")]
    display_name: String,
    /// The registry's own description, when it states one; omitted otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(rename = "supportedGenerationMethods")]
    supported_generation_methods: Vec<&'static str>,
    /// Context window, when the registry states it per model; omitted otherwise.
    #[serde(rename = "inputTokenLimit", skip_serializing_if = "Option::is_none")]
    input_token_limit: Option<u64>,
    /// Output ceiling, when the registry states it per model; omitted otherwise.
    #[serde(rename = "outputTokenLimit", skip_serializing_if = "Option::is_none")]
    output_token_limit: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct VoiceList {
    object: &'static str,
    data: Vec<Voice>,
}

#[derive(Debug, Clone, Serialize)]
struct Voice {}

#[derive(Debug, Clone, Copy, Serialize)]
pub(crate) struct CountTokensResponse {
    input_tokens: usize,
}

pub(crate) const fn health(service: &'static str) -> Health {
    Health { ok: true, service }
}

pub(crate) fn model_info(id: &str, requested_kind: Option<&str>) -> Option<ModelInfo> {
    let (owner, model_name) = id.split_once('/')?;
    let kind = requested_kind
        .and_then(normalize_kind)
        .unwrap_or_else(|| infer_kind(model_name));

    Some(ModelInfo {
        id: id.to_owned(),
        name: model_name.to_owned(),
        kind,
        owned_by: owner.to_owned(),
        endpoint: endpoint_for_kind(kind),
    })
}

/// The Gemini-native model list, derived from the generated registry.
///
/// The registry is the reference data (`tools/extract-models-fetcher.py` output),
/// so the list carries real model ids rather than a hand-populated table. Only
/// generation models are listed: the `/v1beta` surface serves `generateContent`
/// translation, so an embedding row would advertise methods the runtime does not
/// answer. Token limits are omitted when the registry does not state them — an
/// invented 128k/8k pair would read as a promise the runtime does not keep.
pub(crate) fn gemini_models() -> GeminiModelList {
    GeminiModelList {
        models: models_for_provider("gemini")
            .iter()
            .filter(|model| model.kind_or_default() == "llm")
            .map(|model| GeminiModel {
                name: format!("models/{}", model.id),
                display_name: if model.name.is_empty() {
                    model.id.clone()
                } else {
                    model.name.clone()
                },
                description: model.description.clone(),
                supported_generation_methods: vec!["generateContent", "streamGenerateContent"],
                input_token_limit: model.context_length,
                output_token_limit: model.max_output_tokens,
            })
            .collect(),
    }
}

pub(crate) const fn voices() -> VoiceList {
    VoiceList {
        object: "list",
        data: Vec::new(),
    }
}

pub(crate) const fn count_tokens(input_tokens: usize) -> CountTokensResponse {
    CountTokensResponse { input_tokens }
}

fn normalize_kind(kind: &str) -> Option<&'static str> {
    match kind {
        "llm" | "chat" | "imageToText" => Some("llm"),
        "image" => Some("image"),
        "tts" => Some("tts"),
        "stt" => Some("stt"),
        "embedding" => Some("embedding"),
        "webSearch" | "search" => Some("webSearch"),
        "webFetch" | "fetch" => Some("webFetch"),
        _ => None,
    }
}

fn infer_kind(model_name: &str) -> &'static str {
    if model_name.contains("dall-e") {
        "image"
    } else if model_name.contains("embedding") {
        "embedding"
    } else if model_name.contains("tts") {
        "tts"
    } else if model_name.contains("whisper") {
        "stt"
    } else if model_name == "search" {
        "webSearch"
    } else if model_name == "fetch" {
        "webFetch"
    } else {
        "llm"
    }
}

fn endpoint_for_kind(kind: &str) -> &'static str {
    match kind {
        "image" => "/v1/images/generations",
        "tts" => "/v1/audio/speech",
        "stt" => "/v1/audio/transcriptions",
        "embedding" => "/v1/embeddings",
        "webSearch" => "/v1/search",
        "webFetch" => "/v1/web/fetch",
        _ => "/v1/chat/completions",
    }
}
