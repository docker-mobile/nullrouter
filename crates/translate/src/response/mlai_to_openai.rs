//! ML.ai IDE quick-route responses -> OpenAI `chat.completion.chunk` stream.
//!
//! The `edit` route emits Server-Sent Events with named events (`delta`, `done`) and a JSON
//! payload of `{"text": "..."}`; the framing layer strips the event name before this translator
//! sees a line. `complete` and `commit-message` answer with one JSON document instead —
//! `{items:[{text,...}]}` and `{message}` respectively — which arrives as a single frame when a
//! client asked for a stream. All three shapes are reduced to the same answer text here.
//!
//! Duplicate suppression is based on the text itself: the terminal `done` event repeats the whole
//! answer, and appending it would send every reply twice.

use serde_json::{Value, json};

use crate::concerns::{ChunkMeta, build_chunk};
use crate::state::StreamState;

fn chunk_meta(state: &StreamState) -> ChunkMeta {
    ChunkMeta {
        id: state
            .message_id
            .clone()
            .unwrap_or_else(|| format!("chatcmpl-mlai-{}", state.clock.now_millis())),
        created: state
            .mlai_created
            .unwrap_or_else(|| state.clock.now_seconds()),
        model: state.model.clone().unwrap_or_default(),
    }
}

/// The answer text carried by any ML.ai quick-route payload.
///
/// `edit` sends `{"text": ...}` deltas, `complete` sends `{"items": [{"text": ..., "kind":
/// "inline"}]}` (or `{"items": [], "superseded": true}` when a newer request won), and
/// `commit-message` sends `{"message": ...}`. A single extractor keeps the streaming and
/// whole-body translation paths from disagreeing about what the provider actually said.
pub fn payload_text(raw: &Value) -> Option<String> {
    if let Some(text) = raw.get("text").and_then(Value::as_str) {
        return Some(text.to_owned());
    }
    if let Some(items) = raw.get("items").and_then(Value::as_array) {
        let mut text = String::new();
        for item in items {
            if let Some(part) = item.get("text").and_then(Value::as_str) {
                text.push_str(part);
            }
        }
        return Some(text);
    }
    raw.get("message")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// Translate one ML.ai response frame into zero or more OpenAI chunks.
pub fn translate(raw: &Value, state: &mut StreamState) -> Vec<Value> {
    if !raw.is_object() {
        return Vec::new();
    }
    if state.message_id.is_none() {
        state.message_id = Some(format!("chatcmpl-mlai-{}", state.clock.now_millis()));
        state.mlai_created = Some(state.clock.now_seconds());
    }

    if let Some(error) = raw.get("error") {
        let message = error
            .as_str()
            .map(str::to_owned)
            .or_else(|| {
                error
                    .get("message")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "ML.ai error".to_owned());
        state.finish_reason = Some("stop".to_owned());
        return vec![build_chunk(
            &chunk_meta(state),
            json!({ "content": format!("[Error: {message}]") }),
            Some("stop"),
        )];
    }

    let Some(text) = payload_text(raw) else {
        return Vec::new();
    };
    if text.is_empty() {
        return Vec::new();
    }

    // A delta extends what was already sent; the terminal event repeats it verbatim. Treat a
    // payload that is a prefix of the accumulated answer as a replay and drop it. The same rule
    // covers a JSON route whose whole answer happens to repeat an earlier payload.
    if text.starts_with(&state.mlai_emitted) {
        let remainder = text.get(state.mlai_emitted.len()..).unwrap_or_default();
        if remainder.is_empty() {
            return Vec::new();
        }
        state.mlai_emitted.push_str(remainder);
        return vec![build_chunk(
            &chunk_meta(state),
            json!({ "content": remainder }),
            None,
        )];
    }

    state.mlai_emitted.push_str(&text);
    vec![build_chunk(
        &chunk_meta(state),
        json!({ "content": text }),
        None,
    )]
}

/// Synthesize the terminal chunk when the upstream stream closes without one.
pub fn finish(state: &mut StreamState) -> Value {
    state.finish_reason = Some("stop".to_owned());
    build_chunk(&chunk_meta(state), json!({}), Some("stop"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{finish, payload_text, translate};
    use crate::state::{Clock, StreamState};

    fn state() -> StreamState {
        let mut state = StreamState::new(Clock::Fixed(1_700_000_123_456));
        state.model = Some("mlai-edit".to_owned());
        state
    }

    #[test]
    fn deltas_become_content_chunks_with_one_id() {
        let mut state = state();
        let first = translate(&json!({ "text": "Hel" }), &mut state);
        let second = translate(&json!({ "text": "lo" }), &mut state);
        let first = first.first();
        let second = second.first();
        assert_eq!(
            first.and_then(|chunk| chunk.pointer("/choices/0/delta/content")),
            Some(&json!("Hel"))
        );
        assert_eq!(
            second.and_then(|chunk| chunk.pointer("/choices/0/delta/content")),
            Some(&json!("lo"))
        );
        assert_eq!(
            first.and_then(|chunk| chunk.get("id")),
            second.and_then(|chunk| chunk.get("id"))
        );
    }

    #[test]
    fn terminal_replay_is_suppressed() {
        let mut state = state();
        assert_eq!(translate(&json!({ "text": "Hello" }), &mut state).len(), 1);
        assert!(translate(&json!({ "text": "Hello" }), &mut state).is_empty());
    }

    #[test]
    fn finish_closes_the_stream() {
        let mut state = state();
        let chunk = finish(&mut state);
        assert_eq!(
            chunk.pointer("/choices/0/finish_reason"),
            Some(&json!("stop"))
        );
    }

    #[test]
    fn completion_items_become_content() {
        let mut state = state();
        let chunks = translate(
            &json!({ "items": [
            { "text": "let x = ", "kind": "inline" },
            { "text": "1;", "kind": "inline" }
        ] }),
            &mut state,
        );
        assert_eq!(
            chunks
                .first()
                .and_then(|chunk| chunk.pointer("/choices/0/delta/content")),
            Some(&json!("let x = 1;"))
        );
        // A superseded completion carries no items, so it produces no content at all.
        assert!(translate(&json!({ "items": [], "superseded": true }), &mut state).is_empty());
    }

    #[test]
    fn commit_message_becomes_content() {
        let mut state = state();
        let chunks = translate(&json!({ "message": "fix: off-by-one" }), &mut state);
        assert_eq!(
            chunks
                .first()
                .and_then(|chunk| chunk.pointer("/choices/0/delta/content")),
            Some(&json!("fix: off-by-one"))
        );
        assert_eq!(
            payload_text(&json!({ "message": "fix" })),
            Some("fix".to_owned())
        );
    }
}
