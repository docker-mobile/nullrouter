use actix_web::{HttpResponse, http::StatusCode, web};
use nullrouter_contracts::{
    health_response, init_response, keys_response, provider_execution_error,
    providers_client_response, version_response,
};
use serde::Deserialize;

use crate::{AppConfig, errors::ApiError, models, responses};

pub(super) async fn health() -> HttpResponse {
    responses::json(StatusCode::OK, &health_response())
}

pub(super) async fn init() -> HttpResponse {
    responses::text(StatusCode::OK, init_response())
}

pub(super) async fn no_content() -> HttpResponse {
    responses::empty(StatusCode::NO_CONTENT)
}

pub(super) async fn not_found() -> HttpResponse {
    responses::json(StatusCode::NOT_FOUND, &responses::error("Route not found"))
}

pub(super) async fn version(config: web::Data<AppConfig>) -> HttpResponse {
    responses::json(StatusCode::OK, &version_response(config.version))
}

pub(super) async fn status(config: web::Data<AppConfig>) -> HttpResponse {
    responses::json(
        StatusCode::OK,
        &serde_json::json!({
            "ok": true,
            "service": "nullrouter-api",
            "version": config.version,
        }),
    )
}

pub(super) async fn api_models(
    runtime: web::Data<crate::state_client::RuntimeClient>,
) -> HttpResponse {
    // Models come from connected providers and owner-added custom entries, which
    // the runtime catalogue serves; this surface relays it so the dashboard and
    // the clients read the same live list.
    let Some((_, payload)) = runtime.openai_models().await else {
        return responses::json(
            StatusCode::SERVICE_UNAVAILABLE,
            &serde_json::json!({
                "ok": false,
                "error": "runtime_unavailable",
            }),
        );
    };
    let data = payload
        .get("data")
        .and_then(|value| value.as_array())
        .cloned()
        .unwrap_or_default();
    responses::json(StatusCode::OK, &models::DashboardModels::from_live(&data))
}

pub(super) async fn settings(state: web::Data<crate::state_client::StateClient>) -> HttpResponse {
    // The gateway routes `/api/settings` to state, which owns settings; this
    // direct-access surface relays state's projection so a caller reading here
    // gets what is persisted, not a compile-time stub.
    let Some((status, body)) = state.settings().await else {
        return responses::json(
            StatusCode::SERVICE_UNAVAILABLE,
            &serde_json::json!({
                "ok": false,
                "error": "state_unavailable",
                "message": "The state service is unreachable, so settings could not be read.",
            }),
        );
    };
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
    responses::json(status, &body)
}

pub(super) async fn keys() -> HttpResponse {
    responses::json(StatusCode::OK, &keys_response())
}

pub(super) async fn providers_client() -> HttpResponse {
    responses::json(StatusCode::OK, &providers_client_response())
}

#[derive(Debug, Deserialize)]
struct DashboardChatRequest {
    model: Option<String>,
    messages: Option<Vec<serde_json::Value>>,
    stream: Option<bool>,
}

/// The dashboard's basic-chat endpoint.
///
/// Validates the request, then forwards it to `nullrouter-runtime`, which owns
/// provider execution. Relays the runtime's status, content type, and body so
/// both JSON and SSE replies pass through unchanged.
pub(super) async fn dashboard_chat_completions(
    runtime: web::Data<crate::state_client::RuntimeClient>,
    body: web::Bytes,
) -> Result<HttpResponse, ApiError> {
    let request: DashboardChatRequest =
        serde_json::from_slice(&body).map_err(|_| ApiError::BadRequest("Invalid JSON body"))?;
    let model = required_model(request.model)?;
    if request.messages.is_none() {
        return Err(ApiError::BadRequest("Missing required field: messages"));
    }
    let stream = request.stream.unwrap_or(false);

    let Some(forwarded) = runtime.forward_chat(&body).await else {
        // The runtime is down: report it explicitly rather than as a transport error.
        return Ok(provider_execution_response(&model, stream));
    };

    let status = StatusCode::from_u16(forwarded.status).unwrap_or(StatusCode::BAD_GATEWAY);
    Ok(responses::passthrough(
        status,
        &forwarded.content_type,
        forwarded.body,
    ))
}

fn required_model(model: Option<String>) -> Result<String, ApiError> {
    let model = model.unwrap_or_default();
    if model.trim().is_empty() {
        return Err(ApiError::BadRequest("Missing required field: model"));
    }

    Ok(model)
}

fn provider_execution_response(model: &str, stream: bool) -> HttpResponse {
    let error = provider_execution_error(model, stream);

    if stream {
        responses::sse_json(StatusCode::NOT_IMPLEMENTED, &error)
    } else {
        responses::json(StatusCode::NOT_IMPLEMENTED, &error)
    }
}
