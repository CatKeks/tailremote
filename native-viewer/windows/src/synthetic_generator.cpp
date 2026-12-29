// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

#include "synthetic_generator.h"
#include "media_clock.h"
#include "pcm_converter.h"

#include <windows.h>
#include <codecapi.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mferror.h>
#include <mftransform.h>
#include <objbase.h>
#include <strmif.h>
#include <wmcodecdsp.h>
#include <wrl/client.h>

#include <algorithm>
#include <cmath>
#include <cstring>

namespace tailremote::viewer {

namespace {

constexpr double kTwoPi = 6.28318530717958647692;

class BitWriter {
public:
    void WriteBit(uint32_t bit) {
        current_byte_ = static_cast<uint8_t>((current_byte_ << 1) | (bit & 1u));
        ++bit_count_;
        if (bit_count_ == 8) {
            bytes_.push_back(current_byte_);
            current_byte_ = 0;
            bit_count_ = 0;
        }
    }

    void WriteBits(uint32_t value, int count) {
        for (int i = count - 1; i >= 0; --i) {
            WriteBit((value >> i) & 1u);
        }
    }

    void WriteUe(uint32_t value) {
        const uint32_t code = value + 1u;
        int num_bits = 0;
        uint32_t tmp = code;
        while (tmp > 0) {
            ++num_bits;
            tmp >>= 1;
        }
        for (int i = 0; i < num_bits - 1; ++i) {
            WriteBit(0);
        }
        WriteBits(code, num_bits);
    }

    void WriteSe(int32_t value) {
        uint32_t mapped = 0;
        if (value > 0) {
            mapped = static_cast<uint32_t>(2 * value - 1);
        } else if (value < 0) {
            mapped = static_cast<uint32_t>(-2 * value);
        }
        WriteUe(mapped);
    }

    void AlignZeroToByte() {
        while (bit_count_ != 0) {
            WriteBit(0);
        }
    }

    void WriteByteAligned(uint8_t b) {
        bytes_.push_back(b);
    }

    void WriteRbspTrailingBits() {
        WriteBit(1);
        AlignZeroToByte();
    }

    const std::vector<uint8_t>& Bytes() const { return bytes_; }

private:
    std::vector<uint8_t> bytes_;
    uint8_t current_byte_ = 0;
    int bit_count_ = 0;
};

void AppendAnnexBNal(std::vector<uint8_t>& dst, uint8_t nal_header, const std::vector<uint8_t>& rbsp) {
    dst.push_back(0x00);
    dst.push_back(0x00);
    dst.push_back(0x00);
    dst.push_back(0x01);
    dst.push_back(nal_header);

    int zero_run = 0;
    for (uint8_t b : rbsp) {
        if (zero_run == 2 && b <= 0x03) {
            dst.push_back(0x03);  // Emulation prevention byte
            zero_run = 0;
        }
        dst.push_back(b);
        if (b == 0x00) {
            ++zero_run;
        } else {
            zero_run = 0;
        }
    }
}

void AppendSpsNal(std::vector<uint8_t>& dst, uint32_t width, uint32_t height) {
    BitWriter bw;
    bw.WriteBits(66, 8);  // profile_idc = 66 (Baseline)
    bw.WriteBit(1);       // constraint_set0_flag
    bw.WriteBit(1);       // constraint_set1_flag
    bw.WriteBit(0);       // constraint_set2_flag
    bw.WriteBit(0);       // constraint_set3_flag
    bw.WriteBit(0);       // constraint_set4_flag
    bw.WriteBit(0);       // constraint_set5_flag
    bw.WriteBits(0, 2);   // reserved_zero_2bits
    bw.WriteBits(40, 8);  // level_idc = 4.0
    bw.WriteUe(0);        // seq_parameter_set_id
    bw.WriteUe(0);        // log2_max_frame_num_minus4 (frame_num = 4 bits)
    bw.WriteUe(2);        // pic_order_cnt_type = 2
    bw.WriteUe(0);        // max_num_ref_frames = 0
    bw.WriteBit(0);       // gaps_in_frame_num_value_allowed_flag
    bw.WriteUe(width / 16u - 1u);
    bw.WriteUe(height / 16u - 1u);
    bw.WriteBit(1);       // frame_mbs_only_flag
    bw.WriteBit(1);       // direct_8x8_inference_flag
    bw.WriteBit(0);       // frame_cropping_flag
    bw.WriteBit(0);       // vui_parameters_present_flag
    bw.WriteRbspTrailingBits();
    AppendAnnexBNal(dst, 0x67, bw.Bytes());
}

void AppendPpsNal(std::vector<uint8_t>& dst) {
    BitWriter bw;
    bw.WriteUe(0);       // pic_parameter_set_id
    bw.WriteUe(0);       // seq_parameter_set_id
    bw.WriteBit(0);      // entropy_coding_mode_flag = CAVLC
    bw.WriteBit(0);      // bottom_field_pic_order_in_frame_present_flag
    bw.WriteUe(0);       // num_slice_groups_minus1
    bw.WriteUe(0);       // num_ref_idx_l0_default_active_minus1
    bw.WriteUe(0);       // num_ref_idx_l1_default_active_minus1
    bw.WriteBit(0);      // weighted_pred_flag
    bw.WriteBits(0, 2);  // weighted_bipred_idc
    bw.WriteSe(0);       // pic_init_qp_minus26
    bw.WriteSe(0);       // pic_init_qs_minus26
    bw.WriteSe(0);       // chroma_qp_index_offset
    bw.WriteBit(0);      // deblocking_filter_control_present_flag
    bw.WriteBit(0);      // constrained_intra_pred_flag
    bw.WriteBit(0);      // redundant_pic_cnt_present_flag
    bw.WriteRbspTrailingBits();
    AppendAnnexBNal(dst, 0x68, bw.Bytes());
}

// Optional Media Foundation H.264 encoder for realistic inter-frame P+IDR test streams
// on Windows 10/11 desktops (falls back cleanly to pure-C++ I_PCM on Server runners).
class SyntheticMfH264Encoder {
public:
    struct EncodedUnit {
        std::vector<uint8_t> annexb;
        int64_t pts_us = 0;
        bool is_keyframe = false;
    };

    bool Initialize(uint32_t width, uint32_t height, uint32_t fps) {
        width_ = width;
        height_ = height;
        fps_ = fps > 0 ? fps : 60;

        HRESULT hr = CoCreateInstance(
            CLSID_CMSH264EncoderMFT, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&mft_));
        if (FAILED(hr) || !mft_) {
            return false;
        }

        // Request low-latency encoding (reduces internal lookahead buffering from ~16 frames to 0-1).
        Microsoft::WRL::ComPtr<IMFAttributes> attrs;
        if (SUCCEEDED(mft_->GetAttributes(&attrs)) && attrs) {
            attrs->SetUINT32(MF_LOW_LATENCY, TRUE);
        }
        // Standard CODECAPI_AVLowLatencyMode GUID without requiring INITGUID linkage.
        static constexpr GUID kCodecApiLowLatencyMode = {
            0x9c27891a, 0xed7a, 0x40e1, {0x88, 0xe8, 0xb2, 0x27, 0x27, 0xa0, 0x24, 0xee}};
        Microsoft::WRL::ComPtr<ICodecAPI> codec_api;
        if (SUCCEEDED(mft_.As(&codec_api)) && codec_api) {
            VARIANT vt{};
            vt.vt = VT_BOOL;
            vt.boolVal = VARIANT_TRUE;
            codec_api->SetValue(&kCodecApiLowLatencyMode, &vt);
        }

        Microsoft::WRL::ComPtr<IMFMediaType> out_type;
        if (FAILED(MFCreateMediaType(&out_type)) || !out_type) {
            return false;
        }
        out_type->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video);
        out_type->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_H264);
        out_type->SetUINT32(MF_MT_AVG_BITRATE, 4000000);
        out_type->SetUINT32(MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive);
        MFSetAttributeSize(out_type.Get(), MF_MT_FRAME_SIZE, width_, height_);
        MFSetAttributeRatio(out_type.Get(), MF_MT_FRAME_RATE, fps_, 1);
        out_type->SetUINT32(MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base);
        if (FAILED(mft_->SetOutputType(0, out_type.Get(), 0))) {
            return false;
        }

        Microsoft::WRL::ComPtr<IMFMediaType> in_type;
        if (FAILED(MFCreateMediaType(&in_type)) || !in_type) {
            return false;
        }
        in_type->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video);
        in_type->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_NV12);
        in_type->SetUINT32(MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive);
        MFSetAttributeSize(in_type.Get(), MF_MT_FRAME_SIZE, width_, height_);
        MFSetAttributeRatio(in_type.Get(), MF_MT_FRAME_RATE, fps_, 1);
        if (FAILED(mft_->SetInputType(0, in_type.Get(), 0))) {
            return false;
        }

        MFT_OUTPUT_STREAM_INFO info{};
        if (SUCCEEDED(mft_->GetOutputStreamInfo(0, &info))) {
            provides_samples_ =
                (info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES |
                                 MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES)) != 0;
            output_buf_size_ = std::max<DWORD>(info.cbSize, 256u * 1024u);
        }

        if (FAILED(mft_->ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)) ||
            FAILED(mft_->ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0))) {
            return false;
        }
        return true;
    }

    bool EncodeFrame(
        const std::vector<uint8_t>& nv12,
        int64_t pts_us,
        std::vector<EncodedUnit>& out_units) {
        out_units.clear();
        if (!mft_) {
            return false;
        }

        Microsoft::WRL::ComPtr<IMFMediaBuffer> in_buf;
        if (FAILED(MFCreateMemoryBuffer(static_cast<DWORD>(nv12.size()), &in_buf))) {
            return false;
        }
        BYTE* dst = nullptr;
        if (FAILED(in_buf->Lock(&dst, nullptr, nullptr)) || !dst) {
            return false;
        }
        std::memcpy(dst, nv12.data(), nv12.size());
        in_buf->Unlock();
        in_buf->SetCurrentLength(static_cast<DWORD>(nv12.size()));

        Microsoft::WRL::ComPtr<IMFSample> in_sample;
        if (FAILED(MFCreateSample(&in_sample))) {
            return false;
        }
        in_sample->AddBuffer(in_buf.Get());
        in_sample->SetSampleTime(pts_us * 10LL);
        in_sample->SetSampleDuration(10000000LL / static_cast<int64_t>(fps_));

        HRESULT hr = mft_->ProcessInput(0, in_sample.Get(), 0);
        if (hr == MF_E_NOTACCEPTING) {
            DrainOutputs(pts_us, out_units);
            hr = mft_->ProcessInput(0, in_sample.Get(), 0);
        }
        if (FAILED(hr)) {
            return false;
        }

        return DrainOutputs(pts_us, out_units);
    }

    void Drain(std::vector<EncodedUnit>& out_units) {
        out_units.clear();
        if (!mft_) {
            return;
        }
        mft_->ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
        mft_->ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
        DrainOutputs(0, out_units);
    }

    ~SyntheticMfH264Encoder() {
        if (mft_) {
            mft_->ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            mft_.Reset();
        }
    }

private:
    bool DrainOutputs(int64_t fallback_pts_us, std::vector<EncodedUnit>& out_units) {
        for (int guard = 0; guard < 64; ++guard) {
            MFT_OUTPUT_DATA_BUFFER out_data{};
            Microsoft::WRL::ComPtr<IMFSample> caller_sample;
            if (!provides_samples_) {
                Microsoft::WRL::ComPtr<IMFMediaBuffer> out_buf;
                if (FAILED(MFCreateSample(&caller_sample)) ||
                    FAILED(MFCreateMemoryBuffer(output_buf_size_, &out_buf))) {
                    return false;
                }
                caller_sample->AddBuffer(out_buf.Get());
                out_data.pSample = caller_sample.Get();
            }

            DWORD status = 0;
            HRESULT hr = mft_->ProcessOutput(0, 1, &out_data, &status);
            if (out_data.pEvents) {
                out_data.pEvents->Release();
            }
            if (hr == MF_E_TRANSFORM_NEED_MORE_INPUT) {
                return true;
            }
            if (FAILED(hr)) {
                return false;
            }

            Microsoft::WRL::ComPtr<IMFSample> produced;
            if (provides_samples_) {
                produced.Attach(out_data.pSample);
            } else {
                produced = caller_sample;
            }
            if (!produced) {
                continue;
            }

            EncodedUnit unit;
            LONGLONG sample_time_hns = 0;
            if (SUCCEEDED(produced->GetSampleTime(&sample_time_hns))) {
                unit.pts_us = sample_time_hns / 10LL;
            } else {
                unit.pts_us = fallback_pts_us;
            }
            UINT32 clean_point = 0;
            if (SUCCEEDED(produced->GetUINT32(MFSampleExtension_CleanPoint, &clean_point))) {
                unit.is_keyframe = (clean_point != 0);
            }

            Microsoft::WRL::ComPtr<IMFMediaBuffer> contiguous;
            if (FAILED(produced->ConvertToContiguousBuffer(&contiguous)) || !contiguous) {
                continue;
            }
            BYTE* raw = nullptr;
            DWORD cur_len = 0;
            if (SUCCEEDED(contiguous->Lock(&raw, nullptr, &cur_len)) && raw && cur_len > 0) {
                unit.annexb.assign(raw, raw + cur_len);
                contiguous->Unlock();
                out_units.push_back(std::move(unit));
            }
        }
        return true;
    }

    Microsoft::WRL::ComPtr<IMFTransform> mft_;
    uint32_t width_ = 0;
    uint32_t height_ = 0;
    uint32_t fps_ = 60;
    bool provides_samples_ = false;
    DWORD output_buf_size_ = 256u * 1024u;
};

}  // namespace

void GenerateSyntheticNv12Frame(
    uint32_t width,
    uint32_t height,
    uint32_t frame_index,
    std::vector<uint8_t>& out_nv12) {
    const uint32_t w = std::max<uint32_t>(16u, width & ~15u);
    const uint32_t h = std::max<uint32_t>(16u, height & ~15u);
    const size_t y_size = static_cast<size_t>(w) * h;
    const size_t uv_size = static_cast<size_t>(w) * (h / 2u);
    out_nv12.resize(y_size + uv_size);

    // 8 studio-range SMPTE-style bars (Y, U, V) in [16..235] / [16..240].
    static constexpr uint8_t kBarY[8] = {210, 180, 155, 130, 105, 82, 56, 32};
    static constexpr uint8_t kBarU[8] = {128,  44, 156,  72, 184, 100, 212, 128};
    static constexpr uint8_t kBarV[8] = {128, 142,  44,  58, 198, 212, 114, 128};

    const uint32_t bar_w = std::max<uint32_t>(1u, w / 8u);
    const uint32_t sweep_x = (frame_index * 11u) % w;
    const uint32_t sweep_w = std::max<uint32_t>(16u, w / 32u);
    const uint32_t footer_y = (h * 7u) / 8u;

    uint8_t* y_plane = out_nv12.data();
    uint8_t* uv_plane = y_plane + y_size;

    for (uint32_t y = 0; y < h; ++y) {
        uint8_t* y_row = y_plane + static_cast<size_t>(y) * w;
        for (uint32_t x = 0; x < w; ++x) {
            uint8_t luma = kBarY[std::min<uint32_t>(7u, x / bar_w)];
            // Moving vertical motion bar for visual cadence inspection.
            const uint32_t dist = (x >= sweep_x) ? (x - sweep_x) : (w - sweep_x + x);
            if (dist < sweep_w) {
                luma = 235;
            }
            // Binary frame-index strip along the bottom edge.
            if (y >= footer_y) {
                const uint32_t bit_idx = (x * 16u) / w;
                const bool bit_set = ((frame_index >> (15u - std::min<uint32_t>(15u, bit_idx))) & 1u) != 0;
                luma = bit_set ? 228 : 24;
            }
            y_row[x] = luma;
        }
    }

    for (uint32_t cy = 0; cy < h / 2u; ++cy) {
        uint8_t* uv_row = uv_plane + static_cast<size_t>(cy) * w;
        const bool in_footer = (cy * 2u) >= footer_y;
        for (uint32_t cx = 0; cx < w / 2u; ++cx) {
            const uint32_t x = cx * 2u;
            const uint32_t dist = (x >= sweep_x) ? (x - sweep_x) : (w - sweep_x + x);
            if (in_footer || dist < sweep_w) {
                uv_row[cx * 2u + 0u] = 128;
                uv_row[cx * 2u + 1u] = 128;
            } else {
                const uint32_t bar = std::min<uint32_t>(7u, x / bar_w);
                uv_row[cx * 2u + 0u] = kBarU[bar];
                uv_row[cx * 2u + 1u] = kBarV[bar];
            }
        }
    }
}

bool EncodeSyntheticH264IpcmAccessUnit(
    const uint8_t* nv12_data,
    uint32_t width,
    uint32_t height,
    uint32_t frame_index,
    std::vector<uint8_t>& out_annexb) {
    out_annexb.clear();
    if (!nv12_data || width == 0 || height == 0 || (width % 16u) != 0 || (height % 16u) != 0) {
        return false;
    }

    const uint32_t mb_w = width / 16u;
    const uint32_t mb_h = height / 16u;
    out_annexb.reserve(static_cast<size_t>(width) * height * 3u / 2u + 1024u);

    AppendSpsNal(out_annexb, width, height);
    AppendPpsNal(out_annexb);

    // IDR I-slice with I_PCM macroblocks (ITU-T H.264 Table 7-11: mb_type = 25).
    BitWriter bw;
    bw.WriteUe(0);                  // first_mb_in_slice
    bw.WriteUe(7);                  // slice_type = 7 (I slice)
    bw.WriteUe(0);                  // pic_parameter_set_id
    bw.WriteBits(0, 4);             // frame_num = 0 (required for IDR)
    bw.WriteUe(frame_index & 1u);   // idr_pic_id alternates 0/1
    bw.WriteBit(0);                 // no_output_of_prior_pics_flag
    bw.WriteBit(0);                 // long_term_reference_flag
    bw.WriteSe(0);                  // slice_qp_delta

    const uint8_t* y_plane = nv12_data;
    const uint8_t* uv_plane = nv12_data + static_cast<size_t>(width) * height;

    for (uint32_t mby = 0; mby < mb_h; ++mby) {
        for (uint32_t mbx = 0; mbx < mb_w; ++mbx) {
            bw.WriteUe(25);  // I_PCM
            bw.AlignZeroToByte();

            // 16x16 luma samples
            for (uint32_t r = 0; r < 16u; ++r) {
                const uint8_t* row = y_plane + static_cast<size_t>(mby * 16u + r) * width + mbx * 16u;
                for (uint32_t c = 0; c < 16u; ++c) {
                    const uint8_t v = std::clamp<uint8_t>(row[c], 16, 235);
                    bw.WriteByteAligned(v);
                }
            }
            // 8x8 Cb (U) samples
            for (uint32_t r = 0; r < 8u; ++r) {
                const uint8_t* uv_row = uv_plane + static_cast<size_t>(mby * 8u + r) * width + mbx * 16u;
                for (uint32_t c = 0; c < 8u; ++c) {
                    const uint8_t u = std::clamp<uint8_t>(uv_row[c * 2u], 16, 240);
                    bw.WriteByteAligned(u);
                }
            }
            // 8x8 Cr (V) samples
            for (uint32_t r = 0; r < 8u; ++r) {
                const uint8_t* uv_row = uv_plane + static_cast<size_t>(mby * 8u + r) * width + mbx * 16u;
                for (uint32_t c = 0; c < 8u; ++c) {
                    const uint8_t v = std::clamp<uint8_t>(uv_row[c * 2u + 1u], 16, 240);
                    bw.WriteByteAligned(v);
                }
            }
        }
    }

    bw.WriteRbspTrailingBits();
    AppendAnnexBNal(out_annexb, 0x65, bw.Bytes());
    return true;
}

AudioPacket GenerateSyntheticAudioPacket(
    uint32_t sample_rate,
    AudioSampleFormat format,
    uint64_t start_frame_index,
    uint32_t frame_count,
    uint64_t sequence,
    uint64_t total_stream_frames) {
    AudioPacket pkt;
    pkt.frame_count = frame_count;
    pkt.sequence = sequence;
    pkt.pts_us = static_cast<int64_t>((start_frame_index * 1000000ULL) / sample_rate);

    std::vector<float> stereo(static_cast<size_t>(frame_count) * 2u, 0.0f);
    constexpr double kAmp = 0.125;  // ~ -18 dBFS, safe and gentle for desktop playback
    const uint64_t fade_frames = std::max<uint64_t>(1, sample_rate / 40u);  // 25 ms fade in/out

    for (uint32_t i = 0; i < frame_count; ++i) {
        const uint64_t n = start_frame_index + i;
        const double t = static_cast<double>(n) / static_cast<double>(sample_rate);
        double env = 1.0;
        if (n < fade_frames) {
            env = static_cast<double>(n) / static_cast<double>(fade_frames);
        } else if (total_stream_frames > fade_frames && n + fade_frames > total_stream_frames) {
            const uint64_t rem = (n < total_stream_frames) ? (total_stream_frames - n) : 0;
            env = static_cast<double>(rem) / static_cast<double>(fade_frames);
        }

        // Subtle 40 ms 880 Hz marker at each 1-second boundary for audible glitch detection.
        const uint64_t mod_sec = n % sample_rate;
        const bool is_marker = (mod_sec < (sample_rate / 25u));
        const double freq_l = is_marker ? 880.0 : 440.0;
        const double freq_r = is_marker ? 880.0 : 554.3652619537442;  // C#5

        stereo[static_cast<size_t>(i) * 2u + 0u] = static_cast<float>(kAmp * env * std::sin(kTwoPi * freq_l * t));
        stereo[static_cast<size_t>(i) * 2u + 1u] = static_cast<float>(kAmp * env * std::sin(kTwoPi * freq_r * t));
    }

    EncodeFloatStereoToPcm(stereo.data(), frame_count, format, pkt.pcm_bytes);
    return pkt;
}

SyntheticTransportSource::SyntheticTransportSource(const SyntheticTestConfig& cfg) : config_(cfg) {
    config_.width = std::max<uint32_t>(16u, config_.width & ~15u);
    config_.height = std::max<uint32_t>(16u, config_.height & ~15u);
    if (config_.fps == 0) {
        config_.fps = 60;
    }
    if (config_.duration_seconds <= 0.1) {
        config_.duration_seconds = 1.0;
    }
}

SyntheticTransportSource::~SyntheticTransportSource() {
    Stop();
}

bool SyntheticTransportSource::Start(ITransportConsumer& consumer) {
    Stop();
    running_.store(true, std::memory_order_release);
    video_done_.store(false, std::memory_order_release);
    audio_done_.store(false, std::memory_order_release);
    keyframe_requested_.store(false, std::memory_order_release);

    video_thread_ = std::thread(&SyntheticTransportSource::VideoProducerThread, this, &consumer);
    audio_thread_ = std::thread(&SyntheticTransportSource::AudioProducerThread, this, &consumer);
    return true;
}

void SyntheticTransportSource::Stop() {
    running_.store(false, std::memory_order_release);
    if (video_thread_.joinable()) {
        video_thread_.join();
    }
    if (audio_thread_.joinable()) {
        audio_thread_.join();
    }
}

void SyntheticTransportSource::RequestKeyframe(const std::string& /*reason*/) {
    keyframe_requested_.store(true, std::memory_order_release);
}

bool SyntheticTransportSource::IsFinished() const {
    return video_done_.load(std::memory_order_acquire) && audio_done_.load(std::memory_order_acquire);
}

void SyntheticTransportSource::VideoProducerThread(ITransportConsumer* consumer) {
    const HRESULT com_hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);

    SyntheticMfH264Encoder mf_encoder;
    bool use_mf = false;
    if (config_.encoder_mode != SyntheticEncoderMode::ForcePureCppIpcm) {
        use_mf = mf_encoder.Initialize(config_.width, config_.height, config_.fps);
    }
    if (config_.encoder_mode == SyntheticEncoderMode::ForceMfEncoder && !use_mf) {
        active_encoder_name_ = "MF H.264 Encoder unavailable (fell back to pure-C++ I_PCM)";
    } else if (use_mf) {
        active_encoder_name_ = "Media Foundation H.264 Encoder MFT";
    } else {
        active_encoder_name_ = "Pure-C++ H.264 Baseline I_PCM Annex-B";
    }

    const uint32_t total_frames = std::max<uint32_t>(
        1u, static_cast<uint32_t>(std::llround(config_.duration_seconds * static_cast<double>(config_.fps))));
    const int64_t frame_interval_us = 1000000LL / static_cast<int64_t>(config_.fps);
    const int64_t start_wall_us = NowMonotonicUs();

    source_video_frames_generated_.store(0, std::memory_order_relaxed);
    video_access_units_emitted_.store(0, std::memory_order_relaxed);
    encoder_drained_frames_.store(0, std::memory_order_relaxed);

    uint64_t emitted_seq = 0;
    std::vector<uint8_t> nv12;
    std::vector<SyntheticMfH264Encoder::EncodedUnit> mf_units;

    for (uint32_t i = 0; i < total_frames && running_.load(std::memory_order_acquire); ++i) {
        const int64_t pts_us = static_cast<int64_t>(i) * frame_interval_us;

        if (config_.pace_realtime) {
            const int64_t target_wall_us = start_wall_us + pts_us;
            while (running_.load(std::memory_order_acquire)) {
                const int64_t now_us = NowMonotonicUs();
                const int64_t diff = target_wall_us - now_us;
                if (diff <= 500) {
                    break;
                }
                Sleep(diff > 2000 ? static_cast<DWORD>((diff - 1000) / 1000) : 1);
            }
            if (!running_.load(std::memory_order_acquire)) {
                break;
            }
        }

        GenerateSyntheticNv12Frame(config_.width, config_.height, i, nv12);
        source_video_frames_generated_.fetch_add(1, std::memory_order_relaxed);

        if (use_mf) {
            mf_units.clear();
            if (!mf_encoder.EncodeFrame(nv12, pts_us, mf_units)) {
                use_mf = false;
                active_encoder_name_ = "Pure-C++ H.264 Baseline I_PCM Annex-B (MF runtime fallback)";
            } else {
                for (auto& u : mf_units) {
                    if (u.annexb.empty()) continue;
                    VideoAccessUnit au;
                    au.annexb_data = std::move(u.annexb);
                    au.pts_us = u.pts_us;
                    au.dts_us = u.pts_us;
                    au.capture_wall_us = NowMonotonicUs();
                    au.sequence = emitted_seq++;
                    au.is_keyframe = u.is_keyframe;
                    au.is_discontinuity = (au.sequence == 0);
                    consumer->SubmitVideoAccessUnit(std::move(au));
                    video_access_units_emitted_.fetch_add(1, std::memory_order_relaxed);
                }
            }
        }

        if (!use_mf) {
            VideoAccessUnit au;
            if (EncodeSyntheticH264IpcmAccessUnit(
                    nv12.data(), config_.width, config_.height, i, au.annexb_data) &&
                !au.annexb_data.empty()) {
                au.pts_us = pts_us;
                au.dts_us = pts_us;
                au.capture_wall_us = NowMonotonicUs();
                au.sequence = emitted_seq++;
                au.is_keyframe = true;
                au.is_discontinuity = (au.sequence == 0);
                consumer->SubmitVideoAccessUnit(std::move(au));
                video_access_units_emitted_.fetch_add(1, std::memory_order_relaxed);
            }
        }
    }

    // Drain any frames held inside MF H.264 encoder lookahead/reorder buffer so
    // emitted access units match total generated source frames.
    if (use_mf && running_.load(std::memory_order_acquire)) {
        mf_units.clear();
        mf_encoder.Drain(mf_units);
        for (auto& u : mf_units) {
            if (u.annexb.empty()) continue;
            VideoAccessUnit au;
            au.annexb_data = std::move(u.annexb);
            au.pts_us = u.pts_us;
            au.dts_us = u.pts_us;
            au.capture_wall_us = NowMonotonicUs();
            au.sequence = emitted_seq++;
            au.is_keyframe = u.is_keyframe;
            au.is_discontinuity = (au.sequence == 0);
            consumer->SubmitVideoAccessUnit(std::move(au));
            video_access_units_emitted_.fetch_add(1, std::memory_order_relaxed);
            encoder_drained_frames_.fetch_add(1, std::memory_order_relaxed);
            if (config_.pace_realtime && mf_units.size() > 1) {
                Sleep(4);  // Avoid bursting past bounded encoded video queue during EOS drain
            }
        }
    }

    consumer->NotifyVideoEndOfStream(source_video_frames_generated_.load(std::memory_order_relaxed));

    if (SUCCEEDED(com_hr)) {
        CoUninitialize();
    }
    video_done_.store(true, std::memory_order_release);
}

void SyntheticTransportSource::AudioProducerThread(ITransportConsumer* consumer) {
    const uint64_t total_frames = static_cast<uint64_t>(
        std::llround(config_.duration_seconds * static_cast<double>(config_.audio_sample_rate)));
    const uint32_t packet_frames = config_.audio_sample_rate / 100u;  // 10 ms packets (480 @ 48k, 441 @ 44.1k)
    const int64_t start_wall_us = NowMonotonicUs();

    uint64_t produced_frames = 0;
    uint64_t seq = 0;
    while (produced_frames < total_frames && running_.load(std::memory_order_acquire)) {
        const uint32_t chunk = static_cast<uint32_t>(
            std::min<uint64_t>(packet_frames, total_frames - produced_frames));
        AudioPacket pkt = GenerateSyntheticAudioPacket(
            config_.audio_sample_rate, config_.audio_format, produced_frames, chunk, seq, total_frames);
        pkt.is_discontinuity = (seq == 0);

        if (config_.pace_realtime && seq >= 2) {
            // Keep ~20 ms lookahead ahead of real time so shared WASAPI prebuffer stays healthy.
            const int64_t target_wall_us = start_wall_us + pkt.pts_us - 20000;
            while (running_.load(std::memory_order_acquire)) {
                const int64_t diff = target_wall_us - NowMonotonicUs();
                if (diff <= 500) {
                    break;
                }
                Sleep(diff > 2000 ? static_cast<DWORD>((diff - 1000) / 1000) : 1);
            }
            if (!running_.load(std::memory_order_acquire)) {
                break;
            }
        }

        consumer->SubmitAudioPacket(std::move(pkt));
        produced_frames += chunk;
        ++seq;
    }

    consumer->NotifyAudioEndOfStream();
    audio_done_.store(true, std::memory_order_release);
}

}  // namespace tailremote::viewer
