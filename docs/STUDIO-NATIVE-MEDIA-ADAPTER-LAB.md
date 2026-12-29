# Native QUIC media adapter — experiment contract

Separate branch `native-guard-media-adapter-lab` from the measured guard recovery source `92ea2ba0f75e89de4a17ebf5b30f09cdbab0c97a`. No changes to main, browser/SCTP host, or the Windows native viewer shell. This is a bounded test component, not a released host/viewer and not a room server.

## What connects to what

Actual mutually authenticated Quinn/Rustls TLS 1.3 QUIC localhost UDP, then the existing paced HYB1 datagram data path, receiver deadline playout, and a new `native-hybrid-lab/src/adapter.rs` Rust library boundary. No bespoke crypto. Synthetic PCM (exact original 120-frame stereo blocks), optionally actual libopus decodes/repair, and actual pre-encoded OpenH264 Annex-B IDR access units are carried in authenticated datagrams. Test pixels are original color bars with a moving stripe; no user audio/video or external recordings. H264 fixture encoder/decoder is optional and is **not** the viewer decoder to ship.

The proof still runs both endpoints in one process with a localhost-only impairment proxy and a synthetic source oracle. The oracle checks correctness only; it never supplies missing audio or missing video. Production receivers must rely on authenticated session authorization, envelope checks, and decoder validation, not a sender's local oracle. There is no public port/service, no persistent certificate or identity, no invitation API, no user device capture.

### Wire versus adapter metadata

- HYB1 media envelope remains 48 bytes (epoch, kind/profile, datagram sequence, frame/fragment identifiers, source sample position or video presentation time, monotonic capture stamp, bounds). Original source block has 120 stereo frames; Opus 10ms shadow has 480 frames at 48 kHz; parity groups optional; bit-exact results use original or XOR-recovered integer samples only.
- Adapter playout metadata is **not** a packed network header. `SessionMeta` (96 bytes x64) and `StatusMeta` (40), `AudioMeta` (72), `VideoMeta` (72), `CallbacksV1` (56) are `#[repr(C)]` worker callback values.
- `SessionMeta`: ABI version/struct size, generation, epoch, sample rate, channels, format, video codec, dimensions/FPS, expected bounded frame counts, host requested room mode, initial actual mode and reason, explicit fallback/music/talkback flags.
- Audio: sample interval position, monotonically increasing block sequence, frame count, exact PCM profile, `pts_us = floor(sample_position*1e6/sample_rate)` (no accumulating integer timestamp drift), session-monotonic capture stamp, quality: Direct/FecExact/DecodedOpus/OpusPlc/Fade/Muted. Decoded Opus and PLC are not bitperfect; fade/mute are explicitly degraded.
- Video: AU sequence, PTS and DTS (fixture no B frames), capture stamp, dimensions, H264 Annex-B, KEYFRAME and DISCONTINUITY flags. 150ms common source timeline playout deadline bounds audio and video; receiver emits only complete actual received fragments by nominal deadline. Reassembly ≤16 future frames, ≤13 fragments of 1000 bytes per AU; missed AU → next IDR/discontinuity, never invent a frame. Actual encoder rate control and production GOP/keyframe request are future work (fixture uses independently decodable IDRs).
- Session monotonic time != UNIX/wall time. PTS is media timeline; do **not** pass its value into a wall-clock latency field.

### Owner room policy and guest experience

Future product: owner picks PCM, Opus or Hybrid, 44.1/48 kHz, 16/24-bit before room opens. Invited viewer accepts supported policy automatically. Local speakers/mic device selection stays local. Mic device permission and host consent are explicit; talkback separately Opus, never mixed invisibly into studio music. Each peer's actual mode/fallback is shown with reason; one bad peer needn't downgrade the room, and recovery is per peer with hysteresis.

This proof accepts PCM16 44.1 or 48, and Hybrid16 with real Opus fallback if owner enabled it. Standalone Opus room/profile24, talkback, multiple guests, room identities/invite storage, revoking live consent and real device permission UI are NOT implemented. Reserved mode values document future possibilities; do not silently substitute an unrequested profile. 

Control handshake v3 is an authenticated state machine: JOIN (viewer) → host policy + fresh random epoch → exact ACK → automatic PLAY → host GO. The viewer acknowledgment cannot change host's room mode, rate, bits, or consent flags. No packets before authorized GO; no manual Start PCM in the fixture. The host-selected static timeline is pre-shared by the two test endpoints; production discovery/offer parsing must become an independent negotiation module. Existing reliable feedback request/reply also carries three host status integers (actual PCM, Opus fallback or PCM probe; reason; intended PCM level 0–4), delivered to callback only when changed. This is separate from per-block *actual* quality and can lag by the control RTT; renderer treats the latter as authoritative for individual audio content. No global current peer state is exported by the component.

### Adapter scheduling and lifecycle

One non-RT Rust dispatch worker (factory creates sink inside that worker). Queues 16 audio blocks and 4 video AUs, one coalesced latest status; data is owned and bounded. At most eight audio callbacks consecutively when video is also queued. Callbacks return accepted (0), accepted with sink eviction (1), backpressure (-4) or error. Queue overflow is visible, marked as discontinuity on next accepted data, no silent splicing; never block/decode on the receiver lock. Gap in video requires next IDR; sequence, profile, lengths, PTS/sample position, epoch/generation guarded. A new generation rejects the old epoch and counters reset. Stop drains bounded queue and joins worker; no callback after return, no media accepted after stop. Callbacks must be synchronous and nonblocking: a hung foreign callback cannot be forcibly interrupted safely by this worker. The fixture measures schedule and metadata, not actual DAC/monitor latency or continuous device-clock drift compensation.

## Wiring the existing native viewer (no duplicate Win32 UI)

The Antigravity branch's TRV v1.0 header (`native-viewer/windows/include/tailremote_viewer/viewer_c_abi.h`) is its own viewer API. **Do not change it.** Adapter is a transport-to-viewer bridge, not a viewer replacement and not a second Windows shell.
Verified boundary checkpoint [ec683855e16e19f76f0e2877bf77dd251e29a573](https://github.com/CatKeks/tailremote/commit/ec683855e16e19f76f0e2877bf77dd251e29a573); see `native-viewer/windows/studio-shell/TRANSPORT_BOUNDARY.md`, `studio-ui-core/src/transport_boundary.rs`, `studio-shell-win32/src/viewer_ffi.rs`. `studio-ui-core` has `MediaSink: Send + Sync` with `submit_audio(PcmAudioChunk)` and `submit_video(EncodedVideoFrame)`, and `SessionSource` with `kind/start/stop/request_keyframe/diagnostics`. It is deliberately transport-free.

Our adapter is not directly the same trait: `MediaSink` has worker-local mutable methods, a negotiated session and actual quality/status callbacks. Bridge in the eventual **transport integration crate**, not in TRV C ABI:

```rust
// Conceptual glue only: BridgeSink impl adapter::MediaSink wraps a
// Arc<dyn studio_ui_core::transport_boundary::MediaSink>.
let out = viewer_sink.submit_audio(PcmAudioChunk {
    pcm_bytes: data, frame_count: m.frame_count,
    sample_rate: m.sample_rate, bit_depth: 16,
    pts_us: m.pts_us, sequence: m.sequence,
    is_discontinuity: m.flags & AUDIO_DISCONTINUITY != 0,
});
let out = viewer_sink.submit_video(EncodedVideoFrame {
    annexb_data: data, pts_us: m.pts_us, dts_us: m.dts_us,
    sequence: m.sequence,
    is_keyframe: m.flags & VIDEO_KEYFRAME != 0,
    is_discontinuity: m.flags & VIDEO_DISCONTINUITY != 0,
});
// map Accepted / AcceptedEvictedOldest / RejectedQueueFull /
// NotRunning or InvalidPayload to adapter accepted/evicted/backpressure/rejected.
// graceful end -> notify_audio_eos / notify_video_eos.
```

Compatibility limits and next integration tasks:

1. TRV calls synchronously copy bytes. Keep worker-owned lifetime contract. Existing `ViewerSubmitter::submit_audio` uses frame_count and PTS but not rate/bits per chunk: `EmbeddedViewer::start_embedded` configures them once on the Win32 owner thread. Validate negotiated profile against configured profile before submission; for a profile change stop/reconfigure/new generation, no packet guessing. Our 16-bit fixed-profile fixture is compatible; 24-bit path remains to implement on transport.
2. Current `ViewerSubmitter` sets DTS = PTS and capture_wall_us=0. Fixture uses IDR/no-B-frame H264, so DTS==PTS. Production nontrivial GOP needs preserve DTS or explicitly forbid B-frame reorder. Leave wall-clock field zero until calibration.
3. UI thread must own viewer create/config/start/pump/resize/stop/destroy. Real join should perform asynchronous profile offer, deliver it to UI for configuration, and gate GO on acknowledgment of ready viewer. Current single-process proof constructs Dispatcher after GO but before any source sends; this is not yet a production readiness handshake. A synchronous `SessionSource::start` cannot perform unbounded network wait on UI thread.
4. Transport `SessionSource` wrapper would own Tokio runtime/task handles + dispatcher, return `LiveTransport` only for actual live session, route stop to cancellation + network/dispatch joins before UI destroys TRV handle. Current fixture run is bounded; no cancellable external connect API. Keep UI demo placeholders separate.
5. Although boundary defines `request_keyframe`, actual `EmbeddedViewer::new` currently passes `on_request_keyframe: None` to TRV v1.0; hook that callback safely to transport's reliable keyframe request, with rate limiting. This fixture has every AU IDR and marks gaps, but doesn't implement a production request flow or encoder adaptation.
6. Existing `TransportDiagnostics.audio_integrity` only has NotApplicable/PcmExact/FecRecovered/OpusRepair; no concealed/PLC/probe/fallback reasons. Extend UI diagnostics at integration time or use explicit separate note, do not mislabel PLC or fade as actual Opus repair. Distinguish sender admission/queue and late-playout from actual network loss. Per-peer status and actual per-block quality are separate from requested room policy. No real peer count in this proof.
7. TRV has own audio ring/prebuffer and video decode queues. Measure *end-to-end* A/V latency and avoid stacking arbitrary 150ms transport playout plus a full second decoder jitter buffer. Continuous hardware clock alignment/resampling and temporary A/V target synchronization are still necessary.

`adapter.rs` exposes Rust `MediaSink`, `Dispatcher`, and `Handle`. `include/studio_transport_adapter_v1.h` defines C-compatible callback metadata and size/version exports. C callback table is exercised in the Rust integration fixture; C header compile/link tests ABI layout. A public C session-constructor/QUIC transport connect API is **not** exposed yet: integrate the Rust adapter first, then externally expose a narrow lifecycle ABI with independent host/viewer endpoints and validated security config. No full driver/installer or network service is provided.

## Reproduce

```bash
cd native-hybrid-lab
cargo test --locked --release --features h264-fixture
cargo run --locked --release --features h264-fixture -- --adapter-smoke
cargo build --locked --release --lib
# POSIX header / linkage check:
cc -std=c11 -Iinclude tests/adapter_header.c -Ltarget/release -ltailremote_hybrid_pcm_lab -Wl,-rpath,"$PWD/target/release" -o target/adapter_header
target/adapter_header
```

OpenH264 is an optional test dependency (OpenH264-rs version pinned, bundled source); separate licensing/patent audit before distribution is required. No test binaries or user media are distributed. CI builds Windows x64, Linux x64 and macOS 15 Intel/ARM where runners are available; deployment target 13.0 does not prove running the user's Ventura 13.7.8. Real audio/video driver integration and physical A/B against Parsec remain pending.
