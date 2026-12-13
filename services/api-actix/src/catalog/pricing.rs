use std::collections::BTreeMap;

use actix_web::{HttpResponse, http::StatusCode, web};
use reqwest::Method;
use serde::Serialize;

use crate::{StateClient, responses};

mod state;

use state::relay_pricing;

#[derive(Debug, Serialize)]
struct TagsResponse {
    models: [OllamaModel; 2],
}

#[derive(Debug, Serialize)]
struct OllamaModel {
    name: &'static str,
    modified_at: &'static str,
    size: u64,
    digest: &'static str,
    details: OllamaDetails,
}

#[derive(Debug, Serialize)]
struct OllamaDetails {
    format: &'static str,
    family: &'static str,
    parameter_size: &'static str,
    quantization_level: &'static str,
}

pub(super) fn configure(config: &mut web::ServiceConfig) {
    config
        .service(
            web::resource("/api/pricing")
                .route(web::get().to(pricing))
                .route(web::patch().to(update_pricing))
                .route(web::delete().to(reset_pricing))
                .route(web::method(actix_web::http::Method::OPTIONS).to(options)),
        )
        .service(web::resource("/api/tags").route(web::get().to(tags)));
}

async fn pricing(state: web::Data<StateClient>) -> HttpResponse {
    relay_pricing(&state, Method::GET, &[], None).await
}

async fn update_pricing(state: web::Data<StateClient>, body: web::Bytes) -> HttpResponse {
    relay_pricing(&state, Method::PATCH, &[], Some(body)).await
}

async fn reset_pricing(
    state: web::Data<StateClient>,
    query: web::Query<BTreeMap<String, String>>,
) -> HttpResponse {
    let params: Vec<_> = ["provider", "model"]
        .into_iter()
        .filter_map(|key| query.get(key).map(|value| (key, value.as_str())))
        .collect();
    relay_pricing(&state, Method::DELETE, &params, None).await
}

async fn options() -> HttpResponse {
    responses::empty(StatusCode::NO_CONTENT)
}

async fn tags() -> HttpResponse {
    responses::json(StatusCode::OK, &TAGS)
}

const TAGS: TagsResponse = TagsResponse {
    models: [
        OllamaModel {
            name: "llama3.2",
            modified_at: "2025-12-26T00:00:00Z",
            size: 2_000_000_000,
            digest: "abc123def456",
            details: OllamaDetails {
                format: "gguf",
                family: "llama",
                parameter_size: "3B",
                quantization_level: "Q4_K_M",
            },
        },
        OllamaModel {
            name: "qwen2.5",
            modified_at: "2025-12-26T00:00:00Z",
            size: 4_000_000_000,
            digest: "def456abc123",
            details: OllamaDetails {
                format: "gguf",
                family: "qwen",
                parameter_size: "7B",
                quantization_level: "Q4_K_M",
            },
        },
    ],
};
