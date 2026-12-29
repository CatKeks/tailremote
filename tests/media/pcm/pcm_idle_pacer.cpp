#include "../../../shared/pcm_idle_pacer.h"
#include "../../../shared/pcm_capture.h"
#include <array>
#include <cassert>
#include <cstdint>
#include <cstdio>
#include <vector>

using tv::StudioIdlePacer;
using Fault=StudioIdlePacer::Fault;
constexpr uint64_t ms=1000000ull;

struct Fixture {
    tr_pcm_format format;
    unsigned version,frames;
    tr_pcm_capture capture{};
    StudioIdlePacer pacer;
    uint64_t now=1000u*ms,nextFrame=0u,idleFrames=0u,sourceFrames=0u,decoded=0u,packets=0u;
    std::vector<int32_t> expected;
    std::array<float,2048u> samples{};

    Fixture(uint32_t rate,uint8_t bits,unsigned v,unsigned f)
        : format{rate,bits},version(v),frames(f),pacer(rate,1000u*ms) {
        assert(tr_pcm_capture_init_version(&capture,format,version,frames,{0u,0u},emit,this));
    }
    static int emit(void* ctx,const uint8_t* packet,size_t len) {
        auto& self=*static_cast<Fixture*>(ctx);
        std::array<int32_t,TR_PCM_TX_MAX_SAMPLES> data{};
        tr_pcm_position position{};
        assert(tr_pcm_tx_decode(packet,len,self.format,self.version,self.frames,&position,data.data(),data.size()));
        assert(position.sequence==self.packets&&position.frame_start==self.decoded);
        for(size_t i=0;i<self.frames*2u;++i)
            assert(data[i]==self.expected[self.decoded*2u+i]);
        self.decoded+=self.frames;
        ++self.packets;
        return 1;
    }
    void push(size_t n,float signal,bool idle) {
        assert(n<=samples.size()/2u);
        for(size_t i=0;i<n;++i) {
            samples[i*2u]=signal;samples[i*2u+1]=-signal;
            int32_t sample=0;
            assert(tr_pcm_quantize(static_cast<double>(signal),format,&sample));
            expected.push_back(sample);expected.push_back(-sample);
        }
        assert(tr_pcm_capture_push(&capture,TR_PCM_CAPTURE_FLOAT32,samples.data(),n,format.rate,nextFrame)==TR_PCM_CAPTURE_OK);
        nextFrame+=n;
        if(idle)idleFrames+=n;else sourceFrames+=n;
    }
    void empty(uint64_t advance) {
        now+=advance;
        const auto due=pacer.empty(now,0u);
        assert(due.fault==Fault::None);
        assert(due.frames<=format.rate/50u);
        if(due.frames)push(due.frames,0.0f,true);
    }
    void real(uint64_t advance,size_t n,float s,bool discontinuity=false) {
        now+=advance;
        assert(pacer.noteDevice(now,discontinuity)==Fault::None);
        push(n,s,false);
        assert(!pacer.idle());
    }
    void longIdle() {
        const auto before=idleFrames;
        for(unsigned i=0;i<34;i++)empty(3u*ms);
        assert(pacer.idle()&&idleFrames==before); // grace, not a bulk catch-up
        for(unsigned i=0;i<1000;i++)empty(3u*ms);
        assert(idleFrames-before==3u*format.rate);
    }
};

static void profiles() {
    for(uint32_t rate:{44100u,48000u})for(uint8_t bits:{uint8_t(16),uint8_t(24)})for(unsigned version:{2u,3u}) {
        const unsigned frames=version==2u?120u:(bits==16u?240u:160u);
        Fixture f(rate,bits,version,frames);
        f.longIdle(); // 3 s of healthy zero-packet WASAPI; wire sample cadence exact
        assert(f.sourceFrames==0&&f.idleFrames==3u*rate);
        f.real(4u*ms,rate/100u,0.125f,true); // first actual device buffer may be discontinuous
        for(unsigned i=0;i<9;i++){
            // ordinary empty polls between 10 ms real buffers must not make
            // fake silence or time stretch the signal.
            f.empty(3u*ms);f.empty(3u*ms);f.real(4u*ms,rate/100u,0.25f);
        }
        assert(f.sourceFrames==rate/10u&&f.idleFrames==3u*rate);
        f.longIdle(); // healthy real->idle->real on the same packetizer/session
        f.real(3u*ms,rate/100u,0.5f);
        assert(f.sourceFrames==11u*rate/100u&&f.idleFrames==6u*rate);
        f.real(10u*ms,rate/100u,0.0f); // actual delivered digital zero differs from synthesized idle
        assert(f.sourceFrames==12u*rate/100u);
        assert(f.decoded+f.capture.pending_frames==f.nextFrame);
        assert(f.nextFrame==f.idleFrames+f.sourceFrames);
        assert(f.capture.dropped_packets==0&&f.capture.generated_packets==f.packets);
        // Post-first DATA_DISCONTINUITY stays unsafe, even after idle.
        assert(f.pacer.noteDevice(f.now+3u*ms,true)==Fault::Discontinuity);
        assert(f.decoded+f.capture.pending_frames==f.nextFrame); // rejected no injected samples
        std::printf("idle/signal/idle/signal exact %u/%u v%u-%u: %llu zero frames, %llu native frames, %llu contiguous packets\n",
            rate,static_cast<unsigned>(bits),version,frames,
            static_cast<unsigned long long>(f.idleFrames),static_cast<unsigned long long>(f.sourceFrames),
            static_cast<unsigned long long>(f.packets));
    }
}

static void failureAndRace() {
    StudioIdlePacer m(48000,0);
    // Actual nonzero samples in sibling Opus while PCM capture produces
    // nothing: no fake silence throughout the bounded mismatch interval.
    for(unsigned i=1;i<=25;i++) {
        const auto d=m.empty(i*10u*ms,i*10u*ms);
        assert(d.frames==0&&d.fault==Fault::None);
    }
    auto d=m.empty(260u*ms,260u*ms);
    assert(d.frames==0&&d.fault==Fault::SourceMismatch);

    StudioIdlePacer race(44100,0);
    assert(race.empty(100u*ms,0u).frames==0&&race.idle());
    assert(race.empty(120u*ms,0u).frames==882u);
    // Sibling can see a genuine signal first. Immediately withhold idle
    // zeroes while waiting for the PCM device and allow a real buffer to
    // arrive before a mismatch is confirmed.
    assert(race.empty(125u*ms,125u*ms).frames==0&&!race.idle());
    assert(race.noteDevice(145u*ms,false)==Fault::None);
    assert(race.empty(150u*ms,150u*ms).fault==Fault::None);
    assert(race.noteDevice(155u*ms,false)==Fault::None);
    assert(race.empty(156u*ms,0u).frames==0&&!race.idle());
    assert(race.empty(155u*ms,0u).fault==Fault::Clock);

    // The final Opus sample from already captured sound can arrive a
    // few ms after the final PCM buffer. Normal silence must not look
    // like a source mismatch while that stale sibling timestamp is recent.
    StudioIdlePacer quiet(48000,0);
    assert(quiet.noteDevice(100u*ms,false)==Fault::None);
    uint64_t generated=0;
    for(uint64_t wall=103u*ms;wall<1000u*ms;wall+=3u*ms){
        auto q=quiet.empty(wall,110u*ms);
        assert(q.fault==Fault::None);
        generated+=q.frames;
    }
    assert(generated>0&&quiet.idle());
    // Truly new Opus activity long after the last PCM buffer cannot
    // be hidden as healthy idle. The grace interval tolerates a short race.
    for(uint64_t wall=1000u*ms;wall<1250u*ms;wall+=10u*ms){
        auto q=quiet.empty(wall,wall);
        assert(q.fault==Fault::None&&q.frames==0);
    }
    auto missing=quiet.empty(1250u*ms,1250u*ms);
    assert(missing.fault==Fault::SourceMismatch&&missing.frames==0);

    StudioIdlePacer stall(48000,0);
    assert(stall.empty(100u*ms,0u).frames==0);
    assert(stall.empty(115u*ms,0u).frames==720u);
    assert(stall.empty(145u*ms,0u).frames==960u); // cap to 20 ms after a short delayed poll
    assert(stall.empty(150u*ms,0u).frames==720u); // bounded backlog catches up
    auto delayed=stall.empty(300u*ms,0u);
    assert(delayed.frames==0&&delayed.fault==Fault::Clock); // do not flood 150ms backlog
    StudioIdlePacer later(48000,0);
    assert(later.noteDevice(10u*ms,true)==Fault::None);
    assert(later.empty(110u*ms,0u).frames==0&&later.idle());
    assert(later.noteDevice(130u*ms,true)==Fault::Discontinuity);
}

int main() {
    profiles();failureAndRace();
    std::puts("Studio idle capture pacer: profiles, exact zero/sample interleave, native discontinuity and sibling mismatch: PASS");
}
