// TailRemote Native Studio Shell — Win32 Application Controller & Child HWND Lifecycle
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

use crate::paint::{capture_window_bmp, paint_shell, HitKind, HitTarget};
use crate::viewer_ffi::{
    cstr_buf, decode_path_name, synth_audio_pcm, synth_h264_au, EmbeddedViewer, TrvMetrics,
    TRV_PUMP_FLAG_FRAME_RENDERED, TRV_STATUS_OK, TRV_STATUS_OK_EVICTED_OLDEST,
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
use studio_ui_core::model::{ActionEffect, ChannelKind, ScreenMode, StudioAppState, UiAction};

#[derive(Clone, Debug)]
pub struct ShellConfig {
    pub width: i32,
    pub height: i32,
    pub ci_smoke: bool,
    pub force_warp: bool,
    pub use_null_audio_ci: bool,
    pub allow_missing_mf: bool,
    pub duration_sec: f64,
    pub json_report_path: Option<String>,
    pub capture_home_bmp: Option<String>,
    pub capture_session_bmp: Option<String>,
}

impl Default for ShellConfig {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 800,
            ci_smoke: false,
            force_warp: false,
            use_null_audio_ci: false,
            allow_missing_mf: false,
            duration_sec: 2.0,
            json_report_path: None,
            capture_home_bmp: None,
            capture_session_bmp: None,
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

struct SyntheticProducer {
    running: Arc<AtomicBool>,
    video_thread: Option<JoinHandle<()>>,
    audio_thread: Option<JoinHandle<()>>,
}

impl SyntheticProducer {
    fn start(
        viewer: &EmbeddedViewer,
        shared: Arc<SharedAudioMeterState>,
        video_w: u32,
        video_h: u32,
        fps: u32,
        sample_rate: u32,
        bit_depth: u16,
    ) -> Self {
        let running = Arc::new(AtomicBool::new(true));
        shared.source_frames.store(0, Ordering::Relaxed);

        let v_sub = viewer.submitter();
        let v_run = Arc::clone(&running);
        let v_shared = Arc::clone(&shared);
        let video_thread = thread::spawn(move || {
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
                    let st = v_sub.submit_video(&au, pts_us, seq, true, seq == 0);
                    if st == TRV_STATUS_OK || st == TRV_STATUS_OK_EVICTED_OLDEST {
                        seq += 1;
                        v_shared.source_frames.store(seq, Ordering::Relaxed);
                    }
                }
            }
            let _ = v_sub.notify_video_eos(seq);
        });

        let a_sub = viewer.submitter();
        let a_run = Arc::clone(&running);
        let a_shared = Arc::clone(&shared);
        let audio_thread = thread::spawn(move || {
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
                    let _ = a_sub.submit_audio(&pcm, pkt_frames, pts_us, seq, seq == 0);
                    start_frame += pkt_frames as u64;
                    seq += 1;
                }
            }
            let _ = a_sub.notify_audio_eos();
        });

        Self {
            running,
            video_thread: Some(video_thread),
            audio_thread: Some(audio_thread),
        }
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
}

impl Drop for SyntheticProducer {
    fn drop(&mut self) {
        self.stop();
    }
}

struct ShellWindowState {
    config: ShellConfig,
    hwnd: HWND,
    video_child_hwnd: HWND,
    viewport_w: i32,
    viewport_h: i32,
    dpi_scale: f32,
    minimized: bool,
    close_requested: bool,
    saved_placement: WINDOWPLACEMENT,
    saved_style: i32,

    app: StudioAppState,
    hits: Vec<HitTarget>,
    dragging_slider: Option<(usize, Rect)>,

    viewer: EmbeddedViewer,
    producer: Option<SyntheticProducer>,
    shared_meters: Arc<SharedAudioMeterState>,
    video_child_visible: bool,
    last_child_rect: Rect,

    // Process CPU/RAM telemetry
    cpu_sample_time: Instant,
    cpu_sample_100ns: u64,
    last_metrics: TrvMetrics,
    redraw_count: u64,
}

impl ShellWindowState {
    fn apply_ui_action(&mut self, action: UiAction) {
        let effect = self.app.apply_action(action);
        self.sync_shared_gain();
        match effect {
            ActionEffect::None => {}
            ActionEffect::Repaint => {
                self.request_repaint();
            }
            ActionEffect::RelayoutAndRepaint => {
                self.update_child_video_geometry();
                self.request_repaint();
            }
            ActionEffect::StartDemo => {
                self.start_demo();
            }
            ActionEffect::StopDemo => {
                self.stop_demo();
            }
            ActionEffect::RestartDemo => {
                self.stop_demo();
                self.start_demo();
            }
            ActionEffect::ToggleFullscreen => {
                self.apply_fullscreen_state(self.app.fullscreen);
                self.update_child_video_geometry();
                self.request_repaint();
            }
        }
    }

    fn sync_shared_gain(&self) {
        let g = self.app.effective_daw_output_gain();
        self.shared_meters.gain_bits.store(g.to_bits(), Ordering::Relaxed);
    }

    fn request_repaint(&mut self) {
        if !self.hwnd.is_null() {
            unsafe {
                InvalidateRect(self.hwnd, ptr::null(), 0);
            }
        }
    }

    fn update_child_video_geometry(&mut self) {
        if self.video_child_hwnd.is_null() {
            return;
        }
        let should_show = self.app.screen == ScreenMode::Session
            && self.viewer.is_started()
            && !self.minimized
            && self.viewport_w >= 64
            && self.viewport_h >= 64;

        let layout = compute_session_layout(
            self.viewport_w,
            self.viewport_h,
            self.dpi_scale,
            self.app.right_panel_open,
            self.app.compact_mode,
            self.app.fullscreen,
            self.app.settings_open,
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
                unsafe {
                    ShowWindow(self.video_child_hwnd, SW_SHOW);
                }
                self.video_child_visible = true;
            }
        } else if self.video_child_visible {
            unsafe {
                ShowWindow(self.video_child_hwnd, SW_HIDE);
            }
            self.video_child_visible = false;
            self.last_child_rect = Rect::empty();
        }
    }

    fn start_demo(&mut self) {
        self.stop_demo();
        self.app.screen = ScreenMode::Session;
        self.update_child_video_geometry();

        let layout = compute_session_layout(
            self.viewport_w,
            self.viewport_h,
            self.dpi_scale,
            self.app.right_panel_open,
            self.app.compact_mode,
            self.app.fullscreen,
            self.app.settings_open,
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

        // 640x368 @ 60fps for physical interactive smoothness (320x240 @ 30fps on CI WARP)
        let (vid_w, vid_h, fps) = if self.config.ci_smoke { (320, 240, 30) } else { (640, 368, 60) };
        let res = self.viewer.start_embedded(
            self.video_child_hwnd,
            vp_w,
            vp_h,
            vid_w,
            vid_h,
            fps,
            self.app.audio_settings.sample_rate,
            self.app.audio_settings.bit_depth,
            self.app.audio_settings.force_sw_decode,
            self.config.force_warp,
            self.app.audio_settings.use_null_audio_ci || self.config.use_null_audio_ci,
            self.config.allow_missing_mf || self.config.ci_smoke,
        );

        match res {
            Ok(()) => {
                self.sync_shared_gain();
                self.producer = Some(SyntheticProducer::start(
                    &self.viewer,
                    Arc::clone(&self.shared_meters),
                    vid_w,
                    vid_h,
                    fps,
                    self.app.audio_settings.sample_rate,
                    self.app.audio_settings.bit_depth,
                ));
                self.app.telemetry.running = true;
                self.app.telemetry.last_error.clear();
                self.app.status_notice = format!(
                    "Demo running via C ABI DLL child HWND ({}x{}@{}fps, {}).",
                    vid_w,
                    vid_h,
                    fps,
                    self.app.audio_settings.requested_audio_label()
                );
            }
            Err(e) => {
                self.app.telemetry.running = false;
                self.app.telemetry.last_error = e.clone();
                self.app.status_notice = format!("Start Demo error: {e}");
                unsafe {
                    ShowWindow(self.video_child_hwnd, SW_HIDE);
                }
                self.video_child_visible = false;
            }
        }
        self.app.dirty = true;
        self.request_repaint();
    }

    fn stop_demo(&mut self) {
        if let Some(mut prod) = self.producer.take() {
            prod.stop();
        }
        if self.viewer.is_started() {
            // Brief drain pump so EOS metrics stay clean.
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
            unsafe {
                ShowWindow(self.video_child_hwnd, SW_HIDE);
            }
            self.video_child_visible = false;
            self.last_child_rect = Rect::empty();
        }
        for ch in &mut self.app.channels {
            ch.meter.reset();
        }
        self.app.dirty = true;
        self.request_repaint();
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
                        (self.saved_style & !(WS_OVERLAPPEDWINDOW as i32)) | (WS_POPUP as i32) | (WS_VISIBLE as i32) | (WS_CLIPCHILDREN as i32),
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
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED | 0x0001, // SWP_NOSIZE
                );
            }
        }
    }

    fn refresh_telemetry_and_meters(&mut self) {
        let mut need_repaint = false;

        // CPU & memory measurements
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
            need_repaint = true;
        }

        // Update live Music/DAW & Monitor stereo dBFS meters (quantized change detection!)
        if self.viewer.is_started() {
            let pl = f32::from_bits(self.shared_meters.peak_l_bits.load(Ordering::Relaxed));
            let pr = f32::from_bits(self.shared_meters.peak_r_bits.load(Ordering::Relaxed));
            let rl = f32::from_bits(self.shared_meters.rms_l_bits.load(Ordering::Relaxed));
            let rr = f32::from_bits(self.shared_meters.rms_r_bits.load(Ordering::Relaxed));
            for ch in &mut self.app.channels {
                if ch.kind == ChannelKind::MusicDaw || ch.kind == ChannelKind::Monitor {
                    if ch.meter.update_levels(pl, pr, rl, rr) {
                        need_repaint = true;
                    }
                } else if ch.meter.decay_tick() {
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
            self.request_repaint();
        }
    }

    fn handle_mouse_down(&mut self, x: i32, y: i32) {
        for hit in self.hits.iter().rev() {
            if hit.rect.contains(x, y) {
                match hit.kind {
                    HitKind::Action(act) => {
                        self.apply_ui_action(act);
                    }
                    HitKind::GainSlider { channel_idx, track_rect } => {
                        self.dragging_slider = Some((channel_idx, track_rect));
                        unsafe {
                            SetCapture(self.hwnd);
                        }
                        self.update_slider_from_x(channel_idx, track_rect, x);
                    }
                }
                return;
            }
        }
    }

    fn update_slider_from_x(&mut self, ch_idx: usize, track: Rect, x: i32) {
        if track.w <= 1 {
            return;
        }
        let norm = ((x - track.x) as f32 / (track.w as f32)).clamp(0.0, 1.0);
        let db = -60.0 + norm * 66.0;
        self.apply_ui_action(UiAction::SetGainDb(ch_idx, db));
    }

    fn handle_keydown(&mut self, vk: usize) {
        let ctrl_down = unsafe { (GetKeyState(VK_CONTROL) as u16 & 0x8000) != 0 };
        let alt_down = unsafe { (GetKeyState(VK_MENU) as u16 & 0x8000) != 0 };

        if vk == VK_F11 || (alt_down && vk == VK_RETURN) {
            self.apply_ui_action(UiAction::ToggleFullscreen);
        } else if vk == VK_SPACE {
            self.apply_ui_action(UiAction::ToggleDemoPlayback);
        } else if vk == VK_ESCAPE {
            self.apply_ui_action(UiAction::CloseOverlaysOrFullscreen);
        } else if ctrl_down && vk == ('B' as usize) {
            self.apply_ui_action(UiAction::ToggleRightPanel);
        } else if ctrl_down && vk == ('M' as usize) {
            self.apply_ui_action(UiAction::ToggleCompactMode);
        } else if ctrl_down && vk == VK_OEM_COMMA {
            self.apply_ui_action(UiAction::ToggleSettings);
        } else if !ctrl_down && vk == ('M' as usize) {
            self.apply_ui_action(UiAction::ToggleMute(0)); // Music/DAW mute
        } else if !ctrl_down && vk == ('T' as usize) {
            self.apply_ui_action(UiAction::ToggleMute(1)); // Talkback mute (demo)
        } else if !ctrl_down && vk == ('1' as usize) {
            self.apply_ui_action(UiAction::OpenHome);
        } else if !ctrl_down && vk == ('2' as usize) {
            self.apply_ui_action(UiAction::OpenSession);
        }
    }
}

unsafe extern "system" fn video_child_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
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
        WM_GETMINMAXINFO => {
            let mmi = lp as *mut MINMAXINFO;
            if !mmi.is_null() {
                (*mmi).ptMinTrackSize.x = 760;
                (*mmi).ptMinTrackSize.y = 500;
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
            state.request_repaint();
            0
        }
        WM_SIZE => {
            state.minimized = wp == SIZE_MINIMIZED || IsIconic(hwnd) != 0;
            state.viewport_w = (lp & 0xFFFF) as i16 as i32;
            state.viewport_h = ((lp >> 16) & 0xFFFF) as i16 as i32;
            state.update_child_video_geometry();
            state.request_repaint();
            0
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() && !state.minimized && state.viewport_w > 0 && state.viewport_h > 0 {
                state.hits = paint_shell(
                    hdc,
                    state.viewport_w,
                    state.viewport_h,
                    state.dpi_scale,
                    &state.app,
                    state.video_child_visible,
                );
                state.redraw_count += 1;
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lp & 0xFFFF) as i16 as i32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            state.handle_mouse_down(x, y);
            0
        }
        WM_MOUSEMOVE => {
            if let Some((ch_idx, track)) = state.dragging_slider {
                let x = (lp & 0xFFFF) as i16 as i32;
                state.update_slider_from_x(ch_idx, track, x);
            }
            0
        }
        WM_LBUTTONUP => {
            if state.dragging_slider.is_some() {
                state.dragging_slider = None;
                ReleaseCapture();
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

pub fn run_studio_shell(config: ShellConfig) -> Result<(), String> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 as *mut c_void);
    }

    let viewer = EmbeddedViewer::new()?;
    let hinst = unsafe { GetModuleHandleW(ptr::null()) };

    let parent_cls = to_wide_null("TailRemoteStudioShellWindowClass");
    let child_cls = to_wide_null("TailRemoteStudioVideoStageClass");

    unsafe {
        let wc_parent = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(shell_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: parent_cls.as_ptr(),
            hIconSm: ptr::null_mut(),
        };
        if RegisterClassExW(&wc_parent) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!("RegisterClassExW(parent) failed: {}", GetLastError()));
        }

        let wc_child = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(video_child_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: child_cls.as_ptr(),
            hIconSm: ptr::null_mut(),
        };
        if RegisterClassExW(&wc_child) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!("RegisterClassExW(child) failed: {}", GetLastError()));
        }
    }

    let mut app_state = StudioAppState::new();
    app_state.audio_settings.use_null_audio_ci = config.use_null_audio_ci || config.ci_smoke;

    let mut state = Box::new(ShellWindowState {
        config: config.clone(),
        hwnd: ptr::null_mut(),
        video_child_hwnd: ptr::null_mut(),
        viewport_w: config.width,
        viewport_h: config.height,
        dpi_scale: 1.0,
        minimized: false,
        close_requested: false,
        saved_placement: WINDOWPLACEMENT::default(),
        saved_style: 0,
        app: app_state,
        hits: Vec::new(),
        dragging_slider: None,
        viewer,
        producer: None,
        shared_meters: Arc::new(SharedAudioMeterState::new()),
        video_child_visible: false,
        last_child_rect: Rect::empty(),
        cpu_sample_time: Instant::now(),
        cpu_sample_100ns: query_process_cpu_time_100ns(),
        last_metrics: TrvMetrics::default(),
        redraw_count: 0,
    });

    let title_w = to_wide_null("TailRemote Studio — Native Windows Shell (Demo)");
    let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
    let mut rc = RECT { left: 0, top: 0, right: config.width, bottom: config.height };
    unsafe {
        AdjustWindowRectEx(&mut rc, style, 0, 0);
    }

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

    // Create the real central native child HWND that hosts tailremote_native_viewer.dll via external_hwnd.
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

    let mut home_captured = false;
    let mut session_captured = false;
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

        if let Some(err) = smoke_error {
        return Err(err);
    }

    if config.ci_smoke {
            let elapsed_ms = smoke_start.elapsed().as_millis() as u64;
            let half_ms = ((config.duration_sec * 500.0) as u64).max(500);

            if smoke_stage == 0 && elapsed_ms >= 150 {
                // Capture Home screen screenshot before starting session.
                if let Some(ref path) = config.capture_home_bmp {
                    if !home_captured {
                        let _ = capture_window_bmp(hwnd, path);
                        home_captured = true;
                    }
                }
                // Start synthetic demo via external_hwnd in Session screen!
                state.apply_ui_action(UiAction::StartDemoPlayback);
                if !state.viewer.is_started() {
                    smoke_error = Some(format!(
                        "CI smoke failed to start embedded viewer: {}",
                        state.app.telemetry.last_error
                    ));
                    state.close_requested = true;
                } else {
                    smoke_stage = 1;
                }
            } else if smoke_stage == 1 && elapsed_ms >= 150 + half_ms {
                // Capture live Session screen screenshot (with child HWND + meters + mixer + right panel)
                state.refresh_telemetry_and_meters();
                unsafe { UpdateWindow(hwnd); }
                if let Some(ref path) = config.capture_session_bmp {
                    if !session_captured {
                        let _ = capture_window_bmp(hwnd, path);
                        session_captured = true;
                    }
                }
                let m1 = state.viewer.metrics();
                pass1_frames_rendered = m1.video_frames_rendered;
                pass1_audio_rendered = m1.audio_frames_rendered;

                // Exercise real resize, compact mode, right panel toggle, fullscreen toggle, minimize/restore
                state.apply_ui_action(UiAction::ToggleCompactMode);
                state.apply_ui_action(UiAction::ToggleCompactMode);
                state.apply_ui_action(UiAction::ToggleRightPanel);
                state.apply_ui_action(UiAction::ToggleRightPanel);
                state.apply_ui_action(UiAction::ToggleFullscreen);
                let _ = pump_win32_messages();
                let _ = state.viewer.pump();
                state.apply_ui_action(UiAction::ToggleFullscreen);
                let _ = pump_win32_messages();

                unsafe { ShowWindow(hwnd, SW_MINIMIZE); }
                let _ = pump_win32_messages();
                unsafe { ShowWindow(hwnd, SW_RESTORE); }
                let _ = pump_win32_messages();

                // Exercise Audio Settings change (44.1 kHz / 16-bit) + Stop -> Reconfigure -> Restart!
                state.apply_ui_action(UiAction::ToggleSettings);
                state.apply_ui_action(UiAction::SetSampleRate(44100));
                state.apply_ui_action(UiAction::SetBitDepth(16));
                state.apply_ui_action(UiAction::ApplyAudioSettingsAndRestart);
                if !state.viewer.is_started() {
                    smoke_error = Some(format!(
                        "CI smoke failed on restart: {}",
                        state.app.telemetry.last_error
                    ));
                    state.close_requested = true;
                } else {
                    smoke_stage = 2;
                }
            } else if smoke_stage == 2 && elapsed_ms >= 150 + half_ms * 2 {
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

    // Measure clean shutdown / teardown latency
    let close_t0 = Instant::now();
    state.stop_demo();
    let final_metrics = state.last_metrics;
    let final_cpu = state.app.telemetry.cpu_percent;
    let (ws_mb, priv_mb) = query_process_memory_mb();
    let redraws = state.redraw_count;
    let dpi_final = state.dpi_scale;

    unsafe {
        if !state.video_child_hwnd.is_null() {
            DestroyWindow(state.video_child_hwnd);
            state.video_child_hwnd = ptr::null_mut();
        }
        if !state.hwnd.is_null() {
            DestroyWindow(state.hwnd);
            state.hwnd = ptr::null_mut();
        }
    }
    let close_ms = close_t0.elapsed().as_secs_f64() * 1000.0;

    let report_json = format!(
        "{{\n  \"mode\": \"{}\",\n  \"external_hwnd_embedded\": true,\n  \"viewport_width\": {},\n  \"viewport_height\": {},\n  \"dpi_scale\": {:.2},\n  \"ui_redraw_count\": {},\n  \"cpu_percent\": {:.2},\n  \"working_set_mb\": {:.2},\n  \"private_bytes_mb\": {:.2},\n  \"close_duration_ms\": {:.2},\n  \"gpu_adapter\": \"{}\",\n  \"active_decode_path\": \"{}\",\n  \"physical_hw_verified\": {},\n  \"decode_p50_us\": {:.2},\n  \"decode_p95_us\": {:.2},\n  \"render_p50_us\": {:.2},\n  \"render_p95_us\": {:.2},\n  \"achieved_video_fps\": {:.2},\n  \"pass1_video_frames_rendered\": {},\n  \"pass1_audio_frames_rendered\": {},\n  \"pass2_video_frames_rendered\": {},\n  \"pass2_audio_frames_rendered\": {},\n  \"steady_state_audio_underruns\": {},\n  \"total_audio_underruns\": {}\n}}\n",
        if let Some(err) = smoke_error {
        return Err(err);
    }

    if config.ci_smoke { "ci_smoke_external_hwnd" } else { "interactive" },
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
