use actix_web::{HttpResponse, http::StatusCode};
use reqwest::{Method, header::CONTENT_TYPE};
use serde_json::Value;

use crate::{StateClient, responses};

pub(super) async fn relay_pricing(
    state: &StateClient,
    method: Method,
    query: &[(&str, &str)],
    body: Option<actix_web::web::Bytes>,
) -> HttpResponse {
    let mut request = state
        .state_request(method, "/internal/v1/pricing")
        .query(query);
    if let Some(body) = body {
        request = request.header(CONTENT_TYPE, "application/json").body(body);
    }
    let unavailable = || {
        responses::json(
            StatusCode::SERVICE_UNAVAILABLE,
            &responses::error("Pricing state is unavailable"),
        )
    };
    let Ok(response) = request.send().await else {
        return unavailable();
    };
    let Ok(status) = StatusCode::from_u16(response.status().as_u16()) else {
        return unavailable();
    };
    match response.json::<Value>().await {
        Ok(body) => responses::json(status, &body),
        Err(_) => unavailable(),
    }
}
