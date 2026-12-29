#include "../../../shared/pcm_long_packet.h"
#include "../../../shared/pcm_spsc.h"
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
/* Cross-language fixture for packaged viewer wire codec. Exact signed samples,
 * position near wrap, both rates/depths. No music, capture or device data. */
static int fixture(int argc,char **argv) {
    if (argc!=4) return 2;
    tr_pcm_format f={(uint32_t)strtoul(argv[2],NULL,10),(uint8_t)strtoul(argv[3],NULL,10)};
    unsigned frames=f.bits==16?240u:160u;
    if (!tr_pcm_tx_profile_valid(f,3,frames)) return 2;
    size_t count=frames*TR_PCM_CHANNELS;
    int32_t samples[TR_PCM_TX_MAX_SAMPLES]={0},decoded[TR_PCM_TX_MAX_SAMPLES]={0};
    uint8_t packet[TR_PCM_TX_MAX_PACKET];
    tr_pcm_position pos={UINT32_MAX,UINT64_C(0xfedcba9876543210)},got={0,0};
    int32_t lo=tr_pcm_sample_min(f),hi=tr_pcm_sample_max(f);
    for(size_t i=0;i<count;i++){
        switch(i%8u){
            case 0:samples[i]=lo;break;
            case 1:samples[i]=hi;break;
            case 2:samples[i]=-1;break;
            case 3:samples[i]=0;break;
            case 4:samples[i]=1;break;
            case 5:samples[i]=lo+(int32_t)i;break;
            case 6:samples[i]=hi-(int32_t)i;break;
            default:samples[i]=-(int32_t)(i*17u);break;
        }
    }
    if(!strcmp(argv[1],"emit")){
        size_t len=tr_pcm_tx_encode(packet,sizeof packet,f,3,frames,pos,samples,count);
        return len&&fwrite(packet,1,len,stdout)==len?0:1;
    }
    if(!strcmp(argv[1],"check")){
        size_t len=984u;
        if(fread(packet,1,len,stdin)!=len||fgetc(stdin)!=EOF)return 1;
        return tr_pcm_tx_decode(packet,len,f,3,frames,&got,decoded,TR_PCM_TX_MAX_SAMPLES)&&
            got.sequence==pos.sequence&&got.frame_start==pos.frame_start&&
            !memcmp(samples,decoded,count*sizeof(int32_t))?0:1;
    }
    return 2;
}
int main(int argc,char **argv) {
    if(argc!=1)return fixture(argc,argv);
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
#ifdef TAILRTC_TEST_STUDIO_FRESH_RETRY
        assert(tr_pcm_spsc_init_version(&q,2,3));
        assert(tr_pcm_spsc_push(&q,packet,len,1000));
        packet[4]^=1u;
        assert(tr_pcm_spsc_push(&q,packet,len,2000));
        assert(!tr_pcm_spsc_push(&q,packet,len,3000)); // original cap, no overwrite
        uint64_t stamp=0;
        assert(tr_pcm_spsc_peek_fresh(&q,5000,20000,copy,sizeof(copy),&stamp)==984&&stamp==1000);
        uint8_t held[TR_PCM_TX_MAX_PACKET];
        memcpy(held,copy,len);
        assert(tr_pcm_spsc_peek_fresh(&q,19000,20000,copy,sizeof(copy),&stamp)==984&&stamp==1000);
        assert(!memcmp(copy,held,len)); // retry never renews queue age or changes data
        assert(tr_pcm_spsc_peek_fresh(&q,21001,20000,copy,sizeof(copy),&stamp)==984&&stamp==2000);
        assert(atomic_load(&q.stale_drops)==1u && !memcmp(copy,packet,len)); // head expired
        tr_pcm_spsc_consume_peeked(&q);
        assert(tr_pcm_spsc_pop(&q,22000,20000,copy,sizeof(copy),NULL)==0);
        packet[4]^=1u;
#endif
        len=tr_pcm_encode(packet,sizeof(packet),f,pos,samples,TR_PCM_SAMPLES);
        assert(len==tr_pcm_packet_size(f));
        assert(!tr_pcm_spsc_push(&q,packet,len,3));
        assert(!tr_pcm_tx_decode(packet,len,f,3,frames,&got,decoded,TR_PCM_TX_MAX_SAMPLES));
        assert(tr_pcm_tx_decode(packet,len,f,0,0,&got,decoded,TR_PCM_TX_MAX_SAMPLES));
    }
    puts("Long packet wire profiles and disjoint queue versions PASS");
    return 0;
}
