# Studio native transport — isolated laboratory

**Research only.** This new branch does not modify any TailRemote host, viewer, user device, or released wire protocol. It does not expose a server beyond loopback or use a sound device. It generates an artificial integer pattern and never records, receives, or transmits user music/voice. Browser SCTP can be repaired independently.

## Why this path

The first production-friendly milestone is a separate native audio lane, not a rewrite of desktop video and control. Preserve the existing browser/Opus path. The current PCM-v2 path sends 120 frames via PR-SCTP with explicit authorization; measured sender admission drops under reordering motivate this comparison. The new lab targets 44.1/48 kHz, stereo S16LE/S24LE (default preference 16-bit). A good native path also needs actual hardware playout/capture, an authenticated host choice, jitter/clock recovery, and a bounded latency budget. Network RTT is not audio latency.

| Candidate | Strength | Limitation / decision |
| --- | --- | --- |
| [QUIC DATAGRAM, RFC 9221](https://www.rfc-editor.org/rfc/rfc9221.html) via [quic-go](https://github.com/quic-go/quic-go/tree/v0.66.0) (MIT), pinned Go 1.26.12 | TLS 1.3 and separate unreliable media messages + reliable control streams in one authenticated connection, standard [loss/congestion control](https://www.rfc-editor.org/rfc/rfc9002.html), portable pure Go cross-build | Datagram lane is **congestion-controlled**, not an unbounded send bypass. [quic-go datagram docs](https://quic-go.net/docs/quic/datagrams/) warn that the path is not optimized for throughput like streams; the implementation has a 32-frame blocking send queue and 128-message receive queue. Hence this proof measures late delivery and blocked send calls, not merely API successes. Static executable adds size; test against the compact C/C++ host requirement. No guarantee about native audio priority or real WAN behavior yet. |
| [AOO](https://github.com/Spacechild1/aoo/tree/dc2a5be2962ba02d6cebe297f31f2774f34e7bc7), Audio over OSC, Standard Improved BSD License + dependency notices | The library behind [SonoBus](https://github.com/sonosaurus/sonobus), C++17 with C and C++ ABI, bundled PCM16/24 and Opus codecs, source/sink, low-latency jitter buffer, dynamic resampling for clock drift, timing, resend requests and multiple sources/sinks; directly applicable to a native audio product. CMake default macOS deployment 10.13; Windows MSVC build documented. | Upstream warns alpha API with incompatible pre-releases. SonoBus explicitly says [audio is not encrypted](https://sonobus.net/); raw AOO is not our security model. Prefer AOO with internal networking disabled and callback-only send/receive, on authenticated QUIC/DTLS datagrams; cap packet/rate/retransmit budget and a connection's permitted endpoint/stream IDs. Tailscale-only variant would require an address bind, interface/firewall and ACL restricted to authorized peers **plus** application authorization; do not expose raw UDP or its discovery/server to WAN. AOO PCM codec accepts float samples and quantizes; dynamic resampling alters sample values, so no bit-perfect claim without integer-boundary tests. |
| Native RTP L16 / L24 + [SRTP/DTLS-SRTP](https://www.rfc-editor.org/rfc/rfc5764.html) | Standard sequence/timestamp/SSRC, low datagram overhead, mature secure RTP path, matches the original TailRTC media architecture | Need a vetted library and explicit congestion/pacing, authenticated signaling and reliable control (RTP alone provides neither). RFC 3550/3551 and RFC 3190 define RTP / PCM payloads; do not invent encryption or use unbounded raw UDP. Serious alternative if measured QUIC overhead/admission is unacceptable. |
| [MsQuic](https://github.com/microsoft/msquic/blob/main/docs/Release.md) | MIT, C API, efficient native Windows integration | macOS listed best effort rather than officially supported, so not the first Intel/ARM platform proof. |
| Parsec BUD | Proprietary mature design | No code/reconstruction or compatibility effort; use only public conceptual insights. |

**Recommended architecture to test:** QUIC DATAGRAM as a secure, congestion-aware carrier, with an intentionally separate audio/stream layer. Assess AOO for the receiver/source, reblocking, jitter and optional clock correction rather than reinventing these parts. AOO callback proof below is **not networking or security proof**. Native client should reuse authenticated host/session control, not a port derived from an unauthenticated invite or merely a VPN address. AOO may need conversion adapters and its resend control policy must respect transport expiry and congestion. If its behavior is unsuitable (size/latency/clock), preserve our lean PCM contract and implement a vetted RTP/DTLS-SRTP lane as an independent experiment.

### Platform and license boundaries

- Go 1.26 [supports macOS 12 or later](https://go.dev/doc/go1.26#darwin), including target Ventura 13.7.8. Go supports Windows AMD64, macOS AMD64/ARM64; pure-Go QUIC can cross-build with CGO_ENABLED=0. Cross-build success does **not** establish runtime, drivers, signing or native audio timing. Go v1.28 will be the [last release supporting Ventura](https://go.dev/doc/go1.28#darwin), so plan a platform compatibility/security policy before long-lived production support. Do not instruct an OS upgrade.
- AOO [INSTALL](https://github.com/Spacechild1/aoo/blob/dc2a5be2962ba02d6cebe297f31f2774f34e7bc7/INSTALL.md) documents CMake/MSVC and old macOS deployment target. Test both Mach-O architectures with a proper toolchain and real host; this lab does not claim that. It builds with AOO_NET=OFF and AOO_USE_OPUS=OFF, no PortAudio/JUCE/Pd, no addition to TailRemote release.
- The upstream AOO [license](https://github.com/Spacechild1/aoo/blob/dc2a5be2962ba02d6cebe297f31f2774f34e7bc7/LICENSE) is BSD-style. SonoBus application is GPLv3; do not import app code. QUIC-go is MIT. Source experiments inherit TailRemote's AGPL terms; keep third-party copyright/license notices and audit transitives before distributing actual binaries. No release or installer is published by this workflow.

## Lab 1: actual native QUIC DATAGRAM transport

A separate standalone Go program binds **only 127.0.0.1** on ephemeral ports, creates mutually authenticated server/client TLS 1.3 with private in-memory CA/certificates, mandatory ALPN, no insecure verification mode, and no session resumption/0-RTT. It negotiates exact profile+count on one reliable stream; a distinct explicit Start is required. It verifies no media before Start, then generates bounded 10-ms synthetic capture batches.

New experimental wire (not compatible with browser PCM-v2): 36-byte header with TRND magic, v1, rate code, depth, channel count, random negotiated per-session epoch, 32-bit sequence number (no wrap in this bounded experiment), 64-bit sample position and capture time in microseconds on the sender media clock, 120-frame count, zero reserved bytes. The sample payload is stereo signed linear little-endian 16/24-bit. Maximum payload+header 756 bytes (S24LE, no fragmentation needed under 1200-byte QUIC packets). Sequence position and format are checked strictly. A 256-packet sliding media anti-replay window rejects duplicates and old packets in addition to QUIC packet-level authentication and replay handling. Production epochs should be negotiated on the authenticated control channel; received datagrams cannot reset a stream.

Pacing: fixed source timeline, bounded app queue of 8, skip expired packets that have spent >80 ms prior to submitting to the library. One media sender worker avoids blocking source/control when the library's fixed 32-message send queue fills. Entry success means only queued by QUIC, not delivered. The library may retain a datagram longer than the application threshold; this is precisely why delivery age and on-time counts are printed. Production would require expiry-aware library/admission or a lane with verified nonblocking stale eviction. No automatic data retransmission in the PCM datagram lane. No audio concealment or clock correction in this transport-only test. Optional deadline-bounded redundancy/FEC, high-quality Opus fallback, or a gap-fade mode are future explicit alternatives; none is silently applied to raw PCM.

Synthetic load: 8 seconds, 2940 packets at 44.1 kHz or 3200 at 48 kHz, 171 round-trip reliable control probes. Delay proxy modifies **encrypted native QUIC UDP packets**, with independent seeded directions and 1024 queued datagrams per direction, no real external network. Cases: local 44.1/16, 48/24 fixed 25 ms each way, 44.1/16 fixed 70 ms each way, variable 25–70 ms preserving order, variable 25–70 ms allowing reorder with zero injected loss, 48/24 variable + 0.5% encrypted UDP loss. This is aligned with the previous SCTP benchmark workload, not identical packet traces or a measured customer network. Reliable probe delivery remains mandatory. This first proof has **no simultaneous video load**, and does not guarantee application-level per-media priority. End-to-end age is computed on one shared monotonic clock inside the lab; distributed machines need clock calibration.

The printed JSON fields distinguish generated, application admission drops/expiry, submitted-to-QUIC, errored calls, valid received, reorder, late thresholds (150/220 ms measured capture-to-receive, not audible playback latency), proxy queue/oversize/forced-loss counts, reliable-control latency, and QUIC RTT/cwnd/loss counters. No claim that all queued data had physically left the sender; no claim that an observed one-way age is device playout latency. Only no-loss local has a 95% baseline requirement; impaired cases intentionally expose bad candidate results instead of replacing them with false success. Wire tests require exact synthetically generated payload bytes, reject malformed headers or obsolete epochs, and reject unauthenticated clients/wrong trust roots.

Run in disposable lab only:
 
    cd native-transport-lab
    go mod tidy
    go mod verify
    go test -v .
    go run . -seconds 8

The branch CI checks Linux real QUIC, native Windows smoke and cross-compilation of Linux/Windows/macOS Intel/ARM. Verified run and exact results are below.

## Lab 2: upstream AOO callback-only comparator

Build exact upstream commit dc2a5be2962ba02d6cebe297f31f2774f34e7bc7 with CMake, networking, Opus, server, physical-device examples and plugins disabled; C++ harness routes the source/sink packets **in memory only**, not on the network. Test fixed 120-frame 44.1/16 or 48/24 capture/receive blocks using distinct ascending stereo sample markers; dynamic resampling and resend disabled for clear initial comparison. The harness estimates approximate unique played markers, not exact integer bits or real audio quality. It simulates local, fixed RTT50 and reorder 25–70 ms; uses buffer sizes explicitly reported in source. Distinguish AOO event counters from network packet loss and note startup/tail silence. Actual secure AOO-over-QUIC, clock drift tests, retransmit time budgets, sample-level A/V alignment and native device APIs are future gates. If AOO compiles but the callback comparator fails, record the exact blocker rather than claiming integration.

## Measured result (29 Dec 2026)

All three jobs in [run 52559676911](https://github.com/CatKeks/tailremote/actions/runs/52559676911) passed at source commit **afc9eee716e89a0cb6452f29bab59dc453cf054a**. The Linux benchmark [job log](https://github.com/CatKeks/tailremote/actions/runs/52559676911/job/162623268295) used Go 1.26.12 / quic-go v0.66.0; go mod verify, Go race detector tests (wire profiles, replay, profile validation and mTLS wrong client CA / missing client cert / wrong server CA), and go vet passed. No unauthorized session reached Start. This is measured in the test harness, not user's computers.

### QUIC actual UDP encrypted experiment — Linux, 8 s per row

| Case | Generated / valid exact received | App queue / expiry / API drops | Reordered received | Capture-to-arrival p95 / max (ms) | Received ≤150 ms | Control echoed |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 44.1/16 local | 2940 / 2940 | 0 / 0 / 0 | 0 | 10.18 / 11.16 | 2940 | 171/171 |
| 48/24 fixed 25 ms each way | 3200 / 3200 | 0 / 0 / 0 | 0 | 34.26 / 34.82 | 3200 | 171/171 |
| 44.1/16 fixed 70 ms each way | 2940 / 2940 | 0 / 0 / 0 | 0 | 80.52 / 82.16 | 2940 | 171/171 |
| 44.1/16 25–70 ms ordered | 2940 / 2940 | 0 / 0 / 0 | 0 | 75.03 / 80.41 | 2940 | 171/171 |
| 44.1/16 25–70 ms reordered, zero injected loss | **2940 / 2940** | **0 / 0 / 0** | **1743** | **75.40 / 81.61** | **2940** | 171/171 |
| 48/24 25–70 ms reordered, nominal 0.5% encrypted UDP loss | **3200 / 2592** | **590 / 0 / 0** | 1833 | **230.67 / 294.13** | **1394** | 171/171 |

No malformed packets, replay-window rejects, unexpected proxy peers, oversized UDP packets or proxy queue overflow in any case. The loss case proxy actually dropped 31 of 5052 encrypted UDP packets (both directions, not PCM packets); of 2610 admitted media messages, 2592 were received before the 800 ms drain limit. Peak blocking SendDatagram call 62.17 ms; app queue reached 8, QUIC cwnd 20,843 bytes, p99 age 255.13 ms, control p99 RTT 222.56 ms. Compare with zero-loss reordered 44.1/16: max send API call 0.219 ms, QUIC cwnd 48,000 bytes, p99 capture-to-arrival age 78.89 ms, control p99 RTT 138.93 ms.

**Interpretation:** correct QUIC loss accounting under reordering successfully kept all datagrams in the zero-loss synthetic path. Prior [SCTP classified experiment](https://github.com/CatKeks/tailremote/actions/runs/52556887418) reported 2006 of 2940 sender admission rejects under a similar variable reordering workload, despite zero simulated network loss; all were congestion-window rejects. Current QUIC proof is encouraging for *this specific failure mode*. However, runs use different transport/coalescing, scheduling and random UDP packet traces; no simultaneous video, real endpoint or network bandwidth measurement. They are **not a fair final product benchmark**. At 48/24 plus injected loss, QUIC still had 608 missing messages (19% of generated), and 1198 of the valid received messages arrived after 150 ms. Lossless delivery/low delay cannot be guaranteed under congestion. Do not present this as stable studio playback yet.

A further QUIC candidate is [Quinn](https://github.com/quinn-rs/quinn) (Rust, MIT/Apache-2.0, tested on Linux/macOS/Windows). Its [nonblocking send_datagram and send-buffer configuration](https://docs.rs/quinn/latest/quinn/struct.TransportConfig.html) explicitly allow dropping oldest unsent datagrams to admit latest data, unlike quic-go's fixed 32-message blocking queue. Compare the same constrained/reordered/loss test with a small bounded byte queue and make intentional expiry visible. This may reduce stale *age*, not recreate lost PCM. Add congestion feedback, low-bandwidth profiles/Opus selection, and playout deadline budget rather than silently dropping samples. Preserve strict raw PCM mode without hidden resampling or concealment.

### Native Windows smoke and executable architecture

The [native Windows runner](https://github.com/CatKeks/tailremote/actions/runs/52559676911/job/162623268109) passed the same strict wire/auth tests and real two-second loopback runs: 735/735 exact at 44.1/16 local; 735/735 under zero-loss 25–70 ms reordering, 411 received out of order, zero drops/replay/malformed, p95 74.92 ms / max 79.53 ms; 42/42 reliable probes. The isolated Linux job cross-built stripped pure-Go executables:

| Target | Verified file format / architecture | bytes |
| --- | --- | ---: |
| Windows x64 | PE32+ x86-64 console | 6,635,008 |
| Mac Intel | Mach-O 64-bit x86_64 | 6,622,080 |
| Mac Apple Silicon | Mach-O 64-bit arm64 | 6,058,146 |
| Linux x64 | stripped static ELF x86-64 | 6,512,802 |

No signed release, Mac runtime test, native hardware capture or user-device install. These sizes are an audio transport **lab** including its test harness, not the existing 0.5 MB host. Evaluate native app packaging and size independently.

### AOO callback-only result — Linux, 2 s per row

The [AOO job](https://github.com/CatKeks/tailremote/actions/runs/52559676911/job/162623267732) compiled the pinned library with AOO_NET=OFF and no Opus/physical audio. Static libaoo.a 841,824 bytes and probe executable 461,792 bytes, as built. AOO binary messages were ≤504 bytes (16-bit), ≤744 (24-bit).

| Synthetic callback path | profile; configured AOO sink latency | Unique approximate marker blocks / generated | Drop events | underrun / overrun events |
| --- | --- | ---: | ---: | ---: |
| local | 44.1/16; 60 ms | 735 / 735 | 0 | 0 / 0 |
| fixed 25 ms each way | 48/24; 100 ms | 800 / 800 | 0 | 0 / 0 |
| variable 25–70 ms, reordered | 44.1/16; 110 ms | 733 / 735 | 2 | 0 / 0 |

All forward messages reached the simulated endpoints (741/741, 806/806, 743/743 respectively), zero queue overflow, unexpected endpoints, duplicate markers or non-marker blocks; measured all **approximate** float marker samples, no assertion about raw PCM bit-for-bit conversion. Dynamic resampling and resend disabled. Silent blocks across initial buffer and a 650 ms drain are not an audible glitch measurement. This is not a network comparison with QUIC; it establishes actual AOO source/sink packet callbacks and playout with the proposed embedding mechanism. AOO's own library remains alpha; secure AOO-over-carrier integration is the next experiment.

## Next milestones

1. Measure both lab results and platform sizes; compare no-loss integrity, dropped/late packets, control continuity and tail latency under the same deterministic workloads. If QUIC is poorer than repaired SCTP, examine alternate carrier (SRTP/DTLS) or lower-overhead packetization, not unbounded queues.
2. Secure AOO callback encapsulation proof if appropriate: authenticate peer first, negotiate authorized stream IDs, enforce explicit Start/Stop, bound packets and concurrent sources, no auto-invite/capture, independently enforce host consent for reverse mic. Revoke on disconnect; no lingering receive endpoint. Limit retransmits to packets still deliverable before playout; AOO on private LAN/Tailscale alone is not blanket authorization for every tailnet peer.
3. Build native audio-only control client for Windows x64, Intel Ventura and ARM Mac; shared/virtual-device I/O (CoreAudio/WASAPI), compare 16-bit vs compressed. Clock drift correction is explicit DSP mode; measure bit-exact wire vs physical output independently. User-selected profile and jitter guard with telemetry.
4. Add synchronized video timing mapped to authenticated monotonic media clocks and A/V Sync mode; compare measured delay to Parsec/RustDesk on same authorized devices. Then integrate native viewer, own NAT signaling and collaborative room permissions. No new public service or physical capture introduced by this experiment.
