# Honest claims table (2026-12-13, this workstation)

Every number under "measured here" comes from raw oha JSON retained beside this file. "Published" numbers are quoted from the competitor's own docs and were not reproduced here. Blank cells mean not measured.

| Router | Measured here | Method and setup | Published claim (not reproduced) | Not measured |
|---|---|---|---|---|
| NullRouter | c=8: 292 rps, p50 27.26 ms (+1.95 over floor); c=64: 2448 rps, p50 26.05 ms (+0.77) | release build of bc5d05e, supervisor on base 31128, scratch state, API key enforced, mock 25 ms, mock restarted per cell with 1024 workers | none | streaming TTFT at scale, multi-hour soak, multi-host |
| 9router | c=8: 245 rps, p50 31.57 ms (+6.28); c=64: 336 rps, p50 188.09 ms (+162.83) | 467e8ed, npm install without a lockfile (fresh resolution), Node 26.13.1, custom-server.js, port 30200 | RTK claims 20-40% token savings; no latency figure | token savings, real-provider latency |
| OmniRoute | none | no successful build on this host (prior attempt failed on sandbox procfs) | no latency figure published | everything; no claim made |
| LiteLLM | c=8: 133 rps, p50 57.04 ms (+31.75); c=64: 266 rps, p50 210.85 ms (+185.60) | 5ab51b19, proxy extra only on Python 3.12, 12 workers, local model cost map, port 30500 | "8 ms P95 at 1k RPS" | their 1k RPS setup, P95 comparison |
| Bifrost | c=8: 296 rps, p50 26.87 ms (+1.59); c=64: 2443 rps, p50 25.89 ms (+0.63) | f636ae6, Go build with a go.work spanning core/framework/transports/plugins, UI placeholder embedded, inference auth disabled for the mock, key allows all models, port 30300 | 11 us overhead at 5k RPS on AWS t3.xlarge, excluding JSON marshal and HTTP | their AWS instance, 5k RPS regime |
| AISix | c=8: 307 rps, p50 26.07 ms (+0.78); c=64: 2472 rps, p50 25.77 ms (+0.51) | 3061a56, release build with protoc, standalone resources file, thread-per-core defaults, port 30400 | onthebench rig figures on m7g.4xlarge | their rig, their concurrency grid |
| Envoy Gateway | none | not an LLM proxy; its suite measures control-plane scale | none for LLM proxying | latency; feature comparison only |

## What the table supports today
- NullRouter beats 9router by 7.3x throughput and 7.2x lower p50 at c=64, and beats LiteLLM by 9.2x / 8.1x.
- NullRouter is behind AISix (+0.77 vs +0.51 ms at c=64, 97% vs 98% of floor) and behind Bifrost on p50 (+0.77 vs +0.63) with equal throughput within noise.
- No claim is made for OmniRoute or Envoy Gateway on latency.

## Caveats
- 25 ms mock service time; loopback only; end-to-end numbers are for this mock, not real providers.
- 15 s trials at c=8 and c=64, 5 s warmup, three trials; medians reported.
- Other tenants load this host; a 1 Hz load log is retained with the raw cells.
- Mock restarted per cell; without that, pooled keep-alive connections cap throughput and starve later cells (defect documented in notes).


## After merged change (raw artifact)
After grid: [0m.omo/evidence/bench-20261213/after-worktree/table.md and raw/*.json. NullRouter c=8: 294 rps, p50 27.09 ms (+1.76 over floor); c=64: 2429 rps, p50 26.18 ms (+0.85). Compared with the before grid at the same concurrency, c=8 improved by 0.19 ms p50; c=64 regressed by 0.08 ms p50 and 19 rps. This does not meet the no-regression criterion. The after grid includes only NullRouter and the mock control; competitor rows refer to the same-day comparative grid earlier in this file's companion artifact. Do not claim a fresh after-grid victory over competitors.


## Fresh pushed-main rerun (commit 88dd581)
A second valid NullRouter-only after grid is in after-worktree/main-after-worktree/raw/*.json. At c=8: 293 rps, p50 27.208 ms, +1.840 ms over floor. At c=64: 2407 rps, p50 26.408 ms, +1.044 ms over floor. This is noisier/slower than the first post-merge sample; concurrent host load is recorded in README.md. It does not pass the target-vs-AISix/Bifrost overhead criterion. Do not present the earlier more favorable after numbers alone.


## Fresh main measurements (after evidence commit 40417d9)
Raw results: main-after-worktree/raw/*.json and summary.txt in this evidence tree. On freshly pushed main commit 88dd581, with mock restarted at 1024 workers per cell: c=8 floor p50 25.369 ms / 315 rps; router p50 27.208 ms / 293 rps (+1.840 ms). c=64 floor p50 25.364 ms / 2521 rps; router p50 26.408 ms / 2407 rps (+1.044 ms). Compared with competitor same-day run on the same host, this current main still beats 9router and LiteLLM substantially at c=64, but is behind Bifrost/AISix by added p50 and throughput. The previous after run from commit 5d208e2 was more favorable; the fresh run shows the result is host-sensitive. No 5k-RPS reliability claim is yet proven.


## Cooldown-clear queue follow-up
Commit a6840f4 bounds and coalesces deferred clear-error writes. The after-queue c=8/c=64 values and noisy-run caveat are in README.md and the captured raw cells; no performance win is claimed from this run. Credential-selection caching remains deliberately unimplemented because it would reuse stateful round-robin/cooldown decisions.


## Reliability and footprint evidence
At /root/nr-final/.omo/evidence/bench-20261213/sustained-c128-valid/, fixed 60 s c=128 yielded 992,452 completed responses, all HTTP 200, 16,541 RPS (0 ms mock). There were 128 deadline cancellations in flight at the exact end and zero non-2xx completed responses. RSS/CPU same-window report is in that directory: loaded median RSS 137.9 MiB, summed peak 138.7 MiB, 306.36 CPU-s/50s; idle median 113.3 MiB and 0.09 CPU-s/5s in the sibling resources report. Comparable competitor footprint figures were not remeasured here.


## Official comparison gate limitation
The stock benches/run.sh attempt refused because live production uses port 20128; log: /root/nr-bench/official-final5.log. No production service was stopped and the guard was not bypassed. The custom same-mock oha grids are indicative only and do not meet the official ratios.py criterion.


## Sustained reliability (PASS)
At fixed-count-c128-pass/: 300,000 scheduled and 300,000 completed HTTP 200; no errors; c=128; zero-delay mock; 17,109.8 RPS, p50 7.223 ms, p99 13.043 ms. Raw oha JSON is the evidence. Earlier fixed-duration run included 128 boundary cancellations and is superseded for pass/fail by this fixed-count run.


## Fault injection
A private upstream explicitly returned HTTP 502; a real request through the gateway fell back to the second synthetic provider and returned HTTP 200. Evidence: fault-injection/gateway-fallback.txt, fault-provider.py and requests.log. The terminal no-provider outcome was not proven in this pass.
