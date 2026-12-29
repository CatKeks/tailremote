// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

#include "viewer_window.h"

namespace tailremote::viewer {

namespace {
constexpr wchar_t kWindowClassName[] = L"TailRemoteNativeViewerWindowClass";
}  // namespace

ViewerWindow::~ViewerWindow() {
    Destroy();
}

bool ViewerWindow::Create(const std::wstring& title, uint32_t client_width, uint32_t client_height) {
    Destroy();

    HINSTANCE hinst = GetModuleHandleW(nullptr);
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.style = CS_HREDRAW | CS_VREDRAW;
    wc.lpfnWndProc = &ViewerWindow::WindowProc;
    wc.hInstance = hinst;
    wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    wc.hbrBackground = reinterpret_cast<HBRUSH>(GetStockObject(BLACK_BRUSH));
    wc.lpszClassName = kWindowClassName;

    RegisterClassExW(&wc);

    RECT rect{0, 0, static_cast<LONG>(client_width), static_cast<LONG>(client_height)};
    const DWORD style = WS_OVERLAPPEDWINDOW;
    AdjustWindowRectEx(&rect, style, FALSE, 0);

    width_ = client_width;
    height_ = client_height;
    close_requested_ = false;

    hwnd_ = CreateWindowExW(
        0,
        kWindowClassName,
        title.c_str(),
        style,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        rect.right - rect.left,
        rect.bottom - rect.top,
        nullptr,
        nullptr,
        hinst,
        this);

    if (!hwnd_) {
        return false;
    }

    ShowWindow(hwnd_, SW_SHOW);
    UpdateWindow(hwnd_);
    return true;
}

void ViewerWindow::Destroy() {
    if (hwnd_) {
        DestroyWindow(hwnd_);
        hwnd_ = nullptr;
    }
}

bool ViewerWindow::PumpMessages() {
    MSG msg{};
    while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
        if (msg.message == WM_QUIT) {
            close_requested_ = true;
            return false;
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    return !close_requested_;
}

void ViewerWindow::SetTitle(const std::wstring& title) {
    if (hwnd_) {
        SetWindowTextW(hwnd_, title.c_str());
    }
}

LRESULT CALLBACK ViewerWindow::WindowProc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    ViewerWindow* self = nullptr;
    if (msg == WM_NCCREATE) {
        const auto* cs = reinterpret_cast<const CREATESTRUCTW*>(lparam);
        self = static_cast<ViewerWindow*>(cs->lpCreateParams);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
    } else {
        self = reinterpret_cast<ViewerWindow*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    }

    if (self) {
        return self->HandleMessage(msg, wparam, lparam);
    }
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

LRESULT ViewerWindow::HandleMessage(UINT msg, WPARAM wparam, LPARAM lparam) {
    switch (msg) {
        case WM_CLOSE:
            close_requested_ = true;
            return 0;
        case WM_DESTROY:
            close_requested_ = true;
            return 0;
        case WM_KEYDOWN:
            if (wparam == VK_ESCAPE) {
                close_requested_ = true;
                return 0;
            }
            break;
        case WM_SIZE: {
            const uint32_t new_w = static_cast<uint32_t>(LOWORD(lparam));
            const uint32_t new_h = static_cast<uint32_t>(HIWORD(lparam));
            if (new_w > 0 && new_h > 0 && (new_w != width_ || new_h != height_)) {
                width_ = new_w;
                height_ = new_h;
                if (on_resize_) {
                    on_resize_(new_w, new_h);
                }
            }
            break;
        }
        default:
            break;
    }
    return DefWindowProcW(hwnd_, msg, wparam, lparam);
}

}  // namespace tailremote::viewer
