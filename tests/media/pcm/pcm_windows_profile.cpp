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
    // TRP3 is explicitly selected only at its matching frame count, never by
    // merely changing the legacy version or enabling the local permission.
    assert(!tv::selectStudioPCM(false,true,3,48000,16,240));
    assert(!tv::selectStudioPCM(true,false,3,48000,16,240));
    assert(!tv::selectStudioPCM(true,true,3,48000,16));
    assert(!tv::selectStudioPCM(true,true,3,48000,16,160));
    assert(!tv::selectStudioPCM(true,true,3,48000,24,240));
    assert(!tv::selectStudioPCM(true,true,2,48000,16,240));
    assert(!tv::selectStudioPCM(true,true,3,96000,16,240));
    assert(!tv::selectStudioPCM(true,true,3,48000,32,240));
    for (int rate : {44100,48000}) for (int bits : {16,24}) {
        const unsigned frames=bits==16?240u:160u;
        auto p=tv::selectStudioPCM(true,true,3,rate,bits,frames);
        assert(p && p->rate==static_cast<uint32_t>(rate) && p->bits==bits && p->version==3 && p->frames==frames);
        struct Sink { tv::StudioPCMProfile profile; unsigned n; };
        Sink sink{*p,0u};
        auto emit=[](void* ctx,const uint8_t* bytes,size_t len)->int {
            auto* s=static_cast<Sink*>(ctx);
            tr_pcm_format fmt{s->profile.rate,s->profile.bits};
            tr_pcm_position pos{};
            int32_t samples[TR_PCM_TX_MAX_SAMPLES]{};
            assert(len==TR_PCM_TX_MAX_PACKET);
            assert(tr_pcm_tx_decode(bytes,len,fmt,3,s->profile.frames,&pos,samples,TR_PCM_TX_MAX_SAMPLES));
            assert(!tr_pcm_decode(bytes,len,fmt,&pos,samples,TR_PCM_TX_MAX_SAMPLES));
            assert(pos.sequence==s->n && pos.frame_start==uint64_t(s->n)*s->profile.frames);
            for(unsigned i=0;i<s->profile.frames*2u;i++)
                assert(samples[i]==(s->profile.bits==24?1:0));
            ++s->n;
            return s->n==1u?0:1; // rejected packet advances the sample clock
        };
        tr_pcm_capture cap{};
        assert(!tr_pcm_capture_init_version(&cap,{p->rate,p->bits},3,120,{0,0},emit,&sink));
        assert(tr_pcm_capture_init_version(&cap,{p->rate,p->bits},p->version,p->frames,{0,0},emit,&sink));
        float data[TR_PCM_TX_MAX_SAMPLES]{};
        for(auto& value:data)value=1.0f/8388608.0f;
        assert(tr_pcm_capture_push(&cap,TR_PCM_CAPTURE_FLOAT32,data,frames-1,p->rate,0)==0);
        assert(cap.pending_frames==frames-1 && sink.n==0);
        assert(tr_pcm_capture_push(&cap,TR_PCM_CAPTURE_FLOAT32,data,1,p->rate,frames)==TR_PCM_CAPTURE_DISCONTINUITY);
        assert(tr_pcm_capture_push(&cap,TR_PCM_CAPTURE_FLOAT32,data,1,p->rate,frames-1)==0);
        assert(cap.generated_packets==1 && cap.dropped_packets==1 && cap.pending_frames==0);
        assert(tr_pcm_capture_push(&cap,TR_PCM_CAPTURE_FLOAT32,data,frames,p->rate,frames)==0);
        assert(cap.generated_packets==2 && cap.dropped_packets==1 && sink.n==2 && cap.next_packet_frame==2*frames);
    }
    std::puts("Windows gated profiles + portable pre-Opus capture adapter: PASS");
}
