/*
 * TailRemote Native Windows Viewer — Stable Versioned C ABI / FFI
 * Licensed under GNU AGPL-3.0 (see repository root LICENSE).
 *
 * Pure C99/C11 header designed for direct FFI consumption by a future shared
 * Rust client (or any C/C++/FFI caller) on Windows x64 without exposing C++
 * classes, exceptions, STL containers, or Win32 headers.
 *
 * ============================================================================
 * ABI CONTRACT: VERSIONING, MEMORY OWNERSHIP, THREADING & EXCEPTION SAFETY
 * ============================================================================
 *
 * 1. Versioning & Struct Size Negotiation:
 *    - Callers MUST set `struct_size = sizeof(TRV_...)` on every config,
 *      submission, and output struct passed across the boundary.
 *    - Callers MUST set `abi_version = TRV_ABI_VERSION` in TRV_CreateParams.
 *    - Major version mismatch returns TRV_STATUS_ABI_MISMATCH.
 *    - Undersized `struct_size` returns TRV_STATUS_INVALID_ARGUMENT.
 *
 * 2. Memory Ownership:
 *    - Opaque handle (`TRV_ViewerHandle*`): created by `trv_viewer_create` and
 *      destroyed exclusively by `trv_viewer_destroy`.
 *    - Input media payloads (`TRV_VideoAccessUnit.data`, `TRV_AudioPacket.data`)
 *      and UTF-8 strings (`window_title_utf8`): caller-owned and copied
 *      synchronously BEFORE the API function returns. Callers may immediately
 *      reuse or free their buffers after the call returns.
 *    - Output structs (`TRV_Metrics`) and error buffers (`trv_viewer_get_last_error`):
 *      caller-allocated. Fixed-width NUL-terminated UTF-8 arrays avoid any
 *      cross-allocator malloc/free between MSVC CRT and Rust.
 *    - Static strings returned by `trv_status_string`: library-owned static
 *      storage; never freed by caller.
 *    - Callback strings (`reason_utf8`, `message_utf8`): valid ONLY for the
 *      duration of the callback invocation; copy if needed beyond callback scope.
 *    - `user_data` passed in `TRV_CreateParams`: must remain valid until
 *      `trv_viewer_stop` / `trv_viewer_destroy` returns.
 *
 * 3. Threading & UI Thread Affinity:
 *    - Windowed mode (`headless == 0`, DLL-owned Win32 HWND):
 *      `trv_viewer_start`, `trv_viewer_pump`, `trv_viewer_resize`,
 *      `trv_viewer_set_window_title`, `trv_viewer_stop`, and `trv_viewer_destroy`
 *      MUST be called from the same OS thread (the UI thread owning the Win32
 *      window message loop). Calling `trv_viewer_pump` from a different OS
 *      thread returns `TRV_STATUS_WRONG_THREAD`.
 *    - Headless mode (`headless == 1`): no Win32 HWND is created; `trv_viewer_pump`
 *      renders to an offscreen D3D11 target and still enforces single-owner pump
 *      discipline with `trv_viewer_start`/`trv_viewer_stop`.
 *    - Media submission & queries (`trv_viewer_submit_video_au`,
 *      `trv_viewer_submit_audio_pcm`, `trv_viewer_notify_video_eos`,
 *      `trv_viewer_notify_audio_eos`, `trv_viewer_is_drained`,
 *      `trv_viewer_get_metrics`, `trv_viewer_get_last_error`) are THREAD-SAFE
 *      and may be called concurrently from external transport/worker threads.
 *    - Callbacks (`on_request_keyframe`, `on_diagnostic_log`) may be invoked
 *      from internal decode/submit threads. They MUST NOT block and MUST NOT
 *      re-entrantly call `trv_viewer_stop` or `trv_viewer_destroy`.
 *      `trv_viewer_stop` joins all internal threads before returning, so no
 *      callbacks fire after `trv_viewer_stop` completes.
 *
 * 4. Exception Safety:
 *    - Every exported function catches all C++ exceptions internally and maps
 *      them to negative `TRV_Status` codes (`TRV_STATUS_OUT_OF_MEMORY` or
 *      `TRV_STATUS_INTERNAL_ERROR`). No C++ exception ever crosses the ABI.
 */

#ifndef TAILREMOTE_VIEWER_C_ABI_H
#define TAILREMOTE_VIEWER_C_ABI_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#if defined(_WIN32)
  #if defined(TRV_BUILD_DLL)
    #define TRV_API __declspec(dllexport)
  #elif defined(TRV_STATIC_LIB)
    #define TRV_API
  #else
    #define TRV_API __declspec(dllimport)
  #endif
  #define TRV_CALL __cdecl
#else
  #define TRV_API
  #define TRV_CALL
#endif

#define TRV_ABI_VERSION_MAJOR 1u
#define TRV_ABI_VERSION_MINOR 0u
#define TRV_ABI_VERSION ((TRV_ABI_VERSION_MAJOR << 16) | TRV_ABI_VERSION_MINOR)

/* Opaque viewer instance handle. */
typedef struct TRV_ViewerHandle TRV_ViewerHandle;

/* Explicit signed 32-bit status codes. Non-negative = accepted/ok, negative = error. */
typedef enum TRV_Status {
    TRV_STATUS_OK_EVICTED_OLDEST = 1,      /* Accepted, but oldest queued item was evicted (DropOldest). */
    TRV_STATUS_OK = 0,
    TRV_STATUS_INVALID_ARGUMENT = -1,
    TRV_STATUS_ABI_MISMATCH = -2,
    TRV_STATUS_INVALID_STATE = -3,
    TRV_STATUS_QUEUE_FULL = -4,            /* Backpressure: rejected because bounded queue is full. */
    TRV_STATUS_NOT_INITIALIZED = -5,
    TRV_STATUS_BACKEND_UNAVAILABLE = -6,
    TRV_STATUS_WINDOW_FAILED = -7,
    TRV_STATUS_WRONG_THREAD = -8,
    TRV_STATUS_INTERNAL_ERROR = -9,
    TRV_STATUS_OUT_OF_MEMORY = -10
} TRV_Status;

typedef enum TRV_VideoCodec {
    TRV_VIDEO_CODEC_H264_ANNEXB = 1
} TRV_VideoCodec;

typedef enum TRV_DecodePreference {
    TRV_DECODE_AUTO_HW_THEN_SW = 0,
    TRV_DECODE_FORCE_SOFTWARE = 1
} TRV_DecodePreference;

typedef enum TRV_ActiveDecodePath {
    TRV_DECODE_PATH_NONE = 0,
    TRV_DECODE_PATH_HARDWARE_D3D11 = 1,
    TRV_DECODE_PATH_SOFTWARE_CPU_FALLBACK = 2,
    TRV_DECODE_PATH_UNAVAILABLE = 3
} TRV_ActiveDecodePath;

typedef enum TRV_AudioSampleFormat {
    TRV_AUDIO_FMT_PCM_S16LE = 1,       /* 16-bit signed LE interleaved stereo (2 bytes/sample). */
    TRV_AUDIO_FMT_PCM_S24LE = 2,       /* 24-bit signed LE packed stereo (3 bytes/sample). */
    TRV_AUDIO_FMT_PCM_S24_IN_32LE = 3  /* 24-bit valid MSB-aligned in 32-bit LE container (4 bytes/sample). */
} TRV_AudioSampleFormat;

typedef enum TRV_AudioBackendMode {
    TRV_AUDIO_BACKEND_WASAPI_SHARED_EVENT = 0,
    TRV_AUDIO_BACKEND_NULL_PACED_CI_ONLY = 1
} TRV_AudioBackendMode;

typedef enum TRV_QueueOverflowPolicy {
    TRV_OVERFLOW_DROP_OLDEST = 0,
    TRV_OVERFLOW_REJECT_NEWEST = 1
} TRV_QueueOverflowPolicy;

typedef enum TRV_LogLevel {
    TRV_LOG_INFO = 0,
    TRV_LOG_WARN = 1,
    TRV_LOG_ERROR = 2
} TRV_LogLevel;

/* Bitflags for TRV_VideoAccessUnit.flags */
#define TRV_VIDEO_FLAG_KEYFRAME      (1u << 0)
#define TRV_VIDEO_FLAG_DISCONTINUITY (1u << 1)

/* Bitflags for TRV_AudioPacket.flags */
#define TRV_AUDIO_FLAG_DISCONTINUITY (1u << 0)

/* Bitflags returned by trv_viewer_pump via out_flags */
#define TRV_PUMP_FLAG_FRAME_RENDERED (1u << 0)
#define TRV_PUMP_FLAG_WINDOW_CLOSED  (1u << 1)
#define TRV_PUMP_FLAG_DRAINED        (1u << 2)

typedef void (TRV_CALL *TRV_KeyframeRequestCallback)(void* user_data, const char* reason_utf8);
typedef void (TRV_CALL *TRV_DiagnosticLogCallback)(void* user_data, int32_t level, const char* message_utf8);

typedef struct TRV_CreateParams {
    uint32_t struct_size;
    uint32_t abi_version;
    TRV_KeyframeRequestCallback on_request_keyframe;
    TRV_DiagnosticLogCallback on_diagnostic_log;
    void* user_data;
} TRV_CreateParams;

typedef struct TRV_VideoConfig {
    uint32_t struct_size;
    uint32_t codec;                   /* TRV_VideoCodec */
    uint32_t width;                   /* >= 16 */
    uint32_t height;                  /* >= 16 */
    uint32_t fps_num;                 /* > 0 */
    uint32_t fps_den;                 /* > 0 */
    uint32_t decode_preference;       /* TRV_DecodePreference */
    uint32_t overflow_policy;         /* TRV_QueueOverflowPolicy */
    uint32_t encoded_queue_capacity;  /* > 0 (0 uses default 8) */
    uint32_t decoded_queue_capacity;  /* > 0 (0 uses default 3) */
} TRV_VideoConfig;

typedef struct TRV_AudioConfig {
    uint32_t struct_size;
    uint32_t sample_rate;             /* 44100 or 48000 */
    uint16_t channels;                /* 2 (stereo) */
    uint16_t reserved0;
    uint32_t sample_format;           /* TRV_AudioSampleFormat */
    uint32_t ring_buffer_capacity_ms; /* > 0 (0 uses default 120) */
    uint32_t prebuffer_ms;            /* <= ring_buffer_capacity_ms / 2 */
    uint32_t packet_queue_capacity;   /* > 0 (0 uses default 32) */
    uint32_t overflow_policy;         /* TRV_QueueOverflowPolicy */
    uint32_t backend_mode;            /* TRV_AudioBackendMode */
} TRV_AudioConfig;

typedef struct TRV_StartOptions {
    uint32_t struct_size;
    uint32_t viewport_width;
    uint32_t viewport_height;
    uint32_t headless;                 /* 0 = windowed, 1 = headless offscreen */
    uint32_t force_warp;               /* 0 = default GPU, 1 = force D3D11 WARP */
    uint32_t allow_missing_mf_decoder; /* 0 = strict, 1 = CI smoke fallback only */
    uint32_t show_window;              /* 1 = show HWND, 0 = hidden (windowed only) */
    uint32_t reserved0;
    void* external_hwnd;               /* Optional caller-owned HWND (NULL = DLL-owned window) */
    const char* window_title_utf8;     /* Optional UTF-8 title (copied synchronously) */
} TRV_StartOptions;

typedef struct TRV_VideoAccessUnit {
    uint32_t struct_size;
    uint32_t flags;           /* TRV_VIDEO_FLAG_* */
    const uint8_t* data;      /* Annex-B H.264 bytes; caller-owned, copied before return */
    size_t data_size;
    int64_t pts_us;
    int64_t dts_us;
    int64_t capture_wall_us;
    uint64_t sequence;
} TRV_VideoAccessUnit;

typedef struct TRV_AudioPacket {
    uint32_t struct_size;
    uint32_t flags;           /* TRV_AUDIO_FLAG_* */
    const uint8_t* data;      /* Interleaved stereo PCM bytes; caller-owned, copied before return */
    size_t data_size;
    uint32_t frame_count;
    uint32_t reserved0;
    int64_t pts_us;
    uint64_t sequence;
} TRV_AudioPacket;

typedef struct TRV_LatencyStatsUs {
    uint64_t samples;
    double avg_us;
    double min_us;
    double p50_us;
    double p95_us;
    double max_us;
} TRV_LatencyStatsUs;

typedef struct TRV_SignedDeltaStatsUs {
    uint64_t samples;
    double avg_us;
    double min_us;
    double max_us;
} TRV_SignedDeltaStatsUs;

typedef struct TRV_Metrics {
    uint32_t struct_size;
    uint32_t abi_version;

    uint32_t is_warp_adapter;
    uint32_t is_headless_render;
    uint32_t physical_hw_verified;
    uint32_t active_decode_path;
    uint32_t decode_fallback_occurred;
    uint32_t active_audio_backend;
    uint32_t wasapi_initialized;
    uint32_t reserved0;

    uint64_t video_source_frames_generated;
    uint64_t video_packets_submitted;
    uint64_t video_packets_dropped_queue;
    uint64_t video_decode_errors;
    uint64_t video_frames_decoded;
    uint64_t video_frames_dropped_render_queue;
    uint64_t video_frames_rendered;

    uint32_t video_encoded_queue_depth;
    uint32_t video_encoded_queue_peak;
    uint32_t video_encoded_queue_capacity;
    uint32_t video_decoded_queue_depth;
    uint32_t video_decoded_queue_peak;
    uint32_t video_decoded_queue_capacity;

    double achieved_video_fps;

    uint64_t audio_packets_submitted;
    uint64_t audio_packets_dropped_queue;
    uint64_t audio_frames_written;
    uint64_t audio_frames_dropped_ring_overflow;
    uint64_t audio_frames_rendered;
    uint64_t audio_underrun_events;
    uint64_t audio_underrun_frames;
    uint64_t audio_underrun_startup_events;
    uint64_t audio_underrun_startup_frames;
    uint64_t audio_underrun_steady_state_events;
    uint64_t audio_underrun_steady_state_frames;
    uint64_t audio_underrun_drain_events;
    uint64_t audio_underrun_drain_frames;

    uint32_t audio_ring_buffered_frames;
    uint32_t audio_ring_peak_frames;
    uint32_t audio_ring_capacity_frames;
    uint32_t reserved1;

    TRV_LatencyStatsUs decode_time_us;
    TRV_LatencyStatsUs render_time_us;
    TRV_LatencyStatsUs audio_callback_interval_us;

    int64_t video_last_pts_us;
    int64_t audio_last_pts_us;
    TRV_SignedDeltaStatsUs av_clock_delta_us;

    double elapsed_seconds;

    char gpu_adapter[128];
    char decoder_name[128];
    char decode_fallback_reason[256];
    char audio_device_name[128];
    char audio_requested_format[128];
    char audio_mix_format[128];
    char audio_init_note[256];
} TRV_Metrics;

/* Metadata & diagnostics */
TRV_API uint32_t TRV_CALL trv_abi_version(void);
TRV_API size_t TRV_CALL trv_metrics_struct_size(void);
TRV_API const char* TRV_CALL trv_status_string(int32_t status);

/* Lifecycle (UI thread in windowed mode) */
TRV_API int32_t TRV_CALL trv_viewer_create(
    const TRV_CreateParams* params,
    TRV_ViewerHandle** out_handle);

TRV_API void TRV_CALL trv_viewer_destroy(TRV_ViewerHandle* handle);

TRV_API int32_t TRV_CALL trv_viewer_configure_video(
    TRV_ViewerHandle* handle,
    const TRV_VideoConfig* config);

TRV_API int32_t TRV_CALL trv_viewer_configure_audio(
    TRV_ViewerHandle* handle,
    const TRV_AudioConfig* config);

TRV_API int32_t TRV_CALL trv_viewer_start(
    TRV_ViewerHandle* handle,
    const TRV_StartOptions* options);

TRV_API int32_t TRV_CALL trv_viewer_stop(TRV_ViewerHandle* handle);

/* Render / message pump & window control (UI thread in windowed mode) */
TRV_API int32_t TRV_CALL trv_viewer_pump(
    TRV_ViewerHandle* handle,
    uint32_t* out_flags);

TRV_API int32_t TRV_CALL trv_viewer_resize(
    TRV_ViewerHandle* handle,
    uint32_t width,
    uint32_t height);

TRV_API int32_t TRV_CALL trv_viewer_set_window_title(
    TRV_ViewerHandle* handle,
    const char* title_utf8);

/* Thread-safe media submission & EOS signaling */
TRV_API int32_t TRV_CALL trv_viewer_submit_video_au(
    TRV_ViewerHandle* handle,
    const TRV_VideoAccessUnit* unit);

TRV_API int32_t TRV_CALL trv_viewer_submit_audio_pcm(
    TRV_ViewerHandle* handle,
    const TRV_AudioPacket* packet);

TRV_API int32_t TRV_CALL trv_viewer_notify_video_eos(
    TRV_ViewerHandle* handle,
    uint64_t total_source_frames);

TRV_API int32_t TRV_CALL trv_viewer_notify_audio_eos(
    TRV_ViewerHandle* handle);

/* Thread-safe status, drain, metrics & error queries */
TRV_API int32_t TRV_CALL trv_viewer_is_drained(
    const TRV_ViewerHandle* handle,
    uint32_t* out_is_drained);

TRV_API int32_t TRV_CALL trv_viewer_get_metrics(
    const TRV_ViewerHandle* handle,
    TRV_Metrics* out_metrics);

TRV_API int32_t TRV_CALL trv_viewer_get_last_error(
    const TRV_ViewerHandle* handle,
    char* out_buf,
    size_t buf_size);

#ifdef __cplusplus
}
#endif

#endif /* TAILREMOTE_VIEWER_C_ABI_H */
