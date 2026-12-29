/*
 * TailRemote Native Windows Viewer — Pure C11 ABI Verification Suite
 * Licensed under GNU AGPL-3.0 (see repository root LICENSE).
 *
 * Compiled strictly as C (not C++) to guarantee header C compatibility and verify:
 *  - ABI version, struct size validation, and explicit status codes
 *  - Invalid arguments, ABI mismatch, invalid state transitions, UI thread affinity
 *  - Backpressure / queue overload (DropOldest + keyframe callback, RejectNewest)
 *  - Repeated start / stop / reconfigure / destroy lifecycle
 *  - Synthetic A/V end-to-end in both windowed (HWND + WARP) and headless modes
 */

#include "tailremote_viewer/viewer_c_abi.h"
#include "tailremote_viewer/viewer_synthetic_c_abi.h"

#include <windows.h>

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int g_failures = 0;

#define CHECK_TRUE(cond)                                                          \
    do {                                                                          \
        if (!(cond)) {                                                            \
            fprintf(stderr, "[FAIL] %s:%d: %s\n", __func__, __LINE__, #cond);     \
            g_failures++;                                                         \
            return;                                                               \
        }                                                                         \
    } while (0)

#define CHECK_EQ_I32(actual, expected)                                            \
    do {                                                                          \
        int32_t _a = (actual);                                                    \
        int32_t _e = (expected);                                                  \
        if (_a != _e) {                                                           \
            fprintf(stderr, "[FAIL] %s:%d: %s (%d / %s) != %s (%d / %s)\n",       \
                    __func__, __LINE__, #actual, _a, trv_status_string(_a),       \
                    #expected, _e, trv_status_string(_e));                        \
            g_failures++;                                                         \
            return;                                                               \
        }                                                                         \
    } while (0)

typedef struct CallbackCounter {
    volatile LONG keyframe_requests;
    volatile LONG log_messages;
} CallbackCounter;

static void TRV_CALL on_keyframe_cb(void* user_data, const char* reason_utf8) {
    CallbackCounter* c = (CallbackCounter*)user_data;
    if (c && reason_utf8 && reason_utf8[0] != '\0') {
        InterlockedIncrement(&c->keyframe_requests);
    }
}

static void TRV_CALL on_log_cb(void* user_data, int32_t level, const char* message_utf8) {
    CallbackCounter* c = (CallbackCounter*)user_data;
    (void)level;
    if (c && message_utf8) {
        InterlockedIncrement(&c->log_messages);
    }
}

static TRV_VideoConfig make_default_video_cfg(uint32_t w, uint32_t h, uint32_t fps) {
    TRV_VideoConfig cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.struct_size = (uint32_t)sizeof(TRV_VideoConfig);
    cfg.codec = TRV_VIDEO_CODEC_H264_ANNEXB;
    cfg.width = w;
    cfg.height = h;
    cfg.fps_num = fps;
    cfg.fps_den = 1u;
    cfg.decode_preference = TRV_DECODE_AUTO_HW_THEN_SW;
    cfg.overflow_policy = TRV_OVERFLOW_DROP_OLDEST;
    cfg.encoded_queue_capacity = 8u;
    cfg.decoded_queue_capacity = 3u;
    return cfg;
}

static TRV_AudioConfig make_default_audio_cfg(uint32_t rate, uint32_t fmt) {
    TRV_AudioConfig cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.struct_size = (uint32_t)sizeof(TRV_AudioConfig);
    cfg.sample_rate = rate;
    cfg.channels = 2u;
    cfg.sample_format = fmt;
    cfg.ring_buffer_capacity_ms = 120u;
    cfg.prebuffer_ms = 20u;
    cfg.packet_queue_capacity = 32u;
    cfg.overflow_policy = TRV_OVERFLOW_DROP_OLDEST;
    cfg.backend_mode = TRV_AUDIO_BACKEND_NULL_PACED_CI_ONLY;
    return cfg;
}

static TRV_StartOptions make_ci_start_opts(uint32_t w, uint32_t h, uint32_t headless) {
    TRV_StartOptions opts;
    memset(&opts, 0, sizeof(opts));
    opts.struct_size = (uint32_t)sizeof(TRV_StartOptions);
    opts.viewport_width = w;
    opts.viewport_height = h;
    opts.headless = headless;
    opts.force_warp = 1u;
    opts.allow_missing_mf_decoder = 1u;
    opts.show_window = headless ? 0u : 1u;
    opts.window_title_utf8 = "TailRemote C ABI Test Window";
    return opts;
}

typedef struct WrongThreadArgs {
    TRV_ViewerHandle* handle;
    int32_t pump_status;
    int32_t stop_status;
} WrongThreadArgs;

static DWORD WINAPI wrong_thread_proc(LPVOID param) {
    WrongThreadArgs* args = (WrongThreadArgs*)param;
    uint32_t flags = 0;
    args->pump_status = trv_viewer_pump(args->handle, &flags);
    args->stop_status = trv_viewer_stop(args->handle);
    return 0;
}

static void test_abi_version_and_invalid_arguments(void) {
    TRV_ViewerHandle* handle = NULL;
    TRV_CreateParams cp;
    TRV_VideoConfig vcfg;
    TRV_AudioConfig acfg;
    TRV_StartOptions sopts;
    TRV_Metrics metrics;
    TRV_VideoAccessUnit au;
    TRV_AudioPacket ap;
    uint8_t dummy[16];
    uint32_t flags = 0;
    char err_buf[256];

    CHECK_TRUE(trv_abi_version() == TRV_ABI_VERSION);
    CHECK_TRUE(trv_metrics_struct_size() == sizeof(TRV_Metrics));
    CHECK_TRUE(strcmp(trv_status_string(TRV_STATUS_OK), "OK") == 0);
    CHECK_TRUE(strcmp(trv_status_string(TRV_STATUS_QUEUE_FULL), "QUEUE_FULL") == 0);

    /* NULL params / out_handle */
    CHECK_EQ_I32(trv_viewer_create(NULL, &handle), TRV_STATUS_INVALID_ARGUMENT);
    memset(&cp, 0, sizeof(cp));
    CHECK_EQ_I32(trv_viewer_create(&cp, NULL), TRV_STATUS_INVALID_ARGUMENT);

    /* Undersized struct_size */
    cp.struct_size = 4u;
    cp.abi_version = TRV_ABI_VERSION;
    CHECK_EQ_I32(trv_viewer_create(&cp, &handle), TRV_STATUS_INVALID_ARGUMENT);

    /* ABI major mismatch */
    cp.struct_size = (uint32_t)sizeof(TRV_CreateParams);
    cp.abi_version = ((TRV_ABI_VERSION_MAJOR + 1u) << 16);
    CHECK_EQ_I32(trv_viewer_create(&cp, &handle), TRV_STATUS_ABI_MISMATCH);
    CHECK_TRUE(handle == NULL);

    /* Valid create */
    cp.abi_version = TRV_ABI_VERSION;
    CHECK_EQ_I32(trv_viewer_create(&cp, &handle), TRV_STATUS_OK);
    CHECK_TRUE(handle != NULL);

    /* Start before configuring video & audio */
    sopts = make_ci_start_opts(320u, 240u, 1u);
    CHECK_EQ_I32(trv_viewer_start(handle, &sopts), TRV_STATUS_NOT_INITIALIZED);

    /* Invalid video configs */
    vcfg = make_default_video_cfg(8u, 240u, 30u); /* width < 16 */
    CHECK_EQ_I32(trv_viewer_configure_video(handle, &vcfg), TRV_STATUS_INVALID_ARGUMENT);
    vcfg = make_default_video_cfg(320u, 240u, 0u); /* fps_num == 0 */
    CHECK_EQ_I32(trv_viewer_configure_video(handle, &vcfg), TRV_STATUS_INVALID_ARGUMENT);
    vcfg = make_default_video_cfg(320u, 240u, 30u);
    vcfg.codec = 999u;
    CHECK_EQ_I32(trv_viewer_configure_video(handle, &vcfg), TRV_STATUS_INVALID_ARGUMENT);

    /* Invalid audio configs */
    acfg = make_default_audio_cfg(22050u, TRV_AUDIO_FMT_PCM_S16LE); /* bad rate */
    CHECK_EQ_I32(trv_viewer_configure_audio(handle, &acfg), TRV_STATUS_INVALID_ARGUMENT);
    acfg = make_default_audio_cfg(48000u, TRV_AUDIO_FMT_PCM_S24LE);
    acfg.channels = 1u; /* mono rejected */
    CHECK_EQ_I32(trv_viewer_configure_audio(handle, &acfg), TRV_STATUS_INVALID_ARGUMENT);
    acfg = make_default_audio_cfg(48000u, 99u); /* invalid sample format */
    CHECK_EQ_I32(trv_viewer_configure_audio(handle, &acfg), TRV_STATUS_INVALID_ARGUMENT);

    /* Submit & pump before start -> INVALID_STATE */
    memset(dummy, 0x55, sizeof(dummy));
    memset(&au, 0, sizeof(au));
    au.struct_size = (uint32_t)sizeof(TRV_VideoAccessUnit);
    au.data = dummy;
    au.data_size = sizeof(dummy);
    CHECK_EQ_I32(trv_viewer_submit_video_au(handle, &au), TRV_STATUS_INVALID_STATE);

    memset(&ap, 0, sizeof(ap));
    ap.struct_size = (uint32_t)sizeof(TRV_AudioPacket);
    ap.data = dummy;
    ap.data_size = sizeof(dummy);
    ap.frame_count = 2u;
    CHECK_EQ_I32(trv_viewer_submit_audio_pcm(handle, &ap), TRV_STATUS_INVALID_STATE);
    CHECK_EQ_I32(trv_viewer_pump(handle, &flags), TRV_STATUS_INVALID_STATE);

    /* Metrics with undersized struct_size */
    memset(&metrics, 0, sizeof(metrics));
    metrics.struct_size = 8u;
    CHECK_EQ_I32(trv_viewer_get_metrics(handle, &metrics), TRV_STATUS_INVALID_ARGUMENT);

    /* Error query works cleanly */
    err_buf[0] = '\0';
    CHECK_EQ_I32(trv_viewer_get_last_error(handle, err_buf, sizeof(err_buf)), TRV_STATUS_OK);
    CHECK_TRUE(err_buf[0] != '\0');

    /* Destroy NULL is safe */
    trv_viewer_destroy(handle);
    trv_viewer_destroy(NULL);
    printf("[PASS] test_abi_version_and_invalid_arguments\n");
}

static void test_wrong_thread_and_state_guards(void) {
    TRV_ViewerHandle* handle = NULL;
    TRV_CreateParams cp;
    TRV_VideoConfig vcfg = make_default_video_cfg(320u, 240u, 30u);
    TRV_AudioConfig acfg = make_default_audio_cfg(48000u, TRV_AUDIO_FMT_PCM_S24LE);
    TRV_StartOptions sopts = make_ci_start_opts(320u, 240u, 0u); /* real windowed mode */
    WrongThreadArgs wt;
    HANDLE th = NULL;
    uint32_t flags = 0;

    memset(&cp, 0, sizeof(cp));
    cp.struct_size = (uint32_t)sizeof(TRV_CreateParams);
    cp.abi_version = TRV_ABI_VERSION;
    CHECK_EQ_I32(trv_viewer_create(&cp, &handle), TRV_STATUS_OK);
    CHECK_EQ_I32(trv_viewer_configure_video(handle, &vcfg), TRV_STATUS_OK);
    CHECK_EQ_I32(trv_viewer_configure_audio(handle, &acfg), TRV_STATUS_OK);
    CHECK_EQ_I32(trv_viewer_start(handle, &sopts), TRV_STATUS_OK);

    /* Double start & configure while running must fail cleanly */
    CHECK_EQ_I32(trv_viewer_start(handle, &sopts), TRV_STATUS_INVALID_STATE);
    CHECK_EQ_I32(trv_viewer_configure_video(handle, &vcfg), TRV_STATUS_INVALID_STATE);
    CHECK_EQ_I32(trv_viewer_configure_audio(handle, &acfg), TRV_STATUS_INVALID_STATE);

    /* Calling pump/stop from another OS thread must return TRV_STATUS_WRONG_THREAD */
    wt.handle = handle;
    wt.pump_status = TRV_STATUS_OK;
    wt.stop_status = TRV_STATUS_OK;
    th = CreateThread(NULL, 0, wrong_thread_proc, &wt, 0, NULL);
    CHECK_TRUE(th != NULL);
    WaitForSingleObject(th, 5000);
    CloseHandle(th);
    CHECK_EQ_I32(wt.pump_status, TRV_STATUS_WRONG_THREAD);
    CHECK_EQ_I32(wt.stop_status, TRV_STATUS_WRONG_THREAD);

    /* Owner UI thread can still pump, resize, set title, and stop cleanly */
    CHECK_EQ_I32(trv_viewer_set_window_title(handle, "Updated Title UTF-8"), TRV_STATUS_OK);
    CHECK_EQ_I32(trv_viewer_resize(handle, 400u, 300u), TRV_STATUS_OK);
    CHECK_EQ_I32(trv_viewer_pump(handle, &flags), TRV_STATUS_OK);
    CHECK_EQ_I32(trv_viewer_stop(handle), TRV_STATUS_OK);
    CHECK_EQ_I32(trv_viewer_stop(handle), TRV_STATUS_OK); /* idempotent stop */

    trv_viewer_destroy(handle);
    printf("[PASS] test_wrong_thread_and_state_guards\n");
}

static void test_backpressure_and_keyframe_callback(void) {
    CallbackCounter cb;
    TRV_ViewerHandle* handle = NULL;
    TRV_CreateParams cp;
    TRV_VideoConfig vcfg = make_default_video_cfg(320u, 240u, 30u);
    TRV_AudioConfig acfg = make_default_audio_cfg(48000u, TRV_AUDIO_FMT_PCM_S16LE);
    TRV_StartOptions sopts = make_ci_start_opts(320u, 240u, 1u);
    TRV_Metrics metrics;
    uint8_t pcm_chunk[480 * 2 * 2];
    size_t au_size = 0;
    uint8_t* au_buf = NULL;
    int saw_queue_full = 0;
    int saw_evicted = 0;
    int i;

    memset(&cb, 0, sizeof(cb));
    memset(pcm_chunk, 0, sizeof(pcm_chunk));
    memset(&cp, 0, sizeof(cp));
    cp.struct_size = (uint32_t)sizeof(TRV_CreateParams);
    cp.abi_version = TRV_ABI_VERSION;
    cp.on_request_keyframe = on_keyframe_cb;
    cp.on_diagnostic_log = on_log_cb;
    cp.user_data = &cb;

    CHECK_EQ_I32(trv_viewer_create(&cp, &handle), TRV_STATUS_OK);

    /* Generate one real synthetic H.264 Annex-B I_PCM frame */
    CHECK_EQ_I32(trv_synth_generate_h264_ipcm_au(320u, 240u, 0u, NULL, 0u, &au_size), TRV_STATUS_OK);
    CHECK_TRUE(au_size > 0u);
    au_buf = (uint8_t*)malloc(au_size);
    CHECK_TRUE(au_buf != NULL);
    CHECK_EQ_I32(trv_synth_generate_h264_ipcm_au(320u, 240u, 0u, au_buf, au_size, &au_size), TRV_STATUS_OK);

    /* 1. RejectNewest backpressure test on bounded audio queue (capacity=1) */
    vcfg.encoded_queue_capacity = 1u;
    vcfg.overflow_policy = TRV_OVERFLOW_REJECT_NEWEST;
    acfg.packet_queue_capacity = 1u;
    acfg.overflow_policy = TRV_OVERFLOW_REJECT_NEWEST;
    CHECK_EQ_I32(trv_viewer_configure_video(handle, &vcfg), TRV_STATUS_OK);
    CHECK_EQ_I32(trv_viewer_configure_audio(handle, &acfg), TRV_STATUS_OK);
    CHECK_EQ_I32(trv_viewer_start(handle, &sopts), TRV_STATUS_OK);

    for (i = 0; i < 1500; ++i) {
        TRV_AudioPacket ap;
        int32_t st;
        memset(&ap, 0, sizeof(ap));
        ap.struct_size = (uint32_t)sizeof(TRV_AudioPacket);
        ap.data = pcm_chunk;
        ap.data_size = sizeof(pcm_chunk);
        ap.frame_count = 480u;
        ap.pts_us = (int64_t)i * 10000LL;
        ap.sequence = (uint64_t)i;
        st = trv_viewer_submit_audio_pcm(handle, &ap);
        if (st == TRV_STATUS_QUEUE_FULL) {
            saw_queue_full = 1;
            break;
        }
        CHECK_EQ_I32(st, TRV_STATUS_OK);
    }
    CHECK_TRUE(saw_queue_full == 1);

    memset(&metrics, 0, sizeof(metrics));
    metrics.struct_size = (uint32_t)sizeof(TRV_Metrics);
    CHECK_EQ_I32(trv_viewer_get_metrics(handle, &metrics), TRV_STATUS_OK);
    CHECK_TRUE(metrics.audio_packets_dropped_queue > 0u);
    CHECK_EQ_I32(trv_viewer_stop(handle), TRV_STATUS_OK);

    /* 2. DropOldest backpressure + keyframe callback test on bounded video queue (capacity=1) */
    vcfg.encoded_queue_capacity = 1u;
    vcfg.overflow_policy = TRV_OVERFLOW_DROP_OLDEST;
    acfg.packet_queue_capacity = 32u;
    acfg.overflow_policy = TRV_OVERFLOW_DROP_OLDEST;
    CHECK_EQ_I32(trv_viewer_configure_video(handle, &vcfg), TRV_STATUS_OK);
    CHECK_EQ_I32(trv_viewer_configure_audio(handle, &acfg), TRV_STATUS_OK);
    CHECK_EQ_I32(trv_viewer_start(handle, &sopts), TRV_STATUS_OK);

    for (i = 0; i < 400; ++i) {
        TRV_VideoAccessUnit au;
        int32_t st;
        memset(&au, 0, sizeof(au));
        au.struct_size = (uint32_t)sizeof(TRV_VideoAccessUnit);
        au.flags = TRV_VIDEO_FLAG_KEYFRAME;
        au.data = au_buf;
        au.data_size = au_size;
        au.pts_us = (int64_t)i * 33333LL;
        au.dts_us = au.pts_us;
        au.sequence = (uint64_t)i;
        st = trv_viewer_submit_video_au(handle, &au);
        if (st == TRV_STATUS_OK_EVICTED_OLDEST) {
            saw_evicted = 1;
            break;
        }
        CHECK_TRUE(st == TRV_STATUS_OK);
    }
    CHECK_TRUE(saw_evicted == 1 || cb.keyframe_requests > 0);
    if (saw_evicted) {
        CHECK_TRUE(cb.keyframe_requests > 0);
    }

    CHECK_EQ_I32(trv_viewer_stop(handle), TRV_STATUS_OK);
    free(au_buf);
    trv_viewer_destroy(handle);
    printf("[PASS] test_backpressure_and_keyframe_callback\n");
}

static void run_synthetic_av_pass(
    TRV_ViewerHandle* handle,
    uint32_t headless,
    uint32_t sample_rate,
    uint32_t sample_format) {
    TRV_VideoConfig vcfg = make_default_video_cfg(320u, 240u, 30u);
    TRV_AudioConfig acfg = make_default_audio_cfg(sample_rate, sample_format);
    TRV_StartOptions sopts = make_ci_start_opts(320u, 240u, headless);
    const uint32_t total_vframes = 15u; /* 0.5 s @ 30 fps */
    const uint32_t audio_pkt_frames = sample_rate / 100u;
    const uint32_t total_apackets = 50u; /* 0.5 s */
    const uint64_t total_aframes = (uint64_t)audio_pkt_frames * (uint64_t)total_apackets;
    size_t au_cap = 0;
    uint8_t* au_buf = NULL;
    size_t pcm_cap = 0;
    uint8_t* pcm_buf = NULL;
    uint32_t v = 0, a = 0;
    uint32_t drained = 0;
    int wait_iter;
    TRV_Metrics m;

    CHECK_EQ_I32(trv_viewer_configure_video(handle, &vcfg), TRV_STATUS_OK);
    CHECK_EQ_I32(trv_viewer_configure_audio(handle, &acfg), TRV_STATUS_OK);
    CHECK_EQ_I32(trv_viewer_start(handle, &sopts), TRV_STATUS_OK);

    CHECK_EQ_I32(trv_synth_generate_h264_ipcm_au(320u, 240u, 0u, NULL, 0u, &au_cap), TRV_STATUS_OK);
    au_buf = (uint8_t*)malloc(au_cap + 256u);
    CHECK_TRUE(au_buf != NULL);

    CHECK_EQ_I32(
        trv_synth_generate_audio_pcm(sample_rate, sample_format, 0u, audio_pkt_frames, total_aframes, NULL, 0u, &pcm_cap),
        TRV_STATUS_OK);
    pcm_buf = (uint8_t*)malloc(pcm_cap);
    CHECK_TRUE(pcm_buf != NULL);

    while (v < total_vframes || a < total_apackets) {
        uint32_t pump_flags = 0;
        if (v < total_vframes) {
            size_t actual_au = 0;
            TRV_VideoAccessUnit au;
            int32_t st;
            CHECK_EQ_I32(
                trv_synth_generate_h264_ipcm_au(320u, 240u, v, au_buf, au_cap + 256u, &actual_au),
                TRV_STATUS_OK);
            memset(&au, 0, sizeof(au));
            au.struct_size = (uint32_t)sizeof(TRV_VideoAccessUnit);
            au.flags = TRV_VIDEO_FLAG_KEYFRAME | (v == 0u ? TRV_VIDEO_FLAG_DISCONTINUITY : 0u);
            au.data = au_buf;
            au.data_size = actual_au;
            au.pts_us = (int64_t)v * 33333LL;
            au.dts_us = au.pts_us;
            au.sequence = v;
            st = trv_viewer_submit_video_au(handle, &au);
            CHECK_TRUE(st == TRV_STATUS_OK || st == TRV_STATUS_OK_EVICTED_OLDEST);
            /* Immediately poison caller buffer to prove synchronous copy ownership. */
            memset(au_buf, 0xAA, actual_au);
            v++;
        }

        /* Submit ~3 audio packets (30ms) per video frame (~33ms) */
        for (wait_iter = 0; wait_iter < 3 && a < total_apackets; ++wait_iter) {
            size_t actual_pcm = 0;
            TRV_AudioPacket ap;
            int32_t st;
            CHECK_EQ_I32(
                trv_synth_generate_audio_pcm(
                    sample_rate, sample_format, (uint64_t)a * audio_pkt_frames,
                    audio_pkt_frames, total_aframes, pcm_buf, pcm_cap, &actual_pcm),
                TRV_STATUS_OK);
            memset(&ap, 0, sizeof(ap));
            ap.struct_size = (uint32_t)sizeof(TRV_AudioPacket);
            ap.flags = (a == 0u ? TRV_AUDIO_FLAG_DISCONTINUITY : 0u);
            ap.data = pcm_buf;
            ap.data_size = actual_pcm;
            ap.frame_count = audio_pkt_frames;
            ap.pts_us = (int64_t)a * 10000LL;
            ap.sequence = a;
            st = trv_viewer_submit_audio_pcm(handle, &ap);
            CHECK_TRUE(st == TRV_STATUS_OK || st == TRV_STATUS_OK_EVICTED_OLDEST);
            memset(pcm_buf, 0xBB, actual_pcm);
            a++;
        }

        CHECK_EQ_I32(trv_viewer_pump(handle, &pump_flags), TRV_STATUS_OK);
        Sleep(15);
    }

    CHECK_EQ_I32(trv_viewer_notify_video_eos(handle, total_vframes), TRV_STATUS_OK);
    CHECK_EQ_I32(trv_viewer_notify_audio_eos(handle), TRV_STATUS_OK);

    for (wait_iter = 0; wait_iter < 150; ++wait_iter) {
        uint32_t pump_flags = 0;
        CHECK_EQ_I32(trv_viewer_pump(handle, &pump_flags), TRV_STATUS_OK);
        CHECK_EQ_I32(trv_viewer_is_drained(handle, &drained), TRV_STATUS_OK);
        if (drained != 0u) {
            break;
        }
        Sleep(10);
    }

    memset(&m, 0, sizeof(m));
    m.struct_size = (uint32_t)sizeof(TRV_Metrics);
    CHECK_EQ_I32(trv_viewer_get_metrics(handle, &m), TRV_STATUS_OK);
    CHECK_TRUE(m.abi_version == TRV_ABI_VERSION);
    CHECK_TRUE(m.is_headless_render == headless);
    CHECK_TRUE(m.physical_hw_verified == 0u); /* WARP + null audio must never claim physical verification */
    CHECK_TRUE(m.video_source_frames_generated == total_vframes);
    CHECK_TRUE(m.video_packets_submitted == total_vframes);
    CHECK_TRUE(m.audio_packets_submitted == total_apackets);
    CHECK_TRUE(m.audio_frames_rendered > 0u);
    CHECK_TRUE(
        m.audio_underrun_events ==
        (m.audio_underrun_startup_events + m.audio_underrun_steady_state_events + m.audio_underrun_drain_events));
    if (m.active_decode_path != TRV_DECODE_PATH_UNAVAILABLE) {
        CHECK_TRUE(m.video_frames_decoded > 0u);
        CHECK_TRUE(m.video_frames_rendered > 0u);
    }

    CHECK_EQ_I32(trv_viewer_stop(handle), TRV_STATUS_OK);
    free(au_buf);
    free(pcm_buf);
}

static void test_repeated_lifecycle_windowed_and_headless(void) {
    TRV_ViewerHandle* handle = NULL;
    TRV_CreateParams cp;

    memset(&cp, 0, sizeof(cp));
    cp.struct_size = (uint32_t)sizeof(TRV_CreateParams);
    cp.abi_version = TRV_ABI_VERSION;
    CHECK_EQ_I32(trv_viewer_create(&cp, &handle), TRV_STATUS_OK);

    /* Pass 1: Windowed (real Win32 HWND + DXGI swapchain on WARP) + 48 kHz 24-bit PCM */
    run_synthetic_av_pass(handle, 0u, 48000u, TRV_AUDIO_FMT_PCM_S24LE);

    /* Pass 2 on SAME handle: Reconfigure & Restart in Headless + 44.1 kHz 16-bit PCM */
    run_synthetic_av_pass(handle, 1u, 44100u, TRV_AUDIO_FMT_PCM_S16LE);

    trv_viewer_destroy(handle);
    printf("[PASS] test_repeated_lifecycle_windowed_and_headless\n");
}

int main(void) {
    test_abi_version_and_invalid_arguments();
    test_wrong_thread_and_state_guards();
    test_backpressure_and_keyframe_callback();
    test_repeated_lifecycle_windowed_and_headless();

    if (g_failures > 0) {
        fprintf(stderr, "C ABI test failures: %d\n", g_failures);
        return 1;
    }
    printf("All pure C11 ABI tests passed.\n");
    return 0;
}
