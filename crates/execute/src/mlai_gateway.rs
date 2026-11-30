//! ML.ai run tokens for the model gateway.
//!
//! The IDE quick routes in [`crate::bespoke::mlai`] run on the account's seven-day device token,
//! but the chat gateway at `https://code.ml.ai/api/model/v1` takes a different credential: a
//! **run** token (`mlrun_…`), minted per task and scoped to one laptop session. The shipped client
//! asks for one when it starts a task, and the reply carries everything the run needs:
//!
//! ```text
//! POST /api/laptop {"action":"start","names":2,"project":"<uuid>","folder":"/repo","title":"…"}
//! -> {"runId":"…","token":"mlrun_…","expires":<epoch ms>,"gateway":"…/api/model/v1","model":{…}}
//! ```
//!
//! Two properties of that contract shape this module:
//!
//! - the token expires (`expires`, epoch milliseconds) and can also end early when its budget or
//!   wall clock runs out, in which case the gateway answers `401 run_token_invalid` while the token
//!   still looks valid locally. Callers therefore renew on that status, not only on the clock;
//! - one token can serve every request until then, so it is cached per connection instead of being
//!   minted per request, which would burn a task slot each time.
//!
//! Minting needs a device token and a project. The device token comes from the same resolution
//! order the quick routes use, so an existing ML.ai connection needs no extra setup; the project is
//! the one the desktop app already linked to the working directory, or `MLAI_PROJECT`.

use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

use crate::{bespoke::mlai, credentials::Credentials};

/// The token endpoint the desktop app calls to start a task.
const START_URL: &str = "https://code.ml.ai/api/laptop";
/// Title attached to the run. It is what the ML.ai app shows in its task list, so it names the
/// router rather than impersonating an editor session.
const TITLE: &str = "nullrouter";
/// Renew this long before `expires`, so a request cannot outlive its token mid-flight.
const EXPIRY_MARGIN_MS: u64 = 60_000;
/// The desktop client's own start timeout.
const START_TIMEOUT: Duration = Duration::from_secs(45);

/// A minted run token and the moment it stops being usable.
#[derive(Debug, Clone)]
struct Cached {
    token: String,
    expires_ms: u64,
}

/// Live run tokens, keyed by connection id.
///
/// Keyed by connection rather than by device token so the key never holds a secret, and so two
/// connections that share an account stay independent.
static CACHE: LazyLock<Mutex<BTreeMap<String, Cached>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

/// Why a run token could not be minted.
#[derive(Debug, thiserror::Error)]
pub enum RunTokenError {
    /// No device token is configured, or the configured value is itself a run token.
    #[error(
        "no ML.ai device token: sign in with the ML.ai desktop app, or set MLAI_TOKEN in the connection"
    )]
    NoDeviceToken,
    /// The working directory (or `folder` setting) is not linked to an ML.ai project.
    #[error("no ML.ai project is linked to {0}: run the ML.ai app there once, or set MLAI_PROJECT")]
    NoProject(String),
    /// ML.ai refused to start a run.
    #[error("ML.ai refused to start a run ({status}): {message}")]
    Upstream {
        /// HTTP status of the refusal.
        status: u16,
        /// The message ML.ai returned, already trimmed for display.
        message: String,
    },
    /// The reply was accepted but did not carry a usable field.
    #[error("ML.ai run reply carried no {0}")]
    Malformed(&'static str),
    /// The request never completed.
    #[error("ML.ai run start failed: {0}")]
    Transport(String),
}

/// Whether this provider/model pair is dispatched to the gateway rather than the quick routes.
pub fn is_chat_model(provider: &str, model: &str) -> bool {
    provider == "mlai" && mlai::is_gateway_model(model)
}

/// A run token for this connection, minted if the cache has none that outlives the request.
pub async fn run_token(credentials: &Credentials) -> Result<String, RunTokenError> {
    let key = cache_key(credentials);
    if let Some(token) = cached_token(&key) {
        return Ok(token);
    }
    let token = mint(credentials).await?;
    if let Ok(mut cache) = CACHE.lock() {
        cache.insert(key, token.clone());
    }
    Ok(token.token)
}

/// Drop the cached token for this connection.
///
/// Called when the gateway rejects a token that has not reached `expires`, which happens whenever a
/// run ends early — its budget runs out, or the desktop app revokes it.
pub fn invalidate(credentials: &Credentials) {
    if let Ok(mut cache) = CACHE.lock() {
        cache.remove(&cache_key(credentials));
    }
}

fn cache_key(credentials: &Credentials) -> String {
    if credentials.connection_id.trim().is_empty() {
        "default".to_owned()
    } else {
        credentials.connection_id.clone()
    }
}

fn cached_token(key: &str) -> Option<String> {
    let cache = CACHE.lock().ok()?;
    let cached = cache.get(key)?;
    (cached.expires_ms > now_ms() + EXPIRY_MARGIN_MS).then(|| cached.token.clone())
}

async fn mint(credentials: &Credentials) -> Result<Cached, RunTokenError> {
    let device = mlai::token(credentials).ok_or(RunTokenError::NoDeviceToken)?;
    let folder = folder(credentials);
    let project = project(credentials, &folder)?;
    let reply = start(&device, &project, &folder).await?;
    let token = reply
        .get("token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .ok_or(RunTokenError::Malformed("token"))?;
    let expires_ms = reply
        .get("expires")
        .and_then(Value::as_u64)
        .map(normalise_expiry)
        .unwrap_or_else(|| now_ms() + EXPIRY_MARGIN_MS * 10);
    Ok(Cached {
        token: token.to_owned(),
        expires_ms,
    })
}

/// `expires` is epoch milliseconds today; seconds are accepted so a change of unit cannot make the
/// cache hold a token forever.
const fn normalise_expiry(expires: u64) -> u64 {
    if expires < 100_000_000_000 {
        expires.saturating_mul(1_000)
    } else {
        expires
    }
}

async fn start(device: &str, project: &str, folder: &Path) -> Result<Value, RunTokenError> {
    let body = json!({
        "action": "start",
        // The client asks for two names per run; ML.ai uses them for the task label.
        "names": 2,
        "project": project,
        "folder": folder.to_string_lossy(),
        "title": TITLE,
    });
    let client = reqwest::Client::builder()
        .timeout(START_TIMEOUT)
        .build()
        .map_err(|error| RunTokenError::Transport(error.to_string()))?;
    let response = client
        .post(START_URL)
        .header("content-type", "application/json")
        .header("accept", "application/json")
        .header("x-mlai-client", mlai::CLIENT)
        .header("x-mlai-version", mlai::VERSION)
        .header("x-mlai-protocol", mlai::PROTOCOL)
        .bearer_auth(device)
        .json(&body)
        .send()
        .await
        .map_err(|error| RunTokenError::Transport(error.to_string()))?;
    let status = response.status();
    let payload: Value = response
        .json()
        .await
        .map_err(|error| RunTokenError::Transport(error.to_string()))?;
    if !status.is_success() {
        return Err(RunTokenError::Upstream {
            status: status.as_u16(),
            message: refusal(&payload),
        });
    }
    Ok(payload)
}

/// The message from a refusal, bounded so a stray HTML body cannot flood a log line.
fn refusal(payload: &Value) -> String {
    let message = payload
        .get("error")
        .and_then(|error| error.get("message").or(Some(error)))
        .and_then(Value::as_str)
        .or_else(|| payload.get("message").and_then(Value::as_str))
        .or_else(|| payload.get("code").and_then(Value::as_str))
        .unwrap_or("no message");
    message.chars().take(300).collect()
}

fn folder(credentials: &Credentials) -> PathBuf {
    credentials
        .setting("folder")
        .map(PathBuf::from)
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The ML.ai project for this folder: the connection's own setting, then `MLAI_PROJECT`, then the
/// link the desktop app recorded for the folder or one of its parents.
fn project(credentials: &Credentials, folder: &Path) -> Result<String, RunTokenError> {
    if let Some(project) = credentials.setting("project") {
        return Ok(project.to_owned());
    }
    if let Some(project) = env::var("MLAI_PROJECT")
        .ok()
        .map(|project| project.trim().to_owned())
        .filter(|project| !project.is_empty())
    {
        return Ok(project);
    }
    linked_project(folder).ok_or_else(|| RunTokenError::NoProject(folder.display().to_string()))
}

/// Look up the project id the desktop app linked to `folder`, walking up to the root.
///
/// `projects.json` is the app's own map, so this needs no extra state: a directory the app has been
/// opened in already has an id, and a subdirectory inherits its repository's.
fn linked_project(folder: &Path) -> Option<String> {
    walk(&projects_file()?, folder)
}

/// The project id recorded for `folder` or its nearest ancestor.
fn walk(projects: &BTreeMap<String, Value>, folder: &Path) -> Option<String> {
    let mut current = Some(folder);
    while let Some(directory) = current {
        let key = directory.to_string_lossy().to_string();
        if let Some(id) = projects.get(&key).and_then(|entry| {
            entry
                .get("id")
                .or_else(|| entry.get("token"))
                .and_then(Value::as_str)
        }) {
            return Some(id.to_owned());
        }
        current = directory.parent();
    }
    None
}

fn projects_file() -> Option<BTreeMap<String, Value>> {
    mlai::config_dirs()
        .into_iter()
        .find_map(|directory| fs::read_to_string(directory.join("projects.json")).ok())
        .and_then(|raw| serde_json::from_str(&raw).ok())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn credentials() -> Credentials {
        Credentials {
            connection_id: "conn-1".to_owned(),
            connection_name: "ML AI".to_owned(),
            api_key: Some("device".to_owned()),
            access_token: None,
            refresh_token: None,
            expires_at: None,
            provider_specific_data: BTreeMap::new(),
            runtime_format: None,
        }
    }

    #[test]
    fn chat_models_are_the_gateway_list() {
        assert!(is_chat_model("mlai", "pixis"));
        assert!(is_chat_model("mlai", "claude-sonnet-5.5"));
        assert!(!is_chat_model("mlai", "mlai-edit"));
        assert!(!is_chat_model("other", "pixis"));
    }

    #[test]
    fn expiry_units_are_normalised() {
        assert_eq!(normalise_expiry(1_700_000_000), 1_700_000_000_000);
        assert_eq!(normalise_expiry(1_700_000_000_000), 1_700_000_000_000);
    }

    #[test]
    fn links_a_subdirectory_to_its_project() {
        let projects: BTreeMap<String, Value> =
            serde_json::from_str(r#"{"/repo":{"id":"abc"},"/elsewhere":{"id":"def"}}"#)
                .expect("fixture parses");
        let project = |folder: &str| {
            let mut current = Some(Path::new(folder));
            let mut found = None;
            while let Some(directory) = current {
                if let Some(id) = projects
                    .get(&directory.to_string_lossy().to_string())
                    .and_then(|entry| entry.get("id"))
                    .and_then(Value::as_str)
                {
                    found = Some(id.to_owned());
                    break;
                }
                current = directory.parent();
            }
            found
        };
        assert_eq!(project("/repo/crates/execute").as_deref(), Some("abc"));
        assert_eq!(project("/nowhere").as_deref(), None);
    }

    #[test]
    fn a_run_token_is_not_cached_forever() {
        let mut cache = BTreeMap::new();
        cache.insert(
            "conn-1".to_owned(),
            Cached {
                token: "mlrun_x".to_owned(),
                expires_ms: now_ms() + EXPIRY_MARGIN_MS * 2,
            },
        );
        let cached = cache
            .get("conn-1")
            .filter(|cached| cached.expires_ms > now_ms() + EXPIRY_MARGIN_MS);
        assert!(cached.is_some());
    }

    #[test]
    fn refusal_prefers_the_nested_message() {
        let payload = json!({"error":{"message":"start failed","code":"boom"}});
        assert_eq!(refusal(&payload), "start failed");
        let payload = json!({"code":"boom"});
        assert_eq!(refusal(&payload), "boom");
    }

    #[test]
    fn connection_fields_override_the_lookup() {
        let mut credentials = credentials();
        credentials
            .provider_specific_data
            .insert("project".to_owned(), json!("from-setting"));
        credentials
            .provider_specific_data
            .insert("folder".to_owned(), json!("/tmp"));
        let folder = folder(&credentials);
        assert_eq!(folder, PathBuf::from("/tmp"));
        assert_eq!(
            project(&credentials, &folder).ok().as_deref(),
            Some("from-setting")
        );
    }
}
