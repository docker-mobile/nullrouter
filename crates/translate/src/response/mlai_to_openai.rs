//! ML.ai desktop quick-route SSE -> OpenAI `chat.completion.chunk` stream.
//!
//! The app's IDE routes emit Server-Sent Events with named events (`delta`, `done`) and a JSON
//! payload of `{"text": "..."}`. The framing layer strips the event name before this translator
//! sees a line, so the duplicate suppression here is based on the text itself: the terminal
//! `done` event repeats the whole answer, and appending it would send every reply twice.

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

/// Translate one ML.ai SSE data payload into zero or more OpenAI chunks.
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

    let Some(text) = raw.get("text").and_then(Value::as_str) else {
        return Vec::new();
    };
    if text.is_empty() {
        return Vec::new();
    }

    // A delta extends what was already sent; the terminal event repeats it verbatim. Treat a
    // payload that is a prefix of the accumulated answer as a replay and drop it.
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

    state.mlai_emitted.push_str(text);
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

    use super::{finish, translate};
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
}
