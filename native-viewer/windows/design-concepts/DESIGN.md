# TailRemote Native Studio — Design System Draft (`DESIGN.md`)

> **Status**: Design-first exploration draft on branch `native-studio-design-concepts` (branched from `ec68385`).  
> **Scope**: Visual language, layout hierarchy, component states, and `1280×800` static concept mockups across **three genuinely distinct directions**. No production Rust, C++ viewer, C ABI v1.0 DLL, or transport boundary code was modified.  
> **Decision Gate**: Present all 3 directions and rendered PNG mockups to Viktor for direction approval **before** implementing any Rust/Win32 UI changes.

---

## 1. Installed Design Skill & Consulted References

### Installed Project-Local Skill
- **`ui-ux-pro-max`** installed into [`.agents/skills/ui-ux-pro-max/`](../../../.agents/skills/ui-ux-pro-max/SKILL.md) (Antigravity / Generic Agent standard layout per upstream `src/ui-ux-pro-max/templates/platforms/agent.json`).
  - **Source**: `https://github.com/nextlevelbuilder/ui-ux-pro-max-skill` @ commit `c5bf3c9af7498dd38ffc0cf74b3c244208d42ea6` (MIT License preserved in [`.agents/skills/ui-ux-pro-max/LICENSE`](../../../.agents/skills/ui-ux-pro-max/LICENSE)).
  - **Audit & Safety**: Selective manual copy of audited text/CSV/stdlib-Python files only; zero external installers or global packages executed.
  - **Applied Guidance**:
    - `ux-guidelines.csv` (`Focus States`, `Modal Dialog Focus`, `Focus Appearance`, `Compact Control Semantics`, `Focus Not Obscured`): mandatory 2px visible focus rings (`≥ 3:1` contrast), Escape dismissal, focus return to opener, semantic button roles.
    - `styles.csv` (`minimalism-and-swiss-style`): disciplined negative space, crisp structural grid, single restrained accent, zero decorative gradients or neon.
    - `stacks/winui.csv`: surface-lifetime separation (calm opaque/Mica-like root windows vs elevated floating flyouts/dialogs), semantic theme tokens rather than ad-hoc hex values.
    - `references/pro-rules.md`: vector-only SVG icons with uniform `1.5px` stroke (zero emoji icons), `≥ 4.5:1` dark-mode body text contrast, stable hover/press states with zero layout shift, `4/8px` spacing rhythm.

### Reference Library (NOT Installed as a Skill)
- **`21ar/open-ui`** (`https://github.com/21ar/open-ui` @ commit `0893fb620189901d166da397217be5c59f8223b1`, MIT License) — curated real-world UI interaction & `DESIGN.md` collection, used strictly as reference material (not a skill):
  - **Linear** (`guides/apps/linear-af502f2b/DESIGN.md`, OpenUI `2317348407`, `#151517` / `#28282B` / `#F5F5F5`): restrained dark surface stepping, contextual drawers/pickers that settle without layout jumps.
  - **Cursor** (`guides/apps/cursor-2239943c/DESIGN.md`, `#13110D` / `#181611` / `#F5F5F3`): deep warm obsidian dark canvas with high-craft typographic hierarchy and static reduced-motion fallbacks.
  - **Nothing X** (`guides/apps/nothing-x-a1b53132/DESIGN.md`, OpenUI `2705696907`, `#0E0E10` / `#D2D2D4` / `#D71921`): crisp pressed/released states, label+shape pairing alongside color, minimal technical precision.
  - **Endel** (`guides/apps/endel-e9e5e392/DESIGN.md`, OpenUI `2988193790`, `#0B0B0B` / `#FFFFFF`): calm audio-product atmosphere, unhurried dark surfaces without dashboard clutter.
  - **1Password** (`guides/apps/1password-08bc4be4/DESIGN.md`, OpenUI `2251575870`, `#0F0C10` / `#151317` / `#29282C`) & **Slack** (`guides/apps/slack-430b38bf/DESIGN.md`, OpenUI `2829375922`): compact morphing pills, clean floating overlays, clear numeric readouts.
  - **Open UI `AI.md` Interaction Checks**: explicit resting/hover/pressed/cancelled/focus states, text-wrapping bounds at narrow widths (`1024×768` & `150% DPI`), keyboard alternatives for every slider/toggle, and reduced-motion static states.

### Functional Workflow Reference (Non-Visual)
- **Muse Sessions UX Logic** (workflow sequencing only — zero copying of Muse or Cubase graphics, logos, or layout pixels): clean Home entry -> Preflight audio/device check -> maximized shared-screen Session with compact toolbar & on-demand Mixer -> separate Invite & Settings dialogs.

---

## 2. Core UX Principles Shared Across All 3 Directions

1. **Home without Empty Boxes or Fake Rooms**:
   - Eliminate the rejected v2 giant empty `Recent Sessions & Discovered Devices` rectangle.
   - Present only two real actions (**Host / Create Session** and **Join via Link or Code**), a quiet single-line empty recent indicator (or honest hardware readiness strip in Direction B), and a discreet, explicitly marked **Local Demo (Offline FFI)** entry.
   - Zero hardcoded rooms, DAW versions, fake presets, or fake live badges.
2. **Session Maximizes Remote Shared Screen**:
   - `≥ 90%` of the `1280×800` client area belongs to the embedded native child video `HWND` (shown in concepts via an original abstract workspace marked `CONCEPT PREVIEW · ABSTRACT WORKSPACE`).
   - Minimal status HUD by default (`format · FPS`), with detailed FFI timings hidden behind an explicit `Stats` (`Ctrl+D`) toggle.
   - Compact toolbar with uniform `1.5px` monochrome vector icons (`Share`, separate `Mic / Talkback`, `Camera`, `Mixer`, `Invite`, `Settings`, `End`).
   - On-demand compact Mixer (no permanent bottom mixer bar) with `Program / DAW Audio` and `Talkback Mic` strictly separated.
3. **Host-Driven Auto-Applied Audio Spec in Preflight & Invite**:
   - **Host Preflight** selects **Audio Transport Mode** (`PCM Exact` / `Hybrid PCM+FEC` / `Opus`), **Sample Rate** (`44.1 / 48 kHz`), and **Bit Depth** (`16 / 24-bit`) **before** starting the session.
   - **Auto-Applied on Guest Join**: when a guest joins via invite, the Host's chosen audio format engages automatically — **no manual `Start PCM` or `Retry PCM` buttons**.
   - **Separate Talkback Channel with Consent & Mute**: `Talkback Mic` is an independent channel, muted/off by default until explicit user consent, cleanly isolated from `Program / DAW Audio`.
   - **Guest Local Setup**: guests only select their local **Speaker Output** and local **Talkback Mic**; stream audio spec is inherited automatically from the Host.
4. **Settings v2 Structure Retained & Visually Elevated**:
   - Keep the left navigation rail (`Audio`, `Video`, `Network`, `Permissions`), structured right content pane, and `Apply & Restart` / `Close` footer that Viktor approved functionally — rebuilt with refined typography, surface elevation, segmented controls, and zero text truncation.
5. **Prestigious Audio Product Restraint**:
   - Zero neon glow, zero gradient marketing cards, zero decorative hero banners, zero emoji icons, zero fake `Live / RTT / Connected` telemetry.

---

## 3. Comparison of the Three Visual Directions

| Dimension | Direction A — **Console Graphite** *(Recommended)* | Direction B — **Studio Glass** | Direction C — **Precision Mono** |
|---|---|---|---|
| **Character** | Restrained pro DAW & studio hardware console | Modern native macOS / Windows 11 collaboration app | Minimal high-contrast Swiss / Braun audio utility |
| **Primary Inspiration** | Linear + Cursor obsidian surfaces + mastering console restraint | Apple Pro Apps + Win11 Mica/Fluent + Slack floating pills + 1Password | Nothing X + Endel + `ui-ux-pro-max` Swiss Minimalism |
| **Canvas / Surface / Elevated** | `#0F1012` / `#16181C` / `#1E2127` | `#13151A` / `#1C1F26` / `#242833` | `#0A0B0D` / `#121417` / `#1A1D22` |
| **Primary Accent** | Muted Studio Teal `#2EC4B6` (ink `#071716`) | Native Collaboration Blue `#4F8BFF` (ink `#FFFFFF`) | High-Contrast Ivory `#F4F5F7` (ink `#0A0B0D`) + Signal Emerald `#10B981` |
| **Corner Radii** | Panels `8px`, controls `6px`, pills `999px` | Panels `14px`, controls `10px`, floating dock `999px` | Panels `4px`, controls `3px`, strict flat geometry |
| **Elevation / Borders** | Subtle `1px` `rgba(255,255,255,0.07)` + recessed meter troughs | Soft ambient shadow `0 12px 32px rgba(0,0,0,0.38)` + translucent-feel pills | Zero shadows; crisp `1px solid #262930` architectural rules |
| **Home Composition** | Centered precision launch console + single-line quiet recent strip + bottom Local Demo utility bar | Asymmetric two-pane welcome (action cards left + honest Studio Readiness strip right) | Swiss architectural numbered command rows (`01 HOST`, `02 JOIN`) + flat bottom status rail |
| **Session Chrome & Mixer** | Slim `34px` top bar + floating `52px` compact dock + docked `280px` horizontal-row Mixer drawer | Edge-to-edge stage with floating corner pills + frosted pill dock + floating rounded Mixer popover card | Razor-thin `28px` telemetry header + `40px` flat full-width bar + tall `256px` **vertical channel-strip** Mixer |
| **Win32 + macOS Native Fit** | **Highest**: renders razor-sharp in Direct2D/GDI/Metal with zero blur-perf risk on old Intel Mac | High: looks ultra-modern on Win11 & macOS, requires clean alpha/shadow compositing | Very High: lightest GPU/CPU footprint, extremely crisp on 1280×800 & 150% DPI |

---

## 4. Detailed Design Tokens & Specifications

### Direction A — Console Graphite *(Strongest Recommended Direction)*
- **Color Palette**:
  - `--bg-canvas`: `#0F1012` · `--bg-chrome`: `#131518` · `--bg-surface`: `#16181C` · `--bg-elevated`: `#1E2127` · `--bg-recessed`: `#0B0C0E`
  - `--border-subtle`: `rgba(255, 255, 255, 0.07)` · `--border-strong`: `rgba(255, 255, 255, 0.14)` · `--border-focus`: `#5EEAD4`
  - `--text-primary`: `#F1F3F5` (`16.2:1` on `#0F1012`) · `--text-secondary`: `#9CA3AF` (`7.1:1`) · `--text-muted`: `#6E7684` (`4.55:1`) · `--text-disabled`: `#4E5563`
  - `--accent-primary`: `#2EC4B6` · `--accent-hover`: `#3AD1C3` · `--accent-pressed`: `#24A89B` · `--accent-ink`: `#061615` (`9.6:1`)
  - `--accent-tint-bg`: `rgba(46, 196, 182, 0.13)` · `--accent-tint-border`: `rgba(46, 196, 182, 0.40)` · `--accent-tint-fg`: `#67E8DC`
  - `--meter-nominal`: `#34D399` · `--meter-warm`: `#F59E0B` · `--meter-clip`: `#EF4444`
  - `--danger-bg`: `rgba(239, 68, 68, 0.14)` · `--danger-border`: `rgba(239, 68, 68, 0.42)` · `--danger-fg`: `#FCA5A5`
  - `--concept-bg`: `rgba(245, 158, 11, 0.11)` · `--concept-border`: `rgba(245, 158, 11, 0.34)` · `--concept-fg`: `#FCD34D`
- **Typography**:
  - UI Sans: `"Segoe UI Variable Text", "Segoe UI", -apple-system, "SF Pro Text", sans-serif`
  - Technical / Meters / Links: `"JetBrains Mono", "Cascadia Mono", "Consolas", monospace` with `font-variant-numeric: tabular-nums`
  - Scale (at 100% DPI): Display `22px / 600 / -0.02em`, Title `16px / 600 / -0.01em`, Section `13px / 600`, Body `13px / 400 / 1.45`, Label `12px / 500`, Micro/Badge `11px / 500 / +0.04em`.
- **Spacing & Geometry**:
  - Base rhythm: `4 / 8 / 12 / 16 / 20 / 24 / 32px`
  - Radii: Modal/Card `10px`, Panel `8px`, Button/Input `6px`, Segmented item `5px`, Meter track `3px`, Status pill `999px`
  - Icons: `16px` standard (`18px` toolbar), uniform `1.5px` stroke, round caps/joins (Lucide geometry, pure inline SVG).

### Direction B — Studio Glass
- **Color Palette**:
  - `--bg-canvas`: `#13151A` · `--bg-surface`: `#1C1F26` · `--bg-elevated`: `#242833` · `--bg-dock`: `rgba(28, 31, 38, 0.92)`
  - `--border-subtle`: `rgba(255, 255, 255, 0.08)` · `--border-strong`: `rgba(255, 255, 255, 0.16)` · `--border-focus`: `#7AA8FF`
  - `--text-primary`: `#F5F7FA` (`16.0:1`) · `--text-secondary`: `#A4ACB9` (`7.8:1`) · `--text-muted`: `#747D8E` (`4.6:1`)
  - `--accent-primary`: `#4F8BFF` · `--accent-hover`: `#669BFF` · `--accent-pressed`: `#3B77EB` · `--accent-ink`: `#FFFFFF` (`4.7:1` on `#3B77EB` / `#08142B` on bright tint)
  - `--meter-nominal`: `#30D158` · `--meter-warm`: `#FFD60A` · `--meter-clip`: `#FF453A`
- **Typography & Geometry**:
  - UI Sans: `"Segoe UI Variable Display", "SF Pro Display", "Segoe UI", sans-serif` — slightly airier tracking (`+0.005em` body, `1.5` line-height), softer radii (`14px` cards, `10px` inputs/buttons, `999px` floating pills).

### Direction C — Precision Mono
- **Color Palette**:
  - `--bg-canvas`: `#0A0B0D` · `--bg-surface`: `#121417` · `--bg-elevated`: `#1A1D22` · `--bg-recessed`: `#060708`
  - `--border-subtle`: `#22252C` · `--border-strong`: `#343944` · `--border-focus`: `#F4F5F7`
  - `--text-primary`: `#F4F5F7` (`18.1:1`) · `--text-secondary`: `#A1A6B0` (`8.1:1`) · `--text-muted`: `#717784` (`4.55:1`)
  - `--accent-primary`: `#F4F5F7` (ink `#0A0B0D`, `18.1:1`) · `--signal-emerald`: `#10B981` · `--signal-amber`: `#F59E0B` · `--signal-red`: `#E53935`
- **Typography & Geometry**:
  - Paired geometric sans + crisp uppercase monospace headers (`10px / 600 / +0.09em`), tight `4px / 3px` radii, zero drop shadows, strict `1px` structural gridlines.

---

## 5. Component State Matrix & Accessibility Rules

| State | Visual Treatment (All Directions) | Keyboard & Semantics |
|---|---|---|
| **Default** | Tokenized surface + subtle hairline border; icons paired with clear visible labels or tooltips | Native button / radio / slider / dialog role |
| **Hover** | Subtle surface step (`+4–6%` luminance) & border strengthen (`150ms ease-out`), **zero layout shift** | `cursor: pointer`, no hover-only hidden critical actions |
| **Active / Pressed** | Tinted accent surface + crisp accent border + `1px` luminance deepen (`80ms`), `aria-pressed="true"` | Visual state never relies on color alone (always paired with icon/label/dot) |
| **Keyboard Focus** | Unobscured `2px` high-contrast outer focus ring (`2px` offset, `≥ 3:1` against adjacent surface) | Full `Tab` / `Shift+Tab` / `Arrow` / `Enter` / `Space` / `Esc` traversal; modal focus trap + return on close |
| **Disabled / Offline** | `45%` foreground emphasis, muted border, explicit honest copy (`Offline`, `Consent required`, `No capture`), non-interactive | Never pretends to work; zero silent no-op clicks |
| **Concept / Demo Badge** | Subtle low-saturation amber pill (`CONCEPT · OFFLINE` / `LOCAL DEMO`) — visually distinct from live signal emerald/teal | Clearly communicates offline/synthetic status without alarming error red |
| **DPI & Window Matrix** | Verified layout math for `1280×800`, `1200×700`, `1024×768` at `100%`, `125%`, and `150%` DPI | Zero horizontal overflow, zero clipped text (`DT_WORDBREAK` / multi-line wrapping), reduced-motion static states |

---

## 6. Rendered `1280×800` Concept Mockups

All mockups are rendered at native `1280×800` PNG from standalone HTML/CSS/SVG sources in [`html/`](html/) via [`render_mockups.py`](render_mockups.py):

### Direction A — Console Graphite *(Recommended)*
- **Home**: [`renders/direction-a-home.png`](renders/direction-a-home.png)
- **Session (Maximized Stage + Compact Dock + On-Demand Mixer)**: [`renders/direction-a-session.png`](renders/direction-a-session.png)
- **Preflight (Host Audio Format Auto-Applied + Separate Talkback Consent)**: [`renders/direction-a-preflight.png`](renders/direction-a-preflight.png)
- **Invite (Offline Concept Preview + Auto-Synced Audio Spec)**: [`renders/direction-a-invite.png`](renders/direction-a-invite.png)
- **Settings (v2 Structure Visually Elevated)**: [`renders/direction-a-settings.png`](renders/direction-a-settings.png)

### Direction B — Studio Glass
- **Home**: [`renders/direction-b-home.png`](renders/direction-b-home.png)
- **Session**: [`renders/direction-b-session.png`](renders/direction-b-session.png)

### Direction C — Precision Mono
- **Home**: [`renders/direction-c-home.png`](renders/direction-c-home.png)
- **Session**: [`renders/direction-c-session.png`](renders/direction-c-session.png)

---

## 7. Provisional Direction Selection & Extended Exploration

- **Provisional Direction Selected by Viktor**: **Direction B — Studio Glass** (`renders/direction-b-session.png` — floating controls & popover mixer).
- **Extended Interaction & Technical Specification**: See **[`STUDIO_GLASS_SPEC.md`](STUDIO_GLASS_SPEC.md)** for the full extended Direction B scenarios (shared DAW + compact camera tiles + `View` dropdown, Fullscreen with opt-in draggable camera PIP vs clean Fullscreen without cameras, `1024×768` Compact always-on-top floating panel, Screen Share picker with Entire Display vs Application Window & floating VST/Remote Control guardrails, Host/Guest Preflight, Settings Audio + Video & Cameras, stream QoS priority, and Windows WGC/DXGI + macOS Ventura 13 `ScreenCaptureKit` technical requirements).
- All original A, B, and C mockups above remain preserved untouched for side-by-side comparison.
- **Next Step**: Review the 8 extended Direction B PNGs and `STUDIO_GLASS_SPEC.md`; begin native Rust/Win32 implementation only after final visual approval.
