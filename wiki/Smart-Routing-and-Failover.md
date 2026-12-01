# 🔀 Smart Routing & Failover Strategies

NullRouter's dynamic routing engine ensures that coding sessions never fail due to upstream rate limits, provider outages, or quota exhaustion.

---

## 🎯 Combo Models & Model Aliasing

Instead of hardcoding a specific provider model in your editor, NullRouter lets you use **Combo Aliases**. These are virtual model identifiers that point to prioritized fallback chains.

### Default Built-in Combos

| Combo Name | Target Models (in priority order) | Typical Use Case |
| :--- | :--- | :--- |
| `auto` | `claude-sonnet-4-6` ➔ `deepseek-v4-pro` ➔ `kiro-claude` | Best general coding agent setup (source: `models.dev` `anthropic`/`deepseek`) |
| `fast` | `gpt-5.6` ➔ `gemini-3.8-flash` ➔ `groq/qwen3.8-27b` | Autocompletion, quick inline edits |
| `smart` | `gpt-6-astra` ➔ `claude-opus-5` ➔ `deepseek-v4-flash` | Complex architectural reasoning |
| `coder` | `qwen3.8-coder` ➔ `devstral-2` ➔ `deepseek-v4-pro` | Dedicated code generation & test writing |

### Customizing Combos in the Dashboard
1. Go to **Dashboard** ➔ **Combos**.
2. Click **Create combo**.
3. Specify the name (e.g. `my-team-combo`).
4. Enter the models as `provider/model` ids, comma-separated (or one per line).
5. Save changes. Changes take effect immediately without restarting the gateway.

### Per-Combo Strategy Override
The dashboard's combo cards carry a **strategy override**: how that one combo picks among its own models, independent of the global default. The override lives on the settings projection and takes effect on the next request.

### Combo Ordering Strategies
NullRouter covers 12 of OmniRoute's 19 public strategies plus 9Router's `capacity` adapter, in zero-copy Rust (`services/runtime-actix/src/combo.rs`):

| Strategy | Orders by |
| :--- | :--- |
| `fallback` (also `priority`, `fill-first`) | Configured model order; a retriable failure advances to the next |
| `round-robin` | Rotating cursor per combo |
| `fusion` | Every panel model in parallel; a judge writes one answer |
| `weighted` | Configured weights |
| `p2c` (also `least-used`) | Power-of-two-choice over in-flight assignments |
| `cost-optimized` | Blended $/1M rate from the provider registry |
| `quota-share` | Backoff/quota pressure from observed 429s |
| `auto` | 16-factor scorer: health, quota, cost, latency p95, task fit |
| `capacity` | Forces vision/pdf-capable models onto image/PDF requests |
| `reset-aware` | Soonest quota relief among healthy connections (cooldown ladder) |
| `reset-window` (also `weekly-reset`, `reset-window-order`) | Connections whose quota reset lands inside the request horizon |
| `lkgp` | Sticks to the model the combo last led with while its signal stays healthy |

Four not yet ported — `context-relay`, `cache-optimized`, `headroom`, `pipeline` — read as `fallback` today; the mapping is documented at `ComboStrategy::from_settings`. `random`, `strict-random` and `context-optimized` landed as real arms (15 of the reference's 22 public strategies), and Context Relay marks account rotation in the request path (`services/runtime-actix/src/pipeline.rs`, `x-9r-context-relay: off` disables it per request).

---

## 🛡️ Failover Triggers & Circuit Breaking

When a client sends a completion request, `runtime-actix` manages the upstream request lifecycle:

```
[Client Request]
       │
       ▼
[Try Primary Provider]
       │
       ├──► 200 OK (Stream begins) ──────────► [Stream to Client]
       │
       ├──► 429 Too Many Requests ──┐
       ├──► 500 / 502 / 503 Outage ──┼───────► [Switch to Next Provider in Chain]
       └──► Timeout (>15s without data) ┘
```

### Transparent In-Flight Failover
If an upstream provider returns a 429 or 5xx status code **before** the first SSE token is yielded to the client, NullRouter immediately cancels the dead connection and dispatches the exact same payload to the next provider in the chain.
- The downstream IDE receives a continuous, unbroken response.
- No error dialogs appear in VS Code or Cursor.

### Circuit Breaker States
- **Closed (Healthy)**: All requests pass through normally.
- **Open (Unhealthy)**: After 3 consecutive network failures or a 429 rate limit with `retry-after`, the provider is locked out for 60 seconds (or the provider's `retry-after` header duration).
- **Half-Open (Testing)**: A single probe request tests recovery; on success, the provider is restored.

---

## 📊 Quota Tracking & Billing Cycle Resets

For subscription-based providers (like Claude Code or OpenAI Team):
- NullRouter tracks token consumption and approximate costs in real time.
- Users can set monthly token thresholds (e.g. 10,000,000 tokens).
- When a threshold is reached, NullRouter automatically demotes the subscription provider and routes traffic to the cheap tier until the configured billing cycle reset date.
