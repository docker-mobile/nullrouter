use actix_web::{App, http::Method, test, web};
use nullrouter_contracts::{ApiKeyGateResponse, INTERNAL_API_KEY_GATE_PATH, UsageReport};
use nullrouter_state::{StateStore, configure};
use serde_json::{Value, json};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

async fn request(store: &StateStore, method: Method, path: &str, body: Value) -> TestResult<Value> {
    let app = test::init_service(
        App::new()
            .app_data(web::Data::new(store.clone()))
            .configure(configure),
    )
    .await;
    let request = test::TestRequest::default()
        .method(method)
        .uri(path)
        .peer_addr(([127, 0, 0, 1], 0).into())
        .set_json(body)
        .to_request();
    let response = test::call_service(&app, request).await;
    assert!(response.status().is_success());
    let body = actix_web::body::to_bytes(response.into_body()).await?;
    Ok(serde_json::from_slice(&body)?)
}

async fn gate(store: &StateStore, key: &Value) -> TestResult<ApiKeyGateResponse> {
    let response = request(
        store,
        Method::POST,
        INTERNAL_API_KEY_GATE_PATH,
        json!({"apiKey": key.get("key").ok_or("missing issued secret")?}),
    )
    .await?;
    let gate: ApiKeyGateResponse = serde_json::from_value(response)?;
    assert!(gate.valid && gate.active);
    Ok(gate)
}

async fn write_usage(store: &StateStore, id: Option<String>, prompt_tokens: u64) -> TestResult {
    let report = UsageReport {
        provider: "openai".to_owned(),
        model: "gpt-5".to_owned(),
        connection_id: Some("shared-upstream".to_owned()),
        api_key_id: id,
        prompt_tokens,
        completion_tokens: prompt_tokens,
        ..UsageReport::default()
    };
    request(
        store,
        Method::POST,
        "/internal/v1/usage",
        serde_json::to_value(report)?,
    )
    .await?;
    Ok(())
}

#[actix_rt::test]
async fn keys_sharing_an_upstream_advance_only_their_own_quota_windows() -> TestResult {
    let store = StateStore::memory();
    let create = |name: &str| {
        request(
            &store,
            Method::POST,
            "/api/keys",
            json!({"name":name,"quotaRpm":100,"quotaTpm":1000,"quotaMonthlyUsd":100}),
        )
    };
    let first = create("first").await?;
    let second = create("second").await?;
    let first_id = gate(&store, &first).await?.key_id;
    let second_id = gate(&store, &second).await?.key_id;

    write_usage(&store, first_id.clone(), 10).await?;
    let first_before = gate(&store, &first)
        .await?
        .quota_usage
        .ok_or("first caps")?;
    let second_before = gate(&store, &second)
        .await?
        .quota_usage
        .ok_or("second caps")?;
    assert_eq!(
        (first_before.minute_requests, first_before.minute_tokens),
        (1, 20)
    );
    assert!(first_before.month_usd > 0.0);
    assert_eq!(
        (second_before.minute_requests, second_before.minute_tokens),
        (0, 0)
    );
    assert_eq!(
        second_before.month_usd.classify(),
        std::num::FpCategory::Zero
    );

    write_usage(&store, second_id.clone(), 25).await?;
    write_usage(&store, None, 100).await?;
    assert_eq!(gate(&store, &first).await?.quota_usage, Some(first_before));
    let second_after = gate(&store, &second)
        .await?
        .quota_usage
        .ok_or("second caps")?;
    assert_eq!(
        (second_after.minute_requests, second_after.minute_tokens),
        (1, 50)
    );
    assert!((second_after.month_usd / first_before.month_usd - 2.5).abs() < 1e-9);

    let listed = request(
        &store,
        Method::GET,
        "/internal/v1/usage/records",
        Value::Null,
    )
    .await?;
    let records = listed
        .get("records")
        .and_then(Value::as_array)
        .ok_or("records")?;
    assert_eq!(records.len(), 3);
    for (id, tokens) in [(first_id, 20), (second_id, 50), (None, 200)] {
        let record = records
            .iter()
            .find(|row| row.get("totalTokens") == Some(&json!(tokens)))
            .ok_or("usage row")?;
        assert_eq!(
            record.get("apiKeyId").and_then(Value::as_str),
            id.as_deref()
        );
        assert_eq!(record.get("connectionId"), Some(&json!("shared-upstream")));
    }
    Ok(())
}
