#!/usr/bin/env bash
# Repeatable verification gate for NullRouter.
# Every check is logged under .dev-logs/verify/ and its exit code reported.
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT" || exit 1

LOG_DIR="$ROOT/.dev-logs/verify"
mkdir -p "$LOG_DIR"
STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
RUN_DIR="$LOG_DIR/$STAMP"
mkdir -p "$RUN_DIR"

# shellcheck disable=SC1091
. "$HOME/.cargo/env" || exit 1

failures=0
results=()

run_check() {
    local name="$1"
    shift
    local log="$RUN_DIR/${name}.log"
    printf '\n=== %s ===\n' "$name"
    if bash -lc "$*" > "$log" 2>&1; then
        printf '%s=0  log=%s\n' "$name" "$log"
        results+=("$name=0")
    else
        local rc=$?
        printf '%s=%d  log=%s\n' "$name" "$rc" "$log"
        results+=("$name=$rc")
        failures=$((failures + 1))
    fi
}

run_check fmt "cd '$ROOT' && cargo fmt --all -- --check"
run_check pricing_check "cd '$ROOT' && python3 tools/modelsdev-pricing.py --check"
run_check wasm_check "cd '$ROOT' && cargo check -p nullrouter-dashboard-wasm --target wasm32-unknown-unknown"
run_check native_build "cd '$ROOT' && cargo build --workspace --exclude nullrouter-dashboard-wasm"
run_check native_tests "cd '$ROOT' && cargo test --workspace --exclude nullrouter-dashboard-wasm"
run_check clippy_all "cd '$ROOT' && cargo clippy --workspace --exclude nullrouter-dashboard-wasm --all-targets"
run_check dashboard_tests "cd '$ROOT' && cargo test -p nullrouter-dashboard-wasm"
run_check css_build "cd '$ROOT/apps/dashboard-leptos' && npm run css"
run_check css_contract "cd '$ROOT' && cargo test -p nullrouter-dashboard-host --test css_contract"
run_check wasm_bundle "cd '$ROOT' && cargo build -p nullrouter-dashboard-wasm --lib --target wasm32-unknown-unknown --release && tmp=\$(mktemp -d services/dashboard-actix/static/.pkg-tmp.XXXXXX) && wasm-bindgen --target web --out-dir \"\$tmp\" --out-name dashboard_leptos target/wasm32-unknown-unknown/release/nullrouter_dashboard_wasm.wasm && rm -rf services/dashboard-actix/static/pkg.old && if [[ -d services/dashboard-actix/static/pkg ]]; then mv services/dashboard-actix/static/pkg services/dashboard-actix/static/pkg.old; fi && mv \"\$tmp\" services/dashboard-actix/static/pkg && rm -rf services/dashboard-actix/static/pkg.old"

BASE="${NULLROUTER_BASE_PORT:-20128}"
STATE=$((BASE + 6))
DASHBOARD=$((BASE + 2))
run_check gateway_health "curl -fsS http://127.0.0.1:${BASE}/api/health"
run_check state_health "curl -fsS http://127.0.0.1:${STATE}/health"
run_check models "curl -fsS http://127.0.0.1:${BASE}/v1/models -o /dev/null"
run_check dashboard_html "curl -fsS http://127.0.0.1:${DASHBOARD}/dashboard -o /dev/null"
run_check wasm_asset "curl -fsS http://127.0.0.1:${DASHBOARD}/pkg/dashboard_leptos_bg.wasm -o /dev/null"
run_check css_asset "curl -fsS http://127.0.0.1:${DASHBOARD}/assets/dashboard/app.css -o /dev/null"
run_check display_font "curl -fsS http://127.0.0.1:${DASHBOARD}/assets/fonts/space-grotesk-latin-wght-normal.woff2 -o /dev/null"
run_check mono_font "curl -fsS http://127.0.0.1:${DASHBOARD}/assets/fonts/jetbrains-mono-latin-wght-normal.woff2 -o /dev/null"

printf '\n=== SUMMARY ===\n'
for result in "${results[@]}"; do
    printf '%s\n' "$result"
done
printf '\nfailures=%d run_dir=%s\n' "$failures" "$RUN_DIR"
exit "$failures"
