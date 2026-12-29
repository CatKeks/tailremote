// TailRemote Native Windows Viewer Prototype
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).
//
// Independent monotonic clock helpers and separated Audio / Video timelines.

#pragma once

#include <windows.h>

#include <atomic>
#include <cstdint>
#include <mutex>

namespace tailremote::viewer {

inline int64_t NowMonotonicUs() {
    static const int64_t kFreq = []() {
        LARGE_INTEGER freq{};
        QueryPerformanceFrequency(&freq);
        return freq.QuadPart > 0 ? freq.QuadPart : 1000000LL;
    }();
    LARGE_INTEGER counter{};
    QueryPerformanceCounter(&counter);
    // Avoid overflow by splitting whole seconds and remainder.
    const int64_t seconds = counter.QuadPart / kFreq;
    const int64_t remainder = counter.QuadPart % kFreq;
    return seconds * 1000000LL + (remainder * 1000000LL) / kFreq;
}

// Independent timeline for a single media domain (video OR audio).
// Video pacing and audio pacing each own their own IndependentMediaClock so
// stalls or jitter in one domain never block or corrupt the other.
class IndependentMediaClock {
public:
    void Reset() {
        std::lock_guard<std::mutex> lock(mutex_);
        anchored_ = false;
        anchor_pts_us_ = 0;
        anchor_wall_us_ = 0;
        last_pts_us_ = 0;
        last_update_wall_us_ = 0;
    }

    void AnchorIfNeeded(int64_t media_pts_us, int64_t now_wall_us) {
        std::lock_guard<std::mutex> lock(mutex_);
        if (!anchored_) {
            anchored_ = true;
            anchor_pts_us_ = media_pts_us;
            anchor_wall_us_ = now_wall_us;
            last_pts_us_ = media_pts_us;
            last_update_wall_us_ = now_wall_us;
        }
    }

    // Re-anchors on stream discontinuity.
    void Reanchor(int64_t media_pts_us, int64_t now_wall_us) {
        std::lock_guard<std::mutex> lock(mutex_);
        anchored_ = true;
        anchor_pts_us_ = media_pts_us;
        anchor_wall_us_ = now_wall_us;
        last_pts_us_ = media_pts_us;
        last_update_wall_us_ = now_wall_us;
    }

    // Target monotonic wall-clock time at which `media_pts_us` should be presented.
    int64_t TargetWallTimeUs(int64_t media_pts_us, int64_t now_wall_us) {
        std::lock_guard<std::mutex> lock(mutex_);
        if (!anchored_) {
            anchored_ = true;
            anchor_pts_us_ = media_pts_us;
            anchor_wall_us_ = now_wall_us;
        }
        return anchor_wall_us_ + (media_pts_us - anchor_pts_us_);
    }

    // Records the media PTS actually presented/rendered at `now_wall_us`.
    void MarkPresented(int64_t media_pts_us, int64_t now_wall_us) {
        std::lock_guard<std::mutex> lock(mutex_);
        if (!anchored_) {
            anchored_ = true;
            anchor_pts_us_ = media_pts_us;
            anchor_wall_us_ = now_wall_us;
        }
        last_pts_us_ = media_pts_us;
        last_update_wall_us_ = now_wall_us;
    }

    bool IsAnchored() const {
        std::lock_guard<std::mutex> lock(mutex_);
        return anchored_;
    }

    int64_t LastPresentedPtsUs() const {
        std::lock_guard<std::mutex> lock(mutex_);
        return last_pts_us_;
    }

    // Extrapolated current media PTS based on elapsed monotonic time since last update.
    int64_t EstimatedCurrentPtsUs(int64_t now_wall_us) const {
        std::lock_guard<std::mutex> lock(mutex_);
        if (!anchored_) {
            return 0;
        }
        const int64_t elapsed = now_wall_us - last_update_wall_us_;
        return last_pts_us_ + (elapsed > 0 ? elapsed : 0);
    }

private:
    mutable std::mutex mutex_;
    bool anchored_ = false;
    int64_t anchor_pts_us_ = 0;
    int64_t anchor_wall_us_ = 0;
    int64_t last_pts_us_ = 0;
    int64_t last_update_wall_us_ = 0;
};

// Holds strictly separated video and audio clocks and computes passive A/V delta telemetry.
class SeparatedAvClocks {
public:
    void Reset() {
        video_.Reset();
        audio_.Reset();
    }

    IndependentMediaClock& Video() { return video_; }
    const IndependentMediaClock& Video() const { return video_; }

    IndependentMediaClock& Audio() { return audio_; }
    const IndependentMediaClock& Audio() const { return audio_; }

    // Returns true and writes `video_pts_us - audio_pts_us` when both clocks are active.
    bool TryComputeAvDeltaUs(int64_t now_wall_us, int64_t& out_delta_us) const {
        if (!video_.IsAnchored() || !audio_.IsAnchored()) {
            return false;
        }
        const int64_t v_pts = video_.EstimatedCurrentPtsUs(now_wall_us);
        const int64_t a_pts = audio_.EstimatedCurrentPtsUs(now_wall_us);
        out_delta_us = v_pts - a_pts;
        return true;
    }

private:
    IndependentMediaClock video_;
    IndependentMediaClock audio_;
};

}  // namespace tailremote::viewer
