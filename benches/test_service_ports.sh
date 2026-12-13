#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

# The resource sampler defaults to every port in the derived service range.
NULLROUTER_BASE_PORT=33128 bash "$ROOT/benches/resources.sh" \
  --label port-contract --seconds 0 --out "$TMP/resources" > "$TMP/resources.log"
grep -q 'ports: 33128,33129,33130,33131,33132,33133,33134,33135' "$TMP/resources.log"

# An invalid range must fail clearly instead of wrapping an offset past u16.
if NULLROUTER_BASE_PORT=65530 bash "$ROOT/benches/resources.sh" \
  --label bad-port --seconds 0 --out "$TMP/invalid" > "$TMP/invalid.log" 2>&1; then
  echo 'overflowing base port unexpectedly succeeded' >&2
  exit 1
fi
grep -q 'must be in 1..65528' "$TMP/invalid.log"

# The serve script derives its service map before touching binaries or listeners.
grep -Fq '"nullrouter-state:${NULLROUTER_STATE_PORT:-$((BASE_PORT + 6))}"' "$ROOT/benches/serve.sh"
grep -Fq '"nullrouter-gateway:$BASE_PORT"' "$ROOT/benches/serve.sh"

echo 'service port derivation checks passed'
