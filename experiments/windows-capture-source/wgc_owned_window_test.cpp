#include "wgc_owned_window.h"
#include <array>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cmath>

using namespace std::chrono_literals;
namespace cap = studio::capture;
namespace wgc = studio::wgc;

namespace {
constexpr uint32_t width = 320, height = 240;
constexpr uint64_t targetToken = 0x501u, decoyToken = 0x502u;
using Pattern = std::array<COLORREF, 4>;
constexpr Pattern first{RGB(240,25,40), RGB(22,220,40), RGB(35,45,230), RGB(238,220,30)};
constexpr Pattern second{RGB(20,215,220), RGB(230,25,220), RGB(225,225,225), RGB(230,105,20)};
constexpr Pattern decoy{RGB(190,20,110), RGB(190,20,110), RGB(190,20,110), RGB(190,20,110)};

[[noreturn]] void fail(const char* message) {
    std::fprintf(stderr, "[FAIL] %s\n", message);
    std::exit(1);
}
#define CHECK(condition) do { if (!(condition)) fail(#condition); } while (false)

LRESULT CALLBACK paintWindow(HWND hwnd, UINT message, WPARAM wParam, LPARAM lParam) {
    if (message == WM_NCCREATE) {
        auto* create = reinterpret_cast<CREATESTRUCTW*>(lParam);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(create->lpCreateParams));
        return TRUE;
    }
    if (message == WM_NCDESTROY) {
        RemovePropW(hwnd,L"TailRemoteNativeStudioSyntheticCaptureIdentity");
        SetWindowLongPtrW(hwnd,GWLP_USERDATA,0);
    }
    if (message == WM_ERASEBKGND) return 1;
    if (message == WM_PAINT) {
        const auto* pattern = reinterpret_cast<const Pattern*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
        PAINTSTRUCT ps{};
        HDC dc = BeginPaint(hwnd, &ps);
        RECT client{};
        if (pattern && dc && GetClientRect(hwnd, &client)) {
            const LONG x = (client.right - client.left) / 2;
            const LONG y = (client.bottom - client.top) / 2;
            RECT boxes[4] = {{0,0,x,y}, {x,0,client.right,y},
                             {0,y,x,client.bottom}, {x,y,client.right,client.bottom}};
            for (size_t i = 0; i < 4; ++i) {
                HBRUSH brush = CreateSolidBrush((*pattern)[i]);
                if (brush) {
                    FillRect(dc, &boxes[i], brush);
                    DeleteObject(brush);
                }
            }
        }
        EndPaint(hwnd, &ps);
        return 0;
    }
    return DefWindowProcW(hwnd, message, wParam, lParam);
}

struct Window {
    HWND hwnd = nullptr;
    explicit Window(HWND h) : hwnd(h) {}
    ~Window() { if (hwnd && IsWindow(hwnd)) DestroyWindow(hwnd); }
    Window(const Window&) = delete;
    Window& operator=(const Window&) = delete;
};

void pump() {
    MSG msg{};
    // Only this test's creating thread UI queue; no window enumeration.
    while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}
void paint(HWND hwnd, const Pattern* pattern) {
    CHECK(IsWindow(hwnd));
    SetWindowLongPtrW(hwnd, GWLP_USERDATA,
                      reinterpret_cast<LONG_PTR>(const_cast<Pattern*>(pattern)));
    CHECK(RedrawWindow(hwnd, nullptr, nullptr, RDW_INVALIDATE | RDW_UPDATENOW));
    pump();
}

HWND createSynthetic(int x, int y, const Pattern* pattern) {
    // Ordinary visible root-level application HWND, not a tool/owned
    // popup (which WGC can reject). Borderless *window style* gives known
    // dimensions; the OS WGC capture-indicator setting is untouched.
    HWND hwnd = CreateWindowExW(WS_EX_APPWINDOW,
        wgc::syntheticWindowClass, L"Native studio synthetic capture fixture",
        WS_POPUP | WS_VISIBLE, x, y, static_cast<int>(width), static_cast<int>(height),
        nullptr, nullptr, GetModuleHandleW(nullptr), const_cast<Pattern*>(pattern));
    if (hwnd) {
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        paint(hwnd, pattern);
    }
    return hwnd;
}

bool nearColor(const uint8_t* bgra, COLORREF expected) {
    constexpr int tolerance = 24;
    return std::abs(int(bgra[2]) - int(GetRValue(expected))) <= tolerance &&
           std::abs(int(bgra[1]) - int(GetGValue(expected))) <= tolerance &&
           std::abs(int(bgra[0]) - int(GetBValue(expected))) <= tolerance;
}

bool patternMatches(const wgc::Frame& f, const Pattern& expected) {
    if (f.width != width || f.height != height ||
        f.bgra.size() != static_cast<size_t>(width) * height * 4) return false;
    // Sample only interior quadrant centers, away from OS capture border
    // and compositor edge pixels; never persist or print a captured image.
    for (uint32_t i = 0; i < 4; ++i) {
        uint32_t x = (i % 2 ? 3 : 1) * width / 4;
        uint32_t y = (i / 2 ? 3 : 1) * height / 4;
        if (!nearColor(f.bgra.data() + (static_cast<size_t>(y) * width + x) * 4, expected[i]))
            return false;
    }
    return true;
}

struct Seen { int64_t timestamp = 0; uint64_t sequence = 0; };
void awaitPattern(wgc::OwnedWindowCapture& capture, cap::SourcePolicy& policy,
                  const cap::Lease& lease, HWND target, const Pattern& expected,
                  Seen& seen) {
    const auto deadline = std::chrono::steady_clock::now() + 6s;
    bool gotAny = false;
    do {
        paint(target, &expected);
        const auto result = capture.next(300ms);
        if (result == wgc::Result::timeout) continue;
        if (result != wgc::Result::ok) {
            std::fprintf(stderr, "WGC read failure: %s\n", capture.reason().c_str());
            fail("capture unexpectedly failed while exact lease was live");
        }
        gotAny = true;
        const auto& f = capture.frame();
        CHECK(f.width == width && f.height == height);
        CHECK(f.bgra.size() == static_cast<size_t>(width) * height * 4);
        CHECK(f.timestamp100ns > 0 && f.timestamp100ns > seen.timestamp);
        CHECK(f.sequence > seen.sequence);
        auto meta = policy.takeLatest(lease);
        CHECK(meta && meta->width == width && meta->height == height);
        CHECK(meta->format == cap::PixelFormat::BGRA8);
        CHECK(meta->timestampNs == static_cast<uint64_t>(f.timestamp100ns) * 100u);
        CHECK(meta->sequence == f.sequence);
        CHECK(!policy.takeLatest(lease));
        seen = {f.timestamp100ns, f.sequence};
        if (patternMatches(f, expected)) return;
        // A compositor may queue the previous pattern or a startup frame.
        // If it never produces the new synthetic pattern, that's a failure
        // (not a platform skip), including decoy/black/incorrect pixels.
    } while (std::chrono::steady_clock::now() < deadline);
    fail(gotAny ? "WGC produced frames but not the expected painted pixels"
                : "WGC supported and started but no frame arrived within deadline");
}
} // namespace

int main() {
    // Diagnostic only: a native driver/ABI exception still FAILS this test.
    // Log the code, never capture a memory dump, window title or pixels.
    SetUnhandledExceptionFilter([](EXCEPTION_POINTERS* info)->LONG {
        const DWORD code=info&&info->ExceptionRecord?info->ExceptionRecord->ExceptionCode:0u;
        std::fprintf(stderr,"[FAIL] Unhandled Windows exception code 0x%08lx\n",static_cast<unsigned long>(code));
        std::fflush(stderr);
        return EXCEPTION_CONTINUE_SEARCH;
    });
    std::puts("[WGC test] Self-owned synthetic fixture only");std::fflush(stdout);
    std::string availability;
    const auto env = wgc::interactiveEnvironment(availability);
    if (env == wgc::Result::unavailable) {
        std::printf("[SKIP] WGC environment: %s\n", availability.c_str());
        return 77;
    }
    CHECK(env == wgc::Result::ok);
    // Keep popup dimensions physical and predictable on HiDPI CI desktops.
    // If already configured by the manifest, the call may return false.
    (void)SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

    WNDCLASSEXW cls{};
    cls.cbSize = sizeof(cls);
    cls.lpfnWndProc = paintWindow;
    cls.hInstance = GetModuleHandleW(nullptr);
    cls.lpszClassName = wgc::syntheticWindowClass;
    CHECK(RegisterClassExW(&cls));

    Window target(createSynthetic(45, 50, &first));
    Window other(createSynthetic(405, 50, &decoy));
    CHECK(target.hwnd && other.hwnd);
    CHECK(wgc::bindSyntheticWindow(target.hwnd, targetToken));
    CHECK(wgc::bindSyntheticWindow(other.hwnd, decoyToken));
    CHECK(!wgc::bindSyntheticWindow(target.hwnd, decoyToken)); // immutable lifetime identity

    cap::SourcePolicy policy;
    wgc::OwnedWindowCapture capture;
    const cap::Source source{cap::SourceKind::Window, targetToken, width, height};
    CHECK(policy.select(cap::Origin::Local, cap::Track::Screen, source));
    CHECK(!policy.grant(cap::Origin::Remote, cap::Track::Screen, 1));
    CHECK(capture.start(target.hwnd, targetToken, policy, cap::Lease{}) == wgc::Result::denied);
    CHECK(capture.frame().bgra.empty());

    auto lease = policy.grant(cap::Origin::Local, cap::Track::Screen, 1);
    CHECK(lease && policy.valid(*lease));
    CHECK(!policy.grantInput(cap::Origin::Local, *lease));
    // Same process, same dimensions, and same class, but the wrong HWND
    // lifetime token: cannot use a valid lease to capture this decoy.
    CHECK(capture.start(other.hwnd, targetToken, policy, *lease) == wgc::Result::denied);
    CHECK(policy.valid(*lease));
    auto started = capture.start(target.hwnd, targetToken, policy, *lease);
    if (started == wgc::Result::unavailable) {
        std::printf("[SKIP] WGC startup: %s\n", capture.reason().c_str());
        CHECK(!policy.valid(*lease));
        CHECK(capture.frame().bgra.empty());
        return 77;
    }
    if (started != wgc::Result::ok) {
        std::fprintf(stderr, "WGC startup failure: %s\n", capture.reason().c_str());
        fail("WGC failed with a non-platform error");
    }
    std::puts("[WGC test] Start returned, checking synthetic patterns");std::fflush(stdout);
    Seen seen{};
    awaitPattern(capture, policy, *lease, target.hwnd, first, seen);
    auto initial = seen.timestamp;
    awaitPattern(capture, policy, *lease, target.hwnd, second, seen);
    CHECK(seen.timestamp > initial);
    std::puts("[PASS] Exact self-owned window: two BGRA8 paint patterns, exact dimensions, monotonic timestamp and metadata");std::fflush(stdout);

    // Explicit local revoke while target is still alive must suppress the
    // retained frame and reject every subsequent read, including queued WGC data.
    std::puts("[WGC test] Explicit revoke while alive");std::fflush(stdout);
    CHECK(policy.revoke(cap::Origin::Local, cap::Track::Screen));
    CHECK(!policy.valid(*lease));
    CHECK(capture.frame().bgra.empty());
    CHECK(capture.next(100ms) == wgc::Result::denied);
    CHECK(!policy.takeLatest(*lease));
    capture.revoke();

    // Regrant exact same synthetic window; the previous lease is invalid.
    std::puts("[WGC test] Renew same selected window with fresh local grant");std::fflush(stdout);
    auto renewed = policy.grant(cap::Origin::Local, cap::Track::Screen, 1);
    CHECK(renewed && policy.valid(*renewed) && !policy.valid(*lease));
    CHECK(capture.start(target.hwnd, targetToken, policy, *renewed) == wgc::Result::ok);
    Seen afterRegrant{};
    awaitPattern(capture, policy, *renewed, target.hwnd, first, afterRegrant);
    std::puts("[WGC test] Destroy exact target, decoy remains visible");std::fflush(stdout);
    CHECK(DestroyWindow(target.hwnd));
    std::puts("[WGC test] DestroyWindow returned");std::fflush(stdout);
    target.hwnd = nullptr;
    pump();
    std::puts("[WGC test] Own thread pump returned, check exact source loss");std::fflush(stdout);
    // Decoy remains visible and valid, but capture has no fallback to it or
    // monitor. The exact lease is invalidated on observed exact HWND loss.
    CHECK(IsWindow(other.hwnd));
    CHECK(capture.next(500ms) == wgc::Result::lost);
    CHECK(!policy.valid(*renewed));
    CHECK(!policy.takeLatest(*renewed));
    CHECK(capture.frame().bgra.empty());
    CHECK(capture.next(100ms) == wgc::Result::denied);
    CHECK(!policy.grant(cap::Origin::Local, cap::Track::Screen, 1));
    std::puts("[PASS] Local revoke and destroyed HWND reject late frames, clear payload, and never fall back to another source");
    return 0;
}
