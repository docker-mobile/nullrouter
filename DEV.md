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

The `mlai` provider speaks the ML.ai desktop app's own IDE quick-route protocol
(`/api/ide/edit` and `/api/ide/complete` on `https://code.ml.ai`), not a chat
completions API. It sends the same `X-MLAI-Client`, `X-MLAI-Version`, and
`X-MLAI-Protocol` headers as the app and expects its `event: delta` / `event:
done` SSE stream, which NullRouter translates to OpenAI chunks.

Sign in with the desktop app first; the adapter reads its revocable device token
in this order:

1. `MLAI_TOKEN` environment variable
2. The connection's access token or API key
3. Linux Secret Service (`secret-tool lookup service "ML AI Code" account device-token`)
4. `~/.mlai/.device-token` (or `$MLAI_HOME/.device-token`)

Then use either `mlai-edit` or `mlai-complete` as the model through `/v1/chat/completions`.
For IDE context, pass an `mlai` object in the request with any of `path`,
`language`, `prefix`, `suffix`, `selection` (`text`, `startLine`, `endLine`),
`before`, `after`, `instruction`, and `diff`. Without it, the last user message
becomes the instruction and the earlier conversation becomes `before`. No login
or token generation happens inside NullRouter.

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
