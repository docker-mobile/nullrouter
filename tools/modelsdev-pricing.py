#!/usr/bin/env python3
"""Rebuild crates/providers/data/pricing.json from https://models.dev/api.json.

models.dev is the pricing source of truth; the committed table is a generated
artifact of this tool, exactly like the other data/*.json tables. Regenerating
needs the network; the committed file is what ships.

`--check` validates the committed table hermetically (no network): it parses,
requires the five rate fields per entry, sorted keys, and the minimum entry
bound, so a truncated or hand-edited table cannot pass the gate.

Field mapping from models.dev:
  cost.input        -> input
  cost.output       -> output
  cost.cache_read   -> cached
  cost.cache_write  -> cache_creation
  (no reasoning equivalent: reasoning tokens bill at the output rate)
"""

import json
import sys
import urllib.request
from pathlib import Path

TABLE = Path(__file__).resolve().parent.parent / "crates" / "providers" / "data" / "pricing.json"
API_URL = "https://models.dev/api.json"
FIELDS = ("input", "output", "cached", "cache_creation", "reasoning")
# models.dev prices ~9k models; a healthy fetch carries thousands. A truncated
# or empty payload must fail the regen rather than silently shrink the table.
MIN_ENTRIES = 1000


def fetch_and_build() -> dict:
    request = urllib.request.Request(
        API_URL,
        headers={"User-Agent": "nullrouter-pricing-gen/1.0"},
    )
    with urllib.request.urlopen(request, timeout=120) as response:
        api = json.load(response)
    entries: dict = {}
    for provider in api.values():
        for model_id, model in (provider.get("models") or {}).items():
            cost = model.get("cost") or {}
            if "input" not in cost or "output" not in cost:
                continue
            output = float(cost["output"])
            entry = {
                "input": float(cost["input"]),
                "output": output,
                "cached": float(cost.get("cache_read", 0.0) or 0.0),
                "cache_creation": float(cost.get("cache_write", 0.0) or 0.0),
                "reasoning": output,
            }
            entries[model_id] = entry
            if "/" in model_id:
                bare = model_id.rsplit("/", 1)[-1]
                entries.setdefault(bare, entry)
    if len(entries) < MIN_ENTRIES:
        raise SystemExit(
            f"models.dev fetch produced {len(entries)} entries; expected at least {MIN_ENTRIES}"
        )
    return dict(sorted(entries.items()))


def check() -> int:
    try:
        table = json.loads(TABLE.read_text())
    except (OSError, json.JSONDecodeError) as error:
        print(f"FAIL {TABLE}: {error}")
        return 1
    defects = []
    keys = list(table.keys())
    if keys != sorted(keys):
        defects.append("keys are not sorted")
    if len(keys) < MIN_ENTRIES:
        defects.append(f"{len(keys)} entries; expected at least {MIN_ENTRIES}")
    for key, rates in table.items():
        if not isinstance(rates, dict):
            defects.append(f"{key}: not an object")
            continue
        missing = [field for field in FIELDS if field not in rates]
        if missing:
            defects.append(f"{key}: missing {', '.join(missing)}")
        for field in FIELDS:
            if field in rates and not isinstance(rates[field], (int, float)):
                defects.append(f"{key}.{field}: not a number")
    if defects:
        for defect in defects:
            print(f"FAIL {defect}")
        return 1
    print(f"pricing_check ok ({len(keys)} entries)")
    return 0


def main() -> int:
    if "--check" in sys.argv:
        return check()
    table = fetch_and_build()
    TABLE.write_text(json.dumps(table, indent=2) + "\n")
    print(f"wrote {TABLE} ({len(table)} entries)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
