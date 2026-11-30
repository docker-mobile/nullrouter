#![allow(
    clippy::future_not_send,
    clippy::expect_used,
    reason = "test helper: failing to bind a loopback socket should abort the test"
)]

use actix_web::{
    App,
    body::to_bytes,
    http::{Method, StatusCode, header},
    test, web,
};
use serde_json::Value;

use nullrouter_runtime::{PayloadLimitEnvelope, app_config, configure};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// The production body limit is 64 MiB; the tests shrink it so an over-limit body is cheap to send.
const TEST_BODY_LIMIT_BYTES: usize = 64;

/// The over-limit body: a valid count-tokens request the extractor refuses before a handler runs.
const OVER_LIMIT_BODY: &str =
    r#"{"messages":[{"content":"a body that is comfortably longer than the 64-byte test limit"}]}"#;

/// The under-limit control: the same route, a body the limit accepts.
const UNDER_LIMIT_BODY: &str = r#"{"messages":[{"content":"hello world"}]}"#;

struct TestResponse {
    status: StatusCode,
    content_type: String,
    cors_origin: Option<String>,
    body: String,
}

async fn request(body: &'static str) -> TestResult<TestResponse> {
    let app = test::init_service(
        App::new()
            .app_data(web::PayloadConfig::new(TEST_BODY_LIMIT_BYTES))
            .app_data(web::Data::new(app_config()))
            .configure(configure)
            .wrap(PayloadLimitEnvelope),
    )
    .await;
    let req = test::TestRequest::default()
        .method(Method::POST)
        .uri("/v1/messages/count_tokens")
        .insert_header((header::CONTENT_TYPE, "application/json"))
        .set_payload(body)
        .to_request();
    let res = test::call_service(&app, req).await;
    let status = res.status();
    let content_type = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let cors_origin = res
        .headers()
        .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let body = String::from_utf8(to_bytes(res.into_body()).await?.to_vec())?;
    Ok(TestResponse {
        status,
        content_type,
        cors_origin,
        body,
    })
}

#[actix_rt::test]
async fn an_over_limit_body_answers_with_the_error_envelope_and_cors() -> TestResult {
    // Given: the payload limit raises actix's own 413 — a plain-text default, not the OpenAI error
    // envelope, and without the CORS headers responses.rs puts on every builder.

    // When: a body over the limit reaches a public route.
    let response = request(OVER_LIMIT_BODY).await?;

    // Then: the middleware rewrites exactly that status onto the crate's envelope, with CORS.
    assert_eq!(response.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(
        response.content_type.starts_with("application/json"),
        "the 413 must be the envelope, not actix's plain-text default: got {}",
        response.content_type
    );
    assert_eq!(response.cors_origin.as_deref(), Some("*"));

    let envelope: Value = serde_json::from_str(&response.body)?;
    assert!(
        envelope
            .pointer("/error/message")
            .and_then(Value::as_str)
            .is_some_and(|message| !message.is_empty()),
        "got {envelope}"
    );
    assert_eq!(
        envelope.pointer("/error/type").and_then(Value::as_str),
        Some("invalid_request_error"),
        "413 is an unlisted status, so it carries the crate's unlisted-4xx type: got {envelope}"
    );
    Ok(())
}

#[actix_rt::test]
async fn an_under_limit_body_passes_through_unrewritten() -> TestResult {
    // Given: the middleware rewrites only the 413.

    // When: a body under the limit reaches the same route.
    let response = request(UNDER_LIMIT_BODY).await?;

    // Then: the handler answers through the crate's own builder, untouched.
    assert_eq!(response.status, StatusCode::OK);
    let count: Value = serde_json::from_str(&response.body)?;
    assert_eq!(count.get("input_tokens"), Some(&Value::from(3)));
    Ok(())
}
