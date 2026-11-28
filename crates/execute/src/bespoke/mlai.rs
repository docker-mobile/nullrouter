//! ML.ai desktop quick-route adapter.
//!
//! The desktop app does not expose a chat-completions API. Its local engine proxies two IDE
//! "quick routes" to `https://code.ml.ai/api/ide/...`, authenticated with a revocable seven-day
//! device token obtained by the app's PKCE loopback login. This module reproduces that wire
//! contract: the same headers, the same device-token resolution order, and the same request
//! shapes, so a NullRouter connection can speak to ML.ai exactly as the app does.
//!
//! No login is performed here. A device token is read from `MLAI_TOKEN`, from a connection's
//! API-key/access-token fields, from the OS credential store the app uses, or from the app's
//! fallback file. Signing in remains an explicit desktop-app action.

use std::{env, fs, path::PathBuf, process::Command};

use serde_json::{Value, json};

use crate::credentials::Credentials;

/// `X-MLAI-Client` used by the desktop app for its IDE quick routes.
pub(crate) const CLIENT: &str = "laptop";
/// Engine version whose headers the desktop app sends.
pub(crate) const VERSION: &str = "0.3.27";
/// The app pins its client protocol to version 1.
pub(crate) const PROTOCOL: &str = "1";
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    Edit,
    Complete,
}

impl Route {
    /// Select the quick route a request targets from its model id.
    pub(crate) fn for_model(model: &str) -> Self {
        if model.contains("complete") {
            Self::Complete
        } else {
            Self::Edit
        }
    }

    /// The path the desktop app POSTs to for this route.
    pub(crate) const fn path(self) -> &'static str {
        match self {
            Self::Edit => "/api/ide/edit",
            Self::Complete => "/api/ide/complete",
        }
    }
}

/// Resolve the device token in the same order the desktop engine does.
///
/// `MLAI_TOKEN` wins so CI and manual overrides do not depend on a keyring. Connection fields
/// come next, because that is where a user pastes a token in NullRouter. The keyring and the
/// 0600 fallback file are last, matching `credentials.mjs`.
pub(crate) fn token(credentials: &Credentials) -> Option<String> {
    env::var("MLAI_TOKEN")
        .ok()
        .filter(|token| !token.trim().is_empty())
        .or_else(|| {
            credentials
                .access_token
                .as_deref()
                .filter(|token| !token.trim().is_empty())
                .map(str::to_owned)
        })
        .or_else(|| {
            credentials
                .api_key
                .as_deref()
                .filter(|token| !token.trim().is_empty())
                .map(str::to_owned)
        })
        .or_else(keyring_token)
        .or_else(file_token)
}

fn keyring_token() -> Option<String> {
    let output = Command::new("secret-tool")
        .args(["lookup", "service", "ML AI Code", "account", "device-token"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let token = String::from_utf8(output.stdout).ok()?;
    let token = token.trim();
    (!token.is_empty()).then(|| token.to_owned())
}

fn file_token() -> Option<String> {
    let home = env::var("MLAI_HOME").ok().map(PathBuf::from).or_else(|| {
        env::var("HOME")
            .ok()
            .map(PathBuf::from)
            .map(|home| home.join(".mlai"))
    })?;
    let token = fs::read_to_string(home.join(".device-token")).ok()?;
    let token = token.trim();
    (!token.is_empty()).then(|| token.to_owned())
}

/// Headers every ML.ai quick-route request carries, in addition to the bearer token.
pub(crate) fn headers(stream: bool) -> Vec<(String, String)> {
    vec![
        ("X-MLAI-Client".to_owned(), CLIENT.to_owned()),
        ("X-MLAI-Version".to_owned(), VERSION.to_owned()),
        ("X-MLAI-Protocol".to_owned(), PROTOCOL.to_owned()),
        (
            "Accept".to_owned(),
            if stream {
                "text/event-stream".to_owned()
            } else {
                "application/json".to_owned()
            },
        ),
    ]
}

/// Shape an OpenAI chat request into the quick route's own body.
///
/// Callers may pass an `mlai` object with the IDE context the app knows (`path`, `language`,
/// `prefix`, `suffix`, `selection`, `before`, `after`, `instruction`, `diff`). Without it the
/// last user message is the instruction and the earlier conversation becomes `before`, which
/// lets an ordinary chat client drive the route without extra fields.
pub(crate) fn body(route: Route, request: &Value) -> Value {
    let extras = request.get("mlai").filter(|value| value.is_object());
    let model = request
        .get("model")
        .and_then(Value::as_str)
        .filter(|model| !model.starts_with("mlai-"))
        .map(str::to_owned);
    let path = string_field(extras, "path").unwrap_or_else(|| "untitled".to_owned());
    let language = string_field(extras, "language").unwrap_or_else(|| "plaintext".to_owned());
    let conversation = conversation_before_instruction(request);
    let instruction = string_field(extras, "instruction")
        .filter(|text| !text.trim().is_empty())
        .or_else(|| last_user_message(request))
        .unwrap_or_default();

    match route {
        Route::Edit => {
            let selection = extras
                .and_then(|extras| extras.get("selection"))
                .filter(|value| value.is_object());
            let selection_text = string_field(selection, "text").unwrap_or_default();
            let start_line = number_field(selection, "startLine").unwrap_or(1);
            let end_line = number_field(selection, "endLine").unwrap_or(start_line);
            let mut shaped = json!({
                "path": path,
                "language": language,
                "selection": { "text": selection_text, "startLine": start_line, "endLine": end_line },
                "before": string_field(extras, "before").unwrap_or(conversation),
                "after": string_field(extras, "after").unwrap_or_default(),
                "instruction": instruction,
            });
            if let Some(model) = model {
                shaped
                    .as_object_mut()
                    .map(|object| object.insert("model".to_owned(), json!(model)));
            }
            shaped
        }
        Route::Complete => {
            let mut shaped = json!({
                "path": path,
                "language": language,
                "prefix": string_field(extras, "prefix").unwrap_or(instruction),
                "suffix": string_field(extras, "suffix").unwrap_or_default(),
            });
            if let Some(model) = model {
                shaped
                    .as_object_mut()
                    .map(|object| object.insert("model".to_owned(), json!(model)));
            }
            shaped
        }
    }
}

fn string_field(object: Option<&Value>, key: &str) -> Option<String> {
    object
        .and_then(|object| object.get(key))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn number_field(object: Option<&Value>, key: &str) -> Option<u64> {
    object
        .and_then(|object| object.get(key))
        .and_then(Value::as_u64)
}

fn message_text(message: &Value) -> String {
    if let Some(text) = message.get("content").and_then(Value::as_str) {
        return text.to_owned();
    }
    message
        .get("content")
        .and_then(Value::as_array)
        .map(|parts| {
            parts
                .iter()
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn last_user_message(request: &Value) -> Option<String> {
    request
        .get("messages")
        .and_then(Value::as_array)?
        .iter()
        .rev()
        .find(|message| {
            message
                .get("role")
                .and_then(Value::as_str)
                .is_some_and(|role| role == "user")
        })
        .map(message_text)
        .filter(|text| !text.trim().is_empty())
}

/// The conversation before the final user turn, rendered as `before` context.
fn conversation_before_instruction(request: &Value) -> String {
    let messages = request
        .get("messages")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let last_index = messages
        .iter()
        .rposition(|message| {
            message
                .get("role")
                .and_then(Value::as_str)
                .is_some_and(|role| role == "user")
        })
        .unwrap_or(messages.len());
    messages
        .iter()
        .take(last_index)
        .filter_map(|message| {
            let role = message
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("user");
            let text = message_text(message);
            (!text.trim().is_empty()).then(|| format!("{role}: {text}"))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Route, body};

    #[test]
    fn edit_route_maps_chat_messages_to_the_desktop_body() {
        let request = json!({
            "model": "mlai-edit",
            "messages": [
                { "role": "system", "content": "You are helpful." },
                { "role": "user", "content": "Rewrite this." }
            ]
        });
        let shaped = body(Route::Edit, &request);
        assert_eq!(shaped.get("instruction"), Some(&json!("Rewrite this.")));
        assert_eq!(
            shaped.get("before"),
            Some(&json!("system: You are helpful."))
        );
        assert_eq!(shaped.pointer("/selection/text"), Some(&json!("")));
        assert!(shaped.get("model").is_none());
    }

    #[test]
    fn extras_override_derived_context() {
        let request = json!({
            "model": "gpt-5.2-codex",
            "mlai": {
                "path": "src/main.rs",
                "language": "rust",
                "instruction": "Fix the bug",
                "selection": { "text": "let x = 1;", "startLine": 4, "endLine": 4 },
                "before": "fn main() {",
                "after": "}"
            },
            "messages": [{ "role": "user", "content": "ignored" }]
        });
        let shaped = body(Route::Edit, &request);
        assert_eq!(shaped.get("path"), Some(&json!("src/main.rs")));
        assert_eq!(shaped.get("language"), Some(&json!("rust")));
        assert_eq!(shaped.get("instruction"), Some(&json!("Fix the bug")));
        assert_eq!(
            shaped.pointer("/selection/text"),
            Some(&json!("let x = 1;"))
        );
        assert_eq!(shaped.get("model"), Some(&json!("gpt-5.2-codex")));
    }

    #[test]
    fn complete_route_uses_prefix_and_suffix() {
        let request = json!({
            "model": "mlai-complete",
            "mlai": { "prefix": "fn add(", "suffix": ")", "language": "rust" },
            "messages": [{ "role": "user", "content": "unused" }]
        });
        let shaped = body(Route::Complete, &request);
        assert_eq!(shaped.get("prefix"), Some(&json!("fn add(")));
        assert_eq!(shaped.get("suffix"), Some(&json!(")")));
    }
}
