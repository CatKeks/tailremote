# Fresh PCM admission retry experiment — reject multi-retry
2026-12-29. **Test-only, not production, no deployment.**

Physical context: ~49,255 PCM packets queued, 48,620 handed, 635 pre-wire transport rejects (591 congestion-window, 44 flight). This equals 1.289% rejected; 93.1% of rejects were congestion-window. A reported 528ms arrival gap, three reanchors and seven underruns cannot be attributed to aggregate counters alone. T3 can abandon old PR chunks, but they continue counting toward the finite flight limit until cumulative FORWARD-TSN acknowledgement; 500ms interruption is not repairable by a 20ms local queue.

Lab branch `studio-pcm-fresh-retry-lab`, source `7e2d227a654fd25af36c4971317a0c648908e159`, based on tested idle PCM source `2041a734dd85c0d1045edd06c6316e236fdc57b9`. Actual CI [52609363850](https://github.com/CatKeks/tailremote/actions/runs/52609363850), both jobs green; prior independent run [52609065078](https://github.com/CatKeks/tailremote/actions/runs/52609065078). Green means harness safety/integrity passed, not performance acceptance.

Compare baseline versus lab-only repeated pre-TSN CWND/flight admission attempts at 2ms cadence. Candidate holds its original SPSC head (same 8-slot limit) and original enqueue age max 20ms; never retransmits transmitted PCM or relaxes congestion/window/reliable reserve. Peer/control/DTLS/other reject immediately. Stop/revoke clears deferred packet, late readiness cannot resurrect it. Portable exact queue and deterministic SCTP/revoke tests passed for both variants. Each actual native/Chromium run used original synthetic 1.9Mbps 720p30 H264, 128kbps Opus, exact integer PCM, reliable probe traffic, deterministic loss/jitter proxy with same seed per pair. Actual closed-loop timing varies across runs; no physical user-device claim. "Pre-wire drops" includes full/stale/transport/revoked; cannot treat movement CWND→stale as recovery. Queue high-water is bounded producer-observed occupancy at publication. Handoff age measured just after successful SCTP/DTLS handoff (not network delivery), p95 is upper estimate from 1ms bins. Predicted original enqueue freshness is rechecked before candidate attempts; actual successful operation completion may be tens of microseconds later.


### 16-bit (44.1 kHz, two paired seeds)

| Scenario | RX % B → C | pre-wire drops B → C | queue high-water B → C | handoff p95 upper ms B → C | control p95 ms B → C | video decoded B → C | max arrival gap ms B → C |
|---|---:|---:|---:|---:|---:|---:|---:|
| 2600kbps-shared-bottleneck | 29.59 → 30.54 | 947.5 → 925.0 | 2 → 6 | 0.255 → 18.000 | 400.9 → 1029.5 | 63.0 → 67.5 | 475.2 → 307.1 |
| 500ms-outage | 89.69 → 90.00 | 105.5 → 100.5 | 2 → 6 | 0.364 → 1.000 | 474.3 → 427.0 | 184.0 → 184.0 | 680.9 → 652.8 |
| jitter-50-150ms | 99.97 → 99.97 | 0.5 → 0.5 | 2 → 2 | 0.361 → 0.268 | 161.6 → 159.4 | 210.0 → 210.0 | 43.0 → 40.9 |
| recurrent-short-loss | 97.25 → 98.03 | 15.0 → 3.5 | 2 → 4 | 0.598 → 1.000 | 322.8 → 294.4 | 210.0 → 210.0 | 54.4 → 53.5 |
| stable-50ms | 100.00 → 100.00 | 0.0 → 0.0 | 2 → 2 | 0.655 → 0.689 | 64.8 → 64.8 | 240.0 → 240.0 | 15.7 → 15.5 |

### 24-bit (48 kHz, one paired seed)

| Scenario | RX % B → C | pre-wire drops B → C | queue high-water B → C | handoff p95 upper ms B → C | control p95 ms B → C | video decoded B → C | max arrival gap ms B → C |
|---|---:|---:|---:|---:|---:|---:|---:|
| 2600kbps-shared-bottleneck | 22.04 → 17.63 | 1750.0 → 1895.0 | 3 → 8 | 0.088 → 19.848 | 326.5 → 875.1 | 60.0 → 23.0 | 337.3 → 670.7 |
| 500ms-outage | 58.29 → 51.54 | 938.0 → 1100.0 | 3 → 8 | 0.415 → 15.000 | 620.5 → 489.3 | 38.0 → 30.0 | 587.0 → 561.3 |
| jitter-50-150ms | 53.17 → 52.96 | 1084.0 → 1086.0 | 3 → 8 | 0.452 → 15.000 | 233.4 → 243.8 | 96.0 → 90.0 | 119.3 → 199.3 |
| recurrent-short-loss | 46.79 → 43.21 | 1227.0 → 1300.0 | 3 → 8 | 0.375 → 16.000 | 323.4 → 506.2 | 86.0 → 91.0 | 438.4 → 412.0 |
| stable-50ms | 100.00 → 100.00 | 0.0 → 0.0 | 3 → 3 | 0.756 → 0.249 | 64.4 → 65.3 | 240.0 → 240.0 | 20.3 → 14.8 |

**Decision:** do not integrate. All reliable probes acknowledged; however in 16-bit constrained case an insignificant receive gain incurred control p95 401→1029ms and handoff p95 0.255→18ms; the 24-bit constrained case worsened pre-wire loss 1750→1895, receiver 22.04→17.63%, control p95 326.5→875.1ms and decoded video 60→23. 24-bit jitter/outage/short-loss also gave no robust improvement, queue high-water repeatedly 8 vs baseline 3. A 500ms outage still leaves hundreds of milliseconds of packet arrival gaps. Completion age can exceed 20ms marginally even when pre-attempt age was ≤20ms (e.g. 20.028ms in 16-bit outage). Preserve baseline transport and fallback behavior. A separately scoped one-shot CWND-only lab is under evaluation, not an accepted production patch.
