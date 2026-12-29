# Studio PCM v2: isolated receive gate (development only)

Parent: [Studio PCM wire contract](STUDIO-PCM-CONTRACT.md). This step begins transport integration, not audio-device integration. It adds an explicitly opted-in receive-only hook to TailRTC and an independent browser DataChannel adapter, without connecting either to production host/viewer capture or playback. **There is no live PCM, microphone redirection, user permission UI, host-to-viewer PCM, AV sync or hardware support claim.** Existing Opus and the normal viewer stay unchanged. Do not install this branch expecting bidirectional audio.

## Boundary and behavior

- The native session owner must explicitly supply an authorized callback and one accepted profile (44.1 or 48 kHz, signed 16 or 24-bit stereo) in `tailrtc_config_t` before creating an authenticated session. A peer's DCEP OPEN alone cannot authorize PCM. Without a callback or with an invalid profile, the sink is disabled.
- Reserve a separate `studio-pcm-v2` SCTP stream. Only one exact DCEP OPEN with unordered channel type, maximum zero retransmits and empty protocol is accepted. The stream never becomes the default control stream. Reserved streams cannot reopen as ordinary input. Complete unordered binary TRP2 traffic must have the exact wire length and match the negotiated profile before reaching the PCM sink. Drop malformed traffic; never forward PCM-looking traffic to the legacy control parser, even prior to OPEN. No device capture or playback occurs.
- The callback executes on the native I/O thread; its signed integer samples are valid only during the call. The session owner must copy into a bounded media queue without blocking. At this stage destruction ends the permission; a dedicated live mute/revoke API and permission UI remain future work.
- Browser module `web/studio-pcm-channel.js` is deliberately not imported by the existing viewer. It uses explicit prior capability selection and authorization, requests no microphone, creates an unordered zero-retransmit binary DataChannel and limits the browser send queue (default 8 packets; no retries of stale packets). It checks incoming packet shape/profile but this is not evidence of native PCM transmission.
- TailRTC currently implements receive-side PR-SCTP handling, but not a tested native outbound unordered zero-retransmit stream. A declaration on the browser side is not proof that native outbound PCM works. The current native path sends no PCM.
- This is a bounded transport experiment inside the existing authenticated DTLS/SCTP session, not a new authentication or consent scheme. The production host does not supply the experimental callback, and the production viewer does not open the experimental stream.

## Validation

Local cloud Linux: run the prior wire fixtures, then all JavaScript tests (68 passed, zero skipped). Native SCTP test was compiled using OpenSSL with warnings treated as errors and passed in normal and ASan/UBSan builds. The test covers enabled/disabled receive gates, DCEP validation, early/lost/reordered/duplicated packets, separate legacy control, malformed sizes/types/fragments, exact signed samples and format validation at the session callback. The prior legacy SCTP soak (100000 mouse drops, 200000 reordered keys and wrap across 2500 virtual seconds) and outage test (five seconds, DATA loss 1/3, SACK loss 1/4, 300 reliable messages recovered) also passed. Real browser-to-native packets, user microphone/capture, Windows/macOS physical audio, and sustained network performance are still unverified.

```sh
cc -std=c11 -Wall -Wextra -Werror -pedantic tests/media/pcm/pcm_wire.c -o /tmp/tr-studio-pcm-wire
STUDIO_PCM_NATIVE_FIXTURE=/tmp/tr-studio-pcm-wire node --test tests/*.test.mjs
cmake -S tailrtc -B /tmp/studio-tailrtc -DTAILRTC_CRYPTO_BACKEND=openssl -DTAILRTC_ENABLE_SANITIZERS=ON -DTAILRTC_BUILD_TESTS=ON -DCMAKE_BUILD_TYPE=Debug
cmake --build /tmp/studio-tailrtc
ASAN_OPTIONS=detect_leaks=0 UBSAN_OPTIONS=halt_on_error=1 ctest --test-dir /tmp/studio-tailrtc --output-on-failure
```

The [first receive-gate CI run](https://github.com/CatKeks/tailremote/actions/runs/52491236123) passed the web/wire suite and all eight OpenSSL-backed native transport CTest targets with address/undefined-behavior sanitizers. The cloud shell lacks CMake; the local SCTP test instead used the same C source files directly with GCC and OpenSSL. LeakSanitizer is disabled because the local sandbox traces processes; that is not a statement about memory leaks in the complete host.

## Actual synthetic browser harness (verified)

`tests/studio_pcm_browser.py` launches an isolated headless Chromium, negotiates a real localhost SDP / ICE / DTLS / SCTP session with the `studio_pcm_browser_host` test executable, then passes synthetic signed integer PCM over the dedicated stream. It exercises all four profiles and a disabled host, sends malformed and wrong-profile frames, uses a separate legacy control ping/pong, and tests rejection of additional Studio streams. The browser never opens an audio device or requests capture. The fixture is test-only; it does not implement production signaling. Local C compilation and Python/JS syntax checks passed, but the local Chromium wrapper refers to a missing browser binary. The [initial browser CI run](https://github.com/CatKeks/tailremote/actions/runs/52491688465) established a browser session and legacy input, then exposed an incorrect test assumption: Chromium can mark a local DataChannel open before its DCEP OPEN is acknowledged. Browser readyState is not proof of authorization. Test native packet admission instead: a fixture-only first-packet acknowledgement confirms actual receipt, and attempted invalid/extra/disabled stream traffic must not reach the native PCM or control callbacks. Production signaling must explicitly acknowledge authorized profile/direction before live capture. The [revised CI run](https://github.com/CatKeks/tailremote/actions/runs/52492081376) passed all five actual Chromium/native sessions: four exact signed PCM profiles, three valid frames per profile, three attempted additional-stream frames per profile dropped, three disabled-session frame attempts dropped, and exactly two legacy control messages. All eight native CTest targets and the web/wire suite passed. This proves browser-to-native synthetic transport only, not hardware audio. The successor experimental branch adds native TX; this receive-only checkpoint remains available. Run after the native build:

```sh
ASAN_OPTIONS=detect_leaks=0 UBSAN_OPTIONS=halt_on_error=1 python3 tests/studio_pcm_browser.py --host /tmp/studio-tailrtc/studio_pcm_browser_host
```

## Integration checkpoints

1. Establish a real browser ↔ native DTLS/SCTP synthetic PCM loopback. Verify the disabled/rejected path; preserve legacy control while sending with induced loss, stale backlog and disconnect.
2. Implement native outbound partially reliable media delivery with a dedicated bounded queue, congestion/drop behavior, and compatible FORWARD-TSN semantics, without starving control. Verify both directions under overload.
3. Only then add versioned capabilities to authenticated host/viewer signaling; wire capture/AudioWorklet render, native audio-device selection, permission/mute/revoke, and virtual application input. Keep default Opus and fallback.
4. Build and test the supported platforms; exercise actual Windows WASAPI Shared/FlexASIO, CoreAudio/virtual input on macOS, format changes, drift and AV Sync on hardware. Do not advertise PCM or a supported OS until the relevant tests pass.
