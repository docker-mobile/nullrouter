//! The four persisted routing scalars: `fallbackStrategy`, `stickyRoundRobinLimit`,
//! `comboStrategy`, `comboStickyRoundRobinLimit`.
//!
//! They lived in `Settings` with defaults but no write path: `PUT /api/settings`
//! accepted them, answered 200 and changed nothing — the same silent shape
//! `requireApiKey` had before its own fix. What this file owns is that write
//! path: the scalars round-trip through `/api/settings` and the runtime-facing
//! ones reach `/internal/v1/routing-context`. The per-combo override map is
//! tested in `combo_strategy_overrides.rs`.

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
async fn the_routing_scalars_round_trip_through_the_settings_route() -> TestResult {
    let store = StateStore::memory();

    // A fresh store reports upstream's defaults, so a dashboard toggle renders
    // the truth before anything is written.
    let (status, defaults) = call(store.clone(), Method::GET, "/api/settings", "").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(defaults.get("fallbackStrategy"), Some(&json!("fill-first")));
    assert_eq!(defaults.get("stickyRoundRobinLimit"), Some(&json!(3)));
    assert_eq!(defaults.get("comboStrategy"), Some(&json!("fallback")));
    assert_eq!(defaults.get("comboStickyRoundRobinLimit"), Some(&json!(1)));

    // A write that names all four applies all four, and the write's own
    // response reflects them...
    let (status, written) = call(
        store.clone(),
        Method::POST,
        "/api/settings",
        &json!({
            "fallbackStrategy": "round-robin",
            "stickyRoundRobinLimit": 7,
            "comboStrategy": "fusion",
            "comboStickyRoundRobinLimit": 2,
        })
        .to_string(),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(written.get("fallbackStrategy"), Some(&json!("round-robin")));
    assert_eq!(written.get("stickyRoundRobinLimit"), Some(&json!(7)));
    assert_eq!(written.get("comboStrategy"), Some(&json!("fusion")));
    assert_eq!(written.get("comboStickyRoundRobinLimit"), Some(&json!(2)));

    // ...and a re-read proves they were stored, not just echoed back.
    let (status, reread) = call(store.clone(), Method::GET, "/api/settings", "").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reread.get("fallbackStrategy"), Some(&json!("round-robin")));
    assert_eq!(reread.get("stickyRoundRobinLimit"), Some(&json!(7)));
    assert_eq!(reread.get("comboStrategy"), Some(&json!("fusion")));
    assert_eq!(reread.get("comboStickyRoundRobinLimit"), Some(&json!(2)));
    Ok(())
}

#[actix_web::test]
async fn a_write_that_does_not_mention_a_scalar_leaves_it_alone() -> TestResult {
    // The Option discipline that makes a one-key PUT safe: an unrelated
    // settings change must not reset the scalars to their defaults.
    let store = StateStore::memory();
    call(
        store.clone(),
        Method::POST,
        "/api/settings",
        &json!({ "fallbackStrategy": "round-robin", "stickyRoundRobinLimit": 7 }).to_string(),
    )
    .await?;

    let (status, after) = call(
        store,
        Method::POST,
        "/api/settings",
        &json!({ "tunnelDashboardAccess": true }).to_string(),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        after.get("fallbackStrategy"),
        Some(&json!("round-robin")),
        "an unrelated settings write reset the strategy"
    );
    assert_eq!(
        after.get("stickyRoundRobinLimit"),
        Some(&json!(7)),
        "an unrelated settings write reset the limit"
    );
    Ok(())
}

#[actix_web::test]
async fn the_runtime_facing_scalars_reach_the_internal_route() -> TestResult {
    // The runtime never reads `/api/settings`; it reads the routing context. A
    // scalar that round-trips publicly but is missing here would be configurable
    // and inert. `stickyRoundRobinLimit` is deliberately absent from that
    // projection — the runtime reads it on the connection-selection path, not
    // from the context.
    let store = StateStore::memory();
    call(
        store.clone(),
        Method::POST,
        "/api/settings",
        &json!({
            "fallbackStrategy": "round-robin",
            "comboStrategy": "round-robin",
            "comboStickyRoundRobinLimit": 4,
        })
        .to_string(),
    )
    .await?;

    let (status, context) = call(store, Method::GET, "/internal/v1/routing-context", "").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        context.pointer("/settings/fallbackStrategy"),
        Some(&json!("round-robin"))
    );
    assert_eq!(
        context.pointer("/settings/comboStrategy"),
        Some(&json!("round-robin"))
    );
    assert_eq!(
        context.pointer("/settings/comboStickyRoundRobinLimit"),
        Some(&json!(4))
    );
    Ok(())
}
