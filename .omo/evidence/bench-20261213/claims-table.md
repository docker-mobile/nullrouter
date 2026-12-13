# Honest claims table (2026-12-13, this workstation)

Every local figure below comes from raw oha JSON. Vendor figures are documented claims, not independently reproduced. Results use a 25 ms loopback mock and do not predict real-provider latency.

| Router | Measured here | Method / setup | Published claim (not reproduced) | Not measured |
|---|---|---|---|---|
| NullRouter | c=8: 292 rps, p50 27.26 ms (+1.95 over floor); c=64: 2448 rps, p50 26.05 ms (+0.77). Fresh main rerun: c=8 +1.84 ms; c=64 +1.04 ms. | Synthetic key, disposable stack; before and after raw cells retained in sibling evidence dirs. | None | Official S1-S6 ratios comparison; real providers; stable c64 overhead advantage |
| 9router | c=8 245 rps, p50 31.57 ms; c=64 336 rps, p50 188.09 ms. | Pin 467e8ed; no lockfile, fresh npm dependency resolution, Node 26.13.1. | RTK claims 20-40% token savings; no latency figure | Token savings, real-provider latency |
| OmniRoute | Not measured. | Pinned clone 6712946e did not build on this host (sandbox procfs limitation). | No latency claim used | Provider/feature performance, all latency |
| LiteLLM | c=8 133 rps, p50 57.04 ms; c=64 266 rps, p50 210.85 ms. | Pin 5ab51b19; proxy extra on Python 3.12, 12 workers, local cost map. | README claims 8 ms P95 at 1k RPS; not reproduced | Their 1k RPS setup/P95, real-provider latency |
| Bifrost | c=8 296 rps, p50 26.87 ms; c=64 2443 rps, p50 25.89 ms. | Pin f636ae6; Go workspace build; inference auth off for local mock. | Docs claim 11 us overhead at 5k RPS on AWS t3.xlarge, excluding JSON marshal and HTTP; not reproduced | AWS setup, 5k RPS figure |
| AISix | c=8 307 rps, p50 26.07 ms; c=64 2472 rps, p50 25.77 ms. | Pin 3061a56; release build, standalone resources, thread-per-core default. | onthebench rig figures on m7g.4xlarge; not reproduced | Their rig/grid, real-provider latency |
| Envoy Gateway | No LLM proxy latency measured; product surface surveyed from code. | Pin 1afc3f4; benchmark suite measures control-plane scale. | No like-for-like AI-router latency claim | Resource/config reload comparison on common rig |

## Artifacts
- Comparative c8/c64 raw runs: evidence README plus after-worktree, main-after-worktree and after-queue directories.
- Valid sustained fixed-count run: sustained-c128-valid/raw.json and verdict.txt (300,000/300,000 HTTP 200, 17,109.8 RPS, 0 errors). This is a zero-delay synthetic throughput probe, not an operating-latency or 5k-RPS proof.
- Footprint: resources directory has idle/loaded benches/resources.sh reports.
- Fault injection: fault-injection directory has explicit 502 injector, gateway fallback 200 and terminal no-fallback 502.
- Official benches/run.sh was refused because production holds :20128; refusal log is official-final5.log. No guard was bypassed.

## Supported conclusions
- The measured c64 synthetic-mock grid showed NullRouter ahead of 9router and LiteLLM and near Bifrost/AISix. Fresh main rerun was noisier and had higher added p50; do not claim current non-regression versus Bifrost/AISix.
- Captured pass evidence exists for 300k completed 2xx requests and for fallback after an explicit upstream 502.
- The official S1-S6 run.sh/ratios.py comparison remains pending: production owns port 20128, and no maintenance window or isolated host was authorized. The harness guard was not bypassed. No latency claim is made against OmniRoute or Envoy Gateway.
- The 18/18 full verify gate passed on isolated main; command log: /root/nr-bench/verify-main-final7.log.
