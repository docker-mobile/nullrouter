use std::{net::TcpListener, sync::Arc, time::Duration};

use actix_web::{
    App, HttpRequest, HttpResponse, HttpServer, body::to_bytes, http::header, test, web,
};
use futures_util::{StreamExt, stream};
use serde_json::json;
use tokio::sync::Notify;

use crate::{Runtime, configure};

const TYPE: &str = "multipart/form-data; boundary=\"AaB\"";
const AUDIO: &[u8] = b"\xff\x00RIFF\r\n--AaB-not-a-delimiter\x80";

fn form(model: &str) -> Vec<u8> {
    [b"--AaB\r\nContent-Disposition: form-data; name=\"file\"; filename=\"hello.wav\"\r\nContent-Type: audio/wav\r\n\r\n".as_slice(), AUDIO, b"\r\n--AaB\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\nen\r\n--AaB\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n", model.as_bytes(), b"\r\n--AaB--\r\n"].concat()
}

async fn upstream(
    req: HttpRequest,
    body: web::Bytes,
    release: web::Data<Arc<Notify>>,
) -> HttpResponse {
    if req
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|v| v == TYPE)
        && body.as_ref() == form("whisper-1")
    {
        return HttpResponse::Ok().content_type("text/plain").body("hello");
    }
    if serde_json::from_slice::<serde_json::Value>(&body).ok()
        == Some(json!({"model":"tts-1","input":"hello"}))
    {
        let tail = stream::once(async move {
            release.notified().await;
            Ok::<_, std::io::Error>(web::Bytes::from_static(b"tail"))
        });
        return HttpResponse::Ok()
            .content_type("audio/wav")
            .streaming(stream::iter([Ok(web::Bytes::from_static(AUDIO))]).chain(tail));
    }
    HttpResponse::BadRequest().finish()
}

async fn fixture() -> (Runtime, Arc<Notify>, actix_web::dev::ServerHandle) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let release = Arc::new(Notify::new());
    let signal = release.clone();
    let server = HttpServer::new(move || App::new()
        .app_data(web::Data::new(signal.clone()))
        .route("/provider", web::post().to(upstream))
        .service(web::resource("/internal/v1/keys/gate").to(|| async {web::Json(json!({"requireApiKey":false,"valid":false,"active":false}))}))
        .service(web::resource("/internal/v1/credentials/select").to(|| async {web::Json(json!({"status":"selected","credentials":{"connectionId":"audio-test","apiKey":"mock"}}))})))
        .workers(1).listen(listener).unwrap().run();
    let handle = server.handle();
    actix_web::rt::spawn(server);
    let mut runtime = Runtime::with_state_addr(&addr.to_string());
    runtime.media_test_endpoint = Some(format!("http://{addr}/provider"));
    (runtime, release, handle)
}

#[actix_rt::test]
async fn speech_streams_binary_audio_before_upstream_finishes() {
    let (runtime, release, mock) = fixture().await;
    let app = test::init_service(
        App::new()
            .app_data(web::Data::new(runtime))
            .configure(configure),
    )
    .await;
    let req = test::TestRequest::post()
        .uri("/v1/audio/speech")
        .set_json(json!({"model":"openai/tts-1","input":"hello"}))
        .to_request();
    let res = tokio::time::timeout(Duration::from_secs(5), test::call_service(&app, req))
        .await
        .unwrap();
    assert!(res.status().is_success());
    assert_eq!(
        res.headers().get(header::CONTENT_TYPE).unwrap(),
        "audio/wav"
    );
    let mut body = res.into_body();
    let first = tokio::time::timeout(
        Duration::from_secs(5),
        futures_util::future::poll_fn(|cx| {
            actix_web::body::MessageBody::poll_next(std::pin::Pin::new(&mut body), cx)
        }),
    )
    .await
    .unwrap()
    .unwrap()
    .unwrap();
    assert_eq!(first.as_ref(), AUDIO);
    release.notify_one();
    assert_eq!(to_bytes(body).await.unwrap().as_ref(), b"tail");
    mock.stop(false).await;
}

#[actix_rt::test]
async fn transcription_requires_a_file_part() {
    let (runtime, _, mock) = fixture().await;
    let app = test::init_service(
        App::new()
            .app_data(web::Data::new(runtime))
            .configure(configure),
    )
    .await;
    let req = test::TestRequest::post().uri("/v1/audio/transcriptions")
        .insert_header((header::CONTENT_TYPE, TYPE))
        .set_payload("--AaB\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nopenai/whisper-1\r\n--AaB--\r\n").to_request();
    let res = test::call_service(&app, req).await;
    assert_eq!(res.status(), actix_web::http::StatusCode::BAD_REQUEST);
    let body: serde_json::Value = test::read_body_json(res).await;
    assert_eq!(
        body.pointer("/error/message"),
        Some(&json!("Missing required field: file"))
    );
    mock.stop(false).await;
}

#[actix_rt::test]
async fn transcription_forwards_binary_file_and_rewrites_only_model() {
    let (runtime, _, mock) = fixture().await;
    let app = test::init_service(
        App::new()
            .app_data(web::Data::new(runtime))
            .configure(configure),
    )
    .await;
    let req = test::TestRequest::post()
        .uri("/v1/audio/transcriptions")
        .insert_header((header::CONTENT_TYPE, TYPE))
        .set_payload(form("openai/whisper-1"))
        .to_request();
    let res = test::call_service(&app, req).await;
    assert!(res.status().is_success());
    assert_eq!(
        res.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/plain"
    );
    assert_eq!(test::read_body(res).await.as_ref(), b"hello");
    mock.stop(false).await;
}
