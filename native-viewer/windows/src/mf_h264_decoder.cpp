// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

#include "mf_h264_decoder.h"
#include "media_clock.h"

#include <mferror.h>
#include <objbase.h>
#include <wmcodecdsp.h>

#include <algorithm>
#include <cstring>
#include <sstream>

namespace tailremote::viewer {

namespace {

std::string HResultHex(HRESULT hr) {
    std::ostringstream os;
    os << "0x" << std::hex << std::uppercase << static_cast<uint32_t>(hr);
    return os.str();
}

std::string WideToUtf8(const wchar_t* wide) {
    if (!wide || !*wide) {
        return {};
    }
    const int needed = WideCharToMultiByte(CP_UTF8, 0, wide, -1, nullptr, 0, nullptr, nullptr);
    if (needed <= 1) {
        return {};
    }
    std::string out(static_cast<size_t>(needed - 1), '\0');
    WideCharToMultiByte(CP_UTF8, 0, wide, -1, out.data(), needed, nullptr, nullptr);
    return out;
}

}  // namespace

MfH264Decoder::~MfH264Decoder() {
    Shutdown();
}

bool MfH264Decoder::Initialize(
    const VideoStreamConfig& config,
    ID3D11Device* d3d_device,
    ID3D11DeviceContext* d3d_context) {
    Shutdown();

    config_ = config;
    output_width_ = config.width;
    output_height_ = config.height;
    d3d_device_ = d3d_device;
    d3d_context_ = d3d_context;
    status_ = DecoderStatusInfo{};

    const bool want_hw =
        (config.decode_preference == DecodePreference::AutoHardwareThenSoftware) &&
        (d3d_device_ != nullptr);

    if (want_hw) {
        HRESULT hr = MFCreateDXGIDeviceManager(&dxgi_reset_token_, &dxgi_manager_);
        if (SUCCEEDED(hr) && dxgi_manager_) {
            hr = dxgi_manager_->ResetDevice(d3d_device_.Get(), dxgi_reset_token_);
            if (FAILED(hr)) {
                dxgi_manager_.Reset();
                status_.fallback_occurred = true;
                status_.fallback_reason = "IMFDXGIDeviceManager::ResetDevice failed (" + HResultHex(hr) + ")";
            }
        } else {
            dxgi_manager_.Reset();
            status_.fallback_occurred = true;
            status_.fallback_reason = "MFCreateDXGIDeviceManager failed (" + HResultHex(hr) + ")";
        }
    } else if (config.decode_preference == DecodePreference::ForceSoftware) {
        status_.fallback_reason = "Software decode explicitly requested";
    } else {
        status_.fallback_occurred = true;
        status_.fallback_reason = "No D3D11 device supplied for hardware decode";
    }

    const bool try_hw = want_hw && (dxgi_manager_ != nullptr);
    if (try_hw) {
        if (CreateMftInstance(true)) {
            initialized_ = true;
            return true;
        }
        status_.fallback_occurred = true;
        if (status_.fallback_reason.empty()) {
            status_.fallback_reason = "Hardware D3D11 MFT initialization failed; falling back to software CPU decode";
        }
    }

    if (CreateMftInstance(false)) {
        status_.active_path = ActiveDecodePath::SoftwareCpuFallback;
        initialized_ = true;
        return true;
    }

    status_.active_path = ActiveDecodePath::Unavailable;
    if (status_.fallback_reason.empty()) {
        status_.fallback_reason = "Media Foundation H.264 decoder MFT unavailable on this OS image";
    }
    return false;
}

void MfH264Decoder::Shutdown() {
    if (mft_) {
        mft_->ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
        mft_->ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
        mft_.Reset();
    }
    dxgi_manager_.Reset();
    d3d_context_.Reset();
    d3d_device_.Reset();
    d3d_manager_attached_ = false;
    output_provides_samples_ = false;
    output_sample_size_ = 0;
    initialized_ = false;
}

bool MfH264Decoder::CreateMftInstance(bool enable_d3d11) {
    mft_.Reset();
    d3d_manager_attached_ = false;

    // 1. Prefer Microsoft inbox synchronous H.264 Video Decoder MFT, which supports both
    //    D3D11 DXVA hardware acceleration (via MFT_MESSAGE_SET_D3D_MANAGER) and CPU fallback.
    HRESULT hr = CoCreateInstance(
        CLSID_CMSH264DecoderMFT, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&mft_));
    if (SUCCEEDED(hr) && mft_) {
        status_.decoder_name = "Microsoft H264 Video Decoder MFT";
    } else {
        // 2. Enumerate any registered synchronous H.264 decoder MFT.
        MFT_REGISTER_TYPE_INFO in_info{MFMediaType_Video, MFVideoFormat_H264};
        MFT_REGISTER_TYPE_INFO out_info{MFMediaType_Video, MFVideoFormat_NV12};
        IMFActivate** activates = nullptr;
        UINT32 count = 0;
        hr = MFTEnumEx(
            MFT_CATEGORY_VIDEO_DECODER,
            MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_LOCALMFT | MFT_ENUM_FLAG_SORTANDFILTER,
            &in_info,
            &out_info,
            &activates,
            &count);
        if (FAILED(hr) || count == 0 || !activates) {
            status_.fallback_reason = "No synchronous Media Foundation H.264 decoder MFT found (" + HResultHex(hr) + ")";
            return false;
        }

        for (UINT32 i = 0; i < count; ++i) {
            if (!mft_) {
                if (SUCCEEDED(activates[i]->ActivateObject(IID_PPV_ARGS(&mft_))) && mft_) {
                    wchar_t* friendly = nullptr;
                    UINT32 len = 0;
                    if (SUCCEEDED(activates[i]->GetAllocatedString(MFT_FRIENDLY_NAME_Attribute, &friendly, &len)) &&
                        friendly) {
                        status_.decoder_name = WideToUtf8(friendly);
                        CoTaskMemFree(friendly);
                    } else {
                        status_.decoder_name = "MF H.264 Decoder MFT";
                    }
                }
            }
            activates[i]->Release();
        }
        CoTaskMemFree(activates);
        if (!mft_) {
            return false;
        }
    }

    Microsoft::WRL::ComPtr<IMFAttributes> attrs;
    if (SUCCEEDED(mft_->GetAttributes(&attrs)) && attrs) {
        attrs->SetUINT32(MF_LOW_LATENCY, TRUE);
        const UINT32 d3d11_aware = MFGetAttributeUINT32(attrs.Get(), MF_SA_D3D11_AWARE, 0);
        if (enable_d3d11) {
            if (d3d11_aware == 0 || !dxgi_manager_) {
                status_.fallback_occurred = true;
                status_.fallback_reason = "Decoder MFT reports MF_SA_D3D11_AWARE=0";
                mft_.Reset();
                return false;
            }
            hr = mft_->ProcessMessage(
                MFT_MESSAGE_SET_D3D_MANAGER,
                reinterpret_cast<ULONG_PTR>(dxgi_manager_.Get()));
            if (FAILED(hr)) {
                status_.fallback_occurred = true;
                status_.fallback_reason = "MFT_MESSAGE_SET_D3D_MANAGER failed (" + HResultHex(hr) + ")";
                mft_.Reset();
                return false;
            }
            d3d_manager_attached_ = true;
        } else {
            // Explicitly ensure CPU path without D3D manager.
            mft_->ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, 0);
            d3d_manager_attached_ = false;
        }
    } else if (enable_d3d11) {
        status_.fallback_occurred = true;
        status_.fallback_reason = "Decoder MFT GetAttributes failed";
        mft_.Reset();
        return false;
    }

    if (!ConfigureInputType() || !ConfigureOutputType()) {
        mft_.Reset();
        return false;
    }

    hr = mft_->ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
    if (FAILED(hr)) {
        mft_.Reset();
        return false;
    }
    hr = mft_->ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
    if (FAILED(hr)) {
        mft_.Reset();
        return false;
    }

    status_.active_path =
        d3d_manager_attached_ ? ActiveDecodePath::HardwareD3D11 : ActiveDecodePath::SoftwareCpuFallback;
    return true;
}

bool MfH264Decoder::ConfigureInputType() {
    Microsoft::WRL::ComPtr<IMFMediaType> in_type;
    HRESULT hr = MFCreateMediaType(&in_type);
    if (FAILED(hr) || !in_type) {
        return false;
    }
    in_type->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video);
    in_type->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_H264);
    in_type->SetUINT32(MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive);
    MFSetAttributeSize(in_type.Get(), MF_MT_FRAME_SIZE, config_.width, config_.height);
    MFSetAttributeRatio(in_type.Get(), MF_MT_FRAME_RATE, config_.fps_num, config_.fps_den);
    hr = mft_->SetInputType(0, in_type.Get(), 0);
    return SUCCEEDED(hr);
}

bool MfH264Decoder::ConfigureOutputType() {
    for (DWORD idx = 0;; ++idx) {
        Microsoft::WRL::ComPtr<IMFMediaType> candidate;
        HRESULT hr = mft_->GetOutputAvailableType(0, idx, &candidate);
        if (hr == MF_E_NO_MORE_TYPES || FAILED(hr) || !candidate) {
            break;
        }
        GUID subtype{};
        if (SUCCEEDED(candidate->GetGUID(MF_MT_SUBTYPE, &subtype)) && subtype == MFVideoFormat_NV12) {
            hr = mft_->SetOutputType(0, candidate.Get(), 0);
            if (SUCCEEDED(hr)) {
                UINT32 w = 0, h = 0;
                if (SUCCEEDED(MFGetAttributeSize(candidate.Get(), MF_MT_FRAME_SIZE, &w, &h)) && w > 0 && h > 0) {
                    output_width_ = w;
                    output_height_ = h;
                }
                UINT32 stride_u32 = 0;
                if (SUCCEEDED(candidate->GetUINT32(MF_MT_DEFAULT_STRIDE, &stride_u32))) {
                    output_default_stride_ = static_cast<int32_t>(stride_u32);
                } else {
                    output_default_stride_ = static_cast<int32_t>(output_width_);
                }

                MFT_OUTPUT_STREAM_INFO stream_info{};
                if (SUCCEEDED(mft_->GetOutputStreamInfo(0, &stream_info))) {
                    output_provides_samples_ =
                        (stream_info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES |
                                                MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES)) != 0;
                    output_sample_size_ = stream_info.cbSize;
                }
                return true;
            }
        }
    }
    return false;
}

bool MfH264Decoder::SwitchToSoftwareFallback(const std::string& reason) {
    status_.fallback_occurred = true;
    status_.fallback_reason = reason;
    if (mft_) {
        mft_->ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
        mft_.Reset();
    }
    if (!CreateMftInstance(false)) {
        status_.active_path = ActiveDecodePath::Unavailable;
        initialized_ = false;
        return false;
    }
    status_.active_path = ActiveDecodePath::SoftwareCpuFallback;
    return true;
}

bool MfH264Decoder::DecodeAccessUnit(const VideoAccessUnit& unit, std::vector<DecodedVideoFrame>& out_frames) {
    if (!initialized_ || !mft_ || unit.annexb_data.empty()) {
        return false;
    }

    const int64_t start_us = NowMonotonicUs();

    Microsoft::WRL::ComPtr<IMFSample> sample;
    Microsoft::WRL::ComPtr<IMFMediaBuffer> buffer;
    HRESULT hr = MFCreateMemoryBuffer(static_cast<DWORD>(unit.annexb_data.size()), &buffer);
    if (FAILED(hr) || !buffer) {
        return false;
    }
    BYTE* dst = nullptr;
    hr = buffer->Lock(&dst, nullptr, nullptr);
    if (FAILED(hr) || !dst) {
        return false;
    }
    std::memcpy(dst, unit.annexb_data.data(), unit.annexb_data.size());
    buffer->Unlock();
    buffer->SetCurrentLength(static_cast<DWORD>(unit.annexb_data.size()));

    hr = MFCreateSample(&sample);
    if (FAILED(hr) || !sample) {
        return false;
    }
    sample->AddBuffer(buffer.Get());
    sample->SetSampleTime(unit.pts_us * 10LL);  // Convert us -> 100-ns HNS
    const int64_t frame_dur_hns =
        (config_.fps_num > 0) ? (10000000LL * static_cast<int64_t>(config_.fps_den)) / config_.fps_num : 166667LL;
    sample->SetSampleDuration(frame_dur_hns);
    if (unit.is_discontinuity) {
        sample->SetUINT32(MFSampleExtension_Discontinuity, TRUE);
    }

    hr = mft_->ProcessInput(0, sample.Get(), 0);
    if (hr == MF_E_NOTACCEPTING) {
        bool need_sw = false;
        DrainAvailableOutputs(unit.pts_us, unit.sequence, start_us, out_frames, need_sw);
        if (need_sw && d3d_manager_attached_) {
            if (!SwitchToSoftwareFallback("HW decode output error while draining; switched to software CPU")) {
                return false;
            }
        }
        hr = mft_->ProcessInput(0, sample.Get(), 0);
    }

    if (FAILED(hr)) {
        if (d3d_manager_attached_) {
            if (SwitchToSoftwareFallback("HW ProcessInput failed (" + HResultHex(hr) + "); switched to software CPU")) {
                hr = mft_->ProcessInput(0, sample.Get(), 0);
            }
        }
        if (FAILED(hr)) {
            return false;
        }
    }

    bool need_sw = false;
    const bool drained_ok = DrainAvailableOutputs(unit.pts_us, unit.sequence, start_us, out_frames, need_sw);
    if (!drained_ok && need_sw && d3d_manager_attached_) {
        if (SwitchToSoftwareFallback("HW ProcessOutput failed; switched to software CPU")) {
            if (SUCCEEDED(mft_->ProcessInput(0, sample.Get(), 0))) {
                bool second_sw = false;
                return DrainAvailableOutputs(unit.pts_us, unit.sequence, start_us, out_frames, second_sw);
            }
        }
        return false;
    }
    return drained_ok;
}

void MfH264Decoder::Drain(std::vector<DecodedVideoFrame>& out_frames) {
    if (!initialized_ || !mft_) {
        return;
    }
    mft_->ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
    bool need_sw = false;
    DrainAvailableOutputs(0, 0, NowMonotonicUs(), out_frames, need_sw);
}

bool MfH264Decoder::DrainAvailableOutputs(
    int64_t fallback_pts_us,
    uint64_t fallback_seq,
    int64_t decode_start_us,
    std::vector<DecodedVideoFrame>& out_frames,
    bool& need_sw_fallback) {
    need_sw_fallback = false;

    for (int guard = 0; guard < 16; ++guard) {
        MFT_OUTPUT_DATA_BUFFER out_buf{};
        Microsoft::WRL::ComPtr<IMFSample> caller_sample;

        if (!output_provides_samples_) {
            const DWORD alloc_size = std::max<DWORD>(
                output_sample_size_,
                static_cast<DWORD>(output_width_ * output_height_ * 3u / 2u));
            Microsoft::WRL::ComPtr<IMFMediaBuffer> mem_buf;
            if (FAILED(MFCreateSample(&caller_sample)) ||
                FAILED(MFCreateMemoryBuffer(alloc_size, &mem_buf))) {
                return false;
            }
            caller_sample->AddBuffer(mem_buf.Get());
            out_buf.pSample = caller_sample.Get();
        }

        DWORD status_flags = 0;
        HRESULT hr = mft_->ProcessOutput(0, 1, &out_buf, &status_flags);
        if (out_buf.pEvents) {
            out_buf.pEvents->Release();
            out_buf.pEvents = nullptr;
        }

        if (hr == MF_E_TRANSFORM_NEED_MORE_INPUT) {
            return true;
        }
        if (hr == MF_E_TRANSFORM_STREAM_CHANGE) {
            if (!ConfigureOutputType()) {
                need_sw_fallback = d3d_manager_attached_;
                return false;
            }
            continue;
        }
        if (FAILED(hr)) {
            if (d3d_manager_attached_) {
                need_sw_fallback = true;
            }
            return false;
        }

        Microsoft::WRL::ComPtr<IMFSample> produced;
        if (output_provides_samples_) {
            produced.Attach(out_buf.pSample);
        } else {
            produced = caller_sample;
        }

        if (produced) {
            const double decode_us = static_cast<double>(NowMonotonicUs() - decode_start_us);
            DecodedVideoFrame frame;
            if (ExtractFrameFromSample(produced.Get(), fallback_pts_us, fallback_seq, decode_us, frame)) {
                out_frames.push_back(std::move(frame));
            }
        }
    }
    return true;
}

bool MfH264Decoder::ExtractFrameFromSample(
    IMFSample* sample,
    int64_t fallback_pts_us,
    uint64_t fallback_seq,
    double decode_duration_us,
    DecodedVideoFrame& out_frame) {
    if (!sample) {
        return false;
    }

    Microsoft::WRL::ComPtr<IMFMediaBuffer> buffer;
    HRESULT hr = sample->ConvertToContiguousBuffer(&buffer);
    if (FAILED(hr) || !buffer) {
        hr = sample->GetBufferByIndex(0, &buffer);
        if (FAILED(hr) || !buffer) {
            return false;
        }
    }

    LONGLONG sample_time_hns = 0;
    if (SUCCEEDED(sample->GetSampleTime(&sample_time_hns))) {
        out_frame.pts_us = sample_time_hns / 10LL;
    } else {
        out_frame.pts_us = fallback_pts_us;
    }
    out_frame.sequence = fallback_seq;
    out_frame.decode_duration_us = decode_duration_us;
    out_frame.width = output_width_;
    out_frame.height = output_height_;

    // Path A: Check for D3D11 hardware texture via IMFDXGIBuffer.
    Microsoft::WRL::ComPtr<IMFDXGIBuffer> dxgi_buffer;
    if (SUCCEEDED(buffer.As(&dxgi_buffer)) && dxgi_buffer) {
        Microsoft::WRL::ComPtr<ID3D11Texture2D> src_tex;
        UINT subresource = 0;
        if (SUCCEEDED(dxgi_buffer->GetResource(IID_PPV_ARGS(&src_tex))) &&
            SUCCEEDED(dxgi_buffer->GetSubresourceIndex(&subresource)) &&
            src_tex) {
            D3D11_TEXTURE2D_DESC src_desc{};
            src_tex->GetDesc(&src_desc);
            out_frame.width = std::min<uint32_t>(output_width_, src_desc.Width);
            out_frame.height = std::min<uint32_t>(output_height_, src_desc.Height);
            out_frame.is_gpu_texture = true;
            status_.active_path = ActiveDecodePath::HardwareD3D11;

            // Copy out of MFT's internal DXVA surface pool so the decoder never starves.
            if (d3d_device_ && d3d_context_) {
                D3D11_TEXTURE2D_DESC copy_desc{};
                copy_desc.Width = src_desc.Width;
                copy_desc.Height = src_desc.Height;
                copy_desc.MipLevels = 1;
                copy_desc.ArraySize = 1;
                copy_desc.Format = src_desc.Format;
                copy_desc.SampleDesc.Count = 1;
                copy_desc.Usage = D3D11_USAGE_DEFAULT;
                copy_desc.BindFlags = 0;
                copy_desc.CPUAccessFlags = 0;
                copy_desc.MiscFlags = 0;

                Microsoft::WRL::ComPtr<ID3D11Texture2D> owned_tex;
                if (SUCCEEDED(d3d_device_->CreateTexture2D(&copy_desc, nullptr, &owned_tex)) && owned_tex) {
                    d3d_context_->CopySubresourceRegion(
                        owned_tex.Get(), 0, 0, 0, 0, src_tex.Get(), subresource, nullptr);
                    out_frame.gpu_texture = std::move(owned_tex);
                    out_frame.gpu_subresource = 0;
                    return true;
                }
            }

            // Fallback: keep MFT sample alive while queued (bounded queue <= 3 frames).
            out_frame.gpu_texture = std::move(src_tex);
            out_frame.gpu_subresource = subresource;
            out_frame.sample_ref = sample;
            return true;
        }
    }

    // Path B: CPU NV12 memory buffer (Software fallback or MFT declined GPU surface).
    if (d3d_manager_attached_ && !status_.fallback_occurred) {
        status_.fallback_occurred = true;
        status_.fallback_reason = "MFT returned CPU buffer despite D3D11 manager (DXVA inactive on adapter)";
    }
    status_.active_path = ActiveDecodePath::SoftwareCpuFallback;
    out_frame.is_gpu_texture = false;

    const uint32_t w = output_width_;
    const uint32_t h = output_height_;
    const size_t y_size = static_cast<size_t>(w) * h;
    const size_t uv_size = static_cast<size_t>(w) * (h / 2u);
    out_frame.nv12_cpu_data.resize(y_size + uv_size);

    Microsoft::WRL::ComPtr<IMF2DBuffer> buf2d;
    if (SUCCEEDED(buffer.As(&buf2d)) && buf2d) {
        BYTE* scan0 = nullptr;
        LONG pitch = 0;
        if (FAILED(buf2d->Lock2D(&scan0, &pitch)) || !scan0) {
            return false;
        }
        const LONG abs_pitch = pitch >= 0 ? pitch : -pitch;
        const BYTE* y_src = scan0;
        for (uint32_t row = 0; row < h; ++row) {
            std::memcpy(
                out_frame.nv12_cpu_data.data() + static_cast<size_t>(row) * w,
                y_src + static_cast<ptrdiff_t>(row) * pitch,
                w);
        }
        const BYTE* uv_src = scan0 + static_cast<ptrdiff_t>(h) * abs_pitch;
        for (uint32_t row = 0; row < h / 2u; ++row) {
            std::memcpy(
                out_frame.nv12_cpu_data.data() + y_size + static_cast<size_t>(row) * w,
                uv_src + static_cast<ptrdiff_t>(row) * abs_pitch,
                w);
        }
        buf2d->Unlock2D();
        return true;
    }

    BYTE* raw = nullptr;
    DWORD cur_len = 0;
    if (FAILED(buffer->Lock(&raw, nullptr, &cur_len)) || !raw) {
        return false;
    }
    const uint32_t stride =
        (output_default_stride_ > 0 && static_cast<uint32_t>(output_default_stride_) >= w)
            ? static_cast<uint32_t>(output_default_stride_)
            : w;
    const size_t needed_bytes = static_cast<size_t>(stride) * (h + h / 2u);
    bool ok = false;
    if (cur_len >= needed_bytes) {
        for (uint32_t row = 0; row < h; ++row) {
            std::memcpy(
                out_frame.nv12_cpu_data.data() + static_cast<size_t>(row) * w,
                raw + static_cast<size_t>(row) * stride,
                w);
        }
        const BYTE* uv_src = raw + static_cast<size_t>(stride) * h;
        for (uint32_t row = 0; row < h / 2u; ++row) {
            std::memcpy(
                out_frame.nv12_cpu_data.data() + y_size + static_cast<size_t>(row) * w,
                uv_src + static_cast<size_t>(row) * stride,
                w);
        }
        ok = true;
    }
    buffer->Unlock();
    return ok;
}

}  // namespace tailremote::viewer
