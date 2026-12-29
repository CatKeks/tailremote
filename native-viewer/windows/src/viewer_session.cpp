// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

#include "viewer_session.h"

#include <mfapi.h>
#include <objbase.h>

#include <algorithm>
#include <vector>

namespace tailremote::viewer {

ViewerSession::~ViewerSession() {
    Stop();
}

void ViewerSession::SetCallbacks(ViewerControlCallbacks callbacks) {
    callbacks_ = std::move(callbacks);
}

bool ViewerSession::ConfigureVideo(const VideoStreamConfig& config) {
    if (running_.load(std::memory_order_acquire)) {
        return false;
    }
    if (config.codec != VideoCodec::H264AnnexB || config.width < 16 || config.height < 16 ||
        config.fps_num == 0 || config.fps_den == 0) {
        return false;
    }
    video_config_ = config;
    video_configured_ = true;
    return true;
}

bool ViewerSession::ConfigureAudio(const AudioStreamConfig& config) {
    if (running_.load(std::memory_order_acquire)) {
        return false;
    }
    if (!IsSupportedAudioConfig(config)) {
        return false;
    }
    audio_config_ = config;
    audio_configured_ = true;
    return true;
}

bool ViewerSession::Start(const ViewerSessionOptions& options) {
    Stop();

    if (!video_configured_ || !audio_configured_) {
        return false;
    }
    options_ = options;

    if (SUCCEEDED(MFStartup(MF_VERSION))) {
        mf_started_.store(true, std::memory_order_release);
    }

    if (!renderer_.Initialize(
            options.hwnd,
            options.viewport_width > 0 ? options.viewport_width : video_config_.width,
            options.viewport_height > 0 ? options.viewport_height : video_config_.height,
            options.force_warp)) {
        Stop();
        return false;
    }

    const bool dec_ok = decoder_.Initialize(video_config_, renderer_.Device(), renderer_.Context());
    decoder_ready_.store(dec_ok, std::memory_order_release);
    if (!dec_ok && !options.allow_missing_mf_decoder) {
        Stop();
        return false;
    }

    clocks_.Reset();
    metrics_.Reset();
    const QueueOverflowPolicy video_policy =
        (video_config_.overflow_behavior == QueueOverflowBehavior::RejectNewest)
            ? QueueOverflowPolicy::DropNewest
            : QueueOverflowPolicy::DropOldest;
    const QueueOverflowPolicy audio_policy =
        (audio_config_.overflow_behavior == QueueOverflowBehavior::RejectNewest)
            ? QueueOverflowPolicy::DropNewest
            : QueueOverflowPolicy::DropOldest;
    encoded_video_queue_.Reset(video_config_.encoded_queue_capacity, video_policy);
    decoded_video_queue_.Reset(video_config_.decoded_queue_capacity, QueueOverflowPolicy::DropOldest);
    audio_packet_queue_.Reset(audio_config_.packet_queue_capacity, audio_policy);

    video_source_frames_generated_.store(0, std::memory_order_relaxed);
    video_packets_submitted_.store(0, std::memory_order_relaxed);
    video_decode_errors_.store(0, std::memory_order_relaxed);
    video_frames_decoded_.store(0, std::memory_order_relaxed);
    video_frames_rendered_.store(0, std::memory_order_relaxed);
    audio_packets_submitted_.store(0, std::memory_order_relaxed);
    video_eos_signaled_.store(false, std::memory_order_release);
    video_decoder_drained_.store(false, std::memory_order_release);
    audio_eos_signaled_.store(false, std::memory_order_release);
    audio_ring_eos_signaled_.store(false, std::memory_order_release);

    if (!audio_output_.Initialize(audio_config_, &clocks_.Audio(), &metrics_)) {
        Stop();
        return false;
    }
    if (!audio_output_.Start()) {
        Stop();
        return false;
    }

    start_wall_us_ = NowMonotonicUs();
    stop_wall_us_ = 0;
    running_.store(true, std::memory_order_release);

    video_decode_thread_ = std::thread(&ViewerSession::VideoDecodeThreadMain, this);
    audio_ingest_thread_ = std::thread(&ViewerSession::AudioIngestThreadMain, this);
    return true;
}

void ViewerSession::Stop() {
    if (running_.exchange(false, std::memory_order_acq_rel)) {
        stop_wall_us_ = NowMonotonicUs();
    }
    encoded_video_queue_.Shutdown();
    decoded_video_queue_.Shutdown();
    audio_packet_queue_.Shutdown();

    if (video_decode_thread_.joinable()) {
        video_decode_thread_.join();
    }
    if (audio_ingest_thread_.joinable()) {
        audio_ingest_thread_.join();
    }

    audio_output_.Stop();
    decoder_.Shutdown();
    renderer_.Shutdown();

    if (mf_started_.exchange(false, std::memory_order_acq_rel)) {
        MFShutdown();
    }
}

void ViewerSession::OnViewportResized(uint32_t width, uint32_t height) {
    renderer_.Resize(width, height);
}

SubmitStatus ViewerSession::SubmitVideoAccessUnit(VideoAccessUnit unit) {
    if (!running_.load(std::memory_order_acquire)) {
        return SubmitStatus::NotRunning;
    }
    if (unit.annexb_data.empty()) {
        return SubmitStatus::InvalidConfigOrPayload;
    }
    video_packets_submitted_.fetch_add(1, std::memory_order_relaxed);
    bool evicted = false;
    if (!encoded_video_queue_.Push(std::move(unit), &evicted)) {
        if (callbacks_.on_request_keyframe) {
            callbacks_.on_request_keyframe("encoded video bounded queue full (packet rejected)");
        }
        return SubmitStatus::DroppedQueueFull;
    }
    if (evicted) {
        if (callbacks_.on_request_keyframe) {
            callbacks_.on_request_keyframe("encoded video bounded queue overflow (oldest evicted)");
        }
        return SubmitStatus::OkEvictedOldest;
    }
    return SubmitStatus::Ok;
}

SubmitStatus ViewerSession::SubmitAudioPacket(AudioPacket packet) {
    if (!running_.load(std::memory_order_acquire)) {
        return SubmitStatus::NotRunning;
    }
    const size_t min_bytes = static_cast<size_t>(packet.frame_count) *
                             audio_config_.channels * BytesPerSample(audio_config_.format);
    if (packet.frame_count == 0 || packet.pcm_bytes.size() < min_bytes) {
        return SubmitStatus::InvalidConfigOrPayload;
    }
    audio_packets_submitted_.fetch_add(1, std::memory_order_relaxed);
    bool evicted = false;
    if (!audio_packet_queue_.Push(std::move(packet), &evicted)) {
        return SubmitStatus::DroppedQueueFull;
    }
    return evicted ? SubmitStatus::OkEvictedOldest : SubmitStatus::Ok;
}

void ViewerSession::NotifyVideoEndOfStream(uint64_t total_source_frames) {
    if (total_source_frames > 0) {
        video_source_frames_generated_.store(total_source_frames, std::memory_order_relaxed);
    }
    video_eos_signaled_.store(true, std::memory_order_release);
}

void ViewerSession::NotifyAudioEndOfStream() {
    audio_eos_signaled_.store(true, std::memory_order_release);
}

bool ViewerSession::IsDrained() const {
    const bool v_eos = video_eos_signaled_.load(std::memory_order_acquire);
    const bool a_eos = audio_eos_signaled_.load(std::memory_order_acquire);
    if (!v_eos || !a_eos) {
        return false;
    }
    const bool v_done =
        (!decoder_ready_.load(std::memory_order_acquire) ||
         video_decoder_drained_.load(std::memory_order_acquire)) &&
        encoded_video_queue_.Stats().current_depth == 0 &&
        decoded_video_queue_.Stats().current_depth == 0;
    const bool a_done =
        audio_ring_eos_signaled_.load(std::memory_order_acquire) &&
        audio_packet_queue_.Stats().current_depth == 0 &&
        audio_output_.BufferedFrames() == 0;
    return v_done && a_done;
}

void ViewerSession::VideoDecodeThreadMain() {
    const HRESULT com_hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    std::vector<DecodedVideoFrame> decoded_batch;

    while (running_.load(std::memory_order_acquire)) {
        auto unit_opt = encoded_video_queue_.PopWait(10);
        if (!unit_opt.has_value()) {
            if (video_eos_signaled_.load(std::memory_order_acquire) &&
                !video_decoder_drained_.load(std::memory_order_acquire) &&
                encoded_video_queue_.Stats().current_depth == 0) {
                if (decoder_ready_.load(std::memory_order_acquire)) {
                    decoded_batch.clear();
                    decoder_.Drain(decoded_batch);
                    for (auto& frame : decoded_batch) {
                        metrics_.RecordDecodeDurationUs(frame.decode_duration_us);
                        video_frames_decoded_.fetch_add(1, std::memory_order_relaxed);
                        decoded_video_queue_.Push(std::move(frame));
                    }
                }
                video_decoder_drained_.store(true, std::memory_order_release);
            }
            continue;
        }
        if (!decoder_ready_.load(std::memory_order_acquire)) {
            continue;
        }

        decoded_batch.clear();
        if (!decoder_.DecodeAccessUnit(*unit_opt, decoded_batch)) {
            video_decode_errors_.fetch_add(1, std::memory_order_relaxed);
            if (callbacks_.on_request_keyframe) {
                callbacks_.on_request_keyframe("H.264 decode error");
            }
            continue;
        }

        for (auto& frame : decoded_batch) {
            metrics_.RecordDecodeDurationUs(frame.decode_duration_us);
            video_frames_decoded_.fetch_add(1, std::memory_order_relaxed);
            decoded_video_queue_.Push(std::move(frame));
        }
    }

    if (decoder_ready_.load(std::memory_order_acquire) &&
        !video_decoder_drained_.load(std::memory_order_acquire)) {
        decoded_batch.clear();
        decoder_.Drain(decoded_batch);
        for (auto& frame : decoded_batch) {
            metrics_.RecordDecodeDurationUs(frame.decode_duration_us);
            video_frames_decoded_.fetch_add(1, std::memory_order_relaxed);
        }
        video_decoder_drained_.store(true, std::memory_order_release);
    }

    if (SUCCEEDED(com_hr)) {
        CoUninitialize();
    }
}

void ViewerSession::AudioIngestThreadMain() {
    while (running_.load(std::memory_order_acquire)) {
        auto pkt_opt = audio_packet_queue_.PopWait(10);
        if (!pkt_opt.has_value()) {
            if (audio_eos_signaled_.load(std::memory_order_acquire) &&
                !audio_ring_eos_signaled_.load(std::memory_order_acquire) &&
                audio_packet_queue_.Stats().current_depth == 0) {
                audio_output_.SignalEndOfStream();
                audio_ring_eos_signaled_.store(true, std::memory_order_release);
            }
            continue;
        }
        audio_output_.SubmitPacket(*pkt_opt);
    }
}

bool ViewerSession::PumpVideoRender() {
    if (!running_.load(std::memory_order_acquire)) {
        return false;
    }

    auto frame_opt = decoded_video_queue_.TryPop();
    if (!frame_opt.has_value()) {
        return false;
    }

    const int64_t now_us = NowMonotonicUs();
    // Video runs strictly on its own independent clock and never stalls waiting for audio.
    clocks_.Video().AnchorIfNeeded(frame_opt->pts_us, now_us);

    double render_us = 0.0;
    if (!renderer_.RenderFrame(*frame_opt, render_us)) {
        return false;
    }

    const int64_t presented_us = NowMonotonicUs();
    clocks_.Video().MarkPresented(frame_opt->pts_us, presented_us);
    metrics_.RecordRenderDurationUs(render_us);
    video_frames_rendered_.fetch_add(1, std::memory_order_relaxed);

    int64_t av_delta_us = 0;
    if (clocks_.TryComputeAvDeltaUs(presented_us, av_delta_us)) {
        metrics_.RecordAvClockDeltaUs(static_cast<double>(av_delta_us));
    }

    return true;
}

ViewerMetricsSnapshot ViewerSession::GetMetricsSnapshot() const {
    ViewerMetricsSnapshot s;

    const RendererInfo rinfo = renderer_.Info();
    s.gpu_adapter = rinfo.gpu_adapter;
    s.is_warp_adapter = rinfo.is_warp_adapter;
    s.is_headless_render = rinfo.is_headless;

    const DecoderStatusInfo dinfo = decoder_.Status();
    s.requested_decode_preference = video_config_.decode_preference;
    s.active_decode_path = dinfo.active_path;
    s.decode_fallback_occurred = dinfo.fallback_occurred;
    s.decode_fallback_reason = dinfo.fallback_reason;
    s.decoder_name = dinfo.decoder_name;

    const AudioOutputStatus ainfo = audio_output_.Status();
    s.active_audio_backend = ainfo.active_backend;
    s.wasapi_initialized = ainfo.wasapi_initialized;
    s.audio_device_name = ainfo.device_name;
    s.audio_requested_format = ainfo.requested_format;
    s.audio_mix_format = ainfo.mix_format;
    s.audio_init_note = ainfo.note;

    const BoundedQueueStats enc_q = encoded_video_queue_.Stats();
    const BoundedQueueStats dec_q = decoded_video_queue_.Stats();
    const BoundedQueueStats aud_q = audio_packet_queue_.Stats();
    const AudioRingStats ring_st = audio_output_.RingStats();

    s.video_source_frames_generated = video_source_frames_generated_.load(std::memory_order_relaxed);
    s.video_packets_submitted = video_packets_submitted_.load(std::memory_order_relaxed);
    s.video_packets_dropped_queue = enc_q.dropped_count;
    s.video_decode_errors = video_decode_errors_.load(std::memory_order_relaxed);
    s.video_frames_decoded = video_frames_decoded_.load(std::memory_order_relaxed);
    s.video_frames_dropped_render_queue = dec_q.dropped_count;
    s.video_frames_rendered = video_frames_rendered_.load(std::memory_order_relaxed);
    s.video_encoded_queue_depth = enc_q.current_depth;
    s.video_encoded_queue_peak = enc_q.peak_depth;
    s.video_encoded_queue_capacity = enc_q.capacity;
    s.video_decoded_queue_depth = dec_q.current_depth;
    s.video_decoded_queue_peak = dec_q.peak_depth;
    s.video_decoded_queue_capacity = dec_q.capacity;

    s.audio_packets_submitted = audio_packets_submitted_.load(std::memory_order_relaxed);
    s.audio_packets_dropped_queue = aud_q.dropped_count;
    s.audio_frames_written = ring_st.written_frames;
    s.audio_frames_dropped_ring_overflow = ring_st.dropped_overflow_frames;
    s.audio_frames_rendered = audio_output_.RenderedFrames();
    s.audio_underrun_events = ring_st.underrun_events;
    s.audio_underrun_frames = ring_st.underrun_frames;
    s.audio_underrun_startup_events = ring_st.startup_underrun_events;
    s.audio_underrun_startup_frames = ring_st.startup_underrun_frames;
    s.audio_underrun_steady_state_events = ring_st.steady_state_underrun_events;
    s.audio_underrun_steady_state_frames = ring_st.steady_state_underrun_frames;
    s.audio_underrun_drain_events = ring_st.drain_underrun_events;
    s.audio_underrun_drain_frames = ring_st.drain_underrun_frames;
    s.audio_ring_buffered_frames = ring_st.buffered_frames;
    s.audio_ring_peak_frames = ring_st.peak_frames;
    s.audio_ring_capacity_frames = ring_st.capacity_frames;

    s.decode_time_us = metrics_.DecodeStats();
    s.render_time_us = metrics_.RenderStats();
    s.audio_callback_interval_us = metrics_.AudioCallbackStats();

    s.video_last_pts_us = clocks_.Video().LastPresentedPtsUs();
    s.audio_last_pts_us = clocks_.Audio().LastPresentedPtsUs();
    s.av_clock_delta_us = metrics_.AvDeltaStats();

    const int64_t end_us = (stop_wall_us_ > 0) ? stop_wall_us_ : NowMonotonicUs();
    if (start_wall_us_ > 0 && end_us > start_wall_us_) {
        s.elapsed_seconds = static_cast<double>(end_us - start_wall_us_) / 1000000.0;
        if (s.elapsed_seconds > 0.0) {
            s.achieved_video_fps = static_cast<double>(s.video_frames_rendered) / s.elapsed_seconds;
        }
    }

    // Strict honesty gate: only mark physical hardware verified when running on a real
    // non-WARP GPU, real Win32 swapchain, real WASAPI endpoint, with frames decoded & rendered.
    s.physical_hw_verified =
        !s.is_headless_render &&
        !s.is_warp_adapter &&
        s.wasapi_initialized &&
        (s.active_audio_backend == AudioBackendMode::WasapiSharedEvent) &&
        (s.video_frames_decoded > 0) &&
        (s.video_frames_rendered > 0) &&
        (s.audio_frames_rendered > 0);

    return s;
}

}  // namespace tailremote::viewer
