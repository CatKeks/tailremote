// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// Reproducible local synthetic video (H.264 Annex-B via MF encoder or pure-C++
// Baseline I_PCM fallback) and stereo PCM audio (16/24-bit, 44.1/48 kHz) generator.
// Uses zero user files, zero desktop capture, and zero network sockets.

#pragma once

#include "tailremote_viewer/transport_api.h"

#include <atomic>
#include <cstdint>
#include <string>
#include <thread>
#include <vector>

namespace tailremote::viewer {

enum class SyntheticEncoderMode {
    AutoMfThenIpcm = 0,
    ForceMfEncoder = 1,
    ForcePureCppIpcm = 2,
};

struct SyntheticTestConfig {
    uint32_t width = 1280;
    uint32_t height = 720;
    uint32_t fps = 60;
    double duration_seconds = 4.0;
    uint32_t audio_sample_rate = 48000;
    AudioSampleFormat audio_format = AudioSampleFormat::PcmS24Le;
    SyntheticEncoderMode encoder_mode = SyntheticEncoderMode::AutoMfThenIpcm;
    bool pace_realtime = true;
};

// Generates an animated NV12 test pattern frame (color bars + sweeping bar + frame counter strip).
// Width and height are rounded down to multiples of 16 if needed.
void GenerateSyntheticNv12Frame(
    uint32_t width,
    uint32_t height,
    uint32_t frame_index,
    std::vector<uint8_t>& out_nv12);

// Pure C++ ITU-T H.264 Baseline Profile (profile_idc=66) I_PCM Annex-B encoder.
// Produces a valid SPS + PPS + IDR Annex-B access unit with emulation prevention.
// Width and height must be positive multiples of 16.
bool EncodeSyntheticH264IpcmAccessUnit(
    const uint8_t* nv12_data,
    uint32_t width,
    uint32_t height,
    uint32_t frame_index,
    std::vector<uint8_t>& out_annexb);

// Generates a short deterministic stereo PCM packet (440 Hz L / 554.37 Hz R at -18 dBFS,
// with a subtle 880 Hz 1-second continuity marker).
AudioPacket GenerateSyntheticAudioPacket(
    uint32_t sample_rate,
    AudioSampleFormat format,
    uint64_t start_frame_index,
    uint32_t frame_count,
    uint64_t sequence,
    uint64_t total_stream_frames);

// Implements ITransportSource so the synthetic test exercises the exact same boundary
// that a future external network transport will use.
class SyntheticTransportSource final : public ITransportSource {
public:
    explicit SyntheticTransportSource(const SyntheticTestConfig& cfg);
    ~SyntheticTransportSource() override;

    bool Start(ITransportConsumer& consumer) override;
    void Stop() override;
    void RequestKeyframe(const std::string& reason) override;
    bool IsFinished() const override;

    std::string ActiveEncoderName() const { return active_encoder_name_; }
    uint64_t SourceVideoFramesGenerated() const { return source_video_frames_generated_.load(std::memory_order_relaxed); }
    uint64_t VideoAccessUnitsEmitted() const { return video_access_units_emitted_.load(std::memory_order_relaxed); }
    uint64_t EncoderDrainedFrames() const { return encoder_drained_frames_.load(std::memory_order_relaxed); }

private:
    void VideoProducerThread(ITransportConsumer* consumer);
    void AudioProducerThread(ITransportConsumer* consumer);

    SyntheticTestConfig config_;
    std::string active_encoder_name_;
    std::atomic<uint64_t> source_video_frames_generated_{0};
    std::atomic<uint64_t> video_access_units_emitted_{0};
    std::atomic<uint64_t> encoder_drained_frames_{0};
    std::atomic<bool> running_{false};
    std::atomic<bool> video_done_{false};
    std::atomic<bool> audio_done_{false};
    std::atomic<bool> keyframe_requested_{false};
    std::thread video_thread_;
    std::thread audio_thread_;
};

}  // namespace tailremote::viewer
