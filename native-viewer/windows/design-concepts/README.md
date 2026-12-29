# TailRemote Studio — Design Concepts (`1280×800`)

Design-first visual exploration for the native TailRemote Studio desktop shell on branch `native-studio-design-concepts`.

- Full specification, tokens, Open UI & `ui-ux-pro-max` references, and component states: **[`DESIGN.md`](DESIGN.md)**
- Static HTML/CSS/SVG concept sources: [`html/`](html/)
- Rendered `1280×800` PNG mockups: [`renders/`](renders/)

## Mockup Gallery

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
