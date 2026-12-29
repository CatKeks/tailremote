# TailRemote Native Windows x64 Viewer Prototype & C ABI / Rust FFI Module

Isolated native C++17 Windows 10/11 x64 media viewer and versioned C ABI DLL (`tailremote_native_viewer.dll`) for direct FFI integration with a future shared Rust client (no Electron, no WebView, no network sockets/ports). Licensed under **GNU AGPL-3.0** (see repository root [LICENSE](../../LICENSE) and [THIRD_PARTY_LICENSES.md](../../THIRD_PARTY_LICENSES.md)).

## Architecture & Scope

- **Versioned C ABI / FFI Boundary** (`include/tailremote_viewer/viewer_c_abi.h`, `src/viewer_c_abi.cpp` -> `tailremote_native_viewer.dll` + `.lib`):
  - Pure C99/C11 header with zero C++ or `<windows.h>` types exposed.
  - Opaque handle (`TRV_ViewerHandle*`), ABI version check (`TRV_ABI_VERSION = 0x00010000`, major mismatch -> `TRV_STATUS_ABI_MISMATCH`), explicit `struct_size` validation on every config/submit/metrics struct, fixed-width types and fixed-size UTF-8 arrays (zero cross-allocator heap frees).
  - Explicit signed 32-bit `TRV_Status` return codes including backpressure (`TRV_STATUS_QUEUE_FULL` under `TRV_OVERFLOW_REJECT_NEWEST`, `TRV_STATUS_OK_EVICTED_OLDEST` under `TRV_OVERFLOW_DROP_OLDEST`).
  - Full exception barrier: every `extern "C"` entrypoint catches all C++ exceptions internally and maps them to `TRV_STATUS_OUT_OF_MEMORY` / `TRV_STATUS_INTERNAL_ERROR`.
  - Clean lifecycle: `create` -> `configure_video` / `configure_audio` -> `start` -> `pump` / `submit_*` / `notify_*_eos` / `get_metrics` -> `stop` (idempotent, supports reconfigure & restart on the same handle) -> `destroy`.
  - Optional test-only helper header (`include/tailremote_viewer/viewer_synthetic_c_abi.h`) kept separate from the production ABI header.
- **Zero-Dependency Rust FFI Smoke Harness** (`rust-ffi-smoke/` -> `tailremote-rust-ffi-smoke.exe`):
  - Demonstrates `#[repr(C)]` bindings and a safe RAII Rust wrapper (`NativeViewer` + thread-safe `MediaSubmitter`) linking directly against `tailremote_native_viewer.dll` with zero external crates.
- **Native Win32 Window + D3D11 Renderer** (`src/viewer_window.*`, `src/d3d11_renderer.*`):
  - Simple Win32 window (or optional caller-owned `external_hwnd`) with DXGI `FLIP_DISCARD` swap chain (`B8G8R8A8_UNORM`), `ID3D11VideoProcessor` hardware NV12 -> BGRA blitting & letterboxing, CPU NV12 -> BGRA fallback, and `--headless` offscreen D3D11 mode.
- **Media Foundation H.264 Decoder (D3D11 HW + SW Fallback)** (`src/mf_h264_decoder.*`):
  - Synchronous H.264 MFT (`CLSID_CMSH264DecoderMFT` / `MFTEnumEx`) with `IMFDXGIDeviceManager` + `IMFDXGIBuffer` zero-copy GPU output (copied out of the MFT DXVA surface pool), automatic CPU NV12 fallback, and explicit `--decode-mode software`.
- **WASAPI Shared / Event-Driven Audio Output** (`src/wasapi_audio_output.*`, `src/pcm_converter.*`, `src/audio_ring_buffer.h`):
  - Stereo (`2ch`) PCM **16-bit (`S16LE`)**, **24-bit packed (`S24LE`)**, and **24-in-32 (`S24In32Le`)** at **44.1 kHz** and **48 kHz**.
  - `AUDCLNT_SHAREMODE_SHARED | AUDCLNT_STREAMFLAGS_EVENTCALLBACK` with `AUTOCONVERTPCM` + mix-format/linear-SRC fallback, `Pro Audio` MMCSS thread, and phase-separated underruns (`startup`, `steady_state`, `drain`, plus exact total sum).
- **Bounded Queues & Separated A/V Timing** (`src/bounded_queue.h`, `src/media_clock.h`):
  - Independent video and audio timelines (`SeparatedAvClocks`) with passive `av_clock_delta_us` observation and configurable queue overflow behavior (`DropOldest` vs `RejectNewest`).

## C ABI Ownership & Threading Contract (Summary)

Full contract is documented in `include/tailremote_viewer/viewer_c_abi.h`:

1. **Memory ownership**:
   - `TRV_VideoAccessUnit.data`, `TRV_AudioPacket.data`, and `window_title_utf8` are **caller-owned** and copied synchronously before the call returns. Callers may immediately reuse or free buffers.
   - `TRV_Metrics` and `trv_viewer_get_last_error` write into **caller-allocated** memory with fixed-size NUL-terminated UTF-8 strings.
   - Callback strings (`reason_utf8`, `message_utf8`) are valid only during the callback invocation; `user_data` must outlive `trv_viewer_stop` / `trv_viewer_destroy`.
2. **UI thread affinity**:
   - In windowed mode (DLL-owned Win32 `HWND`), `trv_viewer_start`, `trv_viewer_pump`, `trv_viewer_resize`, `trv_viewer_set_window_title`, `trv_viewer_stop`, and `trv_viewer_destroy` **must** run on the same OS thread (the UI thread). Cross-thread calls to `trv_viewer_pump`/`trv_viewer_resize`/`trv_viewer_stop` return `TRV_STATUS_WRONG_THREAD`.
3. **Thread-safe media plane**:
   - `trv_viewer_submit_video_au`, `trv_viewer_submit_audio_pcm`, `trv_viewer_notify_video_eos`, `trv_viewer_notify_audio_eos`, `trv_viewer_is_drained`, `trv_viewer_get_metrics`, and `trv_viewer_get_last_error` are **thread-safe** and may be called concurrently from Rust transport worker threads.
   - Callbacks (`on_request_keyframe`, `on_diagnostic_log`) may fire on internal worker threads, must not block, and must not call `trv_viewer_stop`/`trv_viewer_destroy` re-entrantly. `trv_viewer_stop` joins all internal threads before returning.

## Build & Test Commands (Windows x64, MSVC + CMake + Rust)

```powershell
# Configure and build DLL, CLI benchmark, C++ tests, and pure C11 ABI tests
cmake -S native-viewer/windows -B build-native-viewer -G "Visual Studio 17 2022" -A x64 -DTAILREMOTE_VIEWER_BUILD_TESTS=ON
cmake --build build-native-viewer --config Release --parallel
ctest --test-dir build-native-viewer -C Release --output-on-failure

# Build and run zero-dependency Rust FFI smoke harness against tailremote_native_viewer.dll
$env:TRV_LIB_DIR = (Resolve-Path "build-native-viewer\Release").Path
$env:PATH = "$env:TRV_LIB_DIR;$env:PATH"
cargo build --release --manifest-path native-viewer\windows\rust-ffi-smoke\Cargo.toml
.\native-viewer\windows\rust-ffi-smoke\target\release\tailremote-rust-ffi-smoke.exe
```

## Running Portable Artifact Locally (Physical Windows 10/11 PC)

```powershell
# Existing 4-case CLI physical benchmark (RTX GPU + WASAPI 44.1/48 kHz 16/24-bit, HW & SW decode)
.\run-local-benchmark.ps1

# Pure C11 ABI verification suite against tailremote_native_viewer.dll
.\tailremote-c-abi-tests.exe

# Rust FFI smoke harness (default: CI/WARP mode; --physical: real GPU + WASAPI via DLL FFI)
.\tailremote-rust-ffi-smoke.exe
.\tailremote-rust-ffi-smoke.exe --physical
```

## Verification Status & Limitations

| Check | Status | Notes |
|---|---|---|
| Local MSVC/Rust compile on authoring PC | **Not run (blocker)** | Authoring PC intentionally kept clean without VS/SDK/CMake/Rust installed. |
| GitHub Actions `windows-2022` MSVC x64 + CTest (C++ & C11 ABI) + Rust FFI smoke + CLI smoke + ZIP/SHA256 | **Automated via `.github/workflows/native-windows-viewer-antigravity.yml`** | Runs only on branch `native-windows-viewer-antigravity`; `physical_hw_verified: false` on CI runner. |
| Physical windowed CLI benchmark on RTX 3090 + WASAPI Steinberg UR12 (`1543a801`) | **Verified (4/4 exit 0, `physical_hw_verified: true`)** | 240/240 frames @ 720p60, HW decode p50 0.20–0.21 ms, windowed render p50 0.06–0.07 ms, 0 steady-state audio underruns (1 startup, 1 drain). |
| Physical RTX 3090 + WASAPI run via Rust FFI DLL (`tailremote-rust-ffi-smoke.exe --physical`) | **Pending local re-run** | Download updated portable ZIP and run `.\tailremote-rust-ffi-smoke.exe --physical` alongside `.\run-local-benchmark.ps1`. |
| Network transport, QUIC, auth, remote input, macOS, full UI | **Out of scope** | Handled independently; zero sockets/ports opened in this module. |
| External caller-owned `external_hwnd` embedding | **Implemented, not yet exercised by a host UI framework** | DLL-owned `HWND` path is tested in C++, C11 ABI, and Rust FFI harnesses; `external_hwnd` expects caller to drive its own Win32 message loop and call `trv_viewer_resize` on `WM_SIZE`. |
