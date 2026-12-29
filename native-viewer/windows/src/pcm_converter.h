// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// PCM stereo 16-bit and 24-bit (packed S24LE and S24-in-32) conversions
// and linear stereo resampler for 44.1 kHz / 48 kHz shared WASAPI mix adaptation.

#pragma once

#include "tailremote_viewer/transport_api.h"

#include <cstddef>
#include <cstdint>
#include <vector>

namespace tailremote::viewer {

enum class WasapiOutputEncoding {
    Float32,
    PcmS16Le,
    PcmS24PackedLe,
    PcmS24In32Le,
    PcmS32Le,
};

bool IsSupportedAudioConfig(const AudioStreamConfig& cfg);

// Converts interleaved stereo PCM (16-bit or 24-bit) into interleaved stereo float32 in [-1.0, 1.0].
bool ConvertPcmToFloatStereo(
    const uint8_t* src_bytes,
    size_t src_byte_count,
    AudioSampleFormat src_format,
    uint32_t frame_count,
    std::vector<float>& dst_interleaved_stereo);

// Converts interleaved stereo float32 into target WASAPI output buffer encoding.
void ConvertFloatStereoToOutput(
    const float* src_interleaved_stereo,
    uint32_t frame_count,
    WasapiOutputEncoding dst_encoding,
    uint16_t dst_channels,
    uint8_t* dst_bytes);

// Encodes interleaved stereo float32 into packed S16LE or S24LE or S24In32LE bytes.
void EncodeFloatStereoToPcm(
    const float* src_interleaved_stereo,
    uint32_t frame_count,
    AudioSampleFormat dst_format,
    std::vector<uint8_t>& dst_bytes);

// Stateful linear resampler for stereo float32 (used only if WASAPI refuses AUTOCONVERTPCM
// and mix rate differs from 44.1/48 kHz input rate).
class StereoLinearResampler {
public:
    void Configure(uint32_t input_rate, uint32_t output_rate);
    void Reset();
    void Process(const float* in_stereo, size_t in_frames, std::vector<float>& out_stereo);

private:
    uint32_t input_rate_ = 48000;
    uint32_t output_rate_ = 48000;
    double step_ = 1.0;
    double phase_ = 0.0;
    float prev_l_ = 0.0f;
    float prev_r_ = 0.0f;
    bool has_prev_ = false;
};

}  // namespace tailremote::viewer
