# Test-only full-rate native/Chromium PCM transport WAN benchmark

**No production transport or user devices changed.** Branch `studio-pcm-wan-benchmark`, first source `f2a28eb89159aa461cf5170e498377896aca62a1`, [green benchmark run](https://github.com/CatKeks/tailremote/actions/runs/52555884227). Only generated integer PCM and synthetic reliable `input` probes. Native OpenSSL ASan/UBSan fixture and real headless Chrome communicate over actual ICE/DTLS/SCTP with a bounded userspace UDP delay/reorder proxy on ephemeral loopback. Native emits 10 ms batches over 8 seconds, 2940 packets at 44.1 kHz or 3200 at 48 kHz, actual 120-frame v2 packet format, no audio endpoint. All 171 reliable probes per run delivered. No competing video traffic or actual network congestion simulation; delay ranges are per UDP datagram in each direction and can severely reorder packets, **not measured user WAN latency/loss**.

| Synthetic case | PCM generated | Native handed | Host pre-send transport rejects | Browser unique exact received | Reordered | Max arrival gap |
|---|---:|---:|---:|---:|---:|---:|
| 44.1/16, no added delay/loss | 2940 | 2940 | 0 | 2940 | 0 | 11.6 ms |
| 48/24, fixed 25 ms per direction, RTT 50 ms | 3200 | 3200 | 0 | 3200 | 0 | 10.8 ms |
| 44.1/16, randomized 25–70 ms each direction, no injected loss | 2940 | 928 | 2012 (68.4%) | 928 | 513 | 81.8 ms |
| 48/24, randomized 25–70 ms each direction, 0.5% encrypted DTLS application-record loss | 3200 | 768 | 2432 (76%) | 764 | 420 | 108.3 ms |

No SPSC full, stale or revoked drops in any case; all generated packets admitted into native handoff. The severe zero-drop-proxy case is particularly informative: every datagram handed to native transport arrived and was validated exactly, but native SCTP rejected many attempts **before send**. This demonstrates that more receiver buffering cannot restore media that was not admitted by transport. It does not imply anything about the user's actual WAN link; the earlier real 44.1/16 screenshot had 47 rejects / 6331 queued (0.74%), and the synthetic randomized per-packet reordering is much harsher. Browser delivery accounting and genuine audible PCM defects remain distinct.

## Admission cause investigation

In the v2 native code, Studio PR-SCTP TX admission rejects when cwnd/peer window/64 outstanding Studio TSNs/reliable unsent queue/control reserve/DTLS state does not permit immediate send. The native aggregate transport drop counter does not distinguish reasons. Current SACK handling increases missing indications on gap SACKs, abandons PR chunks after three indications and halves cwnd for each SACK containing Studio fast loss. Independent per-datagram reorder can therefore appear as congestion loss; this is a hypothesis until classified counters prove it. New benchmark-only compile instrumentation adds per-reason rejection counters and congestion/flight/timer statistics, constant 140 ms RTT and in-order variable delivery scenarios, without changing actual behavior or Windows production builds.

## Candidate follow-on (not implemented)

- First isolate and test congestion handling and reorder evidence, keeping reliable control reserve, bounded native queue age and no media retransmission. Candidate: proper newly-acked/ordered SACK evidence, a bounded age/RTT guard for PR abandonment, and one congestion reduction per recovery window instead of repeatedly halving within the same burst. Verify actual packet loss and control reliability still handled; do not simply remove cwnd or lift limits.
- A separately negotiated packetization version could halve PCM16 packet rate using 240 stereo frames (~984 bytes including wire header, 5–5.44 ms) under existing 1024-byte SCTP payload/1200 MTU. PCM24 at 240 exceeds both, so a modest 160-frame variant (~984 bytes, 3.33–3.63 ms) might reduce overhead 25%. Payload bitrate is unchanged, additional packetization delay and larger missing-audio intervals per lost datagram are real tradeoffs. Exact version/profile and frame count negotiated both ends; existing v2 remains 120 frames and is not silently repurposed. No increasing path MTU or hidden fragmentation.
- Loss concealment or short fade across missing media is optional listening behavior, not strict PCM bit-exact playback. Report drops and allow exact/no concealment; never fabricate samples as if received. Congestion-aware Opus fallback could respond to sustained actual transport/gap ratios, with a visible explicit reason and retry/user choice, rather than silently lowering quality or only waiting for total silence.
- Re-run real delayed UDP benchmark with fixed delay, in-order jitter, out-of-order jitter and loss; report actual host and receiver drops, latency and control probes. Physical Mac/Windows/Cubase compatibility remains a separate test, with ordinary alternative remote control available.

## Classified admission benchmark (all cases green, no behavior changes)

Source `15712592de4d45bb25e24ab6cdb3711aed90f62e`, [run](https://github.com/CatKeks/tailremote/actions/runs/52556887418). Native instrumentation compiled only with `TAILRTC_WAN_BENCH_DIAG` in disposable benchmark; production branches not modified.

- Fixed 70 ms delay each way (measured RTT141 ms), 44.1/16: all 2940 delivered, max Studio flight 56/64; no congestion rejection, no reorder, no loss.
- In-order 25–70 ms varying delivery delay each way, same profile, zero injected loss: all 2940 delivered, max flight52/64, no rejection.
- Identical 25–70 ms variable delay but allow datagrams to reorder, zero injected loss: all 2940 admitted into handoff; 934 handed and exact received; **2006 pre-send rejects, every one due to cwnd**. Zero peer-window/reliable backlog/Studio flight cap/control/DTLS-busy rejects. 445 gap SACKs (119 no new ACK), 125 apparent Studio reneges, 111 fast congestion events, 171 abandoned chunks; minimum cwnd4096 B, reserve2048 B. Measured RTT106 ms; max arrival gap84.9 ms. Reliable probes171/171 delivered. 
- 48/24 variable unordered + 0.5% encrypted application record drops: 3200 generated, 732 handed, 730 received, **2468 cwnd rejects**, 84 fast events, 115 abandoned, min cwnd4096. Probes171/171. Actual injected loss remains visible; not equivalent to the user's path.

This isolates the synthetic failure to congestion window behavior under reordering, **not fixed RTT alone, queue capacity, input starvation or 64 Studio slots**. Source inspection corroborates the repeated halving and gap indication issue. RFC 9260 [§7.2.4](https://www.rfc-editor.org/rfc/rfc9260.html#section-7.2.4) describes HTNA evidence and no repeated congestion reductions for an unchanged recovery window. Existing simplified code also grows cwnd aggressively on ACKs; no blindly removing reduction or raising floor.

New physical comparison with Robust 44.1/16 (verified adaptive build) showed zero late/far/duplicate/invalid drops, no after-start buffering or underruns, yet 594 playout gaps and audible crackle. Host 547 transport rejects of 13836 queued (3.95%), handed13289 vs RX13242 (47 difference at asynchronous snapshot); arithmetic is consistent with 594 missing packets. Real path RTT101 ms, video 2.2 Mbps with zero video drops. Queue111/target40 (about 302 ms current queued media versus nominal 109 ms) and high114/cap128 indicate backlog/clock drift or burst delivery, not a reason to indiscriminately grow buffer. No raw samples retained. Physical link's actual packet reorder and wire loss rate remain unmeasured.

## Test-only A/B/C recovery experiment

Separate branch `studio-pcm-wan-recovery-abc` retains baseline, candidate one-congestion-reduction-per-recovery-point, and candidate adding HTNA new-ACK evidence for Studio only. Both variants keep reliable retransmission/control reserve/PR-PCM never retransmit/SACK flight accounting and T3 behavior unchanged except recovery state reset. No production transport update. Candidate experiments avoid growing cwnd while recovery is active; current out-of-recovery growth is intentionally unchanged so residual RFC congestion avoidance work remains explicit. Tests include two staggered real gaps within one recovery window, first reduction/second suppression, no pre-send gate bypass/no PCM retransmission, duplicate SACK not treated as fresh new-ACK evidence in the HTNA variant, genuine progressive gap ACKs trigger abandonment and reliable controls remain delivered. Different same-seed actual wall schedules may produce slightly different packet metrics; compare complete distributions, not exact deterministic network timing.

Packetization arithmetic at 48 kHz: current 120 frames 400 packets/s, ~2.5 ms; 240 PCM16 200 packets/s, ~5 ms, 984 byte payload, extra max wait 2.5 ms, 2× loss duration per datagram; 160 PCM24 300 packets/s, 3.33 ms, 984 B payload, extra max wait 0.83 ms, 4/3 loss duration. At 138 ms RTT plus 20 ms delayed ACK the approximate in-flight packet counts are 63, 32, 47 respectively. Byte bandwidth/cwnd BDP is near unchanged; illustrative transport overhead savings (~10% S16, ~3.5% S24, depending path headers), not a congestion-control fix. Negotiate packetization separately, retain v2 exact 120-frame compatibility.

Congestion-aware quality fallback candidate can measure persistent actual missing rendered frames across several fully active windows, excluding pre-start silence, muted/paused contexts and genuine digital silence (which counts as consumed PCM). If explicitly enabled, reclaim clean Opus on repeated serious deficit, display why, keep strict lossless preference selectable and require deliberate Retry PCM. Existing hard mute and default-deny mic unchanged; optional concealment/gap fade would be clearly separated from strict sample-exact PCM.

### A/B/C results

[Run 52557975079](https://github.com/CatKeks/tailremote/actions/runs/52557975079), commit `b1afe361913c69dd2051c902d72f9a5a64ace716`, all three matrix jobs green (SCTP tests and original native/browser duplex included). Test-only candidate, not an installed artifact.

| Synthetic reorder case | Baseline pre-send rejects | One recovery reduction only | HTNA + one reduction |
|---|---:|---:|---:|
| 44.1/16, 35–45ms variable delay per direction, no injected loss; 2940 packets | 778 | 679 | 90 |
| 44.1/16, 25–70ms variable delay per direction, no injected loss; 2940 packets | 1894 | 2019 | 1469 |
| 48/24, 25–70ms variable delay + 0.5% encrypted app-record loss; 3200 packets | 2449 | 2374 | 1889 |

All fixed 50/141 ms RTT and in-order-variable cases had zero rejects across all three variants. All reliable input probes delivered; browser content exact. HTNA materially improves moderate reordering but is insufficient for severe test. No production transport fix or artifact claimed.

### Bounded reordering-age candidate (further test-only)

On `studio-pcm-wan-reorder-age`, candidate 3 retains HTNA and recovery-point gating and adds an age requirement for PR abandonment, computed from genuinely newly ACKed non-abandoned, never-retransmitted Studio packet send times (SRTT+4 variation and recent max RTT+20 ms, bounded 20–200 ms). Three valid loss indications are still required; an existing third report may wait for elapsed time before abandonment, not require a fabricated fourth. Actual genuine-loss/T3 behavior remains, never retry stale PCM, do not bypass cwnd or change control reserve. Reliable policy untouched. Reorder-age test uses actual new-ACK evidence followed by cumulative receipt within age budget (no false reduction), and actual sustained loss beyond guard (must still abandon); existing tests no media retry, forward only contiguous abandoned prefix, recovery-point reduction and reliable control preserved.

Added 2% encrypted-application UDP loss and 1600 kbps finite downstream serialization queue (60 ms queue cap, actual drops independently counted) to the same full-rate native/Chromium benchmark. These are isolated synthetic traffic experiments: no physical audio, no video load, no user WAN quality inference. Any benefit must still preserve real congestion response; do not ship a guard that merely ignores bottleneck loss.


### Bounded reordering-age benchmark verified

[Run 52559047332](https://github.com/CatKeks/tailremote/actions/runs/52559047332), candidate source `85a850a2b921f2d8ce488387074bd83bf6a4cb9a`. All matrix jobs and SCTP/duplex regressions green. Actual native/Chrome, 8 second full-rate PCM, reliable probes; fixed/in-order no-loss cases remain exact for all variants.

| Synthetic scenario | Baseline pre-send drops | HTNA + one recovery reduction | HTNA + measured bounded age |
|---|---:|---:|---:|
| 44.1/16, 35–45ms delay each way with reorder, zero injected loss (2940) | 909 | 0 | 0 |
| 44.1/16, 25–70ms each way with reorder, no injected loss (2940) | 1999 | 1456 | 0 |
| 48/24, 25–70ms delay + 0.5% encrypted app-record loss (3200) | 2349 | 1821 | 272 |
| 44.1/16, 35–45ms delay + 2% encrypted app-record loss (2940) | 972 | 580 | 517 |
| 48/24, fixed 25ms, ordered, 1600kbps finite queue bottleneck (3200) | 2112 | 2130 | 2145 |

Age candidate severe no-injected-loss: 2940 exact received, 2042 reorder, one actual fast reduce, 963 age deferrals, measured guard97–167ms, max arrival gap21.5ms. Lossy 48/24: 2917 exact received, 272 host drops classified flight cap, no cwnd drops. Actual shaped bottleneck still 176 proxy queue drops, 7 congestion reductions, 2145 admission drops (mostly flight), no unlimited growth. All reliable input probes171/172 across cases. No video traffic/physical audio or exact measured user path; real WAN still needs testing. Source now promoted narrowly to separate Windows development branch with default Opus/consent unchanged and production transport rejection reason counters. Existing capture/receiver buffer unaffected. No new packetization, congestion-aware automatic fallback, hidden concealment or clock correction yet.


## Verified shipping-candidate development artifact

Production source `9eb722707351ae304209b28cf1113bdf6cacdec1` (no test-only macros), [green CI](https://github.com/CatKeks/tailremote/actions/runs/52560437750), [Windows portable artifact](https://github.com/CatKeks/tailremote/actions/runs/52560437750/artifacts/18162085840). All actual Windows and portable tests, real native/Chromium full-rate cases. Fixed and variable ordered no-loss exact. Moderate and severe zero-injected-loss reordered 2940/2940, zero pre-send rejects, severe 2048 reordered, max delivery gap18.1ms. Actual loss/bottleneck classified:
- 48/24 severe + 0.5% encrypted UDP loss: 2744/3200 received, 448 host rejects (253 cwnd,195 flight).
- 44.1/16 moderate + 2% encrypted UDP loss: 2290/2940 received, 607 host rejects (62 cwnd,545 flight).
- 48/24 finite1600kbps bottleneck: 886/3200 received, 2142 host rejects (27 cwnd,2115 flight), 177 proxy bottleneck drops.
- Reliable input probes171/171 delivered all nine cases; no invalid or duplicate PCM payload. No control/peer/DTLS rejects in these particular synthetic runs. No video load or physical audio device. This is verified reproducible transport behavior, not proof of Viktor's actual WAN loss, audible quality or constant audio latency. Physical validation should use prior 44.1/16 Robust profile first, then Balanced/Low if clean.
