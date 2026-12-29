/* One producer's idle program-output clock, not a resampler or an input source.
 * A successfully opened WASAPI render loopback may yield no capture buffers
 * while its render engine is idle. After a grace interval, emit explicitly
 * attributed digital zero frames at the negotiated sample rate. Do not invent
 * an endpoint clock for a real captured buffer, ignore device errors, or
 * generate a catch-up storm after a thread stall. */
#pragma once
#include <algorithm>
#include <cstddef>
#include <cstdint>

namespace tv {
class StudioIdlePacer {
public:
    enum class Fault { None, Clock, SourceMismatch, Discontinuity };
    struct Due { size_t frames=0; Fault fault=Fault::None; };
    static constexpr uint64_t kNs=1000000000ull;
    static constexpr uint64_t kIdleGraceNs=100000000ull; // ordinary short polling gaps are not idle
    static constexpr uint64_t kMismatchNs=250000000ull; // sibling genuinely rendered signal but no PCM buffers
    static constexpr uint64_t kSiblingRecentNs=400000000ull;
    static constexpr uint64_t kSiblingSkewNs=50000000ull;
    static constexpr uint64_t kMaxBurstNs=20000000ull;
    static constexpr uint64_t kMaxBacklogNs=100000000ull;

    StudioIdlePacer(uint32_t rate,uint64_t now,uint64_t grace=kIdleGraceNs)
        : rate_(rate),lastSeen_(now),lastDevice_(now),grace_(grace) {}

    // Preserve the existing strict native capture discontinuity rule after
    // the first actual device buffer, including after an idle period.
    Fault noteDevice(uint64_t now,bool discontinuity) {
        if(now<lastSeen_)return Fault::Clock;
        if(seenDevice_&&discontinuity)return Fault::Discontinuity;
        seenDevice_=true;lastSeen_=lastDevice_=now;
        clearIdle();mismatch_=false;
        return Fault::None;
    }

    Due empty(uint64_t now,uint64_t siblingLastSignalNs) {
        if(now<lastSeen_)return {0,Fault::Clock};
        lastSeen_=now;
        // An Opus block recorded just before/after the last real PCM
        // buffer can be the very same sound (independent polling clocks).
        // Require genuinely newer activity beyond the bounded skew, not
        // merely a recent sample from the sound that finished normally.
        const bool newer=siblingLastSignalNs>lastDevice_&&
            (!seenDevice_||siblingLastSignalNs-lastDevice_>=std::max(kSiblingSkewNs,grace_/2u));
        const bool siblingSignal=newer&&siblingLastSignalNs<=now&&now-siblingLastSignalNs<=kSiblingRecentNs;
        if(siblingSignal) {
            // Never manufacture silence while another capture of the same
            // render endpoint reports real nonzero samples. A short race
            // between independent capture clients is normal. Stop on a
            // persistent discrepancy instead of masking missing music.
            clearIdle();
            if(!mismatch_) { mismatch_=true;mismatchSince_=now; }
            if(now-lastDevice_>=grace_&&now-mismatchSince_>=kMismatchNs)
                return {0,Fault::SourceMismatch};
            return {};
        }
        mismatch_=false;
        if(now-lastDevice_<grace_)return {};
        if(!idle_) {
            // The silence segment starts at detection, not retroactively:
            // never enqueue the preceding uncertain grace interval as a burst.
            idle_=true;anchor_=now;emitted_=0;return {};
        }
        const auto elapsed=now-anchor_;
        const auto elapsedFrames=(elapsed/kNs)*rate_+((elapsed%kNs)*rate_)/kNs;
        if(elapsedFrames<emitted_)return {0,Fault::Clock};
        const auto pending=elapsedFrames-emitted_;
        if(pending>framesFor(kMaxBacklogNs))return {0,Fault::Clock};
        const auto due=std::min(pending,framesFor(kMaxBurstNs));
        emitted_+=due;
        return {static_cast<size_t>(due),Fault::None};
    }

    bool idle() const { return idle_; }
private:
    uint64_t framesFor(uint64_t ns) const {return ns*rate_/kNs;}
    void clearIdle(){ idle_=false;anchor_=0;emitted_=0; }
    uint32_t rate_;
    uint64_t lastSeen_,lastDevice_,grace_,anchor_=0,emitted_=0,mismatchSince_=0;
    bool seenDevice_=false,idle_=false,mismatch_=false;
};
} // namespace tv
