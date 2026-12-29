#pragma once
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <functional>
#include <thread>
#include "StudioPCMOptions.h"

namespace tv {
class Loopback {
public:
    using PacketCallback = std::function<void(const uint8_t* opusData, size_t len, uint32_t rtpTs48k)>;

    ~Loopback() { stop(); }
    bool start(PacketCallback onPacket);
    void stop();
    bool running() const { return running_.load(std::memory_order_relaxed); }

private:
    std::jthread thread_;
    std::atomic_bool running_{false};
};
// Separate optional capture thread. The legacy Opus loopback remains intact.
class StudioLoopback {
public:
    using PacketCallback = std::function<bool(const uint8_t*, size_t)>;
    using KeepRunning = std::function<bool()>;
    using FailureCallback = std::function<void()>;
    ~StudioLoopback() { stop(); }
    bool start(StudioPCMProfile profile, PacketCallback emit, KeepRunning keepRunning, FailureCallback failure);
    void stop();
    bool running() const { return running_.load(std::memory_order_acquire); }
private:
    std::jthread thread_;
    std::atomic_bool running_{false};
};
} // namespace tv
