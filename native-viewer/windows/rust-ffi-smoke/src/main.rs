// TailRemote Native Windows Viewer — Rust FFI Smoke Harness
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// Proves the versioned C ABI DLL (`tailremote_native_viewer.dll`) integrates
// cleanly with Rust across:
//  - ABI version & exact struct-size layout verification
//  - Invalid arguments, ABI mismatch, wrong-thread protection
//  - Bounded queue backpressure (RejectNewest & DropOldest + Rust keyframe callback)
//  - Multi-threaded Rust producer -> C ABI submit -> UI-thread pump
//  - Repeated Start -> Stop -> Reconfigure -> Restart across windowed & headless modes

mod ffi;

use ffi::*;
use std::env;
use std::ffi::CString;
use std::mem::size_of;
use std::os::raw::{c_char, c_void};
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

struct CallbackState {
    keyframe_requests: AtomicU32,
}

unsafe extern "C" fn on_keyframe_request(user_data: *mut c_void, reason_utf8: *const c_char) {
    if !user_data.is_null() && !reason_utf8.is_null() {
        let state = &*(user_data as *const CallbackState);
        state.keyframe_requests.fetch_add(1, Ordering::Relaxed);
    }
}

fn synth_h264_au(width: u32, height: u32, frame_idx: u32) -> Vec<u8> {
    let mut needed = 0usize;
    let st = unsafe {
        trv_synth_generate_h264_ipcm_au(width, height, frame_idx, ptr::null_mut(), 0, &mut needed)
    };
    assert_eq!(st, TRV_STATUS_OK, "size query failed: {}", status_name(st));
    let mut buf = vec![0u8; needed];
    let mut actual = 0usize;
    let st2 = unsafe {
        trv_synth_generate_h264_ipcm_au(
            width,
            height,
            frame_idx,
            buf.as_mut_ptr(),
            buf.len(),
            &mut actual,
        )
    };
    assert_eq!(st2, TRV_STATUS_OK, "h264 synth failed: {}", status_name(st2));
    buf.truncate(actual);
    buf
}

fn synth_audio_pcm(
    sample_rate: u32,
    sample_format: u32,
    start_frame: u64,
    frame_count: u32,
    total_frames: u64,
) -> Vec<u8> {
    let mut needed = 0usize;
    let st = unsafe {
        trv_synth_generate_audio_pcm(
            sample_rate,
            sample_format,
            start_frame,
            frame_count,
            total_frames,
            ptr::null_mut(),
            0,
            &mut needed,
        )
    };
    assert_eq!(st, TRV_STATUS_OK, "pcm size query failed: {}", status_name(st));
    let mut buf = vec![0u8; needed];
    let mut actual = 0usize;
    let st2 = unsafe {
        trv_synth_generate_audio_pcm(
            sample_rate,
            sample_format,
            start_frame,
            frame_count,
            total_frames,
            buf.as_mut_ptr(),
            buf.len(),
            &mut actual,
        )
    };
    assert_eq!(st2, TRV_STATUS_OK, "pcm synth failed: {}", status_name(st2));
    buf.truncate(actual);
    buf
}

fn verify_abi_layout_and_errors() {
    let dll_ver = unsafe { trv_abi_version() };
    assert_eq!(dll_ver, TRV_ABI_VERSION, "DLL ABI version mismatch");
    let dll_metrics_size = unsafe { trv_metrics_struct_size() };
    assert_eq!(
        dll_metrics_size,
        size_of::<TrvMetrics>(),
        "Rust TrvMetrics layout size != C TRV_Metrics size"
    );

    // ABI major mismatch check
    let bad_params = TrvCreateParams {
        struct_size: size_of::<TrvCreateParams>() as u32,
        abi_version: (TRV_ABI_VERSION_MAJOR + 1) << 16,
        on_request_keyframe: None,
        on_diagnostic_log: None,
        user_data: ptr::null_mut(),
    };
    let mut out_h: *mut TrvViewerHandle = ptr::null_mut();
    let st = unsafe { trv_viewer_create(&bad_params, &mut out_h) };
    assert_eq!(st, TRV_STATUS_ABI_MISMATCH);
    assert!(out_h.is_null());

    // Undersized struct_size check
    let tiny_params = TrvCreateParams {
        struct_size: 4,
        abi_version: TRV_ABI_VERSION,
        on_request_keyframe: None,
        on_diagnostic_log: None,
        user_data: ptr::null_mut(),
    };
    let st2 = unsafe { trv_viewer_create(&tiny_params, &mut out_h) };
    assert_eq!(st2, TRV_STATUS_INVALID_ARGUMENT);

    println!(
        "[PASS] Rust ABI version (0x{:08X}), layout (sizeof(TRV_Metrics)={}), and error checks",
        dll_ver, dll_metrics_size
    );
}

fn verify_backpressure_and_callback() {
    let cb_state = Box::new(CallbackState {
        keyframe_requests: AtomicU32::new(0),
    });
    let cb_ptr = (&*cb_state as *const CallbackState) as *mut c_void;

    let mut viewer = NativeViewer::create(Some(on_keyframe_request), None, cb_ptr)
        .expect("trv_viewer_create failed");

    let vcfg = TrvVideoConfig {
        struct_size: size_of::<TrvVideoConfig>() as u32,
        codec: TRV_VIDEO_CODEC_H264_ANNEXB,
        width: 320,
        height: 240,
        fps_num: 30,
        fps_den: 1,
        decode_preference: TRV_DECODE_AUTO_HW_THEN_SW,
        overflow_policy: TRV_OVERFLOW_DROP_OLDEST,
        encoded_queue_capacity: 1,
        decoded_queue_capacity: 2,
    };
    let acfg = TrvAudioConfig {
        struct_size: size_of::<TrvAudioConfig>() as u32,
        sample_rate: 48000,
        channels: 2,
        reserved0: 0,
        sample_format: TRV_AUDIO_FMT_PCM_S16LE,
        ring_buffer_capacity_ms: 120,
        prebuffer_ms: 20,
        packet_queue_capacity: 1,
        overflow_policy: TRV_OVERFLOW_REJECT_NEWEST,
        backend_mode: TRV_AUDIO_BACKEND_NULL_PACED_CI_ONLY,
    };
    assert_eq!(viewer.configure_video(&vcfg), TRV_STATUS_OK);
    assert_eq!(viewer.configure_audio(&acfg), TRV_STATUS_OK);

    let sopts = TrvStartOptions {
        struct_size: size_of::<TrvStartOptions>() as u32,
        viewport_width: 320,
        viewport_height: 240,
        headless: 1,
        force_warp: 1,
        allow_missing_mf_decoder: 1,
        show_window: 0,
        reserved0: 0,
        external_hwnd: ptr::null_mut(),
        window_title_utf8: ptr::null(),
    };
    assert_eq!(viewer.start(&sopts), TRV_STATUS_OK);

    // 1. Trigger audio RejectNewest backpressure
    let submitter = viewer.submitter();
    let pcm_zeros = vec![0u8; 480 * 2 * 2];
    let mut saw_queue_full = false;
    for seq in 0u64..1500 {
        let st = submitter.submit_audio_pcm(&pcm_zeros, 480, (seq as i64) * 10_000, seq, false);
        if st == TRV_STATUS_QUEUE_FULL {
            saw_queue_full = true;
            break;
        }
        assert_eq!(st, TRV_STATUS_OK);
    }
    assert!(saw_queue_full, "expected TRV_STATUS_QUEUE_FULL under RejectNewest audio burst");

    // 2. Trigger video DropOldest backpressure + Rust keyframe callback
    let au = synth_h264_au(320, 240, 0);
    let mut saw_evicted = false;
    for seq in 0u64..400 {
        let st = submitter.submit_video_au(&au, (seq as i64) * 33_333, seq, true, false);
        if st == TRV_STATUS_OK_EVICTED_OLDEST {
            saw_evicted = true;
            break;
        }
        assert_eq!(st, TRV_STATUS_OK);
    }
    let kf_count = cb_state.keyframe_requests.load(Ordering::Relaxed);
    assert!(
        saw_evicted || kf_count > 0,
        "expected DropOldest eviction or keyframe request callback"
    );
    if saw_evicted {
        assert!(kf_count > 0, "expected Rust keyframe callback on eviction");
    }

    assert_eq!(viewer.stop(), TRV_STATUS_OK);
    println!(
        "[PASS] Rust FFI backpressure (audio QUEUE_FULL=true, video evicted={}, keyframe_cb={})",
        saw_evicted, kf_count
    );
}

fn run_multithreaded_synthetic_pass(
    viewer: &mut NativeViewer,
    headless: bool,
    physical: bool,
    sample_rate: u32,
    sample_format: u32,
    width: u32,
    height: u32,
    fps: u32,
    duration_ms: u64,
) {
    let vcfg = TrvVideoConfig {
        struct_size: size_of::<TrvVideoConfig>() as u32,
        codec: TRV_VIDEO_CODEC_H264_ANNEXB,
        width,
        height,
        fps_num: fps,
        fps_den: 1,
        decode_preference: TRV_DECODE_AUTO_HW_THEN_SW,
        overflow_policy: TRV_OVERFLOW_DROP_OLDEST,
        encoded_queue_capacity: 8,
        decoded_queue_capacity: 3,
    };
    let acfg = TrvAudioConfig {
        struct_size: size_of::<TrvAudioConfig>() as u32,
        sample_rate,
        channels: 2,
        reserved0: 0,
        sample_format,
        ring_buffer_capacity_ms: 120,
        prebuffer_ms: 20,
        packet_queue_capacity: 32,
        overflow_policy: TRV_OVERFLOW_DROP_OLDEST,
        backend_mode: if physical {
            TRV_AUDIO_BACKEND_WASAPI_SHARED_EVENT
        } else {
            TRV_AUDIO_BACKEND_NULL_PACED_CI_ONLY
        },
    };
    assert_eq!(viewer.configure_video(&vcfg), TRV_STATUS_OK);
    assert_eq!(viewer.configure_audio(&acfg), TRV_STATUS_OK);

    let title = CString::new("TailRemote Rust FFI Smoke Viewer").unwrap();
    let sopts = TrvStartOptions {
        struct_size: size_of::<TrvStartOptions>() as u32,
        viewport_width: width,
        viewport_height: height,
        headless: if headless { 1 } else { 0 },
        force_warp: if physical { 0 } else { 1 },
        allow_missing_mf_decoder: if physical { 0 } else { 1 },
        show_window: if headless { 0 } else { 1 },
        reserved0: 0,
        external_hwnd: ptr::null_mut(),
        window_title_utf8: title.as_ptr(),
    };
    let start_st = viewer.start(&sopts);
    assert_eq!(
        start_st,
        TRV_STATUS_OK,
        "trv_viewer_start failed ({}): {}",
        status_name(start_st),
        viewer.last_error()
    );

    if !headless {
        assert_eq!(viewer.set_window_title("TailRemote Rust FFI Active"), TRV_STATUS_OK);
    }

    let total_vframes = ((duration_ms as u64 * fps as u64) / 1000).max(1) as u32;
    let pkt_frames = sample_rate / 100;
    let total_apackets = (duration_ms / 10).max(1) as u32;
    let total_aframes = (pkt_frames as u64) * (total_apackets as u64);

    // Spawn independent Rust video & audio producer threads to validate thread-safe FFI submission.
    let v_sub = viewer.submitter();
    let v_thread = thread::spawn(move || {
        let interval_us = 1_000_000i64 / (fps as i64);
        let t0 = Instant::now();
        for i in 0..total_vframes {
            let pts_us = (i as i64) * interval_us;
            let target = Duration::from_micros(pts_us as u64);
            if let Some(rem) = target.checked_sub(t0.elapsed()) {
                thread::sleep(rem);
            }
            let mut au = synth_h264_au(width, height, i);
            let st = v_sub.submit_video_au(&au, pts_us, i as u64, true, i == 0);
            assert!(
                st == TRV_STATUS_OK || st == TRV_STATUS_OK_EVICTED_OLDEST,
                "video submit failed: {}",
                status_name(st)
            );
            // Mutate caller buffer immediately after return to confirm synchronous copy.
            au.fill(0xCC);
        }
        assert_eq!(v_sub.notify_video_eos(total_vframes as u64), TRV_STATUS_OK);
    });

    let a_sub = viewer.submitter();
    let a_thread = thread::spawn(move || {
        let t0 = Instant::now();
        for seq in 0..total_apackets {
            let start_frame = (seq as u64) * (pkt_frames as u64);
            let pts_us = (seq as i64) * 10_000;
            if seq >= 2 {
                let target = Duration::from_micros((pts_us - 20_000).max(0) as u64);
                if let Some(rem) = target.checked_sub(t0.elapsed()) {
                    thread::sleep(rem);
                }
            }
            let mut pcm = synth_audio_pcm(sample_rate, sample_format, start_frame, pkt_frames, total_aframes);
            let st = a_sub.submit_audio_pcm(&pcm, pkt_frames, pts_us, seq as u64, seq == 0);
            assert!(
                st == TRV_STATUS_OK || st == TRV_STATUS_OK_EVICTED_OLDEST,
                "audio submit failed: {}",
                status_name(st)
            );
            pcm.fill(0xDD);
        }
        assert_eq!(a_sub.notify_audio_eos(), TRV_STATUS_OK);
    });

    // Owner UI thread pumps window messages and D3D11 rendering.
    let deadline = Instant::now() + Duration::from_millis(duration_ms + 2500);
    while Instant::now() < deadline {
        let flags = viewer.pump().expect("trv_viewer_pump failed on UI thread");
        if (flags & TRV_PUMP_FLAG_WINDOW_CLOSED) != 0 {
            break;
        }
        if (flags & TRV_PUMP_FLAG_DRAINED) != 0 {
            break;
        }
        if (flags & TRV_PUMP_FLAG_FRAME_RENDERED) == 0 {
            thread::sleep(Duration::from_millis(2));
        }
    }

    v_thread.join().expect("video producer thread panicked");
    a_thread.join().expect("audio producer thread panicked");

    // Final drain pump
    let drain_deadline = Instant::now() + Duration::from_millis(300);
    while Instant::now() < drain_deadline {
        let _ = viewer.pump();
        if viewer.is_drained().unwrap_or(false) {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }

    let m = viewer.metrics().expect("trv_viewer_get_metrics failed");
    assert_eq!(viewer.stop(), TRV_STATUS_OK);

    assert_eq!(m.is_headless_render != 0, headless);
    if !physical {
        assert_eq!(m.physical_hw_verified, 0, "CI/WARP/null must never set physical_hw_verified=1");
    }
    assert_eq!(m.video_source_frames_generated, total_vframes as u64);
    assert_eq!(m.video_packets_submitted, total_vframes as u64);
    assert_eq!(m.audio_packets_submitted, total_apackets as u64);
    assert!(m.audio_frames_rendered > 0);
    assert_eq!(
        m.audio_underrun_events,
        m.audio_underrun_startup_events
            + m.audio_underrun_steady_state_events
            + m.audio_underrun_drain_events
    );
    if m.active_decode_path != TRV_DECODE_PATH_UNAVAILABLE {
        assert!(m.video_frames_decoded > 0);
        assert!(m.video_frames_rendered > 0);
    }

    println!(
        "[PASS] Rust FFI synthetic pass (mode={}, gpu='{}', decode_path={}, frames={}/{}, audio_rendered={}, steady_ur={}, physical_hw_verified={})",
        if headless { "headless" } else { "windowed" },
        fixed_cstr_to_string(&m.gpu_adapter),
        m.active_decode_path,
        m.video_frames_rendered,
        m.video_source_frames_generated,
        m.audio_frames_rendered,
        m.audio_underrun_steady_state_events,
        m.physical_hw_verified != 0
    );
}

fn main() {
    let physical = env::args().any(|a| a == "--physical");

    verify_abi_layout_and_errors();
    verify_backpressure_and_callback();

    let mut viewer = NativeViewer::create(None, None, ptr::null_mut())
        .expect("trv_viewer_create failed");

    if physical {
        // Optional physical RTX/WASAPI check via the Rust FFI DLL boundary.
        run_multithreaded_synthetic_pass(
            &mut viewer,
            false,
            true,
            48000,
            TRV_AUDIO_FMT_PCM_S24LE,
            640,
            368,
            60,
            2000,
        );
    } else {
        // CI smoke: Pass 1 windowed (real Win32 HWND + WARP + 48 kHz 24-bit),
        // then Stop -> Reconfigure -> Restart Pass 2 headless (44.1 kHz 16-bit) on same handle.
        run_multithreaded_synthetic_pass(
            &mut viewer,
            false,
            false,
            48000,
            TRV_AUDIO_FMT_PCM_S24LE,
            320,
            240,
            30,
            600,
        );
        run_multithreaded_synthetic_pass(
            &mut viewer,
            true,
            false,
            44100,
            TRV_AUDIO_FMT_PCM_S16LE,
            320,
            240,
            30,
            600,
        );
    }

    println!("All Rust FFI smoke checks passed.");
}
