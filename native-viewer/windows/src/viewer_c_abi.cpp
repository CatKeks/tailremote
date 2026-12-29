// TailRemote Native Windows Viewer — Stable Versioned C ABI Implementation
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

#include "tailremote_viewer/viewer_c_abi.h"
#include "tailremote_viewer/viewer_synthetic_c_abi.h"

#include "pcm_converter.h"
#include "synthetic_generator.h"
#include "viewer_session.h"
#include "viewer_window.h"

#include <windows.h>
#include <objbase.h>

#include <algorithm>
#include <atomic>
#include <cstring>
#include <exception>
#include <mutex>
#include <new>
#include <string>
#include <vector>

using namespace tailremote::viewer;

namespace {

void CopyStringFixed(char* dst, size_t dst_cap, const std::string& src) {
    if (!dst || dst_cap == 0) {
        return;
    }
    const size_t n = std::min(dst_cap - 1u, src.size());
    if (n > 0) {
        std::memcpy(dst, src.data(), n);
    }
    dst[n] = '\0';
}

std::wstring Utf8ToWide(const char* utf8) {
    if (!utf8 || !*utf8) {
        return {};
    }
    const int needed = MultiByteToWideChar(CP_UTF8, 0, utf8, -1, nullptr, 0);
    if (needed <= 1) {
        return {};
    }
    std::wstring out(static_cast<size_t>(needed - 1), L'\0');
    MultiByteToWideChar(CP_UTF8, 0, utf8, -1, out.data(), needed);
    return out;
}

TRV_LatencyStatsUs ConvertLatency(const LatencyStatsUs& s) {
    TRV_LatencyStatsUs out{};
    out.samples = s.samples;
    out.avg_us = s.avg_us;
    out.min_us = s.min_us;
    out.p50_us = s.p50_us;
    out.p95_us = s.p95_us;
    out.max_us = s.max_us;
    return out;
}

TRV_SignedDeltaStatsUs ConvertDelta(const SignedDeltaStatsUs& s) {
    TRV_SignedDeltaStatsUs out{};
    out.samples = s.samples;
    out.avg_us = s.avg_us;
    out.min_us = s.min_us;
    out.max_us = s.max_us;
    return out;
}

bool ValidateAudioFormat(uint32_t fmt, AudioSampleFormat& out) {
    switch (fmt) {
        case TRV_AUDIO_FMT_PCM_S16LE:
            out = AudioSampleFormat::PcmS16Le;
            return true;
        case TRV_AUDIO_FMT_PCM_S24LE:
            out = AudioSampleFormat::PcmS24Le;
            return true;
        case TRV_AUDIO_FMT_PCM_S24_IN_32LE:
            out = AudioSampleFormat::PcmS24In32Le;
            return true;
        default:
            return false;
    }
}

}  // namespace

struct TRV_ViewerHandle {
    std::mutex lifecycle_mutex;
    mutable std::mutex error_mutex;
    std::string last_error;

    ViewerSession session;
    ViewerWindow window;

    VideoStreamConfig video_cfg{};
    AudioStreamConfig audio_cfg{};
    bool video_configured = false;
    bool audio_configured = false;

    std::atomic<bool> started{false};
    bool owns_window = false;
    bool is_headless = false;
    DWORD owner_thread_id = 0;
    bool com_initialized_here = false;

    TRV_KeyframeRequestCallback on_request_keyframe = nullptr;
    TRV_DiagnosticLogCallback on_diagnostic_log = nullptr;
    void* user_data = nullptr;

    void SetError(const std::string& msg) {
        std::lock_guard<std::mutex> lock(error_mutex);
        last_error = msg;
    }

    void ClearError() {
        std::lock_guard<std::mutex> lock(error_mutex);
        last_error.clear();
    }
};

static int32_t MapSubmitStatus(SubmitStatus st) {
    switch (st) {
        case SubmitStatus::Ok:
            return TRV_STATUS_OK;
        case SubmitStatus::OkEvictedOldest:
            return TRV_STATUS_OK_EVICTED_OLDEST;
        case SubmitStatus::DroppedQueueFull:
            return TRV_STATUS_QUEUE_FULL;
        case SubmitStatus::InvalidConfigOrPayload:
            return TRV_STATUS_INVALID_ARGUMENT;
        case SubmitStatus::NotRunning:
            return TRV_STATUS_INVALID_STATE;
        default:
            return TRV_STATUS_INTERNAL_ERROR;
    }
}

#define TRV_TRY_BEGIN try {
#define TRV_TRY_END_HANDLE(h)                                              \
    } catch (const std::bad_alloc&) {                                      \
        if ((h) != nullptr) {                                              \
            (h)->SetError("Out of memory");                                \
        }                                                                  \
        return TRV_STATUS_OUT_OF_MEMORY;                                   \
    } catch (const std::exception& ex) {                                   \
        if ((h) != nullptr) {                                              \
            (h)->SetError(ex.what());                                      \
        }                                                                  \
        return TRV_STATUS_INTERNAL_ERROR;                                  \
    } catch (...) {                                                        \
        if ((h) != nullptr) {                                              \
            (h)->SetError("Unknown internal C++ exception");               \
        }                                                                  \
        return TRV_STATUS_INTERNAL_ERROR;                                  \
    }

#define TRV_TRY_END_NO_HANDLE                                              \
    } catch (const std::bad_alloc&) {                                      \
        return TRV_STATUS_OUT_OF_MEMORY;                                   \
    } catch (...) {                                                        \
        return TRV_STATUS_INTERNAL_ERROR;                                  \
    }

extern "C" {

TRV_API uint32_t TRV_CALL trv_abi_version(void) {
    return TRV_ABI_VERSION;
}

TRV_API size_t TRV_CALL trv_metrics_struct_size(void) {
    return sizeof(TRV_Metrics);
}

TRV_API const char* TRV_CALL trv_status_string(int32_t status) {
    switch (status) {
        case TRV_STATUS_OK_EVICTED_OLDEST:
            return "OK_EVICTED_OLDEST";
        case TRV_STATUS_OK:
            return "OK";
        case TRV_STATUS_INVALID_ARGUMENT:
            return "INVALID_ARGUMENT";
        case TRV_STATUS_ABI_MISMATCH:
            return "ABI_MISMATCH";
        case TRV_STATUS_INVALID_STATE:
            return "INVALID_STATE";
        case TRV_STATUS_QUEUE_FULL:
            return "QUEUE_FULL";
        case TRV_STATUS_NOT_INITIALIZED:
            return "NOT_INITIALIZED";
        case TRV_STATUS_BACKEND_UNAVAILABLE:
            return "BACKEND_UNAVAILABLE";
        case TRV_STATUS_WINDOW_FAILED:
            return "WINDOW_FAILED";
        case TRV_STATUS_WRONG_THREAD:
            return "WRONG_THREAD";
        case TRV_STATUS_INTERNAL_ERROR:
            return "INTERNAL_ERROR";
        case TRV_STATUS_OUT_OF_MEMORY:
            return "OUT_OF_MEMORY";
        default:
            return "UNKNOWN_STATUS";
    }
}

TRV_API int32_t TRV_CALL trv_viewer_create(
    const TRV_CreateParams* params,
    TRV_ViewerHandle** out_handle) {
    TRV_TRY_BEGIN
    if (!params || !out_handle) {
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    *out_handle = nullptr;

    if (params->struct_size < sizeof(TRV_CreateParams)) {
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    const uint32_t caller_major = (params->abi_version >> 16) & 0xFFFFu;
    if (caller_major != TRV_ABI_VERSION_MAJOR) {
        return TRV_STATUS_ABI_MISMATCH;
    }

    auto* handle = new TRV_ViewerHandle();
    const HRESULT com_hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    if (SUCCEEDED(com_hr)) {
        handle->com_initialized_here = true;
    } else if (com_hr != RPC_E_CHANGED_MODE) {
        delete handle;
        return TRV_STATUS_BACKEND_UNAVAILABLE;
    }

    handle->on_request_keyframe = params->on_request_keyframe;
    handle->on_diagnostic_log = params->on_diagnostic_log;
    handle->user_data = params->user_data;

    ViewerControlCallbacks cbs;
    if (handle->on_request_keyframe) {
        cbs.on_request_keyframe = [handle](const std::string& reason) {
            if (handle->on_request_keyframe) {
                handle->on_request_keyframe(handle->user_data, reason.c_str());
            }
        };
    }
    if (handle->on_diagnostic_log) {
        cbs.on_diagnostic_log = [handle](const std::string& msg) {
            if (handle->on_diagnostic_log) {
                handle->on_diagnostic_log(handle->user_data, TRV_LOG_INFO, msg.c_str());
            }
        };
    }
    handle->session.SetCallbacks(std::move(cbs));

    *out_handle = handle;
    return TRV_STATUS_OK;
    TRV_TRY_END_NO_HANDLE
}

TRV_API void TRV_CALL trv_viewer_destroy(TRV_ViewerHandle* handle) {
    if (!handle) {
        return;
    }
    try {
        {
            std::lock_guard<std::mutex> lock(handle->lifecycle_mutex);
            if (handle->started.exchange(false, std::memory_order_acq_rel)) {
                handle->session.Stop();
                if (handle->owns_window) {
                    handle->window.Destroy();
                    handle->owns_window = false;
                }
            }
        }
        const bool uninit_com = handle->com_initialized_here;
        delete handle;
        if (uninit_com) {
            CoUninitialize();
        }
    } catch (...) {
        // Never allow C++ exceptions to cross the C ABI boundary.
    }
}

TRV_API int32_t TRV_CALL trv_viewer_configure_video(
    TRV_ViewerHandle* handle,
    const TRV_VideoConfig* config) {
    TRV_TRY_BEGIN
    if (!handle || !config || config->struct_size < sizeof(TRV_VideoConfig)) {
        if (handle) handle->SetError("Invalid TRV_VideoConfig pointer or struct_size");
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    std::lock_guard<std::mutex> lock(handle->lifecycle_mutex);
    if (handle->started.load(std::memory_order_acquire)) {
        handle->SetError("Cannot configure video while viewer is running");
        return TRV_STATUS_INVALID_STATE;
    }
    if (config->codec != TRV_VIDEO_CODEC_H264_ANNEXB ||
        config->width < 16u || config->height < 16u ||
        config->fps_num == 0u || config->fps_den == 0u) {
        handle->SetError("Unsupported video codec, dimensions (<16), or frame rate");
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    if (config->decode_preference != TRV_DECODE_AUTO_HW_THEN_SW &&
        config->decode_preference != TRV_DECODE_FORCE_SOFTWARE) {
        handle->SetError("Invalid decode_preference value");
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    if (config->overflow_policy != TRV_OVERFLOW_DROP_OLDEST &&
        config->overflow_policy != TRV_OVERFLOW_REJECT_NEWEST) {
        handle->SetError("Invalid video overflow_policy value");
        return TRV_STATUS_INVALID_ARGUMENT;
    }

    VideoStreamConfig cfg;
    cfg.codec = VideoCodec::H264AnnexB;
    cfg.width = config->width;
    cfg.height = config->height;
    cfg.fps_num = config->fps_num;
    cfg.fps_den = config->fps_den;
    cfg.decode_preference = (config->decode_preference == TRV_DECODE_FORCE_SOFTWARE)
                                ? DecodePreference::ForceSoftware
                                : DecodePreference::AutoHardwareThenSoftware;
    cfg.overflow_behavior = (config->overflow_policy == TRV_OVERFLOW_REJECT_NEWEST)
                                ? QueueOverflowBehavior::RejectNewest
                                : QueueOverflowBehavior::DropOldest;
    cfg.encoded_queue_capacity = config->encoded_queue_capacity > 0 ? config->encoded_queue_capacity : 8u;
    cfg.decoded_queue_capacity = config->decoded_queue_capacity > 0 ? config->decoded_queue_capacity : 3u;

    if (!handle->session.ConfigureVideo(cfg)) {
        handle->SetError("ViewerSession::ConfigureVideo rejected parameters");
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    handle->video_cfg = cfg;
    handle->video_configured = true;
    handle->ClearError();
    return TRV_STATUS_OK;
    TRV_TRY_END_HANDLE(handle)
}

TRV_API int32_t TRV_CALL trv_viewer_configure_audio(
    TRV_ViewerHandle* handle,
    const TRV_AudioConfig* config) {
    TRV_TRY_BEGIN
    if (!handle || !config || config->struct_size < sizeof(TRV_AudioConfig)) {
        if (handle) handle->SetError("Invalid TRV_AudioConfig pointer or struct_size");
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    std::lock_guard<std::mutex> lock(handle->lifecycle_mutex);
    if (handle->started.load(std::memory_order_acquire)) {
        handle->SetError("Cannot configure audio while viewer is running");
        return TRV_STATUS_INVALID_STATE;
    }

    AudioSampleFormat fmt = AudioSampleFormat::PcmS24Le;
    if (!ValidateAudioFormat(config->sample_format, fmt)) {
        handle->SetError("Unsupported audio sample_format (expected S16LE, S24LE, or S24_IN_32LE)");
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    if (config->channels != 2u || (config->sample_rate != 44100u && config->sample_rate != 48000u)) {
        handle->SetError("Unsupported audio format: requires stereo (2ch) at 44100 or 48000 Hz");
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    if (config->overflow_policy != TRV_OVERFLOW_DROP_OLDEST &&
        config->overflow_policy != TRV_OVERFLOW_REJECT_NEWEST) {
        handle->SetError("Invalid audio overflow_policy value");
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    if (config->backend_mode != TRV_AUDIO_BACKEND_WASAPI_SHARED_EVENT &&
        config->backend_mode != TRV_AUDIO_BACKEND_NULL_PACED_CI_ONLY) {
        handle->SetError("Invalid audio backend_mode value");
        return TRV_STATUS_INVALID_ARGUMENT;
    }

    AudioStreamConfig cfg;
    cfg.sample_rate = config->sample_rate;
    cfg.channels = config->channels;
    cfg.format = fmt;
    cfg.ring_buffer_capacity_ms = config->ring_buffer_capacity_ms > 0 ? config->ring_buffer_capacity_ms : 120u;
    cfg.prebuffer_ms = config->prebuffer_ms;
    cfg.packet_queue_capacity = config->packet_queue_capacity > 0 ? config->packet_queue_capacity : 32u;
    cfg.overflow_behavior = (config->overflow_policy == TRV_OVERFLOW_REJECT_NEWEST)
                                ? QueueOverflowBehavior::RejectNewest
                                : QueueOverflowBehavior::DropOldest;
    cfg.backend = (config->backend_mode == TRV_AUDIO_BACKEND_NULL_PACED_CI_ONLY)
                      ? AudioBackendMode::NullPacedCiOnly
                      : AudioBackendMode::WasapiSharedEvent;

    if (!handle->session.ConfigureAudio(cfg)) {
        handle->SetError("ViewerSession::ConfigureAudio rejected parameters");
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    handle->audio_cfg = cfg;
    handle->audio_configured = true;
    handle->ClearError();
    return TRV_STATUS_OK;
    TRV_TRY_END_HANDLE(handle)
}

TRV_API int32_t TRV_CALL trv_viewer_start(
    TRV_ViewerHandle* handle,
    const TRV_StartOptions* options) {
    TRV_TRY_BEGIN
    if (!handle || !options || options->struct_size < sizeof(TRV_StartOptions)) {
        if (handle) handle->SetError("Invalid TRV_StartOptions pointer or struct_size");
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    std::lock_guard<std::mutex> lock(handle->lifecycle_mutex);
    if (handle->started.load(std::memory_order_acquire)) {
        handle->SetError("Viewer is already started; call trv_viewer_stop before restarting");
        return TRV_STATUS_INVALID_STATE;
    }
    if (!handle->video_configured || !handle->audio_configured) {
        handle->SetError("Both video and audio must be configured before trv_viewer_start");
        return TRV_STATUS_NOT_INITIALIZED;
    }

    const uint32_t vp_w = options->viewport_width > 0 ? options->viewport_width : handle->video_cfg.width;
    const uint32_t vp_h = options->viewport_height > 0 ? options->viewport_height : handle->video_cfg.height;
    const bool headless = (options->headless != 0u);

    HWND target_hwnd = nullptr;
    handle->owns_window = false;
    handle->is_headless = headless;

    if (!headless) {
        if (options->external_hwnd != nullptr) {
            target_hwnd = static_cast<HWND>(options->external_hwnd);
        } else {
            std::wstring title = Utf8ToWide(options->window_title_utf8);
            if (title.empty()) {
                title = L"TailRemote Native Windows Viewer";
            }
            if (!handle->window.Create(title, vp_w, vp_h, options->show_window != 0u)) {
                handle->SetError(handle->window.LastErrorMessage());
                return TRV_STATUS_WINDOW_FAILED;
            }
            handle->window.SetResizeCallback([handle](uint32_t w, uint32_t h) {
                handle->session.OnViewportResized(w, h);
            });
            target_hwnd = handle->window.Handle();
            handle->owns_window = true;
        }
    }

    ViewerSessionOptions sopts;
    sopts.hwnd = target_hwnd;
    sopts.viewport_width = vp_w;
    sopts.viewport_height = vp_h;
    sopts.force_warp = (options->force_warp != 0u);
    sopts.allow_missing_mf_decoder = (options->allow_missing_mf_decoder != 0u);

    if (!handle->session.Start(sopts)) {
        const ViewerMetricsSnapshot snap = handle->session.GetMetricsSnapshot();
        std::string reason = "ViewerSession::Start failed";
        if (!snap.audio_init_note.empty()) {
            reason += " | audio: " + snap.audio_init_note;
        }
        if (!snap.decode_fallback_reason.empty()) {
            reason += " | decode: " + snap.decode_fallback_reason;
        }
        if (handle->owns_window) {
            handle->window.Destroy();
            handle->owns_window = false;
        }
        handle->SetError(reason);
        return TRV_STATUS_BACKEND_UNAVAILABLE;
    }

    handle->owner_thread_id = GetCurrentThreadId();
    handle->started.store(true, std::memory_order_release);
    handle->ClearError();
    return TRV_STATUS_OK;
    TRV_TRY_END_HANDLE(handle)
}

TRV_API int32_t TRV_CALL trv_viewer_stop(TRV_ViewerHandle* handle) {
    TRV_TRY_BEGIN
    if (!handle) {
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    std::lock_guard<std::mutex> lock(handle->lifecycle_mutex);
    if (!handle->started.load(std::memory_order_acquire)) {
        return TRV_STATUS_OK;  // Idempotent stop
    }
    if (handle->owns_window && handle->owner_thread_id != 0 &&
        GetCurrentThreadId() != handle->owner_thread_id) {
        handle->SetError("trv_viewer_stop must be called on the UI thread that created the window");
        return TRV_STATUS_WRONG_THREAD;
    }

    handle->started.store(false, std::memory_order_release);
    handle->session.Stop();
    if (handle->owns_window) {
        handle->window.Destroy();
        handle->owns_window = false;
    }
    handle->owner_thread_id = 0;
    handle->ClearError();
    return TRV_STATUS_OK;
    TRV_TRY_END_HANDLE(handle)
}

TRV_API int32_t TRV_CALL trv_viewer_pump(
    TRV_ViewerHandle* handle,
    uint32_t* out_flags) {
    TRV_TRY_BEGIN
    if (!handle) {
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    if (out_flags) {
        *out_flags = 0u;
    }
    if (!handle->started.load(std::memory_order_acquire)) {
        handle->SetError("trv_viewer_pump called while viewer is not started");
        return TRV_STATUS_INVALID_STATE;
    }
    if (handle->owner_thread_id != 0 && GetCurrentThreadId() != handle->owner_thread_id) {
        handle->SetError("trv_viewer_pump must be called from the owner UI thread");
        return TRV_STATUS_WRONG_THREAD;
    }

    uint32_t flags = 0u;
    if (handle->owns_window) {
        if (!handle->window.PumpMessages()) {
            flags |= TRV_PUMP_FLAG_WINDOW_CLOSED;
        }
    }
    if (handle->session.PumpVideoRender()) {
        flags |= TRV_PUMP_FLAG_FRAME_RENDERED;
    }
    if (handle->session.IsDrained()) {
        flags |= TRV_PUMP_FLAG_DRAINED;
    }
    if (out_flags) {
        *out_flags = flags;
    }
    return TRV_STATUS_OK;
    TRV_TRY_END_HANDLE(handle)
}

TRV_API int32_t TRV_CALL trv_viewer_resize(
    TRV_ViewerHandle* handle,
    uint32_t width,
    uint32_t height) {
    TRV_TRY_BEGIN
    if (!handle || width < 16u || height < 16u) {
        if (handle) handle->SetError("Invalid resize dimensions (must be >= 16x16)");
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    std::lock_guard<std::mutex> lock(handle->lifecycle_mutex);
    if (!handle->started.load(std::memory_order_acquire)) {
        handle->SetError("trv_viewer_resize called while viewer is not started");
        return TRV_STATUS_INVALID_STATE;
    }
    if (handle->owner_thread_id != 0 && GetCurrentThreadId() != handle->owner_thread_id) {
        handle->SetError("trv_viewer_resize must be called from the owner UI thread");
        return TRV_STATUS_WRONG_THREAD;
    }
    handle->session.OnViewportResized(width, height);
    return TRV_STATUS_OK;
    TRV_TRY_END_HANDLE(handle)
}

TRV_API int32_t TRV_CALL trv_viewer_set_window_title(
    TRV_ViewerHandle* handle,
    const char* title_utf8) {
    TRV_TRY_BEGIN
    if (!handle || !title_utf8) {
        if (handle) handle->SetError("Invalid handle or NULL title_utf8");
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    std::lock_guard<std::mutex> lock(handle->lifecycle_mutex);
    if (!handle->started.load(std::memory_order_acquire)) {
        handle->SetError("trv_viewer_set_window_title called while viewer is not started");
        return TRV_STATUS_INVALID_STATE;
    }
    if (handle->owns_window && handle->owner_thread_id != 0 &&
        GetCurrentThreadId() != handle->owner_thread_id) {
        handle->SetError("trv_viewer_set_window_title must be called from the owner UI thread");
        return TRV_STATUS_WRONG_THREAD;
    }
    if (handle->owns_window) {
        handle->window.SetTitle(Utf8ToWide(title_utf8));
    }
    return TRV_STATUS_OK;
    TRV_TRY_END_HANDLE(handle)
}

TRV_API int32_t TRV_CALL trv_viewer_submit_video_au(
    TRV_ViewerHandle* handle,
    const TRV_VideoAccessUnit* unit) {
    TRV_TRY_BEGIN
    if (!handle || !unit || unit->struct_size < sizeof(TRV_VideoAccessUnit)) {
        if (handle) handle->SetError("Invalid TRV_VideoAccessUnit pointer or struct_size");
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    if (!unit->data || unit->data_size == 0u) {
        handle->SetError("Empty or NULL video access unit payload");
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    if (!handle->started.load(std::memory_order_acquire)) {
        handle->SetError("Cannot submit video while viewer is not started");
        return TRV_STATUS_INVALID_STATE;
    }

    VideoAccessUnit au;
    au.annexb_data.assign(unit->data, unit->data + unit->data_size);
    au.pts_us = unit->pts_us;
    au.dts_us = unit->dts_us;
    au.capture_wall_us = unit->capture_wall_us;
    au.sequence = unit->sequence;
    au.is_keyframe = (unit->flags & TRV_VIDEO_FLAG_KEYFRAME) != 0u;
    au.is_discontinuity = (unit->flags & TRV_VIDEO_FLAG_DISCONTINUITY) != 0u;

    return MapSubmitStatus(handle->session.SubmitVideoAccessUnit(std::move(au)));
    TRV_TRY_END_HANDLE(handle)
}

TRV_API int32_t TRV_CALL trv_viewer_submit_audio_pcm(
    TRV_ViewerHandle* handle,
    const TRV_AudioPacket* packet) {
    TRV_TRY_BEGIN
    if (!handle || !packet || packet->struct_size < sizeof(TRV_AudioPacket)) {
        if (handle) handle->SetError("Invalid TRV_AudioPacket pointer or struct_size");
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    if (!packet->data || packet->data_size == 0u || packet->frame_count == 0u) {
        handle->SetError("Empty or NULL audio packet payload");
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    if (!handle->started.load(std::memory_order_acquire)) {
        handle->SetError("Cannot submit audio while viewer is not started");
        return TRV_STATUS_INVALID_STATE;
    }

    AudioPacket pkt;
    pkt.pcm_bytes.assign(packet->data, packet->data + packet->data_size);
    pkt.frame_count = packet->frame_count;
    pkt.pts_us = packet->pts_us;
    pkt.sequence = packet->sequence;
    pkt.is_discontinuity = (packet->flags & TRV_AUDIO_FLAG_DISCONTINUITY) != 0u;

    return MapSubmitStatus(handle->session.SubmitAudioPacket(std::move(pkt)));
    TRV_TRY_END_HANDLE(handle)
}

TRV_API int32_t TRV_CALL trv_viewer_notify_video_eos(
    TRV_ViewerHandle* handle,
    uint64_t total_source_frames) {
    TRV_TRY_BEGIN
    if (!handle) {
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    if (!handle->started.load(std::memory_order_acquire)) {
        handle->SetError("Cannot notify video EOS while viewer is not started");
        return TRV_STATUS_INVALID_STATE;
    }
    handle->session.NotifyVideoEndOfStream(total_source_frames);
    return TRV_STATUS_OK;
    TRV_TRY_END_HANDLE(handle)
}

TRV_API int32_t TRV_CALL trv_viewer_notify_audio_eos(
    TRV_ViewerHandle* handle) {
    TRV_TRY_BEGIN
    if (!handle) {
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    if (!handle->started.load(std::memory_order_acquire)) {
        handle->SetError("Cannot notify audio EOS while viewer is not started");
        return TRV_STATUS_INVALID_STATE;
    }
    handle->session.NotifyAudioEndOfStream();
    return TRV_STATUS_OK;
    TRV_TRY_END_HANDLE(handle)
}

TRV_API int32_t TRV_CALL trv_viewer_is_drained(
    const TRV_ViewerHandle* handle,
    uint32_t* out_is_drained) {
    TRV_TRY_BEGIN
    if (!handle || !out_is_drained) {
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    *out_is_drained = handle->session.IsDrained() ? 1u : 0u;
    return TRV_STATUS_OK;
    TRV_TRY_END_NO_HANDLE
}

TRV_API int32_t TRV_CALL trv_viewer_get_metrics(
    const TRV_ViewerHandle* handle,
    TRV_Metrics* out_metrics) {
    TRV_TRY_BEGIN
    if (!handle || !out_metrics || out_metrics->struct_size < sizeof(TRV_Metrics)) {
        return TRV_STATUS_INVALID_ARGUMENT;
    }

    const uint32_t caller_size = out_metrics->struct_size;
    std::memset(out_metrics, 0, sizeof(TRV_Metrics));
    out_metrics->struct_size = caller_size;
    out_metrics->abi_version = TRV_ABI_VERSION;

    const ViewerMetricsSnapshot s = handle->session.GetMetricsSnapshot();
    out_metrics->is_warp_adapter = s.is_warp_adapter ? 1u : 0u;
    out_metrics->is_headless_render = s.is_headless_render ? 1u : 0u;
    out_metrics->physical_hw_verified = s.physical_hw_verified ? 1u : 0u;
    out_metrics->active_decode_path = static_cast<uint32_t>(s.active_decode_path);
    out_metrics->decode_fallback_occurred = s.decode_fallback_occurred ? 1u : 0u;
    out_metrics->active_audio_backend = static_cast<uint32_t>(s.active_audio_backend);
    out_metrics->wasapi_initialized = s.wasapi_initialized ? 1u : 0u;

    out_metrics->video_source_frames_generated = s.video_source_frames_generated;
    out_metrics->video_packets_submitted = s.video_packets_submitted;
    out_metrics->video_packets_dropped_queue = s.video_packets_dropped_queue;
    out_metrics->video_decode_errors = s.video_decode_errors;
    out_metrics->video_frames_decoded = s.video_frames_decoded;
    out_metrics->video_frames_dropped_render_queue = s.video_frames_dropped_render_queue;
    out_metrics->video_frames_rendered = s.video_frames_rendered;

    out_metrics->video_encoded_queue_depth = static_cast<uint32_t>(s.video_encoded_queue_depth);
    out_metrics->video_encoded_queue_peak = static_cast<uint32_t>(s.video_encoded_queue_peak);
    out_metrics->video_encoded_queue_capacity = static_cast<uint32_t>(s.video_encoded_queue_capacity);
    out_metrics->video_decoded_queue_depth = static_cast<uint32_t>(s.video_decoded_queue_depth);
    out_metrics->video_decoded_queue_peak = static_cast<uint32_t>(s.video_decoded_queue_peak);
    out_metrics->video_decoded_queue_capacity = static_cast<uint32_t>(s.video_decoded_queue_capacity);

    out_metrics->achieved_video_fps = s.achieved_video_fps;

    out_metrics->audio_packets_submitted = s.audio_packets_submitted;
    out_metrics->audio_packets_dropped_queue = s.audio_packets_dropped_queue;
    out_metrics->audio_frames_written = s.audio_frames_written;
    out_metrics->audio_frames_dropped_ring_overflow = s.audio_frames_dropped_ring_overflow;
    out_metrics->audio_frames_rendered = s.audio_frames_rendered;
    out_metrics->audio_underrun_events = s.audio_underrun_events;
    out_metrics->audio_underrun_frames = s.audio_underrun_frames;
    out_metrics->audio_underrun_startup_events = s.audio_underrun_startup_events;
    out_metrics->audio_underrun_startup_frames = s.audio_underrun_startup_frames;
    out_metrics->audio_underrun_steady_state_events = s.audio_underrun_steady_state_events;
    out_metrics->audio_underrun_steady_state_frames = s.audio_underrun_steady_state_frames;
    out_metrics->audio_underrun_drain_events = s.audio_underrun_drain_events;
    out_metrics->audio_underrun_drain_frames = s.audio_underrun_drain_frames;

    out_metrics->audio_ring_buffered_frames = static_cast<uint32_t>(s.audio_ring_buffered_frames);
    out_metrics->audio_ring_peak_frames = static_cast<uint32_t>(s.audio_ring_peak_frames);
    out_metrics->audio_ring_capacity_frames = static_cast<uint32_t>(s.audio_ring_capacity_frames);

    out_metrics->decode_time_us = ConvertLatency(s.decode_time_us);
    out_metrics->render_time_us = ConvertLatency(s.render_time_us);
    out_metrics->audio_callback_interval_us = ConvertLatency(s.audio_callback_interval_us);

    out_metrics->video_last_pts_us = s.video_last_pts_us;
    out_metrics->audio_last_pts_us = s.audio_last_pts_us;
    out_metrics->av_clock_delta_us = ConvertDelta(s.av_clock_delta_us);

    out_metrics->elapsed_seconds = s.elapsed_seconds;

    CopyStringFixed(out_metrics->gpu_adapter, sizeof(out_metrics->gpu_adapter), s.gpu_adapter);
    CopyStringFixed(out_metrics->decoder_name, sizeof(out_metrics->decoder_name), s.decoder_name);
    CopyStringFixed(
        out_metrics->decode_fallback_reason, sizeof(out_metrics->decode_fallback_reason), s.decode_fallback_reason);
    CopyStringFixed(out_metrics->audio_device_name, sizeof(out_metrics->audio_device_name), s.audio_device_name);
    CopyStringFixed(
        out_metrics->audio_requested_format, sizeof(out_metrics->audio_requested_format), s.audio_requested_format);
    CopyStringFixed(out_metrics->audio_mix_format, sizeof(out_metrics->audio_mix_format), s.audio_mix_format);
    CopyStringFixed(out_metrics->audio_init_note, sizeof(out_metrics->audio_init_note), s.audio_init_note);

    return TRV_STATUS_OK;
    TRV_TRY_END_NO_HANDLE
}

TRV_API int32_t TRV_CALL trv_viewer_get_last_error(
    const TRV_ViewerHandle* handle,
    char* out_buf,
    size_t buf_size) {
    TRV_TRY_BEGIN
    if (!handle || !out_buf || buf_size == 0u) {
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    std::lock_guard<std::mutex> lock(handle->error_mutex);
    CopyStringFixed(out_buf, buf_size, handle->last_error);
    return TRV_STATUS_OK;
    TRV_TRY_END_NO_HANDLE
}

TRV_API int32_t TRV_CALL trv_synth_generate_h264_ipcm_au(
    uint32_t width,
    uint32_t height,
    uint32_t frame_index,
    uint8_t* out_buf,
    size_t out_capacity,
    size_t* out_size) {
    TRV_TRY_BEGIN
    if (!out_size || width < 16u || height < 16u || (width % 16u) != 0u || (height % 16u) != 0u) {
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    std::vector<uint8_t> nv12;
    GenerateSyntheticNv12Frame(width, height, frame_index, nv12);

    std::vector<uint8_t> annexb;
    if (!EncodeSyntheticH264IpcmAccessUnit(nv12.data(), width, height, frame_index, annexb)) {
        return TRV_STATUS_INTERNAL_ERROR;
    }

    *out_size = annexb.size();
    if (!out_buf) {
        return TRV_STATUS_OK;
    }
    if (out_capacity < annexb.size()) {
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    std::memcpy(out_buf, annexb.data(), annexb.size());
    return TRV_STATUS_OK;
    TRV_TRY_END_NO_HANDLE
}

TRV_API int32_t TRV_CALL trv_synth_generate_audio_pcm(
    uint32_t sample_rate,
    uint32_t sample_format,
    uint64_t start_frame_index,
    uint32_t frame_count,
    uint64_t total_stream_frames,
    uint8_t* out_buf,
    size_t out_capacity,
    size_t* out_size) {
    TRV_TRY_BEGIN
    AudioSampleFormat fmt = AudioSampleFormat::PcmS24Le;
    if (!out_size || frame_count == 0u ||
        (sample_rate != 44100u && sample_rate != 48000u) ||
        !ValidateAudioFormat(sample_format, fmt)) {
        return TRV_STATUS_INVALID_ARGUMENT;
    }

    const AudioPacket pkt = GenerateSyntheticAudioPacket(
        sample_rate, fmt, start_frame_index, frame_count, 0, total_stream_frames);
    *out_size = pkt.pcm_bytes.size();
    if (!out_buf) {
        return TRV_STATUS_OK;
    }
    if (out_capacity < pkt.pcm_bytes.size()) {
        return TRV_STATUS_INVALID_ARGUMENT;
    }
    std::memcpy(out_buf, pkt.pcm_bytes.data(), pkt.pcm_bytes.size());
    return TRV_STATUS_OK;
    TRV_TRY_END_NO_HANDLE
}

}  // extern "C"
