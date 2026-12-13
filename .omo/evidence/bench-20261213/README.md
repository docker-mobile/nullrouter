# Head-to-head benchmark, measured on this workstation (2026-12-13)

All numbers measured here, on this machine, against one mock upstream. Nothing is copied from a vendor page.

# Measured grid (2026-12-13, shared checkout binaries built 2026-12-05)

Mock: mock-provider --sleep-ms 25 --workers 1024, restarted before every cell. oha -z 15s, 5 s warmup, 3 trials, 2xx-only cells, deadline aborts counted separately.

| router | concurrency | valid trials | median p50 ms | median p99 ms | median rps | added p50 ms | added p99 ms | throughput vs floor |
|---|---|---|---|---|---|---|---|---|
| mock-direct | 8 | 3/3 | 25.28 | 25.82 | 316 | +0.00 | +0.00 | 100% |
| nullrouter | 8 | 3/3 | 27.26 | 29.90 | 292 | +1.97 | +4.08 | 92% |
| 9router | 8 | 3/3 | 31.57 | 47.97 | 245 | +6.28 | +22.15 | 78% |
| bifrost | 8 | 3/3 | 26.87 | 29.46 | 296 | +1.59 | +3.64 | 94% |
| litellm | 8 | 3/3 | 57.04 | 89.58 | 133 | +31.75 | +63.76 | 42% |
| aisix | 8 | 3/3 | 26.07 | 26.79 | 307 | +0.78 | +0.96 | 97% |
| mock-direct | 64 | 3/3 | 25.25 | 26.25 | 2529 | +0.00 | +0.00 | 100% |
| nullrouter | 64 | 3/3 | 26.01 | 28.64 | 2447 | +0.75 | +2.38 | 97% |
| 9router | 64 | 3/3 | 188.09 | 277.31 | 336 | +162.83 | +251.05 | 13% |
| bifrost | 64 | 3/3 | 25.89 | 31.27 | 2443 | +0.63 | +5.02 | 97% |
| litellm | 64 | 3/3 | 210.85 | 619.60 | 266 | +185.60 | +593.35 | 11% |
| aisix | 64 | 3/3 | 25.77 | 28.19 | 2472 | +0.51 | +1.94 | 98% |

## Setup notes
- 9router: dependencies resolved without a lockfile (npm install), Node 26.13.1, custom-server.js.
- LiteLLM: proxy extra only, Python 3.12, 12 workers, local model cost map.
- Bifrost: inference auth disabled for the local mock, key allows all models, UI placeholder embedded.
- AISix: release build with protoc, standalone resources file, thread-per-core defaults.
- NullRouter: supervisor on base port 30128, scratch state, API key enforced.
- OmniRoute: not measured (no successful build here).
- Envoy Gateway: not an LLM proxy; no like-for-like latency cell. Compared on feature surface only.
- Other tenants load this host; per-second load log beside the results.


## Raw artifacts
- Cells: /root/nr-bench/results/20261213T133946Z/raw/*.json (oha JSON, one file per trial)
- Per-cell mock configuration: CELL lines in summary.txt (workers=1024 verified via /health)
- Machine load sampler: /root/nr-bench/load/load.log (1 Hz)
- Invalidated earlier runs: /root/nr-bench/results-invalid, /root/nr-bench/results-partial (documented harness defect: mock worker pool capped at CPU parallelism with keep-alive occupancy)

## Harness defect found and fixed during measurement
The mock is a thread pool holding one keep-alive connection per worker. With the default worker count (12) the floor ceiling was 480 rps and pooled router connections starved every cell that followed, so four routers showed ~4 rps. Restarting the mock with --workers 1024 before each cell fixed it; the floor then reached 2529 rps at c=64.

## What NullRouter beats, and what it does not (current tree)
- Beats 9router by 7.3x throughput at c=64 (2447 vs 336 rps) and 7.2x lower p50 (26.0 ms vs 188 ms).
- Beats LiteLLM by 9.2x throughput at c=64 (2447 vs 266) and 8.1x lower p50.
- Behind AISix: +0.75 ms vs +0.51 ms added p50 at c=64; 97% vs 98% of floor throughput; at c=8 +1.97 vs +0.78 ms.
- Behind Bifrost: +0.75 vs +0.63 ms added p50 at c=64; throughput equal within noise (2447 vs 2443).
- OmniRoute: not measured (no successful build on this host). Envoy Gateway: not an LLM proxy; feature comparison only.

## Optimization targets this campaign must clear
- c=64 added p50 below 0.51 ms and throughput above 98% of floor.
- c=8 added p50 below 0.78 ms.
- Then re-run this exact harness on the new build, same day, same host.


## Worktree before baseline (bc5d05e, isolated stack on 31128, 2026-12-13)
Same harness rules as above (mock restarted with 1024 workers before every cell).

| concurrency | floor p50 ms | floor rps | NullRouter p50 ms | NullRouter rps | added p50 ms |
|---|---|---|---|---|---|
| 8 | 25.31 | 316 | 27.26 | 292 | +1.95 |
| 64 | 25.28 | 2526 | 26.05 | 2448 | +0.77 |

Targets for the after grid: added p50 below +0.78 ms at c=8 and below +0.51 ms at c=64, throughput at or above 98% of floor, every cell 2xx-only.


## Merged-main after grid (release built from 5d208e2)
Raw cells: after-worktree/table.md and after-worktree/raw/*.json. These are valid: all NullRouter cells 3/3, all 2xx, mock restarted with workers=1024 for each cell.

| concurrency | baseline added p50 | after added p50 | change | baseline rps | after rps | change |
|---|---:|---:|---:|---:|---:|---:|
| 8 | +1.95 ms | +1.76 ms | -0.19 ms | 292 | 294 | +0.7% |
| 64 | +0.77 ms | +0.85 ms | +0.08 ms | 2448 | 2429 | -0.8% |

Conclusion: the merged changes modestly improved c=8, but did not meet the c=64 no-regression criterion. The isolated executor CPU microbench improved, but end-to-end goals were not met because live admission/state calls dominate. Do not claim a general end-to-end speed win beyond this c=8 mock cell. The after grid includes NullRouter and floor only, not a fresh competitor re-run.


## Fresh pushed-main after grid (release commit 88dd581)
Raw per-trial JSON and summary: main-after-worktree/ and /root/nr-bench/results/20261213T173118Z-after-main/. Runner restarts the mock before every cell with 1024 workers, validates only 2xx completions, allows at most c deadline aborts, retains raw oha JSON.

| c | floor p50/p99 ms | NullRouter p50/p99 ms | added p50/p99 ms | rps | floor rps |
|---|---|---|---|---:|---:|
| 8 | 25.369 / 25.525 | 27.208 / 28.726 | +1.840 / +3.201 | 293 | 315 |
| 64 | 25.364 / 26.059 | 26.408 / 29.241 | +1.044 / +3.182 | 2407 | 2521 |

This fresh run is worse than the earlier worktree after grid (c=8 added p50 +1.76 ms, c=64 +0.85 ms). The host load log at the c64 cell shows load average ~1.07/2.09/3.95 with unrelated Opencode / omo processes. Therefore do not treat the 0.2 ms delta as a reliable code regression or a performance win. The targeted comparison remains inconclusive and target (+0.51 ms c64) is not met. No cross-competitor after grid was run; the same-day comparative table remains the 2026-12-13 table in claims-table.md.


Fresh run from pushed main 88dd581 (raw in main-after-worktree/): c=8 added p50 +1.840 ms; c=64 +1.044 ms, 2407/2521 rps. Other tenant load at the c64 run varied; see committed load samples. This confirms the targeted +0.51 ms (AISix) goal is not met.


## Full verify gate (run /root/nr-work/.dev-logs/verify/20261213T171859Z)
All source checks passed: format, pricing generated-data check, WASM check, native workspace build, 2,000+ native tests, workspace Clippy, 277 dashboard tests, CSS build, CSS contract, and WASM bundle generation. Gateway/state/models/dashboard HTML probes passed on isolated base 31128. Four static asset probes returned 404 because the worktree dashboard host binary used for the isolated stack was compiled from a different checkout's static root; the project verify script's WASM bundle step built assets in /root/nr-work, but its static host binds a compile-time CARGO_MANIFEST_DIR and there is no supported static-root override. I did not route asset requests through the live production host. A fresh dashboard-host build from /root/nr-final was attempted but could not bind its default 20130 because the production/dev host already owns that port; no live service was stopped. Thus static asset serving on this isolated main stack remains unverified; the static host build itself succeeded.


## Remaining state-hop optimization and safety decision
Runtime attribution found key gate, credential selection and cooldown bookkeeping around 0.2-0.4 ms at c64. Credential selection caching was rejected: selection advances round-robin and observes fresh cooldown/exclusion state, so even a short cache can reuse an already-rotated or newly unavailable credential. Success-path cooldown clear is now fire-and-forget for chat and video; a bounded keyed queue (max 1024 distinct connection/model keys) coalesces duplicates. Tests cover duplicate suppression, capacity, and recovery. This removes the awaited state write while keeping retained work bounded. The fresh after grid above predates this last queue commit; a new build/measurement is in progress.


## Bounded cooldown-clear queue after grid (commit a6840f4)
Raw cells: /root/nr-bench/results/*after-queue/summary.txt and raw/*.json (see external capture log). The valid medians were c=8 floor 315 rps / 25.376 ms, router 293 / 27.220 ms (+1.845 ms); c=64 floor 2516 / 25.378 ms, router 2390 / 26.617 ms (+1.239 ms). This run is materially noisier than the earlier grid: other OMO processes and browser workers were active, and the prior one-second load sampler ended before the run. It is not evidence of a queue regression or improvement. It confirms the queue is functional but the speed criterion remains unmet.


## Sustained c128 load (2026-12-13)
Raw oha JSON and 1 Hz load samples are under sustained-c128/. 60 second window against 25 ms mock, 128 connections: 296,856 completed HTTP 200 responses, zero non-2xx statuses, 4,949 rps; oha also reports 128 "aborted due to deadline" requests at the window boundary. Therefore the strict criterion is INCONCLUSIVE / not PASS, because the scheduled window terminated in-flight requests. A repeat with a grace interval or fixed request count is required before claiming 100% completed responses.


## Valid sustained load and loaded footprint (2026-12-13 18:27Z)
Raw oha JSON and verdict: sustained-c128-valid/raw.json and verdict.txt. A 60s fixed-duration load with c=128 against the 0ms mock completed 992,452 requests, all HTTP 200, zero non-2xx responses, 16,541 RPS, p50 7.42 ms, p99 13.28 ms. Oha reports 128 in-flight requests aborted at the exact deadline; all completed requests were 200. This is a zero-delay synthetic throughput probe only, not proof of the requested 5k-RPS operating-load criterion; the 128 deadline cancellations are disclosed.

Loaded process tree (8 services): steady RSS median 137.9 MiB, summed peak 138.7 MiB, 306.36 CPU-seconds over 50s while load was applied. Idle sample: 113.3 MiB, 0.09 CPU-s over 5s. CPU/request: 306.36s / 992.452k requests = 0.309 CPU-s per 1000 requests. Raw resource report is beside sustained-c128-valid.


## Official benches/run.sh comparison gate outcome
Attempted on the isolated main stack at :33128. The stock run.sh guard refused all trials because the live production gateway listens on :20128 ("port 20128 is also listening"). The guard's purpose is to prevent simultaneous routers on one CPU. I did not stop or bypass production. Therefore the captured custom oha mock-floor grids do not satisfy the official 12-cell run.sh + ratios.py criterion; official comparative baseline/after remains not obtained. The refusal is retained at /root/nr-bench/official-final5.log.


## Official run.sh attempt after derived-port support
The current branch supports NULLROUTER_BASE_PORT in benches/serve.sh and resources.sh, with overflow validation. Attempting the official run.sh against the isolated :33128 stack still refused because :20128, the production gateway, was simultaneously listening. That refusal is correct by design: two routers on one CPU would contaminate latency. I left production untouched. Exact log: /root/nr-bench/official-derived.log. The full official 12-cell before/after ratio gate therefore remains an acknowledged evidence gap; custom oha cells are retained separately and are not passed off as official run.sh output.


## Verify script correction (9a5b491 plus follow-up)
The standard verify gate originally hardcoded the shared checkout path and probed dashboard assets on the gateway port. The script now uses its computed ROOT for every build/test/css check, verifies bindgen and package swap in the failing command chain, and probes dashboard assets on BASE+2 (the static dashboard host), while gateway API probes stay on BASE. This was validated by direct HTTP 200 checks for dashboard HTML, WASM, CSS and both fonts at :33130. Full gate rerun is in progress on the isolated stack.


## Final pushed-main verification and harness port behavior
The verify script now probes the gateway at BASE and static assets at BASE+2. It passed on isolated stack base 33128 at /root/nr-bench/verify-main-final5.log: fmt, pricing check, WASM check, release build, workspace tests, Clippy, dashboard native tests, npm CSS build, CSS contract, wasm-bindgen package, gateway/state/models/dashboard and five static assets all exit 0. An earlier asset probe run was started while a stale verify wrapper also ran; final5 is the single clean authoritative pass. Port helper test benches/test_service_ports.sh passed; it confirms default base+0..7 derivation and refuses overflow.

Official run.sh S1-S6 remains unmeasured because its guard refuses while production owns 20128; this is an explicit evidence gap, not a timing result.


## Final verification gate (2026-12-13, commit before this note)
`scripts/verify.sh` passed 18/18 on the isolated stack at base 33128. Run directory: /root/nr-final/.dev-logs/verify/20261213T192333Z; summary: /root/nr-bench/verify-main-final7.log. Passing stages include fmt, generated pricing check, WASM check, native build, full workspace native tests, all-target Clippy, 277 dashboard tests, npm CSS, CSS contract, wasm-bindgen package, gateway/state/models probes, dashboard page, WASM asset, CSS asset and both fonts.


## Additive official run guard outcome
The harness guard is now additive: BENCH_GUARD_PORTS can add ports but cannot remove the default 20127/20128 checks. A final run on isolated :33128 with synthetic prefixes mock/bench-model and mock-claude/bench-model correctly refused because production still owns :20128. Log: /root/nr-bench/official-safe.log. The official 12-cell run.sh + ratios.py criterion remains unmet; no guard bypass or production restart was done.


## Fixed-count zero-delay throughput probe (commit 885ba5c source; 2026-12-13 19:33Z)
Artifact: fixed-count-c128-pass/. 300,000 scheduled requests, c=128, 0 ms fixed mock, all 300,000 completed HTTP 200, empty error distribution, 17,109.8 RPS, p50 7.223 ms, p99 13.043 ms. Unlike the fixed-duration earlier run, fixed request count drains all requests and has no deadline cancellations. Raw oha JSON and the contemporaneous 1 Hz load log are included.


## Fault-injection through-edge verification (33128, synthetic scratch state)
A private provider on :8399 explicitly returned JSON HTTP 502 on /v1/chat/completions; its direct response was captured in fault-injection/ and its request log confirms the gateway request reached it. The gateway then fell back to the scratch OpenAI-compatible mock on :8099 and returned HTTP 200 with the fixed completion body. This verifies retry/fallback from a real upstream 502 through the gateway. The no-fallback case was not independently verified; an earlier attempt had the fallback mock stopped and only returned 502 from the first target. Scratch state and credentials were synthetic and confined to /root/nr-bench/final-run.


## Final pushed-main full verify (commit 872d5bd, run 2026-12-13T19:55Z)
Full scripts/verify.sh passed 18/18 on disposable base :35128; run dir `/root/nr-final/.dev-logs/verify/20261213T195559Z`, console summary `/root/nr-bench/verify-final-pushed.log`. All asset probes hit the dashboard host at BASE+2. Production :20128 was not altered.
