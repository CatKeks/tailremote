// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// ViewerSession ties together the public ITransportConsumer API, bounded queues,
// separated A/V clocks, MF H.264 decoder (D3D11 HW + SW fallback), D3D11 renderer,
// and WASAPI shared/event-driven audio output.

#pragma once

#include "bounded_queue.h"
#include "d3d11_renderer.h"
#include "media_clock.h"
#include "metrics.h"
#include "mf_h264_decoder.h"
#include "tailremote_viewer/transport_api.h"
#include "wasapi_audio_output.h"

#include <windows.h>

#include <atomic>
#include <cstdint>
#include <mutex>
#include <string>
#include <thread>

namespace tailremote::viewer {

struct ViewerSessionOptions {
    HWND hwnd = nullptr;  // nullptr => headless offscreen D3D11 target
    uint32_t viewport_width = 1280;
    uint32_t viewport_height = 720;
    bool force_warp = false;
    bool allow_missing_mf_decoder = false;  // Only for CI smoke on OS images lacking MF H.264 codecs
};

class ViewerSession final : public ITransportConsumer {
public:
    ViewerSession() = default;
    ~ViewerSession() override;

    ViewerSession(const ViewerSession&) = delete;
    ViewerSession& operator=(const ViewerSession&) = delete;

    void SetCallbacks(ViewerControlCallbacks callbacks);

    // ITransportConsumer
    bool ConfigureVideo(const VideoStreamConfig& config) override;
    bool ConfigureAudio(const AudioStreamConfig& config) override;
    SubmitStatus SubmitVideoAccessUnit(VideoAccessUnit unit) override;
    SubmitStatus SubmitAudioPacket(AudioPacket packet) override;
    void NotifyVideoEndOfStream(uint64_t total_source_frames = 0) override;
    void NotifyAudioEndOfStream() override;
    ViewerMetricsSnapshot GetMetricsSnapshot() const override;

    bool Start(const ViewerSessionOptions& options);
    void Stop();

    bool IsDrained() const;

    void OnViewportResized(uint32_t width, uint32_t height);

    // Must be called periodically from the UI/render loop to pop decoded frames
    // and render/present them on the independent video timeline.
    // Returns true if a frame was rendered on this call.
    bool PumpVideoRender();

private:
    void VideoDecodeThreadMain();
    void AudioIngestThreadMain();

    ViewerControlCallbacks callbacks_;
    ViewerSessionOptions options_{};
    VideoStreamConfig video_config_{};
    AudioStreamConfig audio_config_{};
    bool video_configured_ = false;
    bool audio_configured_ = false;

    D3D11Renderer renderer_;
    MfH264Decoder decoder_;
    WasapiAudioOutput audio_output_;

    BoundedQueue<VideoAccessUnit> encoded_video_queue_{8, QueueOverflowPolicy::DropOldest};
    BoundedQueue<DecodedVideoFrame> decoded_video_queue_{3, QueueOverflowPolicy::DropOldest};
    BoundedQueue<AudioPacket> audio_packet_queue_{32, QueueOverflowPolicy::DropOldest};

    SeparatedAvClocks clocks_;
    ViewerMetricsCollector metrics_;

    std::atomic<bool> running_{false};
    std::atomic<bool> mf_started_{false};
    std::atomic<bool> decoder_ready_{false};
    std::atomic<bool> video_eos_signaled_{false};
    std::atomic<bool> video_decoder_drained_{false};
    std::atomic<bool> audio_eos_signaled_{false};
    std::atomic<bool> audio_ring_eos_signaled_{false};

    std::atomic<uint64_t> video_source_frames_generated_{0};
    std::atomic<uint64_t> video_packets_submitted_{0};
    std::atomic<uint64_t> video_decode_errors_{0};
    std::atomic<uint64_t> video_frames_decoded_{0};
    std::atomic<uint64_t> video_frames_rendered_{0};
    std::atomic<uint64_t> audio_packets_submitted_{0};

    int64_t start_wall_us_ = 0;
    int64_t stop_wall_us_ = 0;

    std::thread video_decode_thread_;
    std::thread audio_ingest_thread_;
};

}  // namespace tailremote::viewer
