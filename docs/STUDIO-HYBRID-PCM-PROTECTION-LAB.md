# Studio HYB1 — hybrid native PCM protection laboratory

**Research only.** Isolated branch from the verified Rust Quinn lab code (62792d7b7b8f5ea276bfd0ea6051555116800b6d), not main, browser SCTP, viewer or upstream. No actual user audio, recording, microphone, sound card, remote desktop, public listener or user-device install. All audio data are deterministic non-musical chirp/noise test stimuli. The video workload is synthetic frame bytes, not an actual screen or H.264. This lab uses a real codec and live deadline playout, rather than a 256 kbps artificial byte pattern or post-hoc reconstruction.

## Prior evidence and design

The earlier Go+AOO path verified real AOO callback payload transport and playout; under loss, audio-first gating almost entirely suppressed video. The previous Rust Quinn lab showed deterministic deep reordering can destroy default CUBIC delivery despite no actual encrypted UDP loss; the explicitly tested reorder-tolerant settings (packet threshold 64, time threshold 2xRTT) substantially improved simultaneous raw PCM and synthetic video, but raw PCM still lost data under congestion. This experiment reuses that verified auth/transport configuration and adaptive video principles, then adds a separate application media layer, **not a proprietary replacement for QUIC/TLS or new encryption**.

- Standard secure transport: [RFC 9221 QUIC DATAGRAM](https://www.rfc-editor.org/rfc/rfc9221.html), Quinn/rustls with actual mutual authentication, RFC congestion control, small nonblocking carrier datagram buffer. No disabled congestion control.
- Equal-size XOR single-erasure parity is conceptually related to [RFC 5109 generic media FEC](https://www.rfc-editor.org/rfc/rfc5109.html). Redundant alternate codec streams are conceptually related to [RFC 2198 RED](https://www.rfc-editor.org/rfc/rfc2198.html). HYB1 is a lab-specific payload format **inside QUIC**, not a claim of RTP/RED/FEC wire compatibility or proprietary BUD reproduction.
- The [libopus API](https://opus-codec.org/docs/opus_api-1.6/group__opus__encoderctls.html) exposes the codec lookahead. Use the actual queried value and an explicit sample timeline, rather than align two independent decoded clocks by ear. AOO remains a suitable C++ media/device candidate with dynamic resampling, but the prior AOO float bridge is not invoked by this experiment. Integer PCM direct/FEC paths are kept separate from codec/DSP repair.

### Per-block recovery policy

Primary is S16LE stereo with 120 samples/channel per message: 480 bytes per PCM packet, 2.5 ms at 48 kHz, about 2.721 ms at 44.1 kHz. Profile, mode, duration, artificial drift, lookahead and block sizes negotiate on authenticated reliable stream; explicit Start required. No media before Start. Use one fixed playout delay of **150 ms after the nominal end of each source PCM block** for measurement; actual physical audio path adds capture/render buffers. Earlier network age measurements are not acoustic latency.

1. If exact PCM arrived by its own nominal deadline, use the integer samples **unchanged**.
2. Else use one parity for four equal-size adjacent PCM blocks, XOR the other three received siblings and parity if all arrived by this block's deadline. This repairs exactly one erasure per complete group (including parity availability). Do not reconstruct from the source oracle; verify actual reconstructed bytes against test stimulus. It cannot repair two missing group members or the long blackout. Group waits up to three PCM periods after first block capture end (7.5 ms at 48k; ~8.16 ms at 44.1k), then normal transport delay; incomplete tail groups have no parity.
3. Else use **actual libopus** stereo LowDelay CBR shadow, 10 ms/480-sample frames at 48 kHz, 128/192/256 kbps candidate bitrates, forced stereo; DTX and in-band FEC disabled to isolate this mechanism. Real libopus encoding/decoding from the non-musical test signal. Retrieve encoder lookahead with libopus CTL, map decoder output indices back to shared source sample positions, and add a final 10 ms flush frame to cover codec delay. Maintain stateful decoder continuously even when primary PCM is valid; decode an empty packet as codec PLC if its shadow packet is absent at the relevant live deadline. Only actually received encoded packet(s) count as lossy Opus repair; mixed/missing shadow dependencies count as concealment. None of the Opus samples are labeled bit-perfect PCM even if incidental sample values match.
4. If neither primary nor exact parity nor actual shadow is timely, allow at most six missing 10-ms codec frames (60 ms) of real libopus PLC, followed by bounded 5-ms fade to zero and explicit muted-concealment blocks. FEC/raw-only modes use the short fade when necessary. Use short 16-sample transition ramps only **within degraded repair output**, never modify valid direct or XOR-recovered integer samples. If the next direct block is already available by the deadline, ramp the repaired tail toward its first sample; this does not change the next exact block. Measure transition step size; no inaudibility or real-world quality claim.

Playout occurs live, scheduled on a shared monotonic timer. If a render tick wakes late, it still uses the **nominal** deadline to decide which arrived packets are eligible. It cannot improve metrics using after-deadline data. Receiver reports direct exact, FEC exact, actual Opus repair, Opus PLC, fade and muted categories separately; their sum is the source block count. Report exact-valid sample values separately from incidental sample equality including lossy/concealed data, actual Opus-repair SNR against test stimulus, decoder time and playout age. The test delay is fixed, not a production adaptive jitter buffer.

### Explicit rate and protection budget

At 48 kHz 16-bit stereo PCM payload (stereo 16-bit) is 1.536 Mbps raw; 400 packets/sec. The 48-byte HYB1 header and estimated 64-byte QUIC/IP/UDP allowance add approximately 0.358 Mbps. Four-to-one parity adds 25% of PCM payload (~0.384 Mbps) plus 100 messages/sec overhead (~0.090 Mbps). Stereo Opus CBR shadow adds 0.128/0.192/0.256 Mbps payload plus ~0.090 Mbps overhead. Actual packet coalescing/ACK and IP headers differ and are measured by ciphertext proxy. Full 48k PCM+parity+128kbps shadow plus 0.24Mbps minimum video and control reserve therefore cannot reliably fit a 2.6 Mbps path. A second raw copy is worse. This is a bandwidth tradeoff, not magic losslessness.

- Raw comparator, fixed parity-only comparator (one parity per complete group), shadow-only backup at selected CBR, and **hybrid opportunistic parity** (shadow continuous if carrier permits; parity enabled only when estimated cap has headroom for primary + shadow + parity + min video + control, and no new primary late/admission pressure). If parity excluded, count budget-skipped parity; do not pretend it was transmitted.
- QUIC nonblocking DATAGRAM, 6144-byte bounded library buffer. App bounds 8 primary PCM, 8 parity, 8 shadow packets, and 2 complete synthetic video frames (max 13 fragments each). Expire PCM at 55 ms from capture stamp before submission, parity/shadow at 60 ms from their actual capture readiness, video at 70 ms. Only primary PCM may attempt replacing oldest unsent carrier datagrams after a queue wait of 15 ms; secondary and video must leave two PCM packets' buffer reserve. Quinn does not identify which old datagram was replaced, so count replacement attempts instead of claiming confirmed loss. Distinguish generated/encoded, budget-skipped, admitted, evicted/expired, submitted, received, and live-played categories.
- Video's adaptive target 0.24–3 Mbps sizes complete synthetic frames before fragmentation. Paced opportunity every 45 ms when sufficient carrier buffer remains, so secondary traffic should not blindly starve video. Report real complete on-time synthetic frames and per-source-second counts, not arbitrary received fragments. Application adjusts video target every 250 ms via actual QUIC cwnd/RTT and loss, primary queue pressure/late and authenticated receiver concealment feedback; QUIC still retains congestion control. Reliable control stream independent of application DATAGRAM queues carries 20 probes/sec; reliable recovery is measured, not guaranteed instantaneous.
- The low-rate shadow is not a network-free fix. If entire link is saturated, parity/shadow may crowd primary, or secondary may be starved to preserve PCM. The test explicitly compares their total useful playout (including lossy Opus repair) and exact fraction, and records video/control cost. Do not mask worse primary delivery by showing successful send calls or counting PLC as valid audio.

### 44.1 sample mapping and drift

PCM primary remains bit-exact 44.1 kHz (same 120-sample block size; no hidden resampling). Opus accepts 48k, not 44.1k; for this lab only, use **actual rational two-way linear interpolation** with integer sample-position mapping 44100:48000. Input interpolation uses one future source sample (up to 23 us, included in shadow readiness). On receive compute the corresponding 48k decoded sample and interpolation neighbor, offset by measured lookahead; require both dependencies to classify actual Opus repair. This is a genuine resampler, not mastering-quality bandlimited SRC; production AOO/CoreAudio resampling needs separate evaluation. Rational indices have no cumulative fractional rounding drift. Longer 20-second test models +100 ppm sender sample-clock drift relative to receiver; exact shared-clock wall mapping and nominal receiver schedule produce a measurable ~2 ms end shift. This lab **does not implement a production clock estimator/servo** or A/V sync over independent hardware clocks.

### Media metadata, native integration and security

HYB1 fixed 48-byte envelope: magic/version, kind (PCM/parity/Opus/video), sample-rate/mode ID, authenticated random session epoch, per-kind sequence, block/group/frame ID, explicit sample position (PCM source rate for PCM/parity, 48k timeline for Opus, shared synthetic video frame time), sender capture availability timestamp, fragment index/count, length, reserved zero. Strict profile/epoch/count/sample-position/body bounds, per-kind bounded replay fence. Bytes protected by Quinn TLS 1.3, private in-memory CA/client/server identities and mandatory ALPN. Reuse existing negative auth tests. No custom cryptography. No raw unauthenticated AOO or exposed port. Test oracle compares actual bytes to source waveform/XOR and the actual encoded Opus ledger, not network-provided instructions. Bounded prerecorded synthetic timeline/ledger for reference assertions only. The receiver uses actual received datagrams for reconstruction, not the oracle.

Future native viewer C ABI: queue a verified packet with explicit sample position, capture monotonic clock, deadline budget, authorized direction/profile/epoch, copied payload and length. Source worker adds parity/secondary stream, non-RT network worker handles admission, receive worker and playout render on bounded queues. FEC members/Opus decoder state must share explicit epoch; reset on session revocation, never infer a new session from a datagram. Reverse microphone remains separately consented. Independent clock calibration and AV sample-clock mapping, actual WASAPI/CoreAudio virtual routing, real encoder bitrate/GOP adaptation, codec/license notices and hardware tests are separate gates. No production C ABI or user install here.

### Network model and metrics

True encrypted loopback UDP serializes ciphertext at 2.6 or 6 Mbps per direction with 28-byte estimated IPv4/UDP overhead, 40 ms tail-drop cap, 25–75 ms independent propagation delay per direction (~100 ms RTT), out-of-order forwarding and optional 0.5–3% random encrypted packet loss. Burst model intentionally drops all delivered ciphertext during two controlled 35/45 ms windows. Separate **656 ms total delivery blackout** drops scheduled/actual deliveries in that period both directions, not a jitter buffer dial; no scheme can reconstruct a whole missing interval. Report max primary arrival gap, longest explicitly concealed interval, and time to the first four valid playout blocks after blackout ends. Reliable control recovery may stall and video may drop. No actual WAN, Tailscale, network path selection or device latency tested. Seeded random traces depend on actual packet scheduling; comparisons are illustrative rather than identical independent PCM loss traces.

## Run

```
cd native-hybrid-lab
cargo fetch
cargo test --locked --release
cargo run --locked --release -- --seconds 5
```
`--codec-only` measures six real 48/44.1k × 128/192/256kbps codec probes; `--quick` limits network cases for platform runner; `--case <name>` selects a bounded case; normal duration max 20s, longer drift case explicitly 20s. CI Linux full matrix; native Windows/macOS quick; macOS deployment target 13.0; Windows temporary process-level 1ms lab timer inherited from prior Quinn test, properly released. No binary distribution. Source uses pinned `opus` 0.4.0, `opusic-sys` 0.7.6 bundled libopus, Quinn 0.11.12 and pinned graph seeded from prior lab. [libopus](https://opus-codec.org/) source and wrappers' license/notice obligations must be audited for actual distribution.

## Actual measured results — 29 Dec 2026

**Verified source:** commit 6af41505a2f03a2499d6e253c46fd36885f228b7, [CI run 52598222638](https://github.com/CatKeks/tailremote/actions/runs/52598222638). Linux and native Windows jobs succeeded, all 11 tests including mTLS rejection, exact XOR single-erasure and two-missing failure, deadline no-time-travel, real Opus repair classified non-bitperfect, rational SRC/lag, priority and budget guard. Actual libopus **1.6.1** on both. Rust 1.100.1, Quinn 0.11.12. The resulting 95-package Cargo.lock is persisted (prior Quinn lock + Opus deps). No binary published.

### Real codec probe, no network loss

Actual 1-second non-musical synthetic chirp/noise stimulus, 100 10ms frames + one flush, real libopus CBR LowDelay stereo. Delay CTL **120 samples at 48k = 2.5 ms** in all cases. Correlation/alignment probe tested small lags, best lag **0 samples** after mapped lookahead. Measurement SNR is for this artificial waveform, not listening quality or music transparency.

| Source rate | CBR payload bitrate | Per 10ms Opus bytes | Aligned SNR dB | Max encode/decode µs (Linux) |
| --- | ---: | ---: | ---: | ---: |
| 48 kHz | 128 kbps | 160 | 27.06 | 116/109 |
| 48 kHz | 192 kbps | 240 | 29.78 | 125/44 |
| 48 kHz | 256 kbps | 320 | 31.81 | 143/50 |
| 44.1 kHz (linear test SRC) | 128 kbps | 160 | 27.14 | 98/40 |
| 44.1 kHz (linear test SRC) | 192 kbps | 240 | 29.66 | 102/44 |
| 44.1 kHz (linear test SRC) | 256 kbps | 320 | 31.54 | 117/49 |

The Windows probe had identical SNR and alignment values; max observed single encode 308µs among codec probes. Actual degraded network-repair SNR was far lower (see below). Do not use the clean codec measurement to claim playout quality when shadow state has losses or transitions.

### Linux full encrypted network matrix

[Linux native CI job](https://github.com/CatKeks/tailremote/actions/runs/52598222638/job/162757021703), [JSONL report + exact dependency lock artifact](https://github.com/CatKeks/tailremote/actions/runs/52598222638/artifacts/18175364973) (7-day retention). Every delivered sample fixture/payload validated; zero invalid/replay; all reliable probes delivered (100/100 in five-second cases, 400/400 in longer case). All 21 cases ran. 2000 PCM blocks per 48k/5s case, 1837 for 44.1k/5s, 7350 for longer. Each block contains 120 stereo frames; exact direct/FEC preserve 240 integer sample values unchanged. `Valid` means **exact + actual decoded Opus**; not bit-perfect when it includes Opus. Concealment = real decoder PLC + fade + muted blocks, none classed valid. Video = fully received synthetic frame before deadline. Values below are observed once per case with seeded but transport-dependent ciphertext traces, not a controlled identical primary-packet loss sequence.

| Scenario | Blocks | Direct | Exact XOR | Actual Opus | PLC / fade / muted | Valid % | Complete video |
| --- | ---: | ---: | ---: | ---: | --- | ---: | ---: |
| clean-hybrid192 | 2000 | 2000 | 0 | 0 | 0/0/0 | 100.00 | 150/150 |
| 6m-reorder-raw0 | 2000 | 1954 | 0 | 0 | 0/21/25 | 97.70 | 128/150 |
| 6m-loss05-raw | 2000 | 1749 | 0 | 0 | 0/101/150 | 87.45 | 122/150 |
| 6m-loss05-fec | 2000 | 1638 | 9 | 0 | 0/146/207 | 82.35 | 95/150 |
| 6m-loss05-shadow192 | 2000 | 1835 | 0 | 112 | 53/0/0 | 97.35 | 125/150 |
| 6m-loss05-hybrid192 | 2000 | 1670 | 1 | 130 | 136/29/34 | 90.05 | 107/150 |
| 2m6-loss05-raw | 2000 | 1701 | 0 | 0 | 0/132/167 | 85.05 | 123/150 |
| 2m6-loss05-fec | 2000 | 1664 | 23 | 0 | 0/147/166 | 84.35 | 94/150 |
| 2m6-loss05-shadow128 | 2000 | 1671 | 0 | 143 | 156/14/16 | 90.70 | 110/150 |
| 2m6-loss05-hybrid128 | 2000 | 1675 | 0 | 116 | 167/21/21 | 89.55 | 103/150 |
| 2m6-loss3-raw | 2000 | 1078 | 0 | 0 | 0/289/633 | 53.90 | 43/150 |
| 2m6-loss3-shadow128 | 2000 | 1061 | 0 | 100 | 149/223/467 | 58.05 | 46/150 |
| 2m6-loss3-hybrid128 | 2000 | 1070 | 0 | 65 | 137/248/480 | 56.75 | 39/150 |
| 6m-loss3-shadow256 | 2000 | 1092 | 0 | 79 | 178/205/446 | 58.55 | 39/150 |
| 6m-loss3-hybrid256 | 2000 | 1109 | 0 | 80 | 179/214/418 | 59.45 | 41/150 |
| 6m-bursts-raw | 2000 | 1865 | 0 | 0 | 0/71/64 | 93.25 | 123/150 |
| 6m-bursts-hybrid192 | 2000 | 1821 | 3 | 89 | 67/7/13 | 95.65 | 125/150 |
| 6m-gap656-raw | 2000 | 1252 | 0 | 0 | 0/30/718 | 62.60 | 90/150 |
| 6m-gap656-hybrid192 | 2000 | 1600 | 0 | 49 | 39/4/308 | 82.45 | 111/150 |
| 44-2m6-loss05-hybrid128 | 1837 | 1592 | 0 | 83 | 116/22/24 | 91.18 | 111/150 |
| 44-6m-long-drift-hybrid128 | 7350 | 6376 | 8 | 432 | 356/80/98 | 92.73 | 432/600 |

Relevant overhead and impairment details:

| Scenario | Parity submitted / generated (budget skipped) | Opus submitted / generated | Opus repair SNR dB | Longest continuous concealed ms | Control p99 RTT ms |
| --- | --- | --- | ---: | ---: | ---: |
| 6m-loss05-raw | 0/0 (0) | 0/0 | n/a | 40.0 | 242.1 |
| 6m-loss05-fec | 368/500 (0) | 0/0 | n/a | 50.0 | 291.8 |
| 6m-loss05-shadow192 | 0/0 (0) | 488/501 | 10.16 | 27.5 | 262.8 |
| 6m-loss05-hybrid192 | 94/500 (400) | 410/501 | 5.98 | 45.0 | 231.9 |
| 2m6-loss05-raw | 0/0 (0) | 0/0 | n/a | 42.5 | 249.2 |
| 2m6-loss05-fec | 409/500 (0) | 0/0 | n/a | 42.5 | 166.1 |
| 2m6-loss05-shadow128 | 0/0 (0) | 412/501 | 6.57 | 45.0 | 307.6 |
| 2m6-loss05-hybrid128 | 0/500 (500) | 409/501 | 5.25 | 47.5 | 275.1 |
| 2m6-loss3-raw | 0/0 (0) | 0/0 | n/a | 65.0 | 329.3 |
| 2m6-loss3-shadow128 | 0/0 (0) | 169/501 | 4.51 | 55.0 | 321.2 |
| 2m6-loss3-hybrid128 | 0/500 (500) | 140/501 | 2.25 | 55.0 | 311.6 |
| 6m-loss3-shadow256 | 0/0 (0) | 139/501 | 1.64 | 50.0 | 355.9 |
| 6m-loss3-hybrid256 | 0/500 (500) | 142/501 | 1.57 | 40.0 | 300.9 |
| 6m-gap656-raw | 0/0 (0) | 0/0 | n/a | 1655.0 | 1825.0 |
| 6m-gap656-hybrid192 | 202/500 (275) | 410/501 | 7.90 | 772.5 | 985.3 |
| 44-2m6-loss05-hybrid128 | 22/459 (435) | 423/501 | 8.84 | 43.5 | 163.5 |
| 44-6m-long-drift-hybrid128 | 205/1837 (1629) | 1729/2001 | 8.76 | 38.1 | 290.3 |

**Interpretation / decision:** the fixed XOR overhead was a net loss here: 6Mbps 0.5% raw exact 1749/2000, XOR 1638 direct +9 recovered =1647/2000; at 2.6Mbps raw 1701, XOR 1664+23=1687. Good FEC math does not solve correlated QUIC admission drops. The stateful shadow alone at 6Mbps/0.5% improved observed valid playout from 87.45% to 97.35% (1835 exact +112 actually decoded Opus) while preserving/adapting synthetic video (125 vs 122 of 150). Hybrid parity+shadow was worse than shadow alone (90.05% valid, 107/150 video). At 2.6Mbps/0.5% shadow128 increased valid to 90.7% vs raw 85.05%, hybrid 89.55%; hybrid budget correctly skipped every parity group in that run, yet queue pressure and randomness still differed. At 3% loss (and at 48k PCM in severe congestion) none of these fixed primary strategies is good enough: most backup messages were crowded out. The exact+lossy improvement is not studio-transparent: observed actual Opus repair SNR around 1.6–10.2 dB across impaired rows, compared with 27–32 dB uninterrupted codec probes (state/transition and resampling effects). Real audio listening/quality tests and improved transition policy needed. A promising next candidate is an explicit shadow-priority mode that deliberately stops admission of expensive PCM when measured capacity cannot sustain it, keeps a minimum video budget and resumes PCM only with hysteresis; report these intentional mode gaps separately. Do not silently call that bit-perfect.

**Blackouts:** 35/45 ms burst raw valid 93.25%, hybrid 95.65% (different traces). Short-window 'first 4 valid after end' can be buffered pre-outage audio and is not recovery proof. For the 656 ms total ciphertext blackout at 1500 ms, no codec/FEC manufactured real missing data. Raw measured maximum primary arrival gap 1695.4ms, longest concealed interval 1655ms, first four valid playout blocks after end 1214ms; hybrid gap 816.4ms, longest concealed 772.5ms, first four valid after end 231.5ms in its single trace. The transport's post-blackout congestion recovery made both gaps exceed the configured physical blackout. This difference is **not** a causal claim of 5x faster recovery or guaranteed repair; packet scheduling and congestion path differ. Both have long muted intervals, dutifully counted.

**Drift:** 20s 44.1/16, +100 ppm sender, source wall shift -2ms, 6376 direct +8 exact XOR +432 actual Opus, 534 concealed/7350, 432/600 complete synthetic video frames, 400/400 control. Playout p95 153.229ms and max 153.897ms including simulated drift and timer; no independent endpoint clock compensation yet. Normal five-second playout p95 ~151.5–151.9ms on this CI shared clock. Actual audio input/output latency remains untested.

### Native Windows follow-up

[Windows x64 CI job](https://github.com/CatKeks/tailremote/actions/runs/52598222638/job/162757021226), [JSONL+lock artifact](https://github.com/CatKeks/tailremote/actions/runs/52598222638/artifacts/18177247349). Real PE32+ x86-64 binary with bundled libopus, all 11 tests. Two seconds each, 40/40 reliable probes every case, 150ms nominal playout. No physical Windows device or Cubase used.

| Case | Blocks | Direct | Exact XOR | Actual Opus | PLC / fade / muted | Complete video | Playout p95 |
| --- | ---: | ---: | ---: | ---: | --- | ---: | ---: |
| clean-hybrid192 | 800 | 800 | 0 | 0 | 0/0/0 | 60/60 | 152.16 ms |
| 6m-loss05-hybrid192 | 800 | 708 | 2 | 37 | 47/4/2 | 44/60 | 152.08 ms |
| 2m6-loss05-hybrid128 | 800 | 728 | 0 | 34 | 35/2/1 | 44/60 | 152.51 ms |
| 44-2m6-loss05-hybrid128 | 735 | 693 | 2 | 16 | 24/0/0 | 50/60 | 152.37 ms |

Mac Intel/ARM CI queued at time of writing, cannot assert native Mac build/run or physical Ventura. No upstream PR or release. 
