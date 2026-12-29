# Authenticated AOO native-lane experiment

**Research only.** This isolated branch is based on the verified transport lab, not a merge into TailRemote host, viewer, SCTP, or production. It uses artificial markers and artificial video byte bursts; no screen capture, audio device, user audio, network access beyond 127.0.0.1, installer, release or public server.

## What is new

The previous experiments separately demonstrated the Go QUIC transport and the callback-only AOO engine. This experiment moves **real AOO callback payloads through actual encrypted QUIC UDP** and back into AooSink/AooSource. There is no shortcut from the source callback to the sink. It runs the exact same pinned AOO (dc2a5be2962ba02d6cebe297f31f2774f34e7bc7, BSD-style) and quic-go v0.66.0 (MIT), Go 1.26.12. AOO networking, Opus, discovery, servers, physical audio, dynamic drift resampling and resend are disabled. The benchmark uses stereo PCM 44.1/16 and 48/24. The 120-frame block model matches the prior transport tests.

### Small native test component boundary

- `native-transport-lab/aoo/secure_bridge.cpp`: portable C++17 **callback worker**. AooSource id 1, AooSink id 2; local logical addresses used only for AOO routing callbacks. Its `Bridge::step(tick, forwardPackets, reversePackets)` boundary invokes the source/sink process/send/handleMessage APIs; forwards only the authenticated test harness's exact received packets, produces separate forward/reverse callback batches and numerical DSP marker telemetry. No internal sockets. Caller supplies a strict ascending, bounded step timeline; fixed 120-frame test blocks. Real downstream implementation should extract equivalent endpoint-level capture/render functions from this demonstrated pattern, without coupling device callbacks to IPC.
- Worker executable has a private binary stdin/stdout test API: arguments `rate bits blockCount sinkBufferMS`, request little-endian uint32 tick, two batches each length followed by per-packet length and bytes. Response two output batches, then eleven uint32 cumulative counters (matched, silence-including-preroll/tail, non-marker, duplicate, start, underrun, overrun, block-drop, resend, unexpected, overflow). Explicit finish tick UINT32_MAX. Bounds: at most 128 incoming callback messages per direction per step, 32 outgoing, each <=1000 B, duration <=8s in the Go harness. This boundary is convenient for independent native test processes and avoids invoking managed code from an actual RT callback; **not a stable release protocol or real-time audio-device API**.
- `native-transport-lab/aoo_secure.go`: actual mTLS QUIC transport/pacing, bounded ingress/egress, explicit direction authorization, process lifecycle; negative tests in `aoo_secure_test.go`. Native viewer integration should move queue/pacing work onto a non-RT network worker, use bounded audio device rings, validate peer identity and active session independently, and split source and sink into separate authorized machines. An actual production parser and independent clock calibration remain mandatory.
- Run only after building the locally checked-out pinned upstream library:

      cmake -S native-transport-lab/aoo -B /tmp/aoo-secure -DAOO_SOURCE_DIR=/path/to/pinned/aoo -DCMAKE_BUILD_TYPE=Release
      cmake --build /tmp/aoo-secure --target aoo_secure_bridge --config Release
      cd native-transport-lab
      go mod verify
      go test -v -count=1 .
      go run . -aoo-worker /tmp/aoo-secure/aoo_secure_bridge -seconds 5

  On Windows the binary is usually under the CMake build directory's Release subdirectory. This is a local synthetic test entry point, not an installer. Without `-aoo-worker`, the prior raw integer PCM transport lab still runs.

### Authentication and wire correctness

Reuse the previous lab's ephemeral, in-memory private CA, mutual TLS 1.3, ALPN and no 0-RTT/resumption. Both sides verify the negotiated transport and exact sample profile/count; no media before explicit Start. Actual network connection binds only to 127.0.0.1. New 24-byte TRAD envelope: magic, version, directional media kind (source→sink AOO, sink→source AOO feedback, synthetic video), zero reserved bytes, random authenticated-session epoch, nonwrapping bounded sequence, sender logical timestamp in µs; authentic callback packet bytes appended **unchanged**. The media kind and direction are checked before payload handoff. AOO's own timing/format metadata stays intact. Strict payload size <=1000 B and bounded replay window per kind. QUIC supplies encryption/authentication (no invented cryptography). A per-session bounded hash oracle records exact generated envelopes and verifies every received envelope. This proves bit-exact **transport of AOO messages**, rejects test corruption/unauthorized input before AOO parsing; it is a colocated lab oracle, not the production authentication mechanism. AOO accepts floats and quantizes PCM; marker comparison is approximate, not a bit-perfect DSP claim. Raw integer bit fidelity remains separately covered by the original TRND tests. Dynamic clock correction would explicitly change rendered samples.

Raw AOO alone is unencrypted; do not expose its native UDP network/room server to WAN. External independent endpoints must tie the secure carrier to authorized host/viewer and enforce stream IDs, capture authorization/Start/Stop/revocation, bounded AOO parser inputs and control rates. Reverse AOO messages here are **sink feedback only, not microphone audio**.

### Competing traffic, scheduling and deadlines

Generate 30 frames/s of arbitrary bytes, alternating 12/13 x 1000 B packets: 3 Mbps offered synthetic video payload. No video encoder or real screen. Reliable control stream carries 106 round-trip probes in a five-second case; it is outside the application media queues, but shares QUIC transport congestion. Two admission strategies:

- FIFO baseline bounded depth 40, rejects new messages when full; expiry thresholds audio 55 ms and video 45 ms before QUIC submission. No preferential video budget.
- Audio-first bounded 8 audio + 16 video, evict oldest unsent within its own class, prioritize audio whenever ready; cap video send rate using estimated spare capacity 0.72 x cwnd / RTT minus reserved audio (including metadata) and control budget. One video per paced opportunity, no artificial congestion-window bypass. At actual network saturation the policy can starve video; this is intentionally a candidate/diagnostic, **not an adequate production video quality policy**. Track generated/admitted/evicted/expired/submitted/errors separately.

quic-go has an internal blocking datagram queue; application deadlines only govern the time before submitting. Receiver checks exact envelope, replay, and hard 150 ms arrival age, drops too-late messages before the AOO sink; actual AOO configured jitter buffer 60 ms local, 120 ms impaired. Report stale internal deliveries separately from successful API submissions. Bound receive callback queue at 128; no unbounded retransmission or media waiting. Actual AOO playout may drop packets arriving before 150 ms but past its own playout deadline. All capture-to-arrival measurements use one shared process clock and are **not** audio device/round-trip latency. Delay proxy introduces independent seeded 25–70 ms each way, reordering and optionally 0.5% encrypted network UDP loss; no link-capacity limit and no external network. Different scheduling changes random traces, so compare trends rather than pretending equivalent independent packet losses.

## First measured Linux result

[Run 52564774487, Linux job 162641015545](https://github.com/CatKeks/tailremote/actions/runs/52564774487/job/162641015545), source acfcf39372c690144e250c6d6882b1b95471384e. Actual upstream AOO worker build, Go race/unit tests, mTLS wrong/missing cert verification, queue/expiry and exact-wire envelope tests, and six encrypted loopback cases succeeded. Five seconds each; 1837 actual source blocks at 44.1 kHz or 2000 at 48 kHz. AOO also emits start/control/format messages, explaining larger callback-message count than sample block count.

| Case | Forward AOO generated / exact RX / <=150ms | Approx. unique played source markers / source blocks | Forward audio age p95 / max (ms) | Received synthetic video packet count / 1875 | Reliable control |
|---|---:|---:|---:|---:|---:|
| 44.1/16 local, no video | 1849 / 1849 / 1849 | 1837 / 1837 | 2.20 / 2.29 | n/a | 106/106 |
| 44.1/16, reordered no-loss, FIFO | 1849 / 1849 / 1849 | 1837 / 1837 | 70.38 / 80.11 | 1875 / 1875 | 106/106 |
| 44.1/16, reordered no-loss, audio-first | 1849 / 1849 / 1849 | 1837 / 1837 | 70.48 / 73.10 | 1370 / 1875 | 106/106 |
| 44.1/16, reordered nominal 0.5% loss, FIFO | 1851 / 1411 / 450 | 440 / 1837 | 219.48 / 259.12 | 657 / 1875 | 106/106 |
| 44.1/16, reordered nominal 0.5% loss, audio-first | 1850 / 1826 / 1734 | 1632 / 1837 | 150.28 / 192.70 | 17 / 1875 | 106/106 |
| 48/24, reordered nominal 0.5% loss, audio-first | 2015 / 1752 / 1269 | 1153 / 2000 | 207.94 / 260.55 | 4 / 1875 | 106/106 |

Every delivered envelope matched the exact generated bytes; no invalid/replay/IPC overflow, unexpected proxy peers or oversized packets in these runs. No unintended local audio. No-loss video FIFO and audio-first both played all markers; AOO buffer underruns/drop events zero. Impaired 44.1/16 FIFO versus audio-first sent 1419 versus 1841 forward AOO messages to QUIC (440 vs 1632 played). FIFO audio queue rejects 215 + 217 expired, audio-first 9 evicted, zero pre-submit expiry; internal QUIC still delivered 961 vs 92 too late. 15 vs 17 of actual encrypted UDP packets were artificially dropped across both directions. FIFO vs audio-first max SendDatagram blocking 58.70 vs 29.58 ms; reliable probe p99 RTT 177.29 vs 138.77 ms. AOO buffer underrun 5 vs 1, overrun 1 vs 1, drop events 658 vs 109. Reordered zero-loss FIFO: 1262 received forward AOO messages out of order and all 1837 markers played. In impaired 48/24 case AOO 251 audio messages evicted/483 received too late, 2 underruns/4 overruns; insufficient. This is evidence that audio admission priority matters, not that the loss problem is solved or this is acceptable video quality.

**Decision:** keep AOO as media engine candidate. Audio-first gating rescues far more audio/control under synthetic congestion than FIFO. The current carrier's uncancellable queue still violates the latency budget at loss, and the crude video cap starves video. Do not select this build as the everyday user client or call it stable lossless. The next comparison should use an expiry-aware QUIC implementation (e.g. Quinn's bounded byte queue dropping oldest unsent packets) and a controlled shared link with an adaptive video target, not simply unbounded audio retries. Add high-quality Opus as an explicit fallback and evaluate real shared-device capture, drift, sample-clock mapping and latency. Lossless PCM mode cannot silently substitute compressed/processed output.

## Repeat and platform check

[Follow-up run 52565266257, Linux job 162642728673](https://github.com/CatKeks/tailremote/actions/runs/52565266257/job/162642728673) repeated all six cases on the portable-header commit. Both zero-loss video conditions again delivered all 1849 exact forward AOO messages and played all 1837 blocks; local also exact. In nominal loss, FIFO played 437/1837 markers (494 messages <=150ms, p95 216.90ms; 626 video packets), audio-first played 1713/1837 (1725 messages <=150ms, p95 150.70ms; only 5 video packets). 48/24 loss played only 984/2000. All cases 106/106 reliable probes. The effect survives run-to-run variation, and the same unacceptable video starvation/48-24 weakness remains.

[Windows x64 native runner job 162642729320](https://github.com/CatKeks/tailremote/actions/runs/52565266257/job/162642729320) compiled a PE32+ x86-64 C++ AOO worker using MSVC, ran same Go tests and real two-second encrypted callback paths. Local and no-loss reordered + offered 3Mbps synthetic video both: 741/741 exact forward AOO messages, 735/735 approximate played markers, zero underrun/overrun/drop, 42/42 reliable controls. In the reordered case 510 AOO messages arrived out of order, p95 70.36ms and maximum 72.36ms, delivered 281/750 video messages. This is native Windows CI, not a customer's machine.


Initial Windows MSVC build needed explicit standard `<string>` for `std::to_string`; portable headers fixed in e4727bc8a86d5240d7ce949a10f188a67aadf249. Linux and Windows jobs succeeded in follow-up. Intel/ARM Mac jobs are still queued at this checkpoint; no Mac build/run claim. CI performs native jobs on Linux, Windows 2022 and Intel/ARM macOS 15 (Mac deployment target 13.0); passing CI does not establish physical Intel Ventura runtime or actual driver behavior.
