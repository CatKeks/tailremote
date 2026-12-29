# TailRemote Native Studio Shell v2 (Rust + Embedded Child HWND)

Clean, lightweight native Windows x64 studio shell built on top of the frozen v1.0 C ABI DLL (`tailremote_native_viewer.dll`) without Electron, without WebView, without fake rooms/presets/participants, and without opening any network ports or capturing microphone/camera/desktop.

Licensed under **GNU AGPL-3.0** (see repository root [LICENSE](../../../LICENSE) and [THIRD_PARTY_LICENSES.md](../../../THIRD_PARTY_LICENSES.md)).

## Screen Flow (v2 Redesign)

1. **Home**:
   - **Host / Create Session** (routes to Preflight setup) and **Join via link/code** (clean text field with offline notice while transport is disconnected).
   - Honest **empty state** for Recent Sessions & Discovered Devices — zero hardcoded rooms, DAW version names, or fake presets.
   - Separate, clearly badged **Local Demo (Offline Synthetic FFI)** bar to enter Preflight or start synthetic playback directly.
2. **Preflight Setup**:
   - Separate pre-session screen configuring Talkback input (disabled/no capture), Speaker output (honest WASAPI or `Null Paced (CI Only)` label), Camera (off/disabled), separate Music/DAW source (Local Synthetic PCM), and Advanced audio/decode options (`44.1 / 48 kHz`, `16 / 24-bit`, `Auto D3D11 HW / Force CPU SW`).
3. **Main Session View (Maximum Remote Screen Area)**:
   - **No permanent bottom mixer bar**: the central remote video stage (`external_hwnd` child `HWND`) owns almost the entire viewport.
   - **Ultra-slim top Status HUD**: honest `LOCAL DEMO` badge + minimal format/FPS status by default (`FPS · D3D11 HW/CPU SW · format`), with an explicit **`Stats` (`Ctrl+D`)** diagnostics toggle for detailed FFI timings (`decode/render p50`, steady underruns, process CPU/RAM) — zero fake RTT, live, or connected status.
   - **Compact bottom Control Toolbar**: minimalist vector icons + labels for `Share`, `Mic`, `Camera`, `Mixer`, `Invite`, `Settings`, `End`.
   - **Collapsible right Sidebar (closed by default)**: toggled by `Participants`, `Audio` (or `Mixer`), and `Chat`. When open, the child video `HWND` resizes cleanly with zero overlap.
   - **On-Demand Mixer**: grouped by participant (`You (Local Demo)` only — zero fake collaborators), separate `Talkback` and `Music / DAW` rows with stereo dBFS meters, `M`/`S`, Gain slider, `⚙` source settings gear, `+ Add audio source (Demo)`, and **`Pop out`** into a separate owned **Floating / Pinned (`HWND_TOPMOST`)** Win32 Mixer window that never overlaps the child video `HWND`.
4. **Separate Native Owned Dialog Windows (Zero Child-HWND Z-Order Clipping)**:
   - **Invite**: compact owned Win32 window with non-live `OFFLINE DEMO PREVIEW` link, real Windows clipboard copy (`Copy Demo Preview`), and disabled Waiting Room notice.
   - **Settings**: owned Win32 window with `Audio / Video / Network / Permissions` tabs (`44.1 / 48 kHz`, `16 / 24-bit`, `PCM / Opus / Hybrid`, Advanced Buffer `20/40/80/120 ms`, Auto HW / Force SW decode, demo resolution, non-truncated requested vs actual FFI lines, and `Apply & Restart`).
   - **Transport Boundary**: see [TRANSPORT_BOUNDARY.md](TRANSPORT_BOUNDARY.md) and `studio_ui_core::transport_boundary` (`MediaSink`, `SessionSource`, `TransportDiagnostics`) for the minimal Rust integration trait ready for the future QUIC/PCM hybrid adapter without changing the frozen C ABI v1.0 DLL.

## Architecture & Cross-Platform Compatibility

- **`studio-ui-core`** (pure Rust `std`, zero external crates, AGPL-3.0): platform-independent state machine, graphite theme tokens, stereo dBFS peak/RMS meter & gain math, and DPI-aware layout solver verified across `1280×800`, `1200×700`, and `1024×768` at `100%`, `125%`, and `150%` DPI. Ready to be shared directly with a future macOS AppKit/Metal/CoreAudio shell targeting **macOS 13 Ventura Intel x86_64** and **Apple Silicon ARM64**.
- **`studio-shell-win32`** (pure Rust + Win32, zero external crates): Per-Monitor V2 DPI-aware main window, real `WS_CHILD | WS_CLIPSIBLINGS` video child `HWND` bound to `TRV_StartOptions.external_hwnd`, owned Win32 dialogs (`Invite`, `Settings`, `Floating/Pinned Mixer`), double-buffered GDI with dirty-flag invalidation, and exact non-client-cropped client screenshot capture (`GetWindowRect` + `ClientToScreen` -> `BitBlt`).

## Honest Feature Matrix

| Capability | Status | Notes |
|---|---|---|
| Embedded D3D11 H.264 video in central child `HWND` (`external_hwnd`) | **Working (Local Synthetic FFI)** | Frozen C ABI v1.0 DLL; resize (`1280×800`, `1200×700`, `1024×768`), fullscreen (`F11`), minimize/restore, Stop/Reconfigure/Restart, clean close. |
| Stereo PCM (`44.1 / 48 kHz`, `16 / 24-bit`, buffer target) via WASAPI Shared/Event | **Working (Local Synthetic FFI)** | Live Music/DAW Mute, Solo, Gain slider, and real stereo dBFS meters; honest `Null Paced (CI Only)` label in CI mode. |
| Separate owned Win32 `Invite`, `Settings`, and `Floating / Pinned Mixer` windows | **Working** | Zero child-`HWND` z-order overlap; clipboard copy of demo preview link; `HWND_TOPMOST` pin toggle. |
| Live FFI metrics & process CPU/RAM/close telemetry | **Working** | Real values from `trv_viewer_get_metrics`, `GetProcessTimes`, `K32GetProcessMemoryInfo`. |
| Host / Join live network sessions, remote discovery, waiting room, RTT/Direct/Relay | **Offline / Disabled** | Transport QUIC/PCM hybrid is built separately; zero sockets or ports opened. |
| Mic Talkback, Camera, Screen Share, Remote Control, Chat, remote participants | **Disabled / Demo placeholder** | Zero microphone, webcam, or screen capture performed. |

## Keyboard Shortcuts

- `Ctrl+D` — Toggle detailed FFI diagnostics in Session HUD (`Stats`)
- `Tab` / `Enter` — Cycle and activate focused Home controls
- `F11` or `Alt+Enter` — Toggle Fullscreen (Session)
- `Ctrl+M` — Toggle Audio Mixer sidebar (Session)
- `Ctrl+,` — Open Settings window
- `M` — Mute / Unmute Music/DAW (live FFI gain)
- `T` — Mute / Unmute Talkback (demo state)
- `Space` — Open Preflight from Home (when Join input is unfocused)
- `Esc` — Close top dialog (`Invite` -> `Settings`), exit Fullscreen, return from Preflight, or close sidebar

## Running Locally on Physical Windows 10/11 PC

```powershell
# Interactive Studio Shell v2 (uses real GPU + real WASAPI)
.\tailremote-studio-shell.exe

# Preserved CLI physical benchmark regression (4-case HW/SW + 44.1/48 kHz 16/24-bit)
.\run-local-benchmark.ps1

# Preserved pure C11 ABI and Rust FFI DLL checks
.\tailremote-c-abi-tests.exe
.\tailremote-rust-ffi-smoke.exe --physical
```
