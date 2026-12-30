# Native Studio room validation

Scope: isolated `native-studio-room-media-first-ui` branch, based on the verified
Antigravity shell baseline `ec683855e16e19f76f0e2877bf77dd251e29a573`.
Implementation tree at `4db817c55a83c0a201ae516ad326ce1a71b369a9`.

## Independent cloud checks

- Rust 1.85.1 official compiler, Linux std and Windows MSVC target std tarballs
  verified against official SHA-256 files; installed only in a temporary test
  directory.
- `rustc --edition=2021 --test studio-ui-core/src/lib.rs`: **11 passed, 0 failed**.
  Layout tests exercise 288 room layout combinations (3 viewports, 3 DPI scales,
  Focus/Gallery, 0–3 camera slots, collapsed/expanded sidebar, normal/fullscreen).
- Compiled `studio_ui_core` rlib and the full `studio-shell-win32/src/main.rs`
  metadata with `--target x86_64-pc-windows-msvc`: **passed** without compiler
  errors. This verifies type checking for the Windows target, not physical runtime.
- Git diff whitespace check passed.

## Windows CI

Dedicated `.github/workflows/native-studio-room-media-first-ui.yml` builds the
existing native H.264 viewer/C ABI and Rust shell, exercises existing regressions,
opens actual native preflight/device-menu/gallery hit targets, verifies unchanged
decoder-child geometry while the menu is open, and checks that remote fixture
streams cannot expose local hardware selectors. CI screenshots are exact window
captures: 1280 × 800 at runner DPI plus 1024 × 768 with explicit simulated 125%
and 150% layout scaling. CI-only participant placeholders are labeled fixtures;
the interactive offline shell never fabricates participant cameras or rooms.

**CI re-test (30 December 2026): SUCCESS.** The maintainer re-enabled fork Actions after the previous usage-related pause. [Run 52701969523](https://github.com/CatKeks/tailremote/actions/runs/52701969523) tested exact commit `50aa79b01b30d3cc5a54c6ba4371808a1b219ed8`, job `163103313984`: all steps green. CTest 2/2; Rust UI-core 11/11; native MSVC shell and Rust FFI smoke; native HWND integration and settings restart; compact layout-scale checks; CLI regression. 1280x800 run rendered 25/21 video frames and 41,280/28,665 audio frames in the two passes. Compact 125% rendered 29/25 video and 45,600/35,721 audio frames; compact 150% rendered 29/24 video and 45,600/33,075 audio frames. All 12 actual screenshot PNGs passed independent nonblank verification. The local synthetic H.264 color bars and camera-off fixtures are expected; they are not DAW or camera capture.

Artifact: [portable Windows x64 ZIP and screenshots, 18219169712](https://github.com/CatKeks/tailremote/actions/runs/52701969523/artifacts/18219169712). Verified outer SHA-256 `d6833dca752aaded4daf01fba9338ab13078ef415b89b3a7e1bb13288ac6668a`; inner portable ZIP `0401f5a65f6a712883420138191c96946911d2b59a43df18b3999cec81de0961`. Gallery and source dropdown screenshots visually inspected, including compact simulated 150% DPI. This is native runner evidence, not proof of physical audio, webcam, monitor DPI or real DAW integration.

## Not verified

Live room transport, real microphones/cameras, ASIO capture, audio device routing,
Windows graphics capture and actual remote control remain separate integration work.
The explicit screen picker and audio dropdown select local preferences only.
No physical PC or Mac was accessed, no camera/microphone/desktop was opened for
capture, and no DAW recording was implemented.


## Icon and readability polish

Final [Windows run 52703887130](https://github.com/CatKeks/tailremote/actions/runs/52703887130)
at checked commit `d3cc154e9f42e892940b65ab7413ce224381460a`, job
`163109565810`: all steps green. Original 19 glyphs are authored in a 24×24
resolution-independent grid and rendered with native GDI+ round line caps/joins
and antialiasing. No third-party icon assets or icon font. Main toolbar icon
size 16→23 logical pixels, source/mute/solo 13→18. Native grayscale font
antialiasing and adjusted 20/15/14/12 heading/subheading/body/caption metrics.

- Local Rust unit tests **12/12**, including geometry bounds test; Windows MSVC
  metadata compile passed before pushing. Actual Windows CTest 2/2, Rust 12/12,
  external-HWND interaction checks and 12 screenshot captures all passed.
- Native CI independently checks six icon crops at 100%, 125%, 150% layout scale:
  **18/18** visibility, contrast and partial-coverage edge checks passed. Old
  screenshot pixels showed zero antialiased edge pixels in every one of the
  18 corresponding glyph crops. Revised edge counts: 45–207 per icon.
- Visually inspected actual gallery and dropdown at normal and compact scales.
  Comparison comes from the same crop coordinates in original and revised
  Windows CI screenshots at equal 2x nearest-neighbor magnification, no retouch.
- [Artifact 18222055065](https://github.com/CatKeks/tailremote/actions/runs/52703887130/artifacts/18222055065)
  verified outer archive SHA-256 `3ac9ad09e8c5a54cb2946095784b826b6224ba3aed80d7d953117c24cde5ad0f`
  and inner portable ZIP `282931cc6a5e0845f70785502d5f1e4409a4240b1adae9d7cb07d4b7b6b00b4d`.
- Initial polish run 52703596713 rendered screenshots successfully but failed
  the new PowerShell check script before executing it (interpolation syntax).
  Final rerun corrected only that harness syntax and verified all checks.

Native runtime demonstration remains synthetic and must not be interpreted as
actual DAW/camera or physical-device integration.
