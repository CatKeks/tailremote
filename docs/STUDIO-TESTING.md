# Testing TailRemote Studio development artifacts

**Experimental test builds only**, not an official release or a production install. See [roadmap](STUDIO-ROADMAP.md).

## Current baseline build blocker

The initial [baseline run](https://github.com/CatKeks/tailremote/actions/runs/52489393004) passed Linux web tests but did not produce native artifacts. Both macOS jobs cancelled before setup; Windows timed out before host compilation, at upstream Mbed TLS archive extraction. The build-only correction replaces platform-dependent tar.exe with CMake's bzip2 extraction of the same SHA-256-verified archive and adds a bounded 120-second diagnostic timeout. A small local CMake 3.30.5 archive fixture including paths with spaces passed. The [fixed-extraction Windows baseline run](https://github.com/CatKeks/tailremote/actions/runs/52501219846) compiled the x64 host and all test executables, but CTest passed only 21/22: `test_peer_discovery` failed `wake selects the newly discovered relay`. The follow-up HTTP tests and artifact packaging were skipped. Only the first wake assertion failed; later sweep and warm-cache checks succeeded. The fixture used an IPv4-only TLS listener with `localhost` (possible IPv6 resolution delay), and the test did not report the response status, body or WinHTTP error. This dedicated retry removes the address-family mismatch by using literal IPv4 and a matching certificate IP SAN, adds diagnostic response details, and strengthens the warm-cache relay assertion. No timeout or production code was changed; the cause remains unproven pending the retry. Local Python TLS verification of the revised certificate/fixture passed. The Intel-only retry was also cancelled before setup. If manual workflow dispatch is available, choose one platform in the workflow instead of starting unnecessary jobs.

## Find the correct build

For the Windows-only fixed-extraction retry, the dedicated branch is `studio-build-windows` (same ordinary baseline host, not the experimental PCM branches). After a successful [Studio development builds workflow](https://github.com/CatKeks/tailremote/actions/workflows/studio-builds.yml?query=branch%3Astudio), open its run page, confirm the branch is `studio` or the dedicated Windows baseline retry `studio-build-windows`, and download the matching artifact:

| Device hosting remote desktop | Artifact |
|---|---|
| Intel Mac (x86_64), macOS Ventura 13.7.x target | `studio-macos-x86_64-adhoc-<commit>` |
| Apple Silicon Mac | `studio-macos-arm64-adhoc-<commit>` |
| Windows 10/11 x64 | `studio-windows-x64-unsigned-<commit>` |

Inspect `SOURCE-COMMIT.txt` and `SHA256SUMS.txt` within the outer downloaded artifact. On macOS run `shasum -a 256 -c SHA256SUMS.txt`. On Windows run `Get-FileHash -Algorithm SHA256 -LiteralPath <path-to-package>` and compare with the manifest. This checks the CI artifact content, not developer identity or notarization.

Do not install an artifact from an unsuccessful job or an unexpected commit. These artifacts expire in 14 days. GitHub Actions may need enabling for the fork; until a run succeeds, there is no verified installer.

## Controlled baseline test

Use a test account or disposable lab device, and keep any existing TailRemote production copy and settings backed up. This early build retains upstream app identifiers/settings paths; do not assume it can run side-by-side. Quit the existing host before starting the test build. Do not accept official upstream updates from the experimental build, and do not install any drivers or privileged helpers just to test baseline networking.

- macOS: open the downloaded DMG/ZIP and run the test app from a separate test folder. It is ad-hoc signed but not notarized. If macOS refuses to run it, record the exact message and stop; do not disable system-wide Gatekeeper, SIP or other protections. In a controlled test, grant Screen Recording and Accessibility only to the verified test app; quit and revoke the permissions afterwards if not needed.
- Windows: prefer extracting the portable ZIP into a test directory and running `TailRemote.exe`. The installer is unsigned and available for later isolated testing. If SmartScreen or other security policy blocks it, record the message; do not disable security protections. Do not use the installer to replace an existing installation.
- Connect the two endpoints on your own authenticated LAN/Tailscale network. Turn on the host, open the local interface's displayed address in the viewer browser, and authenticate using the app's actual access controls. Do not expose the host port on the public internet. Start with ordinary desktop picture, keyboard/mouse and existing Opus audio. Only connect devices that you own or are authorized to administer.
- Record platform/OS, commit, viewer browser, connection path, RTT, display/audio device, observed results and exact failures. Test Mac Intel, Mac ARM and Windows x64 as both host and viewer; test each direction of each cross-platform pair. The initial milestone is **existing audio only**; do not expect PCM, mic, synchronized studio mode or rooms until the corresponding stage has end-to-end proof.

## Build+test from source

CI uses the repository's current scripts with a modern SDK and sets the macOS deployment target to 13.0. It runs native tests on separate arm64 and x86_64 runners (macOS 15, not Ventura), validates Mach-O architecture and deployment target, and creates non-notarized test packages. Windows x64 uses the upstream native build, CTest, HTTP contract tests, and Windows packaging; no signing secrets are used. Web tests run on a Linux runner.

Local commands are documented in [DEVELOPMENT.md](DEVELOPMENT.md). For the Intel Mac, running a CI-built binary is distinct from building locally: source builds require Swift 5.10+ and the SDK needed by upstream. Do not update your OS/toolchain just for the first test.

Report results by exact source commit and platform. CI passing never substitutes for an actual remote-desktop session on a physical Ventura device or reliable audio measurements.
