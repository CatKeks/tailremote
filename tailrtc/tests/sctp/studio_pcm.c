#include "support.h"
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

    /* An unreliable frame may reach the peer before OPEN. No legacy callback. */
    feed_studio_data(&ep, vtag, tsn++, 4u, 0u, 53u, 7u, media, media_len, now);
    CHECK(ctx->base.msg_count == 0 && ctx->pcm_count == 0);

    uint8_t open[80];
    size_t olen = make_open(open, "studio-pcm-v2", 0x81u, 0u);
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
