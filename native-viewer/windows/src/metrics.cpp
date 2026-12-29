// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

#include "metrics.h"

#include <algorithm>
#include <cmath>
#include <iomanip>
#include <sstream>

namespace tailremote::viewer {

void LatencyRecorder::Reset() {
    total_samples_ = 0;
    sum_us_ = 0.0;
    min_us_ = 0.0;
    max_us_ = 0.0;
    ring_.clear();
    write_pos_ = 0;
}

void LatencyRecorder::Record(double value_us) {
    if (value_us < 0.0) {
        value_us = 0.0;
    }
    if (total_samples_ == 0) {
        min_us_ = value_us;
        max_us_ = value_us;
    } else {
        if (value_us < min_us_) min_us_ = value_us;
        if (value_us > max_us_) max_us_ = value_us;
    }
    ++total_samples_;
    sum_us_ += value_us;

    if (ring_.size() < max_window_) {
        ring_.push_back(value_us);
    } else if (max_window_ > 0) {
        ring_[write_pos_] = value_us;
        write_pos_ = (write_pos_ + 1) % max_window_;
    }
}

LatencyStatsUs LatencyRecorder::Compute() const {
    LatencyStatsUs out;
    out.samples = total_samples_;
    if (total_samples_ == 0) {
        return out;
    }
    out.avg_us = sum_us_ / static_cast<double>(total_samples_);
    out.min_us = min_us_;
    out.max_us = max_us_;
    if (!ring_.empty()) {
        std::vector<double> sorted = ring_;
        std::sort(sorted.begin(), sorted.end());
        const size_t n = sorted.size();
        out.p50_us = sorted[(n - 1) * 50 / 100];
        out.p95_us = sorted[(n - 1) * 95 / 100];
    }
    return out;
}

void SignedDeltaRecorder::Reset() {
    count_ = 0;
    sum_us_ = 0.0;
    min_us_ = 0.0;
    max_us_ = 0.0;
}

void SignedDeltaRecorder::Record(double delta_us) {
    if (count_ == 0) {
        min_us_ = delta_us;
        max_us_ = delta_us;
    } else {
        if (delta_us < min_us_) min_us_ = delta_us;
        if (delta_us > max_us_) max_us_ = delta_us;
    }
    ++count_;
    sum_us_ += delta_us;
}

SignedDeltaStatsUs SignedDeltaRecorder::Compute() const {
    SignedDeltaStatsUs out;
    out.samples = count_;
    if (count_ > 0) {
        out.avg_us = sum_us_ / static_cast<double>(count_);
        out.min_us = min_us_;
        out.max_us = max_us_;
    }
    return out;
}

void ViewerMetricsCollector::Reset() {
    std::lock_guard<std::mutex> lock(mutex_);
    decode_.Reset();
    render_.Reset();
    audio_callback_.Reset();
    av_delta_.Reset();
}

void ViewerMetricsCollector::RecordDecodeDurationUs(double duration_us) {
    std::lock_guard<std::mutex> lock(mutex_);
    decode_.Record(duration_us);
}

void ViewerMetricsCollector::RecordRenderDurationUs(double duration_us) {
    std::lock_guard<std::mutex> lock(mutex_);
    render_.Record(duration_us);
}

void ViewerMetricsCollector::RecordAudioCallbackIntervalUs(double interval_us) {
    std::lock_guard<std::mutex> lock(mutex_);
    audio_callback_.Record(interval_us);
}

void ViewerMetricsCollector::RecordAvClockDeltaUs(double delta_us) {
    std::lock_guard<std::mutex> lock(mutex_);
    av_delta_.Record(delta_us);
}

LatencyStatsUs ViewerMetricsCollector::DecodeStats() const {
    std::lock_guard<std::mutex> lock(mutex_);
    return decode_.Compute();
}

LatencyStatsUs ViewerMetricsCollector::RenderStats() const {
    std::lock_guard<std::mutex> lock(mutex_);
    return render_.Compute();
}

LatencyStatsUs ViewerMetricsCollector::AudioCallbackStats() const {
    std::lock_guard<std::mutex> lock(mutex_);
    return audio_callback_.Compute();
}

SignedDeltaStatsUs ViewerMetricsCollector::AvDeltaStats() const {
    std::lock_guard<std::mutex> lock(mutex_);
    return av_delta_.Compute();
}

namespace {

std::string EscapeJson(const std::string& s) {
    std::string out;
    out.reserve(s.size() + 8);
    for (unsigned char c : s) {
        switch (c) {
            case '\"': out += "\\\""; break;
            case '\\': out += "\\\\"; break;
            case '\b': out += "\\b"; break;
            case '\f': out += "\\f"; break;
            case '\n': out += "\\n"; break;
            case '\r': out += "\\r"; break;
            case '\t': out += "\\t"; break;
            default:
                if (c < 0x20) {
                    std::ostringstream hex;
                    hex << "\\u" << std::hex << std::setw(4) << std::setfill('0') << static_cast<int>(c);
                    out += hex.str();
                } else {
                    out.push_back(static_cast<char>(c));
                }
                break;
        }
    }
    return out;
}

void AppendLatencyJson(std::ostringstream& os, const char* name, const LatencyStatsUs& st, bool trailing_comma) {
    os << "  \"" << name << "\": {"
       << "\"samples\": " << st.samples
       << ", \"avg_us\": " << std::fixed << std::setprecision(2) << st.avg_us
       << ", \"min_us\": " << st.min_us
       << ", \"p50_us\": " << st.p50_us
       << ", \"p95_us\": " << st.p95_us
       << ", \"max_us\": " << st.max_us
       << "}" << (trailing_comma ? ",\n" : "\n");
}

}  // namespace

std::string FormatMetricsHuman(const ViewerMetricsSnapshot& s) {
    std::ostringstream os;
    os << std::fixed << std::setprecision(2);
    os << "=== TailRemote Native Windows Viewer Telemetry ===\n";
    os << "Environment:\n";
    os << "  GPU adapter            : " << (s.gpu_adapter.empty() ? "(none)" : s.gpu_adapter)
       << (s.is_warp_adapter ? " [WARP software adapter]" : " [Hardware adapter]") << "\n";
    os << "  Render target          : " << (s.is_headless_render ? "headless_offscreen" : "win32_swapchain") << "\n";
    os << "  Physical HW verified   : " << (s.physical_hw_verified ? "YES" : "NO (CI/headless/WARP/null audio)") << "\n";
    os << "Video Decode & Render:\n";
    os << "  Decoder                : " << (s.decoder_name.empty() ? "(none)" : s.decoder_name) << "\n";
    os << "  Active decode path     : " << ToString(s.active_decode_path)
       << (s.decode_fallback_occurred ? " (fallback occurred)" : "") << "\n";
    if (!s.decode_fallback_reason.empty()) {
        os << "  Decode fallback reason : " << s.decode_fallback_reason << "\n";
    }
    os << "  Source frames generated: " << s.video_source_frames_generated << "\n";
    os << "  Packets submitted/drop : " << s.video_packets_submitted << " / " << s.video_packets_dropped_queue
       << " (queue peak " << s.video_encoded_queue_peak << "/" << s.video_encoded_queue_capacity << ")\n";
    os << "  Frames decoded/rendered: " << s.video_frames_decoded << " / " << s.video_frames_rendered
       << " (decode errs: " << s.video_decode_errors
       << ", render queue drops: " << s.video_frames_dropped_render_queue
       << ", peak " << s.video_decoded_queue_peak << "/" << s.video_decoded_queue_capacity << ")\n";
    os << "  Achieved video FPS     : " << s.achieved_video_fps << " (elapsed " << s.elapsed_seconds << " s)\n";
    os << "  Decode time (ms)       : avg=" << (s.decode_time_us.avg_us / 1000.0)
       << " p50=" << (s.decode_time_us.p50_us / 1000.0)
       << " p95=" << (s.decode_time_us.p95_us / 1000.0)
       << " max=" << (s.decode_time_us.max_us / 1000.0)
       << " (n=" << s.decode_time_us.samples << ")\n";
    os << "  Render time (ms)       : avg=" << (s.render_time_us.avg_us / 1000.0)
       << " p50=" << (s.render_time_us.p50_us / 1000.0)
       << " p95=" << (s.render_time_us.p95_us / 1000.0)
       << " max=" << (s.render_time_us.max_us / 1000.0)
       << " (n=" << s.render_time_us.samples << ")\n";
    os << "Audio (WASAPI Shared/Event-Driven):\n";
    os << "  Backend                : " << ToString(s.active_audio_backend)
       << " (wasapi_init=" << (s.wasapi_initialized ? "yes" : "no") << ")\n";
    if (!s.audio_device_name.empty()) {
        os << "  Endpoint               : " << s.audio_device_name << "\n";
    }
    os << "  Requested / Mix format : " << s.audio_requested_format << " / "
       << (s.audio_mix_format.empty() ? "(n/a)" : s.audio_mix_format) << "\n";
    if (!s.audio_init_note.empty()) {
        os << "  Audio note             : " << s.audio_init_note << "\n";
    }
    os << "  Packets submitted/drop : " << s.audio_packets_submitted << " / " << s.audio_packets_dropped_queue << "\n";
    os << "  Frames written/rendered: " << s.audio_frames_written << " / " << s.audio_frames_rendered
       << " (ring overflow drops: " << s.audio_frames_dropped_ring_overflow
       << ", peak " << s.audio_ring_peak_frames << "/" << s.audio_ring_capacity_frames << ")\n";
    os << "  Audio underruns (total): " << s.audio_underrun_events << " events (" << s.audio_underrun_frames << " frames)\n";
    os << "    startup              : " << s.audio_underrun_startup_events << " events (" << s.audio_underrun_startup_frames << " frames)\n";
    os << "    steady-state (real)  : " << s.audio_underrun_steady_state_events << " events (" << s.audio_underrun_steady_state_frames << " frames)\n";
    os << "    eos drain tail       : " << s.audio_underrun_drain_events << " events (" << s.audio_underrun_drain_frames << " frames)\n";
    os << "  Callback interval (ms) : avg=" << (s.audio_callback_interval_us.avg_us / 1000.0)
       << " p95=" << (s.audio_callback_interval_us.p95_us / 1000.0)
       << " max=" << (s.audio_callback_interval_us.max_us / 1000.0)
       << " (n=" << s.audio_callback_interval_us.samples << ")\n";
    os << "Separated A/V Clocks:\n";
    os << "  Last PTS (ms)          : video=" << (s.video_last_pts_us / 1000.0)
       << " audio=" << (s.audio_last_pts_us / 1000.0) << "\n";
    os << "  A/V delta V-A (ms)     : avg=" << (s.av_clock_delta_us.avg_us / 1000.0)
       << " min=" << (s.av_clock_delta_us.min_us / 1000.0)
       << " max=" << (s.av_clock_delta_us.max_us / 1000.0)
       << " (n=" << s.av_clock_delta_us.samples << ")\n";
    return os.str();
}

std::string FormatMetricsJson(const ViewerMetricsSnapshot& s) {
    std::ostringstream os;
    os << std::fixed << std::setprecision(2);
    os << "{\n";
    os << "  \"gpu_adapter\": \"" << EscapeJson(s.gpu_adapter) << "\",\n";
    os << "  \"is_warp_adapter\": " << (s.is_warp_adapter ? "true" : "false") << ",\n";
    os << "  \"is_headless_render\": " << (s.is_headless_render ? "true" : "false") << ",\n";
    os << "  \"physical_hw_verified\": " << (s.physical_hw_verified ? "true" : "false") << ",\n";
    os << "  \"active_decode_path\": \"" << ToString(s.active_decode_path) << "\",\n";
    os << "  \"decode_fallback_occurred\": " << (s.decode_fallback_occurred ? "true" : "false") << ",\n";
    os << "  \"decode_fallback_reason\": \"" << EscapeJson(s.decode_fallback_reason) << "\",\n";
    os << "  \"decoder_name\": \"" << EscapeJson(s.decoder_name) << "\",\n";
    os << "  \"active_audio_backend\": \"" << ToString(s.active_audio_backend) << "\",\n";
    os << "  \"wasapi_initialized\": " << (s.wasapi_initialized ? "true" : "false") << ",\n";
    os << "  \"audio_device_name\": \"" << EscapeJson(s.audio_device_name) << "\",\n";
    os << "  \"audio_requested_format\": \"" << EscapeJson(s.audio_requested_format) << "\",\n";
    os << "  \"audio_mix_format\": \"" << EscapeJson(s.audio_mix_format) << "\",\n";
    os << "  \"audio_init_note\": \"" << EscapeJson(s.audio_init_note) << "\",\n";
    os << "  \"video_source_frames_generated\": " << s.video_source_frames_generated << ",\n";
    os << "  \"video_packets_submitted\": " << s.video_packets_submitted << ",\n";
    os << "  \"video_packets_dropped_queue\": " << s.video_packets_dropped_queue << ",\n";
    os << "  \"video_decode_errors\": " << s.video_decode_errors << ",\n";
    os << "  \"video_frames_decoded\": " << s.video_frames_decoded << ",\n";
    os << "  \"video_frames_dropped_render_queue\": " << s.video_frames_dropped_render_queue << ",\n";
    os << "  \"video_frames_rendered\": " << s.video_frames_rendered << ",\n";
    os << "  \"video_encoded_queue_peak\": " << s.video_encoded_queue_peak << ",\n";
    os << "  \"video_encoded_queue_capacity\": " << s.video_encoded_queue_capacity << ",\n";
    os << "  \"video_decoded_queue_peak\": " << s.video_decoded_queue_peak << ",\n";
    os << "  \"video_decoded_queue_capacity\": " << s.video_decoded_queue_capacity << ",\n";
    os << "  \"achieved_video_fps\": " << s.achieved_video_fps << ",\n";
    os << "  \"audio_packets_submitted\": " << s.audio_packets_submitted << ",\n";
    os << "  \"audio_packets_dropped_queue\": " << s.audio_packets_dropped_queue << ",\n";
    os << "  \"audio_frames_written\": " << s.audio_frames_written << ",\n";
    os << "  \"audio_frames_dropped_ring_overflow\": " << s.audio_frames_dropped_ring_overflow << ",\n";
    os << "  \"audio_frames_rendered\": " << s.audio_frames_rendered << ",\n";
    os << "  \"audio_underrun_events\": " << s.audio_underrun_events << ",\n";
    os << "  \"audio_underrun_frames\": " << s.audio_underrun_frames << ",\n";
    os << "  \"audio_underrun_startup_events\": " << s.audio_underrun_startup_events << ",\n";
    os << "  \"audio_underrun_startup_frames\": " << s.audio_underrun_startup_frames << ",\n";
    os << "  \"audio_underrun_steady_state_events\": " << s.audio_underrun_steady_state_events << ",\n";
    os << "  \"audio_underrun_steady_state_frames\": " << s.audio_underrun_steady_state_frames << ",\n";
    os << "  \"audio_underrun_drain_events\": " << s.audio_underrun_drain_events << ",\n";
    os << "  \"audio_underrun_drain_frames\": " << s.audio_underrun_drain_frames << ",\n";
    os << "  \"audio_ring_peak_frames\": " << s.audio_ring_peak_frames << ",\n";
    os << "  \"audio_ring_capacity_frames\": " << s.audio_ring_capacity_frames << ",\n";
    AppendLatencyJson(os, "decode_time_us", s.decode_time_us, true);
    AppendLatencyJson(os, "render_time_us", s.render_time_us, true);
    AppendLatencyJson(os, "audio_callback_interval_us", s.audio_callback_interval_us, true);
    os << "  \"video_last_pts_us\": " << s.video_last_pts_us << ",\n";
    os << "  \"audio_last_pts_us\": " << s.audio_last_pts_us << ",\n";
    os << "  \"av_clock_delta_us\": {"
       << "\"samples\": " << s.av_clock_delta_us.samples
       << ", \"avg_us\": " << s.av_clock_delta_us.avg_us
       << ", \"min_us\": " << s.av_clock_delta_us.min_us
       << ", \"max_us\": " << s.av_clock_delta_us.max_us
       << "},\n";
    os << "  \"elapsed_seconds\": " << s.elapsed_seconds << "\n";
    os << "}\n";
    return os.str();
}

}  // namespace tailremote::viewer
