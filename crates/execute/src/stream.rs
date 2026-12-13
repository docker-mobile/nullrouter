//! Upstream stream consumption and translation into client frames.
//!
//! Covers the streaming half of `open-sse/handlers/chatCore/streamingHandler.js`
//! and the SSE-to-JSON collapse in `nonStreamingHandler.js`: upstream bytes are
//! decoded into frames, translated, and re-serialized in the client's format.

use futures_util::StreamExt;
use nullrouter_providers::Format;
use nullrouter_translate::sse::{Encoding, Frame, data_frame, done_frame, event_frame};
use nullrouter_translate::{StreamState, translate_response};
use reqwest::Response;
use serde_json::{Value, json};

use crate::errors::build_error_body;

/// How translated frames are serialized back to the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientFraming {
    /// `data: {...}` frames terminated by `data: [DONE]` (OpenAI, Claude).
    Data,
    /// Named events, as the Responses API uses.
    ResponsesEvents,
}

impl ClientFraming {
    /// Framing a client format expects.
    pub const fn for_format(format: Format) -> Self {
        match format {
            Format::OpenAiResponses => Self::ResponsesEvents,
            _ => Self::Data,
        }
    }
}

/// Serialize one translated chunk into a client frame.
fn frame_for(chunk: &Value, framing: ClientFraming, source: Format) -> String {
    match framing {
        ClientFraming::Data => {
            // Claude clients expect the event name alongside the payload.
            if source == Format::Claude
                && let Some(event) = chunk.get("type").and_then(Value::as_str)
            {
                return event_frame(event, chunk);
            }
            data_frame(chunk)
        }
        ClientFraming::ResponsesEvents => chunk
            .get("type")
            .and_then(Value::as_str)
            .map_or_else(|| data_frame(chunk), |event| event_frame(event, chunk)),
    }
}

/// Upstream encoding for a provider format.
pub const fn upstream_encoding(target: Format) -> Encoding {
    match target {
        // Both send bare JSON objects, one per line, with no `data:` prefix.
        // grok.com streams bare JSON objects one per line, like these two.
        Format::Ollama | Format::CommandCode | Format::GrokWeb => Encoding::Ndjson,
        // Perplexity streams SSE, so it needs no entry here — listed for the reader who looks.
        _ => Encoding::Sse,
    }
}

/// Result of draining an upstream stream.
#[derive(Debug, Default)]
pub struct StreamSummary {
    /// Final usage reported by upstream, if any.
    pub usage: Option<nullrouter_translate::Usage>,
    /// Final finish reason, if upstream sent one.
    pub finish_reason: Option<String>,
    /// Concatenated assistant text, for request logging.
    pub text: String,
    /// An upstream-side conversation id, when the provider keeps the thread itself.
    ///
    /// Only perplexity sets this. It is surfaced on the summary rather than persisted inside the
    /// translator because remembering it is a decision about *this* request's conversation, which the
    /// translator has no view of.
    pub upstream_thread: Option<String>,
    /// The finished answer as the upstream reported it, for the same reason.
    pub upstream_answer: Option<String>,
    /// An upstream-side failure, stated rather than swallowed.
    ///
    /// The binary path sets this for a rejection reported inside its stream — Cursor reports one as a
    /// JSON frame inside a protobuf stream, so the failure is discovered after the response headers have
    /// already said 200 — too late to answer with a status code. The text path sets it when the read
    /// ends abnormally (a total-request timeout or a transport error mid-stream): the frames already
    /// delivered are a truncated answer, and the summary must say so rather than read as complete. It
    /// also sets it when the read ends cleanly but delivered nothing — a 200 stream that closed
    /// without sending a single frame, which is upstream malfunctioning rather than an empty answer.
    pub error: Option<String>,
}

/// Where translated frames are delivered.
///
/// Async so a sink backed by a bounded channel can apply backpressure: a client
/// slower than the provider must slow the upstream read, never lose a frame.
/// Dropping one would truncate JSON mid-object and corrupt the client's parse.
pub trait FrameSink {
    /// Deliver one frame. `Err` means the client is gone; consumption stops.
    fn send(&mut self, frame: String) -> impl Future<Output = Result<(), ()>>;
}

/// A sink backed by a closure, for collecting frames in tests.
impl<F> FrameSink for F
where
    F: FnMut(String) -> Result<(), ()>,
{
    fn send(&mut self, frame: String) -> impl Future<Output = Result<(), ()>> {
        std::future::ready(self(frame))
    }
}

/// Decode UTF-8 only at a line boundary, never at a transport chunk boundary.
struct ByteLines {
    buffer: Vec<u8>,
    encoding: Encoding,
    after_cr: bool,
}

impl ByteLines {
    const fn new(encoding: Encoding) -> Self {
        Self {
            buffer: Vec::new(),
            encoding,
            after_cr: false,
        }
    }

    /// Append a raw chunk and return every line it completed.
    fn push(&mut self, mut bytes: &[u8]) -> Vec<String> {
        let mut lines = Vec::new();
        while !bytes.is_empty() {
            // A CR ends an SSE line immediately; its optional LF may be in the next read.
            if std::mem::take(&mut self.after_cr) {
                bytes = bytes.strip_prefix(b"\n").unwrap_or(bytes);
            }
            let Some(end) = bytes.iter().position(|&byte| {
                byte == b'\n' || (self.encoding == Encoding::Sse && byte == b'\r')
            }) else {
                self.buffer.extend_from_slice(bytes);
                break;
            };
            let (line, rest) = bytes.split_at(end);
            let Some((&ending, tail)) = rest.split_first() else {
                break;
            };
            if self.buffer.is_empty() {
                lines.push(String::from_utf8_lossy(line).into_owned());
            } else {
                self.buffer.extend_from_slice(line);
                lines.push(String::from_utf8_lossy(&self.buffer).into_owned());
                self.buffer.clear();
            }
            self.after_cr = ending == b'\r';
            bytes = tail;
        }
        lines
    }

    /// Take whatever remains after the stream ends, if it is not blank.
    fn flush(&mut self) -> Option<String> {
        let remainder = std::mem::take(&mut self.buffer);
        let converted = String::from_utf8_lossy(&remainder);
        let trimmed = converted.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        }
    }
}

/// JSON is one record per line in NDJSON, but one record per *event* in SSE.
struct TextFrames {
    lines: ByteLines,
    data: String,
    first_line: bool,
}

impl TextFrames {
    const fn new(encoding: Encoding) -> Self {
        Self {
            lines: ByteLines::new(encoding),
            data: String::new(),
            first_line: true,
        }
    }

    fn push(&mut self, bytes: &[u8]) -> impl Iterator<Item = Frame> {
        self.lines.push(bytes).into_iter().filter_map(|line| {
            if self.lines.encoding == Encoding::Ndjson {
                return nullrouter_translate::sse::parse_line(&line, Encoding::Ndjson);
            }
            let line = if std::mem::take(&mut self.first_line) {
                line.strip_prefix('\u{feff}').unwrap_or(&line)
            } else {
                &line
            };
            if line.is_empty() {
                self.data.pop()?; // Strip the last data field's newline before dispatch.
                let frame = if self.data == "[DONE]" {
                    Some(Frame::Done)
                } else {
                    serde_json::from_str(&self.data).ok().map(Frame::Data)
                };
                self.data.clear();
                return frame;
            }
            let (field, value) = line.split_once(':').unwrap_or((line, ""));
            if field == "data" {
                self.data.push_str(value.strip_prefix(' ').unwrap_or(value));
                self.data.push('\n');
            }
            None
        })
    }

    /// NDJSON permits a final unterminated record. SSE dispatches only on a blank line.
    fn finish(&mut self) -> Option<Frame> {
        match self.lines.encoding {
            Encoding::Ndjson => {
                nullrouter_translate::sse::parse_line(&self.lines.flush()?, Encoding::Ndjson)
            }
            Encoding::Sse => None,
        }
    }
}

/// The finish reason a truncated stream reports, client-visible and in the summary.
///
/// Deliberately not one of the upstream-provided reasons: it is synthesized here, for a stream that
/// ended before upstream said it was finished.
const TRUNCATED_FINISH_REASON: &str = "error";

/// The status a zero-frame stream reports: the upstream answered but delivered nothing, so the
/// failure is its malfunction, not the client's request.
const ZERO_FRAME_STATUS: u16 = 502;

/// The reason a clean close with zero delivered frames reports, client-visible in the error frame
/// and in the summary.
const ZERO_FRAME_REASON: &str = "upstream stream closed without sending any frames";

/// Why an upstream read ended abnormally — mid-stream, not with a clean close or an upstream
/// terminator.
///
/// The distinction is made here, on the stream error, because the total-request timeout that
/// `executor.rs` puts on every request (`client.post(&url).timeout(timeout)`) surfaces on a streamed
/// body as a read error, not as the `ExecuteError::Timeout` a connect/send timeout produces. Without
/// it, an answer killed mid-stream is indistinguishable from a complete one.
enum AbnormalEnd {
    /// The read hit the request's total timeout.
    Timeout,
    /// Any other mid-stream failure: connection reset, decode error, premature close.
    Transport(reqwest::Error),
}

impl AbnormalEnd {
    /// Classify one stream error.
    fn classify(error: reqwest::Error) -> Self {
        if error.is_timeout() {
            Self::Timeout
        } else {
            Self::Transport(error)
        }
    }

    /// The reason, for the summary and the warn log.
    fn reason(&self) -> String {
        match self {
            Self::Timeout => "upstream stream killed by the total request timeout".to_owned(),
            Self::Transport(error) => format!("upstream stream failed mid-stream: {error}"),
        }
    }

    /// The status the truncation frame carries: a gateway timeout for a killed read, a bad gateway
    /// for any other mid-stream failure.
    const fn status(&self) -> u16 {
        match self {
            Self::Timeout => 504,
            Self::Transport(_) => 502,
        }
    }
}

/// The terminal frame marking a truncated stream, in the client's format.
///
/// The same shapes [`error_stream_body`] gives a stream that *is* an error: an OpenAI-compatible
/// `error` object for data-framed clients — the shape OpenAI itself streams for mid-stream failures,
/// which clients surface as an error — and a `response.failed` event for Responses clients, whose
/// alternative (`response.completed`) would read as a complete answer. No terminator: the caller
/// still closes the stream with its own [`done_frame`].
fn truncation_frame(status: u16, reason: &str, framing: ClientFraming) -> String {
    let body = build_error_body(status, reason);
    match framing {
        ClientFraming::Data => data_frame(&body),
        ClientFraming::ResponsesEvents => {
            let event = json!({
                "type": "response.failed",
                "response": {
                    "id": "resp_error",
                    "status": "failed",
                    "error": body.get("error").cloned().unwrap_or(Value::Null),
                },
            });
            event_frame("response.failed", &event)
        }
    }
}

/// Translate an upstream streaming response into client frames.
///
/// Frames reach `sink` as soon as each upstream chunk is parsed, so the client
/// sees output at the provider's own latency. Memory stays bounded by the sink,
/// not by the length of the completion.
pub async fn pipe_stream<S>(
    response: Response,
    target: Format,
    source: Format,
    state: &mut StreamState,
    mut sink: S,
) -> StreamSummary
where
    S: FrameSink,
{
    let framing = ClientFraming::for_format(source);
    let mut buffer = TextFrames::new(upstream_encoding(target));
    let mut summary = StreamSummary::default();
    let mut body = response.bytes_stream();
    let mut client_gone = false;
    // Set when the read ends abnormally — the total-request timeout or a transport error — rather
    // than with a clean close or an upstream terminator.
    let mut abnormal_end: Option<AbnormalEnd> = None;
    // Frames the sink accepted from upstream data, so a stream that delivered none is
    // distinguishable from one that delivered content.
    let mut delivered_frames = 0_usize;

    'outer: while let Some(chunk) = body.next().await {
        let bytes = match chunk {
            Ok(bytes) => bytes,
            Err(error) => {
                // A mid-stream transport error ends the read; frames already
                // delivered stay valid, but the missing ones are gone for good.
                abnormal_end = Some(AbnormalEnd::classify(error));
                break;
            }
        };
        for frame in buffer.push(&bytes) {
            let (flow, delivered) = emit_frame(
                frame,
                target,
                source,
                framing,
                state,
                &mut summary,
                &mut sink,
            )
            .await;
            delivered_frames += delivered;
            if flow.is_break() {
                client_gone = true;
                break 'outer;
            }
        }
    }

    if !client_gone && let Some(frame) = buffer.finish() {
        let (flow, delivered) = emit_frame(
            frame,
            target,
            source,
            framing,
            state,
            &mut summary,
            &mut sink,
        )
        .await;
        client_gone = flow.is_break();
        delivered_frames += delivered;
    }

    if !client_gone {
        if let Some(abnormal) = &abnormal_end {
            // The read ended abnormally — a total-request timeout among the causes — so everything
            // delivered above is a truncated answer, and the finalize path must not dress it up as a
            // complete one. The error frame is the same shape `error_stream_body` uses for a stream
            // that *is* an error; the caller's own terminal marker (`data: [DONE]`) still closes the
            // stream below.
            let reason = abnormal.reason();
            tracing::warn!(
                status = abnormal.status(),
                reason = %reason,
                "upstream stream ended abnormally; marking the delivered frames truncated"
            );
            summary.error = Some(reason.clone());
            summary.finish_reason = Some(TRUNCATED_FINISH_REASON.to_owned());
            if sink
                .send(truncation_frame(abnormal.status(), &reason, framing))
                .await
                .is_err()
            {
                client_gone = true;
            }
        } else if delivered_frames == 0 {
            // A 200 that closed without sending a single frame is upstream malfunctioning, not a
            // valid empty answer: a provider killed between the headers and the first frame ends the
            // read cleanly, and it used to render as a successful empty completion — finish
            // "stop", a bare terminator, usage 0. The same distinguishing terminal shapes the
            // abnormal-end path uses mark it here instead, and the log says why.
            tracing::warn!(
                status = ZERO_FRAME_STATUS,
                reason = %ZERO_FRAME_REASON,
                "upstream stream ended cleanly without delivering any frames; marking the completion failed"
            );
            summary.error = Some(ZERO_FRAME_REASON.to_owned());
            summary.finish_reason = Some(TRUNCATED_FINISH_REASON.to_owned());
            if sink
                .send(truncation_frame(
                    ZERO_FRAME_STATUS,
                    ZERO_FRAME_REASON,
                    framing,
                ))
                .await
                .is_err()
            {
                client_gone = true;
            }
        } else {
            // Some upstreams end their stream without ever saying it finished. grok.com just closes the
            // connection, so the finish reason a client waits for has to be synthesized here — after the
            // body is drained, and before the client format's own terminal frames.
            // The chunk comes back already converted into the client's shape: it is synthesized
            // OpenAI-side, so re-running the upstream translator over it would read an OpenAI chunk as a
            // grok event and produce nothing.
            for chunk in nullrouter_translate::finalize_upstream(target, source, state) {
                collect_text(&chunk, &mut summary);
                if sink.send(frame_for(&chunk, framing, source)).await.is_err() {
                    client_gone = true;
                    break;
                }
            }
        }
    }

    if !client_gone && abnormal_end.is_none() && delivered_frames > 0 {
        // Some client formats need terminal frames of their own: the Responses
        // API must close every open item and emit `response.completed`, or the
        // client waits forever. A truncated stream already carries its terminal
        // marker (`response.failed`), which `response.completed` would contradict
        // — and so does a zero-frame stream, which fails the same way.
        for chunk in nullrouter_translate::finalize_response(source, state) {
            if sink.send(frame_for(&chunk, framing, source)).await.is_err() {
                client_gone = true;
                break;
            }
        }
    }

    if !client_gone {
        let _ = sink.send(done_frame()).await;
    }

    // Translators populate state; on the pass-through path (source == target)
    // no translator runs, so values scraped from the chunks are used instead.
    summary.usage = state.usage.or(summary.usage);
    summary.finish_reason = state
        .finish_reason
        .clone()
        .or_else(|| summary.finish_reason.clone());
    // Perplexity's thread id and its finished answer, for a caller that wants to continue the
    // conversation on the next request.
    summary.upstream_thread = state.pplx_backend_uuid.clone();
    if !state.pplx_answer.is_empty() {
        summary.upstream_answer = Some(
            nullrouter_translate::response::perplexity_web_to_openai::clean(
                &state.pplx_answer,
                true,
            ),
        );
    }
    summary
}

/// Translate a binary upstream response into client frames.
///
/// Cursor's API is Connect-RPC carrying protobuf, so [`pipe_stream`] cannot serve it: that function
/// decodes each chunk as lossy UTF-8 and splits on newlines, which corrupts binary frames and finds
/// boundaries that are not there. This accumulates bytes, splits Connect frames as they complete, decodes
/// each to OpenAI chunks, and carries those on to the client's format.
///
/// Frames still reach the sink as they arrive rather than after the body is buffered, so a client sees
/// output at the provider's own latency — which upstream does not do: it buffers the whole response before
/// converting it.
pub async fn pipe_binary_stream<S>(
    response: Response,
    target: Format,
    source: Format,
    model: &str,
    state: &mut StreamState,
    mut sink: S,
) -> StreamSummary
where
    S: FrameSink,
{
    let framing = ClientFraming::for_format(source);
    let mut summary = StreamSummary::default();
    let mut pending: Vec<u8> = Vec::new();
    let mut body = response.bytes_stream();
    let mut client_gone = false;
    // Identity is fixed once so every chunk of one response shares it, the same way the translators do.
    let response_id = state
        .message_id
        .clone()
        .unwrap_or_else(|| format!("chatcmpl-{}", state.clock.now_millis()));
    state.message_id = Some(response_id.clone());
    let mut decoder = BinaryDecoder::new(target, response_id, state.clock.now_seconds(), model);

    'outer: while let Some(chunk) = body.next().await {
        let Ok(bytes) = chunk else {
            // A mid-stream transport error ends the stream; frames already delivered stay valid.
            break;
        };
        pending.extend_from_slice(&bytes);
        // Whatever is not consumed is an incomplete frame: it is kept for the next read rather than
        // discarded, since a frame does not have to arrive whole.
        let step = decoder.consume(&mut pending);
        if let Some(message) = step.fatal {
            // A failure that arrives before any content *is* the response. One that arrives after is a
            // truncation, and the text already delivered stays.
            summary.error = Some(message);
            break 'outer;
        }
        if step.stop_after {
            for chunk in nullrouter_translate::to_client(&step.chunks, source, state) {
                collect_text(&chunk, &mut summary);
                if sink.send(frame_for(&chunk, framing, source)).await.is_err() {
                    client_gone = true;
                    break;
                }
            }
            break 'outer;
        }
        for chunk in nullrouter_translate::to_client(&step.chunks, source, state) {
            collect_text(&chunk, &mut summary);
            if sink.send(frame_for(&chunk, framing, source)).await.is_err() {
                client_gone = true;
                break 'outer;
            }
        }
    }

    if !client_gone {
        for chunk in nullrouter_translate::to_client(&decoder.finish(), source, state) {
            collect_text(&chunk, &mut summary);
            if sink.send(frame_for(&chunk, framing, source)).await.is_err() {
                client_gone = true;
                break;
            }
        }
    }

    if !client_gone {
        for chunk in nullrouter_translate::finalize_response(source, state) {
            if sink.send(frame_for(&chunk, framing, source)).await.is_err() {
                client_gone = true;
                break;
            }
        }
    }

    if !client_gone {
        let _ = sink.send(done_frame()).await;
    }

    summary.finish_reason = state
        .finish_reason
        .clone()
        .or_else(|| summary.finish_reason.clone());
    summary
}

/// What one pass over the pending bytes produced.
struct BinaryStep {
    /// OpenAI-shaped chunks to relay.
    chunks: Vec<Value>,
    /// A failure that arrived before any content, which *is* the response.
    fatal: Option<String>,
    /// Whether the stream ends after these chunks — a truncating error, or the protocol's own terminator.
    stop_after: bool,
}

/// A decoder for one of the two binary upstream protocols.
///
/// The two share a shape — accumulate bytes, split frames, decode each to OpenAI chunks — and nothing else:
/// Cursor's frames are Connect-RPC carrying protobuf, Kiro's are CRC-checked `vnd.amazon.eventstream`
/// carrying JSON. Keeping them behind one enum is what lets the pump above stay single-purpose.
enum BinaryDecoder {
    Cursor(Box<crate::bespoke::cursor::response::Stream>),
    Kiro(Box<crate::bespoke::kiro::response::Stream>),
}

impl BinaryDecoder {
    fn new(target: Format, id: String, created: u64, model: &str) -> Self {
        if target == Format::Kiro {
            Self::Kiro(Box::new(crate::bespoke::kiro::response::Stream::new(
                id,
                created,
                model.to_owned(),
            )))
        } else {
            Self::Cursor(Box::new(crate::bespoke::cursor::response::Stream::new(
                id,
                created,
                model.to_owned(),
            )))
        }
    }

    /// Read every complete frame at the front of `pending`, draining what was consumed.
    #[allow(clippy::too_many_lines)]
    fn consume(&mut self, pending: &mut Vec<u8>) -> BinaryStep {
        match self {
            Self::Cursor(stream) => {
                use crate::bespoke::cursor::{protobuf, response as cursor};
                let (frames, consumed) = protobuf::frames(pending);
                pending.drain(..consumed);
                let mut chunks = Vec::new();
                for frame in &frames {
                    if frame.is_trailer() {
                        continue;
                    }
                    if let Some(error) = cursor::error_frame(&frame.payload) {
                        let (message, _rate_limited) = cursor::error_detail(&error);
                        return BinaryStep {
                            chunks,
                            fatal: (!stream.has_content()).then_some(message),
                            stop_after: true,
                        };
                    }
                    // ChatService first, and the order is load-bearing. The two schemas collide on
                    // field 2: it is `StreamUnifiedChatResponse` here and `exec_request` on
                    // AgentService. Reading an AgentService schema over a ChatService frame turns
                    // every text delta into an "unsupported IDE tool" refusal, which is exactly the
                    // regression this ordering exists to prevent. ChatService decode of an
                    // AgentService frame is the safe direction: field 1 there is a tool call that
                    // fails to parse, so it yields the default and falls through.
                    let decoded = cursor::decode_frame(&frame.payload);
                    if decoded != cursor::Decoded::default() {
                        chunks.extend(stream.push(&decoded));
                        continue;
                    }
                    for event in crate::bespoke::cursor::agent::decode_payload(&frame.payload) {
                        match event {
                            crate::bespoke::cursor::agent::Event::Text(text) => {
                                let decoded = cursor::Decoded {
                                    text: Some(text),
                                    ..cursor::Decoded::default()
                                };
                                chunks.extend(stream.push(&decoded));
                            }
                            crate::bespoke::cursor::agent::Event::Done => {
                                chunks.extend(stream.finish());
                                return BinaryStep {
                                    chunks,
                                    fatal: None,
                                    stop_after: true,
                                };
                            }
                            crate::bespoke::cursor::agent::Event::RequestContext => {
                                tracing::debug!(
                                    "cursor AgentService asked for RequestContext on a \
                                     request/response stream; the empty ack cannot be written back"
                                );
                            }
                            crate::bespoke::cursor::agent::Event::UnsupportedExec => {
                                return BinaryStep {
                                    chunks,
                                    fatal: Some(
                                        "Cursor AgentService requested an unsupported IDE tool"
                                            .to_owned(),
                                    ),
                                    stop_after: true,
                                };
                            }
                        }
                    }
                }
                BinaryStep {
                    chunks,
                    fatal: None,
                    stop_after: false,
                }
            }
            Self::Kiro(stream) => {
                use crate::bespoke::kiro::{eventstream, response as kiro};
                let mut chunks = Vec::new();
                loop {
                    match eventstream::read_frame(pending) {
                        eventstream::Read::Incomplete => {
                            return BinaryStep {
                                chunks,
                                fatal: None,
                                stop_after: false,
                            };
                        }
                        // A CRC or bounds failure means the length fields cannot be trusted, so there is no
                        // safe offset to resume from. The stream ends rather than guessing one.
                        eventstream::Read::Failed(error) => {
                            let message = error.to_string();
                            return BinaryStep {
                                chunks,
                                fatal: (!stream.has_content()).then_some(message),
                                stop_after: true,
                            };
                        }
                        eventstream::Read::Frame(frame, consumed) => {
                            pending.drain(..consumed);
                            let decoded = kiro::decode(&frame);
                            if let Some(exception) = decoded.exception.clone() {
                                return BinaryStep {
                                    chunks,
                                    fatal: (!stream.has_content()).then_some(exception),
                                    stop_after: true,
                                };
                            }
                            if decoded == kiro::Decoded::default() {
                                continue;
                            }
                            chunks.extend(stream.push(&decoded));
                        }
                    }
                }
            }
        }
    }

    /// The terminal chunks.
    fn finish(&mut self) -> Vec<Value> {
        match self {
            Self::Cursor(stream) => stream.finish(),
            Self::Kiro(stream) => stream.finish(),
        }
    }
}

/// Drain a binary upstream body, handing decoded OpenAI chunks to `take`.
///
/// Shared with the streaming path in spirit but not in code: this one has no sink and no client format,
/// because the caller is assembling a single JSON response rather than relaying frames. Returns why the
/// read ended abnormally, so the caller can mark the collapsed answer truncated instead of complete; a
/// clean close or a terminator the decoder itself acknowledged is not abnormal.
async fn collapse_binary_body<B, C, F>(
    body: &mut B,
    target: Format,
    model: &str,
    state: &mut StreamState,
    take: &mut F,
) -> Option<AbnormalEnd>
where
    B: futures_util::Stream<Item = reqwest::Result<C>> + Unpin,
    C: AsRef<[u8]>,
    F: FnMut(Vec<Value>),
{
    let response_id = state
        .message_id
        .clone()
        .unwrap_or_else(|| format!("chatcmpl-{}", state.clock.now_millis()));
    state.message_id = Some(response_id.clone());
    let mut decoder = BinaryDecoder::new(target, response_id, state.clock.now_seconds(), model);
    let mut pending: Vec<u8> = Vec::new();

    while let Some(chunk) = body.next().await {
        let bytes = match chunk {
            Ok(bytes) => bytes,
            Err(error) => {
                // The read died mid-stream: whatever was decoded above is a
                // truncated answer. The decoder's own finish still closes the
                // open items it has, and the caller marks the result truncated.
                let abnormal = AbnormalEnd::classify(error);
                take(decoder.finish());
                return Some(abnormal);
            }
        };
        pending.extend_from_slice(bytes.as_ref());
        let step = decoder.consume(&mut pending);
        take(step.chunks);
        if step.stop_after {
            break;
        }
    }
    take(decoder.finish());
    None
}

/// Whether stream consumption should continue.
enum Flow {
    Continue,
    Break,
}

impl Flow {
    const fn is_break(&self) -> bool {
        matches!(self, Self::Break)
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "threads the full per-frame translation context; splitting it would only move the arguments into a struct used once"
)]
async fn emit_frame<S>(
    frame: Frame,
    target: Format,
    source: Format,
    framing: ClientFraming,
    state: &mut StreamState,
    summary: &mut StreamSummary,
    sink: &mut S,
) -> (Flow, usize)
where
    S: FrameSink,
{
    // Upstream's terminator is replaced by ours after translation completes.
    let Frame::Data(payload) = frame else {
        return (Flow::Continue, 0);
    };

    // Translation is synchronous, so the borrow of `state` ends before the await.
    let translated = translate_response(target, source, &payload, state);
    let mut delivered = 0_usize;
    for chunk in translated {
        collect_text(&chunk, summary);
        if sink.send(frame_for(&chunk, framing, source)).await.is_err() {
            return (Flow::Break, delivered);
        }
        delivered += 1;
    }
    (Flow::Continue, delivered)
}

/// Accumulate text, usage, and finish reason for logging, across both client
/// shapes.
///
/// Usage and finish reason are read here so the pass-through path (where no
/// translator runs and therefore nothing writes to `StreamState`) still reports
/// a complete summary.
fn collect_text(chunk: &Value, summary: &mut StreamSummary) {
    if let Some(content) = chunk
        .pointer("/choices/0/delta/content")
        .and_then(Value::as_str)
    {
        summary.text.push_str(content);
    } else if chunk.get("type").and_then(Value::as_str) == Some("content_block_delta")
        && let Some(text) = chunk.pointer("/delta/text").and_then(Value::as_str)
    {
        summary.text.push_str(text);
    }

    if let Some(reason) = chunk
        .pointer("/choices/0/finish_reason")
        .and_then(Value::as_str)
        .filter(|reason| !reason.is_empty())
    {
        summary.finish_reason = Some(reason.to_owned());
    }
    if let Some(usage) = chunk.get("usage").filter(|usage| usage.is_object()) {
        summary.usage = Some(usage_from_openai(usage));
    }
}

/// Read an OpenAI-shaped `usage` object back into token counts.
fn usage_from_openai(usage: &Value) -> nullrouter_translate::Usage {
    let read = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
    let detail = |parent: &str, key: &str| {
        usage
            .get(parent)
            .and_then(|details| details.get(key))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    nullrouter_translate::Usage {
        prompt_tokens: read("prompt_tokens"),
        completion_tokens: read("completion_tokens"),
        total_tokens: read("total_tokens"),
        cached_tokens: detail("prompt_tokens_details", "cached_tokens"),
        cache_creation_tokens: detail("prompt_tokens_details", "cache_creation_tokens"),
        reasoning_tokens: detail("completion_tokens_details", "reasoning_tokens"),
    }
}

/// Present a single whole-body JSON response as client stream frames.
///
/// Some providers choose the response shape per route: ML.ai's `complete` and `commit-message`
/// endpoints answer with one JSON document while `edit` sends SSE. When a client asked for a
/// stream, that document still needs the usual chunk framing and terminal events, so it is read in
/// full, translated once, and re-serialized exactly like a streamed chunk would be.
pub async fn pipe_json_as_stream<S>(
    response: Response,
    target: Format,
    source: Format,
    state: &mut StreamState,
    mut sink: S,
) -> StreamSummary
where
    S: FrameSink,
{
    let framing = ClientFraming::for_format(source);
    let mut summary = StreamSummary::default();
    let Ok(bytes) = response.bytes().await else {
        return summary;
    };
    let Ok(raw) = serde_json::from_slice::<Value>(&bytes) else {
        return summary;
    };

    for chunk in translate_response(target, source, &raw, state) {
        collect_text(&chunk, &mut summary);
        if sink.send(frame_for(&chunk, framing, source)).await.is_err() {
            return summary;
        }
    }
    for chunk in nullrouter_translate::finalize_upstream(target, source, state) {
        collect_text(&chunk, &mut summary);
        if sink.send(frame_for(&chunk, framing, source)).await.is_err() {
            return summary;
        }
    }
    for chunk in nullrouter_translate::finalize_response(source, state) {
        if sink.send(frame_for(&chunk, framing, source)).await.is_err() {
            return summary;
        }
    }
    summary
}

/// Collapse an upstream stream into a single non-streaming JSON body.
///
/// Used when a provider forces streaming but the client asked for JSON
/// (upstream `handleForcedSSEToJson`).
pub async fn collapse_stream_to_json(
    response: Response,
    target: Format,
    model: &str,
    state: &mut StreamState,
) -> Value {
    let mut body = response.bytes_stream();
    // Set when the read ends abnormally rather than with a clean close or an upstream terminator:
    // the collapsed answer is truncated, and must not read as a complete one.
    let mut abnormal_end: Option<AbnormalEnd> = None;

    let mut text = String::new();
    let mut reasoning = String::new();
    let mut tool_calls: Vec<Value> = Vec::new();
    let mut finish_reason: Option<String> = None;
    // Scraped from the chunks so the pass-through path still reports usage.
    let mut scraped_usage: Option<nullrouter_translate::Usage> = None;

    let mut take = |chunks: Vec<Value>| {
        for chunk in chunks {
            let delta = chunk.pointer("/choices/0/delta");
            if let Some(content) = delta
                .and_then(|delta| delta.get("content"))
                .and_then(Value::as_str)
            {
                text.push_str(content);
            }
            if let Some(thought) = delta
                .and_then(|delta| delta.get("reasoning_content"))
                .and_then(Value::as_str)
            {
                reasoning.push_str(thought);
            }
            if let Some(calls) = delta
                .and_then(|delta| delta.get("tool_calls"))
                .and_then(Value::as_array)
            {
                merge_tool_calls(&mut tool_calls, calls);
            }
            if let Some(reason) = chunk
                .pointer("/choices/0/finish_reason")
                .and_then(Value::as_str)
            {
                finish_reason = Some(reason.to_owned());
            }
            if let Some(usage) = chunk.get("usage").filter(|usage| usage.is_object()) {
                scraped_usage = Some(usage_from_openai(usage));
            }
        }
    };

    if matches!(target, Format::Cursor | Format::Kiro) {
        // A binary upstream has no lines to parse. Its frames are decoded to OpenAI chunks directly, so
        // they are taken as they are rather than run through a translator that has no arm for this format.
        abnormal_end = collapse_binary_body(&mut body, target, model, state, &mut take).await;
    } else {
        let mut buffer = TextFrames::new(upstream_encoding(target));
        while let Some(chunk) = body.next().await {
            let bytes = match chunk {
                Ok(bytes) => bytes,
                Err(error) => {
                    // The read died mid-stream: whatever was collapsed above
                    // is a truncated answer.
                    abnormal_end = Some(AbnormalEnd::classify(error));
                    break;
                }
            };
            for frame in buffer.push(&bytes) {
                if let Frame::Data(payload) = frame {
                    // Always pivot to OpenAI: the JSON envelope below is OpenAI-shaped.
                    take(translate_response(target, Format::OpenAi, &payload, state));
                }
            }
        }
        if let Some(Frame::Data(payload)) = buffer.finish() {
            take(translate_response(target, Format::OpenAi, &payload, state));
        }
    }

    if let Some(abnormal) = &abnormal_end {
        // The read died mid-stream: the answer assembled above is truncated, and the log must say
        // so rather than leave it reading as a complete one.
        let reason = abnormal.reason();
        tracing::warn!(
            status = abnormal.status(),
            reason = %reason,
            "upstream stream ended abnormally; the collapsed answer is truncated"
        );
    }

    let mut message = json!({ "role": "assistant", "content": text });
    if let Some(object) = message.as_object_mut() {
        if !reasoning.is_empty() {
            object.insert("reasoning_content".to_owned(), json!(reasoning));
        }
        if !tool_calls.is_empty() {
            object.insert("tool_calls".to_owned(), Value::Array(tool_calls.clone()));
        }
    }

    // An upstream that stated a finish reason before the read died had finished the content — only
    // trailing frames were lost, so its reason stays honest. One that never got there never finished:
    // a synthesized "stop" would present the truncation as a complete answer.
    let resolved_finish = if abnormal_end.is_some() {
        finish_reason
            .clone()
            .unwrap_or_else(|| TRUNCATED_FINISH_REASON.to_owned())
    } else {
        finish_reason.unwrap_or_else(|| {
            if tool_calls.is_empty() {
                "stop".to_owned()
            } else {
                "tool_calls".to_owned()
            }
        })
    };

    let mut envelope = json!({
        "id": format!("chatcmpl-{}", state.message_id.clone().unwrap_or_default()),
        "object": "chat.completion",
        "created": state.clock.now_seconds(),
        "model": model,
        "choices": [{ "index": 0, "message": message, "finish_reason": resolved_finish }],
    });
    if let Some(usage) = state.usage.or(scraped_usage)
        && let Some(object) = envelope.as_object_mut()
    {
        object.insert("usage".to_owned(), usage.to_value());
    }
    envelope
}

/// Merge streamed tool-call deltas into complete calls, keyed by index.
fn merge_tool_calls(accumulated: &mut Vec<Value>, deltas: &[Value]) {
    for delta in deltas {
        let index = delta.get("index").and_then(Value::as_u64).unwrap_or(0);
        let position = accumulated
            .iter()
            .position(|call| call.get("index").and_then(Value::as_u64) == Some(index));

        let Some(position) = position else {
            accumulated.push(delta.clone());
            continue;
        };
        let Some(existing) = accumulated.get_mut(position) else {
            continue;
        };

        let fragment = delta
            .pointer("/function/arguments")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !fragment.is_empty() {
            // An absent `arguments` counts as empty, so a fragment is never
            // dropped just because the opening delta omitted the field.
            let existing_arguments = existing
                .pointer("/function/arguments")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let combined = format!("{existing_arguments}{fragment}");
            if let Some(function) = existing.get_mut("function").and_then(Value::as_object_mut) {
                function.insert("arguments".to_owned(), json!(combined));
            }
        }
        // A later delta may be the first to carry the name.
        if let Some(name) = delta.pointer("/function/name").and_then(Value::as_str)
            && let Some(function) = existing.get_mut("function").and_then(Value::as_object_mut)
        {
            let missing = function
                .get("name")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty);
            if missing {
                function.insert("name".to_owned(), json!(name));
            }
        }
    }
}

/// An error rendered as a single client frame plus a terminator.
pub fn error_stream_body(status: u16, message: &str, source: Format) -> String {
    let body = build_error_body(status, message);
    match ClientFraming::for_format(source) {
        ClientFraming::Data => format!("{}{}", data_frame(&body), done_frame()),
        ClientFraming::ResponsesEvents => {
            let event = json!({
                "type": "response.failed",
                "response": {
                    "id": "resp_error",
                    "status": "failed",
                    "error": body.get("error").cloned().unwrap_or(Value::Null),
                },
            });
            format!("{}{}", event_frame("response.failed", &event), done_frame())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ByteLines, ClientFraming, TRUNCATED_FINISH_REASON, ZERO_FRAME_REASON,
        collapse_stream_to_json, error_stream_body, frame_for, merge_tool_calls, pipe_stream,
        truncation_frame, upstream_encoding,
    };
    use nullrouter_providers::Format;
    use nullrouter_translate::StreamState;
    use nullrouter_translate::sse::{Encoding, Frame, parse_line};
    use nullrouter_translate::state::Clock;
    use serde_json::{Value, json};

    #[test]
    fn framing_follows_the_client_format() {
        assert_eq!(
            ClientFraming::for_format(Format::OpenAi),
            ClientFraming::Data
        );
        assert_eq!(
            ClientFraming::for_format(Format::Claude),
            ClientFraming::Data
        );
        assert_eq!(
            ClientFraming::for_format(Format::OpenAiResponses),
            ClientFraming::ResponsesEvents
        );
    }

    #[test]
    fn claude_clients_get_named_events() {
        let chunk = json!({ "type": "message_start", "message": {} });
        let frame = frame_for(&chunk, ClientFraming::Data, Format::Claude);
        assert!(
            frame.starts_with("event: message_start\ndata: {"),
            "got {frame}"
        );
    }

    #[test]
    fn openai_clients_get_plain_data_frames() {
        let chunk = json!({ "id": "chatcmpl-1", "choices": [] });
        let frame = frame_for(&chunk, ClientFraming::Data, Format::OpenAi);
        assert!(frame.starts_with("data: {"), "got {frame}");
        assert!(frame.ends_with("\n\n"));
    }

    #[test]
    fn ollama_upstream_is_ndjson() {
        assert_eq!(upstream_encoding(Format::Ollama), Encoding::Ndjson);
        assert_eq!(upstream_encoding(Format::OpenAi), Encoding::Sse);

        let mut buffer = super::TextFrames::new(upstream_encoding(Format::Ollama));
        let mut records = Vec::new();
        for byte in "{\"text\":\"🌍\"}\r\n{\"n\":2}\n{\"done\":true}"
            .as_bytes()
            .chunks(1)
        {
            records.extend(buffer.push(byte));
        }
        assert_eq!(
            records,
            [
                Frame::Data(json!({"text": "🌍"})),
                Frame::Data(json!({"n": 2}))
            ]
        );
        assert_eq!(buffer.finish(), Some(Frame::Data(json!({"done": true}))));
    }

    #[test]
    fn error_streams_terminate_with_done() {
        let body = error_stream_body(429, "slow down", Format::OpenAi);
        assert!(body.contains("rate_limit_error"), "got {body}");
        assert!(body.ends_with("data: [DONE]\n\n"));

        let responses = error_stream_body(429, "slow down", Format::OpenAiResponses);
        assert!(
            responses.starts_with("event: response.failed"),
            "got {responses}"
        );
        assert!(responses.ends_with("data: [DONE]\n\n"));
    }

    #[test]
    fn tool_call_deltas_merge_by_index() {
        let mut accumulated: Vec<Value> = Vec::new();
        merge_tool_calls(
            &mut accumulated,
            &[json!({
                "index": 0,
                "id": "call_1",
                "function": { "name": "Read", "arguments": "{\"a\"" },
            })],
        );
        merge_tool_calls(
            &mut accumulated,
            &[json!({ "index": 0, "function": { "arguments": ":1}" } })],
        );

        assert_eq!(accumulated.len(), 1);
        assert_eq!(
            accumulated
                .first()
                .and_then(|call| call.pointer("/function/arguments")),
            Some(&json!("{\"a\":1}"))
        );
        assert_eq!(
            accumulated
                .first()
                .and_then(|call| call.pointer("/function/name")),
            Some(&json!("Read"))
        );
    }

    #[test]
    fn tool_call_names_arriving_late_are_filled_in() {
        let mut accumulated: Vec<Value> = Vec::new();
        merge_tool_calls(
            &mut accumulated,
            &[json!({ "index": 0, "id": "c", "function": { "name": "", "arguments": "" } })],
        );
        merge_tool_calls(
            &mut accumulated,
            &[json!({ "index": 0, "function": { "name": "Write" } })],
        );
        assert_eq!(
            accumulated
                .first()
                .and_then(|call| call.pointer("/function/name")),
            Some(&json!("Write"))
        );
    }

    #[test]
    fn separate_indices_stay_separate() {
        let mut accumulated: Vec<Value> = Vec::new();
        merge_tool_calls(
            &mut accumulated,
            &[
                json!({ "index": 0, "id": "a", "function": { "name": "A", "arguments": "{}" } }),
                json!({ "index": 1, "id": "b", "function": { "name": "B", "arguments": "{}" } }),
            ],
        );
        assert_eq!(accumulated.len(), 2);
    }

    #[test]
    fn a_codepoint_split_across_chunks_round_trips_intact() {
        // U3: the per-chunk `from_utf8_lossy` this buffer replaced turned each orphaned half of a
        // multi-byte codepoint into U+FFFD, permanently, whenever TCP split one across chunks. Bytes
        // are held until the line completes, so every byte split — mid-codepoint ones included —
        // must decode to the same line. The three- and four-byte codepoints cover CJK and emoji.
        let line = "data: {\"t\":\"世→界 emoji 🌍\"}\n";
        let bytes = line.as_bytes();
        for split in 1..bytes.len() {
            let mut buffer = ByteLines::new(Encoding::Sse);
            let mut lines = buffer.push(bytes.get(..split).unwrap_or_default());
            lines.extend(buffer.push(bytes.get(split..).unwrap_or_default()));
            assert_eq!(
                lines.len(),
                1,
                "split at byte {split} changed the line count"
            );
            assert_eq!(
                lines
                    .first()
                    .and_then(|line| parse_line(line, Encoding::Sse)),
                Some(Frame::Data(json!({ "t": "世→界 emoji 🌍" }))),
                "split at byte {split} corrupted the codepoints"
            );
        }
    }

    #[test]
    fn a_partial_tail_stays_buffered_until_the_line_completes() {
        // The orphaned half of a split codepoint has nothing to heal it until the rest of the line
        // arrives: it must stay buffered as raw bytes, not become a replacement character the moment
        // the chunk that carried it ends. At stream end an unterminated tail is converted as-is — its
        // bytes could not be healed by a terminator that never arrived.
        let mut buffer = ByteLines::new(Encoding::Sse);
        assert!(
            buffer.push("data: {\"t\":\"世界\"".as_bytes()).is_empty(),
            "the line is not terminated yet"
        );

        let lines = buffer.push(b"}\ndata: [DONE]\n");
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines
                .first()
                .and_then(|line| parse_line(line, Encoding::Sse)),
            Some(Frame::Data(json!({ "t": "世界" }))),
        );

        let mut tail = ByteLines::new(Encoding::Sse);
        assert!(tail.push(b"data: [DO").is_empty());
        assert_eq!(tail.flush().as_deref(), Some("data: [DO"));
        assert_eq!(tail.flush(), None, "a blank tail flushes to nothing");
    }

    /// A loopback server that answers one SSE request, then either holds the connection open (a
    /// client total-request timeout fires while the body is still being read — the exact kill
    /// `executor.rs` `.timeout(timeout)` produces) or closes it cleanly (EOF ends the read).
    ///
    /// Hand-rolled like `tests/mock_upstream.rs`, but here: the abnormal read must be a real
    /// `reqwest::Error`, and `reqwest::Error` has no public constructor, so a stream error cannot be
    /// fabricated without the client's own machinery.
    fn stalled_sse_server(hold: bool, body: &[u8]) -> std::net::SocketAddr {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("loopback bind");
        let addr = listener.local_addr().expect("local addr");
        let body = body.to_vec();
        std::thread::spawn(move || {
            use std::io::{Read as _, Write as _};
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            // Consume the request head before answering: closing a socket with unread inbound data
            // sends RST, which would mask a clean close as a transport error.
            let mut head = Vec::new();
            let mut scratch = [0_u8; 512];
            while !head.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut scratch) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => head.extend_from_slice(scratch.get(..read).unwrap_or_default()),
                }
            }
            let headers =
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
            if stream.write_all(headers).is_err() || stream.write_all(&body).is_err() {
                return;
            }
            let _ = stream.flush();
            if hold {
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
            // Dropping the stream closes it cleanly: EOF ends the read, no error.
        });
        addr
    }

    async fn response_for(addr: std::net::SocketAddr, timeout_ms: u64) -> reqwest::Response {
        reqwest::Client::new()
            .get(format!("http://{addr}/"))
            .timeout(std::time::Duration::from_millis(timeout_ms))
            .send()
            .await
            .expect("connected")
    }

    #[tokio::test]
    async fn sse_framing_relays_one_joined_event_per_blank_line() {
        let payload = json!({ "choices": [{ "delta": { "content": "🌍" } }] });
        for ending in ["\n", "\r\n", "\r"] {
            let body = [
                "\u{feff}data: {\"choices\":",
                ": keep-alive",
                "id: 17",
                "retry: 1000",
                "event: delta",
                "data:[{\"delta\":{\"content\":\"🌍\"}}]}",
                "",
                // Without the required joining newline these would form a valid number, 12.
                "data: {\"n\":1",
                "data:2}",
                "",
                // Two complete values in one event are not two JSON events.
                "data: {}",
                "data: {}",
                "",
                // EOF is not an SSE event delimiter.
                "data: {}",
            ]
            .join(ending);
            let response = response_for(stalled_sse_server(false, body.as_bytes()), 5_000).await;
            let mut frames = Vec::new();
            let summary = pipe_stream(
                response,
                Format::OpenAi,
                Format::OpenAi,
                &mut StreamState::new(Clock::System),
                |frame| {
                    frames.push(frame);
                    Ok(())
                },
            )
            .await;
            assert_eq!(summary.text, "🌍", "line ending {ending:?}");
            assert_eq!(
                frames,
                [
                    format!("data: {payload}\n\n"),
                    "data: [DONE]\n\n".to_owned()
                ]
            );
        }
    }

    #[tokio::test]
    async fn sse_framing_collapses_a_multiline_event() {
        let body = b"data: {\"choices\":[\rdata: {\"delta\":{\"content\":\"hello\"}}]}\r\r";
        let response = response_for(stalled_sse_server(false, body), 5_000).await;
        let value = collapse_stream_to_json(
            response,
            Format::OpenAi,
            "test-model",
            &mut StreamState::new(Clock::System),
        )
        .await;
        assert_eq!(
            value.pointer("/choices/0/message/content"),
            Some(&json!("hello"))
        );
    }

    #[test]
    fn sse_framing_preserves_lines_across_single_byte_reads() {
        let mut buffer = ByteLines::new(Encoding::Sse);
        let lines: Vec<_> = "data: 世界\r\ndata: 🌍\r\r"
            .as_bytes()
            .chunks(1)
            .flat_map(|byte| buffer.push(byte))
            .collect();
        assert_eq!(lines, ["data: 世界", "data: 🌍", ""]);
    }

    #[tokio::test]
    async fn a_timeout_killed_stream_reads_as_truncated_not_complete() {
        // U4: the total-request timeout that `executor.rs` puts on every request kills the read
        // mid-body, and the stream used to close with a synthesized finish — a truncated answer
        // indistinguishable from a complete one. The truncation must be stated: an error frame in
        // the client stream, an error finish reason in the summary, and the reason in the log.
        let addr = stalled_sse_server(
            true,
            b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"}}]}\n\n",
        );
        let response = response_for(addr, 250).await;
        let mut state = StreamState::new(Clock::System);
        let mut frames = Vec::new();
        let summary = pipe_stream(
            response,
            Format::OpenAi,
            Format::OpenAi,
            &mut state,
            |frame| {
                frames.push(frame);
                Ok(())
            },
        )
        .await;

        assert_eq!(
            summary.finish_reason.as_deref(),
            Some(TRUNCATED_FINISH_REASON)
        );
        let reason = summary.error.as_deref().expect("truncation is stated");
        assert!(reason.contains("timeout"), "got {reason}");

        // The partial frame got through, then the error frame, then the terminator.
        assert_eq!(frames.len(), 3, "got {frames:?}");
        assert!(
            frames
                .first()
                .is_some_and(|frame| frame.contains("partial")),
            "the delivered frames stay: got {frames:?}"
        );
        assert!(
            frames
                .get(1)
                .is_some_and(|frame| frame.starts_with("data: {\"error\"")),
            "the terminal marker is an error frame, not a finish: got {frames:?}"
        );
        assert_eq!(frames.get(2).map(String::as_str), Some("data: [DONE]\n\n"));
    }

    #[tokio::test]
    async fn a_clean_close_never_reads_as_truncated() {
        // The control for the fix: an upstream that ends its body without ever saying it finished
        // (grok.com just closes) is a complete answer, not a truncated one — no error frame, no
        // error finish reason, and the synthesized finish machinery still runs.
        let addr = stalled_sse_server(
            false,
            b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"full\"}}]}\n\n",
        );
        let response = response_for(addr, 5_000).await;
        let mut state = StreamState::new(Clock::System);
        let mut frames = Vec::new();
        let summary = pipe_stream(
            response,
            Format::OpenAi,
            Format::OpenAi,
            &mut state,
            |frame| {
                frames.push(frame);
                Ok(())
            },
        )
        .await;

        assert!(summary.error.is_none(), "got {:?}", summary.error);
        assert_ne!(
            summary.finish_reason.as_deref(),
            Some(TRUNCATED_FINISH_REASON)
        );
        assert!(
            frames
                .iter()
                .all(|frame| !frame.starts_with("data: {\"error\"")),
            "got {frames:?}"
        );
        assert_eq!(frames.last().map(String::as_str), Some("data: [DONE]\n\n"));
    }

    #[tokio::test]
    async fn a_stream_that_closes_without_any_frames_fails_instead_of_reading_empty() {
        // U8: a 200 stream that closed without ever sending a data frame used to render as a
        // successful empty completion — finish "stop", a bare `data: [DONE]`, usage 0. An upstream
        // malfunction must be distinguishable: the error state with a clear reason, the same
        // terminal error shapes the abnormal-end path uses, and the finish reason that says so.
        let addr = stalled_sse_server(false, b"");
        let response = response_for(addr, 5_000).await;
        let mut state = StreamState::new(Clock::System);
        let mut frames = Vec::new();
        let summary = pipe_stream(
            response,
            Format::OpenAi,
            Format::OpenAi,
            &mut state,
            |frame| {
                frames.push(frame);
                Ok(())
            },
        )
        .await;

        assert_eq!(summary.error.as_deref(), Some(ZERO_FRAME_REASON));
        assert_eq!(
            summary.finish_reason.as_deref(),
            Some(TRUNCATED_FINISH_REASON)
        );
        assert!(summary.text.is_empty(), "no content was delivered");

        // The error frame stands where the synthesized finish chunk used to, and the
        // terminator still closes the stream.
        assert_eq!(frames.len(), 2, "got {frames:?}");
        let error_frame = frames.first().expect("the error frame");
        assert!(
            error_frame.starts_with("data: {\"error\""),
            "the terminal marker is an error frame, not a finish: got {frames:?}"
        );
        assert!(error_frame.contains(ZERO_FRAME_REASON), "got {error_frame}");
        assert_eq!(frames.get(1).map(String::as_str), Some("data: [DONE]\n\n"));
    }

    #[tokio::test]
    async fn a_zero_frame_responses_stream_fails_with_response_failed() {
        // The same zero-frame stream in the Responses shape: the distinguishing terminal event is
        // `response.failed`, whose alternative (`response.completed`) would read as a complete
        // answer.
        let addr = stalled_sse_server(false, b"");
        let response = response_for(addr, 5_000).await;
        let mut state = StreamState::new(Clock::System);
        let mut frames = Vec::new();
        let summary = pipe_stream(
            response,
            Format::OpenAi,
            Format::OpenAiResponses,
            &mut state,
            |frame| {
                frames.push(frame);
                Ok(())
            },
        )
        .await;

        assert_eq!(summary.error.as_deref(), Some(ZERO_FRAME_REASON));
        assert_eq!(frames.len(), 2, "got {frames:?}");
        assert!(
            frames
                .first()
                .is_some_and(|frame| frame.starts_with("event: response.failed")),
            "got {frames:?}"
        );
        assert_eq!(frames.last().map(String::as_str), Some("data: [DONE]\n\n"));
    }

    #[tokio::test]
    async fn a_collapsed_answer_from_a_killed_stream_carries_an_error_finish() {
        // The collapse path has the same lie: a stream killed mid-body used to close with the
        // synthesized "stop". The envelope must say the answer is truncated, and the partial
        // answer is still delivered inside it.
        let addr = stalled_sse_server(
            true,
            b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"}}]}\n\n",
        );
        let response = response_for(addr, 250).await;
        let mut state = StreamState::new(Clock::System);
        let value =
            collapse_stream_to_json(response, Format::OpenAi, "test-model", &mut state).await;

        assert_eq!(
            value
                .pointer("/choices/0/finish_reason")
                .and_then(Value::as_str),
            Some(TRUNCATED_FINISH_REASON)
        );
        assert_eq!(
            value
                .pointer("/choices/0/message/content")
                .and_then(Value::as_str),
            Some("partial"),
            "the partial answer is still delivered"
        );
    }

    #[tokio::test]
    async fn a_finish_stated_before_the_kill_stays_in_a_collapsed_answer() {
        // An upstream that stated its finish reason before the read died had finished the content:
        // only trailing frames were lost, so the scraped reason stays and the truncation must not
        // turn a complete answer into an error.
        let addr = stalled_sse_server(
            true,
            b"data: {\"choices\":[{\"index\":0,\"finish_reason\":\"stop\"}]}\n\n",
        );
        let response = response_for(addr, 250).await;
        let mut state = StreamState::new(Clock::System);
        let value =
            collapse_stream_to_json(response, Format::OpenAi, "test-model", &mut state).await;

        assert_eq!(
            value
                .pointer("/choices/0/finish_reason")
                .and_then(Value::as_str),
            Some("stop")
        );
    }

    #[test]
    fn a_truncation_frame_is_distinguishable_from_a_finish() {
        // The terminal marker a truncated stream gets, in both client shapes: an OpenAI error object
        // — the shape OpenAI itself streams for mid-stream failures, which clients surface as an
        // error — and a `response.failed` event, whose alternative (`response.completed`) would read
        // as a complete answer. No terminator: the caller adds its own `data: [DONE]`.
        let data = truncation_frame(504, "killed by the timeout", ClientFraming::Data);
        assert!(data.starts_with("data: {\"error\""), "got {data}");
        assert!(data.contains("killed by the timeout"), "got {data}");
        assert!(!data.contains("[DONE]"), "got {data}");

        let responses =
            truncation_frame(504, "killed by the timeout", ClientFraming::ResponsesEvents);
        assert!(
            responses.starts_with("event: response.failed"),
            "got {responses}"
        );
        assert!(
            responses.contains("killed by the timeout"),
            "got {responses}"
        );
        assert!(!responses.contains("[DONE]"), "got {responses}");
    }
}
