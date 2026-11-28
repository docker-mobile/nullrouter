# 📑 REST & Streaming API Reference

NullRouter provides both OpenAI-compatible and Anthropic-compatible HTTP/SSE endpoints.

---

## 🌐 Base URL Coordinates
- **OpenAI Standard**: `http://localhost:20128/v1`
- **Anthropic Standard**: `http://localhost:20128`
- **Management & Metrics**: `http://localhost:20128/api`

---

## 1. OpenAI Chat Completions

### `POST /v1/chat/completions`

Creates a model completion for a given conversation. Supports standard JSON responses and Server-Sent Event (SSE) streams.

#### Request Headers:
```http
Content-Type: application/json
Authorization: Bearer nullrouter-local
```

#### Request Body Schema:
```json
{
  "model": "auto",
  "messages": [
    {
      "role": "system",
      "content": "You are an expert Rust systems programmer."
    },
    {
      "role": "user",
      "content": "Explain Pingora's fast-path dispatch mechanism."
    }
  ],
  "temperature": 0.7,
  "max_tokens": 4096,
  "stream": true,
  "reasoning_effort": "medium"
}
```

#### Streaming SSE Response Event:
```http
HTTP/1.1 200 OK
Content-Type: text/event-stream
Cache-Control: no-cache
Connection: keep-alive
server: pingora

data: {"id":"chatcmpl-null-01","object":"chat.completion.chunk","created":1789418000,"model":"claude-opus-5","choices":[{"index":0,"delta":{"role":"assistant","content":"Pingora"},"finish_reason":null}]}

data: {"id":"chatcmpl-null-01","object":"chat.completion.chunk","created":1789418000,"model":"claude-opus-5","choices":[{"index":0,"delta":{"content":" uses"},"finish_reason":null}]}

data: [DONE]
```

---

## 2. Model Discovery

### `GET /v1/models`

Returns the aggregated catalog of all active upstream models, combo aliases, and local models.

#### Response:
```json
{
  "object": "list",
  "data": [
    {
      "id": "auto",
      "object": "model",
      "created": 1789400000,
      "owned_by": "nullrouter-combo"
    },
    {
      "id": "claude-opus-5",
      "object": "model",
      "created": 1789400000,
      "owned_by": "anthropic"
    },
    {
      "id": "deepseek-v4-pro",
      "object": "model",
      "created": 1789400000,
      "owned_by": "deepseek"
    }
  ]
}
```

---

## 3. Anthropic Messages API

### `POST /v1/messages` (or `/messages`)

Native Anthropic schema support for Claude Code and Anthropic SDKs.

#### Request Schema (per `models.dev` `anthropic` — e.g. `claude-opus-5` 2026-07-24):
```json
{
  "model": "claude-opus-5",
  "max_tokens": 8192,
  "thinking": {
    "type": "enabled",
    "budget_tokens": 4096
  },
  "messages": [
    {
      "role": "user",
      "content": "Refactor this function into zero-copy Rust."
    }
  ]
}
```

---

## 4. API Key Management

### `POST /api/keys`
Issues a router API key. A key may carry scoped access: `allowedModels` (provider/model ids) and `allowedCombos` (combo names). An empty or absent list is unrestricted — existing scope-less keys keep working unchanged.
```json
{
  "name": "codegen-agent",
  "allowedModels": ["anthropic/claude-sonnet-4.5", "openai/gpt-5"],
  "allowedCombos": ["fast-pair"]
}
```
The secret is returned ONCE in the create response (`key` field) and never again; the list views return a mask.

### `PUT /api/keys/{id}`
Toggles `isActive` and/or replaces the scopes (`allowedModels`/`allowedCombos`). Sending a field replaces that allow-list; omitting both leaves today's behavior for the key.

### Scope enforcement on the inference path
While **Require API key** is enabled in Settings, every `/v1/*` call presents a key; a scoped key aiming at a model or combo outside its allow-list is denied before any provider contact:
```http
HTTP/1.1 403 Forbidden
Content-Type: application/json

{"error":"key_not_authorized_for_model","success":false}
```
`key_not_authorized_for_combo` names the combo variant. Matching is exact on the same resolved identities the routing path uses, so every spelling that routes to the same target behaves identically. A restricted key's request with no verifiable target is denied. An unrestricted key and every request while Require API key is off behave exactly as before scopes existed.

---

## 5. Provider Plugin Manifest

### `GET /api/v1/provider-plugin-manifest`
Serves the OmniRoute-compatible JSON provider plugin contract built from the compile-time registry: sidecar providers (Bifrost, CLIProxyAPI, sibling routers) read it and plug into this deployment without importing executor code, OAuth defaults, or process environment. Strong `ETag` (stable for the process lifetime; `If-None-Match` returns `304`), `Cache-Control: public, max-age=60`, and `X-OmniRoute-Provider-Manifest-Url` pointing at the endpoint. Only public registry metadata is emitted — OAuth secrets, credentials, and pool internals are excluded by construction.

---

## 6. Operational & Management Endpoints

### `GET /api/health`
Returns the operational health of the Pingora gateway and Actix microservices:
```json
{
  "status": "ok",
  "gateway": "healthy",
  "uptime_seconds": 86400,
  "active_connections": 12
}
```

### `GET /api/metrics`
Prometheus-compatible scraping endpoint for observability:
```
# HELP nullrouter_requests_total Total number of HTTP requests handled
# TYPE nullrouter_requests_total counter
nullrouter_requests_total{route="/v1/chat/completions",status="200"} 45210
# HELP nullrouter_dispatch_latency_microseconds Gateway dispatch latency
# TYPE nullrouter_dispatch_latency_microseconds histogram
nullrouter_dispatch_latency_microseconds_bucket{le="50"} 44900
```
