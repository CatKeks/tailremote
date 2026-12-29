#include "support.h"
#include "../../src/sctp_internal.h"
#include "../../../shared/pcm_audio_wire.h"

typedef struct {
    endpoint_ctx_t base;
    unsigned pcm_count;
    uint16_t last_pcm_sid;
    uint8_t last_pcm[TR_PCM_MAX_PACKET];
    size_t last_pcm_len;
} studio_endpoint_ctx_t;

static void on_studio_packet(void *ctx, uint16_t sid, uint32_t ppid,
                             const uint8_t *data, size_t len)
{
    studio_endpoint_ctx_t *ep = (studio_endpoint_ctx_t *)ctx;
    CHECK(ppid == 53u && len <= sizeof(ep->last_pcm));
    ++ep->pcm_count;
    ep->last_pcm_sid = sid;
    ep->last_pcm_len = len;
    memcpy(ep->last_pcm, data, len);
}

static void make_studio_peer(sctp_ep_t *ep, int enabled)
{
    ep->wire = (wire_queue_t *)calloc(1, sizeof(*ep->wire));
    studio_endpoint_ctx_t *ctx = (studio_endpoint_ctx_t *)calloc(1, sizeof(*ctx));
    CHECK(ep->wire != NULL && ctx != NULL);
    ep->ctx = &ctx->base;
    ep->ctx->tx_wire = ep->wire;
    tailrtc_sctp_config_t cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.cb_ctx = ep->ctx;
    cfg.send_cb = wire_send_cb;
    cfg.on_dc_open = on_dc_open_cb;
    cfg.on_dc_message = on_dc_msg_cb;
    if (enabled) cfg.on_studio_pcm_message = on_studio_packet;
    ep->sctp = tailrtc_sctp_create(&cfg);
    CHECK(ep->sctp != NULL);
}

static void feed_studio_data(sctp_ep_t *ep, uint32_t vtag, uint32_t tsn, uint16_t sid,
                             uint16_t ssn, uint32_t ppid, uint8_t flags,
                             const uint8_t *data, size_t len, uint64_t now)
{
    uint8_t chunk[16u + 1024u] = {0};
    uint8_t packet[1500];
    size_t clen = 16u + len;
    size_t padded = (clen + 3u) & ~3u;
    CHECK(padded <= sizeof(chunk));
    chunk[1] = flags;
    put_be16(chunk + 2u, (uint16_t)clen);
    put_be32(chunk + 4u, tsn);
    put_be16(chunk + 8u, sid);
    put_be16(chunk + 10u, ssn);
    put_be32(chunk + 12u, ppid);
    memcpy(chunk + 16u, data, len);
    size_t length = build_raw_sctp_pkt(packet, sizeof(packet), vtag, chunk, padded);
    CHECK(tailrtc_sctp_feed_packet(ep->sctp, packet, length, now) == 0);
}

static size_t make_open(uint8_t *out, const char *label, uint8_t type, uint32_t reliability)
{
    memset(out, 0, 12u + strlen(label));
    out[0] = 3u; out[1] = type;
    put_be32(out + 4u, reliability);
    put_be16(out + 8u, (uint16_t)strlen(label));
    memcpy(out + 12u, label, strlen(label));
    return 12u + strlen(label);
}

static void exercise_studio_peer(int enabled)
{
    sctp_ep_t ep;
    make_studio_peer(&ep, enabled);
    studio_endpoint_ctx_t *ctx = (studio_endpoint_ctx_t *)ep.ctx;
    uint32_t vtag = 0u, tsn = 7000u;
    uint64_t now = 20000u;
    handshake_synthetic_peer(ep.sctp, ep.wire, 0x12345678u, tsn, now, &vtag, NULL, 1);
    ep.wire->tail = ep.wire->head;

    tr_pcm_format format = {48000u, 24u};
    tr_pcm_position pos = {17u, 123456789ULL};
    int32_t samples[TR_PCM_SAMPLES] = {0};
    samples[0] = -8388608; samples[1] = 8388607;
    uint8_t media[TR_PCM_MAX_PACKET];
    size_t media_len = tr_pcm_encode(media, sizeof(media), format, pos, samples, TR_PCM_SAMPLES);
    CHECK(media_len == sizeof(media));
    CHECK(tailrtc_sctp_try_send_studio_pcm(ep.sctp, media, media_len, now) == -1);

    /* An unreliable frame may reach the peer before OPEN. No legacy callback. */
    feed_studio_data(&ep, vtag, tsn++, 4u, 0u, 53u, 7u, media, media_len, now);
    CHECK(ctx->base.msg_count == 0 && ctx->pcm_count == 0);

    uint8_t open[80];
    // Unknown future versions must never be treated as normal channels.
    size_t olen = make_open(open, "studio-pcm-v4", 0x81u, 0u);
    feed_studio_data(&ep, vtag, tsn++, 10u, 0u, 50u, 3u, open, olen, now);
    CHECK(ep.sctp->studio_reserved_streams & (UINT64_C(1)<<10u));
    CHECK(ep.sctp->studio_pcm_stream_id==UINT16_MAX && ctx->base.dc_open_count==0 && !tailrtc_sctp_is_dc_open(ep.sctp));
    olen = make_open(open, "input", 0u, 0u);
    feed_studio_data(&ep, vtag, tsn++, 10u, 1u, 50u, 3u, open, olen, now);
    feed_studio_data(&ep, vtag, tsn++, 10u, 0u, 51u, 7u, (const uint8_t *)"v4-sentinel", 11u, now);
    CHECK(ctx->base.dc_open_count==0 && ctx->base.msg_count==0 && ctx->pcm_count==0);
    olen = make_open(open, "studio-pcm-v2", 0x81u, 0u);
    feed_studio_data(&ep, vtag, tsn++, 4u, 0u, 50u, 3u, open, olen, now);
    /* Even a valid PCM OPEN must not become the default control channel. */
    CHECK(ctx->base.dc_open_count == 0 && tailrtc_sctp_is_dc_open(ep.sctp) == 0);
    CHECK(tailrtc_sctp_enqueue_text(ep.sctp, "control", 7u) == -2);

    /* A same-stream attempt to re-open as input is ignored. Text, ordered
     * binary, malformed length and fragments do not reach either callback. */
    olen = make_open(open, "input", 0u, 0u);
    feed_studio_data(&ep, vtag, tsn++, 4u, 1u, 50u, 3u, open, olen, now);
    feed_studio_data(&ep, vtag, tsn++, 4u, 0u, 51u, 7u, (const uint8_t *)"click", 5u, now);
    feed_studio_data(&ep, vtag, tsn++, 4u, 2u, 53u, 3u, media, media_len, now);
    feed_studio_data(&ep, vtag, tsn++, 4u, 0u, 53u, 7u, media, media_len-1u, now);
    feed_studio_data(&ep, vtag, tsn++, 4u, 0u, 53u, 6u, media, 100u, now);
    feed_studio_data(&ep, vtag, tsn++, 4u, 0u, 53u, 5u, media+100u, media_len-100u, now);
    CHECK(ctx->base.dc_open_count == 0 && ctx->base.msg_count == 0 && ctx->pcm_count == 0);

    /* A partial-reliable channel with retransmits>0 is not accepted. Another
     * otherwise valid Studio stream cannot replace the single accepted one. */
    olen = make_open(open, "studio-pcm-v2", 0x81u, 1u);
    feed_studio_data(&ep, vtag, tsn++, 6u, 0u, 50u, 3u, open, olen, now);
    feed_studio_data(&ep, vtag, tsn++, 6u, 0u, 53u, 7u, media, media_len, now);
    CHECK(ctx->pcm_count == 0 && ctx->base.msg_count == 0);
    olen = make_open(open, "studio-pcm-v2", 0x81u, 0u);
    feed_studio_data(&ep, vtag, tsn++, 8u, 0u, 50u, 3u, open, olen, now);
    feed_studio_data(&ep, vtag, tsn++, 8u, 0u, 53u, 7u, media, media_len, now);
    CHECK(ctx->pcm_count == 0 && ctx->base.msg_count == 0);

    /* A normal input channel still operates and remains the default outbound path. */
    olen = make_open(open, "input", 0u, 0u);
    feed_studio_data(&ep, vtag, tsn++, 0u, 0u, 50u, 3u, open, olen, now);
    CHECK(ctx->base.dc_open_count == 1 && tailrtc_sctp_is_dc_open(ep.sctp) == 1);
    feed_studio_data(&ep, vtag, tsn++, 0u, 1u, 53u, 3u, media, media_len, now);
    CHECK(ctx->base.msg_count == 0);
    uint32_t media_tsn = tsn++;
    feed_studio_data(&ep, vtag, media_tsn, 4u, 0u, 53u, 7u, media, media_len, now);
    CHECK(ctx->pcm_count == (unsigned)enabled);
    if (enabled) {
        CHECK(ctx->last_pcm_sid == 4u && ctx->last_pcm_len == media_len);
        CHECK(!memcmp(ctx->last_pcm, media, media_len));
    }
    feed_studio_data(&ep, vtag, media_tsn, 4u, 0u, 53u, 7u, media, media_len, now);
    CHECK(ctx->pcm_count == (unsigned)enabled);
    feed_studio_data(&ep, vtag, tsn++, 0u, 2u, 51u, 3u, (const uint8_t *)"input-ok", 8u, now);
    CHECK(ctx->base.msg_count == 1);

    /* Across a lost TSN, complete unordered PCM is delivered immediately.
     * A second copy and eventual completion of the gap don't redeliver it. */
    uint32_t missing = tsn++;
    uint32_t after_gap = tsn++;
    feed_studio_data(&ep, vtag, after_gap, 4u, 0u, 53u, 7u, media, media_len, now);
    CHECK(ctx->pcm_count == 2u * (unsigned)enabled);
    feed_studio_data(&ep, vtag, after_gap, 4u, 0u, 53u, 7u, media, media_len, now);
    feed_studio_data(&ep, vtag, missing, 4u, 0u, 53u, 7u, media, media_len, now);
    CHECK(ctx->pcm_count == 3u * (unsigned)enabled);
    CHECK(ctx->base.msg_count == 1);

    ep.wire->tail = ep.wire->head;
    CHECK(tailrtc_sctp_enqueue_text(ep.sctp, "control", 7u) == 0);
    tailrtc_sctp_tick(ep.sctp, now);
    CHECK(ep.wire->head > ep.wire->tail);
    pkt_slot_t *sent = &ep.wire->pkts[(ep.wire->head - 1u) % WIRE_CAP];
    CHECK(sent->data[12] == 0u && get_be16(sent->data + 12u + 8u) == 0u);
    sctp_ep_destroy(&ep);
}

typedef struct {
    unsigned count;
    tr_pcm_position pos;
    int32_t samples[TR_PCM_SAMPLES];
} decoded_ctx_t;
static void decoded_cb(void *opaque, uint32_t sequence, uint64_t frame_start,
                       const int32_t *samples, size_t count)
{
    decoded_ctx_t *ctx = (decoded_ctx_t *)opaque;
    CHECK(count == TR_PCM_SAMPLES);
    ++ctx->count;
    ctx->pos.sequence = sequence;
    ctx->pos.frame_start = frame_start;
    memcpy(ctx->samples, samples, sizeof(ctx->samples));
}
static void test_session_receive_gate(void)
{
    decoded_ctx_t ctx = {0};
    tailrtc_config_t cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.user_data = &ctx;
    cfg.studio_pcm_rx_rate = 48000u;
    cfg.studio_pcm_rx_bits = 24u;
    cfg.on_studio_pcm_packet = decoded_cb;
    tailrtc_t *rtc = tailrtc_create(&cfg);
    CHECK(rtc != NULL);
    tr_pcm_format format = {48000u, 24u};
    tr_pcm_position pos = {7u, UINT64_C(0x1234567890)};
    int32_t samples[TR_PCM_SAMPLES] = {0};
    samples[0] = -8388608; samples[1] = 8388607;
    uint8_t packet[TR_PCM_MAX_PACKET];
    size_t size = tr_pcm_encode(packet, sizeof(packet), format, pos, samples, TR_PCM_SAMPLES);
    CHECK(size == sizeof(packet));
    /* Earlier synthetic config is now inactive by default too. */
    atomic_store(&rtc->connected, 1);
    tailrtc_sctp_studio_rx_state_cb(rtc, 1);
    CHECK(tailrtc_studio_pcm_activate_rx(rtc));
    tailrtc_sctp_studio_pcm_msg_cb(rtc, 4u, 51u, packet, size);
    tailrtc_sctp_studio_pcm_msg_cb(rtc, 4u, 53u, packet, size-1u);
    CHECK(ctx.count == 0u);
    tailrtc_sctp_studio_pcm_msg_cb(rtc, 4u, 53u, packet, size);
    CHECK(ctx.count == 1u);
    CHECK(ctx.pos.sequence == pos.sequence && ctx.pos.frame_start == pos.frame_start);
    CHECK(!memcmp(ctx.samples, samples, sizeof(samples)));
    format.rate = 44100u;
    CHECK(tr_pcm_encode(packet, sizeof(packet), format, pos, samples, TR_PCM_SAMPLES) == size);
    tailrtc_sctp_studio_pcm_msg_cb(rtc, 4u, 53u, packet, size);
    CHECK(ctx.count == 1u);
    tailrtc_destroy(rtc);

    /* No callback configured: even a valid packet is ignored. */
    memset(&cfg, 0, sizeof(cfg));
    rtc = tailrtc_create(&cfg);
    CHECK(rtc != NULL);
    tailrtc_sctp_studio_pcm_msg_cb(rtc, 4u, 53u, packet, size);
    CHECK(ctx.count == 1u);
    tailrtc_destroy(rtc);
}

void test_studio_pcm_receive_isolation(void)
{
    exercise_studio_peer(0);
    exercise_studio_peer(1);
    test_session_receive_gate();
}

/* Native outgoing PCM primitive: no retransmit, conservative FORWARD-TSN,
 * valid-cookie capability negotiation, bounded admission and control reserve. */
static void make_studio_tx_peer(sctp_ep_t *ep, int enabled)
{
    ep->wire = (wire_queue_t *)calloc(1, sizeof(*ep->wire));
    ep->ctx = (endpoint_ctx_t *)calloc(1, sizeof(*ep->ctx));
    CHECK(ep->wire && ep->ctx);
    ep->ctx->tx_wire = ep->wire;
    tailrtc_sctp_config_t cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.cb_ctx = ep->ctx;
    cfg.send_cb = wire_send_cb;
    cfg.on_dc_open = on_dc_open_cb;
    cfg.on_dc_message = on_dc_msg_cb;
    cfg.studio_pcm_tx_enabled = enabled;
    cfg.studio_pcm_tx_rate = 48000u;
    cfg.studio_pcm_tx_bits = 24u;
    ep->sctp = tailrtc_sctp_create(&cfg);
    CHECK(ep->sctp);
}

static void tx_handshake(sctp_ep_t *ep, int pr, uint32_t initial_tsn, uint64_t now,
                         uint32_t *vtag, uint32_t *sender_tsn)
{
    uint8_t init[24] = {1u};
    size_t sz = pr ? 24u : 20u;
    put_be16(init + 2u, (uint16_t)sz);
    put_be32(init + 4u, 0x12345678u);
    put_be32(init + 8u, 262144u);
    put_be16(init + 12u, 64u);
    put_be16(init + 14u, 64u);
    put_be32(init + 16u, initial_tsn);
    put_be16(init + 20u, 0xc000u);
    put_be16(init + 22u, 4u);
    uint8_t pkt[256];
    size_t plen = build_raw_sctp_pkt(pkt, sizeof(pkt), 0u, init, sz);
    CHECK(tailrtc_sctp_feed_packet(ep->sctp, pkt, plen, now) == 0);
    CHECK(ep->wire->head - ep->wire->tail == 1u);
    pkt_slot_t *ack = &ep->wire->pkts[ep->wire->tail++ % WIRE_CAP];
    CHECK(ack->data[12] == 2u && ack->len >= 12u + 24u + 48u);
    *vtag = get_be32(ack->data + 16u);
    *sender_tsn = get_be32(ack->data + 28u);
    CHECK(get_be32(ack->data + 36u) == (pr ? SCTP_COOKIE_MAGIC_PR : SCTP_COOKIE_MAGIC));
    uint8_t ce[52] = {10u};
    put_be16(ce + 2u, sizeof(ce));
    memcpy(ce + 4u, ack->data + 36u, 48u);
    plen = build_raw_sctp_pkt(pkt, sizeof(pkt), *vtag, ce, sizeof(ce));
    CHECK(tailrtc_sctp_feed_packet(ep->sctp, pkt, plen, now + 5u) == 0);
    CHECK(tailrtc_sctp_is_established(ep->sctp) == 1);
    CHECK(ep->sctp->peer_pr_sctp == pr);
    ep->wire->tail = ep->wire->head;
}

static void tx_sack_ranges(sctp_ep_t *ep, uint32_t vtag, uint32_t cum, uint32_t rwnd,
                    uint16_t lo1,uint16_t hi1,uint16_t lo2,uint16_t hi2,uint64_t now)
{
    uint8_t chunk[24] = {3u};
    CHECK(!lo2||lo1);
    size_t size = 16u+(lo1?4u:0u)+(lo2?4u:0u);
    put_be16(chunk + 2u, (uint16_t)size);
    put_be32(chunk + 4u, cum);
    put_be32(chunk + 8u, rwnd);
    put_be16(chunk + 12u,(lo1?1u:0u)+(lo2?1u:0u));
    if(lo1){put_be16(chunk+16u,lo1);put_be16(chunk+18u,hi1);}
    if(lo2){put_be16(chunk+20u,lo2);put_be16(chunk+22u,hi2);}
    uint8_t pkt[256];
    size_t plen = build_raw_sctp_pkt(pkt, sizeof(pkt), vtag, chunk, size);
    CHECK(tailrtc_sctp_feed_packet(ep->sctp, pkt, plen, now) == 0);
}
static void tx_sack(sctp_ep_t *ep, uint32_t vtag, uint32_t cum, uint32_t rwnd,
                    uint16_t gap, uint64_t now)
{
    tx_sack_ranges(ep,vtag,cum,rwnd,gap,gap,0,0,now);
}

static uint32_t assert_tx_data(sctp_ep_t *ep, uint16_t sid, uint8_t flags,
                               const uint8_t *data, size_t len)
{
    CHECK(ep->wire->tail < ep->wire->head);
    pkt_slot_t *pkt = &ep->wire->pkts[ep->wire->tail++ % WIRE_CAP];
    const uint8_t *ch = pkt->data + 12u;
    CHECK(ch[0] == 0u && ch[1] == flags);
    CHECK(get_be16(ch + 8u) == sid);
    CHECK(get_be16(ch + 2u) == 16u + len);
    CHECK(memcmp(ch + 16u, data, len) == 0);
    if (sid == 4u) CHECK(get_be32(ch + 12u) == 53u);
    return get_be32(ch + 4u);
}

/* While loss is outstanding only expected reliable input DATA or FORWARD-TSN
 * may be emitted. No SCTP retransmission may contain the stale PCM payload. */
static void assert_loss_wire(sctp_ep_t *ep, uint32_t control, uint32_t forward,
                             int expect_control, int expect_forward)
{
    unsigned ctrls = 0u, forwards = 0u;
    while (ep->wire->tail < ep->wire->head) {
        const uint8_t *ch = ep->wire->pkts[ep->wire->tail++ % WIRE_CAP].data + 12u;
        if (ch[0] == 0u) {
            CHECK(get_be16(ch + 8u) == 0u && get_be32(ch + 4u) == control);
            ctrls++;
        } else if (ch[0] == 192u) {
            CHECK(get_be16(ch + 2u) == 8u && get_be32(ch + 4u) == forward);
            forwards++;
        } else CHECK(ch[0] == 3u); /* delayed SACK */
    }
    CHECK((ctrls != 0u) == expect_control && (forwards != 0u) == expect_forward);
}

static void assert_studio_single_reduction(const uint8_t *pcm,size_t pcm_len)
{
    sctp_ep_t ep;
    make_studio_tx_peer(&ep,1);
    uint8_t open[80];
    uint32_t vtag=0,sender_tsn=0,peer_tsn=9000u;
    uint64_t now=40000u;
    tx_handshake(&ep,1,peer_tsn,now,&vtag,&sender_tsn);
    size_t n=make_open(open,"studio-pcm-v2",0x81u,0u);
    feed_studio_data(&ep,vtag,peer_tsn++,4u,0u,50u,3u,open,n,now);
    n=make_open(open,"input",0u,0u);
    feed_studio_data(&ep,vtag,peer_tsn++,0u,0u,50u,3u,open,n,now);
    CHECK(ep.sctp->studio_pcm_stream_id==4u);
    ep.wire->tail=ep.wire->head;
    tx_sack(&ep,vtag,sender_tsn+1u,262144u,0u,++now);
    const uint32_t first=ep.sctp->next_tsn;
    const uint32_t initial_cwnd=ep.sctp->cwnd;
    for(unsigned i=0;i<7u;i++){
        CHECK(tailrtc_sctp_try_send_studio_pcm(ep.sctp,pcm,pcm_len,now)==0);
        CHECK(assert_tx_data(&ep,4u,7u,pcm,pcm_len)==first+i);
    }
    // Two holes at ordinal 1 and 4, with staggered genuine new gap ACKs:
    // first hole fast event at ACK of 5; second at ACK of 7. Both are
    // inside one unrecovered window. No stale media retransmission.
    tx_sack_ranges(&ep,vtag,first-1u,262144u,2u,2u,0u,0u,++now);
    tx_sack_ranges(&ep,vtag,first-1u,262144u,2u,3u,0u,0u,++now);
    now+=201u; // real loss persists beyond the bounded RTT-age evidence
    tx_sack_ranges(&ep,vtag,first-1u,262144u,2u,3u,5u,5u,++now);
    CHECK(ep.sctp->studio_recovery_active&&ep.sctp->studio_recovery_exit==first+6u);
    CHECK(ep.sctp->tx_chunks[ep.sctp->tx_tail&SCTP_TX_MASK].abandoned);
    const uint32_t cut_cwnd=ep.sctp->cwnd;
    CHECK(cut_cwnd<initial_cwnd);
    assert_loss_wire(&ep,0u,first,0,1);
    tx_sack_ranges(&ep,vtag,first-1u,262144u,2u,3u,5u,6u,++now);
    tx_sack_ranges(&ep,vtag,first-1u,262144u,2u,3u,5u,7u,++now);
    CHECK(ep.sctp->tx_chunks[(ep.sctp->tx_tail+3u)&SCTP_TX_MASK].abandoned);
    CHECK(ep.sctp->studio_recovery_active&&ep.sctp->studio_recovery_exit==first+6u&&ep.sctp->cwnd==cut_cwnd);
    assert_loss_wire(&ep,0u,first,0,0);
    // Cumulative ACK crosses first loss, then the second can be skipped.
    tx_sack(&ep,vtag,first+2u,262144u,0u,++now);
    assert_loss_wire(&ep,0u,first+3u,0,1);
    tx_sack(&ep,vtag,first+6u,262144u,0u,++now);
    CHECK(!ep.sctp->studio_recovery_active&&!ep.sctp->studio_inflight&&!ep.sctp->flight_bytes);
    // Reordering supplies three genuine gap reports, but the missing packet
    // itself arrives soon thereafter within the measured age guard. Do not
    // signal congestion or abandon/retransmit it merely from gap reports.
    const uint32_t reordered_first=ep.sctp->next_tsn;
    const uint32_t before_reorder_cwnd=ep.sctp->cwnd;
    CHECK(ep.sctp->studio_srtt_ms>0u);
    for(unsigned i=0;i<4u;i++){
        CHECK(tailrtc_sctp_try_send_studio_pcm(ep.sctp,pcm,pcm_len,now)==0);
        CHECK(assert_tx_data(&ep,4u,7u,pcm,pcm_len)==reordered_first+i);
    }
    tx_sack_ranges(&ep,vtag,reordered_first-1u,262144u,2u,2u,0u,0u,++now);
    tx_sack_ranges(&ep,vtag,reordered_first-1u,262144u,2u,3u,0u,0u,++now);
    tx_sack_ranges(&ep,vtag,reordered_first-1u,262144u,2u,4u,0u,0u,++now);
    CHECK(ep.sctp->tx_chunks[ep.sctp->tx_tail&SCTP_TX_MASK].miss_indications==3u);
    CHECK(!ep.sctp->tx_chunks[ep.sctp->tx_tail&SCTP_TX_MASK].abandoned);
    CHECK(!ep.sctp->studio_recovery_active&&ep.sctp->cwnd>=before_reorder_cwnd);
    assert_loss_wire(&ep,0u,reordered_first,0,0);
    tx_sack(&ep,vtag,reordered_first+3u,262144u,0u,++now);
    CHECK(!ep.sctp->studio_inflight&&!ep.sctp->flight_bytes&&!ep.sctp->studio_recovery_active);
    CHECK(ep.sctp->cwnd>=before_reorder_cwnd);
    assert_loss_wire(&ep,0u,reordered_first,0,0);
    puts("Studio reordered but eventually ACKed packet stays within age guard; no false reduction: PASS");
    sctp_ep_destroy(&ep);
    puts("Studio one reduction per recovery point, both losses abandoned and no retransmit: PASS");
}

void test_studio_pcm_transmit_policy(void)
{
    uint8_t pcm[TR_PCM_MAX_PACKET], open[80];
    int32_t samples[TR_PCM_SAMPLES] = {0};
    const tr_pcm_format fmt = {48000u, 24u};
    const tr_pcm_position pos = {41u, 4920u};
    size_t pcm_len = tr_pcm_encode(pcm, sizeof(pcm), fmt, pos, samples, TR_PCM_SAMPLES);
    CHECK(pcm_len == sizeof(pcm));
    for (int pr = 0; pr <= 1; pr++) {
        sctp_ep_t ep;
        make_studio_tx_peer(&ep, 1);
        /* Force sender TSN wrap within the reliable/PCM loss scenario. */
        ep.sctp->local_init_tsn = UINT32_MAX - 2u;
        ep.sctp->next_tsn = ep.sctp->local_init_tsn;
        uint32_t vtag = 0u, sender_tsn = 0u, peer_tsn = 9000u;
        uint64_t now = 20000u;
        tx_handshake(&ep, pr, peer_tsn, now, &vtag, &sender_tsn);
        CHECK(tailrtc_sctp_try_send_studio_pcm(ep.sctp, pcm, pcm_len, now) == -1);
        size_t n = make_open(open, "studio-pcm-v2", 0x81u, 0u);
        feed_studio_data(&ep, vtag, peer_tsn++, 4u, 0u, 50u, 3u, open, n, now);
        CHECK(ep.ctx->dc_open_count == 0);
        if (!pr) {
            CHECK(tailrtc_sctp_try_send_studio_pcm(ep.sctp, pcm, pcm_len, now) == -1);
            CHECK(ep.sctp->studio_pcm_stream_id == UINT16_MAX);
            sctp_ep_destroy(&ep);
            continue;
        }
        CHECK(ep.sctp->studio_pcm_stream_id == 4u);
        n = make_open(open, "input", 0u, 0u);
        feed_studio_data(&ep, vtag, peer_tsn++, 0u, 0u, 50u, 3u, open, n, now);
        CHECK(ep.ctx->dc_open_count == 1);
        CHECK(ep.sctp->next_tsn == sender_tsn + 2u);
        ep.wire->tail = ep.wire->head;
        tx_sack(&ep, vtag, sender_tsn+1u, 262144u, 0u, ++now);

        uint32_t first = ep.sctp->next_tsn;
        CHECK(first == UINT32_MAX);
        pcm[12] = 1u;
        CHECK(tailrtc_sctp_try_send_studio_pcm(ep.sctp, pcm, pcm_len, now) == -1);
        pcm[12] = 2u;
        CHECK(tailrtc_sctp_try_send_studio_pcm(ep.sctp, pcm, pcm_len, now) == 0);
        CHECK(assert_tx_data(&ep, 4u, 7u, pcm, pcm_len) == first);
        CHECK(tailrtc_sctp_enqueue_text(ep.sctp, "hold", 4u) == 0);
        tailrtc_sctp_tick(ep.sctp, now);
        uint32_t ctrl = assert_tx_data(&ep, 0u, 3u, (const uint8_t *)"hold", 4u);
        CHECK(ctrl == first+1u);
        CHECK(tailrtc_sctp_try_send_studio_pcm(ep.sctp, pcm, pcm_len, now) == 0);
        uint32_t last = assert_tx_data(&ep, 4u, 7u, pcm, pcm_len);
        CHECK(last == ctrl+1u && ep.sctp->studio_inflight == 2u);

        /* Drop both PCM and reliable control. The T3 retry must abandon PCM,
         * retry control and advance FORWARD-TSN only through first PCM. */
        now += 201u;
        tailrtc_sctp_tick(ep.sctp, now);
        assert_loss_wire(&ep, ctrl, first, 1, 1);
        CHECK(ep.sctp->flight_bytes == 4u);
        now += ep.sctp->rto_ms + 1u;
        tailrtc_sctp_tick(ep.sctp, now);
        assert_loss_wire(&ep, ctrl, first, 1, 1);
        /* Acknowledge first skip, but not control: cannot skip last PCM. */
        tx_sack(&ep, vtag, first, 262144u, 0u, ++now);
        assert_loss_wire(&ep, ctrl, last, 0, 0);
        CHECK(ep.sctp->studio_inflight == 1u);
        tx_sack(&ep, vtag, ctrl, 262144u, 0u, ++now);
        assert_loss_wire(&ep, ctrl, last, 0, 1);
        tx_sack(&ep, vtag, last, 262144u, 0u, ++now);
        CHECK(ep.sctp->studio_inflight == 0u && ep.sctp->flight_bytes == 0u);

        /* Fast-loss detection follows the same no-retransmit rule. */
        CHECK(tailrtc_sctp_try_send_studio_pcm(ep.sctp, pcm, pcm_len, now) == 0);
        first = assert_tx_data(&ep, 4u, 7u, pcm, pcm_len);
        CHECK(tailrtc_sctp_enqueue_text(ep.sctp, "fast", 4u) == 0);
        tailrtc_sctp_tick(ep.sctp, now);
        ctrl = assert_tx_data(&ep, 0u, 3u, (const uint8_t *)"fast", 4u);
        // New-ACK evidence, not three identical/stale gap SACKs, triggers
        // PR abandonment. Retain the genuine loss/forward/no-retry checks.
        CHECK(tailrtc_sctp_enqueue_text(ep.sctp,"new1",4u)==0);
        tailrtc_sctp_tick(ep.sctp,now);
        uint32_t ctrl2=assert_tx_data(&ep,0u,3u,(const uint8_t *)"new1",4u);
        CHECK(tailrtc_sctp_enqueue_text(ep.sctp,"new2",4u)==0);
        tailrtc_sctp_tick(ep.sctp,now);
        uint32_t ctrl3=assert_tx_data(&ep,0u,3u,(const uint8_t *)"new2",4u);
        CHECK(ctrl2==ctrl+1u&&ctrl3==ctrl2+1u);
        for(int i=0;i<3;i++)tx_sack(&ep,vtag,first-1u,262144u,2u,++now);
        assert_loss_wire(&ep,ctrl,first,0,0);
        tx_sack_ranges(&ep,vtag,first-1u,262144u,2u,3u,0,0,++now);
        assert_loss_wire(&ep,ctrl,first,0,0);
        now+=201u;
        tx_sack_ranges(&ep,vtag,first-1u,262144u,2u,4u,0,0,++now);
        assert_loss_wire(&ep,ctrl,first,0,1);
        ctrl=ctrl3;
        tx_sack(&ep, vtag, ctrl, 262144u, 0u, ++now);
        CHECK(ep.sctp->studio_inflight == 0u && ep.sctp->flight_bytes == 0u);

        /* Zero-window and transport WANT_WRITE drop before TSN allocation:
         * reliable stream remains usable; no stale media queue is created. */
        tx_sack(&ep, vtag, ctrl, 0u, 0u, ++now);
        uint32_t next = ep.sctp->next_tsn;
        tailrtc_studio_admit_reason_t reason=TAILRTC_STUDIO_ADMIT_OTHER;
        CHECK(tailrtc_sctp_try_send_studio_pcm_reason(ep.sctp,pcm,pcm_len,now,&reason)==-2);
        CHECK(reason==TAILRTC_STUDIO_ADMIT_PEER);
        CHECK(ep.sctp->next_tsn == next && ep.wire->head == ep.wire->tail);
        tx_sack(&ep, vtag, ctrl, 262144u, 0u, ++now);
        ep.wire->want_write_count = 1;
        CHECK(tailrtc_sctp_try_send_studio_pcm_reason(ep.sctp,pcm,pcm_len,now,&reason)==-2);
        CHECK(reason==TAILRTC_STUDIO_ADMIT_DTLS);
        CHECK(ep.sctp->next_tsn == next && ep.sctp->tx_head == ep.sctp->tx_next_send);
        CHECK(tailrtc_sctp_try_send_studio_pcm(ep.sctp, pcm, pcm_len, now) == 0);
        CHECK(assert_tx_data(&ep, 4u, 7u, pcm, pcm_len) == next);
        tx_sack(&ep, vtag, next, 262144u, 0u, ++now);
        /* With no ACK the sender drops new PCM rather than growing ring/queue. */
        unsigned count = 0;
        while (tailrtc_sctp_try_send_studio_pcm_reason(ep.sctp,pcm,pcm_len,now,&reason)==0) count++;
        CHECK(reason==TAILRTC_STUDIO_ADMIT_FLIGHT||reason==TAILRTC_STUDIO_ADMIT_CWND);
        CHECK(count > 0u && count <= SCTP_STUDIO_MAX_INFLIGHT);
        CHECK(ep.sctp->studio_inflight == count && ep.sctp->tx_head == ep.sctp->tx_next_send);
        CHECK(ep.wire->head - ep.wire->tail == count);
        sctp_ep_destroy(&ep);
    }
    assert_studio_single_reduction(pcm,pcm_len);
    printf("Studio TX policy: PR negotiation, no PCM retransmits, safe FORWARD-TSN, control and backpressure, wrap: PASS\n");
}

void test_studio_pcm_session_queue_permission(void)
{
    tailrtc_config_t cfg;
    memset(&cfg, 0, sizeof(cfg));
    const tr_pcm_format fmt = {48000u, 24u};
    const tr_pcm_position pos = {0u, 0u};
    int32_t samples[TR_PCM_SAMPLES] = {0};
    uint8_t packet[TR_PCM_MAX_PACKET];
    size_t len = tr_pcm_encode(packet, sizeof(packet), fmt, pos, samples, TR_PCM_SAMPLES);
    CHECK(len == sizeof(packet));
    tailrtc_t *rtc = tailrtc_create(&cfg);
    CHECK(rtc && !tailrtc_studio_pcm_tx_ready(rtc));
    CHECK(tailrtc_studio_pcm_enqueue(rtc, packet, len) == -1);
    tailrtc_destroy(rtc);

    cfg.studio_pcm_tx_enabled = 1;
    cfg.studio_pcm_tx_rate = fmt.rate;
    cfg.studio_pcm_tx_bits = fmt.bits;
    cfg.studio_pcm_tx_queue_packets = 3u; /* invalid non-power-of-two */
    rtc = tailrtc_create(&cfg);
    CHECK(rtc && !tailrtc_studio_pcm_tx_ready(rtc));
    CHECK(tailrtc_studio_pcm_enqueue(rtc, packet, len) == -1);
    tailrtc_destroy(rtc);

    cfg.studio_pcm_tx_queue_packets = 8u;
    rtc = tailrtc_create(&cfg);
    CHECK(rtc && !tailrtc_studio_pcm_tx_ready(rtc)); /* not negotiated/connected */
    CHECK(tailrtc_studio_pcm_enqueue(rtc, packet, len) == -2);
    CHECK(tailrtc_studio_pcm_enqueue(rtc, packet, len-1u) == -1);
    tailrtc_studio_pcm_revoke_tx(rtc);
    tailrtc_sctp_studio_tx_state_cb(rtc, 1); /* late/stale DCEP callback cannot re-enable */
    CHECK(!tailrtc_studio_pcm_tx_ready(rtc));
    CHECK(tailrtc_studio_pcm_enqueue(rtc, packet, len) == -2);
    tailrtc_studio_pcm_stats_t stats;
    tailrtc_studio_pcm_get_stats(rtc, &stats);
    CHECK(stats.queued == 0u && stats.handed_to_dtls == 0u && stats.full_drops == 0u &&
          stats.stale_drops == 0u && stats.transport_drops == 0u && stats.revoked_drops == 0u);
    tailrtc_destroy(rtc);
    printf("Studio session queue permission: pre-negotiation, invalid config, revoke: PASS\n");
}

#ifdef TAILRTC_TEST_STUDIO_FRESH_RETRY
/* Exercise exact consumer and permanent revocation using deterministic mock
 * SCTP wire. No native capture/start thread; no socket data transmitted. */
void test_studio_deferred_revoke(void)
{
    sctp_ep_t ep;
    make_studio_tx_peer(&ep,1);
    uint32_t vtag=0u,sender_tsn=0u,peer_tsn=9000u;
    uint64_t now=20000u;
    tx_handshake(&ep,1,peer_tsn,now,&vtag,&sender_tsn);
    uint8_t open[80];
    size_t olen=make_open(open,"studio-pcm-v2",0x81u,0u);
    feed_studio_data(&ep,vtag,peer_tsn++,4u,0u,50u,3u,open,olen,now);
    CHECK(ep.sctp->studio_pcm_stream_id==4u);
    tx_sack(&ep,vtag,sender_tsn,262144u,0u,++now);
    ep.wire->tail=ep.wire->head;
    ep.sctp->cwnd=SCTP_STUDIO_CONTROL_RESERVE;
    uint32_t before=ep.sctp->next_tsn;

    tailrtc_config_t cfg={0};
    cfg.studio_pcm_tx_enabled=1;
    cfg.studio_pcm_tx_rate=48000u;cfg.studio_pcm_tx_bits=24u;
    cfg.studio_pcm_tx_queue_packets=8u;
    tailrtc_t *rtc=tailrtc_create(&cfg);CHECK(rtc&&rtc->studio_pcm_tx_queue);
    rtc->sctp=ep.sctp;
    atomic_store(&rtc->connected,1);
    tailrtc_sctp_studio_tx_state_cb(rtc,1);
    CHECK(tailrtc_studio_pcm_tx_ready(rtc));
    tr_pcm_format fmt={48000u,24u};
    tr_pcm_position pos={0u,0u};
    int32_t samples[TR_PCM_SAMPLES]={0};
    uint8_t packet[TR_PCM_MAX_PACKET];
    size_t len=tr_pcm_encode(packet,sizeof(packet),fmt,pos,samples,TR_PCM_SAMPLES);
    CHECK(len==sizeof(packet)&&tailrtc_studio_pcm_enqueue(rtc,packet,len)==0);
    tailrtc_test_drain_studio_pcm(rtc);
    CHECK(rtc->studio_pcm_retry_due_us&&atomic_load(&rtc->studio_pcm_retry_deferrals)==1u);
    CHECK(ep.sctp->next_tsn==before&&ep.wire->head==ep.wire->tail);
    CHECK(atomic_load(&rtc->studio_pcm_tx_queue->head)-atomic_load(&rtc->studio_pcm_tx_queue->tail)==1u);
#ifdef TAILRTC_TEST_STUDIO_FRESH_RETRY_ONCE
    // Time the second attempt as due. Same CWND rejection must consume,
    // not schedule a third attempt or assign a TSN.
    rtc->studio_pcm_retry_due_us=tailrtc_now_us();
    tailrtc_test_drain_studio_pcm(rtc);
    CHECK(!rtc->studio_pcm_retry_due_us&&atomic_load(&rtc->studio_pcm_retry_attempts)==1u);
    CHECK(atomic_load(&rtc->studio_pcm_tx_queue->head)==atomic_load(&rtc->studio_pcm_tx_queue->tail));
    CHECK(atomic_load(&rtc->studio_pcm_tx_transport_drops)==1u&&ep.sctp->next_tsn==before);
    CHECK(tailrtc_studio_pcm_enqueue(rtc,packet,len)==0);
    tailrtc_test_drain_studio_pcm(rtc);CHECK(rtc->studio_pcm_retry_due_us);
    CHECK(tailrtc_studio_pcm_enqueue(rtc,packet,len)==0);
    CHECK(tailrtc_studio_pcm_enqueue(rtc,packet,len)==0);
    // Occupancy grew to 3: release the held head immediately, even
    // before its retry timer. A following head may be newly deferred.
    tailrtc_test_drain_studio_pcm(rtc);
    CHECK(atomic_load(&rtc->studio_pcm_retry_growth_drops)==1u&&rtc->studio_pcm_retry_due_us);
    CHECK(atomic_load(&rtc->studio_pcm_tx_queue->head)-atomic_load(&rtc->studio_pcm_tx_queue->tail)==2u);
#endif
    // Revocation overrides the future retry deadline. Late readiness callback
    // cannot resurrect a held packet or assign any TSN.
    tailrtc_studio_pcm_revoke_tx(rtc);
    tailrtc_sctp_studio_tx_state_cb(rtc,1);
    tailrtc_test_drain_studio_pcm(rtc);
    CHECK(!tailrtc_studio_pcm_tx_ready(rtc)&&!rtc->studio_pcm_retry_due_us);
    CHECK(ep.sctp->next_tsn==before&&ep.wire->head==ep.wire->tail);
    CHECK(atomic_load(&rtc->studio_pcm_tx_queue->head)==atomic_load(&rtc->studio_pcm_tx_queue->tail));
    tailrtc_studio_pcm_stats_t stats;
    tailrtc_studio_pcm_get_stats(rtc,&stats);
#ifdef TAILRTC_TEST_STUDIO_FRESH_RETRY_ONCE
    CHECK(stats.queued==4u&&stats.revoked_drops==2u&&stats.transport_drops==2u&&stats.handed_to_dtls==0u&&stats.retry_recovered==0u);
#else
    CHECK(stats.queued==1u&&stats.revoked_drops==1u&&stats.handed_to_dtls==0u&&stats.retry_recovered==0u);
#endif
    rtc->sctp=NULL;
    tailrtc_destroy(rtc);
    sctp_ep_destroy(&ep);
    puts("Fresh retry: deferred packet revoked with no TSN, no handoff: PASS");
}
#endif

void test_studio_native_float_source(void)
{
    tailrtc_config_t cfg;
    memset(&cfg,0,sizeof(cfg));
    cfg.studio_pcm_tx_enabled=1;
    cfg.studio_pcm_tx_rate=48000u;
    cfg.studio_pcm_tx_bits=24u;
    tailrtc_t *rtc=tailrtc_create(&cfg);
    CHECK(rtc && !tailrtc_studio_source_create(rtc,48000u,24u)); /* not ready */
    /* Synthetic test authorizes queue without starting a network peer; check
     * the source bridge/packetizer independently from verified duplex tests. */
    atomic_store(&rtc->connected,1);
    tailrtc_sctp_studio_tx_state_cb(rtc,1);
    CHECK(!tailrtc_studio_source_create(rtc,44100u,24u));
    tailrtc_studio_source_t *source=tailrtc_studio_source_create(rtc,48000u,24u);
    CHECK(source);
    float left[TR_PCM_FRAMES]={0},right[TR_PCM_FRAMES]={0},interleaved[TR_PCM_SAMPLES]={0};
    left[0]=1.0f/8388608.0f;
    right[0]=-1.0f;
    interleaved[0]=-1.0f/8388608.0f;
    interleaved[1]=0.99999988f;
    CHECK(tailrtc_studio_source_push_float(source,left,right,37u,48000u)==0);
    CHECK(tailrtc_studio_source_push_float(source,left+37u,right+37u,83u,48000u)==0);
    CHECK(tailrtc_studio_source_push_float(source,interleaved,NULL,120u,44100u)==-1);
    CHECK(tailrtc_studio_source_push_float(source,interleaved,NULL,120u,48000u)==0);
    tr_pcm_format format={48000u,24u};
    uint8_t packet[TR_PCM_MAX_PACKET];
    int32_t out[TR_PCM_SAMPLES];
    tr_pcm_position pos;
    for(unsigned i=0;i<2u;++i) {
        int n=tr_pcm_spsc_pop(rtc->studio_pcm_tx_queue,tailrtc_now_us(),1000000u,packet,sizeof(packet),NULL);
        CHECK(n==(int)sizeof(packet));
        CHECK(tr_pcm_decode(packet,(size_t)n,format,&pos,out,TR_PCM_SAMPLES));
        CHECK(pos.sequence==i && pos.frame_start==(uint64_t)i*120u);
        CHECK(out[0]==(i? -1:1));
        CHECK(out[1]==(i?8388607:-8388608));
    }
    tailrtc_studio_source_destroy(source);
    CHECK(!tailrtc_studio_pcm_tx_ready(rtc));
    CHECK(!tailrtc_studio_source_create(rtc,48000u,24u));
    tailrtc_destroy(rtc);
    puts("Studio native float source adapter: planar/interleaved exact S24 and revoke: PASS");
}

void test_studio_rx_explicit_activation_and_revoke(void)
{
    decoded_ctx_t state = {0};
    tailrtc_config_t cfg;
    memset(&cfg,0,sizeof(cfg));
    cfg.user_data=&state;
    cfg.studio_pcm_rx_rate=48000u;
    cfg.studio_pcm_rx_bits=24u;
    cfg.on_studio_pcm_packet=decoded_cb;
    tailrtc_t *rtc=tailrtc_create(&cfg);
    CHECK(rtc && !tailrtc_studio_pcm_rx_ready(rtc) && !tailrtc_studio_pcm_activate_rx(rtc));
    tr_pcm_format fmt={48000u,24u};
    tr_pcm_position pos={42u,5040u};
    int32_t samples[TR_PCM_SAMPLES]={0};
    samples[0]=-8388608;
    uint8_t packet[TR_PCM_MAX_PACKET];
    size_t len=tr_pcm_encode(packet,sizeof(packet),fmt,pos,samples,TR_PCM_SAMPLES);
    CHECK(len==sizeof(packet));
    tailrtc_sctp_studio_pcm_msg_cb(rtc,4u,53u,packet,len);
    CHECK(state.count==0u);
    /* Simulate connected/accepted transport: stream readiness alone must not
     * activate a production reverse microphone/destination. */
    atomic_store(&rtc->connected,1);
    tailrtc_sctp_studio_rx_state_cb(rtc,1);
    CHECK(tailrtc_studio_pcm_rx_ready(rtc));
    tailrtc_sctp_studio_pcm_msg_cb(rtc,4u,53u,packet,len);
    CHECK(state.count==0u);
    CHECK(tailrtc_studio_pcm_activate_rx(rtc));
    tailrtc_sctp_studio_pcm_msg_cb(rtc,4u,53u,packet,len);
    CHECK(state.count==1u && state.pos.sequence==42u);
    tailrtc_studio_pcm_revoke_rx(rtc);
    CHECK(!tailrtc_studio_pcm_rx_ready(rtc));
    tailrtc_sctp_studio_rx_state_cb(rtc,1); /* late OPEN cannot reauthorize */
    CHECK(!tailrtc_studio_pcm_activate_rx(rtc));
    tailrtc_sctp_studio_pcm_msg_cb(rtc,4u,53u,packet,len);
    CHECK(state.count==1u);
    tailrtc_destroy(rtc);
    puts("Studio reverse RX consent: explicit activation and irreversible revoke: PASS");
}
