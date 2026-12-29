// TailRemote Native Studio Shell — C ABI v1.0 FFI Binding (external_hwnd support)
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// Strictly binds the frozen v1.0 C ABI in include/tailremote_viewer/viewer_c_abi.h
// without modifying the DLL ABI.

#![allow(dead_code)]

use std::ffi::CStr;
use std::mem::size_of;
use std::os::raw::{c_char, c_void};
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};
use studio_ui_core::transport_boundary::{
    BackpressureOutcome, EncodedVideoFrame, MediaSink, PcmAudioChunk,
};

pub const TRV_STATUS_QUEUE_FULL: i32 = -4;
pub const TRV_STATUS_INVALID_STATE: i32 = -3;

pub const TRV_ABI_VERSION_MAJOR: u32 = 1;
pub const TRV_ABI_VERSION_MINOR: u32 = 0;
pub const TRV_ABI_VERSION: u32 = (TRV_ABI_VERSION_MAJOR << 16) | TRV_ABI_VERSION_MINOR;

pub const TRV_STATUS_OK_EVICTED_OLDEST: i32 = 1;
pub const TRV_STATUS_OK: i32 = 0;

pub const TRV_VIDEO_CODEC_H264_ANNEXB: u32 = 1;
pub const TRV_DECODE_AUTO_HW_THEN_SW: u32 = 0;
pub const TRV_DECODE_FORCE_SOFTWARE: u32 = 1;

pub const TRV_DECODE_PATH_NONE: u32 = 0;
pub const TRV_DECODE_PATH_HARDWARE_D3D11: u32 = 1;
pub const TRV_DECODE_PATH_SOFTWARE_CPU_FALLBACK: u32 = 2;
pub const TRV_DECODE_PATH_UNAVAILABLE: u32 = 3;

pub const TRV_AUDIO_FMT_PCM_S16LE: u32 = 1;
pub const TRV_AUDIO_FMT_PCM_S24LE: u32 = 2;

pub const TRV_AUDIO_BACKEND_WASAPI_SHARED_EVENT: u32 = 0;
pub const TRV_AUDIO_BACKEND_NULL_PACED_CI_ONLY: u32 = 1;

pub const TRV_OVERFLOW_DROP_OLDEST: u32 = 0;

pub const TRV_VIDEO_FLAG_KEYFRAME: u32 = 1 << 0;
pub const TRV_VIDEO_FLAG_DISCONTINUITY: u32 = 1 << 1;
pub const TRV_AUDIO_FLAG_DISCONTINUITY: u32 = 1 << 0;

pub const TRV_PUMP_FLAG_FRAME_RENDERED: u32 = 1 << 0;
pub const TRV_PUMP_FLAG_DRAINED: u32 = 1 << 2;

#[repr(C)]
pub struct TrvViewerHandle {
    _private: [u8; 0],
}

pub type TrvKeyframeRequestCallback = Option<unsafe extern "C" fn(*mut c_void, *const c_char)>;
pub type TrvDiagnosticLogCallback = Option<unsafe extern "C" fn(*mut c_void, i32, *const c_char)>;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TrvCreateParams {
    pub struct_size: u32,
    pub abi_version: u32,
    pub on_request_keyframe: TrvKeyframeRequestCallback,
    pub on_diagnostic_log: TrvDiagnosticLogCallback,
    pub user_data: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TrvVideoConfig {
    pub struct_size: u32,
    pub codec: u32,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub decode_preference: u32,
    pub overflow_policy: u32,
    pub encoded_queue_capacity: u32,
    pub decoded_queue_capacity: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TrvAudioConfig {
    pub struct_size: u32,
    pub sample_rate: u32,
    pub channels: u16,
    pub reserved0: u16,
    pub sample_format: u32,
    pub ring_buffer_capacity_ms: u32,
    pub prebuffer_ms: u32,
    pub packet_queue_capacity: u32,
    pub overflow_policy: u32,
    pub backend_mode: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TrvStartOptions {
    pub struct_size: u32,
    pub viewport_width: u32,
    pub viewport_height: u32,
    pub headless: u32,
    pub force_warp: u32,
    pub allow_missing_mf_decoder: u32,
    pub show_window: u32,
    pub reserved0: u32,
    pub external_hwnd: *mut c_void,
    pub window_title_utf8: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TrvVideoAccessUnit {
    pub struct_size: u32,
    pub flags: u32,
    pub data: *const u8,
    pub data_size: usize,
    pub pts_us: i64,
    pub dts_us: i64,
    pub capture_wall_us: i64,
    pub sequence: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TrvAudioPacket {
    pub struct_size: u32,
    pub flags: u32,
    pub data: *const u8,
    pub data_size: usize,
    pub frame_count: u32,
    pub reserved0: u32,
    pub pts_us: i64,
    pub sequence: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TrvLatencyStatsUs {
    pub samples: u64,
    pub avg_us: f64,
    pub min_us: f64,
    pub p50_us: f64,
    pub p95_us: f64,
    pub max_us: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TrvSignedDeltaStatsUs {
    pub samples: u64,
    pub avg_us: f64,
    pub min_us: f64,
    pub max_us: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TrvMetrics {
    pub struct_size: u32,
    pub abi_version: u32,
    pub is_warp_adapter: u32,
    pub is_headless_render: u32,
    pub physical_hw_verified: u32,
    pub active_decode_path: u32,
    pub decode_fallback_occurred: u32,
    pub active_audio_backend: u32,
    pub wasapi_initialized: u32,
    pub reserved0: u32,

    pub video_source_frames_generated: u64,
    pub video_packets_submitted: u64,
    pub video_packets_dropped_queue: u64,
    pub video_decode_errors: u64,
    pub video_frames_decoded: u64,
    pub video_frames_dropped_render_queue: u64,
    pub video_frames_rendered: u64,

    pub video_encoded_queue_depth: u32,
    pub video_encoded_queue_peak: u32,
    pub video_encoded_queue_capacity: u32,
    pub video_decoded_queue_depth: u32,
    pub video_decoded_queue_peak: u32,
    pub video_decoded_queue_capacity: u32,

    pub achieved_video_fps: f64,

    pub audio_packets_submitted: u64,
    pub audio_packets_dropped_queue: u64,
    pub audio_frames_written: u64,
    pub audio_frames_dropped_ring_overflow: u64,
    pub audio_frames_rendered: u64,
    pub audio_underrun_events: u64,
    pub audio_underrun_frames: u64,
    pub audio_underrun_startup_events: u64,
    pub audio_underrun_startup_frames: u64,
    pub audio_underrun_steady_state_events: u64,
    pub audio_underrun_steady_state_frames: u64,
    pub audio_underrun_drain_events: u64,
    pub audio_underrun_drain_frames: u64,

    pub audio_ring_buffered_frames: u32,
    pub audio_ring_peak_frames: u32,
    pub audio_ring_capacity_frames: u32,
    pub reserved1: u32,

    pub decode_time_us: TrvLatencyStatsUs,
    pub render_time_us: TrvLatencyStatsUs,
    pub audio_callback_interval_us: TrvLatencyStatsUs,

    pub video_last_pts_us: i64,
    pub audio_last_pts_us: i64,
    pub av_clock_delta_us: TrvSignedDeltaStatsUs,

    pub elapsed_seconds: f64,

    pub gpu_adapter: [c_char; 128],
    pub decoder_name: [c_char; 128],
    pub decode_fallback_reason: [c_char; 256],
    pub audio_device_name: [c_char; 128],
    pub audio_requested_format: [c_char; 128],
    pub audio_mix_format: [c_char; 128],
    pub audio_init_note: [c_char; 256],
}

impl Default for TrvMetrics {
    fn default() -> Self {
        let mut m: Self = unsafe { std::mem::zeroed() };
        m.struct_size = size_of::<Self>() as u32;
        m
    }
}

extern "C" {
    pub fn trv_abi_version() -> u32;
    pub fn trv_metrics_struct_size() -> usize;
    pub fn trv_status_string(status: i32) -> *const c_char;
    pub fn trv_viewer_create(params: *const TrvCreateParams, out_handle: *mut *mut TrvViewerHandle) -> i32;
    pub fn trv_viewer_destroy(handle: *mut TrvViewerHandle);
    pub fn trv_viewer_configure_video(handle: *mut TrvViewerHandle, config: *const TrvVideoConfig) -> i32;
    pub fn trv_viewer_configure_audio(handle: *mut TrvViewerHandle, config: *const TrvAudioConfig) -> i32;
    pub fn trv_viewer_start(handle: *mut TrvViewerHandle, options: *const TrvStartOptions) -> i32;
    pub fn trv_viewer_stop(handle: *mut TrvViewerHandle) -> i32;
    pub fn trv_viewer_pump(handle: *mut TrvViewerHandle, out_flags: *mut u32) -> i32;
    pub fn trv_viewer_resize(handle: *mut TrvViewerHandle, width: u32, height: u32) -> i32;
    pub fn trv_viewer_submit_video_au(handle: *mut TrvViewerHandle, unit: *const TrvVideoAccessUnit) -> i32;
    pub fn trv_viewer_submit_audio_pcm(handle: *mut TrvViewerHandle, packet: *const TrvAudioPacket) -> i32;
    pub fn trv_viewer_notify_video_eos(handle: *mut TrvViewerHandle, total_source_frames: u64) -> i32;
    pub fn trv_viewer_notify_audio_eos(handle: *mut TrvViewerHandle) -> i32;
    pub fn trv_viewer_is_drained(handle: *const TrvViewerHandle, out_is_drained: *mut u32) -> i32;
    pub fn trv_viewer_get_metrics(handle: *const TrvViewerHandle, out_metrics: *mut TrvMetrics) -> i32;
    pub fn trv_viewer_get_last_error(handle: *const TrvViewerHandle, out_buf: *mut c_char, buf_size: usize) -> i32;

    pub fn trv_synth_generate_h264_ipcm_au(
        width: u32,
        height: u32,
        frame_index: u32,
        out_buf: *mut u8,
        out_capacity: usize,
        out_size: *mut usize,
    ) -> i32;
    pub fn trv_synth_generate_audio_pcm(
        sample_rate: u32,
        sample_format: u32,
        start_frame_index: u64,
        frame_count: u32,
        total_stream_frames: u64,
        out_buf: *mut u8,
        out_capacity: usize,
        out_size: *mut usize,
    ) -> i32;
}

pub fn cstr_buf(buf: &[c_char]) -> String {
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

pub fn decode_path_name(path: u32) -> &'static str {
    match path {
        TRV_DECODE_PATH_HARDWARE_D3D11 => "D3D11 HW",
        TRV_DECODE_PATH_SOFTWARE_CPU_FALLBACK => "CPU SW",
        TRV_DECODE_PATH_UNAVAILABLE => "UNAVAILABLE",
        _ => "IDLE",
    }
}

pub fn status_name(status: i32) -> String {
    unsafe { CStr::from_ptr(trv_status_string(status)) }
        .to_string_lossy()
        .into_owned()
}

pub fn synth_h264_au(width: u32, height: u32, frame_idx: u32) -> Option<Vec<u8>> {
    let mut needed = 0usize;
    let st = unsafe { trv_synth_generate_h264_ipcm_au(width, height, frame_idx, ptr::null_mut(), 0, &mut needed) };
    if st != TRV_STATUS_OK || needed == 0 {
        return None;
    }
    let mut buf = vec![0u8; needed];
    let mut actual = 0usize;
    let st2 = unsafe {
        trv_synth_generate_h264_ipcm_au(width, height, frame_idx, buf.as_mut_ptr(), buf.len(), &mut actual)
    };
    if st2 != TRV_STATUS_OK {
        return None;
    }
    buf.truncate(actual);
    Some(buf)
}

pub fn synth_audio_pcm(
    sample_rate: u32,
    bit_depth: u16,
    start_frame: u64,
    frame_count: u32,
    total_frames: u64,
) -> Option<Vec<u8>> {
    let fmt = if bit_depth == 16 { TRV_AUDIO_FMT_PCM_S16LE } else { TRV_AUDIO_FMT_PCM_S24LE };
    let mut needed = 0usize;
    let st = unsafe {
        trv_synth_generate_audio_pcm(
            sample_rate,
            fmt,
            start_frame,
            frame_count,
            total_frames,
            ptr::null_mut(),
            0,
            &mut needed,
        )
    };
    if st != TRV_STATUS_OK || needed == 0 {
        return None;
    }
    let mut buf = vec![0u8; needed];
    let mut actual = 0usize;
    let st2 = unsafe {
        trv_synth_generate_audio_pcm(
            sample_rate,
            fmt,
            start_frame,
            frame_count,
            total_frames,
            buf.as_mut_ptr(),
            buf.len(),
            &mut actual,
        )
    };
    if st2 != TRV_STATUS_OK {
        return None;
    }
    buf.truncate(actual);
    Some(buf)
}

// DLL worker callback never reaches UI or transport directly. The owned
// atomic has a stable address until after trv_viewer_destroy joins workers.
unsafe extern "C" fn on_keyframe_request(user_data:*mut c_void,_reason:*const c_char){
    if !user_data.is_null(){unsafe{(&*user_data.cast::<AtomicU64>()).fetch_add(1,Ordering::Relaxed);}}
}
pub struct EmbeddedViewer {
    keyframe_requests: Box<AtomicU64>,
    handle: *mut TrvViewerHandle,
    started: bool,
}

#[derive(Clone, Copy)]
pub struct ViewerSubmitter {
    handle: *mut TrvViewerHandle,
}

unsafe impl Send for ViewerSubmitter {}
unsafe impl Sync for ViewerSubmitter {}

impl ViewerSubmitter {
    pub fn submit_video(&self, data: &[u8], pts_us: i64, seq: u64, keyframe: bool, discont: bool) -> i32 {
        let mut flags = 0u32;
        if keyframe {
            flags |= TRV_VIDEO_FLAG_KEYFRAME;
        }
        if discont {
            flags |= TRV_VIDEO_FLAG_DISCONTINUITY;
        }
        let unit = TrvVideoAccessUnit {
            struct_size: size_of::<TrvVideoAccessUnit>() as u32,
            flags,
            data: data.as_ptr(),
            data_size: data.len(),
            pts_us,
            dts_us: pts_us,
            capture_wall_us: 0,
            sequence: seq,
        };
        unsafe { trv_viewer_submit_video_au(self.handle, &unit) }
    }

    pub fn submit_audio(&self, data: &[u8], frames: u32, pts_us: i64, seq: u64, discont: bool) -> i32 {
        let pkt = TrvAudioPacket {
            struct_size: size_of::<TrvAudioPacket>() as u32,
            flags: if discont { TRV_AUDIO_FLAG_DISCONTINUITY } else { 0 },
            data: data.as_ptr(),
            data_size: data.len(),
            frame_count: frames,
            reserved0: 0,
            pts_us,
            sequence: seq,
        };
        unsafe { trv_viewer_submit_audio_pcm(self.handle, &pkt) }
    }

    pub fn notify_video_eos(&self, total_frames: u64) -> i32 {
        unsafe { trv_viewer_notify_video_eos(self.handle, total_frames) }
    }

    pub fn notify_audio_eos(&self) -> i32 {
        unsafe { trv_viewer_notify_audio_eos(self.handle) }
    }
}

fn map_backpressure(status: i32) -> BackpressureOutcome {
    match status {
        TRV_STATUS_OK => BackpressureOutcome::Accepted,
        TRV_STATUS_OK_EVICTED_OLDEST => BackpressureOutcome::AcceptedEvictedOldest,
        TRV_STATUS_QUEUE_FULL => BackpressureOutcome::RejectedQueueFull,
        TRV_STATUS_INVALID_STATE => BackpressureOutcome::NotRunning,
        _ => BackpressureOutcome::InvalidPayload,
    }
}

impl MediaSink for ViewerSubmitter {
    fn submit_video(&self, frame: EncodedVideoFrame<'_>) -> BackpressureOutcome {
        if frame.dts_us != frame.pts_us { return BackpressureOutcome::InvalidPayload; }
        let st = ViewerSubmitter::submit_video(
            self,
            frame.annexb_data,
            frame.pts_us,
            frame.sequence,
            frame.is_keyframe,
            frame.is_discontinuity,
        );
        map_backpressure(st)
    }

    fn submit_audio(&self, chunk: PcmAudioChunk<'_>) -> BackpressureOutcome {
        let st = ViewerSubmitter::submit_audio(
            self,
            chunk.pcm_bytes,
            chunk.frame_count,
            chunk.pts_us,
            chunk.sequence,
            chunk.is_discontinuity,
        );
        map_backpressure(st)
    }

    fn notify_video_eos(&self, total_source_frames: u64) {
        let _ = ViewerSubmitter::notify_video_eos(self, total_source_frames);
    }

    fn notify_audio_eos(&self) {
        let _ = ViewerSubmitter::notify_audio_eos(self);
    }
}

impl EmbeddedViewer {
    pub fn new() -> Result<Self, String> {
        let dll_ver = unsafe { trv_abi_version() };
        if dll_ver != TRV_ABI_VERSION {
            return Err(format!("DLL ABI mismatch: expected 0x{:08X}, got 0x{:08X}", TRV_ABI_VERSION, dll_ver));
        }
        let dll_metrics_sz = unsafe { trv_metrics_struct_size() };
        if dll_metrics_sz != size_of::<TrvMetrics>() {
            return Err(format!(
                "TrvMetrics size mismatch: Rust={} vs DLL={}",
                size_of::<TrvMetrics>(),
                dll_metrics_sz
            ));
        }

        let mut keyframe_requests=Box::new(AtomicU64::new(0));
        let params = TrvCreateParams {
            struct_size: size_of::<TrvCreateParams>() as u32,
            abi_version: TRV_ABI_VERSION,
            on_request_keyframe: Some(on_keyframe_request),
            on_diagnostic_log: None,
            user_data: (&mut *keyframe_requests as *mut AtomicU64).cast(),
        };
        let mut handle: *mut TrvViewerHandle = ptr::null_mut();
        let st = unsafe { trv_viewer_create(&params, &mut handle) };
        if st != TRV_STATUS_OK || handle.is_null() {
            return Err(format!("trv_viewer_create failed: {}", status_name(st)));
        }
        Ok(Self { handle, started: false, keyframe_requests })
    }

    pub fn take_keyframe_requests(&self)->u64{self.keyframe_requests.swap(0,Ordering::Relaxed)}

    pub fn submitter(&self) -> ViewerSubmitter {
        ViewerSubmitter { handle: self.handle }
    }

    pub fn is_started(&self) -> bool {
        self.started
    }

    pub fn start_embedded(
        &mut self,
        child_hwnd: *mut c_void,
        viewport_w: u32,
        viewport_h: u32,
        video_w: u32,
        video_h: u32,
        fps: u32,
        sample_rate: u32,
        bit_depth: u16,
        buffer_ms: u32,
        force_sw_decode: bool,
        force_warp: bool,
        use_null_audio_ci: bool,
        allow_missing_mf: bool,
    ) -> Result<(), String> {
        self.stop();

        let vcfg = TrvVideoConfig {
            struct_size: size_of::<TrvVideoConfig>() as u32,
            codec: TRV_VIDEO_CODEC_H264_ANNEXB,
            width: video_w,
            height: video_h,
            fps_num: fps,
            fps_den: 1,
            decode_preference: if force_sw_decode { TRV_DECODE_FORCE_SOFTWARE } else { TRV_DECODE_AUTO_HW_THEN_SW },
            overflow_policy: TRV_OVERFLOW_DROP_OLDEST,
            encoded_queue_capacity: 8,
            decoded_queue_capacity: 3,
        };
        let st_v = unsafe { trv_viewer_configure_video(self.handle, &vcfg) };
        if st_v != TRV_STATUS_OK {
            return Err(format!("configure_video failed ({}): {}", status_name(st_v), self.last_error()));
        }

        let ring_cap_ms = (buffer_ms * 3).clamp(80, 360);
        let prebuf_ms = (buffer_ms / 2).clamp(10, ring_cap_ms / 3);
        let acfg = TrvAudioConfig {
            struct_size: size_of::<TrvAudioConfig>() as u32,
            sample_rate,
            channels: 2,
            reserved0: 0,
            sample_format: if bit_depth == 16 { TRV_AUDIO_FMT_PCM_S16LE } else { TRV_AUDIO_FMT_PCM_S24LE },
            ring_buffer_capacity_ms: ring_cap_ms,
            prebuffer_ms: prebuf_ms,
            packet_queue_capacity: 32,
            overflow_policy: TRV_OVERFLOW_DROP_OLDEST,
            backend_mode: if use_null_audio_ci {
                TRV_AUDIO_BACKEND_NULL_PACED_CI_ONLY
            } else {
                TRV_AUDIO_BACKEND_WASAPI_SHARED_EVENT
            },
        };
        let st_a = unsafe { trv_viewer_configure_audio(self.handle, &acfg) };
        if st_a != TRV_STATUS_OK {
            return Err(format!("configure_audio failed ({}): {}", status_name(st_a), self.last_error()));
        }

        let sopts = TrvStartOptions {
            struct_size: size_of::<TrvStartOptions>() as u32,
            viewport_width: viewport_w.max(64),
            viewport_height: viewport_h.max(64),
            headless: 0,
            force_warp: if force_warp { 1 } else { 0 },
            allow_missing_mf_decoder: if allow_missing_mf { 1 } else { 0 },
            show_window: 0,
            reserved0: 0,
            external_hwnd: child_hwnd,
            window_title_utf8: ptr::null(),
        };
        let st_s = unsafe { trv_viewer_start(self.handle, &sopts) };
        if st_s != TRV_STATUS_OK {
            return Err(format!("trv_viewer_start(external_hwnd) failed ({}): {}", status_name(st_s), self.last_error()));
        }
        self.started = true;
        Ok(())
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        if self.started && w >= 16 && h >= 16 {
            unsafe {
                let _ = trv_viewer_resize(self.handle, w, h);
            }
        }
    }

    pub fn pump(&mut self) -> u32 {
        if !self.started {
            return 0;
        }
        let mut flags = 0u32;
        let st = unsafe { trv_viewer_pump(self.handle, &mut flags) };
        if st == TRV_STATUS_OK { flags } else { 0 }
    }

    pub fn is_drained(&self) -> bool {
        if !self.started {
            return true;
        }
        let mut d = 0u32;
        unsafe { trv_viewer_is_drained(self.handle, &mut d) == TRV_STATUS_OK && d != 0 }
    }

    pub fn metrics(&self) -> TrvMetrics {
        let mut m = TrvMetrics::default();
        unsafe {
            let _ = trv_viewer_get_metrics(self.handle, &mut m);
        }
        m
    }

    pub fn last_error(&self) -> String {
        let mut buf = [0 as c_char; 512];
        if unsafe { trv_viewer_get_last_error(self.handle, buf.as_mut_ptr(), buf.len()) } == TRV_STATUS_OK {
            cstr_buf(&buf)
        } else {
            String::new()
        }
    }

    pub fn stop(&mut self) {
        if self.started {
            unsafe {
                let _ = trv_viewer_stop(self.handle);
            }
            self.started = false;
        }
    }
}

impl Drop for EmbeddedViewer {
    fn drop(&mut self) {
        self.stop();
        if !self.handle.is_null() {
            unsafe { trv_viewer_destroy(self.handle) };
            self.handle = ptr::null_mut();
        }
    }
}
