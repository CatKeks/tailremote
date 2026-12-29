# Testing TailRemote Studio development artifacts

**Experimental test builds only**, not an official release or a production install. See [roadmap](STUDIO-ROADMAP.md).

## Current baseline build status

- **Windows x64: verified CI artifact available.** The [successful Windows-only baseline run](https://github.com/CatKeks/tailremote/actions/runs/52502161044) on branch `studio-build-windows`, commit `36e6c0dea4f26141d6123775ced3e6a3eadaac55`, passed 22/22 native CTest and 36/36 HTTP contract tests, package verification and upload. [Download its unsigned ZIP artifact](https://github.com/CatKeks/tailremote/actions/runs/52502161044/artifacts/18135274266) (GitHub login may be required). It expires **2027-01-12 at 10:39:18 UTC**. Extract the outer ZIP, then the inner `TailRemote-2.0.0-windows-x64.zip`. This is the upstream Opus baseline, not the Studio PCM/microphone implementation.
- **macOS Intel and ARM: no verified package yet.** The [original baseline run](https://github.com/CatKeks/tailremote/actions/runs/52489393004) did not produce native macOS artifacts. A supported CI build and physical Ventura host test are still required. Intel Macs can be browser viewers without any TailRemote host installation.
- **Studio PCM feature branch** (`studio-pcm-win-mic`): portable/native transport and browser synthetic CI tests passed; native platform builds and physical endpoint testing are outstanding. Do not confuse those test results with the baseline ZIP.

## Find the correct build

Use the exact successful run and artifact link above for the current Windows baseline. For future builds, verify the run's recorded branch, full source commit, successful platform job, and matching artifact name. The [Studio builds workflow](https://github.com/CatKeks/tailremote/actions/workflows/studio-builds.yml) can run on several development branches; the branch alone is not proof of the features or successful packaging.

| Device hosting remote desktop | Artifact |
|---|---|
| Intel Mac (x86_64), macOS Ventura 13.7.x target | `studio-macos-x86_64-adhoc-<commit>` |
| Apple Silicon Mac | `studio-macos-arm64-adhoc-<commit>` |
| Windows 10/11 x64 | `studio-windows-x64-unsigned-<commit>` |

Inspect `SOURCE-COMMIT.txt` and `SHA256SUMS.txt` within the outer downloaded artifact. On macOS run `shasum -a 256 -c SHA256SUMS.txt`. On Windows run `Get-FileHash -Algorithm SHA256 -LiteralPath <path-to-package>` and compare with the manifest. This checks the CI artifact content, not developer identity or notarization.

Do not install an artifact from an unsuccessful job or an unexpected commit. These artifacts expire in 14 days. GitHub Actions may need enabling for the fork; until a run succeeds, there is no verified installer.

## Windows Studio PCM development artifact

The dedicated build branch is [`studio-build-windows-pcm`](https://github.com/CatKeks/tailremote/tree/studio-build-windows-pcm), based on cumulative `studio-pcm-win-mic`. Its Windows CI builds and tests the actual x64 host, runs native profile/buffer tests, HTTP authorization regressions and package integrity checks; the three portable/synthetic browser/native jobs remain separate. Only select a completed, green run with artifact `studio-windows-pcm-x64-unsigned-<commit>`, full matching `SOURCE-COMMIT.txt`, and verified manifest. The filename of the inner portable ZIP may still say `TailRemote-2.0.0-windows-x64.zip` (upstream version), so use the outer artifact's commit and name to distinguish it from the Opus baseline.

These are two mutually exclusive, explicit development modes (not full-duplex production functionality):
- **Program output**: Windows host opt-in `TAILREMOTE_STUDIO_PCM_OUT=1`; compatible authenticated HTTPS browser on Intel Mac/ARM/Windows with exact query `?studioPCM=44100-16`, `44100-24`, `48000-16`, or `48000-24`. Deliberate user gesture and authenticated start required; standard Opus default/fallback. See [output setup](STUDIO-PCM-WINDOWS-OUTPUT.md).
- **Reverse mic**: Windows host opt-in `TAILREMOTE_STUDIO_MIC_IN=1` and exact pre-existing non-default virtual render endpoint ID and name; compatible authenticated HTTPS browser with `?studioMic=48000-16` only. Explicit input selection/start and browser permission; ordinary program Opus continues. See [mic setup](STUDIO-PCM-WINDOWS-MIC.md). If there is no suitable virtual cable already installed, do not install a driver for this test.
- **Limitations**: no simultaneous program PCM and reverse mic, no Mac host package, no native Mac/Windows viewer or synchronized audio/video room. CI verifies native compilation/synthetic data, not physical audio, Cubase, real microphone playback, WAN performance or device compatibility. Keep RustDesk/Parsec available and use headphones.

The test host is unsigned. Use the extracted portable ZIP in an isolated folder, not the installer to replace an existing host. Do not select **Update Host** or install Remote Unlock/virtual hardware on this build. Do not disable system security. Keep the existing baseline available and do not assume two hosts can bind the same port together.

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
