# Studio development roadmap (experimental fork)

This branch is an independent engineering experiment, **not an official TailRemote release**. The original `main` branch remains untouched. Baseline: upstream [aeb64bb](https://github.com/LewisOrton/tailremote/commit/aeb64bb4d9c464598ba08d858b5579ca5a609117). Keep upstream notices, licenses, protocol fallback and interoperability; submit changes upstream only after review and real-device testing.

## Goals

An efficient remote desktop for studio work on Windows x64, macOS Intel (x86_64, target Ventura 13.7.x), and macOS Apple Silicon (arm64). Initially reuse the upstream browser viewer and direct LAN/Tailscale connections. Retain the browser as a zero-install fallback; develop native viewer clients for macOS Intel/Apple Silicon and Windows x64 after the baseline and transport are verified. Preserve existing Opus behavior, and offer lossless stereo PCM transport with selectable signed 16/24-bit samples at 44.1/48 kHz. Add separately consented, bidirectional audio and low-latency vs synchronized playback modes. Later, support collaborative studio sessions and optional own signaling.

## Milestones and exit criteria

| Stage | Status | Exit criteria |
|---|---|---|
| 0. Fork baseline | Done | Isolated `studio` branch at explicit upstream SHA; fork `main` unchanged. |
| 1. Build and baseline test | In progress | CI builds test artifacts for Windows x64, macOS arm64, macOS x86_64; automated tests pass; install and launch checked on physical systems, including Ventura. |
| 2. PCM contract | Verified synthetic | Strict versioned signed S16LE/S24LE codec; 44.1/48 kHz stereo; exact C/JS interoperability; negotiation fallback; bounds, loss/reorder and regression tests. |
| 3. Real audio I/O | In progress (Windows cumulative native CI/package passed; physical audio and Mac native checks pending) | Existing Opus works; native capture/resampling and peer playback; selected reverse microphone appears as a real app-accessible input; no talkback leakage into program mix. |
| 4. Timing and performance | Planned | Studio (low latency) and AV Sync (common clock + bounded buffers), stable sample clock drift handling, end-to-end comparative measurements, network adaptation. |
| 4b. Native viewer | Planned | Prototype native hardware H.264 decode first (including legacy Intel), native audio output/input, bounded playout and timing telemetry, then shared cross-platform client for macOS x86_64/arm64 and Windows x64. Keep interoperable browser fallback; compare end-to-end delay, stability and power with the same host and network. |
| 5. Peer matrix | Planned | Intel ↔ Windows, ARM ↔ Windows, Intel ↔ ARM; both directions per pair, device/profile switching, reconnect, loss and sustained sessions. |
| 6. Autonomous networking | Planned | Secure direct UDP discovery/signaling, NAT traversal, authenticated optional self-hosted fallback relay, route and RTT telemetry. No forced relay. |
| 7. Studio Room | Planned | 2–3+ authenticated participants to one host; shared picture/program PCM, isolated voice talkback, invitations, per-participant volumes, view/control permissions and explicit control token. |
| 8. UX and distribution | Planned | Clear setup and settings, diagnostics, release artifacts, security review, installation instructions and real-device verification; no claim of official release. |

### Engineering checkpoints (separate branches; no official release)

- Baseline [studio](https://github.com/CatKeks/tailremote/tree/studio), upstream SHA aeb64bb: [build CI](https://github.com/CatKeks/tailremote/actions/runs/52489393004). Web passed; Windows timed out at dependency archive extraction before host compilation, both Mac runner jobs cancelled before setup. [Build-only extraction fix](https://github.com/CatKeks/tailremote/commit/8b50a79c938afb56d8f14a34cc698df8f1fffd70) added bounded CMake extraction and targeted manual runners; no native artifacts verified. An Intel retry also cancelled before setup. [Dedicated fixed Windows baseline run](https://github.com/CatKeks/tailremote/actions/runs/52501219846) passed CMake extraction and x64 host compilation, but CTest passed 21/22: `test_peer_discovery` failed `wake selects the newly discovered relay`; later sweep/path/device-ID and warm-wake assertions passed. HTTP contract tests and package/upload were skipped. A [test-only fixture correction](https://github.com/CatKeks/tailremote/commit/36e6c0dea4f26141d6123775ced3e6a3eadaac55) uses explicit IPv4 and matching TLS IP SAN, adds response diagnostics and strengthens the warm relay check, with no production code or timeout changes. Local TLS fixture verification passed; Windows root cause remains unproven. [Windows-only retry](https://github.com/CatKeks/tailremote/actions/runs/52502161044) passed 22/22 native and 36/36 HTTP tests, package validation and artifact upload. [Unsigned Windows x64 baseline artifact](https://github.com/CatKeks/tailremote/actions/runs/52502161044/artifacts/18135274266), expires 2027-01-12 10:39:18 UTC. This is ordinary upstream Opus, not the Studio PCM experiment; a physical Windows-to-Intel-Mac browser session was subsequently exercised. macOS host packages remain unverified.
- [PCM v2 wire contract](STUDIO-PCM-CONTRACT.md), [studio-pcm-contract](https://github.com/CatKeks/tailremote/tree/studio-pcm-contract): exact signed 16/24-bit and 44.1/48 kHz stereo native/JS codec, bounded reorder/fallback selection verified; [CI](https://github.com/CatKeks/tailremote/actions/runs/52490076324).
- [Isolated receive](STUDIO-PCM-RX-GATE.md) and [duplex transport](STUDIO-PCM-DUPLEX-TRANSPORT.md): actual Chromium/native ICE + DTLS + SCTP synthetic packet exchange in both directions, all four profiles, disabled/extra traffic and legacy control protected. [Duplex CI](https://github.com/CatKeks/tailremote/actions/runs/52493423339). No hardware or latency benchmark.
- [Capture core](STUDIO-PCM-CAPTURE-CORE.md) and [native queue](STUDIO-PCM-NATIVE-QUEUE.md): real 24-bit precision from float/native samples, bounded SPSC, native session I/O and revoke. [Capture CI](https://github.com/CatKeks/tailremote/actions/runs/52494100529), [queue CI](https://github.com/CatKeks/tailremote/actions/runs/52494886637).
- [Browser playout](STUDIO-PCM-BROWSER-PLAYOUT.md): actual offline Chromium AudioWorklet stereo exact samples across four profiles and disabled silence; [CI](https://github.com/CatKeks/tailremote/actions/runs/52495440171).
- [Gated Windows output integration](STUDIO-PCM-WINDOWS-OUTPUT.md): current limited patch; [portable/mock/staged browser CI job](https://github.com/CatKeks/tailremote/actions/runs/52496994649/job/162409036283) passed, native synthetic duplex passed, overall run failed unchanged legacy startup timing assertion. Native Windows compiler and physical device tests still required. Remote sound output only, no actual reverse microphone/virtual endpoint yet. The host gate and explicit viewer gesture/authorization retain standard Opus fallback.
- [Gated Mac output tap](STUDIO-PCM-MAC-OUTPUT.md): actual pre-Opus float path at the existing 48 kHz source, C/portable tests only; Swift/SDK/Intel Ventura physical tests pending. Mac 44.1 kHz conversion and actual reverse input not implemented. [Portable CI](https://github.com/CatKeks/tailremote/actions/runs/52498711261) green.
- [Reverse RX consent](STUDIO-PCM-REVERSE-CONSENT.md): mandatory default-deny activation/revoke before any actual virtual input; separate host permission and browser mic/device selection still required. [Consent CI](https://github.com/CatKeks/tailremote/actions/runs/52499435048) green.
- [Windows reverse mic limited integration](STUDIO-PCM-WINDOWS-MIC.md): selected existing virtual endpoint and local-only CLI, explicit browser mic start/stop, 48k PCM16 reverse test mode with upstream program Opus. [Cumulative portable CI at cb2d2a4](https://github.com/CatKeks/tailremote/actions/runs/52501114594) passed: 80/80 JS, 8/8 CTest, 5 synthetic browser/native duplex sessions and staged Worklet checks, including inactive mic producing zero unauthorized packets and silent monitoring. Native Windows/virtual cable/remote app not verified; Mac and Windows native jobs skipped deliberately. This branch is the current cumulative experiment. Simultaneous program PCM and reverse mic, Mac reverse input, actual hardware, latency and A/V Sync are not yet verified or implemented as applicable.

- [Windows cumulative feature build](https://github.com/CatKeks/tailremote/tree/studio-build-windows-pcm): The [successful feature CI run](https://github.com/CatKeks/tailremote/actions/runs/52534748853) built the actual Windows x64 PCM + mic host and passed all four jobs: 24/24 native Windows CTest (two Studio tests have assertions enabled on Release MSVC), 38/38 production raw HTTP contract tests including two new Studio default-deny/endpoint-privacy tests, all three cumulative Linux web/native/synthetic transport jobs, 11/11 ZIP/setup extraction hash matches, and both Studio AudioWorklets present in the real portable package. [Download the unsigned feature artifact](https://github.com/CatKeks/tailremote/actions/runs/52534748853/artifacts/18149939674) (1,278,062 bytes, expires 2027-01-12 13:55:18 UTC, outer SHA-256 `49c64757149220ca658b48272f2de971c486aa13e05c846a2a2e074f3d65acd3`, source commit `7b34b4e854cda3159d8046ebb780a5da036aabdc`). No physical WASAPI capture, virtual cable, Cubase PCM, WAN playout/latency, or native Mac host/viewer has been verified; this is a development build only. See [exact first Windows PCM test and rollback](STUDIO-TESTING.md#first-controlled-test-windows-program-pcm-output-to-the-mac-browser).

- [Windows diagnostic repair branch](https://github.com/CatKeks/tailremote/tree/studio-windows-pcm-diagnostics): **Verified Windows diagnostic artifact**: [download](https://github.com/CatKeks/tailremote/actions/runs/52543539930/artifacts/18155175511), [successful run](https://github.com/CatKeks/tailremote/actions/runs/52543539930), exact source `fd21f07a156ea04981bc781083f4d9891afdff0f`, 1,286,499 bytes, expires 2027-01-12 14:43:59 UTC, outer SHA-256 `2f6a7059c0bf79051b9fc76ea218804ca990b8245e6a3cd9d472ed14387d8d71`. All 4 CI jobs green: 84/84 JS, synthetic browser/native duplex and Worklet tests, 24/24 real Windows MSVC CTest, 38/38 raw HTTP contracts, real ZIP/install extraction 11 hashes. The added production bundled Chromium ↔ real Windows host fixture regression verified the user's audio=false initial offer, Sound re-enable as a fresh audio=true exact 48000/24 selection with Opus fallback, actual TX-only ICE/DTLS/DCEP native ready, zero capture and packets before a deliberate gesture, and actual Stream/Advanced Start PCM. Runner had no suitable WASAPI capture device: /studio safely rejected with `capture-init-failed`, so physical PCM capture/playout are **not verified** here. Previous CI browser fixture had local authorization header coverage issue and passed after test-only loopback proxy; production authentication unchanged. Explicit Sound enable for an opted-in PCM request blocked by muted audio generates a fresh Studio offer; no automatic capture. Authenticated host diagnostics and browser Worklet/RX counters distinguish requested, selected, active and fallback. Separate Start PCM control and preserved Opus. A real user session had exact profile acknowledgement and explicit native start success; actual packet delivery, playout and audio quality still unconfirmed.

### First physical baseline session (2026-12-29; informal observations)

- Windows x64 baseline host `36e6c0d` to an Intel Mac browser viewer on a different internet connection. Tailscale `status` and the viewer showed Direct P2P, UDP available; browser RTT varied roughly 50–107 ms. Nearest DERP latency is not the session's RTT.
- H.264 Media Foundation software encoding at 1280×720 reported roughly 1.3–1.6 ms/frame. Safari decoder time varied 9–39 ms/frame, with accumulating dropped frames; moving UI typically reported 26–30 fps. Chrome on the same Mac reported roughly 2.3–3.6 ms/frame with zero drops during the comparison, around 23–39 fps depending on movement. These are short UI-reported samples, not controlled latency benchmarks.
- In this test Data Saver (30 fps, 3 Mbps cap) was preferred: similar observed frame rate and subjective responsiveness to Maxxing, which occasionally stuttered more. Actual script settings and browser hardware acceleration should be verified before drawing broader conclusions. A short Cubase playback/zoom interaction on Chrome held around 30 fps, no observed drops, varying peer RTT; user reported acceptable responsiveness. Audio quality, receipt, synchronization and true interaction delay have not been independently measured.
- Some elevated Windows application windows appeared unresponsive while ordinary windows worked; investigate privilege separation/Remote Unlock in a controlled signed build, not by weakening security policies. Do not attribute this to codec speed.
- Native viewer is a separate deliverable, not a feature already available in the fork. Benchmark browser vs native on the same path; network RTT and decoding/playout delay are different metrics.

### Build matrix

Host artifacts: separate macOS x86_64/arm64 app ZIPs/DMGs and Windows x64 portable ZIP/EXE. The current upstream macOS package manifest and linker target 13.0, but public distribution currently targets Apple Silicon with newer OS requirements. Compiling on a modern Intel runner is **not** proof of successful launch or ScreenCaptureKit functionality on Ventura. Report CI compilation, tests, signing and manual verification separately. Do not replace upstream signing identity or credentials. Development artifacts are ad-hoc signed on macOS, unsigned on Windows, and not notarized. Do not disable Gatekeeper or platform security globally.

### Transport and capture

- Maintain Opus as default/fallback until PCM is proven; both peers must explicitly negotiate PCM format and supported direction(s). Use authenticated transport. Reject invalid packet sizes, types, versions and unsupported formats; keep buffers bounded. Quantize once from the platform's internal float representation to negotiated S16LE/S24LE and preserve channel order.
- Use a low-latency media path rather than reliable ordered queues; measure losses, jitter, reordering and buffer underruns. An isolated wire codec is not a working stream.
- Windows: capture shared endpoint via WASAPI loopback (FlexASIO using WASAPI Shared can expose DAW playback). Preserve exclusive ASIO limitations; select devices and avoid claiming bit-perfect if source/mixer format conversion occurs. Later evaluate a VST/ASIO direct bridge. For reverse input, a supported virtual audio endpoint or OS-compatible driver is required, not simply desktop playback.
- macOS: use compatible native capture/CoreAudio paths; evaluate BlackHole or an explicitly chosen virtual audio route for real input. Check runtime API availability; fall back gracefully.
- Ask for microphone access only on explicit local action; display active state, mute/stop, and enforce per-session permission. Separate talkback from playback/program mix to avoid feedback and recording contamination.
- Derive audio media time from sample count and calibrated monotonic time; align with video timestamps and account for clock drift. Studio prioritizes bounded audible delay; AV Sync may add buffer to align picture. Prevent independent audio and video clocks drifting during long sessions.

### Verification

On every development commit, run protocol/native and web tests plus build/package checks on the requested platforms. Perform manual desktop tests with distinct lab endpoints and synthetic test patterns. Record exact commit SHA, platform version, network path (direct vs relay), codec/format, source/render device, test duration, and observed results.

1. Start native host, connect viewer, verify keyboard/mouse, picture, and existing Opus. Compare Mac Intel/ARM, Windows x64 and viewer directions; verify permission-denied and disconnected UI.
2. Play a synthetic stereo test signal and measure captured vs decoded samples for all 16/24-bit, 44.1/48-kHz choices. Check left/right and clip handling; preserve exact PCM sample values across network transport. Distinguish wire-exactness from DAC/OS mixer conversion.
3. Playback DAW via WASAPI Shared/FlexASIO; check device selection, sample-rate mismatch, XRUN behavior and sustained listening. Reverse mic must appear in target applications; no auto-on mic or mix leakage.
4. Measure RTT, meaningful one-way audio and interaction latency, audio/video offset and drift over one hour with the same endpoints/network as comparisons; publish measurements not guesses. Test direct LAN, direct Tailscale, and induced loss/jitter/reconnect.
5. Test disconnect/reconnect, switching sample rate/bit depth/device, legacy-peer negotiation, unsupported OS capability handling, and concurrent participants. Confirm voice separately muted/mixed by each participant.

## Release criteria

Only label a feature working when its relevant native, end-to-end, and real-device tests pass. CI artifacts are for controlled testing only. No automatic public release or upstream pull request from this experimental branch. Follow the repository's AGPL-3.0 and third-party notices.


### Studio program output: explicit TRP3 experiment (not a default)

Following real direct/temporary-relay tests, the receiver robust buffer
eliminated most worklet underruns but host transport gaps remained (latest
physical screenshot: 538 transport rejects, 437 retained/flight and 101
cwnd). Synthetic mixed H264/Opus/PCM comparisons show a separately negotiated
larger PCM packet with the same hard flight/cwnd controls delivers substantially
more frames during delay spikes and some encrypted loss scenarios. At a finite
2.6 Mbps bottleneck both versions fail; v3 may worsen reliable-control p95.
Therefore v3 is optional only, with unchanged old TRP2 and default Opus, actual
rendered-loss fallback, no driver/mic changes. The independent enlarged-flight
experiment is deliberately not promoted. Continue physical WAN verification,
capacity-aware prioritization and independent native-client transport research
before promoting any default. See [testing](STUDIO-TESTING.md#optional-long-packet-pcm-development-build-not-a-release).


### Local Windows audio endpoint selection (separate milestone)

With the previous long-packet PCM experiment kept intact, expose process-local
owner-only render-loopback selection for Opus and PCM. Device inventory uses
active WASAPI render names/stable local IDs and marks the Windows console
default. Local native PC audio button, explicit disconnect confirmation,
stale-session epoch revocation and no substitution for an unavailable named
endpoint. Capture/input endpoints are **read-only inventory**, not capture
sources; reverse mic remains separately gated and cannot inject into selected
program output. No OS default/device/driver mutation, no new VST3, no direct
ASIO support. FlexASIO WASAPI Shared is optional DAW routing into that mixer,
and shared capture is not necessarily bit-perfect. Actual input-source
authorization, ASIO-specific integration and separate native viewer transport
are later steps. See [test procedure](STUDIO-TESTING.md#owner-local-windows-pc-audio-output-chooser-development-build).


### Single-gesture PCM recovery and honest HUD state

Following real Windows/Intel Mac long-packet PCM fallback at a reported
656 ms maximum arrival gap and Direct ~108 ms RTT, simplify the existing
viewer flow rather than change capture/network safety. Requested quality vs
actual Opus/PCM and fixed interruption reason are visible. A manual Retry
reserves/resumes a silent output context in the explicit browser gesture,
retires stale lane, refreshes owner capability and consumes an exact-profile,
short-lived one-shot permit after fresh authenticated offer and connected peer.
Sound OFF, denial, stale generation and lost connection cancel; ambiguous
old stop must be confirmed retired before a fresh capture. No automatic PCM
retry or microphone change. HUD only suggests relay checks when actually
observed relay/peer-relay; unknown/direct and idle FPS are not mislabeled.
Independent native client/network/clock correction and physical WAN remain
separate. See [test procedure](STUDIO-TESTING.md#one-click-pcm-startretry-and-measured-connection-hud-development-build).
