#pragma once

// Isolated self-owned synthetic-window WGC probe, not a production source picker.
// The policy and capture object are owned by one UI thread; policy outlives capture.
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <chrono>
#include <cstdint>
#include <memory>
#include <string>
#include <vector>
#include "source_policy.h"

namespace studio::wgc {

inline constexpr wchar_t syntheticWindowClass[] = L"TailRemoteNativeStudioWgcSyntheticProbe";

enum class Result { ok, denied, unavailable, lost, timeout, error };

struct Frame {
    uint32_t width = 0, height = 0;
    int64_t timestamp100ns = 0;
    uint64_t sequence = 0;
    std::vector<uint8_t> bgra;
};

// Bind one nonzero local token to a window of the probe's own synthetic class.
// Never uses or enumerates windows belonging to another process. A destroyed
// HWND loses the property, even if Windows reuses its handle later.
bool bindSyntheticWindow(HWND target, uint64_t localOpaqueToken);

// The platform check never creates a capture item or captures content.
Result interactiveEnvironment(std::string& reason);

class OwnedWindowCapture {
public:
    OwnedWindowCapture();
    ~OwnedWindowCapture();
    OwnedWindowCapture(const OwnedWindowCapture&) = delete;
    OwnedWindowCapture& operator=(const OwnedWindowCapture&) = delete;

    Result start(HWND target, uint64_t localOpaqueToken,
                 capture::SourcePolicy& policy, const capture::Lease& lease);
    Result next(std::chrono::milliseconds timeout);
    // Owned, tightly packed CPU BGRA for verification only. No raw image goes
    // into the model, onto disk, or across a network. Invalid scope clears it.
    const Frame& frame();
    // Revokes only the still-current lease and clears all retained content.
    void revoke();
    const std::string& reason() const;

private:
    struct Impl;
    std::unique_ptr<Impl> impl_;
};

} // namespace studio::wgc
