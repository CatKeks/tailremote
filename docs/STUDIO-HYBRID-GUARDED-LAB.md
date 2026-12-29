# Studio HYB1 Guard — explicit continuity-first mode

**Separate experimental branch** from the measured [HYB1 PCM protection lab](STUDIO-HYBRID-PCM-PROTECTION-LAB.md), no modifications to main, SCTP, viewer or user hardware. The initial matrix showed fixed XOR parity overhead can *reduce* useful delivery, and the continuous Opus shadow improves some cases but can itself starve when raw PCM overloads a path. This follow-up compares a separately negotiated Guard128/Guard192 mode. It is not a hidden lossless mode; the user would choose an adaptive "Studio/Continuity" mode knowingly.

- Primary PCM still wins at the receiver if actually received by its deadline, preserving exact integer values. Real libopus 1.6.1 stereo CBR shadow (128 or 192 kbps) has a continuous 10ms timeline and measured 2.5ms lookahead. Existing live deadline receiver chooses exact PCM then actual Opus repair, then explicit bounded PLC/fade/mute; no FEC parity in Guard modes, given earlier A/B evidence.
- **Sender policy changes in Guard only:** cheap stateful shadow receives priority, including bounded nonblocking replacement of oldest unsent carrier data if a shadow packet has waited ≥15ms; track replacement attempts separately. Other modes unchanged. Video retains adaptive complete-frame sizing and fair opportunities when carrier space permits.
- Begin PCM+shadow; every 250ms use measured cwnd/RTT, primary queue expiry/eviction/replacement, receiver lateness/concealment feedback and link loss. Pressure, late/concealment or two consecutive insufficient-capacity estimates place sender into explicit fallback: intentionally skip expensive PCM admission (count source blocks as generated but `budget_skipped[0]`; discard any queued primary, counted), always continue actual codec timeline and reserve control/video. No inference of lossless from that data. During fallback target video capped to 1.5Mbps but retains 0.24Mbps floor. Resume PCM only after ≥750ms fallback + three consecutive intervals of estimated capacity ≥115% of primary+shadow+video/control reserve with no late/conceal feedback and few lost packets. These are experimental heuristic constants, not a production policy.
- Report `guard_switches`, `fallback_intervals`, per-interval `primary_enabled`, primary explicitly skipped counts, exact and actual Opus valid categories, all PLC/fade/mute, video completion and control latency. If this mode gives continuity by reducing exact PCM coverage, that trade is the point and must be disclosed; if severe loss still leaves audible gaps, report it.
- Reuse the same isolated Quinn/RFC congestion control, mTLS/Rustls and packet validation; same 2.6/6Mbps ciphertext proxy, reorder, .5–3% loss, 656ms complete blackout. Same fixed 150ms live playout deadline, no real audio devices or A/V decode. Compare with prior source/CI; random packet traces still differ.

Run source in disposable lab (not on user device): `cd native-hybrid-lab && cargo test --locked --release && cargo run --locked --release -- --seconds 5 --guarded-only`. `--quick` limits to four cases. Exact locked graph inherited from measured previous experiment. Linux and native Windows CI for this comparator, base Mac ARM/Intel checked independently where runner available.

## Verified results (29 Dec 2026)

Source commit **eabec31d9f8afc2e42b76232b5aebaa5f923ea64**, [CI run 52599880376](https://github.com/CatKeks/tailremote/actions/runs/52599880376), [Linux job](https://github.com/CatKeks/tailremote/actions/runs/52599880376/job/162762719610), [Windows job](https://github.com/CatKeks/tailremote/actions/runs/52599880376/job/162762720298). All 12 tests passed on both. Actual libopus 1.6.1 and inherited pinned lock, no binary release. [Linux JSONL+lock artifact](https://github.com/CatKeks/tailremote/actions/runs/52599880376/artifacts/18177978648) and [Windows artifact](https://github.com/CatKeks/tailremote/actions/runs/52599880376/artifacts/18177892469) expire after seven days; this permanent report preserves the measured outcomes.

### Linux, five seconds each

PCM 48k16: 2000 blocks, PCM 44.1k16: 1837 blocks. All video columns out of 150 synthetic frames. Valid = exact direct + actual decoded Opus; PLC/fade/mute is not valid. Intentional primary skips are generated but not transmitted and **not** PCM losslessness. All 501 shadow packets submitted in these cases, but some were lost/late (actual receive/decoder metrics separately). All 100/100 control probes delivered. No invalid/replay.

| Case | Exact PCM | Actual Opus | PLC / fade / muted | Valid % | PCM intentionally skipped | Fallback intervals /19 | Complete video | Opus repair SNR dB | Control p99 RTT ms |
| --- | ---: | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| guard-clean192 | 2000/2000 | 0 | 0/0/0 | 100.00 | 0 | 0 | 150/150 | n/a | 7.0 |
| guard-6m-loss05-192 | 72/2000 | 1893 | 35/0/0 | 98.25 | 1901 | 19 | 137/150 | 28.24 | 210.5 |
| guard-2m6-loss05-128 | 68/2000 | 1902 | 30/0/0 | 98.50 | 1901 | 19 | 136/150 | 25.35 | 249.5 |
| guard-2m6-loss3-128 | 59/2000 | 1886 | 55/0/0 | 97.25 | 1901 | 19 | 131/150 | 23.08 | 300.8 |
| guard-6m-loss3-192 | 63/2000 | 1869 | 68/0/0 | 96.60 | 1907 | 19 | 128/150 | 20.70 | 314.8 |
| guard-6m-gap656-192 | 155/2000 | 1545 | 40/2/258 | 85.00 | 1707 | 17 | 120/150 | 22.76 | 856.5 |
| guard-44-2m6-loss05-128 | 343/1837 | 1466 | 28/0/0 | 98.48 | 1469 | 16 | 136/150 | 25.63 | 242.2 |

The guard never triggered on clean 6Mbps loopback (all 2000 PCM blocks exact, all 150 video complete). In the 2.6 Mbps/3% case, previous raw-only achieved 1078/2000 valid and shadow128/hybrid128 (all primary attempting send) achieved 1161/1135 respectively; Guard128 achieved 1945/2000 valid at the cost of **only 59/2000 exact PCM** and 1886 genuinely lossy Opus blocks. It intentionally withheld 1901 primary blocks. Actual delivered shadow codec state was much healthier (483 decoded received shadow packets out of 501; repaired SNR 23.08dB on test waveform) than secondary-starved shadow mode. At 2.6Mbps/.5% Guard128 valid 98.5%, exact only 3.4%, with video 136/150. At 6Mbps/.5% likewise valid 98.25% but only 3.6% exact, because the conservative controller fell back for the entire measured post-start span. No muted/faded blocks in random-loss Guard cases, **still real PLC and potentially audible gaps**. Every source second had complete synthetic video frames. Lower payload target means this is not a claim of full-resolution video quality. All control delivered but p99 RTT often 200–315ms.

In 44.1k/2.6Mbps/.5% the rational two-way test SRC worked, Guard actually resumed and fell back (3 switches, 16/19 fallback intervals): 343 direct +1466 actual Opus, 28 PLC, video136/150. Exact PCM coverage 18.67%, not a hidden bitperfect label.

**656ms blackout:** Guard retained 40 PLC +2 fade +258 muted blocks (300/2000 non-valid), longest continuous concealment 707.5ms; first four consecutive valid playout blocks after blackout ends at 174ms in this trace. The raw-only comparator's longest concealment was 1655ms, hybrid prior 772.5ms; different congestion traces, not a causal guarantee. No media can be delivered through total outage; the guard only helps recovery/admission afterward. Primary arrival gap is **not a physical network-gap measure in Guard**, because intentional PCM suppression itself creates long primary gaps. All 100 control messages eventually echoed; 856.5ms p99 RTT during the outage. Nominal playout fixed 150ms (Linux p95 151.5–151.9ms, not hardware audio delay).

### Windows x64, two seconds each

PE32+ x86-64 native build with libopus, scoped 1ms lab timer inherited from base. All 40/40 control probes, no invalid/replay, video out of 60.

| Case | Exact PCM | Actual Opus | PLC / fade / muted | Valid % | Intentional PCM skips | Complete video | Opus repair SNR dB |
| --- | ---: | ---: | --- | ---: | ---: | ---: | ---: |
| guard-clean192 | 800/800 | 0 | 0/0/0 | 100.00 | 0 | 60/60 | n/a |
| guard-2m6-loss05-128 | 74/800 | 705 | 21/0/0 | 97.38 | 701 | 53/60 | 25.82 |
| guard-2m6-loss3-128 | 57/800 | 701 | 42/0/0 | 94.75 | 704 | 52/60 | 19.02 |
| guard-44-2m6-loss05-128 | 66/735 | 646 | 23/0/0 | 96.87 | 644 | 54/60 | 25.90 |

This is native CI, not Viktor's Windows PC, Intel Mac, audio interfaces or Cubase. Base Mac Intel/ARM CI queued; Guard matrix intentionally Linux/Windows only, no Mac runtime claim.

## Recommendation

The evidence supports **two honest modes**: exact PCM for links with sufficient stable headroom (possibly selective parity later, only after it proves net benefit), and an explicitly selected continuity-first HQ stereo Opus fallback when raw cannot fit. A low-rate continuous shadow can provide higher valid playout under packet loss than blindly maintaining expensive primary+FEC+shadow. Current guard is too conservative: it preserves continuity by suppressing almost all PCM under several impaired cases, even nominal 6Mbps/.5%; production work needs a better measured headroom estimator, bounded re-probing and PCM-resume hysteresis, real drift correction and actual native device/AV tests. Do not market the guard's valid fraction as lossless or guarantee of inaudibility. Full blackout remains unrecoverable at a 150ms latency budget. No upstream or release integration.
