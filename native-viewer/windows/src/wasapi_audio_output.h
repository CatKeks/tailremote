// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// WASAPI shared/event-driven PCM stereo (16/24-bit, 44.1/48 kHz) output
// with independent audio timeline and explicit opt-in null CI sink.

#pragma once

#include "audio_ring_buffer.h"
#include "media_clock.h"
#include "metrics.h"
#include "pcm_converter.h"
#include "tailremote_viewer/transport_api.h"

#include <windows.h>
#include <audioclient.h>
#include <mmdeviceapi.h>
#include <wrl/client.h>

#include <atomic>
#include <cstdint>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

namespace tailremote::viewer {

struct AudioOutputStatus {
    AudioBackendMode active_backend = AudioBackendMode::WasapiSharedEvent;
    bool wasapi_initialized = false;
    std::string device_name;
    std::string requested_format;
    std::string mix_format;
    std::string note;
};

class WasapiAudioOutput {
public:
    WasapiAudioOutput() = default;
    ~WasapiAudioOutput();

    WasapiAudioOutput(const WasapiAudioOutput&) = delete;
    WasapiAudioOutput& operator=(const WasapiAudioOutput&) = delete;

    bool Initialize(
        const AudioStreamConfig& config,
        IndependentMediaClock* audio_clock,
        ViewerMetricsCollector* metrics);

    bool Start();
    void Stop();

    // Enqueues an incoming stereo 16/24-bit PCM packet (44.1/48 kHz) into the bounded ring.
    bool SubmitPacket(const AudioPacket& packet);
    void SignalEndOfStream();
    size_t BufferedFrames() const { return ring_.BufferedFrames(); }

    AudioOutputStatus Status() const;
    AudioRingStats RingStats() const { return ring_.Stats(); }
    uint64_t RenderedFrames() const { return rendered_frames_.load(std::memory_order_relaxed); }

private:
    bool InitializeWasapi(const AudioStreamConfig& config);
    void WasapiThreadMain();
    void NullPacedThreadMain();

    AudioStreamConfig config_{};
    IndependentMediaClock* audio_clock_ = nullptr;
    ViewerMetricsCollector* metrics_ = nullptr;

    mutable std::mutex status_mutex_;
    AudioOutputStatus status_;

    // Conversion & resampling on producer path (protected by producer_mutex_).
    std::mutex producer_mutex_;
    StereoLinearResampler resampler_;
    std::vector<float> scratch_float_;
    std::vector<float> scratch_resampled_;
    uint32_t output_sample_rate_ = 48000;
    uint16_t output_channels_ = 2;
    WasapiOutputEncoding output_encoding_ = WasapiOutputEncoding::Float32;
    bool use_software_resampler_ = false;

    StereoAudioRingBuffer ring_;

    // WASAPI COM objects (initialized and driven on audio thread or initialized before start).
    Microsoft::WRL::ComPtr<IMMDevice> device_;
    Microsoft::WRL::ComPtr<IAudioClient> audio_client_;
    Microsoft::WRL::ComPtr<IAudioRenderClient> render_client_;
    Microsoft::WRL::ComPtr<IAudioClock> device_clock_;
    UINT32 wasapi_buffer_frames_ = 0;
    HANDLE buffer_event_ = nullptr;
    HANDLE stop_event_ = nullptr;

    std::atomic<bool> initialized_{false};
    std::atomic<bool> running_{false};
    std::atomic<uint64_t> rendered_frames_{0};
    std::atomic<int64_t> first_packet_pts_us_{0};
    std::atomic<bool> has_first_packet_pts_{false};
    std::thread render_thread_;
};

}  // namespace tailremote::viewer
