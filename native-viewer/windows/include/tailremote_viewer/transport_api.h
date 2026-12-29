// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// Clean transport-facing API for decoupling external network transport
// (built independently) from native Windows H.264 decode, D3D11 rendering,
// and WASAPI shared/event-driven PCM audio playback.
//
// This header intentionally has zero networking or socket dependencies.

#pragma once

#include <cstddef>
#include <cstdint>
#include <functional>
#include <string>
#include <vector>

namespace tailremote::viewer {

enum class VideoCodec : uint32_t {
    H264AnnexB = 1,
};

enum class DecodePreference : uint32_t {
    AutoHardwareThenSoftware = 0,
    ForceSoftware = 1,
};

enum class ActiveDecodePath : uint32_t {
    None = 0,
    HardwareD3D11 = 1,
    SoftwareCpuFallback = 2,
    Unavailable = 3,
};

enum class AudioSampleFormat : uint32_t {
    PcmS16Le = 1,      // 16-bit signed little-endian interleaved PCM (2 bytes/sample)
    PcmS24Le = 2,      // 24-bit signed little-endian packed PCM (3 bytes/sample)
    PcmS24In32Le = 3,  // 24-bit valid PCM in 32-bit little-endian container (4 bytes/sample)
};

enum class AudioBackendMode : uint32_t {
    WasapiSharedEvent = 0,
    NullPacedCiOnly = 1,  // Explicit opt-in for headless CI smoke tests; never reported as physical WASAPI.
};

enum class SubmitStatus : uint32_t {
    Ok = 0,
    OkEvictedOldest = 1,
    DroppedQueueFull = 2,
    InvalidConfigOrPayload = 3,
    NotRunning = 4,
};

enum class QueueOverflowBehavior : uint32_t {
    DropOldest = 0,
    RejectNewest = 1,
};

struct VideoStreamConfig {
    VideoCodec codec = VideoCodec::H264AnnexB;
    uint32_t width = 1280;
    uint32_t height = 720;
    uint32_t fps_num = 60;
    uint32_t fps_den = 1;
    DecodePreference decode_preference = DecodePreference::AutoHardwareThenSoftware;
    QueueOverflowBehavior overflow_behavior = QueueOverflowBehavior::DropOldest;
    size_t encoded_queue_capacity = 8;
    size_t decoded_queue_capacity = 3;
};

struct AudioStreamConfig {
    uint32_t sample_rate = 48000;  // Supported: 44100 or 48000 Hz
    uint16_t channels = 2;         // Supported: 2 (stereo)
    AudioSampleFormat format = AudioSampleFormat::PcmS24Le;
    uint32_t ring_buffer_capacity_ms = 120;
    uint32_t prebuffer_ms = 20;
    size_t packet_queue_capacity = 32;
    QueueOverflowBehavior overflow_behavior = QueueOverflowBehavior::DropOldest;
    AudioBackendMode backend = AudioBackendMode::WasapiSharedEvent;
};

struct VideoAccessUnit {
    std::vector<uint8_t> annexb_data;
    int64_t pts_us = 0;           // Media presentation timestamp in microseconds (video timeline)
    int64_t dts_us = 0;           // Decode timestamp in microseconds
    int64_t capture_wall_us = 0;  // Optional sender monotonic timestamp for telemetry
    uint64_t sequence = 0;
    bool is_keyframe = false;
    bool is_discontinuity = false;
};

struct AudioPacket {
    std::vector<uint8_t> pcm_bytes;
    uint32_t frame_count = 0;
    int64_t pts_us = 0;  // Media presentation timestamp in microseconds (independent audio timeline)
    uint64_t sequence = 0;
    bool is_discontinuity = false;
};

struct LatencyStatsUs {
    uint64_t samples = 0;
    double avg_us = 0.0;
    double min_us = 0.0;
    double p50_us = 0.0;
    double p95_us = 0.0;
    double max_us = 0.0;
};

struct SignedDeltaStatsUs {
    uint64_t samples = 0;
    double avg_us = 0.0;
    double min_us = 0.0;
    double max_us = 0.0;
};

struct ViewerMetricsSnapshot {
    // Environment and runtime verification state
    std::string gpu_adapter;
    bool is_warp_adapter = false;
    bool is_headless_render = false;
    bool physical_hw_verified = false;

    // Decode state
    DecodePreference requested_decode_preference = DecodePreference::AutoHardwareThenSoftware;
    ActiveDecodePath active_decode_path = ActiveDecodePath::None;
    bool decode_fallback_occurred = false;
    std::string decode_fallback_reason;
    std::string decoder_name;

    // Audio backend state
    AudioBackendMode active_audio_backend = AudioBackendMode::WasapiSharedEvent;
    bool wasapi_initialized = false;
    std::string audio_device_name;
    std::string audio_requested_format;
    std::string audio_mix_format;
    std::string audio_init_note;

    // Video pipeline counters
    uint64_t video_source_frames_generated = 0;
    uint64_t video_packets_submitted = 0;
    uint64_t video_packets_dropped_queue = 0;
    uint64_t video_decode_errors = 0;
    uint64_t video_frames_decoded = 0;
    uint64_t video_frames_dropped_render_queue = 0;
    uint64_t video_frames_rendered = 0;
    size_t video_encoded_queue_depth = 0;
    size_t video_encoded_queue_peak = 0;
    size_t video_encoded_queue_capacity = 0;
    size_t video_decoded_queue_depth = 0;
    size_t video_decoded_queue_peak = 0;
    size_t video_decoded_queue_capacity = 0;
    double achieved_video_fps = 0.0;

    // Audio pipeline counters
    uint64_t audio_packets_submitted = 0;
    uint64_t audio_packets_dropped_queue = 0;
    uint64_t audio_frames_written = 0;
    uint64_t audio_frames_dropped_ring_overflow = 0;
    uint64_t audio_frames_rendered = 0;
    uint64_t audio_underrun_events = 0;
    uint64_t audio_underrun_frames = 0;
    uint64_t audio_underrun_startup_events = 0;
    uint64_t audio_underrun_startup_frames = 0;
    uint64_t audio_underrun_steady_state_events = 0;
    uint64_t audio_underrun_steady_state_frames = 0;
    uint64_t audio_underrun_drain_events = 0;
    uint64_t audio_underrun_drain_frames = 0;
    size_t audio_ring_buffered_frames = 0;
    size_t audio_ring_peak_frames = 0;
    size_t audio_ring_capacity_frames = 0;

    // Timing measurements
    LatencyStatsUs decode_time_us;
    LatencyStatsUs render_time_us;
    LatencyStatsUs audio_callback_interval_us;

    // Separated A/V timelines (video and audio run on independent clocks;
    // delta is observed without blocking one stream on the other)
    int64_t video_last_pts_us = 0;
    int64_t audio_last_pts_us = 0;
    SignedDeltaStatsUs av_clock_delta_us;

    // Session elapsed time
    double elapsed_seconds = 0.0;
};

struct ViewerControlCallbacks {
    // Invoked when decoder errors or queue drops suggest requesting a fresh IDR keyframe
    // from an external transport layer.
    std::function<void(const std::string& reason)> on_request_keyframe;
    std::function<void(const std::string& message)> on_diagnostic_log;
};

// Consumer interface implemented by ViewerSession for any external transport to push media.
class ITransportConsumer {
public:
    virtual ~ITransportConsumer() = default;

    virtual bool ConfigureVideo(const VideoStreamConfig& config) = 0;
    virtual bool ConfigureAudio(const AudioStreamConfig& config) = 0;
    virtual SubmitStatus SubmitVideoAccessUnit(VideoAccessUnit unit) = 0;
    virtual SubmitStatus SubmitAudioPacket(AudioPacket packet) = 0;
    virtual void NotifyVideoEndOfStream(uint64_t total_source_frames = 0) = 0;
    virtual void NotifyAudioEndOfStream() = 0;
    virtual ViewerMetricsSnapshot GetMetricsSnapshot() const = 0;
};

// Producer interface that both SyntheticTransportSource and future network transports implement.
class ITransportSource {
public:
    virtual ~ITransportSource() = default;

    virtual bool Start(ITransportConsumer& consumer) = 0;
    virtual void Stop() = 0;
    virtual void RequestKeyframe(const std::string& reason) = 0;
    virtual bool IsFinished() const = 0;
};

inline size_t BytesPerSample(AudioSampleFormat fmt) {
    switch (fmt) {
        case AudioSampleFormat::PcmS16Le:
            return 2;
        case AudioSampleFormat::PcmS24Le:
            return 3;
        case AudioSampleFormat::PcmS24In32Le:
            return 4;
        default:
            return 0;
    }
}

inline uint16_t ValidBitsPerSample(AudioSampleFormat fmt) {
    switch (fmt) {
        case AudioSampleFormat::PcmS16Le:
            return 16;
        case AudioSampleFormat::PcmS24Le:
        case AudioSampleFormat::PcmS24In32Le:
            return 24;
        default:
            return 0;
    }
}

inline const char* ToString(ActiveDecodePath path) {
    switch (path) {
        case ActiveDecodePath::None:
            return "none";
        case ActiveDecodePath::HardwareD3D11:
            return "hardware_d3d11";
        case ActiveDecodePath::SoftwareCpuFallback:
            return "software_cpu_fallback";
        case ActiveDecodePath::Unavailable:
            return "unavailable";
        default:
            return "unknown";
    }
}

inline const char* ToString(AudioBackendMode mode) {
    switch (mode) {
        case AudioBackendMode::WasapiSharedEvent:
            return "wasapi_shared_event";
        case AudioBackendMode::NullPacedCiOnly:
            return "null_paced_ci_only";
        default:
            return "unknown";
    }
}

inline const char* ToString(AudioSampleFormat fmt) {
    switch (fmt) {
        case AudioSampleFormat::PcmS16Le:
            return "pcm_s16le";
        case AudioSampleFormat::PcmS24Le:
            return "pcm_s24le_packed";
        case AudioSampleFormat::PcmS24In32Le:
            return "pcm_s24_in_32le";
        default:
            return "unknown";
    }
}

}  // namespace tailremote::viewer
