//! `DeepAI` Code headers.
//!
//! `api.deepai.org/deepai_code` is an OpenAI-compatible endpoint, but it is not *open*: the
//! shipped desktop app identifies itself on every call, and the service refuses a request that
//! does not. Three headers carry that identification:
//!
//! * `X-DeepAI-Code-Theos` — the billing-lane version. The app pins one value per release; the
//!   service rejects anything newer with `426 lane_version_unsupported` and, when no lane header
//!   is sent at all, does the same. Lanes 6–8 were accepted when this was written; [`LANE`] is the
//!   current app's value.
//! * `X-DeepAI-Code-Instance` — a random 32-hex process instance. The app mints one per process
//!   and reuses it, so this module does the same via [`instance`].
//! * `X-DeepAI-Code-Machine` — `sha256` of the machine's own identifier (the systemd machine id on
//!   Linux). The raw id never leaves the host. It is optional server-side today — a request
//!   without it still succeeds — but the app always sends it, so it is derived rather than
//!   assumed absent.
//!
//! The wire body is plain OpenAI, so nothing is reshaped here and the registry routes the
//! provider as `openai`. Auth is the sole descriptor a generic provider cannot express: the
//! credential travels in `Api-Key`, not `Authorization`, and with no scheme.

use std::sync::OnceLock;

use serde_json::Value;
use sha2::{Digest, Sha256};

/// The billing-lane version this build claims. Matches the desktop app the headers were taken
/// from; the service accepts a small window around it and rejects the rest.
pub(crate) const LANE: &str = "8";
/// The client identity sent as `User-Agent`. The service rejects Node's default agent, so the
/// app's own product name is used.
pub(crate) const USER_AGENT: &str = "DeepAI-Code/0.3.54";

/// A fresh 32-hex instance id, stable for the life of the process.
pub(crate) fn instance() -> &'static str {
    static INSTANCE: OnceLock<String> = OnceLock::new();
    INSTANCE.get_or_init(|| random_hex(16))
}

/// `sha256` of this host's machine id, lowercase hex, or `None` when none is readable.
///
/// Linux only needs the systemd machine id, which every distribution provides. The digest is
/// cached: the file does not change while the process runs, and hashing it per request would put
/// a disk read on the hot path.
pub(crate) fn machine() -> Option<&'static str> {
    static MACHINE: OnceLock<Option<String>> = OnceLock::new();
    MACHINE
        .get_or_init(|| machine_id().map(|id| hex(&Sha256::digest(id.as_bytes()))))
        .as_deref()
}

/// The raw machine id, read from the first of the standard locations that has one.
fn machine_id() -> Option<String> {
    ["/etc/machine-id", "/var/lib/dbus/machine-id"]
        .into_iter()
        .find_map(|path| std::fs::read_to_string(path).ok())
        .map(|raw| raw.trim().to_ascii_lowercase())
        .filter(|id| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .filter(|id| id.bytes().any(|byte| byte != b'0'))
}

/// Headers every inference request carries on top of the registry's auth descriptor.
///
/// `Accept` follows the caller's stream flag rather than the provider: the endpoint answers SSE
/// when asked and one JSON document otherwise, like any OpenAI endpoint.
pub(crate) fn headers(stream: bool) -> Vec<(String, String)> {
    let mut headers = vec![
        ("X-DeepAI-Code-Theos".to_owned(), LANE.to_owned()),
        ("X-DeepAI-Code-Instance".to_owned(), instance().to_owned()),
        ("User-Agent".to_owned(), USER_AGENT.to_owned()),
        (
            "Accept".to_owned(),
            if stream {
                "text/event-stream".to_owned()
            } else {
                "application/json".to_owned()
            },
        ),
    ];
    if let Some(machine) = machine() {
        headers.push(("X-DeepAI-Code-Machine".to_owned(), machine.to_owned()));
    }
    headers
}

/// The per-conversation session key the service uses to keep one thread's context
/// separate from another's.
///
/// The desktop app does not derive this itself: it reads `X-Session-Affinity` from its
/// client (OpenCode passes the conversation id), and its local proxy writes that value
/// into the body as `prompt_cache_key`. The service keys prompt caching and thread
/// capacity off that field. A router that sends neither leaves every conversation on
/// the process-wide [`instance`] id, so unrelated sessions share one server-side
/// thread and bleed into each other. Deriving the key from the first user turn gives
/// each conversation a stable identity across its own turns while keeping different
/// conversations apart.
///
/// A client-supplied `prompt_cache_key` always wins — a client that manages its own
/// conversation ids knows better than this router which requests belong together.
pub(crate) fn session_affinity(body: &Value) -> Option<String> {
    if let Some(key) = body
        .get("prompt_cache_key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|key| !key.is_empty())
    {
        return Some(key.to_owned());
    }
    // The first user turn is stable across a conversation's later turns: history grows,
    // but the opening message does not. Hashing it keeps the same key on every turn.
    let seed = body
        .get("messages")
        .and_then(Value::as_array)?
        .iter()
        .find(|message| {
            message
                .get("role")
                .and_then(Value::as_str)
                .is_some_and(|role| role == "user")
        })?
        .get("content")?;
    let text = match seed {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    if text.is_empty() {
        return None;
    }
    Some(super::session::derive(&format!("deepai-code:{text}")))
}

/// The largest single message content we send to DeepAI, in characters.
///
/// DeepAI silently truncates a single message past roughly 60k tokens (~115 KB of
/// text) — the rest of the content simply never reaches the model, which makes it
/// look like it forgot part of the conversation. Splitting early, well below that
/// cliff, keeps every turn's content intact. 120k chars is ~40k tokens for typical
/// text, comfortably under the observed threshold.
const MAX_MESSAGE_CHARS: usize = 120_000;

/// Split a single oversized message into several, preserving its role and every
/// character of its content.
///
/// Only string content is split. Array (multimodal) content is left untouched —
/// those parts are images and short text blocks, not one giant string. Each chunk
/// keeps the original role so the conversation shape stays valid.
fn split_message(message: &Value, max_chars: usize) -> Vec<Value> {
    let Some(text) = message.get("content").and_then(Value::as_str) else {
        return vec![message.clone()];
    };
    if text.chars().count() <= max_chars {
        return vec![message.clone()];
    }
    let role = message
        .get("role")
        .and_then(Value::as_str)
        .unwrap_or("user")
        .to_owned();
    let mut chunks = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        // Char boundaries matter: a byte slice could split a multi-byte character.
        let take = rest
            .char_indices()
            .nth(max_chars)
            .map_or(rest.len(), |(index, _)| index);
        let (head, tail) = rest.split_at(take);
        let mut chunk = message.clone();
        if let Some(object) = chunk.as_object_mut() {
            object.insert("role".to_owned(), Value::String(role.clone()));
            object.insert("content".to_owned(), Value::String(head.to_owned()));
        }
        chunks.push(chunk);
        rest = tail;
    }
    chunks
}

/// The body to send: per-conversation `prompt_cache_key` written in, and any single
/// oversized message split so DeepAI does not silently truncate its tail.
pub(crate) fn body_with_affinity(body: &Value) -> Option<Value> {
    let affinity = session_affinity(body)?;
    let mut outgoing = body.clone();
    if let Some(object) = outgoing.as_object_mut() {
        object.insert("prompt_cache_key".to_owned(), Value::String(affinity));
        if let Some(messages) = object.get_mut("messages").and_then(Value::as_array_mut) {
            let mut expanded = Vec::with_capacity(messages.len());
            for message in messages.iter() {
                expanded.extend(split_message(message, MAX_MESSAGE_CHARS));
            }
            *messages = expanded;
        }
    }
    Some(outgoing)
}

fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0_u8; bytes];
    if getrandom::fill(&mut buffer).is_err() {
        // No entropy source: a time-derived id still differs between restarts, which is all the
        // instance header distinguishes.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        buffer = nanos.to_be_bytes().to_vec();
    }
    hex(&buffer)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{
        LANE, MAX_MESSAGE_CHARS, USER_AGENT, body_with_affinity, headers, hex, instance, machine,
        session_affinity,
    };

    #[test]
    fn every_request_carries_the_lane_headers() {
        let headers = headers(false);
        let value = |name: &str| {
            headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(value("X-DeepAI-Code-Theos"), Some(LANE));
        assert_eq!(value("User-Agent"), Some(USER_AGENT));
        assert_eq!(value("Accept"), Some("application/json"));
        assert_eq!(
            headers
                .iter()
                .find(|(key, _)| key == "X-DeepAI-Code-Instance")
                .map(|(_, value)| value.len()),
            Some(32)
        );
    }

    #[test]
    fn a_streaming_request_asks_for_sse() {
        let accept = headers(true)
            .into_iter()
            .find(|(key, _)| key == "Accept")
            .map(|(_, value)| value);
        assert_eq!(accept.as_deref(), Some("text/event-stream"));
    }

    #[test]
    fn the_instance_is_stable_and_hex() {
        let first = instance();
        assert_eq!(first, instance());
        assert_eq!(first.len(), 32);
        assert!(first.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }

    #[test]
    fn a_machine_digest_is_not_the_raw_id() {
        if let Some(machine) = machine() {
            assert_eq!(machine.len(), 64);
            assert!(machine.bytes().all(|byte| byte.is_ascii_hexdigit()));
        }
    }

    #[test]
    fn hex_is_lowercase_and_padded() {
        assert_eq!(hex(&[0, 1, 15, 16, 255]), "00010f10ff");
    }

    #[test]
    fn different_conversations_get_different_affinity() {
        let a = session_affinity(&json!({
            "messages": [{"role": "user", "content": "first session's opening turn"}]
        }));
        let b = session_affinity(&json!({
            "messages": [{"role": "user", "content": "a different session's opening turn"}]
        }));
        assert!(a.is_some() && b.is_some());
        assert_ne!(a, b, "two sessions must not share one server-side thread");
    }

    #[test]
    fn affinity_is_stable_across_a_conversation() {
        // Later turns add history, but the opening user message never changes, so the
        // derived key must stay the same — that is what keeps one session's context whole.
        let first = session_affinity(&json!({
            "messages": [{"role": "user", "content": "same opening turn"}]
        }));
        let later = session_affinity(&json!({
            "messages": [
                {"role": "user", "content": "same opening turn"},
                {"role": "assistant", "content": "a reply"},
                {"role": "user", "content": "a follow-up"}
            ]
        }));
        assert_eq!(first, later);
    }

    #[test]
    fn a_client_supplied_prompt_cache_key_wins() {
        let affinity = session_affinity(&json!({
            "prompt_cache_key": "client-owned-session-7",
            "messages": [{"role": "user", "content": "anything"}]
        }));
        assert_eq!(affinity.as_deref(), Some("client-owned-session-7"));
    }

    #[test]
    fn affinity_has_the_shape_the_service_accepts() {
        let affinity = session_affinity(&json!({
            "messages": [{"role": "user", "content": "shape check"}]
        }))
        .expect("a normal request has an affinity");
        assert!(affinity.len() <= 64);
        assert!(
            affinity
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        );
    }

    #[test]
    fn a_small_message_is_unchanged() {
        let body = json!({
            "messages": [{"role": "user", "content": "hello"}]
        });
        let out = body_with_affinity(&body).expect("a body with a user turn has affinity");
        let messages = out
            .get("messages")
            .and_then(Value::as_array)
            .expect("messages is an array");
        assert_eq!(messages.len(), 1);
        assert_eq!(
            messages
                .first()
                .and_then(|m| m.get("content"))
                .and_then(Value::as_str),
            Some("hello")
        );
    }

    #[test]
    fn an_oversized_message_is_split_with_every_character_preserved() {
        // Two chunks' worth of distinct content, with a marker at the very end so
        // we can prove the tail DeepAI would have truncated is still present.
        let mut text = "A".repeat(MAX_MESSAGE_CHARS);
        text.push_str("B".repeat(MAX_MESSAGE_CHARS).as_str());
        text.push_str("END-MARKER");
        let body = json!({
            "messages": [{"role": "user", "content": text}]
        });
        let out = body_with_affinity(&body).expect("affinity");
        let messages = out
            .get("messages")
            .and_then(Value::as_array)
            .expect("messages is an array");
        assert!(messages.len() >= 3, "oversized message must be split");
        // Every chunk keeps the original role and stays under the split threshold.
        for message in messages {
            assert_eq!(message.get("role").and_then(Value::as_str), Some("user"));
            assert!(
                message
                    .get("content")
                    .and_then(Value::as_str)
                    .is_some_and(|text| text.chars().count() <= MAX_MESSAGE_CHARS)
            );
        }
        // No content is lost: concatenating the chunks reconstructs the original.
        let rejoined: String = messages
            .iter()
            .filter_map(|m| m.get("content").and_then(Value::as_str))
            .collect();
        assert_eq!(rejoined, text);
        assert!(rejoined.ends_with("END-MARKER"), "the tail must survive");
    }

    #[test]
    fn splitting_preserves_other_messages_and_non_string_content() {
        let big = "x".repeat(MAX_MESSAGE_CHARS + 10);
        let body = json!({
            "messages": [
                {"role": "system", "content": "be brief"},
                {"role": "user", "content": big},
                {"role": "assistant", "content": [{"type": "text", "text": "multimodal"}]}
            ]
        });
        let out = body_with_affinity(&body).expect("affinity");
        let messages = out
            .get("messages")
            .and_then(Value::as_array)
            .expect("messages is an array");
        // system (1) + split user (>=2) + untouched multimodal assistant (1)
        assert!(messages.len() >= 4);
        assert_eq!(
            messages
                .first()
                .and_then(|m| m.get("content"))
                .and_then(Value::as_str),
            Some("be brief")
        );
        let last = messages.last().expect("last message exists");
        assert!(
            last.get("content").and_then(Value::as_array).is_some(),
            "multimodal content left untouched"
        );
    }
}
