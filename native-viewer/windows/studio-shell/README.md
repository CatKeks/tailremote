# TailRemote Native Studio Shell (Rust + Native Child HWND)

Lightweight, original native desktop studio shell prototype designed for remote Cubase / audio arrangement sessions. Built on top of the frozen v1.0 C ABI DLL (`tailremote_native_viewer.dll`) without Electron, without WebView, without modifying the C ABI, and without opening any network ports or capturing microphone/camera/desktop.

Licensed under **GNU AGPL-3.0** (see repository root [LICENSE](../../../LICENSE) and [THIRD_PARTY_LICENSES.md](../../../THIRD_PARTY_LICENSES.md)).

## Architecture & Toolkit Justification

| Option Evaluated | Embedded Child `HWND` (`external_hwnd`) | macOS Intel Ventura 13 + ARM64 | Redraws & Footprint | Licensing | Decision |
|---|---|---|---|---|---|
| Electron / WebView2 | Indirect / heavy | Heavy Chromium runtime | High RAM/CPU | Permissive + large deps | Rejected (explicitly forbidden) |
| egui / Iced (`wgpu`) | Conflicts with overlaid D3D11 Flip-Discard child `HWND` (clipping/z-order/DPI) | Metal 2/3, 150–250+ crates | Continuous GPU canvas redraws | MIT/Apache | Rejected — would force changing C ABI for texture sharing |
| Slint | No clean zero-overhead child-HWND hole-punching | Supported | Medium | GPL / Royalty nuances | Rejected |
| **`studio-ui-core` (pure Rust `std`) + native platform shell (`studio-shell-win32`, future `studio-shell-macos`)** | **First-class native child `HWND` (`WS_CHILD | WS_CLIPSIBLINGS`) bound directly to `TRV_StartOptions.external_hwnd`** | **100% shared `studio-ui-core` crate; future thin macOS shell binds directly to AppKit `NSView` + `CAMetalLayer` / VideoToolbox + CoreAudio (Ventura 13 Intel x86_64 & Apple Silicon ARM64)** | **Minimal dirty-flag double-buffered redraws; ~0 extra crates; tiny binary & low idle RAM** | **100% AGPL-3.0 clean, zero external Cargo dependencies** | **Selected** |

### Why This Works Cleanly for Both Windows and Future macOS
1. **`studio-ui-core`** (`studio-ui-core/`): 100% OS-independent pure Rust crate containing:
   - Graphite studio theme tokens (`theme.rs`: cold neutral graphite surfaces, 1px hairline borders, cyan/teal accent, zero gradients/neon/oversized cards).
   - DPI-aware deterministic layout solver (`layout.rs`: verified across `1280×800` at `100%`, `125%`, and `150%` DPI, compact mode, fullscreen, minimized `0×0`, and non-overlapping docked Settings bar so the child video `HWND` never suffers z-order clipping).
   - Real stereo **dBFS** peak/RMS audio metering and gain scaling (`meters.rs`: supports 16-bit `S16LE` and 24-bit packed `S24LE` PCM with quantized bucket dirty-checking to avoid unnecessary UI redraws).
   - Application state machine (`model.rs`: Devices/Rooms home screen, Session screen, independent Music/DAW, Talkback, Monitor, and Participant mixer channels, compact Audio Settings, requested vs actual format readout, demo codec statuses, and keyboard shortcut actions).
2. **`studio-shell-win32`** (`studio-shell-win32/`): Thin native Windows x64 shell (zero external crates) owning:
   - Per-Monitor V2 DPI-aware Win32 top-level window (`WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN`).
   - Real central child `HWND` (`WS_CHILD | WS_CLIPSIBLINGS`) passed as `external_hwnd` into the frozen `tailremote_native_viewer.dll` C ABI v1.0.
   - Safe resize, minimize/restore, borderless fullscreen (`F11` / `Alt+Enter`), Stop -> Reconfigure -> Restart on the same child `HWND`, clean `WM_CLOSE` teardown, and process CPU/RAM telemetry (`GetProcessTimes`, `K32GetProcessMemoryInfo`).

## Keyboard Shortcuts & Ergonomics (1280×800 + 100/125/150% DPI)

- `Space` — Start / Stop local synthetic FFI demo playback
- `F11` or `Alt+Enter` — Toggle native fullscreen (hides mixer & sidebars for maximum DAW canvas)
- `Ctrl+B` — Collapse / expand right panel (Participants / Chat)
- `Ctrl+M` — Toggle Compact Mode (slim single-row mixer strip for small 1280×800 screens)
- `Ctrl+,` — Toggle docked Audio Settings bar
- `M` — Mute / Unmute Music/DAW channel (live FFI gain)
- `T` — Mute / Unmute Talkback (DEMO placeholder state)
- `1` / `2` — Switch between Rooms/Devices Home screen and Session screen
- `Esc` — Close Settings drawer or exit Fullscreen

## Honest Feature Matrix (What Works vs DEMO / Not Connected)

| Feature | Status | Details |
|---|---|---|
| Embedded native D3D11 H.264 video in real child `HWND` (`external_hwnd`) | **Working (Local Synthetic FFI)** | Runs `tailremote_native_viewer.dll` v1.0 unmodified; supports resize, minimize/restore, fullscreen, compact mode, Stop/Reconfigure/Restart, clean close. |
| Stereo PCM playback (`44.1 / 48 kHz`, `16 / 24-bit`) via WASAPI Shared/Event | **Working (Local Synthetic FFI)** | Driven by synthetic tone; live **Music / DAW** and **Monitor** gain faders, Mute, Solo, and real stereo dBFS meters operate directly on the PCM stream. |
| Top bar FFI diagnostics (FPS, HW/SW decode path, decode/render p50, actual audio format, underruns, CPU/RAM) | **Working (Live FFI + OS counters)** | Reads directly from `trv_viewer_get_metrics`, `GetProcessTimes`, and `K32GetProcessMemoryInfo`. |
| Audio Settings (`44.1/48 kHz`, `16/24-bit`, `Auto D3D11 HW / Force CPU SW`, Apply & Restart) | **Working (Local FFI reconfigure)** | Reconfigures and restarts the DLL cleanly on the same child `HWND`. |
| Direct / Relay route indicator, RTT, Hybrid codec status (`PCM exact` / `FEC` / `Opus repair`) | **DEMO / Offline Placeholder** | Explicitly badged `DEMO` / `OFFLINE`; waiting for parallel QUIC/PCM hybrid transport integration. No sockets or ports are opened. |
| Remote Rooms list (`Studio A`, `Mastering Suite B`), Discovery, Auth | **DEMO / Offline Placeholder** | Explicitly badged `DEMO · OFFLINE`. |
| Talkback mic, Camera feed, Request Control (remote input), Participants audio, Chat | **DEMO / Disabled Placeholder** | Explicitly labeled `DEMO` / disabled; zero microphone, webcam, or desktop capture is performed. |
| macOS Intel Ventura 13 & Apple Silicon ARM64 shell binary | **Shared core ready; macOS platform shell not yet built** | `studio-ui-core` has zero Windows dependencies and compiles cross-platform. |

## Build & Run Commands (Windows x64)

```powershell
# 1. Build native C ABI DLL + regression tests
cmake -S native-viewer/windows -B build-native-viewer -G "Visual Studio 17 2022" -A x64 -DTAILREMOTE_VIEWER_BUILD_TESTS=ON
cmake --build build-native-viewer --config Release --parallel
ctest --test-dir build-native-viewer -C Release --output-on-failure

# 2. Run studio-ui-core model, layout (1280x800 @ 100/125/150% DPI), and dBFS meter tests
cargo test --workspace --manifest-path native-viewer\windows\studio-shell\Cargo.toml

# 3. Build native Windows Studio Shell linked against tailremote_native_viewer.lib
$env:TRV_LIB_DIR = (Resolve-Path "build-native-viewer\Release").Path
$env:PATH = "$env:TRV_LIB_DIR;$env:PATH"
cargo build --release --manifest-path native-viewer\windows\studio-shell\Cargo.toml

# 4. Run interactively on physical Windows 10/11 PC (RTX GPU + WASAPI)
.\native-viewer\windows\studio-shell\target\release\tailremote-studio-shell.exe

# 5. Run automated CI external-HWND smoke (WARP + null audio, non-physical)
.\native-viewer\windows\studio-shell\target\release\tailremote-studio-shell.exe --ci-smoke --width 1280 --height 800 --duration-sec 2 --json-report studio-ci-smoke.json
```
