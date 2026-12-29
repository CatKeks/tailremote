# Studio PCM duplex transport — isolated development experiment

Parent: [verified receive gate](STUDIO-PCM-RX-GATE.md), commit [415a8ae](https://github.com/CatKeks/tailremote/commit/415a8aed47c9dfb01cccca1d17a68007c63e1294). This branch adds a native transmit primitive and synthetic echo harness, **not a production PCM or desktop audio feature**. It does not connect the host application or current viewer to this stream, open any microphone/device, implement a virtual audio input, or change the default Opus behavior. No new capture starts automatically.

## Native TX experiment

- A session owner must explicitly enable an exact TX profile; RX and TX permissions/profiles are separate. The SCTP association must advertise PR-SCTP Forward-TSN support. The server binds advertised support to its existing authenticated SCTP cookie; the client reads the peer's INIT-ACK parameter. The exact Studio DataChannel must be accepted separately from legacy control. Wire packets must match the negotiated TX profile.
- Native I/O thread primitive `tailrtc_sctp_try_send_studio_pcm` admits one 504/744-byte unordered unfragmented binary message only if the transport has immediate capacity. No unsent PCM enters the SCTP reliable control queue. It reserves two chunk-sized windows for interactive control, limits outstanding Studio chunks to 64 and preserves 64 TX ring slots; on zero window, congestion, pending reliable work or WANT_WRITE it drops rather than queues or retries. Existing DTLS may hold its one pending record after acceptance: this is not an end-to-end latency bound.
- On inferred loss (three missing SACK indications or T3 timer), the PCM chunk is marked abandoned and its flight budget released. SCTP never retransmits abandoned PCM; it instead sends a conservative Forward-TSN across only a contiguous prefix of abandoned unordered Studio chunks. This skip is retried until the peer cumulatively acknowledges it; TX ring slots are not reused before that acknowledgement. The forward frontier never crosses a reliable chunk, even if gap-acked. Reliable control continues its prior retransmission logic, and Studio loss reduces the congestion window. This intentionally conservative behavior can wait behind an earlier missing reliable chunk, which must be measured.
- No public audio-thread queue is wired. The test harness performs a synthetic-only echo from the native I/O receive callback; it is not a microphone loopback feature and must not be reused as one. Production capture/render queues must be bounded and nonblocking, with explicit session consent and revocation. Browser local DataChannel open state does not prove authorization; explicit app-level signalling and profile/direction acknowledgement must precede live media.
- Remaining limitations: no production sender API/producer queue, no sustained-rate/RTT/throughput benchmark, no cross-platform MbedTLS/native builds or real audio routing verification for this experimental branch. Native transport and video use independent queues; audio/video timing and drift still need to be implemented and measured. No bit-perfect DAC or end-to-end latency claim.

## Verification

Locally the legacy native SCTP suite and new TX policy tests passed normal and ASan/UBSan builds: PR capability/disabled gate, malformed profile, zero window and WANT_WRITE no unsent queue, TSN wrap, lost PCM never retransmitted, lost reliable control retransmitted, no Forward-TSN skip across reliable data, repeat lost-forward recovery, fast loss and bounded backpressure. The older receive gate remains independently verified by CI; the new actual browser/native duplex echo is pending CI.

The synthetic Chromium/native test uses the same four negotiated profiles and disabled host as the prior receive-only test. Its fixture echoes exactly the received signed samples and positions with the native PR-SCTP sender and browser adapter checks all returned bytes/integers. Invalid/extra/disabled traffic must never echo or become control. This tests localhost ICE + DTLS + SCTP only, not native audio devices, sustained streaming/network behavior or production signaling.

```sh
cmake -S tailrtc -B /tmp/studio-tailrtc -DTAILRTC_CRYPTO_BACKEND=openssl -DTAILRTC_ENABLE_SANITIZERS=ON -DTAILRTC_BUILD_TESTS=ON -DCMAKE_BUILD_TYPE=Debug
cmake --build /tmp/studio-tailrtc
ASAN_OPTIONS=detect_leaks=0 UBSAN_OPTIONS=halt_on_error=1 ctest --test-dir /tmp/studio-tailrtc --output-on-failure
ASAN_OPTIONS=detect_leaks=0 UBSAN_OPTIONS=halt_on_error=1 python3 tests/studio_pcm_browser.py --host /tmp/studio-tailrtc/studio_pcm_browser_host
```

Next: verify actual native-to-browser packets under synthetic loss/reorder/backpressure and sustained transmit cadence; add explicit scoped native queue/API, negotiated signaling in authenticated host/viewer, and audio device routing. Preserve legacy control and fallback Opus, then test the Windows and macOS device matrix. Only later add clock drift correction and AV sync/shared rooms.
