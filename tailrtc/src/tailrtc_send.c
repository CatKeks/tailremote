#include "tailrtc_internal.h"
#include "../../shared/pcm_capture.h"
#include <stdlib.h>

#include <string.h>
#if defined(__APPLE__)
#include <time.h>
#endif

uint64_t tailrtc_media_now_ms(void)
{
#if defined(__APPLE__)
    return clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / 1000000ULL;
#else
    return tailrtc_now_ms();
#endif
}

void tailrtc_set_media_clock(tailrtc_t *rtc, uint64_t host_time_ns)
{
    if (!rtc) {
        return;
    }
    uint64_t now_ms = host_time_ns / 1000000ULL;
    uint64_t seconds = host_time_ns / 1000000000ULL;
    uint64_t remainder = host_time_ns % 1000000000ULL;
    tailrtc_mutex_lock(&rtc->send_lock);
    rtc->rtp_sender.clock_mono_ms = now_ms;
    rtc->rtp_sender.clock_rtp_ts = (uint32_t)(seconds * 90000ULL + remainder * 90000ULL / 1000000000ULL);
    rtc->audio_rtp_sender.clock_mono_ms = now_ms;
    rtc->audio_rtp_sender.clock_rtp_ts = (uint32_t)(seconds * 48000ULL + remainder * 48000ULL / 1000000000ULL);
    tailrtc_mutex_unlock(&rtc->send_lock);
}

int tailrtc_send_audio_packet(tailrtc_t *rtc,
                              const uint8_t *opus_data,
                              size_t len,
                              uint32_t rtp_ts_48khz)
{
    if (!rtc || !opus_data || len == 0 || len > TAILRTC_AUDIO_MAX_PAYLOAD) {
        return -1;
    }
    if (!atomic_load_explicit(&rtc->connected, memory_order_acquire) ||
        !atomic_load_explicit(&rtc->audio_enabled, memory_order_acquire)) {
        return 0;
    }

    tailrtc_mutex_lock(&rtc->audio_lock);
    uint32_t head = atomic_load_explicit(&rtc->audio_head, memory_order_relaxed);
    uint32_t tail = atomic_load_explicit(&rtc->audio_tail, memory_order_acquire);
    if ((head - tail) >= TAILRTC_AUDIO_RING_SLOTS) {
        tailrtc_mutex_unlock(&rtc->audio_lock);
        return -2;
    }
    tailrtc_audio_slot_t *slot = &rtc->audio_ring[head & TAILRTC_AUDIO_RING_MASK];
    memcpy(slot->data, opus_data, len);
    slot->len = (uint16_t)len;
    slot->rtp_ts = rtp_ts_48khz;
    atomic_store_explicit(&rtc->audio_head, head + 1u, memory_order_release);
    tailrtc_mutex_unlock(&rtc->audio_lock);

    tailrtc_wake_io_thread(rtc);
    return 0;
}

typedef struct slab_emit_ctx_s {
    tailrtc_t *rtc;
    uint32_t cur_idx;
    uint8_t hdr_len;
    uint8_t twcc_offset;
    uint64_t enqueue_ms;
    uint64_t pkts_added;
    int emit_failed;
} slab_emit_ctx_t;

static uint8_t *slab_acquire_cb(void *vctx, size_t *out_cap)
{
    slab_emit_ctx_t *ctx = (slab_emit_ctx_t *)vctx;
    uint8_t *buf = tailrtc_slab_acquire_write(&ctx->rtc->tx_slab, &ctx->cur_idx);
    if (!buf) {
        ctx->emit_failed = 1;
        *out_cap = 0;
        return NULL;
    }
    *out_cap = TAILRTC_SLAB_SLOT_SIZE - 32u; /* leave headroom for SRTP auth tag */
    return buf;
}

static int slab_commit_cb(void *vctx, size_t pkt_len)
{
    slab_emit_ctx_t *ctx = (slab_emit_ctx_t *)vctx;
    if (pkt_len == 0 || pkt_len > TAILRTC_SLAB_SLOT_SIZE - 32u) {
        ctx->emit_failed = 1;
        return -1;
    }

    tailrtc_slab_commit_write_ex(
        &ctx->rtc->tx_slab,
        ctx->cur_idx,
        (uint16_t)pkt_len,
        ctx->hdr_len,
        ctx->twcc_offset,
        ctx->enqueue_ms);
    ctx->pkts_added++;
    if (ctx->pkts_added == 1u || (ctx->pkts_added & 31u) == 0u) {
        tailrtc_wake_io_thread(ctx->rtc);
    }
    return 0;
}

uint32_t tailrtc_video_frame_packet_count(const tailrtc_rtp_sender_t *sender,
                                          const tailrtc_video_frame_t *frame)
{
    if (!sender || !frame || !frame->data || frame->len == 0) {
        return 0u;
    }
    tailrtc_nal_cursor_t cursor = { frame->data, frame->len, 0, frame->is_avcc ? 1 : 0 };
    size_t nal_len = 0;
    if (!tailrtc_nal_next(&cursor, NULL, &nal_len)) {
        return 0u;
    }

    size_t max_pay = tailrtc_rtp_effective_max_payload(sender);
    if (max_pay <= 3u) {
        return UINT32_MAX;
    }

    uint64_t total = 0u;
    int is_h265 = (frame->codec == TAILRTC_CODEC_H265);
    if (frame->is_keyframe) {
        if (is_h265) {
            if (frame->vps && frame->vps_len > 0 &&
                frame->sps && frame->sps_len > 0 &&
                frame->pps && frame->pps_len > 0) {
                size_t ap_len = 2u + (2u + frame->vps_len) + (2u + frame->sps_len) + (2u + frame->pps_len);
                total += (ap_len <= max_pay && frame->vps_len >= 2u &&
                          frame->sps_len >= 2u && frame->pps_len >= 2u) ? 1u : 3u;
            }
        } else {
            if (frame->sps && frame->sps_len > 0 &&
                frame->pps && frame->pps_len > 0) {
                size_t stap_len = 1u + 2u + frame->sps_len + 2u + frame->pps_len;
                total += (stap_len <= max_pay) ? 1u : 2u;
            }
        }
    }

    do {
        if (nal_len <= max_pay) {
            total += 1u;
        } else if (is_h265) {
            if (nal_len <= 2u) {
                total += 1u;
            } else {
                size_t max_frag = max_pay - 3u;
                size_t pay = nal_len - 2u;
                total += (uint64_t)((pay + max_frag - 1u) / max_frag);
            }
        } else {
            size_t max_frag = max_pay - 2u;
            size_t pay = nal_len - 1u;
            total += (uint64_t)((pay + max_frag - 1u) / max_frag);
        }
    } while (tailrtc_nal_next(&cursor, NULL, &nal_len));

    return (total > UINT32_MAX) ? UINT32_MAX : (uint32_t)total;
}

int tailrtc_send_video_frame_ex(tailrtc_t *rtc, const tailrtc_video_frame_t *frame)
{
    if (!rtc || !frame || !frame->data || frame->len == 0) {
        return -1;
    }
    if (!atomic_load_explicit(&rtc->connected, memory_order_acquire) ||
        !atomic_load_explicit(&rtc->video_enabled, memory_order_acquire)) {
        return 0;
    }
    if (!atomic_load_explicit(&rtc->srtp, memory_order_acquire)) {
        return 0;
    }

    slab_emit_ctx_t ctx;
    memset(&ctx, 0, sizeof(ctx));
    ctx.rtc = rtc;
    ctx.enqueue_ms = tailrtc_now_ms();

    tailrtc_mutex_lock(&rtc->send_lock);
    uint32_t need_pkts = tailrtc_video_frame_packet_count(&rtc->rtp_sender, frame);
    uint32_t used_slots = tailrtc_slab_used(&rtc->tx_slab);
    uint32_t free_slots = (used_slots < TAILRTC_SLAB_SLOTS) ? (TAILRTC_SLAB_SLOTS - used_slots) : 0u;
    if (need_pkts > free_slots) {
        tailrtc_mutex_unlock(&rtc->send_lock);
        atomic_fetch_add_explicit(&rtc->tx_slab.drops, 1u, memory_order_relaxed);
        if (need_pkts > TAILRTC_SLAB_SLOTS) {
            atomic_store_explicit(&rtc->slab_oversized_stepdown, 1, memory_order_release);
        }
        atomic_store_explicit(&rtc->slab_kf_pending, 1, memory_order_release);
        tailrtc_wake_io_thread(rtc);
        return -1;
    }
    ctx.hdr_len = (uint8_t)tailrtc_rtp_sender_header_len(&rtc->rtp_sender);
    ctx.twcc_offset = tailrtc_rtp_sender_twcc_offset(&rtc->rtp_sender);

    if (frame->is_keyframe) {
        atomic_store_explicit(&rtc->slab_kf_pending, 0, memory_order_release);
    }

    int pkts;
    if (frame->codec == TAILRTC_CODEC_H265) {
        pkts = tailrtc_h265_packetize_frame(
            &rtc->rtp_sender,
            frame->data, frame->len,
            frame->is_avcc,
            frame->rtp_timestamp_90khz,
            frame->is_keyframe,
            frame->vps, frame->vps_len,
            frame->sps, frame->sps_len,
            frame->pps, frame->pps_len,
            slab_acquire_cb,
            slab_commit_cb,
            &ctx);
    } else {
        pkts = tailrtc_h264_packetize_frame(
            &rtc->rtp_sender,
            frame->data, frame->len,
            frame->is_avcc,
            frame->rtp_timestamp_90khz,
            frame->is_keyframe,
            frame->sps, frame->sps_len,
            frame->pps, frame->pps_len,
            slab_acquire_cb,
            slab_commit_cb,
            &ctx);
    }
    if (pkts > 0) {
        rtc->rtp_sender.last_rtp_mono_ms = tailrtc_media_now_ms();
    }
    tailrtc_mutex_unlock(&rtc->send_lock);

    if (ctx.pkts_added > 0) {
        if (pkts > 0) {
            tailrtc_mutex_lock(&rtc->stats_lock);
            rtc->frames_sent++;
            if (frame->is_keyframe) {
                rtc->keyframes_sent++;
            }
            tailrtc_mutex_unlock(&rtc->stats_lock);
        }
        tailrtc_wake_io_thread(rtc);
    }

    if (pkts < 0 && ctx.emit_failed) {
        atomic_store_explicit(&rtc->slab_kf_pending, 1, memory_order_release);
        tailrtc_wake_io_thread(rtc);
    }

    return pkts;
}

int tailrtc_studio_pcm_rx_ready(const tailrtc_t *rtc)
{
    return rtc && rtc->config.on_studio_pcm_packet &&
        atomic_load_explicit(&rtc->connected, memory_order_acquire) &&
        atomic_load_explicit(&rtc->studio_pcm_rx_stream_ready, memory_order_acquire) &&
        !atomic_load_explicit(&rtc->studio_pcm_rx_revoked, memory_order_acquire) &&
        !atomic_load_explicit(&rtc->stop_flag, memory_order_acquire);
}

int tailrtc_studio_pcm_activate_rx(tailrtc_t *rtc)
{
    if (!tailrtc_studio_pcm_rx_ready(rtc)) return 0;
    atomic_store_explicit(&rtc->studio_pcm_rx_active, 1, memory_order_release);
    return tailrtc_studio_pcm_rx_ready(rtc);
}

void tailrtc_studio_pcm_revoke_rx(tailrtc_t *rtc)
{
    if (!rtc) return;
    atomic_store_explicit(&rtc->studio_pcm_rx_revoked, 1, memory_order_release);
    atomic_store_explicit(&rtc->studio_pcm_rx_active, 0, memory_order_release);
    atomic_store_explicit(&rtc->studio_pcm_rx_stream_ready, 0, memory_order_release);
}

int tailrtc_studio_pcm_tx_ready(const tailrtc_t *rtc)
{
    return rtc && rtc->studio_pcm_tx_queue &&
        atomic_load_explicit(&rtc->connected, memory_order_acquire) &&
        atomic_load_explicit(&rtc->studio_pcm_tx_stream_ready, memory_order_acquire) &&
        !atomic_load_explicit(&rtc->studio_pcm_tx_revoked, memory_order_acquire) &&
        !atomic_load_explicit(&rtc->stop_flag, memory_order_acquire);
}

int tailrtc_studio_pcm_enqueue(tailrtc_t *rtc, const uint8_t *packet, size_t len)
{
    if (!rtc || !rtc->studio_pcm_tx_queue || !packet) return -1;
    tr_pcm_format expected = {rtc->config.studio_pcm_tx_rate, rtc->config.studio_pcm_tx_bits};
    int32_t samples[TR_PCM_TX_MAX_SAMPLES];
    tr_pcm_position pos;
    if (!tr_pcm_tx_decode(packet,len,expected,rtc->config.studio_pcm_tx_version,rtc->config.studio_pcm_tx_frames,&pos,samples,TR_PCM_TX_MAX_SAMPLES))return -1;
    if (!tailrtc_studio_pcm_tx_ready(rtc)) return -2;
    if (!tr_pcm_spsc_push(rtc->studio_pcm_tx_queue, packet, len, tailrtc_now_us())) return -2;
    atomic_fetch_add_explicit(&rtc->studio_pcm_tx_queued, 1u, memory_order_relaxed);
    tailrtc_wake_io_thread(rtc);
    return 0;
}

void tailrtc_studio_pcm_revoke_tx(tailrtc_t *rtc)
{
    if (!rtc) return;
    atomic_store_explicit(&rtc->studio_pcm_tx_revoked, 1, memory_order_release);
    atomic_store_explicit(&rtc->studio_pcm_tx_stream_ready, 0, memory_order_release);
    tailrtc_wake_io_thread(rtc);
}

void tailrtc_studio_pcm_get_stats(const tailrtc_t *rtc, tailrtc_studio_pcm_stats_t *out)
{
    if (!out) return;
    memset(out, 0, sizeof(*out));
    if (!rtc || !rtc->studio_pcm_tx_queue) return;
    out->queued = atomic_load_explicit(&rtc->studio_pcm_tx_queued, memory_order_relaxed);
    out->handed_to_dtls = atomic_load_explicit(&rtc->studio_pcm_tx_handed, memory_order_relaxed);
    out->full_drops = atomic_load_explicit(&rtc->studio_pcm_tx_queue->full_drops, memory_order_relaxed);
    out->stale_drops = atomic_load_explicit(&rtc->studio_pcm_tx_queue->stale_drops, memory_order_relaxed);
    out->transport_drops = atomic_load_explicit(&rtc->studio_pcm_tx_transport_drops, memory_order_relaxed);
    out->revoked_drops = atomic_load_explicit(&rtc->studio_pcm_tx_revoked_drops, memory_order_relaxed);
    out->cwnd_drops = atomic_load_explicit(&rtc->studio_pcm_tx_admission_drops[TAILRTC_STUDIO_ADMIT_CWND],memory_order_relaxed);
    out->flight_drops = atomic_load_explicit(&rtc->studio_pcm_tx_admission_drops[TAILRTC_STUDIO_ADMIT_FLIGHT],memory_order_relaxed);
    out->peer_drops = atomic_load_explicit(&rtc->studio_pcm_tx_admission_drops[TAILRTC_STUDIO_ADMIT_PEER],memory_order_relaxed);
    out->control_drops = atomic_load_explicit(&rtc->studio_pcm_tx_admission_drops[TAILRTC_STUDIO_ADMIT_CONTROL],memory_order_relaxed);
    out->dtls_drops = atomic_load_explicit(&rtc->studio_pcm_tx_admission_drops[TAILRTC_STUDIO_ADMIT_DTLS],memory_order_relaxed);
    out->other_drops = atomic_load_explicit(&rtc->studio_pcm_tx_admission_drops[TAILRTC_STUDIO_ADMIT_OTHER],memory_order_relaxed);
#ifdef TAILRTC_TEST_STUDIO_AGE_METRICS
    out->queue_high_water=atomic_load_explicit(&rtc->studio_pcm_tx_queue->high_water,memory_order_relaxed);
    out->pre_age_max_us=atomic_load_explicit(&rtc->studio_pcm_pre_age_max_us,memory_order_relaxed);
    out->handoff_age_max_us=atomic_load_explicit(&rtc->studio_pcm_handoff_age_max_us,memory_order_relaxed);
    uint32_t wanted=(out->handed_to_dtls*95u+99u)/100u,cumulative=0;
    for(unsigned i=0;i<22u&&wanted;i++){
        cumulative+=atomic_load_explicit(&rtc->studio_pcm_handoff_age_hist[i],memory_order_relaxed);
        if(cumulative>=wanted){
            uint32_t upper=i==21u?out->handoff_age_max_us:(i+1u)*1000u;
            out->handoff_age_p95_upper_us=upper<out->handoff_age_max_us?upper:out->handoff_age_max_us;
            break;
        }
    }
#endif
#ifdef TAILRTC_TEST_STUDIO_FRESH_RETRY
    out->retry_deferrals=atomic_load_explicit(&rtc->studio_pcm_retry_deferrals,memory_order_relaxed);
    out->retry_attempts=atomic_load_explicit(&rtc->studio_pcm_retry_attempts,memory_order_relaxed);
    out->retry_recovered=atomic_load_explicit(&rtc->studio_pcm_retry_recovered,memory_order_relaxed);
    out->retry_expired=atomic_load_explicit(&rtc->studio_pcm_retry_expired,memory_order_relaxed);
    out->retry_max_age_us=atomic_load_explicit(&rtc->studio_pcm_retry_max_age_us,memory_order_relaxed);
    out->retry_growth_drops=atomic_load_explicit(&rtc->studio_pcm_retry_growth_drops,memory_order_relaxed);
#endif
}

struct tailrtc_studio_source_s {
    tailrtc_t *rtc;
    tr_pcm_capture packetizer;
    uint64_t next_frame;
    float planar_scratch[2048];
};

static int studio_source_emit(void *opaque, const uint8_t *packet, size_t len)
{
    tailrtc_studio_source_t *source = (tailrtc_studio_source_t *)opaque;
    return tailrtc_studio_pcm_enqueue(source->rtc, packet, len) == 0;
}

tailrtc_studio_source_t *tailrtc_studio_source_create(tailrtc_t *rtc, uint32_t rate, uint8_t bits)
{
    if (!tailrtc_studio_pcm_tx_ready(rtc) || rtc->config.studio_pcm_tx_rate != rate ||
        rtc->config.studio_pcm_tx_bits != bits || rtc->config.studio_pcm_tx_version==TR_PCM_LONG_VERSION) return NULL;
    tailrtc_studio_source_t *source = (tailrtc_studio_source_t *)calloc(1, sizeof(*source));
    if (!source) return NULL;
    source->rtc = rtc;
    tr_pcm_format format = {rate, bits};
    tr_pcm_position start = {0u,0u};
    if (!tr_pcm_capture_init(&source->packetizer, format, start, studio_source_emit, source)) {
        free(source);
        return NULL;
    }
    return source;
}

int tailrtc_studio_source_push_float(tailrtc_studio_source_t *source, const float *left,
                                    const float *right, size_t frames, uint32_t actual_rate)
{
    if (!source || !left || frames > TR_PCM_CAPTURE_MAX_FRAMES ||
        actual_rate != source->packetizer.format.rate || !tailrtc_studio_pcm_tx_ready(source->rtc)) return -1;
    if (!right) {
        int rc = tr_pcm_capture_push(&source->packetizer, TR_PCM_CAPTURE_FLOAT32, left,
                                      frames, actual_rate, source->next_frame);
        if (rc == 0) source->next_frame += frames;
        return rc;
    }
    /* Validate the entire planar callback before emitting any packet. */
    for (size_t i = 0; i < frames; ++i)
        if (!isfinite(left[i]) || !isfinite(right[i])) return -1;
    for (size_t off = 0; off < frames;) {
        size_t n = frames - off;
        if (n > 1024u) n = 1024u;
        for (size_t i = 0; i < n; ++i) {
            source->planar_scratch[i * 2u] = left[off + i];
            source->planar_scratch[i * 2u + 1u] = right[off + i];
        }
        int rc = tr_pcm_capture_push(&source->packetizer, TR_PCM_CAPTURE_FLOAT32,
                    source->planar_scratch, n, actual_rate, source->next_frame);
        if (rc != 0) return rc;
        source->next_frame += n;
        off += n;
    }
    return 0;
}

void tailrtc_studio_source_destroy(tailrtc_studio_source_t *source)
{
    if (!source) return;
    tailrtc_studio_pcm_revoke_tx(source->rtc);
    free(source);
}

static int send_datachannel_impl(tailrtc_t *rtc, const uint8_t *data, size_t len, bool is_binary)
{
    if (!rtc || !rtc->sctp || (!data && len > 0)) {
        return -1;
    }
    uint32_t effective_max = atomic_load_explicit(&rtc->peer_max_dc_msg_size, memory_order_acquire);
    if (effective_max == 0u || effective_max > TAILRTC_SCTP_MAX_MSG_SIZE) {
        effective_max = TAILRTC_SCTP_MAX_MSG_SIZE;
    }
    if (len > effective_max) {
        return -1;
    }
    if (!atomic_load_explicit(&rtc->connected, memory_order_acquire)) {
        return -2;
    }
    int rc = is_binary
        ? tailrtc_sctp_enqueue_binary(rtc->sctp, data, len)
        : tailrtc_sctp_enqueue_text(rtc->sctp, (const char *)data, len);
    if (rc == 0) {
        tailrtc_wake_io_thread(rtc);
    }
    return rc;
}

int tailrtc_send_datachannel(tailrtc_t *rtc, const char *utf8, size_t len)
{
    return send_datachannel_impl(rtc, (const uint8_t *)utf8, len, false);
}

int tailrtc_send_datachannel_binary(tailrtc_t *rtc, const uint8_t *data, size_t len)
{
    return send_datachannel_impl(rtc, data, len, true);
}
