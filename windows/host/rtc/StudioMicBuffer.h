#pragma once
#include <array>
#include <atomic>
#include <algorithm>
#include <cstddef>
#include <cstdint>

namespace tv {
// Reverse voice PCM only: 48 kHz S16 stereo, fixed 120-frame packets.
// One I/O producer, one virtual-device render consumer; no driver or device here.
class StudioMicBuffer {
    static constexpr uint32_t cap = 32u;
    static constexpr unsigned frames = 120u, samples = 240u;
    static_assert(std::atomic<uint32_t>::is_always_lock_free);
    struct Packet { uint32_t seq=0; uint64_t frame=0, enqueuedUs=0; std::array<int32_t,samples> data{}; };
    std::array<Packet,cap> incoming_{}, reorder_{};
    std::array<bool,cap> used_{};
    std::atomic<uint32_t> head_{0},tail_{0};
    uint32_t next_=0,count_=0;
    uint64_t nextFrame_=0;
    bool anchored_=false,started_=false,played_=false,gap_=false;
    size_t offset_=frames;
    std::array<int32_t,samples> current_{};
    void admit(const Packet& p) {
        const uint32_t anchor=anchored_?next_:p.seq;
        const uint64_t frame=anchored_?nextFrame_:p.frame;
        const int32_t distance=static_cast<int32_t>(p.seq-anchor);
        const uint32_t slot=p.seq&(cap-1u);
        if (p.frame!=frame+static_cast<uint64_t>(static_cast<int64_t>(distance)*frames) ||
            used_[slot] || distance>=static_cast<int32_t>(cap) ||
            (distance<0 && (started_||played_||distance<=-static_cast<int32_t>(cap)))) return;
        if(distance<0) {
            for(uint32_t j=0;j<cap;++j) if(used_[j] && reorder_[j].seq-p.seq>=cap) return;
        }
        if(!anchored_||distance<0){next_=p.seq;nextFrame_=p.frame;anchored_=true;}
        reorder_[slot]=p;used_[slot]=true;++count_;
        if(count_>=4u)started_=true;
    }
    void drain(uint64_t nowUs) {
        for(uint32_t i=0;i<cap;++i) {
            uint32_t tail=tail_.load(std::memory_order_relaxed),head=head_.load(std::memory_order_acquire);
            if(tail==head)return;
            const Packet& p=incoming_[tail&(cap-1u)];
            if(nowUs<p.enqueuedUs)return;
            if(nowUs-p.enqueuedUs<=100000u)admit(p);
            tail_.store(tail+1u,std::memory_order_release);
        }
    }
    bool select(uint64_t nowUs) {
        if(!started_||!anchored_)return false;
        uint32_t slot=next_&(cap-1u);
        gap_=true;
        if(used_[slot]&&reorder_[slot].seq==next_) {
            if(nowUs>=reorder_[slot].enqueuedUs && nowUs-reorder_[slot].enqueuedUs<=100000u) {
                current_=reorder_[slot].data;
                gap_=false;
            }
            used_[slot]=false;--count_;
        }
        ++next_;nextFrame_+=frames;offset_=0;played_=true;
        if(!count_)started_=false;
        return true;
    }
public:
    bool push(uint32_t seq,uint64_t frame,const int32_t* pcm,size_t count,uint64_t nowUs) {
        if(!pcm||count!=samples)return false;
        for(size_t i=0;i<count;++i)if(pcm[i]<-32768||pcm[i]>32767)return false;
        uint32_t head=head_.load(std::memory_order_relaxed),tail=tail_.load(std::memory_order_acquire);
        if(head-tail>=cap)return false;
        Packet& p=incoming_[head&(cap-1u)];
        p.seq=seq;p.frame=frame;p.enqueuedUs=nowUs;
        std::copy_n(pcm,samples,p.data.begin());
        head_.store(head+1u,std::memory_order_release);
        return true;
    }
    // Render into client-format interleaved float32; missing/late frames are silence.
    // Queue epoch belongs to one authenticated session, never silently rebase.
    void render(float* out,size_t n,uint64_t nowUs) {
        if(!out)return;
        drain(nowUs);
        size_t written=0;
        while(written<n) {
            if(offset_>=frames&&!select(nowUs)) {std::fill_n(out+written*2,(n-written)*2,0.0f);break;}
            size_t take=std::min<size_t>(frames-offset_,n-written);
            for(size_t i=0;i<take*2;++i)
                out[written*2+i]=gap_?0.0f:static_cast<float>(current_[offset_*2+i])/32768.0f;
            offset_+=take;written+=take;
        }
    }
};
} // namespace tv
