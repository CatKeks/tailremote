// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

#include "viewer_window.h"

#include <sstream>

namespace tailremote::viewer {

namespace {

constexpr wchar_t kWindowClassName[] = L"TailRemoteNativeViewerWindowClass";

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

std::string FormatWin32Error(const char* stage, DWORD err) {
    wchar_t* msg_buf = nullptr;
    const DWORD flags = FORMAT_MESSAGE_ALLOCATE_BUFFER | FORMAT_MESSAGE_FROM_SYSTEM |
                        FORMAT_MESSAGE_IGNORE_INSERTS;
    const DWORD len = FormatMessageW(
        flags, nullptr, err, MAKELANGID(LANG_NEUTRAL, SUBLANG_DEFAULT),
        reinterpret_cast<LPWSTR>(&msg_buf), 0, nullptr);

    std::ostringstream os;
    os << stage << " failed (GetLastError=" << err << ")";
    if (len > 0 && msg_buf) {
        std::string text = WideToUtf8(msg_buf);
        while (!text.empty() && (text.back() == '\r' || text.back() == '\n' || text.back() == ' ')) {
            text.pop_back();
        }
        if (!text.empty()) {
            os << ": " << text;
        }
    }
    if (msg_buf) {
        LocalFree(msg_buf);
    }
    return os.str();
}

}  // namespace

ViewerWindow::~ViewerWindow() {
    Destroy();
}

bool ViewerWindow::Create(
    const std::wstring& title,
    uint32_t client_width,
    uint32_t client_height,
    bool show_window) {
    Destroy();

    last_error_ = 0;
    last_error_message_.clear();

    HINSTANCE hinst = GetModuleHandleW(nullptr);
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.style = CS_HREDRAW | CS_VREDRAW;
    wc.lpfnWndProc = &ViewerWindow::WindowProc;
    wc.hInstance = hinst;
    wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    wc.hbrBackground = reinterpret_cast<HBRUSH>(GetStockObject(BLACK_BRUSH));
    wc.lpszClassName = kWindowClassName;

    if (RegisterClassExW(&wc) == 0) {
        const DWORD err = GetLastError();
        if (err != ERROR_CLASS_ALREADY_EXISTS) {
            last_error_ = err;
            last_error_message_ = FormatWin32Error("RegisterClassExW", err);
            return false;
        }
    }

    RECT rect{0, 0, static_cast<LONG>(client_width), static_cast<LONG>(client_height)};
    const DWORD style = WS_OVERLAPPEDWINDOW;
    AdjustWindowRectEx(&rect, style, FALSE, 0);

    width_ = client_width;
    height_ = client_height;
    close_requested_ = false;

    HWND created = CreateWindowExW(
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

    if (!created) {
        last_error_ = GetLastError();
        last_error_message_ = FormatWin32Error("CreateWindowExW", last_error_);
        hwnd_ = nullptr;
        return false;
    }

    hwnd_ = created;
    if (show_window) {
        ShowWindow(hwnd_, SW_SHOW);
        UpdateWindow(hwnd_);
    }
    return true;
}

void ViewerWindow::Destroy() {
    if (hwnd_) {
        HWND h = hwnd_;
        DestroyWindow(h);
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
        if (cs && cs->lpCreateParams) {
            self = static_cast<ViewerWindow*>(cs->lpCreateParams);
            self->hwnd_ = hwnd;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    self = reinterpret_cast<ViewerWindow*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (msg == WM_NCDESTROY) {
        if (self) {
            self->hwnd_ = nullptr;
            self->close_requested_ = true;
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    if (self) {
        return self->HandleMessage(hwnd, msg, wparam, lparam);
    }
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

LRESULT ViewerWindow::HandleMessage(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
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
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

}  // namespace tailremote::viewer
