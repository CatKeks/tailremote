// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

#include "d3d11_renderer.h"
#include "media_clock.h"

#include <d3d11_4.h>

#include <algorithm>
#include <cstring>

namespace tailremote::viewer {

namespace {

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

inline uint8_t ClampByte(int v) {
    if (v < 0) return 0;
    if (v > 255) return 255;
    return static_cast<uint8_t>(v);
}

RECT ComputeLetterboxRect(uint32_t src_w, uint32_t src_h, uint32_t dst_w, uint32_t dst_h) {
    RECT r{0, 0, static_cast<LONG>(dst_w), static_cast<LONG>(dst_h)};
    if (src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0) {
        return r;
    }
    const double src_aspect = static_cast<double>(src_w) / static_cast<double>(src_h);
    const double dst_aspect = static_cast<double>(dst_w) / static_cast<double>(dst_h);
    if (dst_aspect > src_aspect) {
        const uint32_t fit_w = std::max<uint32_t>(1, static_cast<uint32_t>(dst_h * src_aspect));
        const LONG x0 = static_cast<LONG>((dst_w - fit_w) / 2);
        r.left = x0;
        r.right = x0 + static_cast<LONG>(fit_w);
    } else {
        const uint32_t fit_h = std::max<uint32_t>(1, static_cast<uint32_t>(dst_w / src_aspect));
        const LONG y0 = static_cast<LONG>((dst_h - fit_h) / 2);
        r.top = y0;
        r.bottom = y0 + static_cast<LONG>(fit_h);
    }
    return r;
}

}  // namespace

D3D11Renderer::~D3D11Renderer() {
    Shutdown();
}

bool D3D11Renderer::Initialize(HWND hwnd, uint32_t width, uint32_t height, bool force_warp) {
    std::lock_guard<std::mutex> lock(mutex_);
    Shutdown();

    hwnd_ = hwnd;
    target_width_ = std::max<uint32_t>(width, 64);
    target_height_ = std::max<uint32_t>(height, 64);
    info_ = RendererInfo{};
    info_.is_headless = (hwnd == nullptr);

    if (!CreateDevice(force_warp)) {
        return false;
    }
    if (!CreateRenderTarget(hwnd, target_width_, target_height_)) {
        Shutdown();
        return false;
    }

    initialized_ = true;
    return true;
}

void D3D11Renderer::Shutdown() {
    vp_.Reset();
    vp_enum_.Reset();
    video_context_.Reset();
    video_device_.Reset();
    upload_bgra_tex_.Reset();
    offscreen_target_.Reset();
    swap_chain_.Reset();
    context_.Reset();
    device_.Reset();
    vp_src_w_ = vp_src_h_ = vp_dst_w_ = vp_dst_h_ = 0;
    initialized_ = false;
}

bool D3D11Renderer::CreateDevice(bool force_warp) {
    const D3D_FEATURE_LEVEL levels[] = {
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
    };

    auto try_create = [&](D3D_DRIVER_TYPE driver, UINT flags) -> HRESULT {
        D3D_FEATURE_LEVEL achieved{};
        return D3D11CreateDevice(
            nullptr,
            driver,
            nullptr,
            flags,
            levels,
            static_cast<UINT>(sizeof(levels) / sizeof(levels[0])),
            D3D11_SDK_VERSION,
            &device_,
            &achieved,
            &context_);
    };

    HRESULT hr = E_FAIL;
    if (!force_warp) {
        hr = try_create(D3D_DRIVER_TYPE_HARDWARE,
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT);
        if (FAILED(hr)) {
            hr = try_create(D3D_DRIVER_TYPE_HARDWARE, D3D11_CREATE_DEVICE_BGRA_SUPPORT);
        }
    }

    if (SUCCEEDED(hr) && device_ && context_) {
        info_.is_warp_adapter = false;
    } else {
        hr = try_create(D3D_DRIVER_TYPE_WARP,
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT);
        if (FAILED(hr)) {
            hr = try_create(D3D_DRIVER_TYPE_WARP, D3D11_CREATE_DEVICE_BGRA_SUPPORT);
        }
        if (FAILED(hr) || !device_ || !context_) {
            return false;
        }
        info_.is_warp_adapter = true;
    }

    Microsoft::WRL::ComPtr<ID3D11Multithread> multithread;
    if (SUCCEEDED(context_.As(&multithread)) && multithread) {
        multithread->SetMultithreadProtected(TRUE);
    }

    Microsoft::WRL::ComPtr<IDXGIDevice> dxgi_device;
    if (SUCCEEDED(device_.As(&dxgi_device)) && dxgi_device) {
        Microsoft::WRL::ComPtr<IDXGIAdapter> adapter;
        if (SUCCEEDED(dxgi_device->GetAdapter(&adapter)) && adapter) {
            DXGI_ADAPTER_DESC desc{};
            if (SUCCEEDED(adapter->GetDesc(&desc))) {
                info_.gpu_adapter = WideToUtf8(desc.Description);
                // Detect Microsoft Basic Render Driver even when opened via hardware path.
                if (desc.VendorId == 0x1414 && desc.DeviceId == 0x008C) {
                    info_.is_warp_adapter = true;
                }
            }
        }
    }

    if (SUCCEEDED(device_.As(&video_device_)) && SUCCEEDED(context_.As(&video_context_)) &&
        video_device_ && video_context_) {
        info_.has_video_processor = true;
    }

    return true;
}

bool D3D11Renderer::CreateRenderTarget(HWND hwnd, uint32_t width, uint32_t height) {
    swap_chain_.Reset();
    offscreen_target_.Reset();
    upload_bgra_tex_.Reset();

    if (hwnd) {
        Microsoft::WRL::ComPtr<IDXGIDevice> dxgi_device;
        Microsoft::WRL::ComPtr<IDXGIAdapter> adapter;
        Microsoft::WRL::ComPtr<IDXGIFactory2> factory2;
        if (FAILED(device_.As(&dxgi_device)) ||
            FAILED(dxgi_device->GetAdapter(&adapter)) ||
            FAILED(adapter->GetParent(IID_PPV_ARGS(&factory2)))) {
            return false;
        }

        DXGI_SWAP_CHAIN_DESC1 sc_desc{};
        sc_desc.Width = width;
        sc_desc.Height = height;
        sc_desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        sc_desc.Stereo = FALSE;
        sc_desc.SampleDesc.Count = 1;
        sc_desc.SampleDesc.Quality = 0;
        sc_desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
        sc_desc.BufferCount = 2;
        sc_desc.Scaling = DXGI_SCALING_STRETCH;
        sc_desc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD;
        sc_desc.AlphaMode = DXGI_ALPHA_MODE_IGNORE;

        HRESULT hr = factory2->CreateSwapChainForHwnd(
            device_.Get(), hwnd, &sc_desc, nullptr, nullptr, &swap_chain_);
        if (FAILED(hr)) {
            sc_desc.SwapEffect = DXGI_SWAP_EFFECT_DISCARD;
            sc_desc.BufferCount = 1;
            hr = factory2->CreateSwapChainForHwnd(
                device_.Get(), hwnd, &sc_desc, nullptr, nullptr, &swap_chain_);
            if (FAILED(hr)) {
                return false;
            }
        }
        factory2->MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
    } else {
        D3D11_TEXTURE2D_DESC desc{};
        desc.Width = width;
        desc.Height = height;
        desc.MipLevels = 1;
        desc.ArraySize = 1;
        desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        desc.SampleDesc.Count = 1;
        desc.Usage = D3D11_USAGE_DEFAULT;
        desc.BindFlags = D3D11_BIND_RENDER_TARGET;
        if (FAILED(device_->CreateTexture2D(&desc, nullptr, &offscreen_target_))) {
            return false;
        }
    }

    D3D11_TEXTURE2D_DESC upload_desc{};
    upload_desc.Width = width;
    upload_desc.Height = height;
    upload_desc.MipLevels = 1;
    upload_desc.ArraySize = 1;
    upload_desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    upload_desc.SampleDesc.Count = 1;
    upload_desc.Usage = D3D11_USAGE_DEFAULT;
    upload_desc.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    if (FAILED(device_->CreateTexture2D(&upload_desc, nullptr, &upload_bgra_tex_))) {
        return false;
    }

    return true;
}

bool D3D11Renderer::Resize(uint32_t width, uint32_t height) {
    std::lock_guard<std::mutex> lock(mutex_);
    if (!initialized_ || width < 16 || height < 16) {
        return false;
    }
    if (width == target_width_ && height == target_height_) {
        return true;
    }
    target_width_ = width;
    target_height_ = height;
    vp_.Reset();
    vp_enum_.Reset();
    upload_bgra_tex_.Reset();

    if (swap_chain_) {
        if (FAILED(swap_chain_->ResizeBuffers(0, width, height, DXGI_FORMAT_B8G8R8A8_UNORM, 0))) {
            return false;
        }
    } else {
        offscreen_target_.Reset();
        D3D11_TEXTURE2D_DESC desc{};
        desc.Width = width;
        desc.Height = height;
        desc.MipLevels = 1;
        desc.ArraySize = 1;
        desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        desc.SampleDesc.Count = 1;
        desc.Usage = D3D11_USAGE_DEFAULT;
        desc.BindFlags = D3D11_BIND_RENDER_TARGET;
        if (FAILED(device_->CreateTexture2D(&desc, nullptr, &offscreen_target_))) {
            return false;
        }
    }

    D3D11_TEXTURE2D_DESC upload_desc{};
    upload_desc.Width = width;
    upload_desc.Height = height;
    upload_desc.MipLevels = 1;
    upload_desc.ArraySize = 1;
    upload_desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    upload_desc.SampleDesc.Count = 1;
    upload_desc.Usage = D3D11_USAGE_DEFAULT;
    upload_desc.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    return SUCCEEDED(device_->CreateTexture2D(&upload_desc, nullptr, &upload_bgra_tex_));
}

bool D3D11Renderer::EnsureVideoProcessor(uint32_t src_w, uint32_t src_h, uint32_t dst_w, uint32_t dst_h) {
    if (!video_device_ || !video_context_) {
        return false;
    }
    if (vp_ && vp_enum_ &&
        vp_src_w_ == src_w && vp_src_h_ == src_h &&
        vp_dst_w_ == dst_w && vp_dst_h_ == dst_h) {
        return true;
    }

    vp_.Reset();
    vp_enum_.Reset();

    D3D11_VIDEO_PROCESSOR_CONTENT_DESC content{};
    content.InputFrameFormat = D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE;
    content.InputFrameRate.Numerator = 60;
    content.InputFrameRate.Denominator = 1;
    content.InputWidth = src_w;
    content.InputHeight = src_h;
    content.OutputFrameRate.Numerator = 60;
    content.OutputFrameRate.Denominator = 1;
    content.OutputWidth = dst_w;
    content.OutputHeight = dst_h;
    content.Usage = D3D11_VIDEO_USAGE_PLAYBACK_NORMAL;

    if (FAILED(video_device_->CreateVideoProcessorEnumerator(&content, &vp_enum_)) || !vp_enum_) {
        return false;
    }
    if (FAILED(video_device_->CreateVideoProcessor(vp_enum_.Get(), 0, &vp_)) || !vp_) {
        vp_enum_.Reset();
        return false;
    }

    vp_src_w_ = src_w;
    vp_src_h_ = src_h;
    vp_dst_w_ = dst_w;
    vp_dst_h_ = dst_h;
    return true;
}

bool D3D11Renderer::RenderViaVideoProcessor(
    ID3D11Texture2D* src_nv12,
    UINT src_subresource,
    uint32_t src_w,
    uint32_t src_h,
    ID3D11Texture2D* dst_bgra) {
    if (!src_nv12 || !dst_bgra || !EnsureVideoProcessor(src_w, src_h, target_width_, target_height_)) {
        return false;
    }

    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC iv_desc{};
    iv_desc.FourCC = 0;
    iv_desc.ViewDimension = D3D11_VPIV_DIMENSION_TEXTURE2D;
    iv_desc.Texture2D.MipSlice = 0;
    iv_desc.Texture2D.ArraySlice = src_subresource;

    Microsoft::WRL::ComPtr<ID3D11VideoProcessorInputView> in_view;
    if (FAILED(video_device_->CreateVideoProcessorInputView(src_nv12, vp_enum_.Get(), &iv_desc, &in_view))) {
        return false;
    }

    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC ov_desc{};
    ov_desc.ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2D;
    ov_desc.Texture2D.MipSlice = 0;

    Microsoft::WRL::ComPtr<ID3D11VideoProcessorOutputView> out_view;
    if (FAILED(video_device_->CreateVideoProcessorOutputView(dst_bgra, vp_enum_.Get(), &ov_desc, &out_view))) {
        return false;
    }

    const RECT src_rect{0, 0, static_cast<LONG>(src_w), static_cast<LONG>(src_h)};
    const RECT dst_rect = ComputeLetterboxRect(src_w, src_h, target_width_, target_height_);
    const RECT full_rect{0, 0, static_cast<LONG>(target_width_), static_cast<LONG>(target_height_)};

    D3D11_VIDEO_COLOR bg_color{};
    bg_color.RGBA.R = 0.04f;
    bg_color.RGBA.G = 0.04f;
    bg_color.RGBA.B = 0.05f;
    bg_color.RGBA.A = 1.0f;
    video_context_->VideoProcessorSetOutputBackgroundColor(vp_.Get(), FALSE, &bg_color);
    video_context_->VideoProcessorSetStreamSourceRect(vp_.Get(), 0, TRUE, &src_rect);
    video_context_->VideoProcessorSetStreamDestRect(vp_.Get(), 0, TRUE, &dst_rect);
    video_context_->VideoProcessorSetOutputTargetRect(vp_.Get(), TRUE, &full_rect);

    D3D11_VIDEO_PROCESSOR_STREAM stream{};
    stream.Enable = TRUE;
    stream.pInputSurface = in_view.Get();

    return SUCCEEDED(video_context_->VideoProcessorBlt(vp_.Get(), out_view.Get(), 0, 1, &stream));
}

bool D3D11Renderer::CopyGpuNv12ToCpuFallback(const DecodedVideoFrame& frame, std::vector<uint8_t>& out_nv12) {
    if (!frame.gpu_texture || !device_ || !context_) {
        return false;
    }
    D3D11_TEXTURE2D_DESC src_desc{};
    frame.gpu_texture->GetDesc(&src_desc);

    D3D11_TEXTURE2D_DESC stage_desc = src_desc;
    stage_desc.MipLevels = 1;
    stage_desc.ArraySize = 1;
    stage_desc.Usage = D3D11_USAGE_STAGING;
    stage_desc.BindFlags = 0;
    stage_desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    stage_desc.MiscFlags = 0;

    Microsoft::WRL::ComPtr<ID3D11Texture2D> staging;
    if (FAILED(device_->CreateTexture2D(&stage_desc, nullptr, &staging)) || !staging) {
        return false;
    }
    context_->CopySubresourceRegion(staging.Get(), 0, 0, 0, 0, frame.gpu_texture.Get(), frame.gpu_subresource, nullptr);

    D3D11_MAPPED_SUBRESOURCE mapped{};
    if (FAILED(context_->Map(staging.Get(), 0, D3D11_MAP_READ, 0, &mapped)) || !mapped.pData) {
        return false;
    }

    const uint32_t w = frame.width;
    const uint32_t h = frame.height;
    const size_t y_size = static_cast<size_t>(w) * h;
    const size_t uv_size = static_cast<size_t>(w) * (h / 2u);
    out_nv12.resize(y_size + uv_size);

    const auto* base = static_cast<const uint8_t*>(mapped.pData);
    for (uint32_t row = 0; row < h; ++row) {
        std::memcpy(out_nv12.data() + static_cast<size_t>(row) * w,
                    base + static_cast<size_t>(row) * mapped.RowPitch,
                    w);
    }
    const uint8_t* uv_base = base + static_cast<size_t>(src_desc.Height) * mapped.RowPitch;
    for (uint32_t row = 0; row < h / 2u; ++row) {
        std::memcpy(out_nv12.data() + y_size + static_cast<size_t>(row) * w,
                    uv_base + static_cast<size_t>(row) * mapped.RowPitch,
                    w);
    }

    context_->Unmap(staging.Get(), 0);
    return true;
}

bool D3D11Renderer::RenderCpuNv12ToTarget(const DecodedVideoFrame& frame, ID3D11Texture2D* dst_bgra) {
    if (!upload_bgra_tex_ || !dst_bgra || frame.width < 2 || frame.height < 2) {
        return false;
    }
    const size_t expected_nv12 = static_cast<size_t>(frame.width) * (frame.height + frame.height / 2u);
    if (frame.nv12_cpu_data.size() < expected_nv12) {
        return false;
    }

    const uint32_t dst_w = target_width_;
    const uint32_t dst_h = target_height_;
    cpu_bgra_scratch_.assign(static_cast<size_t>(dst_w) * dst_h * 4u, 0x10);

    const RECT fit = ComputeLetterboxRect(frame.width, frame.height, dst_w, dst_h);
    const uint32_t fit_w = static_cast<uint32_t>(std::max<LONG>(1, fit.right - fit.left));
    const uint32_t fit_h = static_cast<uint32_t>(std::max<LONG>(1, fit.bottom - fit.top));

    const uint8_t* y_plane = frame.nv12_cpu_data.data();
    const uint8_t* uv_plane = y_plane + static_cast<size_t>(frame.width) * frame.height;

    for (uint32_t dy = 0; dy < fit_h; ++dy) {
        const uint32_t out_y = static_cast<uint32_t>(fit.top) + dy;
        if (out_y >= dst_h) break;
        const uint32_t sy = (dy * frame.height) / fit_h;
        const uint8_t* y_row = y_plane + static_cast<size_t>(sy) * frame.width;
        const uint8_t* uv_row = uv_plane + static_cast<size_t>(sy / 2u) * frame.width;
        uint8_t* out_row = cpu_bgra_scratch_.data() +
                           (static_cast<size_t>(out_y) * dst_w + static_cast<size_t>(fit.left)) * 4u;

        for (uint32_t dx = 0; dx < fit_w; ++dx) {
            const uint32_t sx = (dx * frame.width) / fit_w;
            const int c = static_cast<int>(y_row[sx]) - 16;
            const uint32_t uv_idx = (sx & ~1u);
            const int d = static_cast<int>(uv_row[uv_idx]) - 128;
            const int e = static_cast<int>(uv_row[uv_idx + 1u]) - 128;

            const int r = (298 * c + 409 * e + 128) >> 8;
            const int g = (298 * c - 100 * d - 208 * e + 128) >> 8;
            const int b = (298 * c + 516 * d + 128) >> 8;

            out_row[dx * 4u + 0u] = ClampByte(b);
            out_row[dx * 4u + 1u] = ClampByte(g);
            out_row[dx * 4u + 2u] = ClampByte(r);
            out_row[dx * 4u + 3u] = 255;
        }
    }

    context_->UpdateSubresource(
        upload_bgra_tex_.Get(), 0, nullptr, cpu_bgra_scratch_.data(), dst_w * 4u, 0);
    context_->CopyResource(dst_bgra, upload_bgra_tex_.Get());
    return true;
}

bool D3D11Renderer::RenderFrame(const DecodedVideoFrame& frame, double& out_render_us) {
    std::lock_guard<std::mutex> lock(mutex_);
    if (!initialized_) {
        return false;
    }

    const int64_t start_us = NowMonotonicUs();

    Microsoft::WRL::ComPtr<ID3D11Texture2D> target_tex;
    if (swap_chain_) {
        if (FAILED(swap_chain_->GetBuffer(0, IID_PPV_ARGS(&target_tex))) || !target_tex) {
            return false;
        }
    } else {
        target_tex = offscreen_target_;
    }

    bool rendered = false;
    if (frame.is_gpu_texture && frame.gpu_texture) {
        rendered = RenderViaVideoProcessor(
            frame.gpu_texture.Get(),
            frame.gpu_subresource,
            frame.width,
            frame.height,
            target_tex.Get());
        if (!rendered) {
            DecodedVideoFrame cpu_copy;
            cpu_copy.width = frame.width;
            cpu_copy.height = frame.height;
            if (CopyGpuNv12ToCpuFallback(frame, cpu_copy.nv12_cpu_data)) {
                rendered = RenderCpuNv12ToTarget(cpu_copy, target_tex.Get());
            }
        }
    } else {
        rendered = RenderCpuNv12ToTarget(frame, target_tex.Get());
    }

    if (!rendered) {
        return false;
    }

    if (swap_chain_) {
        const HRESULT hr = swap_chain_->Present(0, 0);
        if (FAILED(hr)) {
            return false;
        }
    } else {
        context_->Flush();
    }

    out_render_us = static_cast<double>(NowMonotonicUs() - start_us);
    return true;
}

}  // namespace tailremote::viewer
