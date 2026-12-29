# One-shot CWND admission retry — no production change
2026-12-29. **Test-only, rejected as a production change; no deployment.**

Source `3a1793b8a05db5bbe1e1022f549b3c566987994b` on `studio-pcm-one-shot-retry-lab`, built from the isolated multi-retry lab, originally based on tested idle PCM `2041a734dd85c0d1045edd06c6316e236fdc57b9`. Actual [CI run 52610046459](https://github.com/CatKeks/tailremote/actions/runs/52610046459): both matrix jobs green. Raw numeric results [44.1/16](https://github.com/CatKeks/tailremote/actions/runs/52610046459/artifacts/18182981497) and [48/24](https://github.com/CatKeks/tailremote/actions/runs/52610046459/artifacts/18182602921). Prior [multi-retry lab report](https://github.com/CatKeks/tailremote/blob/studio-pcm-fresh-retry-lab/docs/STUDIO-PCM-FRESH-RETRY-LAB.md) also recommended rejection.

**Narrow candidate:** only a pre-TSN congestion-window rejection; wait once 2ms holding the same original SPSC slot only if occupancy ≤2, same 20ms freshness budget. No packet retransmission, flight retry, reserve/cwnd/peer limit relaxation, new queue or admission on control/DTLS/peer failures. Second rejection drops; queue growth >2 discards the held head before waiting. Actual deterministic SCTP/queue tests confirm exactly one retry cap, release on growth, no TSN/handoff on permanent revoke and late callback cannot resurrect. Existing SCTP regression tests and both ASan/UBSan builds pass. Stable and stressed actual Chromium/host tests validate every received synthetic integer PCM sample, all reliable probes acknowledged, actual encoded H264/Opus traverses. Both policy builds differ only in lab compile flags; normal production build unchanged.

The repeated runs use the same seeded impairment schedule and 1.9Mbps synthetic 720p30 H264 plus 128kbps Opus. Native PCM profile v3, 240 frames at 44.1/16 or 160 at 48/24. Mild scenarios use 50–100/70–90 ordered or 80–100 reordered RTT distribution plus two 10ms downstream app-record loss intervals. Severe scenarios retain recurrent 40–60ms burst, 500ms interruption (arrivals to proxy dropped; already queued packets may still arrive), broader jitter and 2.6Mbps finite serialization bottleneck. Closed-loop schedules/packet count vary, not deterministic replay of identical encrypted datagrams. Actual bitrate/latency/physical device unknown. Primary two seeds run A/B in alternating order. No significance claim from two/one paired seeds.

Actual browser arrival traces were replayed after the live run through the unchanged production `StudioPCMPlayout` class at Robust v3-scaled target/128-frame quantum, stopping at last arrival rather than counting end-of-stream silence. Replay reports gaps/late/reanchor/underruns and delivered sample frames; **not actual acoustic output/audio-device clocks**, no worklet/server production modifications. Pre-wire losses include full/stale/transport/revoked (do not treat CWND→stale as recovery). Queue high-water is bounded producer-observed occupancy at publication; handoff age comes immediately after successful native SCTP/DTLS operation, not network delivery. p95 estimate uses 1ms bins.

### Physical comparability
Physical prior report 635/49,255 = 1.289% pre-wire rejects (591 congestion-window, 44 flight) with max arrival gap528ms/reanchors3/underruns7. Closest primary lab drop *rate* is recurrent-short-loss, median baseline 19.5/1470=1.327% pre-wire; these were primarily flight, not CWND, so do not equate exact mechanism. Mild primary cases baseline ≤1/1470 pre-wire (<0.07%) and no CWND rejection; no retry opportunity. High-load 24-bit stress had much heavier admission loss regardless of gentle nominal latency. A 528ms arrival gap exceeds Robust v3-16 ring span ~64×5.44ms, likely entails a resync; cumulative aggregate counters cannot identify its temporal cause. A 2ms retry cannot bridge a 500ms network-wide interruption.


### 16-bit (44.1 kHz, two paired seeds)

| Scenario | RX % B → C | pre-wire drops B → C | control p95 ms B → C | video decoded B → C | max arrival gap ms B → C | replay played frames B → C | replay reanchors/underruns B → C |
|---|---:|---:|---:|---:|---:|---:|---:|
| 2600kbps-shared-bottleneck | 36.67 → 34.22 | 869.5 → 893.0 | 473.6 → 528.9 | 63.0 → 50.0 | 313.3 → 274.6 | 108368 → 107648 | 4.5/6.5 → 2.5/3.5 |
| 500ms-outage | 89.69 → 90.37 | 107.0 → 97.0 | 444.6 → 361.4 | 184.0 → 184.0 | 598.7 → 618.9 | 306136 → 309616 | 1/2 → 1/2 |
| jitter-50-150ms | 99.97 → 99.97 | 0.5 → 0.5 | 157.6 → 161.4 | 210.0 → 210.0 | 40.3 → 39.3 | 346120 → 346568 | 0/0 → 0/0 |
| mild-ordered-50-100ms | 99.66 → 99.66 | 1.0 → 1.0 | 132.8 → 141.5 | 210.0 → 210.0 | 58.3 → 62.3 | 344400 → 344720 | 0/0 → 0/0 |
| mild-ordered-70-90ms | 99.69 → 99.69 | 0.5 → 0.5 | 136.5 → 136.1 | 210.0 → 210.0 | 60.4 → 60.5 | 344520 → 344712 | 0/0 → 0/0 |
| mild-reordered-80-100ms | 99.66 → 99.69 | 1.0 → 0.5 | 141.4 → 139.8 | 210.0 → 210.0 | 58.3 → 58.5 | 344720 → 344840 | 0/0 → 0/0 |
| recurrent-short-loss | 96.94 → 96.56 | 19.5 → 25.0 | 281.8 → 291.4 | 210.0 → 210.0 | 65.5 → 63.3 | 335376 → 334120 | 0/0 → 0/0 |
| stable-50ms | 99.93 → 99.97 | 1.0 → 0.5 | 65.4 → 65.8 | 240.0 → 240.0 | 16.0 → 15.8 | 347728 → 347784 | 0/0 → 0/0 |

### 24-bit (48 kHz, one paired seed)

| Scenario | RX % B → C | pre-wire drops B → C | control p95 ms B → C | video decoded B → C | max arrival gap ms B → C | replay played frames B → C | replay reanchors/underruns B → C |
|---|---:|---:|---:|---:|---:|---:|---:|
| 2600kbps-shared-bottleneck | 19.38 → 24.21 | 1840.0 → 1708.0 | 605.1 → 363.0 | 71.0 → 34.0 | 239.3 → 445.8 | 35392 → 68800 | 8/9 → 5/7 |
| 500ms-outage | 46.29 → 46.08 | 1235.0 → 1245.0 | 483.2 → 415.2 | 66.0 → 71.0 | 828.1 → 633.0 | 160896 → 157728 | 3/4 → 2/3 |
| jitter-50-150ms | 56.04 → 65.71 | 1008.0 → 788.0 | 272.3 → 233.4 | 55.0 → 38.0 | 155.2 → 164.0 | 202592 → 240288 | 0/1 → 1/2 |
| mild-ordered-50-100ms | 65.25 → 61.83 | 799.0 → 864.0 | 247.4 → 224.3 | 37.0 → 44.0 | 197.2 → 104.3 | 234912 → 232960 | 2/4 → 0/0 |
| mild-ordered-70-90ms | 60.92 → 57.83 | 887.0 → 958.0 | 341.8 → 266.0 | 27.0 → 48.0 | 369.0 → 201.9 | 220064 → 207040 | 2/3 → 1/2 |
| mild-reordered-80-100ms | 55.83 → 55.04 | 1021.0 → 1030.0 | 310.5 → 329.9 | 56.0 → 48.0 | 354.7 → 398.9 | 195968 → 208448 | 4/6 → 1/2 |
| recurrent-short-loss | 57.67 → 61.50 | 972.0 → 860.0 | 312.0 → 336.3 | 46.0 → 31.0 | 438.1 → 213.9 | 217120 → 220320 | 1/2 → 1/2 |
| stable-50ms | 99.88 → 100.00 | 3.0 → 0.0 | 66.3 → 65.9 | 240.0 → 240.0 | 17.9 → 14.7 | 378656 → 379136 | 0/0 → 0/0 |


### Final engineering decision
- **No general benefit/no production merge.** Three mild primary cases received ~99.66–99.69% both, zero deferrals/recoveries, zero replay reanchors or underruns. Recurrent physical-sized pre-wire drop rate worsened 19.5→25 (1.33→1.70%), no CWND retry opportunity; RX96.94→96.57%. Constrained primary path pre-wire869.5→893, receiver36.67→34.22%, control p95 473.65→528.9ms, decoded video63→50 despite median20 recovered. Replay played108,368→107,648. This does not justify changing the transport.
- Primary outage receives a small +0.68 percentage point, but arrival gap grows 598.7→618.9ms and replay still has one reanchor/two underruns. Neither approach restores media during path interruption. 24-bit results inconsistent: e.g. constrained receiver19.38→24.21% but video71→34, max gap239→446ms; mild 70–90ms receiver60.92→57.83%, before-wire887→958. Differences sometimes appear with zero deferrals, indicating timing variation.
- Bounded policy safety confirmed in lab: primary queue high-water≤2, 24-bit≤3; post-handoff max ≤4.191ms in observed one-shot runs, primary max4.189ms, candidate p95 upper≤3ms across both depths. But safety alone is insufficient to adopt when audio+video+control tradeoffs are not reliably positive. All reliable probes acked in every run.
- Retain the proven shipping transport, original bounded age and PR-SCTP limits. Optional comfort/fallback may reduce prolonged audible corruption after loss, not claim seamless recovery during outage. Future diagnosis should correlate time-windowed native admission/recovery/flight and browser arrival events, preserving privacy; independent native hybrid/transport experiments are separate from this UI/PCM release.
