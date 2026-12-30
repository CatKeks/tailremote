# TailRemote Studio

**An open-source remote collaboration environment for music production.**

TailRemote Studio is an independent, experimental fork of [TailRemote by Lewis Orton](https://github.com/LewisOrton/tailremote). It builds on TailRemote's lightweight remote desktop technology to make remote mixing, production and listening sessions practical for musicians, sound engineers and small studios.

Most general-purpose remote desktop tools are designed around speech and screen control. Studio work has different requirements: a faithful stereo program mix, predictable audio and video timing, independent talkback, and the ability to share a DAW without exposing the entire desktop. The aim is to bring those capabilities together in one open-source application.

> **Development status:** early-stage engineering project, not a production Studio release. This repository's default branch retains the upstream implementation; Studio experiments live in dedicated branches. The download links and upstream benchmarks below describe the original TailRemote, not Studio.

## What we are building

- **Studio-quality audio:** selectable uncompressed stereo PCM at 44.1 or 48 kHz, 16 or 24 bit, with Opus available when lower bandwidth is preferable. Lossless sample transport is the goal with PCM; network recovery, audio-device conversion and any fallback must be visible rather than silently presented as lossless.
- **A responsive shared DAW:** low-latency video, optional synchronized playback, and explicit selection of an application window or a whole display. View and remote-control permissions remain separate.
- **Collaboration rooms:** invite musicians or clients into a session, share a DAW and optional cameras, and keep conversation on an independent talkback channel. A media-first interface gives the shared work and participants priority; the mixer and device controls appear when needed.
- **Practical audio routing:** separate music source, talkback microphone and monitoring device. Initial Windows DAW compatibility uses WASAPI shared mode and existing tools such as [FlexASIO](https://github.com/dechamps/FlexASIO) where appropriate. Native ASIO support and an optional direct DAW send plugin are longer-term goals.
- **Cross-platform native clients:** Windows x64, macOS Intel (targeting Ventura 13) and Apple Silicon, with the browser viewer as a zero-install fallback. Native capture, decoding and playback are being evaluated separately from the browser path.
- **Secure, resilient networking:** direct connections when possible, authenticated sessions, bounded audio buffers and recovery from jitter and packet loss. A future standalone connection/signaling layer and optional relay should reduce dependence on any particular VPN.

## Engineering progress

| Workstream | Status |
| --- | --- |
| [PCM transport and browser audio](https://github.com/CatKeks/tailremote/blob/studio-pcm-win-mic/docs/STUDIO-ROADMAP.md) | Negotiation, sample-format interoperability and synthetic duplex tests; experimental Windows-to-Mac browser listening tests have exposed and helped identify real network-loss issues. |
| [PCM loss recovery](https://github.com/CatKeks/tailremote/blob/studio-pcm-loss-comfort-windows/docs/STUDIO-PCM-STABILITY-LAB.md) | Experimental gap handling and bounded playout; transparent distinction between strict PCM and comfort handling. Stability under real WAN conditions is still being evaluated. |
| [Native Windows window capture and transport](https://github.com/CatKeks/tailremote/blob/native-wgc-mf-quic-window-lab/docs/STUDIO-NATIVE-WGC-MF-QUIC.md) | CI laboratory verified selected test-window capture, H.264 and authenticated QUIC media transport; real application capture and WAN integration remain to be tested. |
| [Native Mac viewer](https://github.com/CatKeks/tailremote/actions/runs/52704343250) | Intel laboratory build and native decoding/audio tests passed on hosted macOS, targeting macOS 13; physical Ventura validation and the corresponding Apple Silicon viewer test remain outstanding. |
| [Studio room interface](https://github.com/CatKeks/tailremote/blob/native-studio-room-media-first-ui/native-viewer/windows/studio-shell/ROOM_UI_VALIDATION.md) | Windows-native UI prototype and automated interaction/layout checks; live room/media integration is not yet complete. |

The experiments above are intentionally separate so transport behavior, capture permissions, rendering and audio timing can be measured independently. CI results are not a claim of end-to-end studio readiness.

## Next milestones

1. Integrate the validated media components into a native Windows host/viewer and a runnable Intel Mac viewer; test real audio interfaces, screen capture, synchronization and packet-loss behavior.
2. Connect the collaboration-room interface to authenticated sessions, selected screen/window sharing, independent talkback and optional cameras.
3. Validate reconnects, multi-participant behavior, device switching and safe permissions. Expand testing to Apple Silicon and improve direct/relay connection options.
4. Publish reproducible builds, installation guides, limitations, and a first tested Studio release.

See the [technical roadmap](https://github.com/CatKeks/tailremote/blob/studio-pcm-win-mic/docs/STUDIO-ROADMAP.md) and [public CI history](https://github.com/CatKeks/tailremote/actions) for implementation details and test evidence.

TailRemote Studio retains the [AGPL-3.0 license](LICENSE), original attribution, and third-party notices. The upstream project and its releases are maintained independently.

---

## Original TailRemote documentation

The following is the original upstream README, retained for context, attribution, baseline setup and upstream release references.

<div align="center">

<br />

<img src="docs/assets/logo.png" width="88" height="88" alt="TailRemote" />

# TailRemote

**0.5 MB native remote desktop (macOS · Windows · Omarchy), ultra-low-latency, butter smooth, built on Tailscale.**

**[Website](https://tailremote.com)** &nbsp;·&nbsp; **[Docs](https://tailremote.com/docs)** &nbsp;·&nbsp; **[SKILL.md](SKILL.md)** &nbsp;·&nbsp; **[Support](https://buymeacoffee.com/lewisorton)**

<sub>
<b>English</b> ·
<a href="docs/i18n/README.zh-CN.md">简体中文</a> ·
<a href="docs/i18n/README.zh-TW.md">繁體中文</a> ·
<a href="docs/i18n/README.ja.md">日本語</a> ·
<a href="docs/i18n/README.ko.md">한국어</a> ·
<a href="docs/i18n/README.de.md">Deutsch</a> ·
<a href="docs/i18n/README.fr.md">Français</a> ·
<a href="docs/i18n/README.es.md">Español</a> ·
<a href="docs/i18n/README.pt.md">Português</a>
</sub>

<br /><br />

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/hero-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/hero-light.svg" />
  <img src="docs/assets/hero-dark.svg" width="900" alt="TailRemote: under-0.5 MB native macOS, Windows, and Omarchy (Arch Linux · Hyprland) remote desktop host streaming 120fps hardware HEVC via P2P WebRTC to any browser over Tailscale or LAN" />
</picture>

</div>

<br />

> Every modern browser already decodes hardware HEVC over WebRTC. Your devices already share an encrypted WireGuard tunnel. Yet remote desktop software still demands 100 MB Electron clients, cloud accounts, and third-party relays.
>
> **TailRemote is the missing 0.5 MB native host.** Install it on macOS, Windows, or Omarchy (Arch Linux · Hyprland), open a link or scan a QR code on any desktop, iPad, or phone, and your screen is right there - at up to 120fps, peer-to-peer.

<br />

## Quick Start

Ask your agent to install it:

```text
Read https://tailremote.com/SKILL.md and install TailRemote on this machine.
```

Or, if you prefer the traditional way:

| Platform | Requirements | Direct Download |
| :--- | :--- | :--- |
| **macOS** | macOS 13.0+ (Apple Silicon) | [TailRemote-arm64.dmg](https://github.com/LewisOrton/tailremote/releases/latest/download/TailRemote-arm64.dmg) (0.50 MB) · [R2 Mirror](https://dl.tailremote.com/releases/latest/TailRemote-arm64.dmg) |
| **Windows** | Windows 10 / 11 (x64) | [TailRemote-windows-x64-setup.exe](https://github.com/LewisOrton/tailremote/releases/latest/download/TailRemote-windows-x64-setup.exe) (0.47 MB) · [Portable .zip](https://github.com/LewisOrton/tailremote/releases/latest/download/TailRemote-windows-x64.zip) · [R2 Mirror](https://dl.tailremote.com/releases/latest/TailRemote-windows-x64-setup.exe) |
| **Omarchy** | Arch Linux · Hyprland (x86_64) | [Arch `.pkg.tar.zst`](https://github.com/LewisOrton/tailremote/releases/latest) (~293 KB) · `pacman -U tailremote-*.pkg.tar.zst` |

1. **Install the host** on the machine you want to control - on macOS, drag **TailRemote.app** to `/Applications` and grant **Screen Recording** & **Accessibility**; on Windows, run the single-file installer (see [windows/README.md](windows/README.md)); on Omarchy (Arch Linux · Hyprland), install the `.pkg.tar.zst` package with `sudo pacman -U tailremote-*.pkg.tar.zst` and enable the user service with `systemctl --user enable --now tailremote-host.service`.
2. **Enable HTTPS Certificates** in your [Tailscale Admin Console](https://login.tailscale.com/admin/dns) - or switch TailRemote to **LAN / VPN** mode for local networks, Headscale, NetBird, ZeroTier, or custom WireGuard.
3. **Connect** by opening `https://<your-machine>.ts.net:7443` in any browser or scanning the QR code in TailRemote - no TailRemote viewer app needed (in Tailscale mode, your viewing device needs tailnet access; in LAN / VPN mode, open directly).

> **Restrictive Tailscale grants / firewalls:** the web UI uses `tcp:7443`, while WebRTC media uses ephemeral peer-to-peer UDP (`udp:*`). Allow both from viewer to host so ICE does not stall at `checking`.

<br />

## How It Compares

| | **TailRemote** | TeamViewer / AnyDesk | RustDesk | Parsec | Moonlight + Sunshine |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **Browser viewer (no viewer app)** | **Yes (any browser)** | Web (account / cloud) | Web (Pro / preview) | No | No |
| **Host package size** | **0.50 MB** macOS / **0.47 MB** Win / **~293 KB** Omarchy | ~100-200 MB+ | ~20-40 MB | ~25-70 MB | ~40-100+ MB |
| **No vendor cloud & no paywall** | **Yes** (AGPL-3.0, Tailscale / LAN) | No (paid / popups) | Self-host or relay | Account / Warp paid | **Yes** (LAN / VPN) |
| **Hardware HEVC up to 120fps** | **Yes** | No (office FPS) | Partial | **Yes** | **Yes** |
| **Virtual display + Match screen** | **Yes** (native / 1-click VDD) | Limited / paid | Manual setup | Paid (Warp) | Manual setup |
| **Remote unlock (Lock / UAC)** | **Yes** (native helper) | **Yes** | **Yes** | Limited | **Yes** |
| **Agent-ready CLI + `SKILL.md`** | **Yes** | No | No | No | No |
| **Ad-hoc support for non-tech users** | No (needs Tailscale or LAN/VPN) | **Yes** | **Yes** | Account | No (LAN / VPN) |
| **Linux host** | **Yes** (Omarchy · Arch / Hyprland) | **Yes** | **Yes** | Client only | **Yes** |
| **HDR / 4:4:4 / Gamepad streaming** | No (4:2:0 SDR desktop focus) | No | No | **Yes** (4:4:4 paid) | **Yes** |

<br />

## Under the Hood

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/arch-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/arch-light.svg" />
  <img src="docs/assets/arch-dark.svg" width="900" alt="TailRemote zero-relay P2P architecture: any browser connects directly to the macOS, Windows, or Omarchy host via WebRTC DTLS/SRTP over Tailscale WireGuard or LAN with no cloud server" />
</picture>
<br /><br />
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/stack-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/stack-light.svg" />
  <img src="docs/assets/stack-dark.svg" width="900" alt="TailRemote zero-framework native stack: ScreenCaptureKit, DXGI, and Hyprland capture; VideoToolbox, NVENC/AMF/QSV, and VA-API HEVC encoding; and custom TailRTC without Electron or Qt" />
</picture>
<br /><br />
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://tailremote.com/api/size-history.svg?theme=dark" />
  <source media="(prefers-color-scheme: light)" srcset="https://tailremote.com/api/size-history.svg?theme=light" />
  <img src="https://tailremote.com/api/size-history.svg?theme=dark" width="900" alt="TailRemote release binary size history chart: signed macOS .dmg, Windows setup.exe, and Omarchy .pkg.tar.zst packages tracked against the 500 KB ceiling across releases" />
</picture>
</div>

<br />

- **Custom pure-C WebRTC engine (`TailRTC`)** - Replaces Google's multi-megabyte `libwebrtc` with a small C11 stack ([`tailrtc/`](tailrtc/README.md)) supporting hardware HEVC/H.264 video (`VideoToolbox`, NVENC, AMF, QuickSync, VA-API), Opus audio (Apple `AudioToolbox` on macOS, in-tree `TailOpus` on Windows & Linux), congestion control, and data channels. Brings the signed macOS `.dmg` down to **`0.50 MB`**.
- **Zero-framework native hosts** - Written directly against OS APIs: pure AppKit and `Network.framework` on macOS, pure Win32/Direct2D and Winsock2 on Windows (`0.47 MB` installer), and pure C11 Wayland Hub UI, PipeWire audio, Wayland input/clipboard, automatic display wake & sleep inhibit, and Wake-on-LAN on Omarchy (`Arch Linux · Hyprland`, `~293 KB` `.pkg.tar.zst` package). No WebView, no FFmpeg, and no bundled runtime DLLs.
- **Built for desktop and touch** - Opens as a frameless desktop app window on macOS and Windows, or a native Wayland Hub UI on Omarchy; on phones and tablets, adds a smooth local cursor, floating touch controls with one-handed hold-and-slide drag, OS-aware modifier keys (`⌘ ⌃ ⌥ ⇧` / `Ctrl Win Alt`), **`Maxxing`** / **`Data Saver`** stream modes, and drag-and-drop file transfer (**Downloads**, **Desktop**, **Clipboard**).
- **Virtual displays & remote unlock** - Creates native HiDPI virtual displays on headless Macs, offers a 1-click signed virtual display driver on Windows, supports Hyprland headless virtual displays (`--headless`) on Omarchy, and includes an optional local background helper so you can unlock the Lock Screen and answer UAC prompts remotely.

### `TailRTC` vs. `WebRTC M158` Benchmark

Measured on Apple M3 Pro (`macOS 27.2`, `swift test -c release`, commit `ed1e234`) on a high-entropy modern designer desktop workload (`1440p60` and `4K60 HEVC`), driving both Google `libwebrtc M158` and `TailRTC` into the same black-box `libwebrtc M158` receiver through a seeded UDP network-impairment proxy (full details in [tailrtc/README.md](tailrtc/README.md)):

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/bench-tailrtc-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/bench-tailrtc-light.svg" />
  <img src="docs/assets/bench-tailrtc-dark.svg" width="900" alt="TailRTC vs. Google libwebrtc M158 Release benchmark on Apple M3 Pro: -85% 1440p60 HEVC full p99 latency, -73% 4K60 HEVC full p99, -50% 4K60 CPU, -90% congestion step p95 latency, -75% drops, and -96% binary footprint" />
</picture>
</div>

### `TailHTTP` Benchmark (`Network.framework` & Pure Winsock2)

Both hosts replace third-party HTTP libraries (`FlyingFox` on macOS, `cpp-httplib` on Windows) with purpose-built RFC 9112 HTTP/1.1 servers (`TailHTTP`, ~520 LOC per platform) verified against black-box contract tests:

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/bench-tailhttp-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/bench-tailhttp-light.svg" />
  <img src="docs/assets/bench-tailhttp-dark.svg" width="900" alt="TailHTTP loopback benchmark on macOS (vs. FlyingFox 0.27.1: 4.25x faster chunked upload, -97% peak RAM, -35% binary) and Windows (vs. cpp-httplib 0.20.1: 6.46x faster concurrent API, -89% peak RAM)" />
</picture>
</div>

<br />

## CLI & AI Agents

macOS, Windows, and Omarchy ship a clean `tailremote` CLI with plain-text output for humans and AI agents (see [SKILL.md](SKILL.md)):

```sh
tailremote start                                           # Start host silently & print URL (Omarchy: tailremote up)
tailremote status                                          # URL, displays, permissions, active sessions & peers
tailremote wake <peer|mac>                                 # Wake a sleeping peer over LAN or Tailnet relay (macOS / Windows)
tailremote display add --width 1920 --height 1080 --hidpi  # Create a 2x HiDPI virtual display (macOS)
tailremote stop                                            # Stop host (Omarchy: systemctl --user stop tailremote-host.service)
```

<details>
<summary><b>Build from source &amp; development</b></summary>

<br />

```sh
# macOS (Swift 5.10+ / Xcode Command Line Tools)
./macos/install.sh
open ~/Applications/TailRemote.app

# Windows (CMake 3.24+ / Visual Studio 2022 Build Tools)
.\windows\build.ps1 -Architecture x64

# Omarchy / Arch Linux (CMake + Ninja + Wayland + PipeWire)
./tailrtc/scripts/build_mbedtls_min.sh
cmake -S linux -B linux/build -G Ninja -DCMAKE_BUILD_TYPE=Release
cmake --build linux/build
```

See **[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md)** for Apple notarization (`macos/release.sh`), benchmark harness, and E2E test instructions.

</details>

<br />

## Philosophy

Broader Linux desktop support beyond Omarchy / Hyprland is next.

TailRemote is an **opinionated, open-source** (not open-contribution) project maintained clean-room, so external pull requests and suggested code patches or implementations are not needed or accepted (PRs are closed automatically). What genuinely helps is opening an [Issue](https://github.com/LewisOrton/tailremote/issues) with clear bug reports and reproduction steps, test cases, real-world diagnostics (including `tailremote status`), or feature and design directions.

<br />

## Star History

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://tailremote.com/api/stars.svg?theme=dark" />
  <source media="(prefers-color-scheme: light)" srcset="https://tailremote.com/api/stars.svg?theme=light" />
  <img src="https://tailremote.com/api/stars.svg?theme=dark" width="900" alt="TailRemote GitHub Star History chart" />
</picture>
</div>

<br />

## Support

If TailRemote replaced a paid remote desktop subscription or saved you a headache, consider supporting ongoing development:

[![Buy Me a Coffee](https://img.shields.io/badge/Buy%20Me%20a%20Coffee-Support%20TailRemote-FFDD00?style=for-the-badge&logo=buy-me-a-coffee&logoColor=000000)](https://buymeacoffee.com/lewisorton)

---

<div align="center">

<sub>
Licensed under <a href="LICENSE">AGPL-3.0</a> · <a href="SECURITY.md">Security</a> · <a href="THIRD_PARTY_LICENSES.md">Third-Party Licenses</a><br />
Built by <a href="https://lewiso.com/about">Lewis Orton</a> · <a href="https://buymeacoffee.com/lewisorton">Support</a>
</sub>

</div>
