# Guard recovery experiment — measured on synthetic authenticated QUIC

Source commit: [92ea2ba0f75e89de4a17ebf5b30f09cdbab0c97a](https://github.com/CatKeks/tailremote/commit/92ea2ba0f75e89de4a17ebf5b30f09cdbab0c97a).
[CI 52607547409](https://github.com/CatKeks/tailremote/actions/runs/52607547409), recorded 2026-12-29 UTC.
Linux x64, Windows x64, macOS 15 Intel runners passed all 12 unit tests and bounded actual encrypted UDP workloads. macOS ARM still queued at the time of this report. `MACOSX_DEPLOYMENT_TARGET=13.0` is set in the job; the OS that executed it was macOS 15, **not** the user's Ventura 13.7.8. No hardware/device or WAN test, no release, no main merge.

## Why this iteration

In the prior guarded lab a CUBIC congestion-window/RTT estimate was used as a gate for returning to PCM. Once fallback became app-limited, the estimate could remain too low indefinitely even after actual path recovery. This branch measures the ratio of exact PCM blocks *played* against the sender's admitted PCM prefix for those source blocks, and probes the path instead of trusting an app-limited estimate. Exact restoration is not inferred from absence of queue errors.

- Full PCM + actual Opus backup; two bad intervals (12% queue replacements, 7% concealment, or <88% exact/admitted) after 500ms startup grace trigger fallback.
- Fallback maintains the Opus body, video remains nonzero. After 750ms cooldown plus two fresh healthy reports, probe 25% of PCM source groups (10ms groups; every fourth group). Then 50%, 75%, and 100%.
- Each level gets at least 750ms; feedback must pass stage start and cover ≥20 admitted and ≥80 played blocks and ≥250ms of evaluation. Ratio ≥92% exact/admitted and conceal ≤7% is the promotion criterion. Failure/stale reports back off (to 3s max). Return to full after proving the 100% probe.
- During probing video target ≤500 kbps, fallback ≤1.5 Mbps, floor 240 kbps. Existing bounded queues/deadlines, 150ms media playout budget, authenticated QUIC and real libopus unchanged.
- The controller is conservative; valid fraction may worsen under persistent loss due to probing, and the 150ms deadline is not magic. Do not select this configuration by default based only on transient recovery.

## Measured output

Linux 5s cases unless indicated; Windows/macOS quick cases 2s and Windows transient 12s. Simulated one-way delay 25–75ms (= 50–150ms path RTT before additional scheduling), reorder, deterministic seeded loss (actual packet schedules differ by runner), capacities shown. Exact and Opus fractions sum with concealment to 100%. Valid = exact + actual decoded Opus; PLC/fade/mute are not valid. Exact includes only original current PCM or bit-equal XOR recovery.

| Platform | Path/case | Exact PCM | Actual decoded Opus | Concealment (PLC/fade/mute) | Final PCM level | Full recoveries |
|---|---|---:|---:|---:|---:|---:|
| Linux | guard-clean192 | 100.00% | 0.00% | 0.00% | 4 | 0 |
| Linux | guard-6m-loss05-192 | 56.95% | 37.95% | 5.10% | 3 | 0 |
| Linux | guard-2m6-loss05-128 | 58.00% | 37.65% | 4.35% | 3 | 0 |
| Linux | guard-2m6-loss3-128 | 14.30% | 77.30% | 8.40% | 0 | 0 |
| Linux | guard-6m-loss3-192 | 16.90% | 74.40% | 8.70% | 0 | 0 |
| Linux | guard-6m-gap656-192 | 33.75% | 32.00% | 34.25% | 2 | 0 |
| Linux | guard-44-2m6-loss05-128 | 56.94% | 38.87% | 4.19% | 3 | 0 |
| Linux | guard-transient-12s-192 | 65.15% | 33.60% | 1.25% | 4 | 1 |
| Linux | guard-gap656-recover12-192 | 70.88% | 16.79% | 12.33% | 4 | 1 |
| Windows | guard-clean192 | 100.00% | 0.00% | 0.00% | 4 | 0 |
| Windows | guard-2m6-loss05-128 | 94.13% | 1.38% | 4.50% | 4 | 0 |
| Windows | guard-2m6-loss3-128 | 25.50% | 56.50% | 18.00% | 1 | 0 |
| Windows | guard-44-2m6-loss05-128 | 90.88% | 2.18% | 6.94% | 4 | 0 |
| Windows | guard-transient-12s-192 | 64.54% | 33.75% | 1.71% | 4 | 1 |
| macOS Intel | guard-clean192 | 100.00% | 0.00% | 0.00% | 4 | 0 |
| macOS Intel | guard-2m6-loss05-128 | 91.75% | 3.88% | 4.38% | 4 | 0 |
| macOS Intel | guard-2m6-loss3-128 | 22.25% | 58.00% | 19.75% | 1 | 0 |
| macOS Intel | guard-44-2m6-loss05-128 | 80.95% | 15.24% | 3.81% | 0 | 0 |

Linux transient: 6Mbps → 2.6Mbps +3% drop from 2–4s → 6Mbps, 12s run. First full recovery at **9.033s**, 5.033s after simulated restoration; one failed probe, no second fallback after recovery. Last 3 source seconds 400/400/401 exact blocks, 0 concealment. 326/360 complete video, 240/240 reliable control replies.

Linux full 656ms outage: blackout 1.500–2.156s; first 4 contiguous valid blocks at +874ms after end. First full PCM recovery at **6.773s**, 4.617s after end. Last 5 source seconds 100% exact. 299/360 video complete and 240/240 control replies. An actual total delivery outage cannot be restored by bitrate or XOR; the missing information is unavailable before deadlines.

## Physical evidence motivating these cases

One recent browser SCTP screenshot (not this QUIC lab): direct RTT sample 66ms; selected 44.1k/16 PCM v3 240-frame path. About 49k host queued; DTLS 48,620; transport rejected 635 (cwnd 591, flight 44), no full/stale; RX 48,656; playout gaps 460; max arrival gap 528ms; queue 41 vs target 28; 7 underruns, 3 reanchors, skipped 349, dropped 4. Audible brief crunch coincided with red HUD. These counters have independent timing/snapshot boundaries and should not be force-balanced. Transport rejection is **sender admission**, not necessarily UDP packet loss. Simulated 656ms total outage is a stronger stress case, not a reconstruction of actual route/cause.

## Reproduction

```bash
cd native-hybrid-lab
cargo test --locked --release
cargo run --locked --release -- --seconds 5 --guarded-only
cargo run --locked --release -- --case guard-transient-12s-192
cargo run --locked --release -- --case guard-gap656-recover12-192
```

All traffic in the lab is localhost through an impairment proxy, two ephemeral mTLS Quinn endpoints. Original deterministic synthetic chirp/noise only, artificial video payloads in this branch. Wire/decoder/callback demonstration with actual H264 is developed separately from this checkpoint.
