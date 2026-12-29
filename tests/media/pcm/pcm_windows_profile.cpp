#include "../../../windows/host/rtc/StudioPCMOptions.h"
#include "../../../shared/pcm_capture.h"
#include <cassert>
#include <cstdio>

int main() {
    assert(!tv::selectStudioMic(false,false,2,48000,16));
    assert(!tv::selectStudioMic(true,true,2,48000,16));
    assert(!tv::selectStudioMic(true,false,2,44100,16));
    assert(!tv::selectStudioMic(true,false,2,48000,24));
    assert(tv::selectStudioMic(true,false,2,48000,16));
    assert(!tv::selectStudioPCM(false,true,2,48000,24));
    assert(!tv::selectStudioPCM(true,false,2,48000,24));
    assert(!tv::selectStudioPCM(true,true,1,48000,24));
    assert(!tv::selectStudioPCM(true,true,2,96000,24));
    assert(!tv::selectStudioPCM(true,true,2,48000,32));
    for (int rate : {44100,48000}) for (int bits : {16,24}) {
        auto p=tv::selectStudioPCM(true,true,2,rate,bits);
        assert(p && p->rate==static_cast<uint32_t>(rate) && p->bits==static_cast<uint8_t>(bits));
        tr_pcm_capture packetizer{};
        auto emit=[](void* ctx,const uint8_t* bytes,size_t len)->int {
            auto* selected=static_cast<tv::StudioPCMProfile*>(ctx);
            tr_pcm_format fmt{selected->rate,selected->bits};
            tr_pcm_position pos{};
            int32_t samples[TR_PCM_SAMPLES]{};
            assert(tr_pcm_decode(bytes,len,fmt,&pos,samples,TR_PCM_SAMPLES));
            assert(samples[0]==(selected->bits==24?1:0)); // true pre-S16 float precision
            return 1;
        };
        assert(tr_pcm_capture_init(&packetizer,{p->rate,p->bits},{0,0},emit,&*p));
        float data[TR_PCM_SAMPLES]{};
        data[0]=1.0f/8388608.0f;
        assert(tr_pcm_capture_push(&packetizer,TR_PCM_CAPTURE_FLOAT32,data,120,p->rate,0)==0);
        assert(packetizer.generated_packets==1 && packetizer.dropped_packets==0);
    }
    std::puts("Windows gated profile + portable pre-Opus capture adapter: PASS");
}
