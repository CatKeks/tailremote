# Testing TailRemote Studio development artifacts

**Experimental test builds only**, not an official release or a production install. See [roadmap](STUDIO-ROADMAP.md).


## Latest Windows idle-silence development package (2026-12-29)

**[Download verified Windows x64 artifact 18180501440](https://github.com/CatKeks/tailremote/actions/runs/52604051312/artifacts/18180501440)** · [All four CI jobs green](https://github.com/CatKeks/tailremote/actions/runs/52604051312) · source `2041a734dd85c0d1045edd06c6316e236fdc57b9` on `studio-pcm-idle-silence`. Outer ZIP 1,342,462 bytes; SHA-256 `39b4049c2409bee22d7b6376a0eeaddd74dcca49004a26e56d8ba0b3b7388d34`; expires 2027-01-12 20:19:33 UTC. Development portable, unsigned, not an upstream release. 27 Windows CTests including exact idle/signal packetization, 40 HTTP security contracts, owner UIA, 11 extraction SHA matches, actual bundled Windows/Chrome one-gesture v2/v3 and hard mute; 128 JS tests plus actual source/minified Worklets/HUD; native idle fixture all 8 profiles, sanitizers; 8/8 transport CTests, five duplex/nine WAN/sixteen concurrent-media scenarios. No physical Windows render/capture endpoint in CI; actual unavailable capture rejected, zero fake idle frames. Full CI passed including the unchanged Linux pacing gate that failed the previous build. This is not a WAN latency/bit-perfect/physical idle-resume claim.

**What changed:** when an authorized, healthy WASAPI render loopback has no buffers (normal idle Windows endpoint), after a device-period-aware ≥100ms grace send digital-zero PCM via the existing packetizer at the actual negotiated sample cadence. This is explicit generated silence, not a captured signal or dropped packet concealment. Both native and synthetic frames are counted separately. No automatic retry, protocol change or new microphone/device permissions. New actual Opus signal significantly after PCM's last device buffer causes suspension of synthesized silence and bounded mismatch failure rather than quietly replacing missing program audio. Native interface errors/discontinuities, path/capture loss and owner revoke still return Opus. A post-first flagged WASAPI discontinuity can still deliberately fail, even after idle; ambiguous initial grace is not retroactively filled, so short transition buffer gaps remain possible. No mandatory Windows driver/default-device change.

**One short physical test when convenient:** keep RustDesk and previous portable; quit old TailRemote tray host; unzip outer then inner `TailRemote-2.0.0-windows-x64.zip` in a new directory and run new portable. Select the previously working Windows PC audio render output (System Default or named Line; no changing Windows default settings), owner Allow Studio PCM, Chrome Stream 44.1 kHz/16-bit long v3 PCM, Robust, Sound on, explicit Start PCM once. Leave the program output idle ~10s, play the same known audio ~10s, stop for ~10s and play again. Healthy idle: Actual still PCM active, viewer RX increases but zero signal; Advanced Studio Host shows idle-generated frames increasing while native source buffers may stop. During audible sound actual native source buffer/frame and signal counters increase, no new Start/Retry needed. If fallback occurs, the source state, fixed failure reason, native/idle counts and RX separate no-device/clock/discontinuity, mismatch or transport starvation. Stop or use ordinary Opus if needed. No repeated screenshots or driver changes necessary. Physical idle→signal→idle→signal on Viktor's selected Steinberg endpoint remains to verify.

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

## Studio SCTP reorder-resilient program output (development branch; artifact pending CI)

The previous Adaptive Robust physical test (44.1/16) eliminated receiver late/far drops and after-start underruns but still crackled: 594 media gaps, 547 pre-send transport rejects / 13836 queued (3.95%), correct signal and Opus isolation. Queue111/target40 showed substantial queued media, so raising the receiver buffer cannot repair missing source packets and can worsen latency. Native SCTP benchmark with actual Chrome/DTLS/SCTP and synthetic full-rate 10 ms capture batches isolated the bottleneck: fixed RTT141 and variable in-order delivery had no pre-send loss, while 25–70ms per-datagram reorder with zero injected loss caused repeated fast loss/cwnd cuts and ~68% sender rejection. This was an intentionally severe synthetic condition, not the user's measured network.

[Benchmark evidence](STUDIO-PCM-WAN-BENCHMARK.md) confirms the test-only HTNA + one recovery reduction + bounded RTT-based reordering-age candidate delivered 2940/2940 in the severe zero-injected-loss case (baseline 941/2940), exact samples and all reliable control probes. True synthetic loss/bottleneck still causes actual drops, retains 64 outstanding Studio TSN limit, congestion reductions, 2-chunk reserve, no PCM retransmission, correct reliable input delivery. Candidate changes integrated on separate `studio-windows-pcm-sctp-recovery` branch, preserving existing negotiated v2 fixed 120-frame 44.1/48 kHz,16/24-bit, local owner default-deny PCM permission, explicit Start/Stop, hard mute, Opus fallback/default and reverse mic isolation. No native driver, no packetization version change, no hidden resampler or loss concealment. 
- Studio PR fast-loss evidence follows newly acknowledged TSNs (duplicate gap report isn't new evidence), genuine reneging and cumulative ACK advancement in recovery. Abandon only after three indications and bounded actual ACK RTT age (SRTT+variation/recent max, 20–200ms cap), or unchanged T3. A delayed packet is not retried. One congestion reduction per recovery point, no growth inside that Studio recovery, actual genuine losses still reduce/abandon/forward. Reliable chunk processing and default Opus associations retain existing behavior. Existing out-of-recovery congestion growth and T3 logic otherwise unchanged; broader protocol/fairness research remains separate.
- Stream → Advanced **Studio Host** includes classified transport drops (cwnd, flight/window, peer window, reliable/control pending, DTLS send, other); the total remains separately displayed. These are monotonic modular, independently sampled scalar counters; sums at adjacent snapshots may differ briefly. No private addresses/endpoint identities/SDP/audio exposed.
- Use the ordinary portable isolated-folder rollback procedure. For a controlled physical comparison first select the same **44.1 kHz/16-bit, Robust** profile as before, explicitly Start PCM, play ordinary Windows audio then Cubase and compare sound. Use the same connection/video conditions, note current host transport reasons, receiver gaps/late/far/after-start buffering/queue. If clean, try Balanced (less queued delay), then Low. If physical glitches continue, use Stop PCM for ordinary Opus and capture the diagnostics before changing settings. This is a development build, not a proven physical fix or bit-perfect DAC/native Mac/A-V sync claim.

## Studio selectable receiver buffer (verified Windows development artifact)

**[Download the verified Windows x64 portable artifact](https://github.com/CatKeks/tailremote/actions/runs/52555114036/artifacts/18158787402)**, [all four CI jobs green](https://github.com/CatKeks/tailremote/actions/runs/52555114036), source `4318b1b8f6fcae572abad3e44cd5ce21c3ae8c1f`, outer ZIP 1,303,392 bytes and SHA-256 `c8126679064a7bb31018a0659f4b155d54f2c045e513459dd0ff30fada1fc22e`, expires 2027-01-12 15:46:34 UTC. 97/97 JS tests, 24/24 real Windows MSVC, 39/39 HTTP authorization contracts, native panel UIA, 11/11 ZIP/setup extraction hashes, real packaged Chrome/native host: Robust and Low actual Worklet settings, new authorized offer on mode change, no capture before separate Start, explicit mute/revoke. Actual source and minified Worklet rendered exact 960+1440 nonzero frames in adaptive refill all four profiles. No physical WASAPI endpoint available in CI.

A physical 44.1 kHz/16-bit run of the prior UI artifact confirmed audible PCM and correct isolation (Opus track disabled; PCM gain active), but reported crackling/stuttering. The screenshot showed 6284 valid signal packets received, 102 out-of-window drops, 51 gaps, 15 underruns, 2 reanchors and 98 skipped packets, queue high-water 32/32, 47 host transport admission drops of 6331 queued. Connection RTT was 138 ms with no video drops. The old 8-packet target (20–22 ms) and 32-slot receive window were not adequate for those arrival patterns. The previous total buffering frame counter also included pre-start AudioContext silence; it cannot be interpreted as only audible glitches. No audio sample content, addresses or device identifiers were recorded.

The separate `studio-windows-pcm-buffering` branch adds **Stream → PCM buffer**, independent of the audio quality selector:

| Mode | Initial target (48 / 44.1 kHz) | Adaptive ceiling (48 / 44.1 kHz) | Fixed receive window |
|---|---|---|---|
| Low | 20 / 22 ms (8 packets) | 60 / 65 ms | 64 slots |
| Balanced (default) | 60 / 65 ms (24) | 100 / 109 ms | 128 |
| Robust | 100 / 109 ms (40) | 140 / 152 ms | 128 |

Targets are **prebuffering**, not end-to-end delay or a measured RTT; choosing more buffering trades extra audio latency for stability. After a genuine rendered starvation of at least two packets' time (~5 ms), the mode grows its target by four packets, once per underrun episode, only while rebuffering and never above the ceiling. No hidden adaptive resampler or clock/sample-rate correction is introduced. Enlarged slots permit bounded reorder/burst absorption without arbitrary memory growth. A persistently faster source clock can still accumulate delay even with larger window; slower clock still requires occasional additional buffering. No claim of bit-perfect DAC, physical WAN stabilization or A/V sync. Actual host admission/transport drops and gaps remain reported; missing samples are not fabricated. Changing PCM buffer during a PCM preference reconnects; press **Start PCM** deliberately again. The setting does not reconnect or affect ordinary Opus. Native host local, default-off PCM permission and hard mute behavior remain unchanged.

**Deterministic synthetic workload on actual browser playout class:** 30 seconds 44.1/16, source capture in 10 ms batches, 20 ms baseline arrival delay + seeded 0–40 ms delivery variation and occasional extra 25 ms delay (NOT measured WAN/RTT and NOT SCTP network emulation). Fixed old mode: 62 late/gaps, 2 underruns, 28 ms post-start buffer silence. New Low: 49 late/gaps, 2 underruns (adaptive target rose to 16). Balanced and Robust: zero late/far/gaps/underruns; startup buffer+simulated propagation 104/165 ms respectively, zero post-start buffering. At artificial 1% packet loss, Balanced still reports 123 gaps, zero late/far; enlarging the target cannot recover missing packets. 48/24 robust simulated workload also zero late/far/gaps. Separate 240s, ±500 ppm source-clock tests: fast source old capacity overflow produced 3111 far drops (3112 total), robust no drops over test but queue grew beyond target (81 queued/85 high); slow-clock underruns fell from 16 to 3 with Low adaptation, actual elapsed silence not erased. These are repeatable virtual rendered-clock tests only, not physical results.

**Diagnostics:** Stream → Advanced now reports selected mode, actual target, floor/ceiling, queue high/capacity, increases, arrival maximum gap and burst (render-clock timing, not network RTT), plus pre-start and post-start silence separately. Compare the rows during the same controlled local audio and Cubase tests. Start with **Balanced**; use **Robust** if clicking/glitches persist, revert to **Low** if extra latency matters. Keep old portable and RustDesk/Parsec fallback. Stop PCM to return Opus. No installation/driver or upstream update required.

## Studio PCM audio settings (verified Windows development artifact)

[Verified Windows artifact](https://github.com/CatKeks/tailremote/actions/runs/52549260504/artifacts/18155853064), [build run](https://github.com/CatKeks/tailremote/actions/runs/52549260504), source `4a01da6e51f49d3a3f9cd546f8bce55345800a2f`, 1,298,945 bytes, outer ZIP SHA-256 `fabfcfb6b38495330f93463a2433560d34ea05ad4dfddaae68cf6aaaa3b436b7`, expires 2027-01-12 15:15:43 UTC. The actual Windows job succeeded (24/24 MSVC CTest, 39/39 host HTTP contracts, real native panel UIA default off/on/off, exact 11-file ZIP/setup integrity, real package viewer and native host selector/revocation/mute regressions). The 92 JS unit tests passed; the Linux generic smoke had a stale assertion banning any `select` in Stream, misclassifying the intentionally added audio quality control as a video codec picker. Fix the test to continue forbidding every other picker and verify the exact five valid audio choices; production bytecode/source is unchanged. No physical WASAPI device was available in CI.

**Latest equivalent Windows artifact:** [download](https://github.com/CatKeks/tailremote/actions/runs/52550368312/artifacts/18157073094), [run](https://github.com/CatKeks/tailremote/actions/runs/52550368312), source `100885836d2a95ccc2761cdd1524fb84785623f9` (only the smoke regression and docs differ; identical production source), outer ZIP 1,299,324 bytes, SHA-256 `fedbff3ba040603f51b20f9ea607d1a4a78563d2b4cfa360a7dcaec31d13f844`, expires 2027-01-12 15:21:16 UTC. Windows job, corrected web smoke/92 JS/worklet and native capture-core passed. Independent unchanged legacy transport `test_session` timing check `peak_burst <= 30` failed in this run and retry (7/8); real synthetic native/browser Studio duplex still passed all five sessions. The same test had passed in the first UI build and the recovery rerun, so this is a known intermittent timing regression worth investigating separately, not an all-green workflow. No timeout or threshold changes were made. If testing the first UI artifact already, do not re-download solely for this test-only change.

The cumulative `studio-windows-pcm-ui` branch adds **audio controls without environment variables or query strings** to the verified recovery build:

1. Quit only the previous TailRemote from its tray while keeping RustDesk/Parsec available. Extract the verified new portable package into a separate directory and double-click TailRemote.exe normally. Do not select Update Host or install drivers.
2. On the Windows host, the native panel's **Allow Studio PCM audio (until host exits)** checkbox defaults off. Explicitly enable it to authorize remote viewers to request program output PCM. This does not enable microphone capture. Unchecking revokes selected/active lanes; rechecking requires a fresh offer. Permission is process-local rather than saved permanently.
3. On the Mac Chrome viewer, open the authenticated normal HTTPS address. Open **Stream → Audio quality**. Standard Opus is the default (existing 128 kbps stereo encoder setting on Windows). Select PCM 44.1 kHz or 48 kHz at 16 or 24 bit; 48/16 is the preferred initial network test. Selection is a preference, not permission to start capture.
4. If Sound is off, enable it. After the new offer connects, explicitly press **Start PCM** in the Stream panel. Ordinary keyboard/mouse actions no longer start PCM; the UI distinguishes chosen profile, negotiated profile and active output. **Stop PCM** returns to Opus; Sound OFF mutes both. **Retry PCM** explicitly reconnects to renegotiate; changing quality also reconnects safely.
5. Open **Stream → Advanced** for the three diagnostic rows. Compare ordinary and Cubase output separately. A verified artifact, physical capture and audible stability are separate milestones.

The new UI does not yet expose Opus 192/256 kbps selectors: shared encoder currently clamps at 192 kbps and the actual Windows loopback path requests 128 kbps. Native macOS viewer/host packages, reverse mic UI, and synchronized collaborative rooms remain separate milestones.

## PCM underrun recovery and mute isolation (verified development artifact)

The real diagnostic session showed valid packet flow but substantial receiver drops/gaps while Windows capture was running; physical PCM playout remained unstable. The older Worklet could stay silent indefinitely after a gap of at least its 32-packet window: continuing valid packets were rejected outside the retained media anchor. The separate `studio-windows-pcm-recovery` patch allows bounded, confirmed forward recovery only after actual rendered underrun/rebuffering, never from one stale/malformed packet and never by resetting authorization. The current jitter target stays eight packets (~20 ms at 48 kHz), pending measurement rather than an unbounded latency increase.

Stream → Advanced in this build adds **Studio Playout** with drop categories, reanchors/skipped packets, queue/target, actual consumed packet frames versus buffering silence, and coarse aggregate received/rendered amplitude. No waveform/sample/device identity is exported. Silent PCM still counts as real consumed packet frames. The watchdog may revoke and return to Opus only on a continuing confirmed no-media-progress/buffering stall after consent while the context is running, or existing packet/host error conditions; paused context is not measured as a stall. Sound OFF hard-mutes the browser video and its Opus tracks, closes/revokes PCM; fallback only enables Opus when explicitly wanted.

**Verified recovery artifact:** [download](https://github.com/CatKeks/tailremote/actions/runs/52547429787/artifacts/18155816801), [successful run](https://github.com/CatKeks/tailremote/actions/runs/52547429787), exact source `83f1f18e7e682f18a0a22002b17fbfb4d071e31a`, outer ZIP 1,292,487 bytes, expires 2027-01-12 15:06:07 UTC, SHA-256 `7f4dba622351d492a5b17ff0c3d601800a343fcf178ddfdb8b626868733a76f3`. Windows native/HTTP/package and actual bundled Chrome Windows-host signaling succeeded. 91 JS tests passed; the actual source and production-minified AudioWorklet regained exactly 480 nonzero frames after a 36-packet forward discontinuity for all four profiles. The independent unchanged legacy transport burst test initially failed 7/8 then passed on rerun without source or threshold changes. Use the same portable procedure with this artifact. Do not assume the previous user's exact failure is definitively fixed; compare actual captured diagnostics and sound, keeping RustDesk/Parsec as fallback. Prefer 48 kHz/16-bit as the initial uncompressed test at this network; both supported rates/bit depths remain available. Configurable audio profile selector and local host opt-in, plus selectable Opus bitrate where safely verified, are later separate UI work.

## Studio PCM diagnostics repair (verified development artifact)

**Verified Windows diagnostic artifact**: [download](https://github.com/CatKeks/tailremote/actions/runs/52543539930/artifacts/18155175511), [successful run](https://github.com/CatKeks/tailremote/actions/runs/52543539930), exact source `fd21f07a156ea04981bc781083f4d9891afdff0f`, 1,286,499 bytes, expires 2027-01-12 14:43:59 UTC, outer SHA-256 `2f6a7059c0bf79051b9fc76ea218804ca990b8245e6a3cd9d472ed14387d8d71`. All 4 CI jobs green: 84/84 JS, synthetic browser/native duplex and Worklet tests, 24/24 real Windows MSVC CTest, 38/38 raw HTTP contracts, real ZIP/install extraction 11 hashes. The added production bundled Chromium ↔ real Windows host fixture regression verified the user's audio=false initial offer, Sound re-enable as a fresh audio=true exact 48000/24 selection with Opus fallback, actual TX-only ICE/DTLS/DCEP native ready, zero capture and packets before a deliberate gesture, and actual Stream/Advanced Start PCM. Runner had no suitable WASAPI capture device: /studio safely rejected with `capture-init-failed`, so physical PCM capture/playout are **not verified** here. Previous CI browser fixture had local authorization header coverage issue and passed after test-only loopback proxy; production authentication unchanged.

The prior hardware session exposed a reproducible UX trap: when the viewer preference was `audio:false`, the first offer understandably had neither audio nor Studio selection. Enabling Sound afterwards used legacy audio-only renegotiation, so sound could be Opus even with `?studioPCM=48000-24` in the URL. The separate `studio-windows-pcm-diagnostics` development branch handles explicit Sound re-enable for a compatible PCM request by creating a fresh offer; it does not automatically start capture. The old confirmed PCM artifact remains unchanged.

For this repair build, Stream → Advanced shows two new rows:
- **Studio PCM**: validated requested/selected format, browser stage and fixed non-sensitive reason, DataChannel state, exact count/bytes of valid received and forwarded wire packets, and available playout queue counters. `PCM active` means the authorized host start and Worklet prebuffer acknowledgement succeeded; a DataChannel alone does not mean PCM. `Opus fallback` is intentional on failure.
- **Studio Host**: authenticated per-session selected format, native readiness/capture state, queued/handed-to-DTLS and drop counts. Handed-to-DTLS is not a delivery guarantee. No endpoint names or raw error text are included.
- If Sound is off, enable it explicitly. In the new connected session, click the picture or **Start PCM** in Advanced (explicit gesture) and watch the two rows. If autoplay had blocked audio but PCM was negotiated, explicitly enabling Sound may also start the already selected lane. Re-enabling after deliberate mute needs a fresh authenticated offer.
- A screenshot of just these two rows is sufficient for diagnosis; never share private address/SDP/passcode or full Chrome diagnostic dumps. Test macOS Chrome and ordinary Windows sound first, then Cubase. Physical runtime still needs validation.

## Windows Studio PCM development artifact

The dedicated build branch is [`studio-build-windows-pcm`](https://github.com/CatKeks/tailremote/tree/studio-build-windows-pcm), based on cumulative `studio-pcm-win-mic`. Its Windows CI builds and tests the actual x64 host, runs native profile/buffer tests, HTTP authorization regressions and package integrity checks; the three portable/synthetic browser/native jobs remain separate. The current exact successful run and artifact link are above. Only select a completed, green run with artifact `studio-windows-pcm-x64-unsigned-<commit>`, full matching `SOURCE-COMMIT.txt`, and verified manifest. The filename of the inner portable ZIP may still say `TailRemote-2.0.0-windows-x64.zip` (upstream version), so use the outer artifact's commit and name to distinguish it from the Opus baseline.

These are two mutually exclusive, explicit development modes (not full-duplex production functionality):
- **Program output**: Windows host opt-in `TAILREMOTE_STUDIO_PCM_OUT=1`; compatible authenticated HTTPS browser on Intel Mac/ARM/Windows with exact query `?studioPCM=44100-16`, `44100-24`, `48000-16`, or `48000-24`. Deliberate user gesture and authenticated start required; standard Opus default/fallback. See [output setup](STUDIO-PCM-WINDOWS-OUTPUT.md).
- **Reverse mic**: Windows host opt-in `TAILREMOTE_STUDIO_MIC_IN=1` and exact pre-existing non-default virtual render endpoint ID and name; compatible authenticated HTTPS browser with `?studioMic=48000-16` only. Explicit input selection/start and browser permission; ordinary program Opus continues. See [mic setup](STUDIO-PCM-WINDOWS-MIC.md). If there is no suitable virtual cable already installed, do not install a driver for this test.
- **Limitations**: no simultaneous program PCM and reverse mic, no Mac host package, no native Mac/Windows viewer or synchronized audio/video room. CI verifies native compilation/synthetic data, not physical audio, Cubase, real microphone playback, WAN performance or device compatibility. Keep RustDesk/Parsec available and use headphones.

The test host is unsigned. Use the extracted portable ZIP in an isolated folder, not the installer to replace an existing host. Do not select **Update Host** or install Remote Unlock/virtual hardware on this build. Do not disable system security. Keep the existing baseline available and do not assume two hosts can bind the same port together.

### First controlled test: Windows program PCM output to the Mac browser

This is **not** mic testing. No driver, installer, admin helper or default audio device change is needed.

1. Download the newest outer diagnostic artifact ZIP above (or intentionally use the older feature artifact for comparison), unpack it into a new test directory, and check its `SOURCE-COMMIT.txt` against the exact successful run above. Compare the inner portable ZIP's `Get-FileHash -Algorithm SHA256` output against `SHA256SUMS.txt`. Extract that ZIP into a separate directory; open the nested `TailRemote` folder containing `TailRemote.exe` and `Web`. Keep the old working baseline directory untouched.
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
6. Verify activation rather than assuming high-quality sound means PCM: the same private HTTPS host's `/api/status` has `studioPCMVersion: 2` when the host opt-in is active. The older PCM feature build has no dedicated PCM-active badge; the newer diagnostic build shows Studio PCM and Studio Host under Stream → Advanced, described above. Prefer those diagnostics instead of DevTools. In Chrome DevTools Network (open before refresh), filter `studio` and look for the authenticated `POST /api/sessions/.../studio` with request `{"start":true}`, HTTP 200 response `{"active":true}`. Chrome `chrome://webrtc-internals` opened before connecting can additionally show `studio-pcm-v2` DataChannel with increasing received messages during playback. These show negotiation/host start and delivery, not proof of bit-perfect hardware output or audible latency. Do not publish complete diagnostics or private address/session IDs. Record actual sound, stutter, sync and direct/relay separately. A failure/start timeout may revert to Opus; reconnect to retest.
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


## Optional long-packet PCM (development build, not a release)

This is an opt-in comparison build for the Windows x64 host and existing
browser viewer. **Standard Opus stays the default.** The original TRP2 (120
frames) quality choices remain available. No change to reverse microphone
support, drivers, upstream TailRemote release, or operating-system security.

### What changes

- The Stream → Audio quality menu adds four **long packets** options, selected
  explicitly: 44.1/48 kHz × 16/24-bit. 16-bit packets carry 240 stereo frames
  (5.44 ms at 44.1 kHz, 5 ms at 48 kHz); 24-bit packets carry 160 (3.63/3.33 ms).
  Each TRP3 payload is 984 bytes. The sample format/rate/depth is unchanged.
- Windows gate **Allow Studio PCM audio** must be enabled locally. The host
  advertises a separate long-packet capability; both sides must agree on v3,
  exact rate, depth, frames and dedicated unordered/no-retransmit SCTP channel.
  Old hosts, older viewers, and macOS output keep original v2/Opus behavior.
- Receiver Low/Balanced/Robust buffer durations remain approximately the
  same (packet counts differ). No extra unbounded queues, no change to 64-slot
  flight limit, no retransmission of stale PCM, no automatic v2→v3 switch.
- After explicit Start PCM, **sustained severe missing rendered media** (at
  least 20% for three measured one-second windows) or failure to prime within
  six running-context seconds stops this new experimental PCM lane and returns
  to already-present Opus if Sound is still on. Digital silence is delivered
  media, not loss. A paused or unauthorized renderer cannot trigger restart.
  The user can retry explicitly; no automatic PCM restart/capture.
- Advanced shows requested/negotiated actual version and frames, TX/RX and
  playout counters. The displayed buffer is not network end-to-end delay.

### Safe physical test (only once the development package is verified)

Keep the known working host ZIP and RustDesk backup. Extract the new unsigned
portable archive in a separate directory; close the previous TailRemote host
from its tray/menu before running the new one. Do not remove any drivers or
change system security. Use the existing Tailscale connection and Intel Mac
Chrome; keep the Data Saver video setting for direct comparison.

On Windows, confirm **Allow Studio PCM audio**. In the viewer, turn Sound on,
open Stream, choose **PCM 44.1 kHz / 16-bit · long packets** and **Robust**,
then press **Start PCM** after the new connection has acknowledged the offer.
No command line, URL suffix, microphone or driver setup required. Verify that
Advanced Studio PCM identifies v3 / 240 frames and that RX counters actually
advance; hear program output while moving windows and playing a known local
source. If the output breaks or fallback appears, use Standard Opus. Compare
only if convenient: stop PCM, choose the original PCM 44.1/16, reconnect and
start again. Sound OFF must mute both paths; disconnect and restore the old
folder if needed. No claim of bit-perfect physical WASAPI/Chrome playback.

### Why test this instead of blindly expanding the flight window

A fixed-64-SCTP mixed-media laboratory trial with synthetic H.264 720p30,
Opus CBR128, real native host and Chromium, reliable 20 Hz probes and
user-space network simulation found:

- 44.1/16 with 70–115 ms-per-direction spikes and no injected loss:
  original 335,760/352,800 stereo frames (95.17%), long 352,320 (99.86%);
  host flight rejects 139→0, all control probes exact.
- With additionally 0.5% encrypted-record loss: 44.1/16 original 284,760
  (80.71%), long 341,520 (96.8%), flight rejects 390→6. This is a synthetic
  injected loss rate, not an estimate of the actual user's network.
- 48/24 spikes: 357,960→383,040/384,000 (93.22→99.75%); added loss:
  272,040→312,000/384,000 (70.84→81.25%).
- A deliberately overloaded 2.6 Mbps downstream test fails to carry these
  media rates: both formats lose substantial frames. At 48/24, long packets
  can increase reliable probe p95 under saturation. Do not claim that a
  longer packet fixes insufficient capacity; the long-lane fallback is a
  guard against severe rendered loss, not a network bandwidth guarantee.
- The separate measured flight-window experiment improved delay-only spikes
  but worsened some injected-loss and bottleneck runs. It is not shipped.

See the [mixed benchmark evidence](https://github.com/CatKeks/tailremote/blob/studio-pcm-wan-longpacket-mixed/docs/STUDIO-PCM-LONGPACKET-MIXED.md).
These are controlled synthetic comparisons, **not** tests on the user's actual
WAN, Windows speaker, Intel Mac, or Cubase. This branch is an experimental
development artifact only after all CI checks pass.


## Owner-local Windows PC audio output chooser (development build)

This cumulative experimental Windows x64 build retains verified optional
TRP3 long-packet PCM and the original TRP2/standard Opus modes. It adds
process-local WASAPI render endpoint selection. The **Windows default sound
device is never changed**. No new audio driver, microphone capture, ASIO
driver, VST3 or system settings access is introduced.

### What the owner can select

In the Windows TailRemote native host panel, click **PC audio: System default**.
The menu lists active Windows render endpoints by their friendly names and
marks the current Windows console default. Choose a specific output to capture
that device's shared-mode mix rather than whichever render device is default.
The **System default** choice preserves the pre-existing default-following Opus
behavior. Selection is held until the host exits; it is not a persisted OS
setting. Device IDs stay in the authenticated local owner API; remote status
only reports the generic output-unavailable boolean, not names or IDs.

Both ordinary Opus and optional PCM use the **same render selection snapshot**
for a session, so fallback cannot silently switch to another endpoint.
Changing to a new source requires explicit confirmation, retires old viewers
and revokes their capture/mic sessions. Reconnect in the browser and press
Start PCM again if needed. If an explicitly selected endpoint is unplugged,
disabled or no longer matches the selected identity, the app does not open a
different output or input; the owner can restore System default or reselect.
A rejected/unavailable selection leaves the previous choice visible, marks
the local PC audio selector "selection failed", and gives a retry hint in its
tooltip; no extra modal error dialog blocks the panel.
Any in-flight stale session is denied after the selection epoch changes.

The menu's **Windows inputs (listed only)** section shows the active input
endpoint inventory, not selectable audio sources. It never opens a microphone
or sends Windows input audio. Existing optional reverse microphone injection
continues using its separately gated virtual render route; selecting that same
render output cannot enable reverse mic/feedback. This is not a local input
capture implementation.

### Safe physical check (after CI verification)

Keep the known working portable host and RustDesk backup; stop the old
TailRemote host via its tray before opening a **separate extracted portable**
copy. Do not remove any drivers or accept upstream auto-update. On the host
choose the named output your DAW actually uses; this may disconnect the
current TailRemote viewer (RustDesk and Windows default are not changed).
Reconnect on Intel Mac Chrome, start ordinary Sound/Opus first, and check
known local program audio. For PCM, still enable local **Allow Studio PCM
audio** and explicitly select/start PCM (for example 44.1 kHz/16-bit long
packets with Robust buffer). Sound OFF must mute both lanes. Compare an
explicit render endpoint to System default if useful; do not activate any
input source. The chosen output is restored to System default on host restart.

For Cubase, FlexASIO in **WASAPI Shared** mode is one optional way to route a
DAW into the chosen shared Windows output. It is not required for normal system
sound. A hardware/proprietary ASIO exclusive path that bypasses the WASAPI
shared mixer may not appear in loopback. Selecting a render endpoint is not
direct ASIO channel capture. Windows may mix or resample in shared mode, and
the browser's actual DAC/resampling is also separate from the exact PCM wire;
no claim of end-to-end bit-perfect DAW monitoring. No change to Windows sample
rate, default device, driver or DAW settings is required by this host update.
If no active endpoint or its name is unavailable, choose an existing active
render output or use previous portable build/Opus. Actual hardware/Cubase
verification remains separate from fixture tests.


## One-click PCM Start/Retry and measured connection HUD (development build)

This cumulative experimental Windows/browser build simplifies recovery without
changing the existing v2/v3 PCM quality, packet formats, selected Windows
render endpoint, owner permission, hard mute or Opus fallback. Keep the
[previous verified endpoint-selector build](https://github.com/CatKeks/tailremote/actions/runs/52589455399/artifacts/18173723629)
and RustDesk backup; do not install upstream auto-updates over an unsigned
development portable.

In **Stream → Audio mode**, choose the desired quality (ordinary Opus remains
the default; existing 44.1/48 kHz 16/24-bit short/long PCM choices remain).
**Requested** is your saved preference, **Actual** shows PCM active, ordinary
Opus, or an explicit **Opus (PCM interrupted)** after actual interrupted PCM
playback. The status includes a concise failure reason (e.g. sustained missing
PCM media, packet timeout, owner gate disabled, host capture unavailable). It
never infers a relay from audio gaps or an RTT alone.

- Local Windows owner still enables **Allow Studio PCM audio**, and the
  viewer turns Sound on. Quality/buffer changes negotiate but never start
  capture. **Start PCM** authorizes the currently connected offer.
- If PCM returns to Opus, **Retry PCM** now uses one explicit click rather
  than Retry followed by another Start click. It synchronously resumes an
  output-only AudioContext within that click and reserves a one-use
  profile-bound permit for the fresh authenticated session. It waits for the
  exact host offer acknowledgement, connected peer/data channel and the
  advertised native TX-ready session status before the single native start
  request. The old data channel is closed. Every retired session that may have
  attempted capture is tracked by exact ID until authenticated DELETE or
  already-retired 404 is confirmed, even if an unrelated video reconnect
  replaced the old UI. A denied cleanup stays Opus.
- Permit expiry, Sound OFF, unrelated session generation/reconnect, stale
  events, disconnect or denied host gate cannot start a second capture. Owner gate off means ordinary Opus and
  requested preference retained; after owner enables it, Retry once. If
  browser genuinely cannot resume in the gesture or connection takes too
  long, the visible status explains the need for another deliberate Start.
  No automatic PCM retry loop, mic activation, or override of Sound OFF.
- HUD and stream health use observed direct/relay/peer-relay/unknown status.
  An idle desktop's low frame rate alone is not network congestion. Direct
  108 ms with no loss and low idle FPS should not tell you to check relay;
  true observed relay gets relay advice, direct/unknown gets appropriate
  non-relay advice. Decoder frame drops are shown as separate video effects.
  A green threshold is not a promise of studio-quality latency.

Physical reported 44.1/16 long PCM was mostly clean on the previous host but
one severe media-arrival gap (656 ms) caused the designed fallback. This
build leaves that guard intact; a healthy Direct label does not guarantee
lossless PCM. The improvement is a clearer and safer manual recovery path,
not a claim that the network fault is fixed. Test with the same known local
source and Intel Mac Chrome when convenient: choose the usual long/Robust
profile, Start PCM once. If fallback occurs, note Actual + reason, click Retry
once; no second Start needed when browser/host permit. Switch to Opus or Sound
off whenever desired. No driver or Windows system setting changes.
