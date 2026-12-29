// TailRemote Native Studio Shell — Minimal Transport Integration Boundary
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// Pure Rust trait & POD contract separating media sources (today: LocalSyntheticDemo;
// next: external Rust QUIC/PCM hybrid transport adapter) from the Win32 shell's
// C ABI v1.0 media sink (`tailremote_native_viewer.dll`).
// Zero network sockets, zero Tokio/Quinn dependencies in this crate.

use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionKind {
    LocalSyntheticDemo,
    LocalQuicDemo,
    LiveTransport,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportConnectionState {
    Offline,
    Connecting,
    ConnectedDirect,
    ConnectedRelay,
    Reconnecting,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportAudioIntegrity {
    NotApplicable,
    PcmExact,
    FecRecovered,
    OpusRepair,
    OpusPlc,
    Fade,
    Muted,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TransportDiagnostics {
    pub kind: Option<SessionKind>,
    pub connection_state: Option<TransportConnectionState>,
    pub rtt_ms: Option<f32>,
    pub packet_loss_pct: Option<f32>,
    pub audio_integrity: Option<TransportAudioIntegrity>,
    pub peer_count: u32,
    pub note: String,
}

#[derive(Clone, Copy, Debug)]
pub struct EncodedVideoFrame<'a> {
    pub annexb_data: &'a [u8],
    pub pts_us: i64,
    pub dts_us: i64,
    pub sequence: u64,
    pub is_keyframe: bool,
    pub is_discontinuity: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct PcmAudioChunk<'a> {
    pub pcm_bytes: &'a [u8],
    pub frame_count: u32,
    pub sample_rate: u32,
    pub bit_depth: u16,
    pub pts_us: i64,
    pub sequence: u64,
    pub is_discontinuity: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackpressureOutcome {
    Accepted,
    AcceptedEvictedOldest,
    RejectedQueueFull,
    NotRunning,
    InvalidPayload,
}

/// Thread-safe media sink backed by `tailremote_native_viewer.dll` C ABI v1.0.
/// All methods may be invoked from transport worker threads while the Win32 UI
/// thread owns window lifecycle and `trv_viewer_pump`.
pub trait MediaSink: Send + Sync {
    fn submit_video(&self, frame: EncodedVideoFrame<'_>) -> BackpressureOutcome;
    fn submit_audio(&self, chunk: PcmAudioChunk<'_>) -> BackpressureOutcome;
    fn notify_video_eos(&self, total_source_frames: u64);
    fn notify_audio_eos(&self);
}

/// Source lifecycle implemented by `LocalSyntheticDemoSource` today and by a future
/// external Rust QUIC transport adapter once the transport contract is finalized.
pub trait SessionSource {
    fn kind(&self) -> SessionKind;
    fn start(&mut self, sink: Arc<dyn MediaSink>) -> Result<(), String>;
    fn stop(&mut self);
    fn request_keyframe(&self, reason: &str);
    fn diagnostics(&self) -> TransportDiagnostics;
}
