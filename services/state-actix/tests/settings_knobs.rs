//! The deeper settings knobs: the auth service, the edge rate limit, and the
//! execution tuning.
//!
//! They lived in no store at all before this: the auth service read its session
//! TTL, lockout limits, cookie flag and public origin from the environment only,
//! the gateway read its rate limit the same way, and the execution tuning was
//! compiled in. What this file owns is the write path and the fallback shape:
//! every knob is `0`/unset in the store until it is saved, a consumer falls back
//! to its env var, then its boot constant, and the projections the auth service
//! (`/internal/v1/auth-settings`), the gateway (`/internal/v1/settings`) and the
//! runtime (`/internal/v1/routing-context`) read all carry them.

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
async fn the_auth_knobs_round_trip_through_the_settings_route() -> TestResult {
    let store = StateStore::memory();

    // A fresh store reports every knob unset: 0 falls back to the env var, then
    // the boot constant, and `null` keeps the production guard.
    let (status, defaults) = call(store.clone(), Method::GET, "/api/settings", "").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(defaults.get("authSessionTtlSeconds"), Some(&json!(0)));
    assert_eq!(defaults.get("authLockoutThreshold"), Some(&json!(0)));
    assert_eq!(defaults.get("authLockoutWindowSeconds"), Some(&json!(0)));
    assert_eq!(defaults.get("authLockoutDurationSeconds"), Some(&json!(0)));
    assert_eq!(defaults.get("authLockoutCapacity"), Some(&json!(0)));
    assert_eq!(defaults.get("authSecureCookie"), Some(&Value::Null));
    assert_eq!(defaults.get("authPublicOrigin"), Some(&json!("")));

    // A write that names the knobs applies them, and a re-read proves they were
    // stored, not just echoed back.
    let (status, written) = call(
        store.clone(),
        Method::POST,
        "/api/settings",
        &json!({
            "authSessionTtlSeconds": 3600,
            "authLockoutThreshold": 10,
            "authLockoutWindowSeconds": 300,
            "authLockoutDurationSeconds": 600,
            "authLockoutCapacity": 1024,
            "authSecureCookie": true,
            "authPublicOrigin": "https://nr.example.com",
        })
        .to_string(),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(written.get("authSessionTtlSeconds"), Some(&json!(3600)));

    let (status, reread) = call(store.clone(), Method::GET, "/api/settings", "").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reread.get("authSessionTtlSeconds"), Some(&json!(3600)));
    assert_eq!(reread.get("authLockoutThreshold"), Some(&json!(10)));
    assert_eq!(reread.get("authLockoutWindowSeconds"), Some(&json!(300)));
    assert_eq!(reread.get("authLockoutDurationSeconds"), Some(&json!(600)));
    assert_eq!(reread.get("authLockoutCapacity"), Some(&json!(1024)));
    assert_eq!(reread.get("authSecureCookie"), Some(&json!(true)));
    assert_eq!(
        reread.get("authPublicOrigin"),
        Some(&json!("https://nr.example.com"))
    );

    // The one-key discipline: an unrelated settings write must not reset a knob
    // it never mentioned.
    let (status, after) = call(
        store.clone(),
        Method::POST,
        "/api/settings",
        &json!({ "tunnelDashboardAccess": true }).to_string(),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        after.get("authSessionTtlSeconds"),
        Some(&json!(3600)),
        "an unrelated settings write reset the session TTL"
    );
    assert_eq!(
        after.get("authLockoutThreshold"),
        Some(&json!(10)),
        "an unrelated settings write reset the lockout threshold"
    );
    Ok(())
}

#[actix_web::test]
async fn the_secure_cookie_tri_state_writes_clear_and_bool() -> TestResult {
    let store = StateStore::memory();

    // `true` sets the override.
    let (status, written) = call(
        store.clone(),
        Method::POST,
        "/api/settings",
        &json!({ "authSecureCookie": true }).to_string(),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(written.get("authSecureCookie"), Some(&json!(true)));

    // `null` clears it back to inherit — not "leave it alone", which absence is for.
    let (status, cleared) = call(
        store.clone(),
        Method::POST,
        "/api/settings",
        &json!({ "authSecureCookie": null }).to_string(),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cleared.get("authSecureCookie"), Some(&Value::Null));

    // An explicit `false` sets the override to false, and absence leaves it alone.
    let (status, set_false) = call(
        store.clone(),
        Method::POST,
        "/api/settings",
        &json!({ "authSecureCookie": false }).to_string(),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(set_false.get("authSecureCookie"), Some(&json!(false)));

    let (status, after) = call(
        store.clone(),
        Method::POST,
        "/api/settings",
        &json!({ "tunnelDashboardAccess": true }).to_string(),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        after.get("authSecureCookie"),
        Some(&json!(false)),
        "an unrelated settings write cleared the override"
    );
    Ok(())
}

#[actix_web::test]
async fn the_edge_and_exec_knobs_round_trip() -> TestResult {
    let store = StateStore::memory();

    let (status, written) = call(
        store.clone(),
        Method::POST,
        "/api/settings",
        &json!({
            "apiRateLimitPerSecond": 20.5,
            "apiRateLimitBurst": 40,
            "execConnectTimeoutMs": 45_000,
            "execRefreshTimeoutMs": 15_000,
            "execRetryDelayMs": 1_000,
            "execRetry502Max": 5,
            "execRetry502DelayMs": 2_000,
            "execRetry503Max": 4,
            "execRetry503DelayMs": 1_500,
            "execRetry504Max": 1,
            "execRetry504DelayMs": 1_000,
            "execBackoffBaseMs": 500,
            "execBackoffMaxMs": 60_000,
            "execBackoffLevel": 8,
            "execTransientTimeoutMs": 10_000,
            "execProbeTtlMs": 3_000,
            "execProbeMaxAgeMs": 120_000,
        })
        .to_string(),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(written.get("apiRateLimitPerSecond"), Some(&json!(20.5)));
    assert_eq!(written.get("execRetry502Max"), Some(&json!(5)));

    let (status, reread) = call(store.clone(), Method::GET, "/api/settings", "").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reread.get("apiRateLimitPerSecond"), Some(&json!(20.5)));
    assert_eq!(reread.get("apiRateLimitBurst"), Some(&json!(40.0)));
    assert_eq!(reread.get("execConnectTimeoutMs"), Some(&json!(45_000)));
    assert_eq!(reread.get("execRetry504Max"), Some(&json!(1)));
    assert_eq!(reread.get("execProbeMaxAgeMs"), Some(&json!(120_000)));
    Ok(())
}

#[actix_web::test]
async fn the_exec_knobs_reach_the_routing_context() -> TestResult {
    // The runtime never reads `/api/settings`; it retunes the executor from the
    // routing context. A knob that round-trips publicly but is missing here would
    // be configurable and inert.
    let store = StateStore::memory();
    call(
        store.clone(),
        Method::POST,
        "/api/settings",
        &json!({
            "execConnectTimeoutMs": 45_000,
            "execRetry503Max": 4,
            "execBackoffBaseMs": 500,
            "execProbeMaxAgeMs": 120_000,
        })
        .to_string(),
    )
    .await?;

    let (status, context) = call(store, Method::GET, "/internal/v1/routing-context", "").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        context.pointer("/settings/execConnectTimeoutMs"),
        Some(&json!(45000))
    );
    assert_eq!(
        context.pointer("/settings/execRetry503Max"),
        Some(&json!(4))
    );
    assert_eq!(
        context.pointer("/settings/execBackoffBaseMs"),
        Some(&json!(500))
    );
    assert_eq!(
        context.pointer("/settings/execProbeMaxAgeMs"),
        Some(&json!(120_000))
    );
    Ok(())
}

#[actix_web::test]
async fn the_auth_settings_payload_carries_the_auth_knobs() -> TestResult {
    // `nullrouter-auth` reads these through `/internal/v1/auth-settings`; a knob
    // missing from that payload would be configurable and inert for the service
    // that enforces it.
    let store = StateStore::memory();
    call(
        store.clone(),
        Method::POST,
        "/api/settings",
        &json!({
            "authSessionTtlSeconds": 3600,
            "authLockoutThreshold": 10,
            "authLockoutWindowSeconds": 300,
            "authLockoutDurationSeconds": 600,
            "authLockoutCapacity": 1024,
            "authSecureCookie": false,
            "authPublicOrigin": "https://nr.example.com",
        })
        .to_string(),
    )
    .await?;

    let (status, payload) = call(store, Method::GET, "/internal/v1/auth-settings", "").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(payload.get("authSessionTtlSeconds"), Some(&json!(3600)));
    assert_eq!(payload.get("authLockoutThreshold"), Some(&json!(10)));
    assert_eq!(payload.get("authLockoutWindowSeconds"), Some(&json!(300)));
    assert_eq!(payload.get("authLockoutDurationSeconds"), Some(&json!(600)));
    assert_eq!(payload.get("authLockoutCapacity"), Some(&json!(1024)));
    assert_eq!(payload.get("authSecureCookie"), Some(&json!(false)));
    assert_eq!(
        payload.get("authPublicOrigin"),
        Some(&json!("https://nr.example.com"))
    );
    Ok(())
}

#[actix_web::test]
async fn the_internal_settings_route_returns_the_full_projection() -> TestResult {
    // The gateway reads the settings projection directly from state, without the
    // api service's relay in between. Same view, same fields, no secrets.
    let store = StateStore::memory();
    call(
        store.clone(),
        Method::POST,
        "/api/settings",
        &json!({
            "apiRateLimitPerSecond": 15,
            "authSessionTtlSeconds": 7200,
        })
        .to_string(),
    )
    .await?;

    let (status, internal) = call(store.clone(), Method::GET, "/internal/v1/settings", "").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(internal.get("apiRateLimitPerSecond"), Some(&json!(15.0)));
    assert_eq!(internal.get("authSessionTtlSeconds"), Some(&json!(7200)));

    let (_, public) = call(store, Method::GET, "/api/settings", "").await?;
    assert_eq!(internal, public, "the internal projection diverged");
    Ok(())
}
