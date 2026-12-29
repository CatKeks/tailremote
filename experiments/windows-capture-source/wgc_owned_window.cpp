#include "wgc_owned_window.h"
#include <d3d11.h>
#include <d3d10.h>
#include <dxgi.h>
#include <objidl.h>
#include <roapi.h>
#include <winstring.h>
#include <windows.foundation.h>
#include <windows.graphics.capture.h>
#include <windows.graphics.capture.interop.h>
#include <windows.graphics.directx.direct3d11.h>
#include <windows.graphics.directx.direct3d11.interop.h>
#include <wrl/client.h>
#include <atomic>
#include <cstdio>
#include <cstring>
#include <limits>
#include <optional>
#include <utility>

namespace studio::wgc {
namespace {
using Microsoft::WRL::ComPtr;
namespace wc = ABI::Windows::Graphics::Capture;
namespace wf = ABI::Windows::Foundation;
namespace wd = ABI::Windows::Graphics::DirectX;
using ClosedEvent = wf::ITypedEventHandler<wc::GraphicsCaptureItem*, IInspectable*>;
constexpr wchar_t identityProperty[] = L"TailRemoteNativeStudioSyntheticCaptureIdentity";
constexpr uint32_t maxSide = 1024;
constexpr auto maxWait = std::chrono::milliseconds(10000);
void phase(const char* operation) {
    std::fprintf(stderr,"[WGC phase] %s\n",operation);
    std::fflush(stderr);
}

bool syntheticOwner(HWND target) {
    if (!target || !IsWindow(target)) return false;
    DWORD pid = 0;
    if (!GetWindowThreadProcessId(target, &pid) || pid != GetCurrentProcessId()) return false;
    wchar_t name[100]{};
    return GetClassNameW(target, name, 100) &&
           wcscmp(name, syntheticWindowClass) == 0;
}

HANDLE tokenProperty(uint64_t token) {
    if (!token || token > (std::numeric_limits<UINT_PTR>::max)()) return nullptr;
    return reinterpret_cast<HANDLE>(static_cast<UINT_PTR>(token));
}

bool exactTarget(HWND target, uint64_t token, uint32_t width, uint32_t height) {
    const auto property = tokenProperty(token);
    if (!property || !syntheticOwner(target) || GetPropW(target, identityProperty) != property)
        return false;
    if (!width || !height || width > maxSide || height > maxSide) return false;
    // The test creates a borderless WS_POPUP (not a borderless capture).
    // Only the full exact window size is admitted; no unknown crop or monitor.
    if (!(GetWindowLongPtrW(target, GWL_STYLE) & WS_POPUP) ||
        (GetWindowLongPtrW(target, GWL_EXSTYLE) & WS_EX_TOOLWINDOW) ||
        GetAncestor(target, GA_ROOT) != target || GetWindow(target, GW_OWNER) ||
        !IsWindowVisible(target) || IsIconic(target)) return false;
    RECT client{}, window{};
    return GetClientRect(target, &client) && GetWindowRect(target, &window) &&
        client.right - client.left == static_cast<LONG>(width) &&
        client.bottom - client.top == static_cast<LONG>(height) &&
        window.right - window.left == static_cast<LONG>(width) &&
        window.bottom - window.top == static_cast<LONG>(height);
}

std::string hrReason(const char* operation, HRESULT hr) {
    char message[160]{};
    std::snprintf(message, sizeof(message), "%s (HRESULT 0x%08lx)", operation,
                  static_cast<unsigned long>(hr));
    return message;
}

bool unavailableHr(HRESULT hr) {
    return hr == REGDB_E_CLASSNOTREG || hr == E_NOINTERFACE || hr == E_NOTIMPL ||
        hr == HRESULT_FROM_WIN32(ERROR_NOT_SUPPORTED) ||
        hr == HRESULT_FROM_WIN32(ERROR_ACCESS_DISABLED_BY_POLICY) ||
        hr == DXGI_ERROR_UNSUPPORTED || hr == E_ACCESSDENIED;
}

template<class T> HRESULT factory(const wchar_t* name, ComPtr<T>& out) {
    HSTRING_HEADER header{};
    HSTRING id = nullptr;
    HRESULT hr = WindowsCreateStringReference(name, static_cast<UINT32>(wcslen(name)), &header, &id);
    if (FAILED(hr)) return hr;
    return RoGetActivationFactory(id, __uuidof(T), reinterpret_cast<void**>(out.ReleaseAndGetAddressOf()));
}

void closeObject(IUnknown* raw) {
    if (!raw) return;
    ComPtr<wf::IClosable> close;
    if (SUCCEEDED(raw->QueryInterface(IID_PPV_ARGS(&close)))) (void)close->Close();
}

class ClosedHandler final : public ClosedEvent, public IAgileObject {
    std::atomic<ULONG> refs_{1};
    std::shared_ptr<std::atomic_bool> closed_;
public:
    explicit ClosedHandler(std::shared_ptr<std::atomic_bool> closed) : closed_(std::move(closed)) {}
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID id, void** value) override {
        if (!value) return E_POINTER;
        *value = nullptr;
        if (id == __uuidof(IUnknown) || id == __uuidof(ClosedEvent))
            *value = static_cast<ClosedEvent*>(this);
        else if (id == __uuidof(IAgileObject))
            *value = static_cast<IAgileObject*>(this);
        else return E_NOINTERFACE;
        AddRef();
        return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return refs_.fetch_add(1, std::memory_order_relaxed) + 1; }
    ULONG STDMETHODCALLTYPE Release() override {
        ULONG remaining = refs_.fetch_sub(1, std::memory_order_acq_rel) - 1;
        if (!remaining) delete this;
        return remaining;
    }
    HRESULT STDMETHODCALLTYPE Invoke(wc::IGraphicsCaptureItem*, IInspectable*) override {
        closed_->store(true, std::memory_order_release);
        return S_OK;
    }
};

void clearFrame(Frame& f) {
    if (!f.bgra.empty()) SecureZeroMemory(f.bgra.data(), f.bgra.size());
    f = {};
}
} // namespace

bool bindSyntheticWindow(HWND target, uint64_t localOpaqueToken) {
    const auto property = tokenProperty(localOpaqueToken);
    return property && syntheticOwner(target) && !GetPropW(target, identityProperty) &&
           SetPropW(target, identityProperty, property);
}

Result interactiveEnvironment(std::string& reason) {
    DWORD session = 0;
    if (!ProcessIdToSessionId(GetCurrentProcessId(), &session)) {
        reason = "ProcessIdToSessionId failed";
        return Result::error;
    }
    if (!session) {
        reason = "Session 0 has no interactive desktop";
        return Result::unavailable;
    }
    USEROBJECTFLAGS flags{};
    DWORD needed = 0;
    if (!GetUserObjectInformationW(GetProcessWindowStation(), UOI_FLAGS, &flags, sizeof(flags), &needed)) {
        reason = "GetUserObjectInformationW(UOI_FLAGS) failed";
        return Result::error;
    }
    if (!(flags.dwFlags & WSF_VISIBLE)) {
        reason = "Process window station is not an interactive visible station";
        return Result::unavailable;
    }
    reason.clear();
    return Result::ok;
}

struct OwnedWindowCapture::Impl {
    HWND target = nullptr;
    uint64_t opaque = 0;
    capture::SourcePolicy* policy = nullptr;
    std::optional<capture::Lease> lease;
    bool apartment = false, hasClosedToken = false;
    ~Impl() { close(); if (apartment) RoUninitialize(); }
    EventRegistrationToken closedToken{};
    std::shared_ptr<std::atomic_bool> itemClosed;
    ComPtr<ClosedEvent> closedHandler;
    ComPtr<wc::IGraphicsCaptureItem> item;
    ComPtr<wc::IDirect3D11CaptureFramePool> pool;
    ComPtr<wc::IGraphicsCaptureSession> session;
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> context;
    Frame published;
    uint64_t sequence = 0;
    int64_t lastTimestamp = 0;
    std::string reason;

    bool granted() const {
        return policy && lease && lease->track == capture::Track::Screen &&
               lease->kind == capture::SourceKind::Window && lease->opaqueId == opaque &&
               policy->valid(*lease);
    }
    bool targetAlive() const {
        return lease && exactTarget(target, opaque, lease->width, lease->height) &&
               (!itemClosed || !itemClosed->load(std::memory_order_acquire));
    }
    void close() {
        clearFrame(published);
        if (item && hasClosedToken) (void)item->remove_Closed(closedToken);
        hasClosedToken = false;
        closedToken = {};
        closeObject(session.Get());
        session.Reset();
        closeObject(pool.Get());
        pool.Reset();
        item.Reset();
        closedHandler.Reset();
        itemClosed.reset();
        context.Reset();
        device.Reset();
        target = nullptr;
        opaque = 0;
        lease.reset();
        policy = nullptr;
        sequence = 0;
        lastTimestamp = 0;
    }
    Result terminate(Result result, std::string why, bool invalidate) {
        if (invalidate && granted()) (void)policy->sourceLost(capture::Track::Screen, *lease);
        close();
        reason = std::move(why);
        return result;
    }
    Result checked() {
        if (!granted()) return terminate(Result::denied, "No current local window grant", false);
        if (!targetAlive()) return terminate(Result::lost, "Exact granted synthetic HWND closed, changed, or resized", true);
        return Result::ok;
    }
    Result failed(const char* operation, HRESULT hr, bool startup = false) {
        return terminate(startup && unavailableHr(hr) ? Result::unavailable : Result::error,
                         hrReason(operation, hr), true);
    }
};

OwnedWindowCapture::OwnedWindowCapture() : impl_(std::make_unique<Impl>()) {}
OwnedWindowCapture::~OwnedWindowCapture() { revoke(); }

Result OwnedWindowCapture::start(HWND target, uint64_t localOpaqueToken,
                                 capture::SourcePolicy& policy, const capture::Lease& lease) {
    // All operations are sequential on the owner UI thread. A replacement must
    // use a fresh grant; close/revoke cannot resurrect an old capture epoch.
    revoke();
    auto& p = *impl_;
    p.reason.clear();
    if (lease.track != capture::Track::Screen || lease.kind != capture::SourceKind::Window ||
        lease.opaqueId != localOpaqueToken || !policy.valid(lease)) {
        p.reason = "Explicit local window grant required";
        return Result::denied;
    }
    if (!exactTarget(target, localOpaqueToken, lease.width, lease.height)) {
        p.reason = "Not the exact bound self-owned synthetic HWND";
        return Result::denied;
    }
    p.target = target;
    p.opaque = localOpaqueToken;
    p.policy = &policy;
    p.lease = lease;
    std::string environment;
    auto available = interactiveEnvironment(environment);
    if (available != Result::ok) return p.terminate(available, std::move(environment), true);

    HRESULT hr = S_OK;
    if (!p.apartment) {
        hr = RoInitialize(RO_INIT_MULTITHREADED);
        if (FAILED(hr)) return p.failed("RoInitialize(MTA)", hr);
        p.apartment = true;
    }

    phase("GraphicsCaptureSession.IsSupported");
    ComPtr<wc::IGraphicsCaptureSessionStatics> support;
    hr = factory(RuntimeClass_Windows_Graphics_Capture_GraphicsCaptureSession, support);
    if (FAILED(hr)) return p.failed("WGC session statics", hr, true);
    boolean supported = false;
    hr = support->IsSupported(&supported);
    if (FAILED(hr)) return p.failed("GraphicsCaptureSession.IsSupported", hr, true);
    if (!supported)
        return p.terminate(Result::unavailable, "GraphicsCaptureSession.IsSupported returned false", true);

    // Check scope immediately before requesting the only capture item.
    if (auto state = p.checked(); state != Result::ok) return state;
    phase("CreateForWindow exact bound HWND");
    ComPtr<IGraphicsCaptureItemInterop> interop;
    hr = factory(RuntimeClass_Windows_Graphics_Capture_GraphicsCaptureItem, interop);
    if (FAILED(hr)) return p.failed("WGC item activation factory", hr, true);
    hr = interop->CreateForWindow(target, __uuidof(wc::IGraphicsCaptureItem),
                                  reinterpret_cast<void**>(p.item.ReleaseAndGetAddressOf()));
    if (FAILED(hr)) return p.failed("WGC CreateForWindow", hr, true);
    if (!p.item) return p.failed("WGC CreateForWindow returned no item", E_FAIL);

    ABI::Windows::Graphics::SizeInt32 size{};
    hr = p.item->get_Size(&size);
    if (FAILED(hr)) return p.failed("WGC item size", hr);
    if (size.Width != static_cast<int32_t>(lease.width) || size.Height != static_cast<int32_t>(lease.height))
        return p.terminate(Result::error, "WGC item dimensions differ from explicit granted window", true);
    phase("Exact WGC item size, register Closed handler");
    p.itemClosed = std::make_shared<std::atomic_bool>(false);
    p.closedHandler.Attach(static_cast<ClosedEvent*>(new ClosedHandler(p.itemClosed)));
    hr = p.item->add_Closed(p.closedHandler.Get(), &p.closedToken);
    if (FAILED(hr)) return p.failed("WGC item Closed registration", hr, true);
    p.hasClosedToken = true;

    phase("Create D3D11 hardware device");
    UINT flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    hr = D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, flags,
        nullptr, 0, D3D11_SDK_VERSION, p.device.ReleaseAndGetAddressOf(),
        nullptr, p.context.ReleaseAndGetAddressOf());
    if (FAILED(hr)) {
        // WARP is a D3D device fallback only; the captured item never changes.
        phase("Hardware unavailable; create D3D11 WARP device");
        hr = D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_WARP, nullptr, flags,
            nullptr, 0, D3D11_SDK_VERSION, p.device.ReleaseAndGetAddressOf(),
            nullptr, p.context.ReleaseAndGetAddressOf());
    }
    if (FAILED(hr)) return p.failed("D3D11 device (hardware and WARP unavailable)", hr, true);
    // WGC CreateFreeThreaded also uses the device on its worker thread.
    // Match the existing Windows Desktop/WgcTrayBridge device protection,
    // a per-device synchronization property, not an OS setting.
    phase("Enable D3D immediate-context multithread protection");
    ComPtr<ID3D10Multithread> protection;
    hr = p.context.As(&protection);
    if (FAILED(hr) || !protection)
        return p.failed("D3D immediate-context multithread protection", FAILED(hr)?hr:E_NOINTERFACE);
    protection->SetMultithreadProtected(TRUE);

    phase("Create WinRT D3D device");
    ComPtr<IDXGIDevice> dxgi;
    hr = p.device.As(&dxgi);
    if (FAILED(hr)) return p.failed("D3D11 IDXGIDevice", hr);
    ComPtr<IInspectable> inspectable;
    hr = CreateDirect3D11DeviceFromDXGIDevice(dxgi.Get(), inspectable.ReleaseAndGetAddressOf());
    if (FAILED(hr)) return p.failed("CreateDirect3D11DeviceFromDXGIDevice", hr, true);
    ComPtr<wd::Direct3D11::IDirect3DDevice> winDevice;
    hr = inspectable.As(&winDevice);
    if (FAILED(hr)) return p.failed("WinRT IDirect3DDevice", hr);

    phase("CreateFreeThreaded pool, exact item size, two buffers");
    ComPtr<wc::IDirect3D11CaptureFramePoolStatics2> poolFactory;
    hr = factory(RuntimeClass_Windows_Graphics_Capture_Direct3D11CaptureFramePool, poolFactory);
    if (FAILED(hr)) return p.failed("WGC free-threaded frame pool factory", hr, true);
    hr = poolFactory->CreateFreeThreaded(winDevice.Get(), wd::DirectXPixelFormat_B8G8R8A8UIntNormalized,
                                         2, size, p.pool.ReleaseAndGetAddressOf());
    if (FAILED(hr)) return p.failed("WGC CreateFreeThreaded", hr, true);
    if (!p.pool) return p.failed("WGC CreateFreeThreaded returned no pool", E_FAIL);
    phase("Create scoped capture session");
    hr = p.pool->CreateCaptureSession(p.item.Get(), p.session.ReleaseAndGetAddressOf());
    if (FAILED(hr)) return p.failed("WGC CreateCaptureSession", hr, true);
    if (!p.session) return p.failed("WGC CreateCaptureSession returned no session", E_FAIL);

    // Never disable the OS capture border. Exclude the cursor when the
    // supported interface exists; the synthetic pixel test needs no pointer.
    ComPtr<wc::IGraphicsCaptureSession2> cursor;
    if (SUCCEEDED(p.session.As(&cursor))) {
        hr = cursor->put_IsCursorCaptureEnabled(FALSE);
        if (FAILED(hr)) return p.failed("WGC exclude cursor", hr);
    }
    if (auto state = p.checked(); state != Result::ok) return state;
    phase("StartCapture on exact self-owned HWND");
    hr = p.session->StartCapture();
    if (FAILED(hr)) return p.failed("WGC StartCapture", hr, true);
    phase("StartCapture returned");
    return p.checked();
}

Result OwnedWindowCapture::next(std::chrono::milliseconds timeout) {
    auto& p = *impl_;
    clearFrame(p.published);
    if (auto state = p.checked(); state != Result::ok) return state;
    if (!p.pool || !p.device || !p.context)
        return p.terminate(Result::error, "Capture resources absent", true);
    if (timeout <= std::chrono::milliseconds::zero()) timeout = std::chrono::milliseconds::zero();
    if (timeout > maxWait) timeout = maxWait;
    const auto deadline = std::chrono::steady_clock::now() + timeout;
    phase("Poll exact scoped frame pool");
    do {
        if (auto state = p.checked(); state != Result::ok) return state;
        ComPtr<wc::IDirect3D11CaptureFrame> frame;
        HRESULT hr = p.pool->TryGetNextFrame(frame.ReleaseAndGetAddressOf());
        if (FAILED(hr)) return p.failed("WGC TryGetNextFrame", hr);
        if (!frame) {
            if (std::chrono::steady_clock::now() < deadline) Sleep(5);
            continue;
        }
        phase("Frame arrived; validate content size/time");
        // Release every borrowed WGC surface/frame before terminating its
        // session/pool, including a revoke/error mid-read. The only payload
        // after that boundary is an independently owned staging copy.
        struct FrameGuard {
            ComPtr<wc::IDirect3D11CaptureFrame>& frame;
            void close() { closeObject(frame.Get()); frame.Reset(); }
            ~FrameGuard() { close(); }
        } frameGuard{frame};
        ComPtr<wd::Direct3D11::IDirect3DSurface> surface;
        ComPtr<Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess> access;
        ComPtr<ID3D11Texture2D> source;
        auto releaseBorrowed=[&] {
            source.Reset(); access.Reset(); surface.Reset(); frameGuard.close();
        };
        auto frameFailure=[&](const char* op,HRESULT failure) {
            releaseBorrowed(); return p.failed(op,failure);
        };
        auto frameLost=[&](Result result,const char* why) {
            releaseBorrowed(); return p.terminate(result,why,true);
        };
        ABI::Windows::Graphics::SizeInt32 size{};
        hr = frame->get_ContentSize(&size);
        if (FAILED(hr)) return frameFailure("WGC ContentSize", hr);
        if (size.Width != static_cast<int32_t>(p.lease->width) ||
            size.Height != static_cast<int32_t>(p.lease->height))
            return frameLost(Result::lost, "WGC content dimensions no longer match the exact grant");
        wf::TimeSpan timestamp{};
        hr = frame->get_SystemRelativeTime(&timestamp);
        if (FAILED(hr)) return frameFailure("WGC SystemRelativeTime", hr);
        if (timestamp.Duration <= 0 ||
            timestamp.Duration > (std::numeric_limits<int64_t>::max)() / 100)
            return frameLost(Result::error, "Invalid WGC frame timestamp");
        if (timestamp.Duration <= p.lastTimestamp) continue;
        phase("Get validated BGRA surface and DXGI texture");
        hr = frame->get_Surface(surface.ReleaseAndGetAddressOf());
        if (FAILED(hr) || !surface) return frameFailure("WGC frame surface", FAILED(hr) ? hr : E_FAIL);
        hr = surface.As(&access);
        if (FAILED(hr)) return frameFailure("WGC frame DXGI surface access", hr);
        hr = access->GetInterface(IID_PPV_ARGS(&source));
        if (FAILED(hr) || !source) return frameFailure("WGC frame texture", FAILED(hr) ? hr : E_FAIL);
        D3D11_TEXTURE2D_DESC sourceDesc{};
        source->GetDesc(&sourceDesc);
        const uint32_t width = static_cast<uint32_t>(size.Width), height = static_cast<uint32_t>(size.Height);
        if (sourceDesc.Format != DXGI_FORMAT_B8G8R8A8_UNORM ||
            sourceDesc.SampleDesc.Count != 1 || sourceDesc.Width < width || sourceDesc.Height < height)
            return frameLost(Result::error, "WGC source texture cannot contain exact BGRA8 content region");

        // Allocate an owned tightly bounded staging texture. Copy only the
        // validated ContentSize before returning the WGC frame to its pool.
        D3D11_TEXTURE2D_DESC ownedDesc{};
        ownedDesc.Width = width;
        ownedDesc.Height = height;
        ownedDesc.MipLevels = ownedDesc.ArraySize = 1;
        ownedDesc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        ownedDesc.SampleDesc.Count = 1;
        ownedDesc.Usage = D3D11_USAGE_STAGING;
        ownedDesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
        ComPtr<ID3D11Texture2D> owned;
        phase("Create bounded owned staging texture");
        hr = p.device->CreateTexture2D(&ownedDesc, nullptr, owned.ReleaseAndGetAddressOf());
        if (FAILED(hr)) return frameFailure("WGC owned staging texture", hr);
        if (!p.granted() || !p.targetAlive()) { releaseBorrowed(); return p.checked(); }
        D3D11_BOX region{0, 0, 0, width, height, 1};
        phase("Copy exact ContentSize and release original frame");
        p.context->CopySubresourceRegion(owned.Get(), 0, 0, 0, 0, source.Get(), 0, &region);
        releaseBorrowed();

        // Nonblocking readback; use the same bounded deadline. No retained
        // payload is visible until policy and source have been revalidated.
        phase("Read owned staging texture");
        D3D11_MAPPED_SUBRESOURCE mapped{};
        for (;;) {
            if (auto state = p.checked(); state != Result::ok) return state;
            hr = p.context->Map(owned.Get(), 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT, &mapped);
            if (hr != DXGI_ERROR_WAS_STILL_DRAWING) break;
            if (std::chrono::steady_clock::now() >= deadline) {
                p.reason = "WGC owned texture readback timed out";
                return Result::timeout;
            }
            Sleep(2);
        }
        if (FAILED(hr)) return p.failed("WGC owned texture Map", hr);
        const size_t rowBytes = static_cast<size_t>(width) * 4;
        if (!mapped.pData || mapped.RowPitch < rowBytes) {
            p.context->Unmap(owned.Get(), 0);
            return p.terminate(Result::error, "Invalid owned BGRA8 row pitch", true);
        }
        Frame candidate;
        candidate.width = width;
        candidate.height = height;
        candidate.timestamp100ns = timestamp.Duration;
        candidate.sequence = p.sequence + 1;
        candidate.bgra.resize(rowBytes * height);
        for (uint32_t row = 0; row < height; ++row)
            std::memcpy(candidate.bgra.data() + rowBytes * row,
                        static_cast<const uint8_t*>(mapped.pData) + static_cast<size_t>(mapped.RowPitch) * row,
                        rowBytes);
        p.context->Unmap(owned.Get(), 0);
        owned.Reset();
        if (auto state = p.checked(); state != Result::ok) {
            clearFrame(candidate);
            return state;
        }
        const capture::FrameMeta meta{width, height, capture::PixelFormat::BGRA8,
            static_cast<uint64_t>(timestamp.Duration) * 100u, candidate.sequence};
        if (!p.policy->submitFrame(*p.lease, meta)) {
            clearFrame(candidate);
            return p.terminate(Result::denied, "Policy refused exact captured frame metadata", true);
        }
        if (auto state = p.checked(); state != Result::ok) {
            clearFrame(candidate);
            return state;
        }
        p.sequence = candidate.sequence;
        p.lastTimestamp = candidate.timestamp100ns;
        p.published = std::move(candidate);
        phase("Publish owned synthetic frame and exact lease metadata");
        p.reason.clear();
        return Result::ok;
    } while (std::chrono::steady_clock::now() < deadline);
    if (auto state = p.checked(); state != Result::ok) return state;
    p.reason = "Timed out waiting for a WGC frame from the exact granted synthetic window";
    return Result::timeout;
}

const Frame& OwnedWindowCapture::frame() {
    (void)impl_->checked();
    return impl_->published;
}

void OwnedWindowCapture::revoke() {
    auto& p = *impl_;
    if (p.policy && p.lease) (void)p.policy->disconnect(*p.lease);
    p.close();
}

const std::string& OwnedWindowCapture::reason() const { return impl_->reason; }

} // namespace studio::wgc
