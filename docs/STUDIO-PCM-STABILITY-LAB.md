# PCM transient-loss stability: physical observations and separated lab results

This is a fork-only development experiment, not an upstream contribution or a signed production release. The upstream repository explicitly declines external PRs/patches; no upstream contact or publication was made.

## Physical evidence from existing Studio 2041a734

Two snapshots of the same authorized Windows-to-Intel-Mac Chrome 44.1 kHz/16-bit v3 (240 frames, Robust) session:

| Aggregate | Earlier | Later |
|---|---:|---:|
| Native queued | 49,255 | 115,209 |
| Handed to DTLS | 48,620 | 114,270 |
| Transport admission rejects | 635 | 939 |
| CWND rejects / flight rejects | 591 / 44 | 886 / 53 |
| Receiver rendered missing packet positions (gaps) | 460 | 775 |
| Underruns | 7 | 10 |
| Reanchors | 3 | 5 |
| Max arrival gap | 528 ms | 528 ms |
| Current packet queue / target | 41 / 28 | 37 / 28 |

Source frames in the later snapshot 27,650,228 (~627 seconds), source discontinuities remained 1; decode/network HUD sometimes red when audible crunch occurred. Full sender admission rejects fell from 1.29% average to 0.815% cumulative; 304 rejects of 65,954 newly queued (0.461%) in the later interval. The 315 additional rendered missing packet positions represent ~1.714 seconds cumulatively, not one outage. Counters are independent snapshots; handoff is not an end-to-end wire receipt claim. Reanchor skipped positions (596 later) may include previously accepted discarded queued packets (76), not an independently additive duration of rendered silence. Queue occupancy ~201 ms at 37 packets versus target ~152 ms at 28; the earlier ~223 ms snapshot does not establish a persistent drift slope. A 528 ms arrival outage exceeds the target regardless of jitter tuning.

## Existing worklet/guard synthetic replay (not a physical packet trace)

Actual exact 2041 StudioPCMPlayout and sustained-loss guard, deterministic 60-second logical render in 128-frame quanta at 44.1/16 v3 240. Independent hypothetical one-way arrival delay 35–65 ms, 1.29% uniformly chosen pre-send omissions, synthetic constant stereo sample test. Additional separate cases contain clustered ~90ms gaps, a ~528ms lost or delayed/bunched arrival interruption, or 25% omission for 5s. No real media/device. Generation includes a trailing unsampled 1.5s, rendering first 60s only. The numbers illustrate mechanisms; not inferred actual one-way network delay.

| Case | Balanced missing rendered ms / underruns | Robust missing rendered ms / underruns | Reanchors | Existing guarded fallback |
|---|---:|---:|---:|---|
| Isolated 1.29% omissions | 774 / 0 | 773 / 0 | 0 both | no |
| Clustered ~90ms gap | 787 / 1 | 713 / 0 | 0 both | no |
| 528ms lost arrival interruption | 1310 / 2 | 1322 / 2 | 1 both | no |
| 528ms delayed/bunched arrivals | 1410 / 3 | 1456 / 3 | 1 both | no |
| 25% loss for 5s from 25s | 2020 / 0 | 2019 / 0 | 0 both | ~29s both |

Missing rendered time is the actual mediaFrames−playedPacketFrames plus post-start buffering, not skipped sequence positions added again. Larger buffering cannot restore pre-send drops, and cannot absorb an isolated half-second outage without excessive latency. Keep Robust and the existing actual sustained-loss safe Opus fallback (20% missing rendered intervals over 3s); an isolated outage alone is not proof of sustained shared-transport overload.

## Optional missing-only smoothing

Strict/default still zero-fills missing samples and changes no valid received frame. Optional Smooth edges fades from the last actual output toward zero and, where the next queued valid packet is already present, toward its first sample over ~0.7ms of missing frames only. Both stereo channels independent; no extra look-ahead wait, audio samples not exported, no alteration of received samples, no fake packet acceptance or hidden losses. Whole outages only get a tiny leading decay and otherwise silence; cannot repair a missing interval or smooth a sudden return without changing real media. Comfort counters are synthetic ramp-eligible frames, not recovered source media. Mute, Stop, reset and mode changes cannot revive old edges. No upstream or actual device change.

The isolated lab d74a95b ([Node CI](https://github.com/CatKeks/tailremote/actions/runs/52608828343)) used 48 packets with five missing (including adjacent pair), independent synthetic tones, exact real Worklet class. 44.1/16 strict peak adjacent-boundary delta 0.5660→0.01383, boundary RMS .3152→.00649 (~41x peak); 48/24 peak .5729→.01685, RMS .3001→.00712 (~34x peak). Missing frames 1200/800 unchanged, every received sample verified exactly, digital zero exact, bounded decay during whole-buffer underrun. Objective numerical improvement on controlled inputs, not an acoustic listening proof. Explicit fork Stream setting **PCM gaps: Strict (missing frames silent) / Smooth edges (synthetic only)**, saved per display, applied via local Worklet message only, no host Start/Retry/reconnect, no concealed signal mistaken for received samples. This branch is optional comfort only. Actual source and minified Chromium Offline worklet and Chrome UI lab [52609814804](https://github.com/CatKeks/tailremote/actions/runs/52609814804) verified 136/136 Node/native C interop and 32 actual Offline worklet cases each, including 6 comfort. Live mode ack on a controlled 44.1/16 test peak boundary .352234→.008465 (~42×) and 48/24 .200306→.010500 (~19×); real samples exact, silent PCM exact zero, unauthorized mode change refused. Objective controlled results, still not physical audio or acoustic listening proof.

## Separate rejected transport experiment

A lab-only multi-attempt fresh admission retry held the original bounded queue head and reattempted pre-TSN CWND/flight (not retransmission); no change to cwnd or reliable reserve. First real 48/24 mixed Chromium A/B showed nonuniform outcomes: stable equal; outage PCM 57.0→70.1%, but video decoded 79→55; jitter PCM 47.2→48.6% with video 85→48, control RTT p95 276→297ms; shared 2.6 Mbps bottleneck PCM 21.2→20.5%, maximum gap 388→663ms, longest missing run 119→212 (some rejects moved to full/stale). This severe synthetic experiment is not the physical loss rate. Expanded [multi-retry report](https://github.com/CatKeks/tailremote/blob/studio-pcm-fresh-retry-lab/docs/STUDIO-PCM-FRESH-RETRY-LAB.md) confirms the 24-bit shared bottleneck total pre-wire losses1750→1895, PCM delivered22.04→17.63%, control p95 326.5→875.1ms, video frames60→23, queue high-water3→8, handoff p95 upper88µs→19.848ms. For 44.1/16 two-round bottleneck received29.59→30.54%, control p95 401→1029ms and handoff p95 .255→18ms; outage still 653ms. These are severe synthetic path scenarios; the broad retry is rejected despite isolated recovered heads. No production transport retry integrated in comfort-only artifact. Broader multi-retry is not blanket-safe. The follow-up **narrow one-shot CWND-only** ≤2 queue slots and a single 2ms deferral (no flight/peer/control/DTLS retry, exact original timestamp) was tested in actual native/Chromium [52610046459](https://github.com/CatKeks/tailremote/actions/runs/52610046459), exact 3a1793b8. Both experiment jobs green, but **do not integrate**: 44.1/16 two-seed mild scenarios received ~99.66–99.69% both, zero CWND deferrals/recoveries, replay 0 underrun/reanchor. Recurrent short loss physically-sized 19.5/1470 (1.33%)→25/1470 (1.70%) before-wire, RX96.94→96.57%, zero deferrals (flight, not physical known-CWND mix). Shared bottleneck before-wire869.5→893, RX36.67→34.22%, control p95 474→529ms, video frames63→50 despite 20 recovered; replay played108368→107648. 500ms outage RX+0.68pp but 599→619ms max gap, still one reanchor/two underruns; all probes ack. 48/24 single seed mixed/negative, and differing outcomes even when no deferrals suggest execution/path variance rather than causal exact field replay. Neither multi-retry nor one-shot is established safe or beneficial. Original transport retained; no promise of zero loss on route outages.

## Physical validation when convenient

Retain previous known-good portable and RustDesk backup; stop old TailRemote host, launch the separately extracted portable. Same known selected Windows render source, 44.1/16 long Robust, Sound on, explicit Start PCM. Compare Strict vs Smooth edges in Stream on the same connection while audio plays; switching is local, not a reconnect. Physical expectation is fewer isolated sharp clicks if gaps occur, *not* lossless recovery during missing intervals, and no new capture/mic/driver behavior. If direct route has major interruption, existing Opus fallback/Stop remains available. Do not rely on more receiver buffering or disable safety guards.

## Verified comfort-only package

[Windows x64 portable artifact 18182117819](https://github.com/CatKeks/tailremote/actions/runs/52609904103/artifacts/18182117819), [all four CI jobs green](https://github.com/CatKeks/tailremote/actions/runs/52609904103), exact source `41507d4a14ffe440f1052043bcb4c6c75100b429`, outer ZIP 1,344,530 B, SHA256 `17ff5706275e66f21da78f6aea64d267cfb9cdf28ab6e399729dc411a02e2ec4`, expires 2027-01-12 20:49:21 UTC. 136 JS/C interop, actual source/minified Offline 32 cases, Chrome smoke, 27 Windows CTest, 40 HTTP, native owner UIA, 11 extraction SHA checks, actual packaged Windows/Chrome optional local setting same native session/no extra offer/start/audio/device, authorized retry and unavailable endpoint no fabricated source silence. Native capture/sanitizer and unchanged transport all green. Physical endpoint/comfort listening still pending; nothing installed or changed on user device.
