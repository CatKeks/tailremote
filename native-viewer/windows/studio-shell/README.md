# TailRemote Native Studio Shell v2 (Rust + Embedded Child HWND)

Clean, lightweight native Windows x64 studio shell built on top of the frozen v1.0 C ABI DLL (`tailremote_native_viewer.dll`) without Electron, without WebView, without fake rooms/presets/participants, and without opening any network ports or capturing microphone/camera/desktop.

Licensed under **GNU AGPL-3.0** (see repository root [LICENSE](../../../LICENSE) and [THIRD_PARTY_LICENSES.md](../../../THIRD_PARTY_LICENSES.md)).

## Approved media-first room design

The compact Studio room supersedes the older graphite toolbar and design concepts.
The interface is an actual Win32 renderer, not an image pasted into the app.

- Home remains honest: Create/Join, empty recents, and an explicitly offline Local
  Demo entry point. Preflight offers the room audio profile (PCM / Opus / Hybrid,
  rate and bit depth) before entering. The current isolated demo still emits
  only synthetic PCM; this profile does not claim to negotiate a live room.
- Focus gives the embedded H.264 screen the large area, with optional camera
  tiles. Gallery arranges the existing sources into an equal grid (2x2 when
  there are four actual sources). The local demo has one synthetic screen and
  one local **camera off** tile — deliberately no stock webcam images or fake
  guests. Click a screen tile or use the Gallery/Focus header control. Full
  screen suppresses the sidebar/toolbar while keeping the small exit/camera
  visibility controls; cameras remain off unless future capture is granted.
- Bottom toolbar: **Audio · Camera · Share · Mixer · Invite · Leave**.
  Icons use original 24×24 vector paths with rounded, consistent strokes, native
  GDI+ antialiasing and DPI-scaled optical sizes. No icon fonts, ASCII icon
  substitutes or third-party assets. Local microphone mute and DAW speaker mute
  are distinct, headphones mean solo, and source selectors remain icon + chevron.
  Native Segoe UI body/caption sizes are modestly increased for readability.
  Only Leave uses red. Settings is reachable in the compact header or Ctrl+,;
  diagnostic metrics are hidden until Ctrl+D. No faux connected/RTT badges.
- The right mixer is hidden by default. Local participant card collapses,
  source selectors are buttons containing only an icon and chevron. Device
  names and channel choices are inside the menu, anchored to the source button
  and painted over the sidebar without resizing the faders or video child.
  Mute and solo remain independent; Music/DAW's synthetic FFI meters and output
  gain remain live. Pop-out/pinned mixer and Settings/Invite owned windows remain.
- Windows input enumeration uses WinMM WaveIn capability enumeration **only**
  after opening an input menu; no device stream is opened. Selecting one stores
  a local preference, not permission to capture; re-enumeration changes invalidate
  old index preferences rather than retargeting. The dropdown lists mono channels
  1/2 or stereo pair 1+2 for compatible endpoints. ASIO/native capture, actual
  shared-source routing and hardware-backed camera selection remain unwired.
- Share opens an explicit native picker for currently visible application
  windows (view-only) or individual entire displays. It stores the chosen target
  locally and says it is **not transmitting**; selection is never silently
  broadened from a window to a display. No graphics capture, remote input
  permission, camera/mic access, network connection or DAW recording occurs.
  Share preferences are discarded on leaving the room.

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
| Mic Talkback, Camera, Screen Share, Remote Control, Chat, remote participants | **Disabled / local preference only** | Native source picker and device/channel menu are implemented; no microphone, webcam, screen capture or remote control is performed. |

## Keyboard Shortcuts

- `Ctrl+D` — Toggle detailed FFI diagnostics in Session HUD (`Stats`)
- `Tab` / `Enter` — Cycle and activate focused Home controls
- `F11` or `Alt+Enter` — Toggle Fullscreen (Session)
- `Ctrl+G` — Switch Focus/Gallery (Session)
- `Ctrl+C` — Hide/show camera tiles (no camera capture)
- `Ctrl+S` — Open native screen-source picker (no transmission)
- `Ctrl+1` / `Ctrl+2` — Open local Talkback/DAW source dropdown; arrows/Tab, Enter and Esc navigate it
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

## Validation on the isolated branch

CI builds the existing native viewer and Rust shell, exercises real rendered
hit targets for focus/gallery and the source dropdown, checks that opening and
choosing the menu does not resize the decoder child or unmute Talkback, verifies
camera tile visibility and captures exact client screenshots. The 2x2 gallery contains two explicitly marked CI-only camera-off fixtures;
normal local demo shows zero fabricated peers. The controlled
CI input label is marked as a fixture and no runner hardware is enumerated.
The 1024×768 runs at 125/150% use a CI-only layout-scale override; they are not
claims of a physical monitor DPI test. Core layout tests cover every combination
of 100/125/150% at 1280×800, 1200×700 and 1024×768. Real room negotiation,
actual device/camera capture, ASIO, UI Automation screen-reader semantics, and
physical Windows/macOS tests are still pending. No new transport implementation
or frozen C ABI changes are included here.

The room's native CI also checks all six toolbar glyph regions in actual PNGs at
100/125/150% layout scale: foreground coverage, contrast and intermediate edge
coverage. The original vector geometry has its own bounds/shape test.
