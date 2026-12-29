#pragma once
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <functional>
#include <thread>
#include "StudioPCMOptions.h"
#include "AudioRenderSelection.h"
#include "StudioMicBuffer.h"
#include <string>
#include <vector>

namespace tv {
// Host-local only: IDs and labels must never be exposed to a remote viewer.
std::vector<AudioRenderEndpoint> audioRenderEndpoints();
std::vector<AudioCaptureEndpoint> audioCaptureEndpoints();
AudioRenderSelection audioRenderSelection();
bool setAudioRenderSelection(const std::wstring& id);
bool audioRenderSelectionCurrent(const AudioRenderSelection& selection);

class Loopback {
public:
    using PacketCallback = std::function<void(const uint8_t* opusData, size_t len, uint32_t rtpTs48k)>;

    ~Loopback() { stop(); }
    using FailureCallback = std::function<void()>;
    bool start(PacketCallback onPacket, AudioRenderSelection selection=audioRenderSelection(), FailureCallback failure={});
    void stop();
    bool running() const { return running_.load(std::memory_order_relaxed); }
    // Scalar activity observation only. The existing encoder still owns all samples.
    bool recentSignal(uint64_t nowNs) const {
        const auto last=lastSignalNs_.load(std::memory_order_acquire);
        return running()&&last!=0u&&last<=nowNs&&nowNs-last<=400000000ull;
    }

private:
    std::jthread thread_;
    std::atomic_bool running_{false};
    std::atomic<uint64_t> lastSignalNs_{0};
};
// Only aggregate source health; no endpoint IDs, raw samples or timestamps
// exposed to the remote viewer. Counts survive Stop for postmortem diagnostics.
struct StudioCaptureSourceDiag {
    uint64_t sourceFrames=0,sourceSilentFrames=0,idleGeneratedFrames=0,sourceBuffers=0,sourceDiscontinuities=0;
    bool sourceIdle=false;
    const char* sourceFailure="";
};
// Separate optional capture thread. The legacy Opus loopback remains intact.
class StudioLoopback {
public:
    using PacketCallback = std::function<bool(const uint8_t*, size_t)>;
    using KeepRunning = std::function<bool()>;
    using FailureCallback = std::function<void()>;
    using SiblingSignal = std::function<bool(uint64_t nowNs)>;
    ~StudioLoopback() { stop(); }
    bool start(StudioPCMProfile profile, PacketCallback emit, KeepRunning keepRunning, FailureCallback failure,
               AudioRenderSelection selection=audioRenderSelection(),SiblingSignal siblingSignal={});
    void stop();
    bool running() const { return running_.load(std::memory_order_acquire); }
    StudioCaptureSourceDiag sourceDiagnostics() const {
        return {sourceFrames_.load(std::memory_order_acquire),sourceSilentFrames_.load(std::memory_order_acquire),
                idleGeneratedFrames_.load(std::memory_order_acquire),sourceBuffers_.load(std::memory_order_acquire),
                sourceDiscontinuities_.load(std::memory_order_acquire),sourceIdle_.load(std::memory_order_acquire),
                sourceFailure_.load(std::memory_order_acquire)};
    }
private:
    std::jthread thread_;
    std::atomic_bool running_{false};
    std::atomic<uint64_t> sourceFrames_{0},sourceSilentFrames_{0},idleGeneratedFrames_{0},sourceBuffers_{0},sourceDiscontinuities_{0};
    std::atomic_bool sourceIdle_{false};
    std::atomic<const char*> sourceFailure_{""};
};

struct StudioMicSelection { std::wstring id,name; };
using StudioRenderEndpoint = AudioRenderEndpoint;
std::optional<StudioMicSelection> studioMicHostSelection();
std::vector<StudioRenderEndpoint> studioMicRenderEndpoints();

// Optional already-installed virtual cable render endpoint. No driver changes.
class StudioMicRenderer {
public:
    using KeepRunning = std::function<bool()>;
    using FailureCallback = std::function<void()>;
    ~StudioMicRenderer() { stop(); }
    bool start(StudioMicSelection selection,KeepRunning keepRunning,FailureCallback failure);
    void stop();
    bool running() const { return running_.load(std::memory_order_acquire); }
    void submit(uint32_t seq,uint64_t frame,const int32_t* samples,size_t count);
private:
    std::jthread thread_;
    std::atomic_bool running_{false};
    StudioMicBuffer buffer_;
};
} // namespace tv
