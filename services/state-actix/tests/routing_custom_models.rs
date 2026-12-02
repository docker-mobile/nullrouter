//! The `customModels` projection: operator-added model rows reach
//! `/internal/v1/routing-context` once `POST /api/models/custom` has stored
//! them, the same ride-along the held-back ids take.

#![allow(clippy::future_not_send)]

use actix_web::{
    App,
    body::to_bytes,
    http::{Method, StatusCode, header},
    test, web,
};
use nullrouter_state::{StateStore, configure};
use serde_json::{Value, json};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

async fn call(
    store: StateStore,
    method: Method,
    uri: &str,
    body: &str,
) -> TestResult<(StatusCode, Value)> {
    let app = test::init_service(
        App::new()
            .app_data(web::Data::new(store))
            .configure(configure),
    )
    .await;
    let req = test::TestRequest::default()
        .method(method)
        .uri(uri)
        .insert_header((header::CONTENT_TYPE, "application/json"))
        .set_payload(body.to_owned())
        .to_request();
    let res = test::call_service(&app, req).await;
    let status = res.status();
    let body = to_bytes(res.into_body()).await?;
    Ok((status, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

#[actix_web::test]
async fn custom_models_reach_the_routing_context_after_add() -> TestResult {
    let store = StateStore::memory();

    // A fresh store projects an empty list, so a runtime that predates the
    // operator's first custom model sees no rows.
    let (status, context) = call(
        store.clone(),
        Method::GET,
        "/internal/v1/routing-context",
        "",
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(context.pointer("/customModels"), Some(&json!([])));

    let (status, added) = call(
        store.clone(),
        Method::POST,
        "/api/models/custom",
        &json!({
            "providerAlias": "openai",
            "id": "my-finetune",
            "name": "My Finetune",
            "type": "llm",
        })
        .to_string(),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(added.get("added"), Some(&json!(true)));

    // The row rides with the routing context: the runtime merges it into the
    // client catalogs without a second state read.
    let (status, context) = call(store, Method::GET, "/internal/v1/routing-context", "").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        context.pointer("/customModels"),
        Some(&json!([{
            "providerAlias": "openai",
            "id": "my-finetune",
            "name": "My Finetune",
            "type": "llm",
        }]))
    );
    Ok(())
}
