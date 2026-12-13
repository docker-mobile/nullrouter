use std::{net::TcpListener, time::Duration};

use actix_web::{App, HttpResponse, HttpServer, body::to_bytes, http::header, test, web};
use nullrouter_runtime::{Runtime, app_config, configure};
use serde_json::{Value, json};
use tokio::sync::mpsc;

const MANAGED_SECRET: &str = "nr-usage-regression-secret";
const MANAGED_ID: &str = "key_usage_regression";
const CONNECTION_ID: &str = "upstream_not_managed_key";
const UPSTREAM_SECRET: &str = "sk-provider-secret";

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

async fn gate(body: web::Json<Value>) -> web::Json<Value> {
    let valid = body.get("apiKey").and_then(Value::as_str) == Some(MANAGED_SECRET);
    web::Json(json!({
        "requireApiKey": true,
        "valid": valid,
        "active": valid,
        "keyId": valid.then_some(MANAGED_ID),
    }))
}

async fn provider(body: web::Json<Value>) -> HttpResponse {
    if body.get("stream").and_then(Value::as_bool) == Some(true) {
        HttpResponse::Ok().content_type("text/event-stream").body(concat!(
            "data: {\"id\":\"usage-test\",\"model\":\"gpt-5\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"pong\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":2,\"total_tokens\":7}}\n\n",
            "data: [DONE]\n\n",
        ))
    } else {
        HttpResponse::Ok().json(json!({
            "id": "usage-test", "model": "gpt-5", "object": "chat.completion",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "pong"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 5, "completion_tokens": 2, "total_tokens": 7},
        }))
    }
}

async fn collect_usage(stream: bool) -> TestResult<Value> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let (tx, mut rx) = mpsc::channel(1);
    let server = HttpServer::new(move || {
        let usage = tx.clone();
        App::new()
            .route("/internal/v1/keys/gate", web::post().to(gate))
            .route(
                "/internal/v1/credentials/select",
                web::post().to(move || async move {
                    web::Json(json!({"status":"selected", "credentials": {
                        "connectionId": CONNECTION_ID, "apiKey": UPSTREAM_SECRET,
                        "providerSpecificData": {"baseUrl": format!("http://{addr}")},
                    }}))
                }),
            )
            .route(
                "/internal/v1/credentials/clear-error",
                web::post().to(|| async { HttpResponse::Ok().finish() }),
            )
            .route(
                "/internal/v1/routing-context",
                web::get().to(|| async {
                    web::Json(json!({"combos": [], "connections": [], "settings": {}}))
                }),
            )
            .route(
                "/internal/v1/usage",
                web::post().to(move |body: web::Json<Value>| {
                    let usage = usage.clone();
                    async move {
                        match usage.send(body.into_inner()).await {
                            Ok(()) => HttpResponse::Ok().finish(),
                            Err(_) => HttpResponse::InternalServerError().finish(),
                        }
                    }
                }),
            )
            .route("/chat/completions", web::post().to(provider))
    })
    .workers(1)
    .listen(listener)?
    .run();
    let handle = server.handle();
    actix_web::rt::spawn(server);

    let app = test::init_service(
        App::new()
            .app_data(web::Data::new(app_config()))
            .app_data(web::Data::new(Runtime::with_state_addr(&addr.to_string())))
            .configure(configure),
    )
    .await;
    let req = test::TestRequest::post()
        .uri("/v1/chat/completions")
        .insert_header((header::AUTHORIZATION, format!("Bearer {MANAGED_SECRET}")))
        .set_json(
            json!({"model":"openai-compatible-usage/gpt-5", "stream":stream,
            "messages":[{"role":"user", "content":"ping"}]}),
        )
        .to_request();
    let response = test::call_service(&app, req).await;
    assert!(response.status().is_success(), "{}", response.status());
    let body = to_bytes(response.into_body()).await?;
    if stream {
        assert!(
            String::from_utf8_lossy(&body)
                .trim_end()
                .ends_with("data: [DONE]")
        );
    }

    let report = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await?
        .ok_or("state stub closed before receiving usage")?;
    handle.stop(false).await;
    Ok(report)
}

fn assert_attribution(report: &Value) {
    assert_eq!(report.get("apiKeyId"), Some(&json!(MANAGED_ID)));
    assert_eq!(report.get("connectionId"), Some(&json!(CONNECTION_ID)));
    assert_eq!(report.get("promptTokens"), Some(&json!(5)));
    assert_eq!(report.get("completionTokens"), Some(&json!(2)));
    let wire = report.to_string();
    assert!(!wire.contains(MANAGED_SECRET));
    assert!(!wire.contains(UPSTREAM_SECRET));
}

#[actix_rt::test]
async fn streamed_request_reports_the_admitted_key_id() -> TestResult {
    assert_attribution(&collect_usage(true).await?);
    Ok(())
}

#[actix_rt::test]
async fn unary_request_reports_the_admitted_key_id() -> TestResult {
    assert_attribution(&collect_usage(false).await?);
    Ok(())
}
