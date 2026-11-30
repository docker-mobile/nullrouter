# Live development setup

This machine is set up for continuous development on NullRouter.

## What is installed

- **Rust stable** (edition 2024 toolchain) with `rustfmt`, `clippy`,
  `rust-analyzer`, and the `wasm32-unknown-unknown` target.
- **wasm-bindgen-cli** pinned to the `wasm-bindgen` version in `Cargo.lock`.
- **Cargo helpers**: `cargo-watch`, `cargo-expand`, `cargo-nextest`,
  `cargo-edit`, `taplo-cli` (installed via `cargo install`; check with
  `cargo --list`).
- **Node.js LTS + npm/npx** for MCP servers and JS/TS language servers
  (binaries symlinked into `/usr/local/bin`).
- **uv / uvx** for Python-based MCP servers (`git`, `fetch`, `time`).
- **inotify-tools** so hot reload uses file events instead of polling.
- **Ollama + OpenViking**: intentionally disabled at your request. Both systemd
  units are disabled and no Ollama/OpenViking processes are running; the
  OpenViking plugin and MCP server are removed from the OpenCode config.
- **OpenCode**: 9 verified plugins (DCP/token pruning, Unicorn, OmniRoute
  catalog bridge pointed at the local gateway, OTel, auto-resume, history,
  GitHub, rules, oh-my-opencode-slim), 9 connected MCP servers,
  and 8 language servers. See `~/.config/opencode/opencode.json` and the
  project `opencode.json`. Plugins that reject OpenCode 2.4.2 or need an
  external service (`messaging`, `artifacts`, `subagent-statusline`, `mem`,
  `mastra`) are intentionally not enabled. The GitHub MCP is disabled until
  you sign in via `/mcps` and re-enable it in the global config.

## Running

The always-on debug stack is managed by systemd:

```bash
sudo systemctl status nullrouter-dev
sudo systemctl restart nullrouter-dev
sudo journalctl -u nullrouter-dev -f
```

Equivalent foreground launcher:

```bash
./scripts/dev.sh
```

`dev.sh` builds the WASM bundle (if stale), builds every service in debug mode,
starts them in dependency order, then watches source files and rebuilds +
restarts on changes. Logs are written to `.dev-logs/<service>.log`.

Endpoints (base port `NULLROUTER_BASE_PORT`, default 20128):

| Service | URL |
| --- | --- |
| Dashboard | <http://127.0.0.1:20128/dashboard> |
| Chat playground | <http://127.0.0.1:20128/dashboard/chat> |
| OpenAI-compatible API | <http://127.0.0.1:20128/v1> |
| Gateway health | <http://127.0.0.1:20128/api/health> |
| State health | <http://127.0.0.1:20134/health> |

State persists in `NULLROUTER_STATE_FILE` (`./nullrouter-state.json`); restarts
never clear provider credentials or usage history.

## ML.ai adapter

The `mlai` provider covers both of ML.ai's surfaces.

Chat models are served by the model gateway at
`https://code.ml.ai/api/model/v1`, an ordinary OpenAI-compatible endpoint, so
chat requests pass through untranslated. The gateway takes a per-task **run
token** (`mlrun_…`) rather than the account credential, and a run ends when its
budget or wall clock runs out. NullRouter mints a run token from the connection's
device token with `POST /api/laptop` (`action: start`), caches it per connection
until shortly before its `expires`, and mints again when the gateway answers 401
— including mid-conversation when ML.ai ends the run early. Nothing needs to be
rotated by hand.

| Model | Upstream | Timeout |
| --- | --- | --- |
| `pixis`, `pixis-opus`, `pixis-sol`, `forge`, `gpt-6-astra`, `grok-4.7`, `kimi-k3`, `glm-5.3`, `claude-sonnet-5.5`, `claude-fable-5.2` | `/api/model/v1/chat/completions` (OpenAI, SSE) | 280s |

The `mlai-*` quick routes are a separate protocol on `https://code.ml.ai/api/ide/...`,
authenticated with the device token itself. They send the same
`X-MLAI-Client: laptop`, `X-MLAI-Version: 0.3.39`, and `X-MLAI-Protocol: 1`
headers as the shipped client. `Accept` follows the route: `edit` returns an
`event: delta` / `event: done` SSE stream, while `complete` and
`commit-message` return one JSON document (`{items:[...]}` or `{message}`).
NullRouter translates all three shapes to OpenAI chunks or completions.

No quick-route model is listed: the `mlai-edit`, `mlai-complete`, and
`mlai-commit-message` / `mlai-commit` ids are no longer in the provider's model
list, but the protocol support stays in the adapter (120s, 8s, and 30s timeouts
respectively), so a connection that lists one again reaches
`/api/ide/edit`, `/api/ide/complete`, or `/api/ide/commit-message`.

Sign in with the desktop app or CLI first; the adapter reads its revocable device
token in this order:

1. `MLAI_TOKEN` environment variable
2. The connection's access token or API key
3. Linux Secret Service (`secret-tool lookup service "ML AI Code" account device-token`)
4. `~/.mlai/.device-token` (or `$MLAI_HOME/.device-token`)

Minting a run token also needs the ML.ai project the folder belongs to: the
connection's `project` setting, `MLAI_PROJECT`, or the link the desktop app
already recorded in `projects.json` for the working directory or a parent. Set
`folder` on the connection when the service runs somewhere other than the
repository.

The listed models are plain chat and need no context object. A caller that lists a
quick-route model uses `/v1/chat/completions` for IDE work and passes an `mlai`
object in the request with any of `path`,
`language`, `prefix`, `suffix`, `cursor` (`line`, `character`), `recentEdits[]`,
`selection` (`text`, `startLine`, `endLine`), `before`, `after`, `instruction`,
and `diff` (only used by `commit-message`). Without it, the last user message
becomes the instruction, selection text, or diff, and the earlier conversation
becomes `before`. Signing in is still an explicit client action: NullRouter
never runs a login flow, it only exchanges the device token for run tokens.

## DeepAI Code adapter

The `deepai-code` provider (alias `deepai`) reaches the DeepAI Code service at
`https://api.deepai.org/deepai_code/chat/completions`. It is OpenAI-compatible —
the body goes out untranslated and SSE comes back — but the service is closed to
plain API clients: every request has to identify itself as the desktop app.

Those identity headers are `Api-Key` (the credential, **not** `Authorization`),
`X-DeepAI-Code-Theos: 8` (the billing lane; a wrong or missing value is
`426 lane_version_unsupported`), a random `X-DeepAI-Code-Instance` per process,
and `X-DeepAI-Code-Machine` (`sha256` of the host's systemd machine id). The
adapter derives the last two itself; only the key is configured.

Get the key from the desktop app's own login: sign in once, then copy `apiKey`
out of `~/.deepai-code/userdata/secrets/deepai-account.bin` (plaintext JSON) —
or use the `desktop_auth` PKCE loopback the app uses. The account must be
email-verified and on a paid plan; an unverified account answers `403
email_unverified` on every inference call.

Models are catalogued per account. Free models (`glm-5.3-flash`,
`deepseek-v4.1-flash`, `mimo-2.6-flash`, …) are unmetered, paid ones spend
Theos per request and are described that way in the model list. `gpt-6-astra` is
not listed: it is served by `/deepai_code/responses` with `api:
openai-responses` and needs that path wired. Reasoning arrives as
`reasoning_details` and is translated like any OpenAI reasoning field.

## OpenCode workflow

Project config (`opencode.json`) enables formatters and language servers,
exposes `docs/` and `wiki/` as references, and provides slash commands:

- `/dev-status` — health check the stack
- `/dev-logs` — tail service logs
- `/dev-restart` — rebuild and restart
- `/check` — fmt + clippy + tests

`AGENTS.md` carries build/test conventions that are loaded automatically.

If an MCP server shows `failed` in `opencode mcp list` after its backing
service has recovered, reconnect it for the project location:

```bash
opencode api post '/api/experimental/mcp/<name>/connect?location%5Bdirectory%5D=%2Froot%2Fnullrouter'
```

Run `opencode mcp list` to confirm. Config changes reload live; only a stuck
server process needs `opencode service restart`.

## Re-bootstrapping tooling

```bash
./scripts/setup-extras.sh
```

It is idempotent and safe to re-run after a machine reset.

## Useful one-offs

```bash
# Rebuild the dashboard only
cargo build -p nullrouter-dashboard-wasm --lib --target wasm32-unknown-unknown --release
wasm-bindgen --target web --out-dir services/dashboard-actix/static/pkg \
  --out-name dashboard_leptos \
  target/wasm32-unknown-unknown/release/nullrouter_dashboard_wasm.wasm

# Verify everything
cargo fmt --all -- --check
cargo clippy --workspace --exclude nullrouter-dashboard-wasm --all-targets
cargo test --workspace --exclude nullrouter-dashboard-wasm
```
