# TailRemote Native Windows x64 Viewer Prototype

Isolated native C++17 Windows 10/11 x64 viewer prototype (no Electron, no WebView, no network sockets/ports). Licensed under **GNU AGPL-3.0** (see repository root [LICENSE](../../LICENSE) and [THIRD_PARTY_LICENSES.md](../../THIRD_PARTY_LICENSES.md)).

## Architecture & Scope

- **Native Win32 Window + D3D11 Renderer** (`src/viewer_window.*`, `src/d3d11_renderer.*`):
  - Simple Win32 window with DXGI `FLIP_DISCARD` swap chain (`B8G8R8A8_UNORM`) and letterboxed resize handling.
  - Hardware NV12 -> BGRA blitting via `ID3D11VideoProcessor` (`VideoProcessorBlt`) with automatic CPU NV12 -> BGRA fallback.
  - Optional `--headless` offscreen D3D11 render target for non-interactive CI smoke runs.
- **Media Foundation H.264 Decoder with D3D11 HW Path + SW Fallback** (`src/mf_h264_decoder.*`):
  - Uses synchronous Media Foundation H.264 decoder (`CLSID_CMSH264DecoderMFT` / `MFTEnumEx`) with `IMFDXGIDeviceManager` (`MFT_MESSAGE_SET_D3D_MANAGER`) and `IMFDXGIBuffer` zero-copy GPU texture output (copied out of the MFT surface pool to avoid pool starvation).
  - Clean automatic fallback to CPU NV12 software decode if DXVA/D3D11 is unavailable or fails, or via `--decode-mode software`.
  - Always reports the actual observed path (`hardware_d3d11` vs `software_cpu_fallback` vs `unavailable`) and exact fallback reason.
- **WASAPI Shared / Event-Driven Audio Output** (`src/wasapi_audio_output.*`, `src/pcm_converter.*`, `src/audio_ring_buffer.h`):
  - Supports stereo (`2ch`) PCM **16-bit (`S16LE`)**, **24-bit packed (`S24LE`)**, and **24-in-32 (`S24In32Le`)** at **44.1 kHz** and **48 kHz**.
  - Uses `AUDCLNT_SHAREMODE_SHARED | AUDCLNT_STREAMFLAGS_EVENTCALLBACK` with `AUTOCONVERTPCM` and automatic mix-format + software linear resampler fallback if needed.
  - Runs on a dedicated `Pro Audio` MMCSS event-driven thread with bounded stereo ring buffer and explicit underrun event/frame counters.
  - Explicit `--audio-backend null` paced sink exists strictly for headless CI smoke runs and never sets `physical_hw_verified = true`.
- **Bounded Queues, Separated A/V Timing & Honest Telemetry** (`src/bounded_queue.h`, `src/media_clock.h`, `src/audio_ring_buffer.h`):
  - Bounded encoded video queue, bounded decoded video queue, bounded audio packet queue, and bounded audio ring buffer with drop/peak depth counters.
  - Video and audio run on independent `IndependentMediaClock` instances so stalls in one stream never block the other; `av_clock_delta_us` (`video_pts - audio_pts`) is observed passively.
  - Audio underruns are reported as both total (`audio_underrun_events`/`frames`) and explicit phase breakdown (`startup`, `steady_state`, `drain`), so real steady-state playback dropouts are never concealed or conflated with initial prebuffer startup or end-of-stream drain.
- **Clean Transport API** (`include/tailremote_viewer/transport_api.h`):
  - `ITransportConsumer` (`ConfigureVideo`, `ConfigureAudio`, `SubmitVideoAccessUnit`, `SubmitAudioPacket`, `NotifyVideoEndOfStream`, `NotifyAudioEndOfStream`, `GetMetricsSnapshot`) and `ITransportSource` decouple future external network transport implementations from this viewer without opening any ports.
- **Reproducible Local Synthetic Test** (`src/synthetic_generator.*`):
  - Procedural animated NV12 color bars + moving sweep + binary frame counter encoded to H.264 Annex-B via Media Foundation H.264 Encoder MFT (with low-latency mode + full EOS drain so all generated source frames are emitted, plus pure-C++ ITU-T H.264 Baseline `I_PCM` Annex-B fallback).
  - Procedural stereo PCM tone (440 Hz L / 554.37 Hz R at -18 dBFS + subtle 880 Hz 1-second marker) at 44.1/48 kHz, 16/24-bit.

## Build Commands (Windows x64, MSVC + CMake + Windows 10/11 SDK)

```powershell
cmake -S native-viewer/windows -B build-native-viewer -G "Visual Studio 17 2022" -A x64 -DTAILREMOTE_VIEWER_BUILD_TESTS=ON
cmake --build build-native-viewer --config Release --parallel
ctest --test-dir build-native-viewer -C Release --output-on-failure
```

## Running Controlled Synthetic Tests

### Physical Windows 10/11 PC (GPU + WASAPI)

```powershell
# Default: 1280x720 @ 60fps, D3D11 HW decode (auto fallback), WASAPI 48 kHz 24-bit stereo, 4 s
.\tailremote-native-viewer.exe --synthetic-test --duration-sec 4 --json-report report-hw-48k24.json

# Forced software CPU fallback + WASAPI 44.1 kHz 16-bit stereo
.\tailremote-native-viewer.exe --synthetic-test --decode-mode software --audio-rate 44100 --audio-bits 16 --json-report report-sw-44k16.json

# Run full 4-case physical benchmark matrix (packaged inside the CI portable ZIP)
.\run-local-benchmark.ps1
```

### Headless CI Smoke Mode (Non-Physical)

```powershell
.\tailremote-native-viewer.exe --ci-smoke --audio-rate 48000 --audio-bits 24 --json-report ci-smoke-48k24.json
```

## Verification Status & Report

| Check | Status | Notes |
|---|---|---|
| Local MSVC x64 compile on authoring PC | **Not run (blocker)** | Authoring PC intentionally kept clean without Visual Studio / Windows SDK / CMake installed. |
| GitHub Actions `windows-2022` MSVC x64 compile + CTest (incl. Win32 HWND + swapchain test) + CI smoke + ZIP/SHA256 | **Automated via `.github/workflows/native-windows-viewer-antigravity.yml`** | Triggers only on branch `native-windows-viewer-antigravity`; uploads portable ZIP + SHA256 only when tests succeed. |
| Physical offscreen RTX 3090 D3D11 HW/SW decode + WASAPI 44.1/48 kHz 16/24-bit (prior artifact `b8951b7`) | **Partially verified offscreen** | HW D3D11 decode p50 ~0.20 ms / p95 ~0.26 ms, render p50 ~0.16 ms; SW decode p50 ~0.88–1.00 ms; WASAPI 100% frames rendered (`physical_hw_verified: false` due to `--headless`). |
| Physical windowed Win32 swapchain + RTX 3090 + WASAPI full benchmark (`run-local-benchmark.ps1`) | **Pending re-run with updated portable artifact** | Windowed `WM_NCCREATE` bug fixed, encoder drain + underrun phase breakdown added; re-run `run-local-benchmark.ps1` with the new CI ZIP to verify `physical_hw_verified: true`. |
| External network transport integration | **Out of scope** | Clean boundary exposed in `include/tailremote_viewer/transport_api.h`; no sockets or ports are opened. |
