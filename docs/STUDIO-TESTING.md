# Testing TailRemote Studio development artifacts

**Experimental test builds only**, not an official release or a production install. See [roadmap](STUDIO-ROADMAP.md).

## Current baseline build status

- **Windows x64: verified CI artifact available.** The [successful Windows-only baseline run](https://github.com/CatKeks/tailremote/actions/runs/52502161044) on branch `studio-build-windows`, commit `36e6c0dea4f26141d6123775ced3e6a3eadaac55`, passed 22/22 native CTest and 36/36 HTTP contract tests, package verification and upload. [Download its unsigned ZIP artifact](https://github.com/CatKeks/tailremote/actions/runs/52502161044/artifacts/18135274266) (GitHub login may be required). It expires **2027-01-12 at 10:39:18 UTC**. Extract the outer ZIP, then the inner `TailRemote-2.0.0-windows-x64.zip`. This is the upstream Opus baseline, not the Studio PCM/microphone implementation.
- **macOS Intel and ARM: no verified package yet.** The [original baseline run](https://github.com/CatKeks/tailremote/actions/runs/52489393004) did not produce native macOS artifacts. A supported CI build and physical Ventura host test are still required. Intel Macs can be browser viewers without any TailRemote host installation.
- **Windows x64 Studio PCM feature build: verified CI artifact available.** The [successful feature CI run](https://github.com/CatKeks/tailremote/actions/runs/52534748853) built the actual Windows x64 PCM + mic host and passed all four jobs: 24/24 native Windows CTest (two Studio tests have assertions enabled on Release MSVC), 38/38 production raw HTTP contract tests including two new Studio default-deny/endpoint-privacy tests, all three cumulative Linux web/native/synthetic transport jobs, 11/11 ZIP/setup extraction hash matches, and both Studio AudioWorklets present in the real portable package. [Download the unsigned feature artifact](https://github.com/CatKeks/tailremote/actions/runs/52534748853/artifacts/18149939674) (1,278,062 bytes, expires 2027-01-12 13:55:18 UTC, outer SHA-256 `49c64757149220ca658b48272f2de971c486aa13e05c846a2a2e074f3d65acd3`, source commit `7b34b4e854cda3159d8046ebb780a5da036aabdc`). No physical WASAPI capture, virtual cable, Cubase PCM, WAN playout/latency, or native Mac host/viewer has been verified; this is a development build only. Do not confuse it with the original Opus baseline ZIP.

## Find the correct build

Use the exact successful run and artifact link above for the current Windows baseline. For future builds, verify the run's recorded branch, full source commit, successful platform job, and matching artifact name. The [Studio builds workflow](https://github.com/CatKeks/tailremote/actions/workflows/studio-builds.yml) can run on several development branches; the branch alone is not proof of the features or successful packaging.

| Device hosting remote desktop | Artifact |
|---|---|
| Intel Mac (x86_64), macOS Ventura 13.7.x target | `studio-macos-x86_64-adhoc-<commit>` |
| Apple Silicon Mac | `studio-macos-arm64-adhoc-<commit>` |
| Windows 10/11 x64, Opus baseline | `studio-windows-x64-unsigned-<commit>` |
| Windows 10/11 x64, PCM experiment | `studio-windows-pcm-x64-unsigned-<commit>` |

Inspect `SOURCE-COMMIT.txt` and `SHA256SUMS.txt` within the outer downloaded artifact. On macOS run `shasum -a 256 -c SHA256SUMS.txt`. On Windows run `Get-FileHash -Algorithm SHA256 -LiteralPath <path-to-package>` and compare with the manifest. This checks the CI artifact content, not developer identity or notarization.

Do not install an artifact from an unsuccessful job or an unexpected commit. These artifacts expire in 14 days. GitHub Actions may need enabling for the fork; until a run succeeds, there is no verified installer.

## Newer diagnostic development artifact

**Verified Windows diagnostic artifact**: [download](https://github.com/CatKeks/tailremote/actions/runs/52543539930/artifacts/18155175511), [successful run](https://github.com/CatKeks/tailremote/actions/runs/52543539930), exact source `fd21f07a156ea04981bc781083f4d9891afdff0f`, 1,286,499 bytes, expires 2027-01-12 14:43:59 UTC, outer SHA-256 `2f6a7059c0bf79051b9fc76ea218804ca990b8245e6a3cd9d472ed14387d8d71`. All 4 CI jobs green: 84/84 JS, synthetic browser/native duplex and Worklet tests, 24/24 real Windows MSVC CTest, 38/38 raw HTTP contracts, real ZIP/install extraction 11 hashes. The added production bundled Chromium ↔ real Windows host fixture regression verified the user's audio=false initial offer, Sound re-enable as a fresh audio=true exact 48000/24 selection with Opus fallback, actual TX-only ICE/DTLS/DCEP native ready, zero capture and packets before a deliberate gesture, and actual Stream/Advanced Start PCM. Runner had no suitable WASAPI capture device: /studio safely rejected with `capture-init-failed`, so physical PCM capture/playout are **not verified** here. Previous CI browser fixture had local authorization header coverage issue and passed after test-only loopback proxy; production authentication unchanged.

Use the [diagnostic branch test instructions](https://github.com/CatKeks/tailremote/blob/studio-windows-pcm-diagnostics/docs/STUDIO-TESTING.md#studio-pcm-diagnostics-repair-verified-development-artifact). It remains a separate branch, so the prior feature artifact and code remain intact. The genuine user's physical host accepted exact profile negotiation and explicit activation in an earlier build; actual PCM packet flow and playout still need confirmation. Do not equate Opus sound or an active=true start response with confirmed PCM audio.

## Newest verified recovery and upcoming settings build

- [Windows PCM recovery branch](https://github.com/CatKeks/tailremote/tree/studio-windows-pcm-recovery): [verified recovery artifact](https://github.com/CatKeks/tailremote/actions/runs/52547429787/artifacts/18155816801), [green run](https://github.com/CatKeks/tailremote/actions/runs/52547429787), commit `83f1f18e7e682f18a0a22002b17fbfb4d071e31a`, outer ZIP SHA256 `7f4dba622351d492a5b17ff0c3d601800a343fcf178ddfdb8b626868733a76f3`, expiry 2027-01-12 15:06:07 UTC. Physical diagnostic run showed PCM DataChannel delivery (9113 packets), 2505 receiver drops and 294 gaps, active host capture and stable 720p30 video; audio distorted then silent. Older Worklet permanently stalled after a confirmed large forward discontinuity in reproduction. Recovery follows actual rendered underrun, bounded coherent forward packets, rejects stale/replay/malformed, and tests real source/minified AudioWorklet all four rates/depths. New aggregate RX/render/queue counters and explicit mute/Opus isolation; actual Windows host/browser, 91 JS, native/HTTP/package tests passed; the unchanged transport burst test initially failed 7/8 then passed on rerun. Physical audible stability and lossless capture remain unverified. [Setup/current diagnostics](https://github.com/CatKeks/tailremote/blob/studio-windows-pcm-recovery/docs/STUDIO-TESTING.md#pcm-underrun-recovery-and-mute-isolation-verified-development-artifact).
- [Windows Studio audio settings branch](https://github.com/CatKeks/tailremote/tree/studio-windows-pcm-ui), source `4a01da6`, CI pending: native local-only owner checkbox for PCM default off/revocable until process exits; viewer per-display quality selector Standard Opus and all 44.1/48 kHz 16/24-bit formats, explicit Start/Stop/Retry, fresh offer on changes, no implicit capture. Separate mic gate unchanged, no native Mac package yet. Existing Windows standard Opus requests 128 kbps; higher selectable Opus profiles require independent encoder negotiation test (the current wrapper caps at 192 kbps), not a fake 256 option.

## Windows Studio PCM development artifact

The dedicated build branch is [`studio-build-windows-pcm`](https://github.com/CatKeks/tailremote/tree/studio-build-windows-pcm), based on cumulative `studio-pcm-win-mic`. Its Windows CI builds and tests the actual x64 host, runs native profile/buffer tests, HTTP authorization regressions and package integrity checks; the three portable/synthetic browser/native jobs remain separate. The current exact successful run and artifact link are above. Only select a completed, green run with artifact `studio-windows-pcm-x64-unsigned-<commit>`, full matching `SOURCE-COMMIT.txt`, and verified manifest. The filename of the inner portable ZIP may still say `TailRemote-2.0.0-windows-x64.zip` (upstream version), so use the outer artifact's commit and name to distinguish it from the Opus baseline.

These are two mutually exclusive, explicit development modes (not full-duplex production functionality):
- **Program output**: Windows host opt-in `TAILREMOTE_STUDIO_PCM_OUT=1`; compatible authenticated HTTPS browser on Intel Mac/ARM/Windows with exact query `?studioPCM=44100-16`, `44100-24`, `48000-16`, or `48000-24`. Deliberate user gesture and authenticated start required; standard Opus default/fallback. See [output setup](STUDIO-PCM-WINDOWS-OUTPUT.md).
- **Reverse mic**: Windows host opt-in `TAILREMOTE_STUDIO_MIC_IN=1` and exact pre-existing non-default virtual render endpoint ID and name; compatible authenticated HTTPS browser with `?studioMic=48000-16` only. Explicit input selection/start and browser permission; ordinary program Opus continues. See [mic setup](STUDIO-PCM-WINDOWS-MIC.md). If there is no suitable virtual cable already installed, do not install a driver for this test.
- **Limitations**: no simultaneous program PCM and reverse mic, no Mac host package, no native Mac/Windows viewer or synchronized audio/video room. CI verifies native compilation/synthetic data, not physical audio, Cubase, real microphone playback, WAN performance or device compatibility. Keep RustDesk/Parsec available and use headphones.

The test host is unsigned. Use the extracted portable ZIP in an isolated folder, not the installer to replace an existing host. Do not select **Update Host** or install Remote Unlock/virtual hardware on this build. Do not disable system security. Keep the existing baseline available and do not assume two hosts can bind the same port together.

### First controlled test: Windows program PCM output to the Mac browser

This is **not** mic testing. No driver, installer, admin helper or default audio device change is needed.

1. Download the outer feature artifact ZIP, unpack it into a new test directory, and check its `SOURCE-COMMIT.txt` against the exact successful run above. Compare the inner portable ZIP's `Get-FileHash -Algorithm SHA256` output against `SHA256SUMS.txt`. Extract that ZIP into a separate directory; open the nested `TailRemote` folder containing `TailRemote.exe` and `Web`. Keep the old working baseline directory untouched.
2. Keep RustDesk or Parsec connected as the fallback. Close the old TailRemote browser tab, and exit only old TailRemote from its Windows tray icon. Do not stop Tailscale, disconnect the network, approve Remote Unlock, run the setup EXE, or accept an upstream Update Host prompt.
3. Open an ordinary non-admin PowerShell window in the new portable folder. Confirm `Test-Path .\TailRemote.exe` is true, then:

```powershell
Remove-Item Env:TAILREMOTE_STUDIO_MIC_IN,Env:TAILREMOTE_STUDIO_MIC_RENDER_ID,Env:TAILREMOTE_STUDIO_MIC_RENDER_NAME -ErrorAction SilentlyContinue
$env:TAILREMOTE_STUDIO_PCM_OUT = '1'
Start-Process -FilePath '.\TailRemote.exe' -WorkingDirectory (Get-Location).Path
```

This opt-in belongs to the new process only. An already running host will not inherit it. In this experiment the output source is the default Windows WASAPI shared render endpoint; preserve the existing working FlexASIO Shared setup.

4. In Chrome on the Mac, open the exact authenticated HTTPS TailRemote address shown on Windows with `?studioPCM=48000-24` appended (use `&studioPCM=48000-24` if the URL already has a query). If unsupported, try `?studioPCM=48000-16` in a fresh session. Other supported output profiles are `44100-16` and `44100-24`. Never add a mic query.
5. Turn on the existing **Sound** control if muted, wait for the remote desktop picture, and deliberately click the remote desktop. Play ordinary Windows audio first, then Cubase. An SDP offer or merely opening the page does not authorize PCM capture. Opus stays default/fallback.
6. Verify activation rather than assuming high-quality sound means PCM: the same private HTTPS host's `/api/status` has `studioPCMVersion: 2` when the host opt-in is active. The viewer has no dedicated PCM-active badge in this build. In Chrome DevTools Network (open before refresh), filter `studio` and look for the authenticated `POST /api/sessions/.../studio` with request `{"start":true}`, HTTP 200 response `{"active":true}`. Chrome `chrome://webrtc-internals` opened before connecting can additionally show `studio-pcm-v2` DataChannel with increasing received messages during playback. These show negotiation/host start and delivery, not proof of bit-perfect hardware output or audible latency. Do not publish complete diagnostics or private address/session IDs. Record actual sound, stutter, sync and direct/relay separately. A failure/start timeout may revert to Opus; reconnect to retest.
7. For rollback, close the viewer tab and exit only the new TailRemote from Windows tray. In that PowerShell window run `Remove-Item Env:TAILREMOTE_STUDIO_PCM_OUT -ErrorAction SilentlyContinue`. Start the existing baseline from its original directory and use the normal HTTPS viewer URL without Studio parameters.

Reverse mic is a separate later controlled test; the output profile must not be used simultaneously. The exact existing virtual cable, selected capture endpoint and browser permission are required; see the mic-specific guide.

## Controlled baseline test

Use a test account or disposable lab device, and keep any existing TailRemote production copy and settings backed up. This early build retains upstream app identifiers/settings paths; do not assume it can run side-by-side. Quit the existing host before starting the test build. Do not accept official upstream updates from the experimental build, and do not install any drivers or privileged helpers just to test baseline networking.

- macOS: open the downloaded DMG/ZIP and run the test app from a separate test folder. It is ad-hoc signed but not notarized. If macOS refuses to run it, record the exact message and stop; do not disable system-wide Gatekeeper, SIP or other protections. In a controlled test, grant Screen Recording and Accessibility only to the verified test app; quit and revoke the permissions afterwards if not needed.
- Windows: prefer extracting the portable ZIP into a test directory and running `TailRemote.exe`. The installer is unsigned and available for later isolated testing. If SmartScreen or other security policy blocks it, record the message; do not disable security protections. Do not use the installer to replace an existing installation.
- Connect the two endpoints on your own authenticated LAN/Tailscale network. Turn on the host, open the local interface's displayed address in the viewer browser, and authenticate using the app's actual access controls. Do not expose the host port on the public internet. Start with ordinary desktop picture, keyboard/mouse and existing Opus audio. Only connect devices that you own or are authorized to administer.
- Record platform/OS, commit, viewer browser, connection path, RTT, display/audio device, observed results and exact failures. Test Mac Intel, Mac ARM and Windows x64 as both host and viewer; test each direction of each cross-platform pair. The initial milestone is **existing audio only**; do not expect PCM, mic, synchronized studio mode or rooms until the corresponding stage has end-to-end proof.

## First real Windows-to-Mac test

1. Keep your existing Parsec/RustDesk connection available until the new connection is confirmed. Start the extracted portable host on the Windows desktop.
2. For internet access, join both devices to the same authenticated Tailscale network, enable MagicDNS and HTTPS certificates in the Tailscale DNS admin console, select Tailscale mode, then open the exact HTTPS address displayed by TailRemote (typically port 7443) in Chrome on the Mac. For the same private LAN, LAN/VPN mode is an alternative. No public port forwarding is required.
3. Verify keyboard/mouse and ordinary Windows audio first. Then open Cubase using the existing FlexASIO shared-output configuration and compare audio/visual responsiveness. If only Cubase is silent, check that FlexASIO is using an output endpoint passed through WASAPI shared mode and captured by loopback; don't change unrelated codecs or install drivers prematurely.
4. Record direct P2P versus DERP relay and network RTT separately from audible delay, glitches and end-to-end audiovisual timing. Compare on the same path/conditions with Parsec and RustDesk.
5. Later microphone acceptance requires the local Mac mic to be usable as a Windows input (for instance dictation in ChatGPT on the host), not just packet receipt. Later room acceptance requires two invited viewers hearing the same host mix and each other, without talkback leaking into the DAW master.

## Build+test from source

CI uses the repository's current scripts with a modern SDK and sets the macOS deployment target to 13.0. It runs native tests on separate arm64 and x86_64 runners (macOS 15, not Ventura), validates Mach-O architecture and deployment target, and creates non-notarized test packages. Windows x64 uses the upstream native build, CTest, HTTP contract tests, and Windows packaging; no signing secrets are used. Web tests run on a Linux runner.

Local commands are documented in [DEVELOPMENT.md](DEVELOPMENT.md). For the Intel Mac, running a CI-built binary is distinct from building locally: source builds require Swift 5.10+ and the SDK needed by upstream. Do not update your OS/toolchain just for the first test.

Report results by exact source commit and platform. CI passing never substitutes for an actual remote-desktop session on a physical Ventura device or reliable audio measurements.
