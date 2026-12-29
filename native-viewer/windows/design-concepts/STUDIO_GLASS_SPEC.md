# TailRemote Studio — Direction B (`Studio Glass`) Extended Interaction & Technical Specification

> **Status**: Provisional direction **B — Studio Glass** (`direction-b-session.png`) expanded for camera, screen-sharing, compact always-on-top panel, fullscreen PIP, preflight, and settings UX review on branch `native-studio-design-concepts`.  
> **Non-Goal**: Zero production Rust, Win32, C++ viewer, C ABI v1.0, host, or QUIC transport code changes in this design-first iteration. All original A/B/C mockups are preserved untouched.

---

## 1. Visual Language & Envisioned Product Copy

- **Style**: Direction B (**Studio Glass**) — midnight slate `#13151A`, layered `#1C1F26` / `rgba(26,29,37,0.94)` elevated pills & popovers, calm native cobalt `#4F8BFF` active accents, soft `14–16px` cards / `10px` controls / `999px` floating pills, uniform `1.5px` monochrome SVG icons (zero emoji icons, zero neon glow, zero gradient marketing hero cards).
- **Clean Product Copy**: All extended mockups present the **envisioned final studio UX** without noisy engineering banners, using only a discreet corner `CONCEPT` mark and clearly hypothetical example labels (`Host (You)`, `Collaborator A (Example)`, `Producer B (Example)`, `Abstract DAW Workspace`, `Example Interface`) — zero real faces, zero real user screens, zero fake live sessions.
- **Consulted Functional References** (workflow logic only — zero copying of Muse or Cubase graphics):
  - Muse Sessions Help Center: `Toolbar Controls` (collapse to pinned sidebar with cameras, View menu), `Screen Sharing` (display vs window picker), `Screen Control` (entire display requirement for floating VST windows & remote input), `Video Settings` (`360p/15` vs `720p` quality and CPU/bandwidth protection), `Quick Setup Windows` & `Audio Settings` (WASAPI shared / FlexASIO routing, mono/stereo, sample rate, buffer), `Muse Mixer` (participant-grouped on-demand mixer, separate talkback).
  - Installed project-local `ui-ux-pro-max` skill (`ux-guidelines.csv`): visible `2px` focus rings on all modal/popover controls, modal focus trap & opener focus return on `Esc`, non-drag keyboard alternatives for draggable PIP & sliders (WCAG 2.1.1 / 2.5.7).

---

## 2. Stream Priority & Quality-of-Service Hierarchy

Audio collaboration is unusable if webcam traffic starves DAW playback or remote input. The UX and future transport contract enforce a strict 4-tier priority order:

| Priority | Stream | Default on Entry | Behavior Under Network / CPU Pressure |
|---|---|---|---|
| **1 (Highest)** | **Program / DAW Audio** (`PCM Exact` / `Hybrid PCM+FEC` / `Opus`, `44.1/48 kHz`, `16/24-bit`) | Locked by Host in Preflight; **auto-applied** on guest join (no `Start/Retry PCM`) | Protected first; never degraded for camera video |
| **2** | **Talkback Voice** (independent channel) + **Remote Input** (when Host-approved) | Talkback **muted & off** by default; Remote Input **off** | Isolated from stereo Program/DAW bus; low-latency voice |
| **3** | **Shared Screen Video** (Display or Window) | Off until Host explicitly confirms in Share Picker | Maintains readability/frame pacing before cameras |
| **4 (Lowest)** | **Participant Cameras** (`360p · 15 fps` default, optional `720p · 30 fps`) | **Camera off** by default (explicit consent) | **First to throttle** FPS/bitrate/resolution; auto-pauses when hidden |

---

## 3. Interaction Flows

### 3.1 Session `View` Menu & Fullscreen Modes
Rendered mockups:
- [`renders/direction-b-ext-session-cameras.png`](renders/direction-b-ext-session-cameras.png) (`1280×800`) — Shared DAW stage + 3 compact camera tiles + floating dock + open `View` menu
- [`renders/direction-b-ext-fullscreen-pip.png`](renders/direction-b-ext-fullscreen-pip.png) (`1280×800`) — Clean fullscreen with optional opt-in pinned/draggable camera PIP
- [`renders/direction-b-ext-fullscreen-clean.png`](renders/direction-b-ext-fullscreen-clean.png) (`1280×800`) — Pure fullscreen with zero camera tiles

**`View` Dropdown Modes**:
1. **`Screen focus`**: Maximizes shared screen; cameras collapsed/hidden; minimal top-left spec pill.
2. **`Screen + cameras`**: Maximizes shared screen alongside a narrow vertical camera rail (`2–3` compact `16:10` tiles, each with name, mic/mute state, and pin button).
3. **`Gallery`**: Balanced multi-participant camera grid when no screen is actively shared.
4. **`Hide cameras`**: Turns off incoming camera rendering completely (also saves decode/bandwidth).
5. **`Compact panel (Always on top)`**: Transitions main window into the small floating Studio Panel (Section 3.2) **without disconnecting or stopping audio/screen transport**.
6. **`Fullscreen (F11)`**:
   - Removes window chrome, top bars, and persistent docks.
   - **Camera PIP is strictly opt-in** (never forced): user can toggle `Show Camera PIP` (`P` key or hover whisper bar), pin/unpin it, drag it to any screen corner, or move it via keyboard corner presets (`Alt+Arrow` — WCAG 2.5.7 non-drag alternative).
   - Pure **`Fullscreen without cameras`** keeps 100% of pixels on the DAW stage with only a subtle auto-fading `Esc to exit` whisper pill.

### 3.2 Compact / Collapsed Always-on-Top Studio Panel (`1024×768`)
Rendered mockup:
- [`renders/direction-b-ext-compact-1024x768.png`](renders/direction-b-ext-compact-1024x768.png) (`1024×768`) — Host working inside their own DAW while the compact always-on-top panel floats at the right edge

**Behavior**:
- Triggered via toolbar `Collapse` button or `View -> Compact panel`.
- **Session continuity invariant**: Collapsing NEVER closes the session, NEVER interrupts DAW/WASAPI playback, NEVER drops active screen sharing, and NEVER resets the QUIC transport.
- Automatically enables **Always-on-top (`Pin`)** with a clear 1-click **Unpin** toggle (`HWND_TOPMOST` / `NSWindow.Level.floating`).
- Shows: compact session-live status pill, `Expand Session` button, `2–3` mini participant camera/mic tiles with audio-activity rings, active stream format (`48 kHz · 24-bit PCM`), and 1-click controls for **Mic (Talkback)**, **Camera**, **Mixer (floating popover)**, **Share / Stop**, and **Invite**.

### 3.3 Screen Share Picker & Remote Control Policy
Rendered mockup:
- [`renders/direction-b-ext-share-picker.png`](renders/direction-b-ext-share-picker.png) (`1280×800`) — Share modal opened explicitly via the `Share` button

**Interaction & Safety Rules**:
1. **Explicit Host Initiation**: Picker opens ONLY when the Host clicks `Share` (or `Switch Source` while sharing). Zero screen thumbnails or pixel capture are transmitted until the Host confirms **`Start Sharing`**. Guests cannot secretly switch or initiate capture on the Host.
2. **Active Source Header**: When already sharing, the top bar offers immediate **`Switch Source`** and **`Stop Sharing`** actions.
3. **Two Tabs**:
   - **`Entire Display`**: Shows available monitors (`Display 1`, `Display 2`) with resolution badges and a `Recommended for DAW + VSTs` tag.
   - **`Application Window`**: Shows selectable application windows with clear cobalt selection borders (`#4F8BFF`).
4. **Window-Only vs Whole-Display Caveats**:
   - **Window sharing is view-only by default**.
   - Inline warning whenever `Application Window` is selected: *"Floating VST plugin windows and popups may not appear in single-window capture. Switch to Entire Display to share floating plugins or allow Remote Control."*
   - **Remote Control** is ONLY selectable in **`Entire Display`** mode, requires explicit Host approval per guest, shows an unmistakable active control pill, and can be revoked instantaneously (`Revoke` button or `Esc` hotkey).
5. **Audio Isolation**: Screen sharing never hijacks or replaces the studio audio bus — an independent `Session Audio` row confirms `Program / DAW Audio` remains managed separately via the studio audio route.

### 3.4 Preflight (Host vs Guest) & Settings (`Audio` + `Video & Cameras`)
Rendered mockups:
- [`renders/direction-b-ext-preflight.png`](renders/direction-b-ext-preflight.png) (`1280×800`) — Host/Guest role-aware Preflight with Camera/Talkback consent defaults & Host-locked Audio Format
- [`renders/direction-b-ext-settings-audio.png`](renders/direction-b-ext-settings-audio.png) (`1280×800`) — Settings `Audio` tab (v2/A structure elevated into Studio Glass B)
- [`renders/direction-b-ext-settings-video.png`](renders/direction-b-ext-settings-video.png) (`1280×800`) — Settings `Video & Cameras` tab (`360p/15` vs `720p`, camera lowest priority, screen/control defaults)

**Key UX Rules**:
- **Privacy Defaults**: Camera is **Off** and Talkback Mic is **Muted / Off** by default until explicit user consent. Zero background hardware capture in Preflight or Settings.
- **Host vs Guest Split**:
  - **Host** sets Stream Mode (`PCM Exact` / `Hybrid` / `Opus`), Sample Rate (`44.1 / 48 kHz`), Bit Depth (`16 / 24-bit`), and Buffer (`20 / 40 / 80 / 120 ms`). The selected spec is clearly visible and **applied automatically when guests join** (eliminating any `Start PCM` / `Retry PCM` UX).
  - **Guest** only chooses local **Output / Headphones**, local **Talkback Microphone**, and optional local **Camera**; the room's PCM/rate/bit-depth format is inherited read-only from the Host.
- **Windows Audio Routing Guidance**: Clear selector for `Music / DAW Audio` (`System / Interface`, `Mono` vs `Stereo 1–2`) with concise Windows guidance recommending **WASAPI Shared** or **FlexASIO**; **Native ASIO** is transparently marked **`Future`** (not promised yet).

---

## 4. Next Technical Requirements (Implementation Roadmap After Design Approval)

When Viktor approves the visual direction and we move to implementation (separate phase after design sign-off), the native architecture requires:

1. **Windows Screen Capture**:
   - **Window & Single-Display Capture**: **Windows Graphics Capture (WGC)** (`Windows.Graphics.Capture` / `IGraphicsCaptureItemInterop` + `Direct3D11CaptureFramePool`) feeding directly into D3D11 textures with minimal CPU copies.
   - **Whole-Monitor Low-Latency Capture**: **DXGI Desktop Duplication** (`IDXGIOutputDuplication`) as primary/alternate path for whole-monitor DAW + floating VST plugin capture (`60 FPS` hardware H.264 encode pipeline).
   - **Remote Input Gate**: Input injection (`SendInput`) allowed ONLY when `share_mode == EntireDisplay`, explicitly approved by Host per session/peer, visibly badged in both main and compact windows, and instantly revocable by Host hotkey (`Esc` / `Revoke`).
2. **macOS Screen Capture (`macOS 13 Ventura`, Intel x86_64 & Apple Silicon ARM64)**:
   - Use **`ScreenCaptureKit`** (`SCShareableContent`, `SCContentFilter`, `SCStream`) with Metal/VideoToolbox hardware encode/decode.
   - **Mandatory Hardware Verification Item**: Explicitly test `ScreenCaptureKit` runtime availability, capture frame pacing, display scaling (`1280×800` Retina/non-Retina), and `CGPreflightScreenCaptureAccess` / `CGRequestScreenCaptureAccess` behavior on an **actual Intel macOS 13 Ventura machine** as well as Apple Silicon before claiming support.
3. **Independent Media Pipelines & QoS**:
   - **Program / DAW Audio**: Frozen C ABI v1.0 stereo PCM (`44.1 / 48 kHz`, `16 / 24-bit`) + future QUIC `MediaSink` / `SessionSource` adapter (`PCM Exact` / `Hybrid PCM+FEC` / `Opus`).
   - **Talkback Voice**: Separate capture/playback voice channel with independent mute/solo/gain and optional echo suppression isolated from Program/DAW audio.
   - **Participant Cameras**: Separate lowest-priority video track (`360p @ 15 fps` default, `720p @ 30 fps` opt-in); transport congestion controller drops camera fps/bitrate first, pauses camera receive when `Hide cameras` or fullscreen-without-PIP is active, and never starves DAW audio or remote control.
4. **Privacy & OS Permission Lifecycle**:
   - Launch with zero mic, camera, screen, or accessibility handles opened.
   - Trigger OS consent prompts only on explicit user action (`Enable Camera`, `Enable Talkback`, `Start Sharing`, `Allow Remote Control`).
   - Handle `Denied` / `Revoked` OS permission states cleanly with non-blocking inline status and direct link/hint to OS privacy settings.
5. **Windows Audio Driver Scope (Honest Limits)**:
   - Continue using verified **WASAPI Shared/Event** (plus documenting **FlexASIO** for multi-client DAW routing).
   - **Do not promise native ASIO yet**; keep native ASIO explicitly deferred to a future phase due to single-client exclusive locking and Steinberg SDK licensing/isolation requirements.
