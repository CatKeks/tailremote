// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// Direct3D 11 renderer supporting both zero-copy GPU NV12 (ID3D11VideoProcessor)
// and CPU NV12 fallback rendering, in Win32 HWND swapchain or headless offscreen mode.

#pragma once

#include "mf_h264_decoder.h"

#include <windows.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <wrl/client.h>

#include <cstdint>
#include <mutex>
#include <string>
#include <vector>

namespace tailremote::viewer {

struct RendererInfo {
    std::string gpu_adapter;
    bool is_warp_adapter = false;
    bool is_headless = false;
    bool has_video_processor = false;
};

class D3D11Renderer {
public:
    D3D11Renderer() = default;
    ~D3D11Renderer();

    D3D11Renderer(const D3D11Renderer&) = delete;
    D3D11Renderer& operator=(const D3D11Renderer&) = delete;

    // Pass hwnd != nullptr for interactive Win32 swapchain rendering, or hwnd == nullptr
    // for headless offscreen D3D11 rendering (e.g. CI smoke tests).
    bool Initialize(HWND hwnd, uint32_t width, uint32_t height, bool force_warp = false);
    void Shutdown();

    bool Resize(uint32_t width, uint32_t height);

    // Renders a decoded frame (GPU NV12 texture or CPU NV12 buffer) and presents (if windowed).
    // Returns render+present duration in microseconds via `out_render_us`.
    bool RenderFrame(const DecodedVideoFrame& frame, double& out_render_us);

    ID3D11Device* Device() const { return device_.Get(); }
    ID3D11DeviceContext* Context() const { return context_.Get(); }
    RendererInfo Info() const { return info_; }

private:
    bool CreateDevice(bool force_warp);
    bool CreateRenderTarget(HWND hwnd, uint32_t width, uint32_t height);
    bool EnsureVideoProcessor(uint32_t src_w, uint32_t src_h, uint32_t dst_w, uint32_t dst_h);
    bool RenderViaVideoProcessor(
        ID3D11Texture2D* src_nv12,
        UINT src_subresource,
        uint32_t src_w,
        uint32_t src_h,
        ID3D11Texture2D* dst_bgra);
    bool RenderCpuNv12ToTarget(const DecodedVideoFrame& frame, ID3D11Texture2D* dst_bgra);
    bool CopyGpuNv12ToCpuFallback(const DecodedVideoFrame& frame, std::vector<uint8_t>& out_nv12);

    std::mutex mutex_;
    HWND hwnd_ = nullptr;
    uint32_t target_width_ = 0;
    uint32_t target_height_ = 0;
    RendererInfo info_;

    Microsoft::WRL::ComPtr<ID3D11Device> device_;
    Microsoft::WRL::ComPtr<ID3D11DeviceContext> context_;
    Microsoft::WRL::ComPtr<IDXGISwapChain1> swap_chain_;
    Microsoft::WRL::ComPtr<ID3D11Texture2D> offscreen_target_;
    Microsoft::WRL::ComPtr<ID3D11Texture2D> upload_bgra_tex_;

    Microsoft::WRL::ComPtr<ID3D11VideoDevice> video_device_;
    Microsoft::WRL::ComPtr<ID3D11VideoContext> video_context_;
    Microsoft::WRL::ComPtr<ID3D11VideoProcessorEnumerator> vp_enum_;
    Microsoft::WRL::ComPtr<ID3D11VideoProcessor> vp_;
    uint32_t vp_src_w_ = 0;
    uint32_t vp_src_h_ = 0;
    uint32_t vp_dst_w_ = 0;
    uint32_t vp_dst_h_ = 0;

    std::vector<uint8_t> cpu_bgra_scratch_;
    bool initialized_ = false;
};

}  // namespace tailremote::viewer
