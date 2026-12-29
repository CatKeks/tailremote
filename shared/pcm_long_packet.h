/* Optional negotiated longer Studio PCM output packets. Legacy TRP2 remains unchanged. */
#ifndef TR_PCM_LONG_PACKET_H
#define TR_PCM_LONG_PACKET_H
#include "pcm_audio_wire.h"
#define TR_PCM_LONG_VERSION 3u
#define TR_PCM_LONG_S16_FRAMES 240u
#define TR_PCM_LONG_S24_FRAMES 160u
#define TR_PCM_TX_MAX_SAMPLES (TR_PCM_LONG_S16_FRAMES * TR_PCM_CHANNELS)
#define TR_PCM_TX_MAX_PACKET (TR_PCM_HEADER + TR_PCM_TX_MAX_SAMPLES * 2u)

/* Explicitly negotiated profile only. Zero-initialized TX config retains TRP2. */
static inline int tr_pcm_tx_profile_valid(tr_pcm_format f, unsigned version, unsigned frames) {
    if (!tr_pcm_format_valid(f)) return 0;
    if (version==0u || version==TR_PCM_VERSION) return frames==0u || frames==TR_PCM_FRAMES;
    return version==TR_PCM_LONG_VERSION && frames==(f.bits==16u?TR_PCM_LONG_S16_FRAMES:TR_PCM_LONG_S24_FRAMES);
}
static inline size_t tr_pcm_tx_encode(uint8_t *out,size_t cap,tr_pcm_format f,unsigned version,unsigned frames,
                                     tr_pcm_position pos,const int32_t *samples,size_t count) {
    if(!tr_pcm_tx_profile_valid(f,version,frames))return 0;
    if(version!=TR_PCM_LONG_VERSION)return tr_pcm_encode(out,cap,f,pos,samples,count);
    size_t n=TR_PCM_HEADER+(size_t)frames*TR_PCM_CHANNELS*(f.bits/8u);
    if(!out||!samples||count!=(size_t)frames*TR_PCM_CHANNELS||cap<n)return 0;
    for(size_t i=0;i<count;i++)if(samples[i]<tr_pcm_sample_min(f)||samples[i]>tr_pcm_sample_max(f))return 0;
    memcpy(out,"TRP3",4);
    tr_pcm_put32(out+4,pos.sequence);tr_pcm_put32(out+8,f.rate);
    out[12]=TR_PCM_CHANNELS;out[13]=f.bits==16u?TR_PCM_FMT_S16LE:TR_PCM_FMT_S24LE;
    out[14]=(uint8_t)frames;out[15]=(uint8_t)(frames>>8);
    tr_pcm_put32(out+16,(uint32_t)pos.frame_start);tr_pcm_put32(out+20,(uint32_t)(pos.frame_start>>32));
    size_t o=TR_PCM_HEADER;
    for(size_t i=0;i<count;i++){uint32_t v=(uint32_t)samples[i];out[o++]=(uint8_t)v;out[o++]=(uint8_t)(v>>8);if(f.bits==24u)out[o++]=(uint8_t)(v>>16);}
    return n;
}
static inline int tr_pcm_tx_decode(const uint8_t *p,size_t n,tr_pcm_format f,unsigned version,unsigned frames,
                                   tr_pcm_position *pos,int32_t *out,size_t count) {
    if(!tr_pcm_tx_profile_valid(f,version,frames))return 0;
    if(version!=TR_PCM_LONG_VERSION)return tr_pcm_decode(p,n,f,pos,out,count);
    size_t samples=(size_t)frames*TR_PCM_CHANNELS;
    if(!p||!pos||!out||count<samples||n!=TR_PCM_HEADER+samples*(f.bits/8u)||
       memcmp(p,"TRP3",4)||tr_pcm_get32(p+8)!=f.rate||p[12]!=TR_PCM_CHANNELS||
       p[13]!=(f.bits==16u?TR_PCM_FMT_S16LE:TR_PCM_FMT_S24LE)||
       p[14]!=(uint8_t)frames||p[15]!=(uint8_t)(frames>>8))return 0;
    uint32_t sign=f.bits==16u?0x8000u:0x800000u;
    size_t o=TR_PCM_HEADER;
    for(size_t i=0;i<samples;i++){uint32_t v=p[o++];v|=(uint32_t)p[o++]<<8;if(f.bits==24u)v|=(uint32_t)p[o++]<<16;out[i]=v>=sign?(int32_t)v-(int32_t)(2u*sign):(int32_t)v;}
    pos->sequence=tr_pcm_get32(p+4);pos->frame_start=(uint64_t)tr_pcm_get32(p+16)|((uint64_t)tr_pcm_get32(p+20)<<32);
    return 1;
}
#endif
