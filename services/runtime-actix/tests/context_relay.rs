//! Context relay: a fallback that lands on another connection marks the
//! conversation as continued, and `x-9r-context-relay: off` turns that off.
//!
//! The state service and the provider are real loopback HTTP servers whose replies
//! depend on the request, so the whole fallback walk is exercised rather than one seam.

#![allow(
    clippy::future_not_send,
    clippy::expect_used,
    reason = "test helper: failing to bind a loopback socket should abort the test"
)]

use std::sync::{Arc, Mutex};

use actix_web::{
    App,
    body::to_bytes,
    http::{Method, StatusCode, header},
    test, web,
};
use nullrouter_runtime::{Runtime, app_config, configure};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const RELAY_MARKER: &str =
    "Conversation continued by a backup provider: prior responses may be from a different model.";

const PRIMARY_CONNECTION: &str = "conn_primary";
const BACKUP_CONNECTION: &str = "conn_backup";

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// Which fake service a loopback listener is.
#[derive(Debug, Clone, Copy)]
enum Kind {
    State,
    Provider,
}

struct Stub {
    addr: std::net::SocketAddr,
    /// Chat bodies the fake provider received, in arrival order.
    seen: Arc<Mutex<Vec<String>>>,
}

impl Stub {
    fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn addr_string(&self) -> String {
        self.addr.to_string()
    }

    fn chat_bodies(&self) -> Vec<Value> {
        self.seen
            .lock()
            .map(|seen| seen.clone())
            .unwrap_or_default()
            .iter()
            .filter_map(|body| serde_json::from_str(body).ok())
            .collect()
    }
}

async fn start_state(provider_base: &str) -> Stub {
    start(Kind::State, provider_base.to_owned()).await
}

async fn start_provider() -> Stub {
    start(Kind::Provider, String::new()).await
}

async fn start(kind: Kind, provider_base: String) -> Stub {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&seen);

    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let base = provider_base.clone();
            let sink = Arc::clone(&recorded);
            tokio::spawn(async move {
                let _ = handle(stream, kind, base, sink).await;
            });
        }
    });

    Stub { addr, seen }
}

async fn handle(
    mut stream: TcpStream,
    kind: Kind,
    provider_base: String,
    seen: Arc<Mutex<Vec<String>>>,
) -> std::io::Result<()> {
    let (path, authorization, body) = read_request(&mut stream).await?;
    let (status, content_type, payload) = match kind {
        Kind::State => (
            200,
            "application/json",
            state_reply(&path, &body, &provider_base),
        ),
        Kind::Provider => {
            if let Ok(mut sink) = seen.lock() {
                sink.push(body);
            }
            let (status, payload) = provider_reply(&authorization);
            (status, "application/json", payload)
        }
    };

    let response = format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await
}

/// What state answers: the primary account until it is excluded, then the backup.
fn state_reply(path: &str, body: &str, provider_base: &str) -> String {
    if path.contains("/internal/v1/credentials/select") {
        let excluded: Vec<String> = serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|body| body.get("exclude").and_then(Value::as_array).cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|id| id.as_str().map(str::to_owned))
            .collect();
        let excluded_primary = excluded.iter().any(|id| id == PRIMARY_CONNECTION);
        let (connection_id, api_key) = if excluded_primary {
            (BACKUP_CONNECTION, "sk-backup")
        } else {
            (PRIMARY_CONNECTION, "sk-primary")
        };
        return json!({
            "status": "selected",
            "credentials": {
                "connectionId": connection_id,
                "connectionName": connection_id,
                "apiKey": api_key,
                "providerSpecificData": { "baseUrl": provider_base },
            },
        })
        .to_string();
    }
    if path.contains("/internal/v1/keys/gate") {
        return r#"{"requireApiKey":false,"valid":false,"active":false}"#.to_owned();
    }
    if path.contains("/internal/v1/routing-context") {
        return r#"{"combos":[],"connections":[],"settings":{}}"#.to_owned();
    }
    "{}".to_owned()
}

/// The primary account is out of quota; the backup answers.
fn provider_reply(authorization: &str) -> (u16, String) {
    if authorization.contains("sk-primary") {
        return (
            429,
            r#"{"error":{"message":"quota exhausted for this key","type":"rate_limit_error"}}"#
                .to_owned(),
        );
    }
    (
        200,
        json!({
            "id": "chatcmpl-relay",
            "object": "chat.completion",
            "model": "gpt-5",
            "choices": [{
                "index": 0,
                "message": { "role": "assistant", "content": "backup answered" },
                "finish_reason": "stop",
            }],
            "usage": { "prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5 },
        })
        .to_string(),
    )
}

/// Read one HTTP/1.1 request: path, `Authorization`, and body.
async fn read_request(stream: &mut TcpStream) -> std::io::Result<(String, String, String)> {
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 4096];

    let (head_end, content_length) = loop {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            break (buffer.len(), 0);
        }
        buffer.extend_from_slice(chunk.get(..read).unwrap_or_default());
        if let Some(position) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(buffer.get(..position).unwrap_or_default());
            let length = head
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())?
                })
                .unwrap_or(0);
            break (position + 4, length);
        }
    };

    while buffer.len() < head_end + content_length {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(chunk.get(..read).unwrap_or_default());
    }

    let raw = String::from_utf8_lossy(&buffer).into_owned();
    let path = raw
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/")
        .to_owned();
    let authorization = raw
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("authorization")
                .then(|| value.trim().to_owned())
        })
        .unwrap_or_default();
    let body = raw.get(head_end..).unwrap_or_default().to_owned();
    Ok((path, authorization, body))
}

struct Response {
    status: StatusCode,
    body: String,
}

async fn post(
    state_addr: &str,
    headers: &[(&'static str, &'static str)],
    body: &str,
) -> TestResult<Response> {
    let app = test::init_service(
        App::new()
            .app_data(web::Data::new(app_config()))
            .app_data(web::Data::new(Runtime::with_state_addr(state_addr)))
            .configure(configure),
    )
    .await;
    let mut request = test::TestRequest::default()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .insert_header((header::CONTENT_TYPE, "application/json"));
    for (name, value) in headers {
        request = request.insert_header((*name, *value));
    }
    let res = test::call_service(&app, request.set_payload(body.to_owned()).to_request()).await;
    let status = res.status();
    let body = String::from_utf8(to_bytes(res.into_body()).await?.to_vec())?;
    Ok(Response { status, body })
}

fn sent_messages(body: &Value) -> Vec<Value> {
    body.get("messages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

#[actix_rt::test]
async fn a_rotation_to_another_connection_marks_the_continuation() -> TestResult {
    let provider = start_provider().await;
    let state = start_state(&provider.base_url()).await;

    let response = post(
        &state.addr_string(),
        &[],
        r#"{"model":"openai-compatible-e2e/gpt-5","messages":[{"role":"user","content":"ping"}]}"#,
    )
    .await?;

    assert_eq!(response.status, StatusCode::OK, "body: {}", response.body);
    let sent = provider.chat_bodies();
    assert_eq!(
        sent.len(),
        2,
        "the first account failed and the second answered: {sent:?}"
    );

    let first = sent_messages(sent.first().expect("first attempt"));
    assert_eq!(
        first.first().and_then(|message| message.get("content")),
        Some(&json!("ping")),
        "the first attempt must be the request as the client sent it"
    );
    assert!(
        first
            .iter()
            .all(|message| message.get("role") != Some(&json!("system"))),
        "the first attempt must carry no relay marker: {first:?}"
    );

    let rotated = sent_messages(sent.get(1).expect("rotated attempt"));
    assert_eq!(rotated.len(), 2, "{rotated:?}");
    assert_eq!(
        rotated.first().and_then(|message| message.get("role")),
        Some(&json!("system"))
    );
    assert_eq!(
        rotated.first().and_then(|message| message.get("content")),
        Some(&json!(RELAY_MARKER))
    );
    assert_eq!(
        rotated.get(1).and_then(|message| message.get("content")),
        Some(&json!("ping"))
    );
    Ok(())
}

#[actix_rt::test]
async fn the_context_relay_header_turns_the_marker_off_for_one_request() -> TestResult {
    let provider = start_provider().await;
    let state = start_state(&provider.base_url()).await;

    let response = post(
        &state.addr_string(),
        &[("x-9r-context-relay", "off")],
        r#"{"model":"openai-compatible-e2e/gpt-5","messages":[{"role":"user","content":"ping"}]}"#,
    )
    .await?;

    assert_eq!(response.status, StatusCode::OK, "body: {}", response.body);
    let sent = provider.chat_bodies();
    assert_eq!(
        sent.len(),
        2,
        "the rotation still happened; only the marker is disabled: {sent:?}"
    );
    let rotated = sent_messages(sent.get(1).expect("rotated attempt"));
    assert_eq!(
        rotated.len(),
        1,
        "the body must reach the backup untouched: {rotated:?}"
    );
    assert_eq!(
        rotated.first().and_then(|message| message.get("content")),
        Some(&json!("ping"))
    );
    Ok(())
}

#[actix_rt::test]
async fn a_rotated_body_without_messages_is_untouched() -> TestResult {
    let provider = start_provider().await;
    let state = start_state(&provider.base_url()).await;

    let response = post(
        &state.addr_string(),
        &[],
        r#"{"model":"openai-compatible-e2e/gpt-5"}"#,
    )
    .await?;

    assert_eq!(response.status, StatusCode::OK, "body: {}", response.body);
    let sent = provider.chat_bodies();
    assert_eq!(sent.len(), 2, "{sent:?}");
    let rotated = sent.get(1).expect("rotated attempt");
    assert!(
        rotated.get("messages").is_none(),
        "a body without messages stays without them: {rotated}"
    );
    assert!(
        !rotated.to_string().contains("Conversation continued"),
        "nothing is injected into a body with no messages array: {rotated}"
    );
    Ok(())
}
