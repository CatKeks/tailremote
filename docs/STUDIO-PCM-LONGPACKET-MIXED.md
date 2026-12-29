# Mixed-media long-packet A/B (fixed64, test only)

[CI 52564991066](https://github.com/CatKeks/tailremote/actions/runs/52564991066), tested code `eb1e0d791ac966abdc7aecc819b06df5f279713c`. Both 16- and 24-bit matrices passed. No source promotion, artifact or device capture; experiment rebases the separately gated TRP3 fixture on the original 64-flight-slot transport (no flight-policy changes). The earlier audio-only comparison is in the longpacket experiment branch.

## Conditions

Actual native TailRTC and Chrome DTLS/SCTP with RTP H264 720p30, 240 synthetic test-pattern frames (~2 MB encoded over 8s), and 400 Opus constant-128kbps packets (digital silence, 128000 bytes) produced by ffmpeg. 8s exact deterministic integer PCM, native enqueue in 10ms batches. Same 35–45ms one-way independent datagram reorder proxy each pair; route-like spikes switch to 70–115ms in both directions for proxy age [2.4,3.7) and [5.2,6.6) seconds (not exact producer timestamps). Loss variant randomly rejects 0.5% encrypted DTLS application records after first second; this is not uniform media or actual WAN loss. Finite downstream bottleneck serializes datagrams (including 28 byte IP/UDP overhead) at 2600kbps with 60ms queue limit and preserves datagram order; deliberately insufficient for all simultaneous streams. Seed fixed per datagram, not per PCM sample, so different packetization has different drop/reorder draw sequence. Single run per cell, not a population estimate.

v2 original 120 frames, v3 240 for PCM16, 160 for PCM24; both exact signed samples. 16-bit packets 504→984 bytes; 24-bit 744→984. Added sample collection wait no more than 2.72ms (44.1k/16bit) or .83ms (48k/24bit) per packet, same 10ms synthetic capture batches. A lost v3 packet covers correspondingly longer audio than one v2 packet.

| Rate/format | Scenario | PCM version | Received frames (% exact 8s) | Native transport (cwnd / flight / control) | PCM max arrival gap ms | Video decoded (of 240) | Opus received (of 400) | Reliable RTT p95/max ms | Proxy DTLS loss / bottleneck drop |
|---|---|---|---:|---|---:|---:|---:|---:|---:|
| 44.1k/16 | Moderate | 2 | 352680 (99.97%) | 1 (0/0/1) | 65.6 | 240 | 400 | 94.5/127.3 | 0/0 |
| 44.1k/16 | Moderate | 3 | 352800 (100.00%) | 0 (0/0/0) | 18.7 | 210 | 400 | 91.8/97.7 | 0/0 |
| 44.1k/16 | No-loss spikes | 2 | 335760 (95.17%) | 142 (0/139/3) | 54.1 | 210 | 400 | 215.8/234.2 | 0/0 |
| 44.1k/16 | No-loss spikes | 3 | 352320 (99.86%) | 2 (0/0/2) | 59.8 | 210 | 400 | 205.7/224.2 | 0/0 |
| 44.1k/16 | .5% DTLS loss + spikes | 2 | 284760 (80.71%) | 556 (165/390/1) | 210.6 | 210 | 400 | 208.7/234.7 | 24/0 |
| 44.1k/16 | .5% DTLS loss + spikes | 3 | 341520 (96.80%) | 40 (34/6/0) | 84.2 | 210 | 400 | 221.1/472.2 | 14/0 |
| 44.1k/16 | 2.6Mbps bottleneck | 2 | 89280 (25.31%) | 2040 (283/1757/0) | 260.3 | 45 | 354 | 296.6/550.9 | 0/448 |
| 44.1k/16 | 2.6Mbps bottleneck | 3 | 123360 (34.97%) | 886 (73/813/0) | 312 | 18 | 334 | 399/698.2 | 0/407 |
| 48k/24 | Moderate | 2 | 383880 (99.97%) | 1 (0/0/1) | 30.2 | 240 | 400 | 95.9/115.9 | 0/0 |
| 48k/24 | Moderate | 3 | 383680 (99.92%) | 2 (0/0/2) | 13.6 | 210 | 400 | 91.3/96.3 | 0/0 |
| 48k/24 | No-loss spikes | 2 | 357960 (93.22%) | 217 (0/216/1) | 43.8 | 184 | 400 | 210.3/239 | 0/0 |
| 48k/24 | No-loss spikes | 3 | 383040 (99.75%) | 6 (3/1/2) | 60.8 | 181 | 400 | 207.7/225.5 | 0/0 |
| 48k/24 | .5% DTLS loss + spikes | 2 | 272040 (70.84%) | 919 (525/383/11) | 249.4 | 210 | 400 | 330.6/533.4 | 29/0 |
| 48k/24 | .5% DTLS loss + spikes | 3 | 312000 (81.25%) | 438 (263/174/1) | 166.2 | 189 | 400 | 270.1/555.8 | 20/0 |
| 48k/24 | 2.6Mbps bottleneck | 2 | 76320 (19.88%) | 2412 (556/1820/36) | 287.3 | 27 | 332 | 343.6/598.2 | 0/457 |
| 48k/24 | 2.6Mbps bottleneck | 3 | 78880 (20.54%) | 1805 (447/1329/29) | 848.7 | 35 | 301 | 1359.4/1761 | 0/537 |

All 171 reliable probe round trips in every cell delivered exactly, zero invalid/duplicate PCM, full/stale/peer/DTLS/other/revoked drops all zero. Native original (v2) duplex consent/revoke and exact echo regression, wire + SPSC test, native SCTP regression passed with address/undefined sanitizer instrumented native fixture. In the no-loss spike test, frame coverage improved to 99.86% (16-bit), 99.75% (24-bit) while receiver still experienced ~60 ms gaps. With deliberate DTLS loss, 96.80% and 81.25% coverage; residual missing samples may still sound bad. Under deliberate bottleneck, both PCM versions failed to deliver enough frames, video suffered and v3 reliable control tail sometimes regressed (48k/24bit p95 344→1359ms). Never interpret this as an audio playout or real WAN test.

**Conclusion:** fewer PCM packets per second significantly reduce flight admission loss during route-like delay spikes at sufficient available bandwidth, without changing flight limits or reliable reserve. Do not select v3 as a cure for oversubscription. A production decision must combine bandwidth-aware congestion fallback and a control RTT guard, retain exact negotiation/compatibility, update playout timing per negotiated frame size and test real audio hardware/physical connection. Larger packets alone do not prove audible improvement, bit-perfect uninterrupted playback or acceptable control latency.
