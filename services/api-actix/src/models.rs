use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
struct DashboardModelEntry {
    provider: String,
    model: String,
    #[serde(rename = "fullModel")]
    full_model: String,
    alias: String,
    caps: ModelCapabilities,
}

#[derive(Debug, Clone, Copy, Serialize)]
struct ModelCapabilities {
    vision: bool,
    search: bool,
    reasoning: bool,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct DashboardModels {
    models: Vec<DashboardModelEntry>,
}

impl DashboardModels {
    /// Build from the runtime catalogue's `data` rows (the OpenAI-compatible
    /// `/v1/models` payload). Models come from connected providers and
    /// owner-added custom entries — never a hand-populated table.
    pub(super) fn from_live(data: &[serde_json::Value]) -> Self {
        let models = data
            .iter()
            .filter_map(|row| {
                let id = row.get("id")?.as_str()?;
                let (provider, model) = match id.split_once('/') {
                    Some((provider, model)) => (provider.to_owned(), model.to_owned()),
                    None => (String::new(), id.to_owned()),
                };
                let caps = nullrouter_providers::capabilities_for_model(&provider, &model);
                Some(DashboardModelEntry {
                    provider,
                    alias: model.clone(),
                    model,
                    full_model: id.to_owned(),
                    caps: ModelCapabilities {
                        vision: caps.vision,
                        search: caps.search,
                        reasoning: caps.reasoning,
                    },
                })
            })
            .collect();
        Self { models }
    }
}

pub(super) const fn unavailable() -> DashboardModels {
    DashboardModels { models: Vec::new() }
}
