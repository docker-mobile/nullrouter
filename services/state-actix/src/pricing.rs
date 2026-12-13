use std::collections::BTreeMap;

use actix_web::{HttpResponse, dev::PeerAddr, http::StatusCode, web};
use nullrouter_providers::{entry, model_pricing, resolve_provider_id};

use crate::{StateStore, StoreError, responses};

type PricingFields = BTreeMap<String, serde_json::Value>;
type PricingModels = BTreeMap<String, PricingFields>;
pub(crate) type PricingCatalog = BTreeMap<String, PricingModels>;

pub(crate) fn configure(config: &mut web::ServiceConfig) {
    config.service(
        web::resource("/internal/v1/pricing")
            .route(web::get().to(pricing))
            .route(web::patch().to(update_pricing))
            .route(web::delete().to(reset_pricing)),
    );
}

async fn pricing(store: web::Data<StateStore>, peer: Option<PeerAddr>) -> HttpResponse {
    if !is_loopback(peer) {
        return forbidden();
    }
    let defaults = default_pricing();
    catalog_response(
        store.with_snapshot(|snapshot| merged_pricing(defaults, &snapshot.pricing_overrides)),
        "Failed to fetch pricing",
    )
}

async fn update_pricing(
    store: web::Data<StateStore>,
    peer: Option<PeerAddr>,
    payload: web::Bytes,
) -> HttpResponse {
    if !is_loopback(peer) {
        return forbidden();
    }
    let Ok(value) = serde_json::from_slice(&payload) else {
        return responses::json(
            StatusCode::BAD_REQUEST,
            &responses::error("Invalid JSON body"),
        );
    };
    let update = match parse_pricing_update(value) {
        Ok(update) => update,
        Err(error) => {
            return responses::json(
                StatusCode::BAD_REQUEST,
                &serde_json::json!({"error": error}),
            );
        }
    };
    catalog_response(
        store
            .write_snapshot(|snapshot| merge_user_pricing(&mut snapshot.pricing_overrides, update)),
        "Failed to update pricing",
    )
}

async fn reset_pricing(
    store: web::Data<StateStore>,
    peer: Option<PeerAddr>,
    query: web::Query<BTreeMap<String, String>>,
) -> HttpResponse {
    if !is_loopback(peer) {
        return forbidden();
    }
    let param = |key: &str| {
        query
            .get(key)
            .map(String::as_str)
            .filter(|value| !value.is_empty())
    };
    let defaults = default_pricing();
    catalog_response(
        store.write_snapshot(|snapshot| {
            reset_user_pricing(
                &mut snapshot.pricing_overrides,
                param("provider"),
                param("model"),
            );
            merged_pricing(defaults, &snapshot.pricing_overrides)
        }),
        "Failed to reset pricing",
    )
}

fn catalog_response(
    result: Result<PricingCatalog, StoreError>,
    error: &'static str,
) -> HttpResponse {
    result.map_or_else(
        |_| responses::json(StatusCode::INTERNAL_SERVER_ERROR, &responses::error(error)),
        |catalog| responses::json(StatusCode::OK, &catalog),
    )
}

fn is_loopback(peer: Option<PeerAddr>) -> bool {
    peer.is_some_and(|PeerAddr(addr)| addr.ip().is_loopback())
}

fn forbidden() -> HttpResponse {
    responses::json(
        StatusCode::FORBIDDEN,
        &responses::error("Internal route requires loopback peer"),
    )
}

pub(crate) fn blended_rate(overrides: &PricingCatalog, provider: &str, model: &str) -> Option<f64> {
    let fallback = model_pricing(model);
    if overrides.is_empty() {
        return fallback.map(nullrouter_providers::capabilities::ModelPricing::blended_per_1m);
    }
    let id = resolve_provider_id(provider);
    let models_key = entry(id).map_or(id, |provider| provider.models_key());
    // Do not strip arbitrary upstream namespaces (e.g. openrouter's `org/model`).
    let bare = model
        .split_once('/')
        .filter(|(prefix, _)| resolve_provider_id(prefix) == id)
        .map_or(model, |(_, name)| name);
    let fields = [models_key, id, provider].into_iter().find_map(|key| {
        let models = overrides.get(key)?;
        models.get(model).or_else(|| models.get(bare))
    });
    let field = |key| {
        fields
            .and_then(|fields| fields.get(key))
            .and_then(serde_json::Value::as_f64)
    };
    let input = field("input").or_else(|| fallback.map(|rate| rate.input))?;
    let output = field("output").or_else(|| fallback.map(|rate| rate.output))?;
    Some(
        nullrouter_providers::capabilities::ModelPricing {
            input,
            output,
            ..Default::default()
        }
        .blended_per_1m(),
    )
}

fn parse_pricing_update(value: serde_json::Value) -> Result<PricingCatalog, String> {
    let serde_json::Value::Object(providers) = value else {
        return Err("Invalid pricing data format".to_owned());
    };
    let mut catalog = PricingCatalog::new();

    for (provider, models_value) in providers {
        let serde_json::Value::Object(models) = models_value else {
            return Err(format!("Invalid pricing for provider: {provider}"));
        };
        let mut parsed_models = PricingModels::new();
        for (model, pricing_value) in models {
            let serde_json::Value::Object(fields) = pricing_value else {
                return Err(format!("Invalid pricing for model: {provider}/{model}"));
            };
            parsed_models.insert(
                model.clone(),
                parse_pricing_fields(&provider, &model, fields)?,
            );
        }
        catalog.insert(provider, parsed_models);
    }

    Ok(catalog)
}

fn parse_pricing_fields(
    provider: &str,
    model: &str,
    fields: serde_json::Map<String, serde_json::Value>,
) -> Result<PricingFields, String> {
    let mut parsed_fields = PricingFields::new();
    for (key, value) in fields {
        if !VALID_PRICING_FIELDS.contains(&key.as_str()) {
            return Err(format!(
                "Invalid pricing field: {key} for {provider}/{model}"
            ));
        }
        if !is_non_negative_number(&value) {
            return Err(format!(
                "Invalid pricing value for {key} in {provider}/{model}: must be non-negative number"
            ));
        }
        parsed_fields.insert(key, value);
    }
    Ok(parsed_fields)
}

fn is_non_negative_number(value: &serde_json::Value) -> bool {
    value
        .as_f64()
        .is_some_and(|number| number.is_finite() && number >= 0.0)
}

fn merge_user_pricing(user_pricing: &mut PricingCatalog, update: PricingCatalog) -> PricingCatalog {
    for (provider, models) in update {
        let provider_entry = user_pricing.entry(provider).or_default();
        for (model, fields) in models {
            provider_entry.insert(model, fields);
        }
    }
    user_pricing.clone()
}

fn reset_user_pricing(
    user_pricing: &mut PricingCatalog,
    provider: Option<&str>,
    model: Option<&str>,
) {
    let Some(provider) = provider else {
        user_pricing.clear();
        return;
    };
    let Some(model) = model else {
        user_pricing.remove(provider);
        return;
    };
    let should_remove_provider = user_pricing.get_mut(provider).is_some_and(|models| {
        models.remove(model);
        models.is_empty()
    });
    if should_remove_provider {
        user_pricing.remove(provider);
    }
}

fn merged_pricing(mut merged: PricingCatalog, user_pricing: &PricingCatalog) -> PricingCatalog {
    for (provider, models) in user_pricing {
        let provider_entry = merged.entry(provider.clone()).or_default();
        for (model, fields) in models {
            match provider_entry.get_mut(model) {
                Some(existing_fields) => {
                    for (key, value) in fields {
                        existing_fields.insert(key.clone(), value.clone());
                    }
                }
                None => {
                    provider_entry.insert(model.clone(), fields.clone());
                }
            }
        }
    }
    merged
}

fn default_pricing() -> PricingCatalog {
    // The generated fallback rates, grouped by the provider's public models key.
    let mut providers = PricingCatalog::new();
    for entry in nullrouter_providers::entries() {
        let mut models = PricingModels::new();
        for model in &entry.models {
            if let Some(pricing) = nullrouter_providers::model_pricing(&model.id) {
                models.insert(
                    model.id.clone(),
                    pricing_fields(&[
                        ("input", pricing.input),
                        ("output", pricing.output),
                        ("cached", pricing.cached),
                        ("reasoning", pricing.reasoning),
                        ("cache_creation", pricing.cache_creation),
                    ]),
                );
            }
        }
        if !models.is_empty() {
            providers.insert(entry.models_key().to_owned(), models);
        }
    }
    providers
}

fn pricing_fields(fields: &[(&str, f64)]) -> PricingFields {
    fields
        .iter()
        .map(|(key, value)| ((*key).to_owned(), serde_json::json!(value)))
        .collect()
}

const VALID_PRICING_FIELDS: &[&str] = &["input", "output", "cached", "reasoning", "cache_creation"];

#[cfg(test)]
mod tests {
    use actix_web::{App, test as http_test};
    use serde_json::json;

    use super::*;
    use crate::{store::now_millis, usage::UsageInput};

    #[actix_rt::test]
    async fn saved_override_prices_recorded_charge_and_quota_after_restart() {
        let _key = crate::at_rest::KeyGuard::set(None);
        let dir = tempfile::tempdir().expect("temporary state directory");
        let path = dir.path().join("state.json");
        {
            let store = StateStore::file(&path).expect("open state");
            let app = http_test::init_service(
                App::new()
                    .app_data(web::Data::new(store))
                    .configure(super::configure),
            )
            .await;
            let save = http_test::TestRequest::patch()
                .peer_addr(([127, 0, 0, 1], 0).into())
                .uri("/internal/v1/pricing")
                .set_json(json!({"openai": {"gpt-5": {"input": 20, "output": 40}}}))
                .to_request();
            assert_eq!(
                http_test::call_service(&app, save).await.status(),
                StatusCode::OK
            );
        }

        let store = StateStore::file(&path).expect("reload saved state");
        let record = store
            .record_usage(UsageInput {
                provider: "openai".to_owned(),
                model: "gpt-5".to_owned(),
                api_key_id: Some("key_1".to_owned()),
                prompt_tokens: 600_000,
                completion_tokens: 400_000,
                ..UsageInput::default()
            })
            .expect("record usage");
        let charge = record.cost_usd.expect("known charge");
        assert!((charge - 26.0).abs() < 1e-9, "recorded {charge} USD");
        let budget = store
            .with_snapshot(|snapshot| {
                snapshot
                    .usage
                    .window_usage("key_1", record.timestamp)
                    .month_usd
            })
            .expect("read spend window");
        assert!(
            (budget - charge).abs() < 1e-9,
            "budget consumed {budget} USD"
        );
    }

    #[test]
    fn unpriced_model_records_unknown_charge() {
        let store = StateStore::memory();
        let record = store
            .record_usage(UsageInput {
                provider: "local".to_owned(),
                model: "unpriced-test-model".to_owned(),
                api_key_id: Some("key_1".to_owned()),
                prompt_tokens: 10,
                ..UsageInput::default()
            })
            .expect("record usage");
        let stored = store.usage_records(0, 1).expect("read recorded usage");
        assert_eq!(record.cost_usd, None);
        let stored = stored.first().expect("saved record");
        assert!(
            serde_json::to_value(stored)
                .expect("serialized usage")
                .get("costUsd")
                .is_none()
        );
        let budget = store
            .with_snapshot(|snapshot| snapshot.usage.window_usage("key_1", now_millis()).month_usd)
            .expect("read spend window");
        assert!(
            budget.abs() < f64::EPSILON,
            "unknown price must not accrue spend"
        );
    }
}
