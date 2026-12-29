// TailRemote Native Windows Viewer — Rust FFI Bindings & Safe RAII Wrapper
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// Mirrors include/tailremote_viewer/viewer_c_abi.h (ABI v1.0) with zero external crates.

#![allow(dead_code)]

use std::ffi::{CStr, CString};
use std::mem::size_of;
use std::os::raw::{c_char, c_void};
use std::ptr;

pub const TRV_ABI_VERSION_MAJOR: u32 = 1;
pub const TRV_ABI_VERSION_MINOR: u32 = 0;
pub const TRV_ABI_VERSION: u32 = (TRV_ABI_VERSION_MAJOR << 16) | TRV_ABI_VERSION_MINOR;

pub const TRV_STATUS_OK_EVICTED_OLDEST: i32 = 1;
pub const TRV_STATUS_OK: i32 = 0;
pub const TRV_STATUS_INVALID_ARGUMENT: i32 = -1;
pub const TRV_STATUS_ABI_MISMATCH: i32 = -2;
pub const TRV_STATUS_INVALID_STATE: i32 = -3;
pub const TRV_STATUS_QUEUE_FULL: i32 = -4;
pub const TRV_STATUS_NOT_INITIALIZED: i32 = -5;
pub const TRV_STATUS_BACKEND_UNAVAILABLE: i32 = -6;
pub const TRV_STATUS_WINDOW_FAILED: i32 = -7;
pub const TRV_STATUS_WRONG_THREAD: i32 = -8;
pub const TRV_STATUS_INTERNAL_ERROR: i32 = -9;
pub const TRV_STATUS_OUT_OF_MEMORY: i32 = -10;

pub const TRV_VIDEO_CODEC_H264_ANNEXB: u32 = 1;
pub const TRV_DECODE_AUTO_HW_THEN_SW: u32 = 0;
pub const TRV_DECODE_FORCE_SOFTWARE: u32 = 1;

pub const TRV_DECODE_PATH_NONE: u32 = 0;
pub const TRV_DECODE_PATH_HARDWARE_D3D11: u32 = 1;
pub const TRV_DECODE_PATH_SOFTWARE_CPU_FALLBACK: u32 = 2;
pub const TRV_DECODE_PATH_UNAVAILABLE: u32 = 3;

pub const TRV_AUDIO_FMT_PCM_S16LE: u32 = 1;
pub const TRV_AUDIO_FMT_PCM_S24LE: u32 = 2;
pub const TRV_AUDIO_FMT_PCM_S24_IN_32LE: u32 = 3;

pub const TRV_AUDIO_BACKEND_WASAPI_SHARED_EVENT: u32 = 0;
pub const TRV_AUDIO_BACKEND_NULL_PACED_CI_ONLY: u32 = 1;

pub const TRV_OVERFLOW_DROP_OLDEST: u32 = 0;
pub const TRV_OVERFLOW_REJECT_NEWEST: u32 = 1;

pub const TRV_VIDEO_FLAG_KEYFRAME: u32 = 1 << 0;
pub const TRV_VIDEO_FLAG_DISCONTINUITY: u32 = 1 << 1;
pub const TRV_AUDIO_FLAG_DISCONTINUITY: u32 = 1 << 0;

pub const TRV_PUMP_FLAG_FRAME_RENDERED: u32 = 1 << 0;
pub const TRV_PUMP_FLAG_WINDOW_CLOSED: u32 = 1 << 1;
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
        // SAFETY: All fields are plain C numeric/array types; zero-init is valid.
        let mut m: Self = unsafe { std::mem::zeroed() };
        m.struct_size = size_of::<Self>() as u32;
        m
    }
}

extern "C" {
    pub fn trv_abi_version() -> u32;
    pub fn trv_metrics_struct_size() -> usize;
    pub fn trv_status_string(status: i32) -> *const c_char;

    pub fn trv_viewer_create(
        params: *const TrvCreateParams,
        out_handle: *mut *mut TrvViewerHandle,
    ) -> i32;
    pub fn trv_viewer_destroy(handle: *mut TrvViewerHandle);

    pub fn trv_viewer_configure_video(
        handle: *mut TrvViewerHandle,
        config: *const TrvVideoConfig,
    ) -> i32;
    pub fn trv_viewer_configure_audio(
        handle: *mut TrvViewerHandle,
        config: *const TrvAudioConfig,
    ) -> i32;
    pub fn trv_viewer_start(
        handle: *mut TrvViewerHandle,
        options: *const TrvStartOptions,
    ) -> i32;
    pub fn trv_viewer_stop(handle: *mut TrvViewerHandle) -> i32;

    pub fn trv_viewer_pump(handle: *mut TrvViewerHandle, out_flags: *mut u32) -> i32;
    pub fn trv_viewer_resize(handle: *mut TrvViewerHandle, width: u32, height: u32) -> i32;
    pub fn trv_viewer_set_window_title(
        handle: *mut TrvViewerHandle,
        title_utf8: *const c_char,
    ) -> i32;

    pub fn trv_viewer_submit_video_au(
        handle: *mut TrvViewerHandle,
        unit: *const TrvVideoAccessUnit,
    ) -> i32;
    pub fn trv_viewer_submit_audio_pcm(
        handle: *mut TrvViewerHandle,
        packet: *const TrvAudioPacket,
    ) -> i32;
    pub fn trv_viewer_notify_video_eos(
        handle: *mut TrvViewerHandle,
        total_source_frames: u64,
    ) -> i32;
    pub fn trv_viewer_notify_audio_eos(handle: *mut TrvViewerHandle) -> i32;

    pub fn trv_viewer_is_drained(
        handle: *const TrvViewerHandle,
        out_is_drained: *mut u32,
    ) -> i32;
    pub fn trv_viewer_get_metrics(
        handle: *const TrvViewerHandle,
        out_metrics: *mut TrvMetrics,
    ) -> i32;
    pub fn trv_viewer_get_last_error(
        handle: *const TrvViewerHandle,
        out_buf: *mut c_char,
        buf_size: usize,
    ) -> i32;

    // Optional synthetic test generator helpers (viewer_synthetic_c_abi.h)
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

pub fn fixed_cstr_to_string(buf: &[c_char]) -> String {
    // SAFETY: Caller passes fixed NUL-terminated buffer written by the DLL.
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

pub fn status_name(status: i32) -> String {
    unsafe { CStr::from_ptr(trv_status_string(status)) }
        .to_string_lossy()
        .into_owned()
}

/// Safe RAII wrapper around the opaque `TrvViewerHandle` illustrating how the
/// future Rust client owns the viewer on its UI thread while exposing a thread-safe
/// `MediaSubmitter` handle for transport threads.
pub struct NativeViewer {
    handle: *mut TrvViewerHandle,
}

/// Thread-safe submission handle pointing to an active `NativeViewer`.
/// Must not outlive the parent `NativeViewer`.
#[derive(Clone, Copy)]
pub struct MediaSubmitter {
    handle: *mut TrvViewerHandle,
}

// SAFETY: Per viewer_c_abi.h contract, submit/EOS/metrics/is_drained are thread-safe.
unsafe impl Send for MediaSubmitter {}
unsafe impl Sync for MediaSubmitter {}

impl MediaSubmitter {
    pub fn submit_video_au(
        &self,
        data: &[u8],
        pts_us: i64,
        sequence: u64,
        keyframe: bool,
        discontinuity: bool,
    ) -> i32 {
        let mut flags = 0u32;
        if keyframe {
            flags |= TRV_VIDEO_FLAG_KEYFRAME;
        }
        if discontinuity {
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
            sequence,
        };
        unsafe { trv_viewer_submit_video_au(self.handle, &unit) }
    }

    pub fn submit_audio_pcm(
        &self,
        data: &[u8],
        frame_count: u32,
        pts_us: i64,
        sequence: u64,
        discontinuity: bool,
    ) -> i32 {
        let pkt = TrvAudioPacket {
            struct_size: size_of::<TrvAudioPacket>() as u32,
            flags: if discontinuity { TRV_AUDIO_FLAG_DISCONTINUITY } else { 0 },
            data: data.as_ptr(),
            data_size: data.len(),
            frame_count,
            reserved0: 0,
            pts_us,
            sequence,
        };
        unsafe { trv_viewer_submit_audio_pcm(self.handle, &pkt) }
    }

    pub fn notify_video_eos(&self, total_source_frames: u64) -> i32 {
        unsafe { trv_viewer_notify_video_eos(self.handle, total_source_frames) }
    }

    pub fn notify_audio_eos(&self) -> i32 {
        unsafe { trv_viewer_notify_audio_eos(self.handle) }
    }
}

impl NativeViewer {
    pub fn create(
        on_keyframe: TrvKeyframeRequestCallback,
        on_log: TrvDiagnosticLogCallback,
        user_data: *mut c_void,
    ) -> Result<Self, i32> {
        let params = TrvCreateParams {
            struct_size: size_of::<TrvCreateParams>() as u32,
            abi_version: TRV_ABI_VERSION,
            on_request_keyframe: on_keyframe,
            on_diagnostic_log: on_log,
            user_data,
        };
        let mut handle: *mut TrvViewerHandle = ptr::null_mut();
        let st = unsafe { trv_viewer_create(&params, &mut handle) };
        if st != TRV_STATUS_OK || handle.is_null() {
            return Err(st);
        }
        Ok(Self { handle })
    }

    pub fn submitter(&self) -> MediaSubmitter {
        MediaSubmitter { handle: self.handle }
    }

    pub fn configure_video(&mut self, cfg: &TrvVideoConfig) -> i32 {
        unsafe { trv_viewer_configure_video(self.handle, cfg) }
    }

    pub fn configure_audio(&mut self, cfg: &TrvAudioConfig) -> i32 {
        unsafe { trv_viewer_configure_audio(self.handle, cfg) }
    }

    pub fn start(&mut self, opts: &TrvStartOptions) -> i32 {
        unsafe { trv_viewer_start(self.handle, opts) }
    }

    pub fn stop(&mut self) -> i32 {
        unsafe { trv_viewer_stop(self.handle) }
    }

    pub fn pump(&mut self) -> Result<u32, i32> {
        let mut flags = 0u32;
        let st = unsafe { trv_viewer_pump(self.handle, &mut flags) };
        if st != TRV_STATUS_OK {
            return Err(st);
        }
        Ok(flags)
    }

    pub fn set_window_title(&mut self, title: &str) -> i32 {
        let cstr = CString::new(title).unwrap_or_else(|_| CString::new("TailRemote").unwrap());
        unsafe { trv_viewer_set_window_title(self.handle, cstr.as_ptr()) }
    }

    pub fn is_drained(&self) -> Result<bool, i32> {
        let mut d = 0u32;
        let st = unsafe { trv_viewer_is_drained(self.handle, &mut d) };
        if st != TRV_STATUS_OK {
            return Err(st);
        }
        Ok(d != 0)
    }

    pub fn metrics(&self) -> Result<TrvMetrics, i32> {
        let mut m = TrvMetrics::default();
        let st = unsafe { trv_viewer_get_metrics(self.handle, &mut m) };
        if st != TRV_STATUS_OK {
            return Err(st);
        }
        Ok(m)
    }

    pub fn last_error(&self) -> String {
        let mut buf = [0 as c_char; 512];
        let st = unsafe { trv_viewer_get_last_error(self.handle, buf.as_mut_ptr(), buf.len()) };
        if st != TRV_STATUS_OK {
            return String::new();
        }
        fixed_cstr_to_string(&buf)
    }
}

impl Drop for NativeViewer {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { trv_viewer_destroy(self.handle) };
            self.handle = ptr::null_mut();
        }
    }
}
