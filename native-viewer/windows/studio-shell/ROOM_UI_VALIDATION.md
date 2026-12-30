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

**Current CI blocker (30 December 2026):** the fork's [Actions page](https://github.com/CatKeks/tailremote/actions?query=branch%3Anative-studio-room-media-first-ui) reports that workflows are not currently being run due to the scale of GitHub Actions usage. A repository maintainer must re-enable them. No Windows workflow run or screenshot artifact has been generated for this branch. Existing successful earlier runs are not evidence for the new UI.

## Not verified

Live room transport, real microphones/cameras, ASIO capture, audio device routing,
Windows graphics capture and actual remote control remain separate integration work.
The explicit screen picker and audio dropdown select local preferences only.
No physical PC or Mac was accessed, no camera/microphone/desktop was opened for
capture, and no DAW recording was implemented.
