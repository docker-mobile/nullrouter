//! ML.ai wire adapter: IDE quick routes plus the model gateway.
//!
//! Its CLI proxies three IDE "quick routes" to `https://code.ml.ai/api/ide/...`, authenticated with
//! a revocable device token obtained by the app's PKCE loopback login. This module reproduces that
//! wire contract: the same headers, the same token resolution order, and the same request shapes, so
//! a `NullRouter` connection can speak to ML.ai exactly as the shipped client does.
//!
//! The quick routes are deliberately not interchangeable: `complete` and `commit-message` answer
//! with JSON (`{items:[...]}` and `{message}`), while `edit` answers with an SSE stream of `delta`
//! and `done` events. Accept headers and request timeouts therefore follow the route, not the
//! client's own `stream` flag.
//!
//! The chat route is a different protocol on the same host. `https://code.ml.ai/api/model/v1` is an
//! ordinary OpenAI-compatible endpoint, but it takes a **run** token (`mlrun_…`) instead of the
//! device token: a short-lived credential minted per task by `POST /api/laptop`, carrying its own
//! budget and wall clock. Nothing in the request shape is ML.ai-specific, so this module only owns
//! the path, the timeouts and the "no headers" rule; [`crate::mlai_gateway`] mints and renews the
//! token.
//!
//! No login is performed here. A device token is read from `MLAI_TOKEN`, from a connection's
//! API-key/access-token fields, from the OS credential store the app uses, or from the app's
//! fallback file. Signing in remains an explicit client action.

use std::{env, fs, path::PathBuf, process::Command};

use serde_json::{Value, json};

use nullrouter_providers::registry;

use crate::credentials::Credentials;

/// The `X-MLAI-Client` and engine version sent to the IDE quick routes and the token endpoint.
pub(crate) const CLIENT: &str = "laptop";
/// Engine version whose headers the shipped CLI sends.
pub(crate) const VERSION: &str = "0.3.39";
/// The client pins its protocol to version 1.
pub(crate) const PROTOCOL: &str = "1";

/// Whether an id is served by the model gateway rather than the IDE quick routes.
///
/// The gateway's model list lives in the generated registry
/// (`crates/providers/data/registry.json`, the `mlai` entry), not here: the
/// registry is the single source of truth for what ML.ai serves, so a model the
/// app adds needs no second edit in this file. The quick routes' `mlai-*`
/// aliases are `NullRouter`'s own ids and are not registered, so they fall out
/// naturally.
pub(crate) fn is_gateway_model(model: &str) -> bool {
    let key = registry::entry("mlai").map_or("mlai", registry::RegistryEntry::models_key);
    registry::find_model(key, model).is_some()
}

/// Whether a resolved token is a run token rather than a device token.
///
/// The two are not interchangeable: a run token is scoped to one task and cannot mint another, so a
/// connection that stores one looks signed in until it is used.
pub(crate) fn is_run_token(token: &str) -> bool {
    token.starts_with("mlrun_")
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    Edit,
    Complete,
    CommitMessage,
    /// The OpenAI-compatible model gateway, which takes a freshly minted run token.
    Chat,
}

impl Route {
    /// Select the route a request targets from its model id.
    ///
    /// A gateway model id wins because the gateway is an OpenAI endpoint whose body must not be
    /// reshaped. Otherwise only `NullRouter`'s own `mlai-*` ids select a quick route: a real upstream
    /// model id that happens to contain "complete" must not silently redirect an edit request to the
    /// completion endpoint.
    pub(crate) fn for_model(model: &str) -> Self {
        if is_gateway_model(model) {
            return Self::Chat;
        }
        match model.strip_prefix("mlai-") {
            Some("complete") => Self::Complete,
            Some("commit-message" | "commit") => Self::CommitMessage,
            _ => Self::Edit,
        }
    }

    /// The path the client POSTs to for this route.
    pub(crate) const fn path(self) -> &'static str {
        match self {
            Self::Edit => "/api/ide/edit",
            Self::Complete => "/api/ide/complete",
            Self::CommitMessage => "/api/ide/commit-message",
            Self::Chat => "/api/model/v1/chat/completions",
        }
    }

    /// The upstream response encoding this route uses.
    pub(crate) const fn streams(self) -> bool {
        matches!(self, Self::Edit | Self::Chat)
    }

    /// The client's own per-route timeout budget, in milliseconds.
    pub(crate) const fn timeout_ms(self) -> u64 {
        match self {
            Self::Complete => 8_000,
            Self::Edit => 120_000,
            Self::CommitMessage => 30_000,
            // The gateway advertises `{stream:280,json:280}` seconds in its `caps`, and a run is
            // allowed to think for that long before the first frame.
            Self::Chat => 280_000,
        }
    }
}

/// Resolve the device token in the same order the desktop engine does.
///
/// `MLAI_TOKEN` wins so CI and manual overrides do not depend on a keyring. Connection fields
/// come next, because that is where a user pastes a token in `NullRouter`. The keyring and the
/// 0600 fallback file are last, matching `credentials.mjs`.
///
/// A run token (`mlrun_…`) is never accepted: it authorises one already-started task, not the
/// account, so every source is filtered. That keeps a connection that was handed a run token
/// looking unauthorised instead of failing every request with a confusing upstream error.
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
        .filter(|token| !is_run_token(token))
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
    config_dirs().into_iter().find_map(|directory| {
        let token = fs::read_to_string(directory.join(".device-token")).ok()?;
        let token = token.trim();
        (!token.is_empty()).then(|| token.to_owned())
    })
}

/// The directories the desktop client may keep its state in, most specific first.
///
/// The CLI honours `MLAI_CONFIG_DIR` (or `$XDG_CONFIG_HOME/mlai`) on the surface, but its device
/// credential file has always lived in `MLAI_HOME` (`~/.mlai`), and a host can have either. Both are
/// searched so a token written by either entry point is found.
pub(crate) fn config_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for key in ["MLAI_CONFIG_DIR", "MLAI_HOME"] {
        if let Some(dir) = env::var_os(key).map(PathBuf::from) {
            dirs.push(dir);
        }
    }
    if let Some(xdg) = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from) {
        dirs.push(xdg.join("mlai"));
    }
    if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
        dirs.push(home.join(".mlai"));
        dirs.push(home.join(".config").join("mlai"));
    }
    dirs
}

/// Headers every ML.ai quick-route request carries, in addition to the bearer token.
///
/// `Accept` follows the route rather than the caller's `stream` flag: only `edit` is an SSE
/// endpoint, and asking the JSON routes for an event stream makes them unreadable as frames.
///
/// The gateway is a plain OpenAI endpoint and rejects none of these headers, but it also needs none
/// of them: its `Accept` is decided by the caller's `stream` flag like any other OpenAI provider.
pub(crate) fn headers(route: Route) -> Vec<(String, String)> {
    if route == Route::Chat {
        return Vec::new();
    }
    vec![
        ("X-MLAI-Client".to_owned(), CLIENT.to_owned()),
        ("X-MLAI-Version".to_owned(), VERSION.to_owned()),
        ("X-MLAI-Protocol".to_owned(), PROTOCOL.to_owned()),
        (
            "Accept".to_owned(),
            if route.streams() {
                "text/event-stream".to_owned()
            } else {
                "application/json".to_owned()
            },
        ),
    ]
}

/// Shape an OpenAI chat request into the quick route's own body.
///
/// Callers may pass an `mlai` object with the IDE context the client knows: `path`, `language`,
/// `prefix`, `suffix`, `cursor`, `recentEdits`, `selection`, `before`, `after`, `instruction`, and
/// `diff`. `cursor` must be an object with numeric `line` and `character`; `recentEdits` is an
/// array. `diff` belongs to `commit-message`, never to `edit`.
///
/// Without an `mlai` object the last user message is used as the instruction, selection text, or
/// diff, and the earlier conversation becomes `before`, so an ordinary chat client can drive every
/// route without knowing the IDE schema.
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
    let last_message = last_user_message(request);
    let instruction = string_field(extras, "instruction")
        .and_then(non_empty)
        .or_else(|| last_message.clone())
        .or_else(|| non_empty(conversation.clone()))
        .unwrap_or_default();

    let mut shaped = match route {
        Route::Edit => {
            let selection = extras
                .and_then(|extras| extras.get("selection"))
                .filter(|value| value.is_object());
            // The server rejects an empty selection, so a chat-only request supplies the user
            // turn as the text to operate on instead of sending a body it would 400.
            let selection_text = string_field(selection, "text")
                .and_then(non_empty)
                .or_else(|| last_message.clone())
                .or_else(|| non_empty(conversation.clone()))
                .unwrap_or_default();
            let start_line = number_field(selection, "startLine").unwrap_or(1);
            let end_line = number_field(selection, "endLine").unwrap_or(start_line);
            json!({
                "path": path,
                "language": language,
                "selection": { "text": selection_text, "startLine": start_line, "endLine": end_line },
                "before": string_field(extras, "before").unwrap_or(conversation),
                "after": string_field(extras, "after").unwrap_or_default(),
                "instruction": instruction,
            })
        }
        Route::Complete => {
            let mut shaped = json!({
                "path": path,
                "language": language,
                "prefix": string_field(extras, "prefix")
                    .and_then(non_empty)
                    .or_else(|| last_message.clone())
                    .or_else(|| non_empty(conversation.clone()))
                    .unwrap_or_default(),
                "suffix": string_field(extras, "suffix").unwrap_or_default(),
            });
            if let Some(cursor) = extras
                .and_then(|extras| extras.get("cursor"))
                .filter(|value| value.is_object())
            {
                let cursor = json!({
                    "line": number_field(Some(cursor), "line").unwrap_or(0),
                    "character": number_field(Some(cursor), "character").unwrap_or(0),
                });
                if let Some(object) = shaped.as_object_mut() {
                    object.insert("cursor".to_owned(), cursor);
                }
            }
            if let Some(recent_edits) = extras
                .and_then(|extras| extras.get("recentEdits"))
                .filter(|value| value.is_array())
                && let Some(object) = shaped.as_object_mut()
            {
                object.insert("recentEdits".to_owned(), recent_edits.clone());
            }
            shaped
        }
        Route::CommitMessage => json!({
            "diff": string_field(extras, "diff")
                .and_then(non_empty)
                .or_else(|| last_message.clone())
                .or_else(|| non_empty(conversation))
                .unwrap_or_default(),
        }),
        // The gateway takes the client's own OpenAI body, so `envelope` never routes a chat request
        // here. Passing it through unchanged keeps the match total without inventing a shape.
        Route::Chat => request.clone(),
    };
    if let Some(model) = model {
        shaped
            .as_object_mut()
            .map(|object| object.insert("model".to_owned(), json!(model)));
    }
    shaped
}

fn non_empty(text: String) -> Option<String> {
    (!text.trim().is_empty()).then_some(text)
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

    use super::{Route, body, headers, is_run_token};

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
        assert_eq!(
            shaped.pointer("/selection/text"),
            Some(&json!("Rewrite this."))
        );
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

    #[test]
    fn complete_route_passes_cursor_and_recent_edits_through() {
        let request = json!({
            "model": "mlai-complete",
            "mlai": {
                "prefix": "fn add(",
                "suffix": ")",
                "cursor": { "line": 4, "character": 2 },
                "recentEdits": [{ "text": "old", "path": "src/main.rs" }]
            }
        });
        let shaped = body(Route::Complete, &request);
        assert_eq!(
            shaped.pointer("/cursor/line"),
            Some(&json!(4)),
            "cursor must be an object with numeric line/character"
        );
        assert_eq!(shaped.pointer("/cursor/character"), Some(&json!(2)));
        assert_eq!(
            shaped.get("recentEdits"),
            Some(&json!([{ "text": "old", "path": "src/main.rs" }]))
        );
    }

    #[test]
    fn commit_message_route_uses_a_non_empty_diff() {
        let request = json!({
            "model": "mlai-commit-message",
            "mlai": { "diff": "" },
            "messages": [{ "role": "user", "content": "diff --git a/x b/x" }]
        });
        let shaped = body(Route::CommitMessage, &request);
        assert_eq!(shaped.get("diff"), Some(&json!("diff --git a/x b/x")));
        assert!(shaped.get("instruction").is_none());
    }

    #[test]
    fn only_prefixed_model_ids_select_a_route() {
        assert_eq!(Route::for_model("mlai-edit"), Route::Edit);
        assert_eq!(Route::for_model("mlai-complete"), Route::Complete);
        assert_eq!(
            Route::for_model("mlai-commit-message"),
            Route::CommitMessage
        );
        assert_eq!(Route::for_model("mlai-commit"), Route::CommitMessage);
        // A real upstream id that merely contains "complete" must not be rerouted.
        assert_eq!(Route::for_model("complete-v2"), Route::Edit);
    }

    #[test]
    fn accept_header_and_timeout_follow_the_route() {
        let accept = |route| {
            headers(route)
                .into_iter()
                .find(|(name, _)| name == "Accept")
                .map(|(_, value)| value)
        };
        assert_eq!(accept(Route::Edit), Some("text/event-stream".to_owned()));
        assert_eq!(accept(Route::Complete), Some("application/json".to_owned()));
        assert_eq!(
            accept(Route::CommitMessage),
            Some("application/json".to_owned())
        );
        assert_eq!(Route::Complete.timeout_ms(), 8_000);
        assert_eq!(Route::CommitMessage.timeout_ms(), 30_000);
        assert_eq!(Route::Edit.timeout_ms(), 120_000);
    }

    #[test]
    fn gateway_models_are_chat_not_quick_routes() {
        assert_eq!(Route::for_model("pixis"), Route::Chat);
        assert_eq!(Route::for_model("gpt-6-astra"), Route::Chat);
        assert_eq!(Route::for_model("claude-fable-5.2"), Route::Chat);
        assert_eq!(Route::Chat.path(), "/api/model/v1/chat/completions");
        assert_eq!(Route::Chat.timeout_ms(), 280_000);
        // The gateway needs none of the desktop headers, and an `Accept` of its own would fight the
        // caller's stream flag.
        assert!(headers(Route::Chat).is_empty());
        // An unknown id stays on the quick routes rather than being sent to the gateway unverified.
        assert_eq!(Route::for_model("pixis-next"), Route::Edit);
    }

    #[test]
    fn a_run_token_is_told_apart_from_a_device_token() {
        assert!(is_run_token("mlrun_abc"));
        assert!(!is_run_token("ml_device"));
        assert!(!is_run_token(""));
    }
}
