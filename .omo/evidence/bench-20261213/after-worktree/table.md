# Measured grid (2026-12-13, merged branch binaries built 2026-12-13 from 5d208e2)

Mock: mock-provider --sleep-ms 25 --workers 1024, restarted before every cell. oha -z 15s, 5 s warmup, 3 trials, 2xx-only cells, deadline aborts counted separately.

| router | concurrency | valid trials | median p50 ms | median p99 ms | median rps | added p50 ms | added p99 ms | throughput vs floor |
|---|---|---|---|---|---|---|---|---|
| mock-direct | 8 | 3/3 | 25.33 | 25.54 | 315 | +0.00 | +0.00 | 100% |
| nullrouter | 8 | 3/3 | 27.09 | 28.75 | 294 | +1.76 | +3.22 | 93% |
| 9router | 8 | 0 | n/a | n/a | n/a | n/a | n/a | n/a |
| bifrost | 8 | 0 | n/a | n/a | n/a | n/a | n/a | n/a |
| litellm | 8 | 0 | n/a | n/a | n/a | n/a | n/a | n/a |
| aisix | 8 | 0 | n/a | n/a | n/a | n/a | n/a | n/a |
| mock-direct | 64 | 3/3 | 25.34 | 26.17 | 2521 | +0.00 | +0.00 | 100% |
| nullrouter | 64 | 3/3 | 26.18 | 28.98 | 2429 | +0.85 | +2.81 | 96% |
| 9router | 64 | 0 | n/a | n/a | n/a | n/a | n/a | n/a |
| bifrost | 64 | 0 | n/a | n/a | n/a | n/a | n/a | n/a |
| litellm | 64 | 0 | n/a | n/a | n/a | n/a | n/a | n/a |
| aisix | 64 | 0 | n/a | n/a | n/a | n/a | n/a | n/a |

## Setup notes
- 9router: dependencies resolved without a lockfile (npm install), Node 26.13.1, custom-server.js.
- LiteLLM: proxy extra only, Python 3.12, 12 workers, local model cost map.
- Bifrost: inference auth disabled for the local mock, key allows all models, UI placeholder embedded.
- AISix: release build with protoc, standalone resources file, thread-per-core defaults.
- NullRouter: supervisor on base port 30128, scratch state, API key enforced.
- OmniRoute: not measured (no successful build here).
- Envoy Gateway: not an LLM proxy; no like-for-like latency cell. Compared on feature surface only.
- Other tenants load this host; per-second load log beside the results.
