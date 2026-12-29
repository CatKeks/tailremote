# TailRemote Studio — Design Concepts (`1280×800`)

Design-first visual exploration for the native TailRemote Studio desktop shell on branch `native-studio-design-concepts`.

- Full specification, tokens, Open UI & `ui-ux-pro-max` references, and component states: **[`DESIGN.md`](DESIGN.md)**
- Provisional Direction B (`Studio Glass`) extended camera, screen-sharing, compact panel, preflight, settings & technical roadmap spec: **[`STUDIO_GLASS_SPEC.md`](STUDIO_GLASS_SPEC.md)**
- Static HTML/CSS/SVG concept sources: [`html/`](html/)
- Rendered PNG mockups: [`renders/`](renders/)

## Extended Direction B (`Studio Glass`) Scenarios (Preserving Original A/B/C)

| Scenario | Resolution | Rendered PNG |
|---|---|---|
| Session + Shared DAW + 3 Compact Camera Tiles + Open `View` Menu | `1280×800` | [`direction-b-ext-session-cameras.png`](renders/direction-b-ext-session-cameras.png) |
| Fullscreen + Optional Opt-In Draggable / Pinned Camera PIP | `1280×800` | [`direction-b-ext-fullscreen-pip.png`](renders/direction-b-ext-fullscreen-pip.png) |
| Pure Fullscreen Without Cameras | `1280×800` | [`direction-b-ext-fullscreen-clean.png`](renders/direction-b-ext-fullscreen-clean.png) |
| Compact / Collapsed Always-on-Top Floating Panel Over Host DAW | `1024×768` | [`direction-b-ext-compact-1024x768.png`](renders/direction-b-ext-compact-1024x768.png) |
| Screen Share Picker (`Entire Display` vs `Application Window`, VST & Remote Control Guardrails) | `1280×800` | [`direction-b-ext-share-picker.png`](renders/direction-b-ext-share-picker.png) |
| Preflight (Host/Guest Flow, Camera Off/360p-720p, Separate Talkback, WASAPI/FlexASIO, Auto-Applied Format) | `1280×800` | [`direction-b-ext-preflight.png`](renders/direction-b-ext-preflight.png) |
| Settings — Audio (v2/A Structure Elevated into Studio Glass B) | `1280×800` | [`direction-b-ext-settings-audio.png`](renders/direction-b-ext-settings-audio.png) |
| Settings — Video & Cameras (`360p/15` vs `720p`, Camera Lowest Priority QoS) | `1280×800` | [`direction-b-ext-settings-video.png`](renders/direction-b-ext-settings-video.png) |

## Original Direction Comparison Gallery (Preserved Untouched)

| Direction | Home (`1280×800`) | Session (`1280×800`) | Extra Screens (`1280×800`) |
|---|---|---|---|
| **A — Console Graphite** *(Recommended)* | [`direction-a-home.png`](renders/direction-a-home.png) | [`direction-a-session.png`](renders/direction-a-session.png) | [`direction-a-preflight.png`](renders/direction-a-preflight.png), [`direction-a-invite.png`](renders/direction-a-invite.png), [`direction-a-settings.png`](renders/direction-a-settings.png) |
| **B — Studio Glass** | [`direction-b-home.png`](renders/direction-b-home.png) | [`direction-b-session.png`](renders/direction-b-session.png) | — |
| **C — Precision Mono** | [`direction-c-home.png`](renders/direction-c-home.png) | [`direction-c-session.png`](renders/direction-c-session.png) | — |

## Re-rendering PNGs Locally (Zero External Packages)

Uses already-installed system Chrome or Microsoft Edge headless + Python 3 stdlib:

```powershell
python native-viewer/windows/design-concepts/render_mockups.py
```

All mockups are strictly offline concept designs: remote screens show an original abstract workspace marked `CONCEPT PREVIEW`, invite links are clearly marked `CONCEPT / OFFLINE`, and zero user screens, microphones, cameras, or network sockets are accessed.
