// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// Minimal native Win32 window host (no Electron, no WebView).

#pragma once

#include <windows.h>

#include <cstdint>
#include <functional>
#include <string>

namespace tailremote::viewer {

class ViewerWindow {
public:
    ViewerWindow() = default;
    ~ViewerWindow();

    ViewerWindow(const ViewerWindow&) = delete;
    ViewerWindow& operator=(const ViewerWindow&) = delete;

    bool Create(
        const std::wstring& title,
        uint32_t client_width,
        uint32_t client_height,
        bool show_window = true);
    void Destroy();

    // Pumps pending Win32 messages; returns false when the user closes the window or presses ESC.
    bool PumpMessages();

    void SetTitle(const std::wstring& title);
    void SetResizeCallback(std::function<void(uint32_t, uint32_t)> cb) { on_resize_ = std::move(cb); }

    HWND Handle() const { return hwnd_; }
    uint32_t Width() const { return width_; }
    uint32_t Height() const { return height_; }
    bool IsCloseRequested() const { return close_requested_; }
    DWORD LastError() const { return last_error_; }
    const std::string& LastErrorMessage() const { return last_error_message_; }

private:
    static LRESULT CALLBACK WindowProc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam);
    LRESULT HandleMessage(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam);

    HWND hwnd_ = nullptr;
    uint32_t width_ = 0;
    uint32_t height_ = 0;
    bool close_requested_ = false;
    DWORD last_error_ = 0;
    std::string last_error_message_;
    std::function<void(uint32_t, uint32_t)> on_resize_;
};

}  // namespace tailremote::viewer
