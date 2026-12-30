// TailRemote Native Studio Shell v2 — Win32 Main, Child Video HWND, Owned Modals & Floating Mixer
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

use crate::paint::{
    capture_window_bmp, capture_loopback_window_bmp, paint_floating_mixer_window, paint_invite_window, paint_main_window,
    paint_settings_window, HitKind, HitTarget,
};
use crate::viewer_ffi::{
    cstr_buf, decode_path_name, synth_audio_pcm, synth_h264_au, EmbeddedViewer, TrvMetrics,
    TRV_PUMP_FLAG_FRAME_RENDERED,
};
use crate::win32_sys::*;

use std::ffi::c_void;
use std::fs::File;
use std::io::Write;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use studio_ui_core::layout::{compute_session_layout, Rect};
use studio_ui_core::meters::{apply_gain_pcm_in_place, measure_pcm_stereo_dbfs, DBFS_FLOOR};
use studio_ui_core::model::{
    ActionEffect, AudioCodecMode, ScreenMode, SettingsTab, SidebarTab, SourceKind, StudioAppState, UiAction,
};
use studio_ui_core::theme::scale_px;
use studio_ui_core::transport_boundary::{
    BackpressureOutcome, EncodedVideoFrame, MediaSink, PcmAudioChunk, SessionKind, SessionSource,
    TransportConnectionState, TransportDiagnostics,
};

#[derive(Clone, Debug)]
pub struct ShellConfig {
    pub width: i32,
    pub height: i32,
    pub ci_smoke: bool,
    pub quic_loopback_smoke: bool,
    pub capture_loopback_hybrid_bmp: Option<String>,
    pub force_warp: bool,
    pub use_null_audio_ci: bool,
    pub allow_missing_mf: bool,
    pub duration_sec: f64,
    pub json_report_path: Option<String>,
    pub capture_home_bmp: Option<String>,
    pub capture_preflight_bmp: Option<String>,
    pub capture_invite_bmp: Option<String>,
    pub capture_session_collapsed_bmp: Option<String>,
    pub capture_mixer_expanded_bmp: Option<String>,
    pub capture_settings_bmp: Option<String>,
}

impl Default for ShellConfig {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 800,
            ci_smoke: false,
            quic_loopback_smoke: false,
            capture_loopback_hybrid_bmp: None,
            force_warp: false,
            use_null_audio_ci: false,
            allow_missing_mf: false,
            duration_sec: 2.0,
            json_report_path: None,
            capture_home_bmp: None,
            capture_preflight_bmp: None,
            capture_invite_bmp: None,
            capture_session_collapsed_bmp: None,
            capture_mixer_expanded_bmp: None,
            capture_settings_bmp: None,
        }
    }
}

struct SharedAudioMeterState {
    gain_bits: AtomicU32,
    peak_l_bits: AtomicU32,
    peak_r_bits: AtomicU32,
    rms_l_bits: AtomicU32,
    rms_r_bits: AtomicU32,
    source_frames: AtomicU64,
}

impl SharedAudioMeterState {
    fn new() -> Self {
        Self {
            gain_bits: AtomicU32::new(1.0f32.to_bits()),
            peak_l_bits: AtomicU32::new(DBFS_FLOOR.to_bits()),
            peak_r_bits: AtomicU32::new(DBFS_FLOOR.to_bits()),
            rms_l_bits: AtomicU32::new(DBFS_FLOOR.to_bits()),
            rms_r_bits: AtomicU32::new(DBFS_FLOOR.to_bits()),
            source_frames: AtomicU64::new(0),
        }
    }
}

struct LocalSyntheticDemoSource {
    shared: Arc<SharedAudioMeterState>,
    video_w: u32,
    video_h: u32,
    fps: u32,
    sample_rate: u32,
    bit_depth: u16,
    running: Arc<AtomicBool>,
    video_thread: Option<JoinHandle<()>>,
    audio_thread: Option<JoinHandle<()>>,
}

impl LocalSyntheticDemoSource {
    fn new(
        shared: Arc<SharedAudioMeterState>,
        video_w: u32,
        video_h: u32,
        fps: u32,
        sample_rate: u32,
        bit_depth: u16,
    ) -> Self {
        Self {
            shared,
            video_w,
            video_h,
            fps,
            sample_rate,
            bit_depth,
            running: Arc::new(AtomicBool::new(false)),
            video_thread: None,
            audio_thread: None,
        }
    }
}

impl SessionSource for LocalSyntheticDemoSource {
    fn kind(&self) -> SessionKind {
        SessionKind::LocalSyntheticDemo
    }

    fn start(&mut self, sink: Arc<dyn MediaSink>) -> Result<(), String> {
        self.stop();
        self.running.store(true, Ordering::Release);
        self.shared.source_frames.store(0, Ordering::Relaxed);

        let video_w = self.video_w;
        let video_h = self.video_h;
        let fps = self.fps;
        let v_sink = Arc::clone(&sink);
        let v_run = Arc::clone(&self.running);
        let v_shared = Arc::clone(&self.shared);
        self.video_thread = Some(thread::spawn(move || {
            let interval_us = 1_000_000i64 / (fps.max(1) as i64);
            let t0 = Instant::now();
            let mut seq = 0u64;
            while v_run.load(Ordering::Acquire) {
                let pts_us = (seq as i64) * interval_us;
                let target = Duration::from_micros(pts_us as u64);
                if let Some(rem) = target.checked_sub(t0.elapsed()) {
                    if rem > Duration::from_millis(2) {
                        thread::sleep(rem.min(Duration::from_millis(12)));
                        continue;
                    }
                    thread::sleep(rem);
                }
                if !v_run.load(Ordering::Acquire) {
                    break;
                }
                if let Some(au) = synth_h264_au(video_w, video_h, (seq % 10_000) as u32) {
                    let out = v_sink.submit_video(EncodedVideoFrame {
                        annexb_data: &au,
                        pts_us,
                        dts_us: pts_us,
                        sequence: seq,
                        is_keyframe: true,
                        is_discontinuity: seq == 0,
                    });
                    if matches!(out, BackpressureOutcome::Accepted | BackpressureOutcome::AcceptedEvictedOldest) {
                        seq += 1;
                        v_shared.source_frames.store(seq, Ordering::Relaxed);
                    }
                }
            }
            v_sink.notify_video_eos(seq);
        }));

        let sample_rate = self.sample_rate;
        let bit_depth = self.bit_depth;
        let a_sink = sink;
        let a_run = Arc::clone(&self.running);
        let a_shared = Arc::clone(&self.shared);
        self.audio_thread = Some(thread::spawn(move || {
            let pkt_frames = sample_rate / 100;
            let t0 = Instant::now();
            let mut seq = 0u64;
            let mut start_frame = 0u64;
            let virtual_total = (sample_rate as u64) * 3600;
            while a_run.load(Ordering::Acquire) {
                let pts_us = (seq as i64) * 10_000;
                if seq >= 2 {
                    let target = Duration::from_micros((pts_us - 20_000).max(0) as u64);
                    if let Some(rem) = target.checked_sub(t0.elapsed()) {
                        if rem > Duration::from_millis(2) {
                            thread::sleep(rem.min(Duration::from_millis(10)));
                            continue;
                        }
                        thread::sleep(rem);
                    }
                }
                if !a_run.load(Ordering::Acquire) {
                    break;
                }
                if let Some(mut pcm) = synth_audio_pcm(sample_rate, bit_depth, start_frame, pkt_frames, virtual_total) {
                    let gain = f32::from_bits(a_shared.gain_bits.load(Ordering::Relaxed));
                    let (pl, pr, rl, rr) = measure_pcm_stereo_dbfs(&pcm, bit_depth, gain);
                    a_shared.peak_l_bits.store(pl.to_bits(), Ordering::Relaxed);
                    a_shared.peak_r_bits.store(pr.to_bits(), Ordering::Relaxed);
                    a_shared.rms_l_bits.store(rl.to_bits(), Ordering::Relaxed);
                    a_shared.rms_r_bits.store(rr.to_bits(), Ordering::Relaxed);
                    apply_gain_pcm_in_place(&mut pcm, bit_depth, gain);
                    let _ = a_sink.submit_audio(PcmAudioChunk {
                        pcm_bytes: &pcm,
                        frame_count: pkt_frames,
                        sample_rate,
                        bit_depth,
                        pts_us,
                        sequence: seq,
                        is_discontinuity: seq == 0,
                    });
                    start_frame += pkt_frames as u64;
                    seq += 1;
                }
            }
            a_sink.notify_audio_eos();
        }));

        Ok(())
    }

    fn stop(&mut self) {
        self.running.store(false, Ordering::Release);
        if let Some(th) = self.video_thread.take() {
            let _ = th.join();
        }
        if let Some(th) = self.audio_thread.take() {
            let _ = th.join();
        }
    }

    fn request_keyframe(&self, _reason: &str) {
        // Every synthetic I_PCM access unit is already an IDR keyframe.
    }

    fn diagnostics(&self) -> TransportDiagnostics {
        TransportDiagnostics {
            kind: Some(SessionKind::LocalSyntheticDemo),
            connection_state: Some(TransportConnectionState::Offline),
            rtt_ms: None,
            packet_loss_pct: None,
            audio_integrity: None,
            peer_count: 0,
            note: "Local synthetic demo source (offline)".to_string(),
        }
    }
}

impl Drop for LocalSyntheticDemoSource {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AuxWindowKind {
    Invite,
    Settings,
    FloatingMixer,
}

#[repr(C)]
struct AuxCreateParam {
    state: *mut ShellWindowState,
    kind: AuxWindowKind,
}

struct ShellWindowState {
    config: ShellConfig,
    hinst: HINSTANCE,
    hwnd: HWND,
    video_child_hwnd: HWND,
    invite_hwnd: HWND,
    settings_hwnd: HWND,
    floating_mixer_hwnd: HWND,
    aux_class_name: Vec<u16>,

    viewport_w: i32,
    viewport_h: i32,
    dpi_scale: f32,
    minimized: bool,
    close_requested: bool,
    saved_placement: WINDOWPLACEMENT,
    saved_style: i32,

    app: StudioAppState,
    main_hits: Vec<HitTarget>,
    invite_hits: Vec<HitTarget>,
    settings_hits: Vec<HitTarget>,
    floating_mixer_hits: Vec<HitTarget>,
    dragging_slider: Option<(HWND, u32, Rect)>,

    viewer: EmbeddedViewer,
    active_source: Option<Box<dyn SessionSource>>,
    shared_meters: Arc<SharedAudioMeterState>,
    video_child_visible: bool,
    video_track_stopped: bool,
    last_child_rect: Rect,

    cpu_sample_time: Instant,
    cpu_sample_100ns: u64,
    last_metrics: TrvMetrics,
    redraw_count: u64,
}

fn copy_text_to_clipboard(hwnd: HWND, text: &str) {
    let wide = to_wide_null(text);
    let bytes = wide.len() * 2;
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return;
        }
        EmptyClipboard();
        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if !hmem.is_null() {
            let dst = GlobalLock(hmem) as *mut u16;
            if !dst.is_null() {
                ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
                GlobalUnlock(hmem);
                SetClipboardData(CF_UNICODETEXT, hmem);
            }
        }
        CloseClipboard();
    }
}

impl ShellWindowState {
    fn apply_ui_action(&mut self, action: UiAction) {
        // Explicit CI/localhost smoke has scripted owner policy and owns
        // transport lifecycle. Ordinary offline UI remains unchanged.
        if self.config.quic_loopback_smoke { return; }
        let effect = self.app.apply_action(action);
        self.sync_shared_gain();
        match effect {
            ActionEffect::None => {}
            ActionEffect::Repaint => {
                self.invalidate_all();
            }
            ActionEffect::RelayoutAndRepaint => {
                self.update_child_video_geometry();
                self.invalidate_all();
            }
            ActionEffect::StartDemo => {
                self.sync_aux_windows();
                self.start_demo();
            }
            ActionEffect::StopDemoAndGoHome => {
                self.stop_demo();
                self.sync_aux_windows();
                self.invalidate_all();
            }
            ActionEffect::RestartDemo => {
                self.stop_demo();
                self.start_demo();
                self.invalidate_all();
            }
            ActionEffect::ToggleFullscreen => {
                self.apply_fullscreen_state(self.app.fullscreen);
                self.update_child_video_geometry();
                self.invalidate_all();
            }
            ActionEffect::SyncDialogs => {
                self.sync_aux_windows();
                self.update_child_video_geometry();
                self.invalidate_all();
            }
            ActionEffect::CopyDemoInviteToClipboard => {
                copy_text_to_clipboard(self.hwnd, "tailremote://demo-offline/preview-only");
                self.invalidate_all();
            }
        }
    }

    fn sync_shared_gain(&self) {
        let g = self.app.effective_daw_output_gain();
        self.shared_meters.gain_bits.store(g.to_bits(), Ordering::Relaxed);
    }

    fn invalidate_all(&self) {
        unsafe {
            for h in [self.hwnd, self.invite_hwnd, self.settings_hwnd, self.floating_mixer_hwnd] {
                if !h.is_null() {
                    InvalidateRect(h, ptr::null(), 0);
                }
            }
        }
    }

    fn create_owned_dialog(
        &mut self,
        kind: AuxWindowKind,
        title: &str,
        logical_w: i32,
        logical_h: i32,
        tool_window: bool,
        offset_right: bool,
    ) -> HWND {
        let w = scale_px(logical_w, self.dpi_scale);
        let h = scale_px(logical_h, self.dpi_scale);
        let style = WS_CAPTION | WS_SYSMENU | WS_VISIBLE;
        let ex_style = if tool_window { WS_EX_TOOLWINDOW } else { 0 };
        let mut rc = RECT { left: 0, top: 0, right: w, bottom: h };
        unsafe {
            AdjustWindowRectEx(&mut rc, style, 0, ex_style);
        }
        let ow = rc.right - rc.left;
        let oh = rc.bottom - rc.top;

        let mut parent_rc = RECT::default();
        unsafe { GetWindowRect(self.hwnd, &mut parent_rc); }
        let (x, y) = if offset_right {
            (parent_rc.right + 12, parent_rc.top + 24)
        } else {
            (
                parent_rc.left + ((parent_rc.right - parent_rc.left - ow) / 2).max(20),
                parent_rc.top + ((parent_rc.bottom - parent_rc.top - oh) / 2).max(20),
            )
        };

        let title_w = to_wide_null(title);
        // Pass (state, kind) so WM_NCCREATE registers the exact HWND field BEFORE the first WM_PAINT!
        let mut create_param = AuxCreateParam {
            state: self as *mut ShellWindowState,
            kind,
        };
        let h_dlg = unsafe {
            CreateWindowExW(
                ex_style,
                self.aux_class_name.as_ptr(),
                title_w.as_ptr(),
                style,
                x,
                y,
                ow,
                oh,
                self.hwnd,
                ptr::null_mut(),
                self.hinst,
                (&mut create_param as *mut AuxCreateParam) as *mut c_void,
            )
        };
        if !h_dlg.is_null() {
            unsafe {
                ShowWindow(h_dlg, SW_SHOW);
                InvalidateRect(h_dlg, ptr::null(), 0);
                UpdateWindow(h_dlg);
            }
        }
        h_dlg
    }

    fn sync_aux_windows(&mut self) {
        // 1. Invite modal window
        if self.app.invite_open && self.invite_hwnd.is_null() {
            self.invite_hwnd = self.create_owned_dialog(
                AuxWindowKind::Invite,
                "Invite Collaborators (Offline Demo Preview)",
                490,
                250,
                false,
                false,
            );
        } else if !self.app.invite_open && !self.invite_hwnd.is_null() {
            let h = self.invite_hwnd;
            self.invite_hwnd = ptr::null_mut();
            unsafe { DestroyWindow(h); }
        }

        // 2. Settings window (generous width to prevent text truncation at 100/125/150% DPI, fits 1024x768)
        if self.app.settings_open && self.settings_hwnd.is_null() {
            self.settings_hwnd = self.create_owned_dialog(
                AuxWindowKind::Settings,
                "TailRemote Studio — Settings",
                676,
                456,
                false,
                false,
            );
        } else if !self.app.settings_open && !self.settings_hwnd.is_null() {
            let h = self.settings_hwnd;
            self.settings_hwnd = ptr::null_mut();
            unsafe { DestroyWindow(h); }
        }

        // 3. Floating / Pinned Mixer window (zero overlap over child HWND)
        if self.app.floating_mixer_open && self.floating_mixer_hwnd.is_null() {
            self.floating_mixer_hwnd = self.create_owned_dialog(
                AuxWindowKind::FloatingMixer,
                "TailRemote Studio — Mixer",
                340,
                420,
                true,
                true,
            );
        } else if !self.app.floating_mixer_open && !self.floating_mixer_hwnd.is_null() {
            let h = self.floating_mixer_hwnd;
            self.floating_mixer_hwnd = ptr::null_mut();
            unsafe { DestroyWindow(h); }
        }

        if !self.floating_mixer_hwnd.is_null() {
            let insert_after = if self.app.floating_mixer_pinned {
                HWND_TOPMOST as HWND
            } else {
                HWND_NOTOPMOST as HWND
            };
            unsafe {
                SetWindowPos(
                    self.floating_mixer_hwnd,
                    insert_after,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    fn update_child_video_geometry(&mut self) {
        if self.video_child_hwnd.is_null() {
            return;
        }
        let should_show = self.app.screen == ScreenMode::Session
            && self.viewer.is_started()
            && !self.video_track_stopped
            && !self.minimized
            && self.viewport_w >= 64
            && self.viewport_h >= 64;

        let layout = compute_session_layout(
            self.viewport_w,
            self.viewport_h,
            self.dpi_scale,
            self.app.sidebar_open,
            self.app.fullscreen,
        );
        let stage = layout.video_stage;

        if should_show && stage.w >= 16 && stage.h >= 16 {
            if stage != self.last_child_rect {
                unsafe {
                    MoveWindow(self.video_child_hwnd, stage.x, stage.y, stage.w, stage.h, 0);
                }
                self.viewer.resize(stage.w as u32, stage.h as u32);
                self.last_child_rect = stage;
            }
            if !self.video_child_visible {
                unsafe { ShowWindow(self.video_child_hwnd, SW_SHOW); }
                self.video_child_visible = true;
            }
        } else if self.video_child_visible {
            unsafe { ShowWindow(self.video_child_hwnd, SW_HIDE); }
            self.video_child_visible = false;
            self.last_child_rect = Rect::empty();
        }
    }

    fn start_demo(&mut self) {
        self.stop_demo();
        self.video_track_stopped = false;
        self.app.screen = ScreenMode::Session;
        self.update_child_video_geometry();

        let layout = compute_session_layout(
            self.viewport_w,
            self.viewport_h,
            self.dpi_scale,
            self.app.sidebar_open,
            self.app.fullscreen,
        );
        let stage = layout.video_stage;
        let vp_w = stage.w.max(320) as u32;
        let vp_h = stage.h.max(240) as u32;

        unsafe {
            MoveWindow(self.video_child_hwnd, stage.x, stage.y, stage.w.max(16), stage.h.max(16), 0);
            ShowWindow(self.video_child_hwnd, SW_SHOW);
        }
        self.video_child_visible = true;
        self.last_child_rect = stage;

        let (vid_w, vid_h, fps) = if self.config.ci_smoke {
            (320, 240, 30)
        } else {
            (self.app.settings.demo_video_width, self.app.settings.demo_video_height, self.app.settings.demo_fps)
        };

        let res = self.viewer.start_embedded(
            self.video_child_hwnd,
            vp_w,
            vp_h,
            vid_w,
            vid_h,
            fps,
            self.app.settings.sample_rate,
            self.app.settings.bit_depth,
            self.app.settings.buffer_ms,
            self.app.settings.force_sw_decode,
            self.config.force_warp,
            self.app.settings.use_null_audio_ci || self.config.use_null_audio_ci,
            self.config.allow_missing_mf || self.config.ci_smoke,
        );

        match res {
            Ok(()) => {
                self.sync_shared_gain();
                let mut src = Box::new(LocalSyntheticDemoSource::new(
                    Arc::clone(&self.shared_meters),
                    vid_w,
                    vid_h,
                    fps,
                    self.app.settings.sample_rate,
                    self.app.settings.bit_depth,
                ));
                let sink: Arc<dyn MediaSink> = Arc::new(self.viewer.submitter());
                let _ = src.start(sink);
                self.active_source = Some(src);
                self.app.telemetry.running = true;
                self.app.telemetry.last_error.clear();
                self.app.status_notice = format!("Local Demo running ({}x{}@{}fps, {}).", vid_w, vid_h, fps, self.app.settings.requested_format_short());
            }
            Err(e) => {
                self.app.telemetry.running = false;
                self.app.telemetry.last_error = e.clone();
                self.app.status_notice = format!("Start Local Demo error: {e}");
                unsafe { ShowWindow(self.video_child_hwnd, SW_HIDE); }
                self.video_child_visible = false;
            }
        }
        self.app.dirty = true;
        self.invalidate_all();
    }

    fn stop_demo(&mut self) {
        if let Some(mut src) = self.active_source.take() {
            src.stop();
        }
        if self.viewer.is_started() {
            let drain_start = Instant::now();
            while drain_start.elapsed() < Duration::from_millis(80) {
                let _ = self.viewer.pump();
                if self.viewer.is_drained() {
                    break;
                }
                thread::sleep(Duration::from_millis(2));
            }
            self.last_metrics = self.viewer.metrics();
            self.viewer.stop();
        }
        self.app.telemetry.running = false;
        if self.video_child_visible {
            unsafe { ShowWindow(self.video_child_hwnd, SW_HIDE); }
            self.video_child_visible = false;
            self.last_child_rect = Rect::empty();
        }
        for src in &mut self.app.audio_sources {
            src.meter.reset();
        }
        self.app.dirty = true;
        self.invalidate_all();
    }

    fn apply_fullscreen_state(&mut self, enable: bool) {
        if self.hwnd.is_null() {
            return;
        }
        unsafe {
            if enable {
                self.saved_style = GetWindowLongW(self.hwnd, GWL_STYLE);
                self.saved_placement.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
                GetWindowPlacement(self.hwnd, &mut self.saved_placement);

                let mon = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(mon, &mut mi) != 0 {
                    SetWindowLongW(
                        self.hwnd,
                        GWL_STYLE,
                        (self.saved_style & !(WS_OVERLAPPEDWINDOW as i32))
                            | (WS_POPUP as i32)
                            | (WS_VISIBLE as i32)
                            | (WS_CLIPCHILDREN as i32),
                    );
                    SetWindowPos(
                        self.hwnd,
                        ptr::null_mut(),
                        mi.rcMonitor.left,
                        mi.rcMonitor.top,
                        mi.rcMonitor.right - mi.rcMonitor.left,
                        mi.rcMonitor.bottom - mi.rcMonitor.top,
                        SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                    );
                }
            } else if self.saved_style != 0 {
                SetWindowLongW(self.hwnd, GWL_STYLE, self.saved_style);
                SetWindowPlacement(self.hwnd, &self.saved_placement);
                SetWindowPos(
                    self.hwnd,
                    ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                );
            }
        }
    }

    fn refresh_telemetry_and_meters(&mut self) {
        let mut need_repaint = false;

        let now = Instant::now();
        let elapsed_s = now.duration_since(self.cpu_sample_time).as_secs_f64();
        if elapsed_s >= 0.25 {
            let cur_cpu = query_process_cpu_time_100ns();
            let delta_cpu_s = (cur_cpu.saturating_sub(self.cpu_sample_100ns)) as f64 / 10_000_000.0;
            let num_cpus = thread::available_parallelism().map(|n| n.get() as f64).unwrap_or(1.0);
            self.app.telemetry.cpu_percent = ((delta_cpu_s / elapsed_s) * 100.0 / num_cpus).clamp(0.0, 100.0);
            let (ws_mb, priv_mb) = query_process_memory_mb();
            self.app.telemetry.working_set_mb = ws_mb;
            self.app.telemetry.private_bytes_mb = priv_mb;
            self.cpu_sample_time = now;
            self.cpu_sample_100ns = cur_cpu;
            if self.app.screen == ScreenMode::Session {
                need_repaint = true;
            }
        }

        if self.viewer.is_started() {
            let pl = f32::from_bits(self.shared_meters.peak_l_bits.load(Ordering::Relaxed));
            let pr = f32::from_bits(self.shared_meters.peak_r_bits.load(Ordering::Relaxed));
            let rl = f32::from_bits(self.shared_meters.rms_l_bits.load(Ordering::Relaxed));
            let rr = f32::from_bits(self.shared_meters.rms_r_bits.load(Ordering::Relaxed));
            for src in &mut self.app.audio_sources {
                if src.kind == SourceKind::MusicDaw {
                    if src.meter.update_levels(pl, pr, rl, rr) {
                        need_repaint = true;
                    }
                } else if src.meter.decay_tick() {
                    need_repaint = true;
                }
            }

            let m = self.viewer.metrics();
            self.last_metrics = m;
            self.app.telemetry.gpu_adapter = cstr_buf(&m.gpu_adapter);
            self.app.telemetry.active_decode_path = decode_path_name(m.active_decode_path).to_string();
            self.app.telemetry.audio_device_name = cstr_buf(&m.audio_device_name);
            self.app.telemetry.actual_audio_format = cstr_buf(&m.audio_requested_format);
            self.app.telemetry.audio_mix_format = cstr_buf(&m.audio_mix_format);
            self.app.telemetry.achieved_fps = m.achieved_video_fps;
            self.app.telemetry.decode_p50_ms = m.decode_time_us.p50_us / 1000.0;
            self.app.telemetry.render_p50_ms = m.render_time_us.p50_us / 1000.0;
            self.app.telemetry.frames_decoded = m.video_frames_decoded;
            self.app.telemetry.frames_rendered = m.video_frames_rendered;
            self.app.telemetry.audio_frames_rendered = m.audio_frames_rendered;
            self.app.telemetry.steady_underruns = m.audio_underrun_steady_state_events;
            self.app.telemetry.total_underruns = m.audio_underrun_events;
            self.app.telemetry.physical_hw_verified = m.physical_hw_verified != 0;
        }

        if need_repaint || self.app.dirty {
            self.app.dirty = false;
            self.invalidate_all();
        }
    }

    fn dispatch_mouse_down(&mut self, source_hwnd: HWND, x: i32, y: i32) {
        let hits = if source_hwnd == self.hwnd {
            self.main_hits.clone()
        } else if source_hwnd == self.invite_hwnd {
            self.invite_hits.clone()
        } else if source_hwnd == self.settings_hwnd {
            self.settings_hits.clone()
        } else if source_hwnd == self.floating_mixer_hwnd {
            self.floating_mixer_hits.clone()
        } else {
            return;
        };

        let mut clicked_join = false;
        for hit in hits.iter().rev() {
            if hit.rect.contains(x, y) {
                match hit.kind {
                    HitKind::Action(act) => {
                        self.app.focus_join_input = false;
                        self.apply_ui_action(act);
                    }
                    HitKind::FocusJoinInput => {
                        clicked_join = true;
                        self.app.focus_join_input = true;
                        self.invalidate_all();
                    }
                    HitKind::SourceGainSlider { source_id, track_rect } => {
                        self.dragging_slider = Some((source_hwnd, source_id, track_rect));
                        unsafe { SetCapture(source_hwnd); }
                        self.update_slider_from_x(source_id, track_rect, x);
                    }
                }
                return;
            }
        }
        if source_hwnd == self.hwnd && !clicked_join && self.app.focus_join_input {
            self.app.focus_join_input = false;
            self.invalidate_all();
        }
    }

    fn update_slider_from_x(&mut self, source_id: u32, track: Rect, x: i32) {
        if track.w <= 1 {
            return;
        }
        let norm = ((x - track.x) as f32 / (track.w as f32)).clamp(0.0, 1.0);
        let db = -60.0 + norm * 66.0;
        self.apply_ui_action(UiAction::SetSourceGainDb(source_id, db));
    }

    fn handle_keydown(&mut self, vk: usize) {
        let ctrl = unsafe { (GetKeyState(VK_CONTROL) as u16 & 0x8000) != 0 };
        let alt = unsafe { (GetKeyState(VK_MENU) as u16 & 0x8000) != 0 };

        if self.app.focus_join_input && self.app.screen == ScreenMode::Home {
            if vk == VK_BACK {
                self.apply_ui_action(UiAction::JoinCodeBackspace);
                return;
            } else if vk == VK_RETURN {
                self.apply_ui_action(UiAction::AttemptJoinOffline);
                return;
            } else if vk == VK_ESCAPE {
                self.app.focus_join_input = false;
                self.invalidate_all();
                return;
            }
        }

        if self.app.screen == ScreenMode::Home {
            if vk == VK_TAB {
                self.apply_ui_action(UiAction::CycleHomeFocus);
                return;
            }
            if vk == VK_RETURN && !self.app.focus_join_input {
                self.apply_ui_action(UiAction::ActivateFocusedHomeControl);
                return;
            }
        }

        if vk == VK_F11 || (alt && vk == VK_RETURN) {
            self.apply_ui_action(UiAction::ToggleFullscreen);
        } else if vk == VK_ESCAPE {
            self.apply_ui_action(UiAction::EscapeKey);
        } else if ctrl && vk == VK_OEM_COMMA {
            self.apply_ui_action(UiAction::OpenSettingsWindow(SettingsTab::Audio));
        } else if ctrl && vk == ('D' as usize) && self.app.screen == ScreenMode::Session {
            self.apply_ui_action(UiAction::ToggleDiagnosticsHud);
        } else if ctrl && vk == ('M' as usize) && self.app.screen == ScreenMode::Session {
            self.apply_ui_action(UiAction::ToggleSidebarTab(SidebarTab::Audio));
        } else if !ctrl && vk == ('M' as usize) && self.app.screen == ScreenMode::Session {
            self.apply_ui_action(UiAction::ToggleSourceMute(2)); // Music/DAW mute
        } else if !ctrl && vk == ('T' as usize) && self.app.screen == ScreenMode::Session {
            self.apply_ui_action(UiAction::ToggleSourceMute(1)); // Talkback mute
        } else if vk == VK_SPACE && self.app.screen == ScreenMode::Home && !self.app.focus_join_input {
            self.apply_ui_action(UiAction::OpenPreflight);
        }
    }

    fn aux_kind(&self, hwnd: HWND) -> Option<AuxWindowKind> {
        if hwnd == self.invite_hwnd {
            Some(AuxWindowKind::Invite)
        } else if hwnd == self.settings_hwnd {
            Some(AuxWindowKind::Settings)
        } else if hwnd == self.floating_mixer_hwnd {
            Some(AuxWindowKind::FloatingMixer)
        } else {
            None
        }
    }
}

unsafe extern "system" fn video_child_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn aux_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lp as *const CREATESTRUCTW;
        if !cs.is_null() && !(*cs).lpCreateParams.is_null() {
            let param = &*((*cs).lpCreateParams as *const AuxCreateParam);
            let state = param.state;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
            if !state.is_null() {
                match param.kind {
                    AuxWindowKind::Invite => (*state).invite_hwnd = hwnd,
                    AuxWindowKind::Settings => (*state).settings_hwnd = hwnd,
                    AuxWindowKind::FloatingMixer => (*state).floating_mixer_hwnd = hwnd,
                }
            }
        }
        return DefWindowProcW(hwnd, msg, wp, lp);
    }

    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ShellWindowState;
    if msg == WM_NCDESTROY {
        if !state_ptr.is_null() {
            let st = &mut *state_ptr;
            if st.invite_hwnd == hwnd { st.invite_hwnd = ptr::null_mut(); }
            if st.settings_hwnd == hwnd { st.settings_hwnd = ptr::null_mut(); }
            if st.floating_mixer_hwnd == hwnd { st.floating_mixer_hwnd = ptr::null_mut(); }
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    if state_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let state = &mut *state_ptr;

    match msg {
        WM_ERASEBKGND => 1,
        WM_PRINTCLIENT => {
            let hdc = wp as HDC;
            if !hdc.is_null() {
                let mut rc = RECT::default();
                GetClientRect(hwnd, &mut rc);
                let w = rc.right - rc.left;
                let h = rc.bottom - rc.top;
                match state.aux_kind(hwnd) {
                    Some(AuxWindowKind::Invite) => {
                        let _ = paint_invite_window(hdc, w, h, state.dpi_scale, &state.app);
                    }
                    Some(AuxWindowKind::Settings) => {
                        let _ = paint_settings_window(hdc, w, h, state.dpi_scale, &state.app);
                    }
                    Some(AuxWindowKind::FloatingMixer) => {
                        let _ = paint_floating_mixer_window(hdc, w, h, state.dpi_scale, &state.app);
                    }
                    None => {}
                }
            }
            0
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                let mut rc = RECT::default();
                GetClientRect(hwnd, &mut rc);
                let w = rc.right - rc.left;
                let h = rc.bottom - rc.top;
                match state.aux_kind(hwnd) {
                    Some(AuxWindowKind::Invite) => {
                        state.invite_hits = paint_invite_window(hdc, w, h, state.dpi_scale, &state.app);
                    }
                    Some(AuxWindowKind::Settings) => {
                        state.settings_hits = paint_settings_window(hdc, w, h, state.dpi_scale, &state.app);
                    }
                    Some(AuxWindowKind::FloatingMixer) => {
                        state.floating_mixer_hits = paint_floating_mixer_window(hdc, w, h, state.dpi_scale, &state.app);
                    }
                    None => {}
                }
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lp & 0xFFFF) as i16 as i32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            state.dispatch_mouse_down(hwnd, x, y);
            0
        }
        WM_MOUSEMOVE => {
            if let Some((cap_h, src_id, track)) = state.dragging_slider {
                if cap_h == hwnd {
                    let x = (lp & 0xFFFF) as i16 as i32;
                    state.update_slider_from_x(src_id, track, x);
                }
            }
            0
        }
        WM_LBUTTONUP => {
            if let Some((cap_h, _, _)) = state.dragging_slider {
                if cap_h == hwnd {
                    state.dragging_slider = None;
                    ReleaseCapture();
                }
            }
            0
        }
        WM_KEYDOWN => {
            if wp == VK_ESCAPE {
                match state.aux_kind(hwnd) {
                    Some(AuxWindowKind::Invite) => state.apply_ui_action(UiAction::CloseInviteWindow),
                    Some(AuxWindowKind::Settings) => state.apply_ui_action(UiAction::CloseSettingsWindow),
                    Some(AuxWindowKind::FloatingMixer) => state.apply_ui_action(UiAction::CloseFloatingMixer),
                    None => {}
                }
            }
            0
        }
        WM_CLOSE => {
            match state.aux_kind(hwnd) {
                Some(AuxWindowKind::Invite) => state.apply_ui_action(UiAction::CloseInviteWindow),
                Some(AuxWindowKind::Settings) => state.apply_ui_action(UiAction::CloseSettingsWindow),
                Some(AuxWindowKind::FloatingMixer) => state.apply_ui_action(UiAction::CloseFloatingMixer),
                None => {
                    DestroyWindow(hwnd);
                }
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn shell_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lp as *const CREATESTRUCTW;
        if !cs.is_null() && !(*cs).lpCreateParams.is_null() {
            let state = (*cs).lpCreateParams as *mut ShellWindowState;
            (*state).hwnd = hwnd;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
        }
        return DefWindowProcW(hwnd, msg, wp, lp);
    }

    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ShellWindowState;
    if msg == WM_NCDESTROY {
        if !state_ptr.is_null() {
            (*state_ptr).hwnd = ptr::null_mut();
            (*state_ptr).close_requested = true;
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        return DefWindowProcW(hwnd, msg, wp, lp);
    }

    if state_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let state = &mut *state_ptr;

    match msg {
        WM_ERASEBKGND => 1,
        WM_PRINTCLIENT => {
            let hdc = wp as HDC;
            if !hdc.is_null() && !state.minimized && state.viewport_w > 0 && state.viewport_h > 0 {
                let _ = paint_main_window(
                    hdc,
                    state.viewport_w,
                    state.viewport_h,
                    state.dpi_scale,
                    &state.app,
                    state.video_child_visible,
                    state.video_track_stopped,
                );
            }
            0
        }
        WM_GETMINMAXINFO => {
            let mmi = lp as *mut MINMAXINFO;
            if !mmi.is_null() {
                (*mmi).ptMinTrackSize.x = 760;
                (*mmi).ptMinTrackSize.y = 520;
                // Allow requested test sizes (e.g. 1280x800) even on smaller CI virtual monitors.
                (*mmi).ptMaxTrackSize.x = (*mmi).ptMaxTrackSize.x.max(state.config.width + 128);
                (*mmi).ptMaxTrackSize.y = (*mmi).ptMaxTrackSize.y.max(state.config.height + 128);
            }
            0
        }
        WM_DPICHANGED => {
            let new_dpi = (wp & 0xFFFF) as u32;
            state.dpi_scale = (new_dpi as f32 / 96.0).clamp(1.0, 3.0);
            let suggested = lp as *const RECT;
            if !suggested.is_null() {
                SetWindowPos(
                    hwnd,
                    ptr::null_mut(),
                    (*suggested).left,
                    (*suggested).top,
                    (*suggested).right - (*suggested).left,
                    (*suggested).bottom - (*suggested).top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            state.update_child_video_geometry();
            state.invalidate_all();
            0
        }
        WM_SIZE => {
            state.minimized = wp == SIZE_MINIMIZED || IsIconic(hwnd) != 0;
            state.viewport_w = (lp & 0xFFFF) as i16 as i32;
            state.viewport_h = ((lp >> 16) & 0xFFFF) as i16 as i32;
            state.update_child_video_geometry();
            state.invalidate_all();
            0
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() && !state.minimized && state.viewport_w > 0 && state.viewport_h > 0 {
                state.main_hits = paint_main_window(
                    hdc,
                    state.viewport_w,
                    state.viewport_h,
                    state.dpi_scale,
                    &state.app,
                    state.video_child_visible,
                    state.video_track_stopped,
                );
                state.redraw_count += 1;
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lp & 0xFFFF) as i16 as i32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            state.dispatch_mouse_down(hwnd, x, y);
            0
        }
        WM_MOUSEMOVE => {
            if let Some((cap_h, src_id, track)) = state.dragging_slider {
                if cap_h == hwnd {
                    let x = (lp & 0xFFFF) as i16 as i32;
                    state.update_slider_from_x(src_id, track, x);
                }
            }
            0
        }
        WM_LBUTTONUP => {
            if let Some((cap_h, _, _)) = state.dragging_slider {
                if cap_h == hwnd {
                    state.dragging_slider = None;
                    ReleaseCapture();
                }
            }
            0
        }
        WM_CHAR => {
            if state.app.focus_join_input && state.app.screen == ScreenMode::Home {
                if let Some(ch) = char::from_u32(wp as u32) {
                    if !ch.is_control() {
                        state.apply_ui_action(UiAction::JoinCodeChanged(ch));
                    }
                }
            }
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            state.handle_keydown(wp);
            0
        }
        WM_CLOSE => {
            state.close_requested = true;
            0
        }
        WM_DESTROY => {
            state.close_requested = true;
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn pump_win32_messages() -> bool {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            if msg.message == WM_QUIT {
                return false;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    true
}

fn resize_client_to(hwnd: HWND, client_w: i32, client_h: i32) {
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
    let mut rc = RECT { left: 0, top: 0, right: client_w, bottom: client_h };
    unsafe {
        AdjustWindowRectEx(&mut rc, style, 0, 0);
        SetWindowPos(
            hwnd,
            ptr::null_mut(),
            0,
            0,
            rc.right - rc.left,
            rc.bottom - rc.top,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out
}


fn start_quic_viewer(state:&mut ShellWindowState,p:&tailremote_hybrid_pcm_lab::loopback::Prepared,src:&mut crate::quic_bridge::QuicSource)->Result<(),String>{
    let s=p.session;
    if s.sample_format!=tailremote_hybrid_pcm_lab::adapter::PCM_S16LE||s.channels!=2||s.talkback_authorized!=0||s.music_authorized!=1||p.policy.sample_rate!=s.sample_rate{
        return Err("unsupported authenticated localhost offer".into())
    }
    state.app.screen=ScreenMode::Session;
    state.video_track_stopped=false;
    state.app.loopback_demo=true;
    state.app.settings.sample_rate=s.sample_rate;
    state.app.settings.bit_depth=16;
    state.app.settings.codec_mode=if p.policy.hybrid{AudioCodecMode::Hybrid}else{AudioCodecMode::Pcm};
    state.app.settings.buffer_ms=80; // local DLL ring; test only, not a latency claim
    state.app.settings.use_null_audio_ci=true;
    state.app.settings.force_sw_decode=true;
    state.app.settings.demo_video_width=s.width;state.app.settings.demo_video_height=s.height;state.app.settings.demo_fps=s.fps_num;
    state.app.loopback_status=format!("{} · validated offer · waiting for local viewer",state.app.settings.requested_format_short());
    for row in &mut state.app.audio_sources{row.owner_name="Localhost synthetic host".into();if row.kind==SourceKind::MusicDaw{row.detail="Authenticated received PCM (no physical device)".into();}}
    state.update_child_video_geometry();
    let layout=compute_session_layout(state.viewport_w,state.viewport_h,state.dpi_scale,state.app.sidebar_open,state.app.fullscreen);
    let stage=layout.video_stage;
    unsafe{MoveWindow(state.video_child_hwnd,stage.x,stage.y,stage.w.max(16),stage.h.max(16),0);ShowWindow(state.video_child_hwnd,SW_SHOW);}
    state.video_child_visible=true;state.last_child_rect=stage;
    // Strict actual Microsoft H264 decoder + WARP + null-paced audio; no
    // allow_missing_mf path and no hardware/physical audio claim.
    state.viewer.start_embedded(state.video_child_hwnd,stage.w.max(320) as u32,stage.h.max(240) as u32,
      s.width,s.height,s.fps_num,s.sample_rate,16,80,true,true,true,false)?;
    let sink:Arc<dyn MediaSink>=Arc::new(state.viewer.submitter());
    src.start(sink)?; // Only now does network worker echo policy + auto PLAY.
    state.app.telemetry.running=true;state.app.telemetry.last_error.clear();state.invalidate_all();Ok(())
}

fn run_quic_loopback_passes(state:&mut ShellWindowState)->Result<(),String>{
    use tailremote_hybrid_pcm_lab::loopback::OwnerPolicy;
    use crate::quic_bridge::{QuicSource,MeterFn};
    let host=std::env::current_exe().map_err(|e|e.to_string())?.with_file_name("tailremote-loopback-host.exe");
    if !host.is_file(){return Err(format!("Missing colocated localhost host binary: {}",host.display()))}
    let mut reports=Vec::new();let mut prior=None;
    // Owner explicitly authorizes these two local synthetic profiles via the
    // special --quic-loopback-smoke switch. There is no live invitation/UI
    // permission path, no hidden physical device or network peer.
    let policies=[OwnerPolicy{sample_rate:48000,hybrid:false,seconds:3,impair:false},
                  OwnerPolicy{sample_rate:44100,hybrid:true,seconds:6,impair:true}];
    state.app.screen=ScreenMode::Session;state.app.loopback_demo=true;
    for (i,policy) in policies.into_iter().enumerate(){
        let shared=state.shared_meters.clone();
        let meter:MeterFn=Arc::new(move|pcm|{
          let (pl,pr,rl,rr)=measure_pcm_stereo_dbfs(pcm,16,1.0);
          shared.peak_l_bits.store(pl.to_bits(),Ordering::Relaxed);shared.peak_r_bits.store(pr.to_bits(),Ordering::Relaxed);
          shared.rms_l_bits.store(rl.to_bits(),Ordering::Relaxed);shared.rms_r_bits.store(rr.to_bits(),Ordering::Relaxed);
        });
        state.app.loopback_status=format!("{} / 16-bit · authenticated localhost preflight",policy.sample_rate);state.invalidate_all();
        let mut src=QuicSource::launch(host.clone(),policy,(i+1) as u64,prior,meter)?;
        let wait=Instant::now();
        let prepared=loop{
            if !pump_win32_messages()||state.close_requested{return Err("localhost smoke cancelled".into())}
            if let Some(event)=src.try_prepare(){break event?;}
            if let Some(Err(e))=src.result(){return Err(e);}
            if wait.elapsed()>Duration::from_secs(16){return Err("bounded localhost preflight timeout".into())}
            thread::sleep(Duration::from_millis(5));
        };
        start_quic_viewer(state,&prepared,&mut src)?;
        let started=Instant::now();let mut last_hud=Instant::now();let mut explicit_keyframe=false;
        let mut dll_keyframe_notifications=0u64;
        let shot=if i==0{state.config.capture_session_collapsed_bmp.clone()}else{state.config.capture_loopback_hybrid_bmp.clone()};
        let mut captured=false;
        let mut source_hidden=false;
        let report=loop{
            if !pump_win32_messages()||state.close_requested{return Err("localhost smoke cancelled".into())}
            // VEND is terminal for this negotiated video generation. Hide
            // the actual child HWND before another pump, then paint the
            // parent-owned neutral "Source ended" stage. Audio continues;
            // pending decoder buffers cannot re-expose the hidden window.
            if src.video_stopped()&&!state.video_track_stopped{
                state.video_track_stopped=true;
                state.update_child_video_geometry();
                state.invalidate_all();unsafe{UpdateWindow(state.hwnd);}
                // Re-layout cannot resurrect a source from this generation.
                state.update_child_video_geometry();
                source_hidden=!state.video_child_visible&&unsafe{GetWindowLongW(state.video_child_hwnd,GWL_STYLE) as u32&WS_VISIBLE==0};
                if !source_hidden{return Err("authenticated stopped video child was not hidden".into())}
            }
            let _=state.viewer.pump();
            let n=state.viewer.take_keyframe_requests();
            if n>0{dll_keyframe_notifications+=n;src.request_keyframe("DLL requested fresh IDR");}
            // Independently exercise the reliable generic request path once.
            // Every AU is already independently decodable, so no codec change.
            if !explicit_keyframe&&started.elapsed()>Duration::from_millis(400){
                src.request_keyframe("localhost test request");explicit_keyframe=true;
            }
            if last_hud.elapsed()>Duration::from_millis(80){
                state.app.loopback_status=src.mode_text();
                state.refresh_telemetry_and_meters();state.invalidate_all();last_hud=Instant::now();
            }
            if !captured&&started.elapsed()>Duration::from_millis(if i==0{1000}else{3200})&&state.viewer.metrics().video_frames_rendered>=10{
                if let Some(path)=shot.as_ref(){
                    state.app.loopback_status=src.mode_text();state.refresh_telemetry_and_meters();state.invalidate_all();let _=pump_win32_messages();
                    if state.video_track_stopped{capture_window_bmp(state.hwnd,path)?;}else{capture_loopback_window_bmp(state.hwnd,path)?;}
                }
                captured=true;
            }
            if let Some(r)=src.result(){break r?;}
            if started.elapsed()>Duration::from_secs(u64::from(policy.seconds)+12){return Err("bounded localhost media timeout".into())}
            thread::sleep(Duration::from_millis(2));
        };
        if report.quality.video_stopped&&(!source_hidden||!state.video_track_stopped){return Err("stopped source was not visibly cleared".into())}
        src.stop(); // join transport/callbacks before viewer is ever stopped
        let drain=Instant::now();while !state.viewer.is_drained()&&drain.elapsed()<Duration::from_secs(2){
            if !pump_win32_messages()||state.close_requested{return Err("localhost drain cancelled".into())}
            let _=state.viewer.pump();thread::sleep(Duration::from_millis(2));
        }
        let m=state.viewer.metrics();state.refresh_telemetry_and_meters();
        state.app.loopback_status=src.mode_text();state.invalidate_all();let _=pump_win32_messages();
        unsafe{UpdateWindow(state.hwnd);}
        if !captured{if let Some(p)=shot.as_ref(){if state.video_track_stopped{capture_window_bmp(state.hwnd,p)?;}else{capture_loopback_window_bmp(state.hwnd,p)?;}}}
        let expected=prepared.session.total_audio_frames;
        // An actual decode/render and paced PCM output are mandatory. No
        // acceptance based merely on nonzero bytes or a black screenshot.
        let renderer_ok=m.active_decode_path==crate::viewer_ffi::TRV_DECODE_PATH_SOFTWARE_CPU_FALLBACK
          &&m.is_warp_adapter!=0&&m.active_audio_backend==crate::viewer_ffi::TRV_AUDIO_BACKEND_NULL_PACED_CI_ONLY
          &&m.physical_hw_verified==0&&m.video_frames_decoded>=8&&m.video_frames_rendered>=5
          &&m.video_decode_errors==0&&m.audio_frames_written>=expected*8/10&&m.audio_frames_rendered>=expected*8/10
          &&m.audio_underrun_steady_state_events==0;
        let transport_ok=report.prepared.host_pid!=report.prepared.viewer_pid&&report.child_exit_success&&report.host.max_fragments>=2
          &&report.host.video_fragments>report.host.video_aus&&report.dispatch.accepted_video>=8&&report.host.feedback_messages>0
          &&report.host.keyframe_requests>0&&report.closed_handle_rejected&&(i==0||report.stale_epoch_rejected)
          &&report.dispatch.sink_rejected_audio==0&&report.dispatch.sink_rejected_video==0
          &&if i==0{report.exact_digest_match}else{report.quality.quality_blocks[2]>0
           &&report.quality.quality_blocks[4]+report.quality.quality_blocks[5]>0&&report.status_history.len()>1};
        let mut row=serde_json::json!({
          "pass":i+1,"profile":policy,"transport":report,"renderer_ok":renderer_ok,"transport_ok":transport_ok,
          "viewer":{"decoder":cstr_buf(&m.decoder_name),"active_decode_path":decode_path_name(m.active_decode_path),
           "gpu_adapter":cstr_buf(&m.gpu_adapter),"warp":m.is_warp_adapter!=0,"audio_backend":m.active_audio_backend,
           "physical_hw_verified":m.physical_hw_verified!=0,"actual_audio_format":cstr_buf(&m.audio_requested_format),
           "video_packets_submitted":m.video_packets_submitted,"video_decoded":m.video_frames_decoded,"video_rendered":m.video_frames_rendered,
           "video_decode_errors":m.video_decode_errors,"video_queue_drop":m.video_packets_dropped_queue,
           "audio_packets_submitted":m.audio_packets_submitted,"audio_frames_written":m.audio_frames_written,"audio_frames_rendered":m.audio_frames_rendered,
           "audio_queue_drop":m.audio_packets_dropped_queue,"audio_ring_dropped":m.audio_frames_dropped_ring_overflow,
           "audio_underruns_steady":m.audio_underrun_steady_state_events,"audio_underruns_total":m.audio_underrun_events,
           "audio_underruns_startup":m.audio_underrun_startup_events,"audio_underruns_drain":m.audio_underrun_drain_events,
           "audio_underrun_frames_startup":m.audio_underrun_startup_frames,"audio_underrun_frames_steady":m.audio_underrun_steady_state_frames,
           "audio_underrun_frames_drain":m.audio_underrun_drain_frames,"audio_ring_peak_frames":m.audio_ring_peak_frames,
           "av_clock_delta_avg_us":m.av_clock_delta_us.avg_us,
           "av_clock_delta_min_us":m.av_clock_delta_us.min_us,"av_clock_delta_max_us":m.av_clock_delta_us.max_us,
           "decode_p50_us":m.decode_time_us.p50_us,"render_p50_us":m.render_time_us.p50_us,
           "dll_keyframe_notifications":dll_keyframe_notifications,"explicit_test_keyframe":explicit_keyframe,
           "drained":state.viewer.is_drained(),"screenshot":shot}
        });
        // Keep the existing large json! expression below macro recursion limits.
        row["viewer"]["video_track_stopped"]=serde_json::Value::Bool(state.video_track_stopped);
        row["viewer"]["video_hidden_after_stop"]=serde_json::Value::Bool(source_hidden);
        println!("{}",serde_json::to_string(&row).map_err(|e|e.to_string())?);
        reports.push(row);
        prior=Some((prepared.session.generation,prepared.session.epoch));
        state.stop_demo(); // source already stopped; native UI owner thread
        let overall=serde_json::json!({"mode":"encrypted_localhost_synthetic_quic_independent_processes", "external_hwnd_embedded":true,
         "physical_hw_verified":false,"external_ports":false,"physical_capture":false,"passes":reports});
        if let Some(path)=state.config.json_report_path.as_ref(){
            let body=serde_json::to_vec_pretty(&overall).map_err(|e|e.to_string())?;
            std::fs::write(path,body).map_err(|e|format!("localhost report: {e}"))?;
        }
        if !renderer_ok||!transport_ok{return Err(format!("localhost smoke gate failed (pass {} renderer_ok={renderer_ok}, transport_ok={transport_ok})",i+1))}
    }
    Ok(())
}

pub fn run_studio_shell(config: ShellConfig) -> Result<(), String> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 as *mut c_void);
    }

    let viewer = EmbeddedViewer::new()?;
    let hinst = unsafe { GetModuleHandleW(ptr::null()) };

    let parent_cls = to_wide_null("TailRemoteStudioShellV2MainClass");
    let child_cls = to_wide_null("TailRemoteStudioShellV2VideoClass");
    let aux_cls = to_wide_null("TailRemoteStudioShellV2AuxClass");

    unsafe {
        for (cls, proc_fn) in [
            (&parent_cls, shell_wndproc as WNDPROC),
            (&child_cls, video_child_wndproc as WNDPROC),
            (&aux_cls, aux_wndproc as WNDPROC),
        ] {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(proc_fn),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: ptr::null_mut(),
                hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
                hbrBackground: ptr::null_mut(),
                lpszMenuName: ptr::null(),
                lpszClassName: cls.as_ptr(),
                hIconSm: ptr::null_mut(),
            };
            if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(format!("RegisterClassExW failed: {}", GetLastError()));
            }
        }
    }

    let mut app_state = StudioAppState::new();
    app_state.settings.use_null_audio_ci = config.use_null_audio_ci || config.ci_smoke;

    let mut state = Box::new(ShellWindowState {
        config: config.clone(),
        hinst,
        hwnd: ptr::null_mut(),
        video_child_hwnd: ptr::null_mut(),
        invite_hwnd: ptr::null_mut(),
        settings_hwnd: ptr::null_mut(),
        floating_mixer_hwnd: ptr::null_mut(),
        aux_class_name: aux_cls,
        viewport_w: config.width,
        viewport_h: config.height,
        dpi_scale: 1.0,
        minimized: false,
        close_requested: false,
        saved_placement: WINDOWPLACEMENT::default(),
        saved_style: 0,
        app: app_state,
        main_hits: Vec::new(),
        invite_hits: Vec::new(),
        settings_hits: Vec::new(),
        floating_mixer_hits: Vec::new(),
        dragging_slider: None,
        viewer,
        active_source: None,
        shared_meters: Arc::new(SharedAudioMeterState::new()),
        video_child_visible: false,
        video_track_stopped: false,
        last_child_rect: Rect::empty(),
        cpu_sample_time: Instant::now(),
        cpu_sample_100ns: query_process_cpu_time_100ns(),
        last_metrics: TrvMetrics::default(),
        redraw_count: 0,
    });

    let title_w = to_wide_null(if config.quic_loopback_smoke { "TailRemote Studio — encrypted localhost synthetic test" } else { "TailRemote Studio" });
    let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
    let mut rc = RECT { left: 0, top: 0, right: config.width, bottom: config.height };
    unsafe { AdjustWindowRectEx(&mut rc, style, 0, 0); }

    let state_raw = (&mut *state) as *mut ShellWindowState as *mut c_void;
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            parent_cls.as_ptr(),
            title_w.as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rc.right - rc.left,
            rc.bottom - rc.top,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            state_raw,
        )
    };
    if hwnd.is_null() {
        return Err(format!("CreateWindowExW(parent) failed: GetLastError={}", unsafe { GetLastError() }));
    }
    state.hwnd = hwnd;

    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi >= 96 {
        state.dpi_scale = (dpi as f32 / 96.0).clamp(1.0, 3.0);
    }

    // Ensure exact requested client dimensions even on small virtual runner displays.
    resize_client_to(hwnd, config.width, config.height);

    // Real central child HWND hosting tailremote_native_viewer.dll via external_hwnd.
    let child_hwnd = unsafe {
        CreateWindowExW(
            0,
            child_cls.as_ptr(),
            ptr::null(),
            WS_CHILD | WS_CLIPSIBLINGS,
            0,
            0,
            320,
            240,
            hwnd,
            ptr::null_mut(),
            hinst,
            ptr::null_mut(),
        )
    };
    if child_hwnd.is_null() {
        unsafe { DestroyWindow(hwnd); }
        return Err(format!("CreateWindowExW(video child) failed: GetLastError={}", unsafe { GetLastError() }));
    }
    state.video_child_hwnd = child_hwnd;

    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
    }

    if config.quic_loopback_smoke {
        let result=run_quic_loopback_passes(&mut state);
        state.stop_demo();
        unsafe {
            if !state.video_child_hwnd.is_null(){DestroyWindow(state.video_child_hwnd);state.video_child_hwnd=ptr::null_mut();}
            if !state.hwnd.is_null(){DestroyWindow(state.hwnd);state.hwnd=ptr::null_mut();}
        }
        return result;
    }
    let mut smoke_stage = 0u32;
    let smoke_start = Instant::now();
    let mut last_tick = Instant::now();
    let mut pass1_frames_rendered = 0u64;
    let mut pass1_audio_rendered = 0u64;
    let mut pass2_frames_rendered = 0u64;
    let mut pass2_audio_rendered = 0u64;
    let mut smoke_error: Option<String> = None;

    while !state.close_requested {
        if !pump_win32_messages() {
            break;
        }
        let pump_flags = state.viewer.pump();

        if last_tick.elapsed() >= Duration::from_millis(80) {
            state.refresh_telemetry_and_meters();
            last_tick = Instant::now();
        }

        if config.ci_smoke {
            let elapsed_ms = smoke_start.elapsed().as_millis() as u64;
            let half_ms = ((config.duration_sec * 500.0) as u64).max(500);

            if smoke_stage == 0 && elapsed_ms >= 120 {
                // 1. Capture Home screen (hard assert non-blank)
                unsafe { UpdateWindow(hwnd); }
                if let Some(ref p) = config.capture_home_bmp {
                    if let Err(e) = capture_window_bmp(hwnd, p) {
                        smoke_error = Some(format!("Home capture failed: {e}"));
                        state.close_requested = true;
                        continue;
                    }
                }
                // Exercise Home keyboard Tab focus cycling
                state.apply_ui_action(UiAction::CycleHomeFocus);
                state.apply_ui_action(UiAction::CycleHomeFocus);

                // 2. Open Preflight screen -> capture (hard assert non-blank)
                state.apply_ui_action(UiAction::OpenPreflight);
                let _ = pump_win32_messages();
                unsafe { UpdateWindow(hwnd); }
                if let Some(ref p) = config.capture_preflight_bmp {
                    if let Err(e) = capture_window_bmp(hwnd, p) {
                        smoke_error = Some(format!("Preflight capture failed: {e}"));
                        state.close_requested = true;
                        continue;
                    }
                }
                // 3. Start Local Demo (Session with sidebar COLLAPSED & diagnostics OFF by default)
                state.apply_ui_action(UiAction::StartLocalDemo);
                if !state.viewer.is_started() {
                    smoke_error = Some(format!("CI smoke failed to start embedded viewer: {}", state.app.telemetry.last_error));
                    state.close_requested = true;
                } else {
                    smoke_stage = 1;
                }
            } else if smoke_stage == 1 && elapsed_ms >= 120 + half_ms {
                // 4. Capture Session (sidebar collapsed, clean HUD)
                state.refresh_telemetry_and_meters();
                let _ = pump_win32_messages();
                unsafe { UpdateWindow(hwnd); }
                if let Some(ref p) = config.capture_session_collapsed_bmp {
                    if let Err(e) = capture_window_bmp(hwnd, p) {
                        smoke_error = Some(format!("Session collapsed capture failed: {e}"));
                        state.close_requested = true;
                        continue;
                    }
                }
                let m1 = state.viewer.metrics();
                pass1_frames_rendered = m1.video_frames_rendered;
                pass1_audio_rendered = m1.audio_frames_rendered;

                // Exercise Diagnostics HUD toggle (Ctrl+D)
                state.apply_ui_action(UiAction::ToggleDiagnosticsHud);
                let _ = pump_win32_messages();
                state.apply_ui_action(UiAction::ToggleDiagnosticsHud);

                // 5. Open Audio Mixer sidebar -> capture Mixer expanded (hard assert non-blank)
                state.apply_ui_action(UiAction::ToggleSidebarTab(SidebarTab::Audio));
                let _ = pump_win32_messages();
                let _ = state.viewer.pump();
                unsafe { UpdateWindow(hwnd); }
                if let Some(ref p) = config.capture_mixer_expanded_bmp {
                    if let Err(e) = capture_window_bmp(hwnd, p) {
                        smoke_error = Some(format!("Mixer expanded capture failed: {e}"));
                        state.close_requested = true;
                        continue;
                    }
                }

                // 6. Test Floating/Pinned Mixer window (owned HWND, zero overlap with child HWND)
                state.apply_ui_action(UiAction::ToggleFloatingMixer);
                let _ = pump_win32_messages();
                if state.floating_mixer_hwnd.is_null() {
                    smoke_error = Some("Floating Mixer window failed to open".to_string());
                    state.close_requested = true;
                    continue;
                }
                state.apply_ui_action(UiAction::ToggleFloatingMixerPin);
                let _ = pump_win32_messages();
                state.apply_ui_action(UiAction::CloseFloatingMixer);
                let _ = pump_win32_messages();

                // 7. Open separate Invite modal window -> verify non-null, capture non-blank, test Copy Demo Preview, close
                state.apply_ui_action(UiAction::OpenInviteWindow);
                let _ = pump_win32_messages();
                if state.invite_hwnd.is_null() {
                    smoke_error = Some("Invite modal window failed to open".to_string());
                    state.close_requested = true;
                    continue;
                }
                unsafe { UpdateWindow(state.invite_hwnd); }
                if let Some(ref p) = config.capture_invite_bmp {
                    if let Err(e) = capture_window_bmp(state.invite_hwnd, p) {
                        smoke_error = Some(format!("Invite capture failed: {e}"));
                        state.close_requested = true;
                        continue;
                    }
                }
                state.apply_ui_action(UiAction::CopyInviteDemoLink);
                if !state.app.invite_copied_feedback {
                    smoke_error = Some("Invite Copy Demo Preview feedback not set".to_string());
                    state.close_requested = true;
                    continue;
                }
                state.apply_ui_action(UiAction::CloseInviteWindow);
                let _ = pump_win32_messages();
                if !state.invite_hwnd.is_null() {
                    smoke_error = Some("Invite window was not destroyed on close".to_string());
                    state.close_requested = true;
                    continue;
                }

                // 8. Open separate Settings window -> verify non-null, capture non-blank, exercise tabs, reconfigure 44.1k/16b/80ms + restart
                state.apply_ui_action(UiAction::OpenSettingsWindow(SettingsTab::Audio));
                let _ = pump_win32_messages();
                if state.settings_hwnd.is_null() {
                    smoke_error = Some("Settings window failed to open".to_string());
                    state.close_requested = true;
                    continue;
                }
                unsafe { UpdateWindow(state.settings_hwnd); }
                if let Some(ref p) = config.capture_settings_bmp {
                    if let Err(e) = capture_window_bmp(state.settings_hwnd, p) {
                        smoke_error = Some(format!("Settings capture failed: {e}"));
                        state.close_requested = true;
                        continue;
                    }
                }
                state.apply_ui_action(UiAction::SelectSettingsTab(SettingsTab::Video));
                state.apply_ui_action(UiAction::SelectSettingsTab(SettingsTab::Network));
                state.apply_ui_action(UiAction::SelectSettingsTab(SettingsTab::Permissions));
                state.apply_ui_action(UiAction::SelectSettingsTab(SettingsTab::Audio));
                state.apply_ui_action(UiAction::SetSampleRate(44100));
                state.apply_ui_action(UiAction::SetBitDepth(16));
                state.apply_ui_action(UiAction::SetBufferMs(80));
                state.apply_ui_action(UiAction::ApplySettings);
                state.apply_ui_action(UiAction::CloseSettingsWindow);
                let _ = pump_win32_messages();

                if !state.viewer.is_started() {
                    smoke_error = Some(format!("CI smoke failed on Settings restart: {}", state.app.telemetry.last_error));
                    state.close_requested = true;
                } else {
                    // 9. Exercise resize matrix (1200x700 -> 1024x768 -> 1280x800), fullscreen, minimize/restore
                    for &(rw, rh) in &[(1200, 700), (1024, 768), (config.width, config.height)] {
                        resize_client_to(hwnd, rw, rh);
                        let _ = pump_win32_messages();
                        let _ = state.viewer.pump();
                    }
                    state.apply_ui_action(UiAction::ToggleFullscreen);
                    let _ = pump_win32_messages();
                    state.apply_ui_action(UiAction::ToggleFullscreen);
                    let _ = pump_win32_messages();
                    unsafe { ShowWindow(hwnd, SW_MINIMIZE); }
                    let _ = pump_win32_messages();
                    unsafe { ShowWindow(hwnd, SW_RESTORE); }
                    let _ = pump_win32_messages();
                    smoke_stage = 2;
                }
            } else if smoke_stage == 2 && elapsed_ms >= 120 + half_ms * 2 {
                state.refresh_telemetry_and_meters();
                let m2 = state.viewer.metrics();
                pass2_frames_rendered = m2.video_frames_rendered;
                pass2_audio_rendered = m2.audio_frames_rendered;
                state.close_requested = true;
            }
        }

        if (pump_flags & TRV_PUMP_FLAG_FRAME_RENDERED) == 0 {
            thread::sleep(Duration::from_millis(2));
        }
    }

    // Measure clean shutdown / teardown duration
    let close_t0 = Instant::now();
    state.stop_demo();
    let final_metrics = state.last_metrics;
    let final_cpu = state.app.telemetry.cpu_percent;
    let (ws_mb, priv_mb) = query_process_memory_mb();
    let redraws = state.redraw_count;
    let dpi_final = state.dpi_scale;

    unsafe {
        for h_ref in [
            &mut state.invite_hwnd,
            &mut state.settings_hwnd,
            &mut state.floating_mixer_hwnd,
            &mut state.video_child_hwnd,
            &mut state.hwnd,
        ] {
            if !(*h_ref).is_null() {
                DestroyWindow(*h_ref);
                *h_ref = ptr::null_mut();
            }
        }
    }
    let close_ms = close_t0.elapsed().as_secs_f64() * 1000.0;

    let report_json = format!(
        "{{\n  \"mode\": \"{}\",\n  \"external_hwnd_embedded\": true,\n  \"viewport_width\": {},\n  \"viewport_height\": {},\n  \"dpi_scale\": {:.2},\n  \"ui_redraw_count\": {},\n  \"cpu_percent\": {:.2},\n  \"working_set_mb\": {:.2},\n  \"private_bytes_mb\": {:.2},\n  \"close_duration_ms\": {:.2},\n  \"gpu_adapter\": \"{}\",\n  \"active_decode_path\": \"{}\",\n  \"physical_hw_verified\": {},\n  \"decode_p50_us\": {:.2},\n  \"decode_p95_us\": {:.2},\n  \"render_p50_us\": {:.2},\n  \"render_p95_us\": {:.2},\n  \"achieved_video_fps\": {:.2},\n  \"pass1_video_frames_rendered\": {},\n  \"pass1_audio_frames_rendered\": {},\n  \"pass2_video_frames_rendered\": {},\n  \"pass2_audio_frames_rendered\": {},\n  \"steady_state_audio_underruns\": {},\n  \"total_audio_underruns\": {}\n}}\n",
        if config.ci_smoke { "ci_smoke_external_hwnd_v2" } else { "interactive" },
        config.width,
        config.height,
        dpi_final,
        redraws,
        final_cpu,
        ws_mb,
        priv_mb,
        close_ms,
        escape_json(&cstr_buf(&final_metrics.gpu_adapter)),
        decode_path_name(final_metrics.active_decode_path),
        if final_metrics.physical_hw_verified != 0 { "true" } else { "false" },
        final_metrics.decode_time_us.p50_us,
        final_metrics.decode_time_us.p95_us,
        final_metrics.render_time_us.p50_us,
        final_metrics.render_time_us.p95_us,
        final_metrics.achieved_video_fps,
        pass1_frames_rendered,
        pass1_audio_rendered,
        pass2_frames_rendered,
        pass2_audio_rendered,
        final_metrics.audio_underrun_steady_state_events,
        final_metrics.audio_underrun_events,
    );

    println!("{}", report_json);

    if let Some(ref path) = config.json_report_path {
        let mut f = File::create(path).map_err(|e| format!("Failed writing report {path}: {e}"))?;
        f.write_all(report_json.as_bytes()).map_err(|e| format!("Failed writing report {path}: {e}"))?;
    }

    if let Some(err) = smoke_error {
        return Err(err);
    }

    if config.ci_smoke {
        if pass1_audio_rendered == 0 || pass2_audio_rendered == 0 {
            return Err("CI smoke failed: expected audio frames rendered in both pass 1 (48k/24b) and pass 2 (44.1k/16b)".to_string());
        }
        if final_metrics.physical_hw_verified != 0 {
            return Err("CI smoke must not claim physical_hw_verified=true on WARP/null runner".to_string());
        }
    }

    Ok(())
}
