// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// Media Foundation H.264 decoder with D3D11 hardware path (IMFDXGIDeviceManager)
// and automatic software CPU NV12 fallback.

#pragma once

#include "tailremote_viewer/transport_api.h"

#include <windows.h>
#include <d3d11.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mftransform.h>
#include <wrl/client.h>

#include <cstdint>
#include <string>
#include <vector>

namespace tailremote::viewer {

struct DecodedVideoFrame {
    uint32_t width = 0;
    uint32_t height = 0;
    int64_t pts_us = 0;
    uint64_t sequence = 0;
    double decode_duration_us = 0.0;
    bool is_gpu_texture = false;

    // Hardware D3D11 path: NV12 texture (preferred: single-slice copy owned by frame;
    // fallback: MFT sample kept alive alongside texture + subresource index).
    Microsoft::WRL::ComPtr<ID3D11Texture2D> gpu_texture;
    UINT gpu_subresource = 0;
    Microsoft::WRL::ComPtr<IMFSample> sample_ref;

    // Software CPU fallback path: tightly packed NV12 (Y: width*height, UV: width*(height/2)).
    std::vector<uint8_t> nv12_cpu_data;
};

struct DecoderStatusInfo {
    ActiveDecodePath active_path = ActiveDecodePath::None;
    bool fallback_occurred = false;
    std::string fallback_reason;
    std::string decoder_name;
};

class MfH264Decoder {
public:
    MfH264Decoder() = default;
    ~MfH264Decoder();

    MfH264Decoder(const MfH264Decoder&) = delete;
    MfH264Decoder& operator=(const MfH264Decoder&) = delete;

    // Initializes the decoder. If `d3d_device` is non-null and `config.decode_preference`
    // allows hardware acceleration, attempts IMFDXGIDeviceManager hardware acceleration first
    // and cleanly falls back to CPU software decode if unavailable.
    bool Initialize(
        const VideoStreamConfig& config,
        ID3D11Device* d3d_device,
        ID3D11DeviceContext* d3d_context);

    void Shutdown();

    // Feeds one Annex-B H.264 access unit and appends 0..N decoded frames into `out_frames`.
    // Returns false only on unrecoverable decode failure after fallback attempt.
    bool DecodeAccessUnit(const VideoAccessUnit& unit, std::vector<DecodedVideoFrame>& out_frames);

    // Drains any buffered frames at end of stream.
    void Drain(std::vector<DecodedVideoFrame>& out_frames);

    DecoderStatusInfo Status() const { return status_; }

private:
    bool CreateMftInstance(bool enable_d3d11);
    bool ConfigureInputType();
    bool ConfigureOutputType();
    bool DrainAvailableOutputs(
        int64_t fallback_pts_us,
        uint64_t fallback_seq,
        int64_t decode_start_us,
        std::vector<DecodedVideoFrame>& out_frames,
        bool& need_sw_fallback);
    bool ExtractFrameFromSample(
        IMFSample* sample,
        int64_t fallback_pts_us,
        uint64_t fallback_seq,
        double decode_duration_us,
        DecodedVideoFrame& out_frame);
    bool SwitchToSoftwareFallback(const std::string& reason);

    VideoStreamConfig config_{};
    Microsoft::WRL::ComPtr<ID3D11Device> d3d_device_;
    Microsoft::WRL::ComPtr<ID3D11DeviceContext> d3d_context_;
    Microsoft::WRL::ComPtr<IMFDXGIDeviceManager> dxgi_manager_;
    UINT dxgi_reset_token_ = 0;

    Microsoft::WRL::ComPtr<IMFTransform> mft_;
    bool d3d_manager_attached_ = false;
    bool output_provides_samples_ = false;
    DWORD output_sample_size_ = 0;
    uint32_t output_width_ = 0;
    uint32_t output_height_ = 0;
    int32_t output_default_stride_ = 0;

    DecoderStatusInfo status_;
    bool initialized_ = false;
};

}  // namespace tailremote::viewer
