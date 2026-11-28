#!/usr/bin/env bash
# Live-development launcher: builds once, starts all services in dependency order,
# then rebuilds + restarts them whenever Rust source changes.
#
# Logs land in .dev-logs/, state in $NULLROUTER_STATE_FILE (kept outside the dev
# loop so a restart never loses provider credentials or usage history).
set -euo pipefail

cd "$(dirname "$0")/.."
. "$HOME/.cargo/env"

: "${NULLROUTER_BASE_PORT:=20128}"
: "${NULLROUTER_STATE_FILE:=$PWD/nullrouter-state.json}"
export NULLROUTER_BASE_PORT NULLROUTER_STATE_FILE
# A PORT inherited from a PaaS shim would collapse all services onto one port.
unset PORT

LOG_DIR="$PWD/.dev-logs"
mkdir -p "$LOG_DIR"
WASM_BUNDLE=services/dashboard-actix/static/pkg/dashboard_leptos_bg.wasm

SERVICES=(
    nullrouter-state
    nullrouter-runtime
    nullrouter-api
    nullrouter-events
    nullrouter-catalog
    nullrouter-auth
    nullrouter-dashboard-host
    nullrouter-gateway
)
PIDS=()
BUILD_LOCK="$LOG_DIR/.build.lock"

log() { printf '\033[1;36m[dev]\033[0m %s\n' "$*"; }

stop_services() {
    local pids=("${PIDS[@]}")
    PIDS=()
    if ((${#pids[@]} > 0)); then
        # SIGINT: Pingora's immediate path; actix handles either signal.
        kill -INT "${pids[@]}" 2>/dev/null || true
        wait "${pids[@]}" 2>/dev/null || true
    fi
}

cleanup() {
    trap - EXIT INT TERM
    log "stopping ${#PIDS[@]} services"
    stop_services
}

start_service() {
    local name=$1
    ./target/debug/"$name" >"$LOG_DIR/$name.log" 2>&1 &
    PIDS+=($!)
}

start_all() {
    log "starting ${#SERVICES[@]} services on base port $NULLROUTER_BASE_PORT"
    start_service nullrouter-state
    for _ in $(seq 1 50); do
        curl -fsS "http://127.0.0.1:$((NULLROUTER_BASE_PORT + 6))/health" >/dev/null 2>&1 && break
        sleep 0.2
    done
    for service in "${SERVICES[@]:1}"; do
        start_service "$service"
    done
    for _ in $(seq 1 100); do
        if curl -fsS "http://127.0.0.1:$NULLROUTER_BASE_PORT/api/health" >/dev/null 2>&1; then
            log "ready — dashboard http://127.0.0.1:$NULLROUTER_BASE_PORT/dashboard"
            log "watching for changes (logs: $LOG_DIR)"
            return 0
        fi
        sleep 0.2
    done
    log "gateway did not answer on :$NULLROUTER_BASE_PORT — tail $LOG_DIR/nullrouter-gateway.log"
    return 1
}

restart_all() {
    local name
    log "restarting services"
    stop_services
    start_all
}

bundle_is_stale() {
    [[ ! -f "$WASM_BUNDLE" ]] && return 0
    [[ -n "$(find apps/dashboard-leptos/src apps/dashboard-leptos/Cargo.toml \
        -newer "$WASM_BUNDLE" -print -quit 2>/dev/null)" ]]
}

build_wasm() {
    if ! bundle_is_stale; then return 0; fi
    log "building dashboard WASM bundle"
    local version
    version=$(sed -n '/^name = "wasm-bindgen"$/,/^version/{s/^version = "\(.*\)"$/\1/p;}' Cargo.lock | head -1)
    if [[ "$(wasm-bindgen --version 2>/dev/null | awk '{print $2}')" != "$version" ]]; then
        cargo install wasm-bindgen-cli --version "$version" --locked
    fi
    rustup target add wasm32-unknown-unknown
    cargo build -p nullrouter-dashboard-wasm --lib --target wasm32-unknown-unknown --release
    wasm-bindgen --target web --out-dir services/dashboard-actix/static/pkg \
        --out-name dashboard_leptos \
        target/wasm32-unknown-unknown/release/nullrouter_dashboard_wasm.wasm
}

build_native() {
    log "building services (debug)"
    cargo build --workspace --exclude nullrouter-dashboard-wasm
}

trap cleanup EXIT INT TERM

build_wasm
build_native
start_all

# Debounce bursts (cargo fmt touching 20 files, git checkout, etc.) into one rebuild.
on_change() {
    sleep 0.7
    (
        flock -n 9 || exit 0
        build_wasm || { log "WASM build failed — see output above"; exit 0; }
        # A dashboard-only edit needs no restart: static assets are read from disk.
        if build_native; then
            restart_all
        else
            log "build failed — keeping the previous processes alive"
        fi
    ) 9>"$BUILD_LOCK"
}

if command -v inotifywait >/dev/null 2>&1; then
    # inotifywait cannot combine --include and --exclude, so filter extensions here.
    while IFS= read -r changed; do
        case "$changed" in
            *.rs|*.toml|*.lock|*.css|*.js|*.ts|*.tsx|*.html|*.json) on_change ;;
        esac
    done < <(inotifywait -q -m -r -e close_write,moved_to,create,delete \
        --format '%w%f' \
        --exclude '(^|/)(target|\.dev-logs|\.git|node_modules|static/pkg)/' \
        apps crates services Cargo.toml Cargo.lock 2>>"$LOG_DIR/watch.log")
else
    # inotify-tools is optional; this poll loop keeps hot reload working without it.
    log "inotifywait not found — polling sources every 2s"
    STAMP=$(mktemp)
    touch "$STAMP"
    while true; do
        changed=$(find apps crates services Cargo.toml Cargo.lock \
            -path '*/target' -prune -o -path '*/.dev-logs' -prune -o \
            -path '*/static/pkg' -prune -o -path '*/node_modules' -prune -o \
            -type f \( -name '*.rs' -o -name '*.toml' -o -name 'Cargo.lock' \
                       -o -name '*.css' -o -name '*.js' -o -name '*.ts' \
                       -o -name '*.tsx' -o -name '*.html' -o -name '*.json' \) \
            -newer "$STAMP" -print -quit 2>/dev/null)
        if [[ -n "$changed" ]]; then
            touch "$STAMP"
            on_change
        fi
        sleep 2
    done
fi
