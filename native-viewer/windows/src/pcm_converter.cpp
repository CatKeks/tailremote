// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

#include "pcm_converter.h"

#include <algorithm>
#include <cmath>
#include <cstring>

namespace tailremote::viewer {

namespace {

inline float ClampSample(float v) {
    if (v > 1.0f) return 1.0f;
    if (v < -1.0f) return -1.0f;
    return v;
}

inline int16_t FloatToS16(float v) {
    const float clamped = ClampSample(v);
    const double scaled = static_cast<double>(clamped) * 32767.0;
    const int32_t rounded = static_cast<int32_t>(std::lrint(scaled));
    if (rounded > 32767) return 32767;
    if (rounded < -32768) return -32768;
    return static_cast<int16_t>(rounded);
}

inline int32_t FloatToS24(float v) {
    const float clamped = ClampSample(v);
    const double scaled = static_cast<double>(clamped) * 8388607.0;
    const int32_t rounded = static_cast<int32_t>(std::lrint(scaled));
    if (rounded > 8388607) return 8388607;
    if (rounded < -8388608) return -8388608;
    return rounded;
}

}  // namespace

bool IsSupportedAudioConfig(const AudioStreamConfig& cfg) {
    if (cfg.channels != 2) {
        return false;
    }
    if (cfg.sample_rate != 44100 && cfg.sample_rate != 48000) {
        return false;
    }
    return BytesPerSample(cfg.format) > 0;
}

bool ConvertPcmToFloatStereo(
    const uint8_t* src_bytes,
    size_t src_byte_count,
    AudioSampleFormat src_format,
    uint32_t frame_count,
    std::vector<float>& dst_interleaved_stereo) {
    const size_t bps = BytesPerSample(src_format);
    if (bps == 0) {
        return false;
    }
    const size_t required_bytes = static_cast<size_t>(frame_count) * 2u * bps;
    if (required_bytes == 0) {
        dst_interleaved_stereo.clear();
        return true;
    }
    if (!src_bytes || src_byte_count < required_bytes) {
        return false;
    }

    const size_t total_samples = static_cast<size_t>(frame_count) * 2u;
    dst_interleaved_stereo.resize(total_samples);

    switch (src_format) {
        case AudioSampleFormat::PcmS16Le: {
            for (size_t i = 0; i < total_samples; ++i) {
                const uint8_t* p = src_bytes + i * 2u;
                const int16_t s = static_cast<int16_t>(
                    static_cast<uint16_t>(p[0]) | (static_cast<uint16_t>(p[1]) << 8));
                dst_interleaved_stereo[i] = static_cast<float>(s) / 32768.0f;
            }
            return true;
        }
        case AudioSampleFormat::PcmS24Le: {
            for (size_t i = 0; i < total_samples; ++i) {
                const uint8_t* p = src_bytes + i * 3u;
                int32_t s = static_cast<int32_t>(
                    static_cast<uint32_t>(p[0]) |
                    (static_cast<uint32_t>(p[1]) << 8) |
                    (static_cast<uint32_t>(p[2]) << 16));
                // Sign-extend 24-bit two's complement to 32-bit signed integer.
                if (s & 0x00800000) {
                    s |= static_cast<int32_t>(0xFF000000u);
                }
                dst_interleaved_stereo[i] = static_cast<float>(s) / 8388608.0f;
            }
            return true;
        }
        case AudioSampleFormat::PcmS24In32Le: {
            for (size_t i = 0; i < total_samples; ++i) {
                const uint8_t* p = src_bytes + i * 4u;
                int32_t s = static_cast<int32_t>(
                    static_cast<uint32_t>(p[0]) |
                    (static_cast<uint32_t>(p[1]) << 8) |
                    (static_cast<uint32_t>(p[2]) << 16) |
                    (static_cast<uint32_t>(p[3]) << 24));
                // Standard WAVEFORMATEXTENSIBLE 24-in-32 places valid bits in the MSB (bits 31..8).
                // Dividing by 2^31 yields normalized [-1.0, 1.0].
                dst_interleaved_stereo[i] = static_cast<float>(static_cast<double>(s) / 2147483648.0);
            }
            return true;
        }
        default:
            return false;
    }
}

void ConvertFloatStereoToOutput(
    const float* src_interleaved_stereo,
    uint32_t frame_count,
    WasapiOutputEncoding dst_encoding,
    uint16_t dst_channels,
    uint8_t* dst_bytes) {
    if (!src_interleaved_stereo || !dst_bytes || frame_count == 0 || dst_channels == 0) {
        return;
    }

    auto channel_value = [&](uint32_t frame, uint16_t ch) -> float {
        const float l = src_interleaved_stereo[static_cast<size_t>(frame) * 2u];
        const float r = src_interleaved_stereo[static_cast<size_t>(frame) * 2u + 1u];
        if (dst_channels == 1) {
            return 0.5f * (l + r);
        }
        if (ch == 0) return l;
        if (ch == 1) return r;
        return 0.0f;
    };

    switch (dst_encoding) {
        case WasapiOutputEncoding::Float32: {
            auto* out = reinterpret_cast<float*>(dst_bytes);
            for (uint32_t f = 0; f < frame_count; ++f) {
                for (uint16_t ch = 0; ch < dst_channels; ++ch) {
                    *out++ = ClampSample(channel_value(f, ch));
                }
            }
            break;
        }
        case WasapiOutputEncoding::PcmS16Le: {
            auto* out = reinterpret_cast<int16_t*>(dst_bytes);
            for (uint32_t f = 0; f < frame_count; ++f) {
                for (uint16_t ch = 0; ch < dst_channels; ++ch) {
                    *out++ = FloatToS16(channel_value(f, ch));
                }
            }
            break;
        }
        case WasapiOutputEncoding::PcmS24PackedLe: {
            uint8_t* out = dst_bytes;
            for (uint32_t f = 0; f < frame_count; ++f) {
                for (uint16_t ch = 0; ch < dst_channels; ++ch) {
                    const int32_t s24 = FloatToS24(channel_value(f, ch));
                    const uint32_t u = static_cast<uint32_t>(s24);
                    out[0] = static_cast<uint8_t>(u & 0xFFu);
                    out[1] = static_cast<uint8_t>((u >> 8) & 0xFFu);
                    out[2] = static_cast<uint8_t>((u >> 16) & 0xFFu);
                    out += 3;
                }
            }
            break;
        }
        case WasapiOutputEncoding::PcmS24In32Le: {
            auto* out = reinterpret_cast<int32_t*>(dst_bytes);
            for (uint32_t f = 0; f < frame_count; ++f) {
                for (uint16_t ch = 0; ch < dst_channels; ++ch) {
                    const int32_t s24 = FloatToS24(channel_value(f, ch));
                    *out++ = static_cast<int32_t>(static_cast<uint32_t>(s24) << 8);
                }
            }
            break;
        }
        case WasapiOutputEncoding::PcmS32Le: {
            auto* out = reinterpret_cast<int32_t*>(dst_bytes);
            for (uint32_t f = 0; f < frame_count; ++f) {
                for (uint16_t ch = 0; ch < dst_channels; ++ch) {
                    const double scaled = static_cast<double>(ClampSample(channel_value(f, ch))) * 2147483647.0;
                    *out++ = static_cast<int32_t>(std::llround(scaled));
                }
            }
            break;
        }
    }
}

void EncodeFloatStereoToPcm(
    const float* src_interleaved_stereo,
    uint32_t frame_count,
    AudioSampleFormat dst_format,
    std::vector<uint8_t>& dst_bytes) {
    const size_t bps = BytesPerSample(dst_format);
    dst_bytes.resize(static_cast<size_t>(frame_count) * 2u * bps);
    if (frame_count == 0 || bps == 0) {
        return;
    }
    WasapiOutputEncoding enc = WasapiOutputEncoding::PcmS16Le;
    if (dst_format == AudioSampleFormat::PcmS24Le) {
        enc = WasapiOutputEncoding::PcmS24PackedLe;
    } else if (dst_format == AudioSampleFormat::PcmS24In32Le) {
        enc = WasapiOutputEncoding::PcmS24In32Le;
    }
    ConvertFloatStereoToOutput(src_interleaved_stereo, frame_count, enc, 2, dst_bytes.data());
}

void StereoLinearResampler::Configure(uint32_t input_rate, uint32_t output_rate) {
    input_rate_ = input_rate > 0 ? input_rate : 48000;
    output_rate_ = output_rate > 0 ? output_rate : 48000;
    step_ = static_cast<double>(input_rate_) / static_cast<double>(output_rate_);
    Reset();
}

void StereoLinearResampler::Reset() {
    phase_ = 0.0;
    prev_l_ = 0.0f;
    prev_r_ = 0.0f;
    has_prev_ = false;
}

void StereoLinearResampler::Process(const float* in_stereo, size_t in_frames, std::vector<float>& out_stereo) {
    out_stereo.clear();
    if (!in_stereo || in_frames == 0) {
        return;
    }
    if (input_rate_ == output_rate_) {
        out_stereo.assign(in_stereo, in_stereo + in_frames * 2u);
        prev_l_ = in_stereo[(in_frames - 1) * 2u];
        prev_r_ = in_stereo[(in_frames - 1) * 2u + 1u];
        has_prev_ = true;
        return;
    }

    const size_t approx_out = static_cast<size_t>(std::ceil(static_cast<double>(in_frames) / step_)) + 4u;
    out_stereo.reserve(approx_out * 2u);

    auto get_sample = [&](int64_t idx, float& l, float& r) {
        if (idx < 0) {
            if (has_prev_) {
                l = prev_l_;
                r = prev_r_;
            } else {
                l = in_stereo[0];
                r = in_stereo[1];
            }
        } else {
            const size_t clamped = std::min(static_cast<size_t>(idx), in_frames - 1u);
            l = in_stereo[clamped * 2u];
            r = in_stereo[clamped * 2u + 1u];
        }
    };

    const double limit = static_cast<double>(in_frames) - 1.0;
    while (phase_ <= limit) {
        const int64_t i0 = static_cast<int64_t>(std::floor(phase_));
        const float frac = static_cast<float>(phase_ - static_cast<double>(i0));
        float l0 = 0.0f, r0 = 0.0f, l1 = 0.0f, r1 = 0.0f;
        get_sample(i0, l0, r0);
        get_sample(i0 + 1, l1, r1);
        out_stereo.push_back(l0 + (l1 - l0) * frac);
        out_stereo.push_back(r0 + (r1 - r0) * frac);
        phase_ += step_;
    }

    phase_ -= static_cast<double>(in_frames);
    prev_l_ = in_stereo[(in_frames - 1) * 2u];
    prev_r_ = in_stereo[(in_frames - 1) * 2u + 1u];
    has_prev_ = true;
}

}  // namespace tailremote::viewer
