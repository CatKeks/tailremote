/* Local synthetic browser receive-gate fixture. No camera, microphone or
 * audio device is used. Only test-supplied SDP and integer packets. */
#include "session/support.h"
#include "../../shared/pcm_long_packet.h"

#define STUDIO_TEST_SEQ 17u
#define STUDIO_TEST_FRAME UINT64_C(0x123456789abcdef0)
#define STUDIO_TEST_MASK 7u

typedef struct {
    _Atomic unsigned opens;
    _Atomic unsigned control;
    _Atomic unsigned valid_mask;
    _Atomic unsigned sent_mask;
    _Atomic unsigned errors;
    _Atomic unsigned probes;
    int load_mode;
    int explicit_packet_profile;
    tr_pcm_format fmt;
    unsigned version,frames;
    size_t lengths[3];
    uint8_t packets[3][TR_PCM_MAX_PACKET];
} fixture_t;

static void opened(void *opaque, const char *label)
{
    fixture_t *fx = (fixture_t *)opaque;
    if (!label || strcmp(label, "input") != 0) atomic_fetch_add(&fx->errors, 1u);
    atomic_fetch_add(&fx->opens, 1u);
}

static void control_message(void *opaque, const uint8_t *data, size_t len)
{
    fixture_t *fx = (fixture_t *)opaque;
    if (fx->load_mode && len == 5u && memcmp(data,"probe",5u)==0) {
        atomic_fetch_add(&fx->probes,1u); return;
    }
    unsigned old = atomic_load(&fx->control);
    const char *expected = old == 0u ? "control-ping" : "control-done";
    if (old >= 2u || len != strlen(expected) || memcmp(data, expected, len) != 0)
        atomic_fetch_add(&fx->errors, 1u);
    atomic_fetch_add(&fx->control, 1u);
}

static void pcm_message(void *opaque, uint32_t seq, uint64_t frame_start,
                         const int32_t *samples, size_t count)
{
    fixture_t *fx = (fixture_t *)opaque;
    uint32_t idx = seq - STUDIO_TEST_SEQ;
    if (idx >= 3u || count != TR_PCM_SAMPLES ||
        frame_start != STUDIO_TEST_FRAME + (uint64_t)idx * TR_PCM_FRAMES) {
        atomic_fetch_add(&fx->errors, 1u);
        return;
    }
    int32_t limit = fx->fmt.bits == 16u ? 32768 : 8388608;
    for (size_t i = 0; i < count; i++) {
        int32_t value = i == 0u ? -limit : i == 1u ? limit - 1 :
            (int32_t)((i * 37u + idx * 11u) % 1000u) - 500;
        if (samples[i] != value) {
            atomic_fetch_add(&fx->errors, 1u);
            return;
        }
    }
    unsigned bit = 1u << idx;
    if ((atomic_load(&fx->valid_mask) & bit) != 0u) {
        atomic_fetch_add(&fx->errors, 1u);
        return;
    }
    /* Copy synthetic samples from the native I/O receive callback, then
     * publish to the fixture main thread. It is the one independent
     * producer invoking the same queue API as future native capture. */
    tr_pcm_position pos = {seq, frame_start};
    fx->lengths[idx] = tr_pcm_encode(fx->packets[idx], sizeof(fx->packets[idx]), fx->fmt, pos, samples, count);
    if (!fx->lengths[idx]) {
        atomic_fetch_add(&fx->errors, 1u);
        return;
    }
    atomic_fetch_or_explicit(&fx->valid_mask, bit, memory_order_release);
}

/* Synthetic ffmpeg-generated 8s H264 and constant bitrate Opus fixture
 * (packed by the test script). No proprietary/user media, no device access. */
typedef struct { const uint8_t *data; uint32_t len; uint8_t key; } load_packet_t;
typedef struct { uint8_t *bytes; load_packet_t video[240], audio[400]; } load_media_t;

static void read_load_media(load_media_t *m,const char *path)
{
    memset(m,0,sizeof(*m));
    if(!path)return;
    FILE *f=fopen(path,"rb");CHECK(f);
    CHECK(fseek(f,0,SEEK_END)==0);
    long n=ftell(f);CHECK(n>12&&n<16*1024*1024);
    CHECK(fseek(f,0,SEEK_SET)==0);
    m->bytes=(uint8_t*)malloc((size_t)n);CHECK(m->bytes);
    CHECK(fread(m->bytes,1,(size_t)n,f)==(size_t)n);fclose(f);
    CHECK(memcmp(m->bytes,"SIM1",4)==0&&tr_pcm_get32(m->bytes+4)==240u&&tr_pcm_get32(m->bytes+8)==400u);
    size_t off=12;
    for(unsigned i=0;i<640u;i++){
        CHECK(off+5u<=(size_t)n);
        uint32_t len=tr_pcm_get32(m->bytes+off);uint8_t key=m->bytes[off+4u];off+=5u;
        CHECK(len>0u&&off+len<=(size_t)n);
        load_packet_t *p=i<240u?&m->video[i]:&m->audio[i-240u];
        p->data=m->bytes+off;p->len=len;p->key=key;
        if(i>=240u)CHECK(len<=TAILRTC_AUDIO_MAX_PAYLOAD);
        off+=len;
    }
    CHECK(off==(size_t)n);
}

static void reply_probes(tailrtc_t *rtc,fixture_t *fx,unsigned *answered)
{
    const unsigned count=atomic_load(&fx->probes);
    while(*answered<count) {
        char msg[40];int n=snprintf(msg,sizeof(msg),"probe-ack:%u",*answered);
        CHECK(n>0&&n<(int)sizeof(msg));
        CHECK(tailrtc_send_datachannel(rtc,msg,(size_t)n)==0);
        (*answered)++;
    }
}

/* Test-only 8s full-rate program-output producer. No audio device/speaker
 * or user input, no production transport changes. Emulates batches arriving
 * each 10ms using the explicitly selected packetization cadence. */
static void run_load(tailrtc_t *rtc, fixture_t *fx,const char *media_path)
{
    uint64_t deadline = tailrtc_now_ms()+15000u;
    while ((atomic_load(&fx->control)<1u || !tailrtc_studio_pcm_tx_ready(rtc)) &&
           tailrtc_now_ms()<deadline && !atomic_load(&fx->errors)) test_usleep(1000u);
    CHECK(atomic_load(&fx->control)==1u && tailrtc_studio_pcm_tx_ready(rtc));
    /* A packet of the other wire version must not cross this TX gate. */
    int32_t zeros[TR_PCM_TX_MAX_SAMPLES]={0};
    uint8_t wrong[TR_PCM_TX_MAX_PACKET];
    unsigned badver=fx->version==TR_PCM_LONG_VERSION?TR_PCM_VERSION:TR_PCM_LONG_VERSION;
    unsigned badframes=badver==TR_PCM_VERSION?TR_PCM_FRAMES:(fx->fmt.bits==16u?TR_PCM_LONG_S16_FRAMES:TR_PCM_LONG_S24_FRAMES);
    size_t badlen=tr_pcm_tx_encode(wrong,sizeof(wrong),fx->fmt,badver,badframes,(tr_pcm_position){0,0},zeros,badframes*TR_PCM_CHANNELS);
    CHECK(badlen&&tailrtc_studio_pcm_enqueue(rtc,wrong,badlen)==-1);
    CHECK(tailrtc_send_datachannel(rtc,"control-pong",12u)==0);
    if(fx->explicit_packet_profile){
        char profile[64];
        int plen=snprintf(profile,sizeof(profile),"profile:%u/%u/%u/%u",fx->version,fx->frames,fx->fmt.rate,fx->fmt.bits);
        CHECK(plen>0&&plen<(int)sizeof(profile)&&tailrtc_send_datachannel(rtc,profile,(size_t)plen)==0);
    }
    load_media_t media;read_load_media(&media,media_path);
    uint64_t start=tailrtc_now_us()+100000u;
    if(media.bytes)tailrtc_set_media_clock(rtc,start*1000u);
    unsigned generated=0, admitted=0,video_idx=0,video_enqueued=0,video_rejected=0,opus_idx=0,opus_queued=0,probe_acked=0;

    for (unsigned batch=1u;batch<=800u;batch++) {
        const uint64_t due=start+(uint64_t)batch*10000u;
        while (tailrtc_now_us()<due && !atomic_load(&fx->errors)) test_usleep(500u);
        CHECK(!atomic_load(&fx->errors));
        // Integer sample accumulation handles 44.1k/48k identically and
        // advances sequence on every attempt, including queue rejection.
        const unsigned total=(unsigned)(((uint64_t)batch*fx->fmt.rate/100u)/fx->frames);
        while (generated<total) {
            uint8_t bytes[TR_PCM_TX_MAX_PACKET];
            int32_t samples[TR_PCM_TX_MAX_SAMPLES];
            for (unsigned j=0;j<fx->frames*TR_PCM_CHANNELS;j++)
                samples[j]=fx->explicit_packet_profile?(int32_t)((((uint64_t)generated*fx->frames*TR_PCM_CHANNELS+j)*31u)%10000u)-5000:(int32_t)((generated*17u+j*31u)%10000u)-5000;
            tr_pcm_position pos={generated,(uint64_t)generated*fx->frames};
            size_t len=tr_pcm_tx_encode(bytes,sizeof(bytes),fx->fmt,fx->version,fx->frames,pos,samples,fx->frames*TR_PCM_CHANNELS);
            CHECK(len>0u);
            if(tailrtc_studio_pcm_enqueue(rtc,bytes,len)==0)admitted++;
            generated++;
        }
        if(media.bytes)reply_probes(rtc,fx,&probe_acked);
        if(media.bytes){
            const unsigned vtarget=(batch*30u)/100u,atarget=batch/2u;
            while(video_idx<vtarget) {
                const load_packet_t *pkt=&media.video[video_idx];
                tailrtc_video_frame_t frame={0};
                frame.codec=TAILRTC_CODEC_H264;frame.data=pkt->data;frame.len=pkt->len;
                frame.rtp_timestamp_90khz=(uint32_t)(start*90u/1000u)+video_idx*3000u;
                frame.is_keyframe=pkt->key;
                if(tailrtc_send_video_frame_ex(rtc,&frame)>0)video_enqueued++;else video_rejected++;
                video_idx++;
            }
            while(opus_idx<atarget) {
                const load_packet_t *pkt=&media.audio[opus_idx];
                if(tailrtc_send_audio_packet(rtc,pkt->data,pkt->len,(uint32_t)(start*48u/1000u)+opus_idx*960u)==0)opus_queued++;
                opus_idx++;
            }
        }
    }
    const uint64_t generated_us=tailrtc_now_us()-start;
    const uint64_t finish_at=tailrtc_now_us()+500000u;
    while(tailrtc_now_us()<finish_at){if(media.bytes)reply_probes(rtc,fx,&probe_acked);test_usleep(1000u);} // drain bounded queue
    CHECK(tailrtc_send_datachannel(rtc,"load-done",9u)==0);
    deadline=tailrtc_now_ms()+15000u;
    while(atomic_load(&fx->control)<2u && tailrtc_now_ms()<deadline && !atomic_load(&fx->errors)){
        if(media.bytes)reply_probes(rtc,fx,&probe_acked);
        test_usleep(1000u);
    }
    if(media.bytes)reply_probes(rtc,fx,&probe_acked);
    CHECK(atomic_load(&fx->control)==2u && !atomic_load(&fx->errors));
    CHECK(atomic_load(&fx->opens)==1u); // only input callback, never unknown PCM lanes
    CHECK(tailrtc_send_datachannel(rtc,"done-ack",8u)==0);
    test_usleep(500000u);
    tailrtc_studio_pcm_revoke_tx(rtc);
    tailrtc_studio_pcm_stats_t stats;
    tailrtc_studio_pcm_get_stats(rtc,&stats);
    CHECK(stats.queued==admitted);
    CHECK(stats.queued==stats.handed_to_dtls+stats.transport_drops+stats.stale_drops+stats.revoked_drops);
    CHECK(stats.transport_drops==stats.cwnd_drops+stats.flight_drops+stats.peer_drops+
          stats.control_drops+stats.dtls_drops+stats.other_drops);
    fprintf(stderr,"load_metrics version=%u frames_per_packet=%u packet_bytes=%u generated=%u elapsed_us=%llu admitted=%u handed=%u full_drop=%u stale_drop=%u transport_drop=%u revoked_drop=%u cwnd_drop=%u flight_drop=%u peer_drop=%u control_drop=%u dtls_drop=%u other_drop=%u probes=%u\n",
            fx->version,fx->frames,TR_PCM_HEADER+fx->frames*TR_PCM_CHANNELS*(fx->fmt.bits/8u),
            generated,(unsigned long long)generated_us,admitted,stats.handed_to_dtls,stats.full_drops,
            stats.stale_drops,stats.transport_drops,stats.revoked_drops,stats.cwnd_drops,stats.flight_drops,
            stats.peer_drops,stats.control_drops,stats.dtls_drops,stats.other_drops,atomic_load(&fx->probes));
#ifdef TAILRTC_TEST_STUDIO_AGE_METRICS
    fprintf(stderr,"age_metrics queue_high_water=%u pre_age_max_us=%u handoff_age_max_us=%u handoff_age_p95_upper_us=%u\n",
            stats.queue_high_water,stats.pre_age_max_us,stats.handoff_age_max_us,stats.handoff_age_p95_upper_us);
    CHECK(stats.queue_high_water<=8u&&stats.handoff_age_p95_upper_us<=stats.handoff_age_max_us);
#else
    fprintf(stderr,"age_metrics queue_high_water=0 pre_age_max_us=0 handoff_age_max_us=0 handoff_age_p95_upper_us=0\n");
#endif
#ifdef TAILRTC_TEST_STUDIO_FRESH_RETRY
    fprintf(stderr,"retry_metrics variant=1 deferrals=%u attempts=%u recovered=%u expired=%u max_age_us=%u growth_drops=%u\n",
            stats.retry_deferrals,stats.retry_attempts,stats.retry_recovered,stats.retry_expired,stats.retry_max_age_us,stats.retry_growth_drops);
    CHECK(stats.retry_recovered<=stats.retry_deferrals && stats.retry_expired<=stats.retry_deferrals &&
          stats.retry_max_age_us<=20000u);
#else
    fprintf(stderr,"retry_metrics variant=0 deferrals=0 attempts=0 recovered=0 expired=0 max_age_us=0 growth_drops=0\n");
#endif
    tailrtc_stats_t media_stats;
    tailrtc_get_stats(rtc,&media_stats);
    fprintf(stderr,"load_media video_attempts=%u video_enqueued=%u video_rejected=%u video_packets=%llu video_bytes=%llu video_frames=%llu opus_attempts=%u opus_queued=%u opus_packets=%llu opus_bytes=%llu video_slab_drops=%llu probe_acks=%u\n",
            video_idx,video_enqueued,video_rejected,(unsigned long long)media_stats.packets_sent,(unsigned long long)media_stats.bytes_sent,
            (unsigned long long)media_stats.frames_sent,opus_idx,opus_queued,(unsigned long long)media_stats.audio_packets_sent,
            (unsigned long long)media_stats.audio_bytes_sent,(unsigned long long)media_stats.slab_drops,probe_acked);
    if(media.bytes){CHECK(video_idx==240u&&opus_idx==400u);free(media.bytes);}
    tailrtc_destroy(rtc);
    puts("PASS");
}

int main(int argc, char **argv)
{
    CHECK(argc == 4 || ((argc == 5 || argc == 7 || argc == 8) && strcmp(argv[4],"load")==0));
    const int load=argc>=5;
    const unsigned version=argc>=7?(unsigned)strtoul(argv[5],NULL,10):TR_PCM_VERSION;
    const unsigned frames=argc>=7?(unsigned)strtoul(argv[6],NULL,10):TR_PCM_FRAMES;
    const char *media_path=argc==8?argv[7]:NULL;
    tr_pcm_format fmt = {(uint32_t)strtoul(argv[1], NULL, 10), (uint8_t)strtoul(argv[2], NULL, 10)};
    CHECK(tr_pcm_format_valid(fmt));
    CHECK((version==TR_PCM_VERSION||version==TR_PCM_LONG_VERSION)&&tr_pcm_tx_profile_valid(fmt,version,frames));
    int enabled = strcmp(argv[3], "1") == 0;
    CHECK(enabled || strcmp(argv[3], "0") == 0);
    CHECK(!load || enabled);
    static char offer[65536];
    static char answer[65536];
    size_t size = fread(offer, 1u, sizeof(offer) - 1u, stdin);
    CHECK(size > 0u && size < sizeof(offer) - 1u && feof(stdin) && !ferror(stdin));
    CHECK(memchr(offer, '\0', size) == NULL);
    offer[size] = '\0';

    fixture_t fx;
    atomic_init(&fx.opens, 0u);
    atomic_init(&fx.control, 0u);
    atomic_init(&fx.valid_mask, 0u);
    atomic_init(&fx.sent_mask, 0u);
    atomic_init(&fx.errors, 0u);
    atomic_init(&fx.probes,0u);
    fx.load_mode=load;
    fx.explicit_packet_profile=argc>=7;
    fx.fmt = fmt;fx.version=version;fx.frames=frames;
    memset(fx.lengths, 0, sizeof(fx.lengths));
    tailrtc_config_t cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.user_data = &fx;
    cfg.on_datachannel_open = opened;
    cfg.on_datachannel_message = control_message;
    cfg.mtu = 1200u;
    if(media_path){cfg.max_bitrate_bps=2800000u;cfg.min_bitrate_bps=500000u;}
    if (enabled) {
        if(!load) {
            cfg.studio_pcm_rx_rate = fmt.rate;
            cfg.studio_pcm_rx_bits = fmt.bits;
            cfg.on_studio_pcm_packet = pcm_message;
        }
        cfg.studio_pcm_tx_enabled = 1;
        cfg.studio_pcm_tx_rate = fmt.rate;
        cfg.studio_pcm_tx_bits = fmt.bits;
        cfg.studio_pcm_tx_version = (uint8_t)version;
        cfg.studio_pcm_tx_frames = (uint16_t)frames;
    }
    tailrtc_t *rtc = tailrtc_create(&cfg);
    CHECK(rtc != NULL);
    CHECK(!tailrtc_studio_pcm_tx_ready(rtc));
    const char *host_ips[] = {"127.0.0.1"};
    CHECK(tailrtc_handle_offer(rtc, offer, host_ips, 1u, answer, sizeof(answer)) == 0);
    size_t answer_size = strlen(answer);
    printf("%zu\n", answer_size);
    CHECK(fwrite(answer, 1u, answer_size, stdout) == answer_size);
    CHECK(fflush(stdout) == 0);
    if(load) { run_load(rtc,&fx,media_path); return 0; }

    unsigned expect_mask = enabled ? STUDIO_TEST_MASK : 0u;
    uint64_t deadline = tailrtc_now_ms() + 15000u;
    int ping_replied = 0, first_replied = 0, done_replied = 0;
    uint64_t done_at = 0;
    while (tailrtc_now_ms() < deadline && !atomic_load(&fx.errors)) {
        unsigned pending = atomic_load_explicit(&fx.valid_mask, memory_order_acquire) &
                           ~atomic_load(&fx.sent_mask);
        for (unsigned i = 0; i < 3u; ++i) {
            unsigned bit = 1u << i;
            if (pending & bit) {
                CHECK(tailrtc_studio_pcm_enqueue(rtc, fx.packets[i], fx.lengths[i]) == 0);
                atomic_fetch_or(&fx.sent_mask, bit);
            }
        }
        unsigned control = atomic_load(&fx.control);
        if (control >= 1u && !ping_replied) {
            if (enabled && !tailrtc_studio_pcm_rx_ready(rtc)) {
                test_usleep(2000u);
                continue;
            }
            /* Fixture owner authorizes only after its explicit control stage;
             * actual production must use authenticated UI/destination approval. */
            if (enabled) CHECK(tailrtc_studio_pcm_activate_rx(rtc));
            CHECK(tailrtc_send_datachannel(rtc, "control-pong", 12u) == 0);
            ping_replied = 1;
        }
        if (enabled && ping_replied && (atomic_load(&fx.sent_mask) & 1u) && !first_replied) {
            CHECK(tailrtc_send_datachannel(rtc, "studio-first-ok", 15u) == 0);
            first_replied = 1;
        }
        if (control == 2u && atomic_load(&fx.valid_mask) == expect_mask &&
            atomic_load(&fx.sent_mask) == expect_mask && !done_replied) {
            tailrtc_studio_pcm_revoke_rx(rtc);
            CHECK(!tailrtc_studio_pcm_rx_ready(rtc) && !tailrtc_studio_pcm_activate_rx(rtc));
            CHECK(tailrtc_send_datachannel(rtc, "done-ack", 8u) == 0);
            done_replied = 1;
            done_at = tailrtc_now_ms();
        }
        if (done_replied && tailrtc_now_ms() - done_at > 500u) break;
        test_usleep(2000u);
    }
    tailrtc_studio_pcm_revoke_tx(rtc);
    CHECK(!tailrtc_studio_pcm_tx_ready(rtc));
    if (enabled) CHECK(tailrtc_studio_pcm_enqueue(rtc, fx.packets[0], fx.lengths[0]) == -2);
    tailrtc_studio_pcm_stats_t tx_stats;
    tailrtc_studio_pcm_get_stats(rtc, &tx_stats);
    CHECK(tx_stats.queued == (enabled ? 3u : 0u));
    CHECK(tx_stats.handed_to_dtls == (enabled ? 3u : 0u));
    CHECK(tx_stats.full_drops == 0u && tx_stats.stale_drops == 0u &&
          tx_stats.transport_drops == 0u && tx_stats.revoked_drops == 0u);
    CHECK(!tx_stats.cwnd_drops&&!tx_stats.flight_drops&&!tx_stats.peer_drops&&
          !tx_stats.control_drops&&!tx_stats.dtls_drops&&!tx_stats.other_drops);
    fprintf(stderr, "studio producer queue: queued=%u handed=%u full_drop=%u stale_drop=%u transport_drop=%u revoked_drop=%u\n",
            tx_stats.queued, tx_stats.handed_to_dtls, tx_stats.full_drops, tx_stats.stale_drops,
            tx_stats.transport_drops, tx_stats.revoked_drops);
    tailrtc_destroy(rtc);
    unsigned opens = atomic_load(&fx.opens), control = atomic_load(&fx.control);
    unsigned mask = atomic_load(&fx.valid_mask), sent = atomic_load(&fx.sent_mask), errors = atomic_load(&fx.errors);
    fprintf(stderr, "studio browser fixture: enabled=%d rate=%u bits=%u opens=%u controls=%u rx_mask=%u tx_mask=%u errors=%u\n",
            enabled, (unsigned)fmt.rate, (unsigned)fmt.bits, opens, control, mask, sent, errors);
    CHECK(opens == 1u && control == 2u && mask == expect_mask && sent == expect_mask && errors == 0u && done_replied);
    puts("PASS");
    return 0;
}
