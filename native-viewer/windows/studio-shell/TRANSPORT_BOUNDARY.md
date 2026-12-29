# Win32 Studio Shell <-> Future Rust QUIC Transport Boundary

Minimal integration boundary preparing `studio-shell-win32` for the parallel Rust native QUIC/PCM hybrid transport adapter without duplicating transport code, opening sockets, or changing the frozen `tailremote_native_viewer.dll` C ABI v1.0.

## Traits & Types (`studio-ui-core/src/transport_boundary.rs`)

```text
[ LocalSyntheticDemoSource ]   OR   [ Future RustQuicTransportAdapter ]
               \                         /
                v   impl SessionSource  v
           Arc<dyn MediaSink> (Send + Sync)
                         |
                         v
       ViewerSubmitter -> tailremote_native_viewer.dll (C ABI v1.0)
                         |
                         v
        Central Child HWND (external_hwnd) + WASAPI Shared/Event
```

1. **`MediaSink` (`Send + Sync`)** — implemented by `ViewerSubmitter` in `studio-shell-win32/src/viewer_ffi.rs`:
   - `submit_video(EncodedVideoFrame { annexb_data, pts_us, dts_us, sequence, is_keyframe, is_discontinuity }) -> BackpressureOutcome`
   - `submit_audio(PcmAudioChunk { pcm_bytes, frame_count, sample_rate, bit_depth, pts_us, sequence, is_discontinuity }) -> BackpressureOutcome`
   - `notify_video_eos(total_source_frames)` / `notify_audio_eos()`
   - Maps directly to `trv_viewer_submit_video_au` / `trv_viewer_submit_audio_pcm` with synchronous buffer copy and bounded-queue backpressure (`Accepted`, `AcceptedEvictedOldest`, `RejectedQueueFull`, `NotRunning`, `InvalidPayload`).
2. **`SessionSource`** — implemented today by `LocalSyntheticDemoSource` and tomorrow by the external QUIC adapter:
   - `kind() -> SessionKind` (`LocalSyntheticDemo` vs `LiveTransport`) — strictly prevents offline demo placeholders from mixing with live session UI state.
   - `start(&mut self, sink: Arc<dyn MediaSink>) -> Result<(), String>` / `stop(&mut self)`
   - `request_keyframe(&self, reason: &str)` — wired to the DLL's `on_request_keyframe` callback so bounded-queue drops or H.264 decode errors trigger IDR recovery over QUIC.
   - `diagnostics(&self) -> TransportDiagnostics` — optional `connection_state`, `rtt_ms`, `packet_loss_pct`, `audio_integrity` (`PcmExact` / `FecRecovered` / `OpusRepair`), and `peer_count`. All fields remain `None` / `0` while offline.

## Threading & Lifecycle Rules

- **UI Thread (Win32 main thread)**: exclusively owns `EmbeddedViewer` lifecycle (`start_embedded`, `resize`, `pump`, `stop`), parent/child `HWND`s, and owned dialogs.
- **Transport Worker Threads (Tokio / Quinn)**: call `MediaSink::submit_video`, `submit_audio`, and `notify_*_eos` concurrently without touching Win32 `HWND`s.
- **Teardown Order**: UI thread calls `SessionSource::stop()` (joining transport workers / stopping submission) BEFORE `EmbeddedViewer::stop()` and `DestroyWindow`.

## Deferred Until Transport Contract Sign-Off

- Concrete session token / invite link schema & auth handshake.
- Multi-participant audio stream IDs and dynamic mixer source addition from live peers.
- Control channel events (screen-share state, remote input permission, chat messages).
