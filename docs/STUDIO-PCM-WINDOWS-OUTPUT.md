# Studio experimental Windows output lane (gated integration patch)

This is the first limited application integration, building on the verified [browser playout](STUDIO-PCM-BROWSER-PLAYOUT.md) ([e859ea5](https://github.com/CatKeks/tailremote/commit/e859ea5d0cf13817d624f2397c04f10578e19d65), [green CI](https://github.com/CatKeks/tailremote/actions/runs/52495440171)). **This individual checkpoint was portable-tested; subsequent cumulative Windows native CI and an unsigned development package are now verified. Actual hardware capture and playback remain unverified. This is not a supported audio release.** Host and viewer default to existing Opus. No native driver installation, no reverse mic, no Mac host capture, no auto-enabled Studio sessions.

## Current native Windows development build

The [successful feature CI run](https://github.com/CatKeks/tailremote/actions/runs/52534748853) built the actual Windows x64 PCM + mic host and passed all four jobs: 24/24 native Windows CTest (two Studio tests have assertions enabled on Release MSVC), 38/38 production raw HTTP contract tests including two new Studio default-deny/endpoint-privacy tests, all three cumulative Linux web/native/synthetic transport jobs, 11/11 ZIP/setup extraction hash matches, and both Studio AudioWorklets present in the real portable package. [Download the unsigned feature artifact](https://github.com/CatKeks/tailremote/actions/runs/52534748853/artifacts/18149939674) (1,278,062 bytes, expires 2027-01-12 13:55:18 UTC, outer SHA-256 `49c64757149220ca658b48272f2de971c486aa13e05c846a2a2e074f3d65acd3`, source commit `7b34b4e854cda3159d8046ebb780a5da036aabdc`). No physical WASAPI capture, virtual cable, Cubase PCM, WAN playout/latency, or native Mac host/viewer has been verified; this is a development build only.

[Safe portable launch, playback verification and rollback](STUDIO-TESTING.md#first-controlled-test-windows-program-pcm-output-to-the-mac-browser). Subsequent cumulative code includes a separately gated reverse mic experiment; the program output mode in this guide still accesses no mic.

## Explicit gates and fallback

1. A local Windows host operator must explicitly run a development host with process environment variable `TAILREMOTE_STUDIO_PCM_OUT=1`. No client request can enable this when the host operator has not opted in. Host advertises experimental version 2 only with this gate.
2. The viewer must deliberately choose an exact URL query such as `?studioPCM=48000-24` (supported: 44100-16, 44100-24, 48000-16, 48000-24), with audio enabled, Windows host capability advertised and a secure browser context. If rate or AudioWorklet unsupported, remain on Opus. Existing browser security is not bypassed. The authenticated offer/answer must acknowledge the exact version, sample rate, signed bit depth. Otherwise the viewer closes the experimental lane.
3. Once connected, a viewer click/keypress in the remote picture explicitly resumes the audio context. Only after resume and transport readiness does the viewer POST to its authenticated existing session's /studio endpoint. The Windows host checks selected profile, local opt-in, session ownership, connected transport and negotiated DCEP/PR-SCTP TX readiness. An SDP offer alone never starts the optional PCM capture.
4. The separate `StudioLoopback` thread requests shared-mode WASAPI default **render endpoint** loopback in stereo IEEE_FLOAT at the selected rate, with OS shared format conversion enabled when supported. Packetize native float directly to the requested signed S16/S24 TRP2; no S16 padding. Pass bounded producer queue to native I/O. Existing Opus capture/send remains active as fallback; browser disables its incoming Opus audio track only after the Studio AudioWorklet actually acknowledges a primed jitter buffer and the authenticated start response succeeds.
5. Muting or stopping Studio revokes TX for that session and stops the separate capture thread. For this experiment, reconnect with the explicit choice to enable PCM again; unmute otherwise uses ordinary Opus. Capture failure, no packets for 2 s, unsupported format, browser worklet failure, or missing exact host acknowledgement falls back to Opus. If stop cannot be confirmed, retire the session and reconnect without Studio. Pending queue is bounded and no old PCM is retried. Session close/destruction revokes and joins the capture producer; no reverse input or mic is accessed.

The capture source currently selects the current default WASAPI render endpoint; specific endpoint selector, seamless device switching and explicit resampler remain future work. If source discontinuity occurs after the initial buffer, stop rather than invent a clock. Frame positions count received frames in the selected rate; no A/V sync or clock-drift correction yet. OS shared mode may convert source format/sample rate, so do not promise actual hardware 24-bit/DAC bit-perfectness. Running both PCM and Opus in parallel is a dev-only fallback strategy; measure network and CPU before optimizing.

## Verified vs pending

- Local full web suite **76/76** including output profiles/security gates, mocked exact offer acknowledgement, user-triggered start, worklet prebuffer acknowledgement, stop/revoke, unsupported answer and ambiguous capture failure/stop. No host start occurs on default boot, missing acknowledgement, or absent viewer start.
- Portable C++20 profile and real float packetizer adapter test passed with warnings as errors; validates host permission, requested profiles and true 24-bit precision below one S16 LSB. Python/minifier check passed locally without the esbuild binary. [CI web and portable job](https://github.com/CatKeks/tailremote/actions/runs/52496994649/job/162409036283) passed 76/76 tests, legacy browser smoke, C++ profile test, and actual offline Worklet for both source and separately bundled release asset at the production URL (four exact stereo profiles, disabled silence, five states in each). Capture core CI also passed. The unchanged native transport job repeated the previously observed legacy startup timing failure (peak_burst <= 30); 7/8 CTests passed, but the real synthetic duplex browser test still passed all five states with zero queue drops. No threshold was weakened, and the overall CI run is not green.
- Existing synthetic native/browser duplex/queue/AudioWorklet tests remain in CI. Prior verified checkpoints are in the separate branches.
- **Unverified at this historical checkpoint: MSVC/native Windows build (subsequently verified in cumulative CI above), real host WASAPI shared format support, physical playback, Cubase/FlexASIO, end-to-end network latency and A/V offset, secure-context route on actual devices, Intel Ventura and ARM native hosts.** No Windows compiler/SDK in the cloud shell. Initial baseline Windows build timed out before compilation during Mbed TLS archive extraction; Mac runner jobs cancelled before setup with no artifacts. A build-only [CMake extraction fix](https://github.com/CatKeks/tailremote/commit/8b50a79c938afb56d8f14a34cc698df8f1fffd70) is now also applied here: the same verified archive, bounded extraction timeout and diagnostic logs. Small local CMake extraction test passed, Windows-native rerun remains required. Windows build/package job is manual on this experimental branch to avoid starting a duplicate heavy build while the baseline runner is occupied.

## Controlled test procedure after a successful native CI build

- First verify legacy Opus screen/audio/control on Windows with no opt-in and no Studio URL query.
- On a separate controlled Windows development host/session, not over an installed official host, start the freshly built test host with the environment variable above. For example from PowerShell that launches the isolated executable: set `$env:TAILREMOTE_STUDIO_PCM_OUT='1'`, then run that test executable. A service or already running process will not receive the new environment variable. Do not disable platform security or overwrite signing/official installations.
- In an authenticated compatible browser using a proper HTTPS secure origin (or controlled localhost lab origin), append the query to the existing viewer URL. Wait for the picture and deliberately click the picture; verify the worklet path and Opus fallback. Insecure HTTP remains Opus; do not bypass browser security. Test source selection/default device change and shared WASAPI mode using FlexASIO/Cubase. Try 44.1/48 kHz, 16/24-bit synthetic stereo patterns, left/right polarity, output and mute/reconnect, host process loss, network impairment, and record actual wire profile, queue counters/latency and rendered result.
- Check no mic permission, talkback or virtual driver requested. The actual real reverse-input feature is the next gated direction through an explicitly chosen existing virtual endpoint (Windows virtual cable or macOS BlackHole can be evaluated), not an automatic USB/ASIO driver project. Host sound plus separate room voice comes later.
- Do not publish installers as supported or claim an improvement over Parsec/RustDesk until these measurements are complete. Main and upstream untouched.


### Optional long-packet experiment

TRP2 (120 stereo frames, 504/744 bytes) remains unchanged. Explicit Windows
owner opt-in plus viewer-selected TRP3 can negotiate 240 stereo frames at
16-bit or 160 at 24-bit, each 984 bytes, same sample rate/depth, independent
channel label `studio-pcm-v3`. Both sides validate exact explicit version/frame
count; no capture before separate Start PCM. System-audio capture is driven by
the existing shared-mode WASAPI loopback, not a new virtual driver. The
variable-size accumulator and bounded SPSC handoff remain exact and cannot
reclassify v3 as mic or control. Original SPSC/cwnd/flight policy remains
bounded; no network retransmission for old PCM. Receiver duration is scaled
to frame count, and severe sustained actual missing playout returns to Opus.
Only Windows capture offers v3; this does not add native Mac/Windows viewer,
new ASIO driver or reverse macOS capture. See [test procedure](STUDIO-TESTING.md#optional-long-packet-pcm-development-build-not-a-release).


### Local owner render selection

The native host now offers a local-only **PC audio** chooser, with an explicit
active eRender ID/name or unchanged OS default. Both standard Opus and PCM
capture the same selected render snapshot when a viewer session starts; a
changed selection retires old sessions and cannot authorize stale capture.
Named endpoint removal/failure never selects another endpoint silently.
Read-only eCapture enumeration does not activate or transmit local inputs.
The optional reverse virtual mic render route remains separate and cannot
target the selected program-render destination. No Windows default or device
settings are changed; selection is process-local and resets on restart.


### Explicit one-click retry

After a capture interruption, requested PCM stays selected while actual
ordinary Opus and the reason are shown. Retry makes a fresh authenticated
offer with a one-use output-only browser gesture permit and waits for exact
profile/connected lane before asking the host to capture, rather than needing
a second click. No auto retry; owner gate, sound intent, previous stop
confirmation, endpoint selection and v2/v3/mic isolation remain unchanged.
