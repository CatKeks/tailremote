#include "../../../shared/pcm_long_packet.h"
#include "../../../shared/pcm_spsc.h"
#include <assert.h>
#include <stdio.h>
int main(void) {
    for (unsigned bits=16;bits<=24;bits+=8) {
        tr_pcm_format f={48000u,(uint8_t)bits};
        unsigned frames=bits==16?240:160;
        int32_t samples[TR_PCM_TX_MAX_SAMPLES]={0},decoded[TR_PCM_TX_MAX_SAMPLES]={0};
        uint8_t packet[TR_PCM_TX_MAX_PACKET],copy[TR_PCM_TX_MAX_PACKET];
        tr_pcm_position pos={0xffffffffu,UINT64_C(0xffffffffffffffff)}, got={0,0};
        size_t count=frames*TR_PCM_CHANNELS;
        samples[0]=tr_pcm_sample_min(f);samples[1]=tr_pcm_sample_max(f);
        assert(!tr_pcm_tx_profile_valid(f,3,120));
        assert(!tr_pcm_tx_profile_valid(f,2,frames));
        size_t len=tr_pcm_tx_encode(packet,sizeof(packet),f,3,frames,pos,samples,count);
        assert(len==984);
        assert(tr_pcm_tx_decode(packet,len,f,3,frames,&got,decoded,TR_PCM_TX_MAX_SAMPLES));
        assert(got.sequence==pos.sequence&&got.frame_start==pos.frame_start);
        assert(!memcmp(samples,decoded,count*sizeof(int32_t)));
        assert(!tr_pcm_tx_decode(packet,len,f,2,120,&got,decoded,TR_PCM_TX_MAX_SAMPLES));
        assert(!tr_pcm_tx_decode(packet,len-1,f,3,frames,&got,decoded,TR_PCM_TX_MAX_SAMPLES));
        packet[14]=120;
        assert(!tr_pcm_tx_decode(packet,len,f,3,frames,&got,decoded,TR_PCM_TX_MAX_SAMPLES));
        packet[14]=(uint8_t)frames;
        tr_pcm_spsc q;
        assert(tr_pcm_spsc_init(&q,8));
        assert(!tr_pcm_spsc_push(&q,packet,len,1));
        assert(tr_pcm_spsc_init_version(&q,8,3));
        assert(tr_pcm_spsc_push(&q,packet,len,1));
        assert(tr_pcm_spsc_pop(&q,2,20000,copy,sizeof(copy),NULL)==984);
        assert(memcmp(copy,packet,len)==0);
        len=tr_pcm_encode(packet,sizeof(packet),f,pos,samples,TR_PCM_SAMPLES);
        assert(len==tr_pcm_packet_size(f));
        assert(!tr_pcm_spsc_push(&q,packet,len,3));
        assert(!tr_pcm_tx_decode(packet,len,f,3,frames,&got,decoded,TR_PCM_TX_MAX_SAMPLES));
        assert(tr_pcm_tx_decode(packet,len,f,0,0,&got,decoded,TR_PCM_TX_MAX_SAMPLES));
    }
    puts("Long packet wire profiles and disjoint queue versions PASS");
    return 0;
}
