#include "sctp_internal.h"
#include "../../shared/pcm_audio_wire.h"

#include <string.h>

static void sctp_advance_in_ssn(tailrtc_sctp_t *sctp, uint16_t stream_id, uint16_t completed_ssn)
{
    uint16_t *cur = &sctp->in_ssn[stream_id % SCTP_MAX_STREAMS];
    uint16_t next = (uint16_t)(completed_ssn + 1u);
    if ((int16_t)(next - *cur) > 0) {
        *cur = next;
    }
}

static int sctp_received(const tailrtc_sctp_t *sctp, uint32_t tsn)
{
    return sctp->rx_received[(uint16_t)tsn >> 3] & (1u << (tsn & 7u));
}

static uint32_t sctp_skip_run(const tailrtc_sctp_t *sctp, uint32_t d, uint32_t span, int present)
{
    while (d <= span) {
        uint32_t tsn = sctp->peer_cum_tsn + d;
        uint8_t bits = sctp->rx_received[(uint16_t)tsn >> 3];
        if (bits == (present ? 0xffu : 0u)) {
            d += 8u - (tsn & 7u);
        } else if (!!sctp_received(sctp, tsn) == present) {
            d++;
        } else {
            break;
        }
    }
    return d;
}

void sctp_send_sack(tailrtc_sctp_t *sctp)
{
    if (!sctp->has_peer_tsn || sctp->state != SCTP_STATE_ESTABLISHED) {
        return;
    }
    uint8_t chunk[1200 - 12];
    uint16_t dup_count = (uint16_t)sctp->dup_tsn_count;
    uint16_t gap_count = 0;
    size_t off = 16u;
    uint32_t span = sctp->rx_ooo_count ? sctp->rx_high_tsn - sctp->peer_cum_tsn : 0;
    for (uint32_t d = 2; d <= span && off + 4u + dup_count * 4u <= sizeof(chunk);) {
        d = sctp_skip_run(sctp, d, span, 0);
        if (d > span) break;
        sctp_wr_be16(chunk + off, (uint16_t)d);
        d = sctp_skip_run(sctp, d, span, 1);
        sctp_wr_be16(chunk + off + 2u, (uint16_t)(d - 1u));
        gap_count++;
        off += 4u;
    }
    size_t clen = off + dup_count * 4u;
    chunk[0] = SCTP_CHUNK_SACK;
    chunk[1] = 0u;
    sctp_wr_be16(chunk + 2, (uint16_t)clen);
    sctp_wr_be32(chunk + 4, sctp->peer_cum_tsn);
    uint32_t rwnd = sctp->rx_buffered < SCTP_RX_RWND ? SCTP_RX_RWND - sctp->rx_buffered : 0;
    if (rwnd > UINT16_MAX - span) rwnd = UINT16_MAX - span;
    sctp_wr_be32(chunk + 8, rwnd);
    sctp_wr_be16(chunk + 12, gap_count);
    sctp_wr_be16(chunk + 14, dup_count);
    for (uint16_t i = 0; i < dup_count; i++) {
        sctp_wr_be32(chunk + off, sctp->dup_tsns[i]);
        off += 4u;
    }

    sctp->dup_tsn_count = 0;
    sctp->rx_unacked_pkts = 0;
    sctp->sack_pending = 0;
    sctp->sack_now = 0;
    (void)sctp_send_raw_packet(sctp, sctp->peer_vtag, chunk, clen);
}

void sctp_request_sack(tailrtc_sctp_t *sctp)
{
    if (sctp->in_feed) {
        sctp->sack_now = 1;
    } else {
        sctp_send_sack(sctp);
    }
}

int sctp_send_data_chunk(tailrtc_sctp_t *sctp, const sctp_tx_chunk_t *c)
{
    uint8_t chunk[16 + SCTP_MAX_CHUNK_PAYLOAD + 4];
    size_t clen = 16u + (size_t)c->len;
    size_t padded = (clen + 3u) & ~3u;
    memset(chunk + clen, 0, padded - clen);

    chunk[0] = SCTP_CHUNK_DATA;
    chunk[1] = c->flags;
    sctp_wr_be16(chunk + 2, (uint16_t)clen);
    sctp_wr_be32(chunk + 4, c->tsn);
    sctp_wr_be16(chunk + 8, c->stream_id);
    sctp_wr_be16(chunk + 10, c->stream_seq);
    sctp_wr_be32(chunk + 12, c->ppid);
    if (c->len > 0) {
        memcpy(chunk + 16, c->data, c->len);
    }
    return sctp_send_raw_packet(sctp, sctp->peer_vtag, chunk, padded);
}

void sctp_flush_tx(tailrtc_sctp_t *sctp, uint64_t now_ms)
{
    if (sctp->state != SCTP_STATE_ESTABLISHED) {
        return;
    }

    uint32_t limit = sctp->cwnd;
    if (sctp->peer_a_rwnd < limit) {
        limit = sctp->peer_a_rwnd;
    }

    while (sctp->tx_next_send != sctp->tx_head) {
        sctp_tx_chunk_t *c = &sctp->tx_chunks[sctp->tx_next_send & SCTP_TX_MASK];
        if (sctp->peer_a_rwnd == 0u) {
            /* RFC 9260 §6.1: zero-window probe — allow at most 1 packet in flight */
            if (sctp->flight_bytes > 0u) {
                break;
            }
        } else if (sctp->flight_bytes > 0u && sctp->flight_bytes + c->len > limit) {
            break;
        }
        int rc = sctp_send_data_chunk(sctp, c);
        if (rc <= 0) {
            break;
        }
        c->sent = 1u;
        c->send_ms = now_ms;
        sctp->flight_bytes += c->len;
        sctp->tx_next_send++;
        if (!sctp->t3_active) {
            sctp->t3_active = 1;
            sctp->t3_expire_ms = now_ms + sctp->rto_ms;
        }
        if (sctp->peer_a_rwnd == 0u) {
            break; /* sent the single zero-window probe */
        }
    }
}

static sctp_tx_chunk_t *sctp_alloc_tx_chunk(tailrtc_sctp_t *sctp,
                                            uint16_t stream_id,
                                            uint16_t ssn,
                                            uint32_t ppid,
                                            uint16_t clen,
                                            uint8_t flags)
{
    sctp_tx_chunk_t *c = &sctp->tx_chunks[sctp->tx_head & SCTP_TX_MASK];
    c->tsn = sctp->next_tsn++;
    c->ppid = ppid;
    c->stream_id = stream_id;
    c->stream_seq = ssn;
    c->len = clen;
    c->flags = flags;
    c->sent = 0u;
    c->sacked = 0u;
    c->miss_indications = 0u;
    c->pr_studio = 0u;
    c->abandoned = 0u;
    c->studio_ever_acked = 0u;
    c->studio_reneged_now = 0u;
    c->send_ms = 0u;
    sctp->tx_head++;
    return c;
}

void sctp_abandon_studio(tailrtc_sctp_t *sctp, sctp_tx_chunk_t *c)
{
    if (!c->pr_studio || c->sacked || c->abandoned) return;
    c->abandoned = 1u;
    sctp->flight_bytes = sctp->flight_bytes >= c->len ? sctp->flight_bytes - c->len : 0u;
}

/* Only advance across a contiguous prefix of abandoned *unordered Studio*
 * TSNs. Never skip a reliable chunk, including a gap-acked reliable chunk.
 * The receiver must cumulatively acknowledge that prefix before we reuse
 * its slots. Retry the skip, not the stale audio. */
void sctp_maybe_forward_studio(tailrtc_sctp_t *sctp, uint64_t now_ms)
{
    if (!sctp->cfg.studio_pcm_tx_enabled || !sctp->peer_pr_sctp || sctp->state != SCTP_STATE_ESTABLISHED) return;
    int have = 0;
    uint32_t forward = 0u;
    for (uint32_t idx = sctp->tx_tail; idx != sctp->tx_next_send; idx++) {
        const sctp_tx_chunk_t *c = &sctp->tx_chunks[idx & SCTP_TX_MASK];
        if (!c->pr_studio || !c->abandoned) break;
        have = 1;
        forward = c->tsn;
    }
    if (!have) {
        sctp->forward_pending = 0u;
        return;
    }
    if (sctp->forward_pending && sctp->forward_tsn == forward && now_ms < sctp->forward_due_ms)
        return;
    uint8_t chunk[8] = {SCTP_CHUNK_FORWARD_TSN, 0u, 0u, 8u};
    sctp_wr_be32(chunk + 4u, forward);
    int rc = sctp_send_raw_packet(sctp, sctp->peer_vtag, chunk, sizeof(chunk));
    sctp->forward_pending = 1u;
    sctp->forward_tsn = forward;
    sctp->forward_due_ms = now_ms + (rc > 0 ? sctp->rto_ms : 20u);
}

static int sctp_studio_tx_allowed(const tailrtc_sctp_t *sctp)
{
    tr_pcm_format format = {sctp->cfg.studio_pcm_tx_rate, sctp->cfg.studio_pcm_tx_bits};
    return sctp->cfg.studio_pcm_tx_enabled && sctp->peer_pr_sctp && tr_pcm_format_valid(format);
}

/* This test-stage primitive is called only on the I/O thread. It does not
 * populate the reliable control queue and does not assign a TSN unless a
 * single datagram can be admitted immediately. DTLS may retain its existing
 * single pending record during WANT_WRITE, but SCTP retains no unsent media. */

#ifdef TAILRTC_FLIGHT_LAB_POLICY
static uint32_t studio_loss_age_ms(const tailrtc_sctp_t *sctp);
// Test-only bounded slot policy. Keep byte cwnd/peer limits and original
// 64 reliable TX-ring reservation intact. Adapt retained PCM slots only
// after actual authenticated ACK timing, absolute max 96 / 64KiB payload.
static uint32_t flight_lab_limit(const tailrtc_sctp_t *sctp,size_t len)
{
    uint32_t cap=SCTP_STUDIO_MAX_INFLIGHT;
#if TAILRTC_FLIGHT_LAB_POLICY >= 1
    if(sctp->studio_srtt_ms&&len) {
        const uint32_t budget_ms=studio_loss_age_ms(sctp)+30u; // ACK scheduling/capture burst margin
        const uint32_t packets=(sctp->cfg.studio_pcm_tx_rate*budget_ms+119999u)/120000u;
        uint32_t bounded=packets>96u?96u:packets;
        const uint32_t by_payload=65536u/(uint32_t)len;
        if(bounded>by_payload)bounded=by_payload;
        if(bounded>cap)cap=bounded;
    }
#else
    (void)sctp;(void)len;
#endif
    return cap;
}
static uint32_t flight_lab_unacked(const tailrtc_sctp_t *sctp)
{
    uint32_t active=0;
    for(uint32_t idx=sctp->tx_tail;idx!=sctp->tx_next_send;idx++){
        const sctp_tx_chunk_t *c=&sctp->tx_chunks[idx&SCTP_TX_MASK];
        if(c->pr_studio&&c->sent&&!c->sacked&&!c->abandoned)active++;
    }
    return active;
}
#endif

int tailrtc_sctp_try_send_studio_pcm_reason(tailrtc_sctp_t *sctp, const uint8_t *data, size_t len,
                                            uint64_t now_ms, tailrtc_studio_admit_reason_t *reason)
{
    if(reason)*reason=TAILRTC_STUDIO_ADMIT_OTHER;
    if (!sctp || !data || !sctp_studio_tx_allowed(sctp) ||
        sctp->state != SCTP_STATE_ESTABLISHED ||
        sctp->studio_pcm_stream_id == UINT16_MAX) return -1;
    tr_pcm_format expected = {sctp->cfg.studio_pcm_tx_rate, sctp->cfg.studio_pcm_tx_bits};
    tr_pcm_position pos;
    int32_t samples[TR_PCM_SAMPLES];
    if (!tr_pcm_decode(data, len, expected, &pos, samples, TR_PCM_SAMPLES)) return -1;
    sctp_drain_user_queue(sctp, now_ms);
    sctp_flush_tx(sctp, now_ms);
    uint32_t limit = sctp->cwnd < sctp->peer_a_rwnd ? sctp->cwnd : sctp->peer_a_rwnd;
    int flight_blocked=sctp->studio_inflight>=SCTP_STUDIO_MAX_INFLIGHT;
#ifdef TAILRTC_FLIGHT_LAB_POLICY
    const uint32_t retained=sctp->studio_inflight, active=flight_lab_unacked(sctp);
    const uint32_t lab_cap=flight_lab_limit(sctp,len);
#if TAILRTC_FLIGHT_LAB_POLICY == 1
    // More retained slots permit reordering/gap ACK backlog, not more active
    // unacknowledged PCM than original 64.
    flight_blocked=retained>=lab_cap||active>=SCTP_STUDIO_MAX_INFLIGHT;
#else
    // Baseline cap64 or limited RTT-derived active+retained slots.
    flight_blocked=retained>=lab_cap;
#endif
    if(retained>sctp->flight_lab.max_retained)sctp->flight_lab.max_retained=retained;
    if(active>sctp->flight_lab.max_active)sctp->flight_lab.max_active=active;
    if(lab_cap>sctp->flight_lab.max_limit)sctp->flight_lab.max_limit=lab_cap;
    if(retained*len>sctp->flight_lab.max_payload_bytes)sctp->flight_lab.max_payload_bytes=(uint32_t)(retained*len);
#endif
    if (sctp->tx_head != sctp->tx_next_send ||
        sctp->tx_head - sctp->tx_tail >= SCTP_TX_WINDOW - SCTP_STUDIO_MAX_INFLIGHT ||
        flight_blocked ||
        limit < SCTP_STUDIO_CONTROL_RESERVE ||
        len + sctp->flight_bytes > limit - SCTP_STUDIO_CONTROL_RESERVE) {
        if(reason) {
            if(sctp->tx_head!=sctp->tx_next_send)*reason=TAILRTC_STUDIO_ADMIT_CONTROL;
            else if(sctp->tx_head-sctp->tx_tail>=SCTP_TX_WINDOW-SCTP_STUDIO_MAX_INFLIGHT ||
                    flight_blocked)*reason=TAILRTC_STUDIO_ADMIT_FLIGHT;
            else if(sctp->peer_a_rwnd<sctp->cwnd)*reason=TAILRTC_STUDIO_ADMIT_PEER;
            else *reason=TAILRTC_STUDIO_ADMIT_CWND;
        }
#ifdef TAILRTC_FLIGHT_LAB_POLICY
        if(sctp->tx_head==sctp->tx_next_send&&
           sctp->tx_head-sctp->tx_tail<SCTP_TX_WINDOW-SCTP_STUDIO_MAX_INFLIGHT&&flight_blocked){
            if(active>=lab_cap || (TAILRTC_FLIGHT_LAB_POLICY==1&&active>=SCTP_STUDIO_MAX_INFLIGHT))sctp->flight_lab.active_reject++;
            else sctp->flight_lab.retained_reject++;
        }
#endif
        return -2;
    }
    tailrtc_mutex_lock(&sctp->tx_msg_lock);
    int pending = sctp->tx_msg_head != sctp->tx_msg_tail;
    tailrtc_mutex_unlock(&sctp->tx_msg_lock);
    if (pending) {
        if(reason)*reason=TAILRTC_STUDIO_ADMIT_CONTROL;
        return -2;
    }
    sctp_tx_chunk_t *c = sctp_alloc_tx_chunk(sctp, sctp->studio_pcm_stream_id, 0u, SCTP_PPID_BINARY,
                                           (uint16_t)len, SCTP_DATA_FLAG_B | SCTP_DATA_FLAG_E | SCTP_DATA_FLAG_U);
    c->pr_studio = 1u;
    memcpy(c->data, data, len);
    if (sctp_send_data_chunk(sctp, c) <= 0) {
        if(reason)*reason=TAILRTC_STUDIO_ADMIT_DTLS;
        sctp->tx_head--;
        sctp->next_tsn--;
        return -2;
    }
    c->sent = 1u;
    c->send_ms = now_ms;
    sctp->flight_bytes += c->len;
#ifdef TAILRTC_FLIGHT_LAB_POLICY
    if(sctp->studio_inflight>=SCTP_STUDIO_MAX_INFLIGHT)sctp->flight_lab.admit_over64++;
#endif
    sctp->studio_inflight++;
    sctp->tx_next_send++;
    if (!sctp->t3_active) {
        sctp->t3_active = 1;
        sctp->t3_expire_ms = now_ms + sctp->rto_ms;
    }
    if(reason)*reason=TAILRTC_STUDIO_ADMIT_OK;
    return 0;
}

int tailrtc_sctp_try_send_studio_pcm(tailrtc_sctp_t *sctp, const uint8_t *data, size_t len, uint64_t now_ms)
{
    return tailrtc_sctp_try_send_studio_pcm_reason(sctp,data,len,now_ms,NULL);
}

int sctp_enqueue_chunks(tailrtc_sctp_t *sctp,
                        uint16_t stream_id,
                        uint32_t ppid,
                        const uint8_t *data,
                        size_t len,
                        uint64_t now_ms)
{
    if (len > TAILRTC_SCTP_MAX_MSG_SIZE) {
        return -1;
    }
    uint8_t zero_byte = 0u;
    if (len == 0) {
        /* RFC 8831 §6.6: empty DataChannel message uses 1 zero byte with PPID 56/57 */
        data = &zero_byte;
        len = 1u;
        if (ppid == SCTP_PPID_STRING) {
            ppid = SCTP_PPID_STRING_EMPTY;
        } else if (ppid == SCTP_PPID_BINARY) {
            ppid = SCTP_PPID_BINARY_EMPTY;
        }
    }

    uint32_t n_chunks = (uint32_t)((len + SCTP_MAX_CHUNK_PAYLOAD - 1u) / SCTP_MAX_CHUNK_PAYLOAD);
    uint32_t used = sctp->tx_head - sctp->tx_tail;
    if (used + n_chunks > SCTP_TX_WINDOW) {
        return -2; /* ring temporarily full */
    }

    uint16_t ssn = sctp->out_ssn[stream_id % SCTP_MAX_STREAMS]++;
    size_t off = 0;
    for (uint32_t i = 0; i < n_chunks; i++) {
        size_t rem = len - off;
        size_t clen = rem > SCTP_MAX_CHUNK_PAYLOAD ? SCTP_MAX_CHUNK_PAYLOAD : rem;
        uint8_t flags = (uint8_t)((i == 0u ? SCTP_DATA_FLAG_B : 0u) |
                                  (i + 1u == n_chunks ? SCTP_DATA_FLAG_E : 0u));
        sctp_tx_chunk_t *c = sctp_alloc_tx_chunk(sctp, stream_id, ssn, ppid, (uint16_t)clen, flags);
        memcpy(c->data, data + off, clen);
        off += clen;
    }

    sctp_flush_tx(sctp, now_ms);
    return 0;
}

void sctp_drain_user_queue(tailrtc_sctp_t *sctp, uint64_t now_ms)
{
    if (sctp->state != SCTP_STATE_ESTABLISHED) {
        return;
    }

    for (;;) {
        sctp_tx_msg_desc_t desc;
        tailrtc_mutex_lock(&sctp->tx_msg_lock);
        if (sctp->tx_msg_tail == sctp->tx_msg_head) {
            tailrtc_mutex_unlock(&sctp->tx_msg_lock);
            break;
        }
        desc = sctp->tx_msgs[sctp->tx_msg_tail % SCTP_TX_MSG_RING_CAP];

        uint32_t eff_len = desc.len == 0u ? 1u : desc.len;
        uint32_t n_chunks = (eff_len + SCTP_MAX_CHUNK_PAYLOAD - 1u) / SCTP_MAX_CHUNK_PAYLOAD;
        uint32_t used = sctp->tx_head - sctp->tx_tail;
        if (used + n_chunks > SCTP_TX_WINDOW) {
            tailrtc_mutex_unlock(&sctp->tx_msg_lock);
            break;
        }

        /* Copy directly from circular buffer into chunk ring while holding lock */
        uint16_t ssn = sctp->out_ssn[desc.stream_id % SCTP_MAX_STREAMS]++;
        uint32_t ppid = desc.ppid;
        if (desc.len == 0u) {
            uint32_t empty_ppid = (ppid == SCTP_PPID_STRING) ? SCTP_PPID_STRING_EMPTY : ppid;
            sctp_tx_chunk_t *c = sctp_alloc_tx_chunk(
                sctp, desc.stream_id, ssn, empty_ppid, 1u, SCTP_DATA_FLAG_B | SCTP_DATA_FLAG_E);
            c->data[0] = 0u;
        } else {
            uint32_t off = 0u;
            for (uint32_t i = 0u; i < n_chunks; i++) {
                uint32_t rem = desc.len - off;
                uint32_t clen = rem > SCTP_MAX_CHUNK_PAYLOAD ? SCTP_MAX_CHUNK_PAYLOAD : rem;
                uint8_t flags = (uint8_t)((i == 0u ? SCTP_DATA_FLAG_B : 0u) |
                                          (i + 1u == n_chunks ? SCTP_DATA_FLAG_E : 0u));
                sctp_tx_chunk_t *c = sctp_alloc_tx_chunk(
                    sctp, desc.stream_id, ssn, ppid, (uint16_t)clen, flags);

                uint32_t bpos = (desc.buf_offset + off) % SCTP_TX_MSG_BUF_CAP;
                uint32_t first = SCTP_TX_MSG_BUF_CAP - bpos;
                if (first >= clen) {
                    memcpy(c->data, sctp->tx_msg_buf + bpos, clen);
                } else {
                    memcpy(c->data, sctp->tx_msg_buf + bpos, first);
                    memcpy(c->data + first, sctp->tx_msg_buf, clen - first);
                }
                off += clen;
            }
        }

        sctp->tx_buf_tail += desc.len;
        sctp->tx_msg_tail++;
        tailrtc_mutex_unlock(&sctp->tx_msg_lock);

        sctp_flush_tx(sctp, now_ms);
    }
}

static int sctp_is_studio_reserved(const tailrtc_sctp_t *sctp, uint16_t stream_id)
{
    return stream_id < SCTP_MAX_STREAMS &&
           (sctp->studio_reserved_streams & (UINT64_C(1) << stream_id)) != 0;
}

static void sctp_dispatch_message(tailrtc_sctp_t *sctp,
                                  uint16_t stream_id,
                                  uint32_t ppid,
                                  const uint8_t *data,
                                  size_t len,
                                  uint8_t message_flags,
                                  uint64_t now_ms)
{
    if (stream_id >= SCTP_MAX_STREAMS) return;
    const uint64_t stream_bit = UINT64_C(1) << stream_id;
    if (ppid == SCTP_PPID_DCEP) {
        if (len >= 12u && data[0] == DCEP_TYPE_OPEN) {
            uint16_t label_len = sctp_rd_be16(data + 8u);
            uint16_t proto_len = sctp_rd_be16(data + 10u);
            if (12u + (size_t)label_len <= len) {
                const size_t studio_label_len = sizeof(SCTP_STUDIO_PCM_LABEL) - 1u;
                const int studio_family = label_len >= studio_label_len &&
                    memcmp(data + 12u, SCTP_STUDIO_PCM_LABEL, studio_label_len) == 0;
                if (studio_family) {
                    /* Reserve this namespace even for disabled, malformed or
                     * additional attempts. Never reclassify an existing legacy channel. */
                    if (sctp->opened_streams & stream_bit) return;
                    sctp->studio_reserved_streams |= stream_bit;
                    sctp->bulk_streams |= stream_bit;
                    if ((!sctp->cfg.on_studio_pcm_message &&
                         !sctp_studio_tx_allowed(sctp)) ||
                        label_len != studio_label_len || proto_len != 0u ||
                        len != 12u + studio_label_len ||
                        data[1] != DCEP_CHANNEL_PR_REXMIT_UNORDERED ||
                        sctp_rd_be32(data + 4u) != 0u ||
                        (sctp->studio_pcm_stream_id != UINT16_MAX &&
                         sctp->studio_pcm_stream_id != stream_id)) return;
                    uint8_t ack = DCEP_TYPE_ACK;
                    if (sctp_enqueue_chunks(sctp, stream_id, SCTP_PPID_DCEP, &ack, 1u, now_ms) == 0) {
                        sctp->studio_pcm_stream_id = stream_id;
                        if (sctp->cfg.on_studio_pcm_message && sctp->cfg.on_studio_rx_state)
                            sctp->cfg.on_studio_rx_state(sctp->cfg.cb_ctx, 1);
                        if (sctp_studio_tx_allowed(sctp) && sctp->cfg.on_studio_tx_state)
                            sctp->cfg.on_studio_tx_state(sctp->cfg.cb_ctx, 1);
                    }
                    return;
                }
                if (sctp_is_studio_reserved(sctp, stream_id) ||
                    12u + (size_t)label_len + (size_t)proto_len > len) return;
                sctp->opened_streams |= stream_bit;
                char label[128];
                size_t copy_n = label_len < (sizeof(label) - 1u) ? label_len : (sizeof(label) - 1u);
                memcpy(label, data + 12u, copy_n);
                label[copy_n] = '\0';

                if (stream_id < SCTP_MAX_STREAMS) {
                    if (strcmp(label, "input") == 0 || strcmp(label, "mouse") == 0) {
                        sctp->bulk_streams &= ~(UINT64_C(1) << stream_id);
                    } else {
                        sctp->bulk_streams |= UINT64_C(1) << stream_id;
                    }
                }
                if (strcmp(label, "mouse") != 0) {
                    if (!atomic_load_explicit(&sctp->dc_open_atomic, memory_order_acquire) ||
                        strcmp(label, "input") == 0) {
                        atomic_store_explicit(&sctp->dc_stream_id_atomic, stream_id, memory_order_release);
                    }
                    atomic_store_explicit(&sctp->dc_open_atomic, 1, memory_order_release);
                }

                uint8_t ack = DCEP_TYPE_ACK;
                (void)sctp_enqueue_chunks(sctp, stream_id, SCTP_PPID_DCEP, &ack, 1u, now_ms);

                if (sctp->cfg.on_dc_open) {
                    sctp->cfg.on_dc_open(sctp->cfg.cb_ctx, stream_id, label);
                }
            }
        } else if (len >= 1u && data[0] == DCEP_TYPE_ACK) {
            if (sctp_is_studio_reserved(sctp, stream_id)) return;
            sctp->opened_streams |= stream_bit;
            if (!atomic_load_explicit(&sctp->dc_open_atomic, memory_order_acquire)) {
                atomic_store_explicit(&sctp->dc_stream_id_atomic, stream_id, memory_order_release);
            }
            atomic_store_explicit(&sctp->dc_open_atomic, 1, memory_order_release);
        }
        return;
    }

    const int pcm_magic = len >= 4u && memcmp(data, "TRP2", 4u) == 0;
    if (sctp_is_studio_reserved(sctp, stream_id)) {
        /* Only unfragmented, unordered binary PCM on the single accepted
         * stream enters the separate sink. Invalid traffic is never handed
         * to the keyboard/mouse/control parser or the default send stream. */
        if (sctp->studio_pcm_stream_id == stream_id && sctp->cfg.on_studio_pcm_message &&
            ppid == SCTP_PPID_BINARY && pcm_magic &&
            (message_flags & 7u) == (SCTP_DATA_FLAG_U | SCTP_DATA_FLAG_B | SCTP_DATA_FLAG_E) &&
            (len == TR_PCM_HEADER + TR_PCM_SAMPLES * 2u || len == TR_PCM_MAX_PACKET)) {
            sctp->cfg.on_studio_pcm_message(sctp->cfg.cb_ctx, stream_id, ppid, data, len);
        }
        return;
    }
    /* Unordered data can arrive before its DCEP OPEN. Never allow a Studio
     * packet on the legacy path even if the stream is not yet classified. */
    if (pcm_magic) return;

    if (ppid == SCTP_PPID_STRING || ppid == SCTP_PPID_BINARY) {
        if (sctp->cfg.on_dc_message) {
            sctp->cfg.on_dc_message(sctp->cfg.cb_ctx, stream_id, ppid, data, len);
        }
    } else if (ppid == SCTP_PPID_STRING_EMPTY || ppid == SCTP_PPID_BINARY_EMPTY) {
        if (sctp->cfg.on_dc_message) {
            sctp->cfg.on_dc_message(sctp->cfg.cb_ctx, stream_id, ppid, (const uint8_t *)"", 0u);
        }
    }
}

static void sctp_deliver_ordered_chunk(tailrtc_sctp_t *sctp,
                                       uint16_t stream_id,
                                       uint16_t stream_seq,
                                       uint32_t ppid,
                                       uint8_t flags,
                                       const uint8_t *payload,
                                       size_t payload_len,
                                       uint64_t now_ms)
{
    int is_u = (flags & SCTP_DATA_FLAG_U) != 0;
    int is_b = (flags & SCTP_DATA_FLAG_B) != 0;
    int is_e = (flags & SCTP_DATA_FLAG_E) != 0;

    if (stream_id >= SCTP_MAX_STREAMS) return;
    /* A malformed PCM fragment must not interfere with the shared ordered
     * legacy reassembly buffer. Advance the stream SSN for complete ordered
     * messages so subsequent valid ordered DCEP does not stall. */
    if (ppid != SCTP_PPID_DCEP && sctp_is_studio_reserved(sctp, stream_id) &&
        !(is_u && is_b && is_e)) {
        if (!is_u && is_b && is_e) sctp_advance_in_ssn(sctp, stream_id, stream_seq);
        return;
    }

    if (is_b && is_e) {
        /* Fast path: unfragmented single-chunk message */
        if (!is_u) {
            sctp_advance_in_ssn(sctp, stream_id, stream_seq);
        }
        sctp_dispatch_message(sctp, stream_id, ppid, payload, payload_len, flags, now_ms);
        return;
    }

    if (is_b) {
        sctp->rx_msg_in_progress = 1;
        sctp->rx_msg_stream_id = stream_id;
        sctp->rx_msg_stream_seq = stream_seq;
        sctp->rx_msg_ppid = ppid;
        sctp->rx_msg_len = 0u;
    } else if (!sctp->rx_msg_in_progress ||
               stream_id != sctp->rx_msg_stream_id ||
               (!is_u && stream_seq != sctp->rx_msg_stream_seq)) {
        sctp->rx_msg_in_progress = 0;
        sctp->rx_msg_len = 0u;
        return;
    }
    if (sctp->rx_msg_len + payload_len > TAILRTC_SCTP_MAX_MSG_SIZE) {
        sctp->rx_msg_in_progress = 0;
        sctp->rx_msg_len = 0u;
        return;
    }
    if (payload_len > 0) {
        memcpy(sctp->rx_msg_buf + sctp->rx_msg_len, payload, payload_len);
        sctp->rx_msg_len += payload_len;
    }

    if (is_e) {
        size_t total = sctp->rx_msg_len;
        uint16_t sid = sctp->rx_msg_stream_id;
        uint16_t sseq = sctp->rx_msg_stream_seq;
        uint32_t mppid = sctp->rx_msg_ppid;
        sctp->rx_msg_in_progress = 0;
        sctp->rx_msg_len = 0u;
        if (!is_u) {
            sctp_advance_in_ssn(sctp, sid, sseq);
        }
        sctp_dispatch_message(sctp, sid, mppid, sctp->rx_msg_buf, total, 0u, now_ms);
    }
}

/* Packed records in TSN order. Delivered chunks keep only their receipt bit. */
static int sctp_buffer_chunk(tailrtc_sctp_t *sctp, sctp_rx_ooo_t record, const uint8_t *payload)
{
    size_t size = sizeof(record) + record.len;
    if (size > sizeof(sctp->rx_ooo) - sctp->rx_used) return 0;
    size_t pos = sctp->rx_used;
    if (sctp->rx_ooo_count && sctp_tsn_lt(record.tsn, sctp->rx_high_tsn)) {
        pos = 0;
        while (pos < sctp->rx_used) {
            sctp_rx_ooo_t next;
            memcpy(&next, sctp->rx_ooo + pos, sizeof(next));
            if (sctp_tsn_lt(record.tsn, next.tsn)) break;
            pos += sizeof(next) + next.len;
        }
        memmove(sctp->rx_ooo + pos + size, sctp->rx_ooo + pos, sctp->rx_used - pos);
    }
    memcpy(sctp->rx_ooo + pos, &record, sizeof(record));
    memcpy(sctp->rx_ooo + pos + sizeof(record), payload, record.len);
    sctp->rx_used += (uint32_t)size;
    sctp->rx_buffered += record.len;
    return 1;
}

static void sctp_release_stream_ooo(tailrtc_sctp_t *sctp, uint16_t stream_id, uint64_t now_ms)
{
    if (stream_id >= SCTP_MAX_STREAMS || sctp->rx_msg_in_progress) return;
    uint32_t out = 0;
    for (uint32_t pos = 0; pos < sctp->rx_used;) {
        sctp_rx_ooo_t r;
        memcpy(&r, sctp->rx_ooo + pos, sizeof(r));
        uint32_t size = (uint32_t)sizeof(r) + r.len;
        if (r.stream_id == stream_id && r.stream_seq == sctp->in_ssn[stream_id] &&
            (r.flags & 7u) == (SCTP_DATA_FLAG_B | SCTP_DATA_FLAG_E)) {
            sctp->in_ssn[stream_id]++;
            sctp->rx_buffered -= r.len;
            sctp_dispatch_message(sctp, stream_id, r.ppid, sctp->rx_ooo + pos + sizeof(r), r.len, r.flags, now_ms);
        } else {
            if (out != pos) memmove(sctp->rx_ooo + out, sctp->rx_ooo + pos, size);
            out += size;
        }
        pos += size;
    }
    sctp->rx_used = out;
}

static void sctp_drain_rx_ooo(tailrtc_sctp_t *sctp, uint32_t forward, uint64_t now_ms)
{
    uint64_t ordered_streams = 0;
    uint32_t pos = 0;
    while (sctp->rx_ooo_count) {
        uint32_t tsn = sctp->peer_cum_tsn + 1u;
        if (!sctp_received(sctp, tsn)) {
            if (sctp_tsn_gt(tsn, forward)) break;
            sctp->rx_msg_in_progress = 0;
            sctp->rx_msg_len = 0;
        } else {
            sctp->rx_received[(uint16_t)tsn >> 3] &= (uint8_t)~(1u << (tsn & 7u));
            sctp->rx_ooo_count--;
            if (pos < sctp->rx_used) {
                sctp_rx_ooo_t r;
                memcpy(&r, sctp->rx_ooo + pos, sizeof(r));
                if (r.tsn == tsn) {
                    sctp_deliver_ordered_chunk(sctp, r.stream_id, r.stream_seq, r.ppid, r.flags,
                                               sctp->rx_ooo + pos + sizeof(r), r.len, now_ms);
                    pos += (uint32_t)sizeof(r) + r.len;
                    sctp->rx_buffered -= r.len;
                    if (!(r.flags & SCTP_DATA_FLAG_U) && r.stream_id < SCTP_MAX_STREAMS)
                        ordered_streams |= UINT64_C(1) << r.stream_id;
                }
            }
        }
        sctp->peer_cum_tsn = tsn;
    }
    if (sctp_tsn_gt(forward, sctp->peer_cum_tsn)) {
        sctp->peer_cum_tsn = forward;
        sctp->rx_msg_in_progress = 0;
        sctp->rx_msg_len = 0;
    }
    if (pos) {
        sctp->rx_used -= pos;
        memmove(sctp->rx_ooo, sctp->rx_ooo + pos, sctp->rx_used);
    }
    for (uint16_t sid = 0; ordered_streams; sid++) {
        if (ordered_streams & (UINT64_C(1) << sid)) {
            ordered_streams &= ~(UINT64_C(1) << sid);
            sctp_release_stream_ooo(sctp, sid, now_ms);
        }
    }
}

void sctp_handle_data(tailrtc_sctp_t *sctp,
                      uint8_t flags,
                      const uint8_t *body,
                      size_t body_len,
                      uint64_t now_ms)
{
    if (sctp->state != SCTP_STATE_ESTABLISHED || body_len < 12u) {
        return;
    }
    uint32_t tsn = sctp_rd_be32(body + 0);
    uint16_t stream_id = sctp_rd_be16(body + 4);
    uint16_t stream_seq = sctp_rd_be16(body + 6);
    uint32_t ppid = sctp_rd_be32(body + 8);
    const uint8_t *payload = body + 12u;
    size_t payload_len = body_len - 12u;

    if (!sctp->has_peer_tsn) {
        sctp->peer_cum_tsn = tsn - 1u;
        sctp->has_peer_tsn = 1;
    }

    uint32_t diff = tsn - sctp->peer_cum_tsn;
    if (sctp_tsn_le(tsn, sctp->peer_cum_tsn) || (diff <= UINT16_MAX && sctp_received(sctp, tsn))) {
        /* Duplicate TSN */
        if (sctp->dup_tsn_count < 8u) {
            sctp->dup_tsns[sctp->dup_tsn_count++] = tsn;
        }
        sctp_request_sack(sctp);
        return;
    }

    if (diff == 1u) {
        sctp->peer_cum_tsn = tsn;
        sctp_deliver_ordered_chunk(sctp, stream_id, stream_seq, ppid, flags,
                                   payload, payload_len, now_ms);
        /* Drain contiguous out-of-order buffered chunks */
        sctp_drain_rx_ooo(sctp, tsn, now_ms);
        if (!(flags & SCTP_DATA_FLAG_U) && stream_id < SCTP_MAX_STREAMS) {
            sctp_release_stream_ooo(sctp, stream_id, now_ms);
        }

        sctp->rx_unacked_pkts++;
        int is_bulk_stream = (stream_id < SCTP_MAX_STREAMS) &&
                             ((sctp->bulk_streams & (UINT64_C(1) << stream_id)) != 0u);
        int is_interactive = !is_bulk_stream && (flags & SCTP_DATA_FLAG_E) != 0u;
        if (sctp->rx_unacked_pkts >= 2u ||
            sctp->rx_ooo_count > 0u ||
            ppid == SCTP_PPID_DCEP ||
            is_interactive) {
            sctp_request_sack(sctp);
        } else if (!sctp->sack_pending) {
            sctp->sack_pending = 1;
            sctp->sack_expire_ms = now_ms + 20ULL;
        }
        return;
    }
    if (diff <= UINT16_MAX && payload_len > 0) {
        int unordered = flags & SCTP_DATA_FLAG_U;
        int complete = (flags & (SCTP_DATA_FLAG_B | SCTP_DATA_FLAG_E)) == (SCTP_DATA_FLAG_B | SCTP_DATA_FLAG_E);
        int immediate = complete && (unordered || (!sctp->rx_msg_in_progress &&
                        stream_id < SCTP_MAX_STREAMS && stream_seq == sctp->in_ssn[stream_id]));
        sctp_rx_ooo_t record = {tsn, ppid, stream_id, stream_seq, (uint16_t)payload_len, flags, 0};
        if (immediate || sctp_buffer_chunk(sctp, record, payload)) {
            if (!sctp->rx_ooo_count || sctp_tsn_gt(tsn, sctp->rx_high_tsn)) sctp->rx_high_tsn = tsn;
            sctp->rx_ooo_count++;
            sctp->rx_received[(uint16_t)tsn >> 3] |= (uint8_t)(1u << (tsn & 7u));
            if (immediate) {
                sctp_deliver_ordered_chunk(sctp, stream_id, stream_seq, ppid, flags, payload, payload_len, now_ms);
                if (!unordered) sctp_release_stream_ooo(sctp, stream_id, now_ms);
            }
        }
    }
    sctp_request_sack(sctp);
}

void sctp_handle_forward_tsn(tailrtc_sctp_t *sctp,
                             const uint8_t *body,
                             size_t body_len,
                             uint64_t now_ms)
{
    if (sctp->state != SCTP_STATE_ESTABLISHED || body_len < 4u) {
        return;
    }
    uint32_t new_cum_tsn = sctp_rd_be32(body + 0u);
    if (!sctp->has_peer_tsn) {
        sctp->peer_cum_tsn = new_cum_tsn;
        sctp->has_peer_tsn = 1;
        sctp_request_sack(sctp);
        return;
    }

    if (sctp_tsn_gt(new_cum_tsn, sctp->peer_cum_tsn)) {
        if (sctp->rx_msg_in_progress) {
            sctp->rx_msg_in_progress = 0;
            sctp->rx_msg_len = 0u;
        }
        sctp_drain_rx_ooo(sctp, new_cum_tsn, now_ms);

        /* Advance per-stream in_ssn for any skipped ordered streams (RFC 3758 §3.6) */
        for (size_t off = 4u; off + 4u <= body_len; off += 4u) {
            uint16_t sid = sctp_rd_be16(body + off);
            uint16_t sseq = sctp_rd_be16(body + off + 2u);
            sctp_advance_in_ssn(sctp, sid, sseq);
            sctp_release_stream_ooo(sctp, sid, now_ms);
        }
    }

    sctp_request_sack(sctp);
}


/* Studio PR media is never retransmitted. Estimate ACK RTT only using
 * genuinely first-acknowledged, non-abandoned Studio data. A bounded age
 * guard prevents ordinary reordering from looking like immediate congestion
 * loss. Actual losses still get Forward-TSN and congestion response, and
 * the existing T3 timer remains responsible if ACK evidence stops. */
static void studio_update_ack_rtt(tailrtc_sctp_t *sctp,uint64_t now,uint64_t sent)
{
    if(now<sent)return;
    const uint64_t elapsed=now-sent;
    const uint32_t sample=elapsed>1000u?1000u:elapsed?(uint32_t)elapsed:1u;
    if(!sctp->studio_srtt_ms){
        sctp->studio_srtt_ms=sample;
        sctp->studio_rttvar_ms=sample/2u;
    } else {
        const uint32_t diff=sample>sctp->studio_srtt_ms?sample-sctp->studio_srtt_ms:sctp->studio_srtt_ms-sample;
        sctp->studio_rttvar_ms=(3u*sctp->studio_rttvar_ms+diff+2u)/4u;
        sctp->studio_srtt_ms=(7u*sctp->studio_srtt_ms+sample+4u)/8u;
    }
    if(!sctp->studio_rtt_epoch_ms||now-sctp->studio_rtt_epoch_ms>=1000u){
        sctp->studio_rtt_epoch_ms=now;
        sctp->studio_recent_rtt_max_ms=sample;
    } else if(sample>sctp->studio_recent_rtt_max_ms)sctp->studio_recent_rtt_max_ms=sample;
}

static uint32_t studio_loss_age_ms(const tailrtc_sctp_t *sctp)
{
    uint32_t age=sctp->studio_srtt_ms?sctp->studio_srtt_ms+4u*sctp->studio_rttvar_ms:120u;
    const uint32_t recent=sctp->studio_recent_rtt_max_ms+20u;
    if(age<recent)age=recent;
    if(age<20u)age=20u;
    if(age>200u)age=200u; // existing initial T3 budget, not indefinite deferral
    return age;
}

void sctp_handle_sack(tailrtc_sctp_t *sctp,
                      const uint8_t *body,
                      size_t body_len,
                      uint64_t now_ms)
{
    if (sctp->state != SCTP_STATE_ESTABLISHED || body_len < 12u) {
        return;
    }
    uint32_t cum_tsn = sctp_rd_be32(body + 0);
    uint32_t a_rwnd = sctp_rd_be32(body + 4);
    uint16_t num_gaps = sctp_rd_be16(body + 8);
    if (12u + (size_t)num_gaps * 4u > body_len) {
        return;
    }

    /* Ignore stale SACKs whose cumulative TSN is behind our already-acked tail */
    if (sctp->tx_tail != sctp->tx_next_send) {
        uint32_t last_cum_acked = sctp->tx_chunks[sctp->tx_tail & SCTP_TX_MASK].tsn - 1u;
        if (sctp_tsn_lt(cum_tsn, last_cum_acked)) {
            return;
        }
    }

    sctp->peer_a_rwnd = a_rwnd;

    /* Advance cumulative ack tail */
    uint32_t newly_acked_bytes = 0u;
    int cum_advanced = 0;
    int studio_new_ack = 0;
    uint32_t studio_high_new = cum_tsn;
    const int studio_was_recovering = sctp->studio_recovery_active;
    uint64_t latest_studio_send_ms = 0u;
    int have_studio_rtt_sample = 0;
    while (sctp->tx_tail != sctp->tx_next_send) {
        sctp_tx_chunk_t *c = &sctp->tx_chunks[sctp->tx_tail & SCTP_TX_MASK];
        if (!sctp_tsn_le(c->tsn, cum_tsn)) {
            break;
        }
        if(sctp->cfg.studio_pcm_tx_enabled&&c->sent&&!c->abandoned&&!c->studio_ever_acked) {
            c->studio_ever_acked=1;
            if(!studio_new_ack||sctp_tsn_lt(studio_high_new,c->tsn))studio_high_new=c->tsn;
            studio_new_ack=1;
            if(c->pr_studio&&(!have_studio_rtt_sample||c->send_ms>latest_studio_send_ms)){
                latest_studio_send_ms=c->send_ms;have_studio_rtt_sample=1;
            }
        }
        if (c->sent && !c->sacked && !c->abandoned) {
            if (sctp->flight_bytes >= c->len) {
                sctp->flight_bytes -= c->len;
            } else {
                sctp->flight_bytes = 0u;
            }
            newly_acked_bytes += c->len;
        }
        if (c->pr_studio) sctp->studio_inflight--;
        sctp->tx_tail++;
        cum_advanced = 1;
    }

    if(sctp->studio_recovery_active&&sctp_tsn_le(sctp->studio_recovery_exit,cum_tsn))
        sctp->studio_recovery_active=0;

    /* RFC 9260 §6.2: mark previously gap-acked slots as pending re-confirmation (2)
     * so any TSN withdrawn (reneged) by the peer is cleared back to sacked = 0. */
    for (uint32_t idx = sctp->tx_tail; idx != sctp->tx_next_send; idx++) {
        sctp_tx_chunk_t *c = &sctp->tx_chunks[idx & SCTP_TX_MASK];
        c->studio_reneged_now=0u;
        if (c->sacked == 1u) {
            c->sacked = 2u;
        }
    }

    /* Apply new SACK gap ACK blocks */
    uint32_t highest_gap_tsn = cum_tsn;
    for (uint16_t g = 0; g < num_gaps; g++) {
        uint16_t gstart = sctp_rd_be16(body + 12u + (size_t)g * 4u);
        uint16_t gend = sctp_rd_be16(body + 14u + (size_t)g * 4u);
        if (gstart == 0 || gend < gstart) {
            continue;
        }
        uint32_t lo = cum_tsn + gstart;
        uint32_t hi = cum_tsn + gend;
        if (sctp_tsn_lt(highest_gap_tsn, hi)) {
            highest_gap_tsn = hi;
        }
        for (uint32_t idx = sctp->tx_tail; idx != sctp->tx_next_send; idx++) {
            sctp_tx_chunk_t *c = &sctp->tx_chunks[idx & SCTP_TX_MASK];
            if (!c->abandoned && sctp_tsn_le(lo, c->tsn) && sctp_tsn_le(c->tsn, hi)) {
                if(sctp->cfg.studio_pcm_tx_enabled&&!c->studio_ever_acked) {
                    c->studio_ever_acked=1;
                    if(!studio_new_ack||sctp_tsn_lt(studio_high_new,c->tsn))studio_high_new=c->tsn;
                    studio_new_ack=1;
                    if(c->pr_studio&&(!have_studio_rtt_sample||c->send_ms>latest_studio_send_ms)){
                        latest_studio_send_ms=c->send_ms;have_studio_rtt_sample=1;
                    }
                }
                if (c->sacked == 0u) {
                    if (sctp->flight_bytes >= c->len) {
                        sctp->flight_bytes -= c->len;
                    } else {
                        sctp->flight_bytes = 0u;
                    }
                    newly_acked_bytes += c->len;
                }
                c->sacked = 1u;
            }
        }
    }

    /* Any slot still at sacked == 2 was reneged by peer: clear sacked & restore flight_bytes */
    int reneged = 0;
    for (uint32_t idx = sctp->tx_tail; idx != sctp->tx_next_send; idx++) {
        sctp_tx_chunk_t *c = &sctp->tx_chunks[idx & SCTP_TX_MASK];
        if (c->sacked == 2u) {
            c->studio_reneged_now=1u;
            c->sacked = 0u;
            sctp->flight_bytes += c->len;
            reneged = 1;
        }
    }
    if (reneged && !sctp->t3_active && sctp->tx_tail != sctp->tx_next_send) {
        sctp->t3_active = 1;
        sctp->t3_expire_ms = now_ms + sctp->rto_ms;
    }

    if(have_studio_rtt_sample)studio_update_ack_rtt(sctp,now_ms,latest_studio_send_ms);
    int studio_fast_loss = 0;
    if (num_gaps > 0) {
        int fast_rtx_budget = 8;
        for (uint32_t idx = sctp->tx_tail; idx != sctp->tx_next_send && fast_rtx_budget > 0; idx++) {
            sctp_tx_chunk_t *c = &sctp->tx_chunks[idx & SCTP_TX_MASK];
            if (!c->abandoned && !c->sacked && sctp_tsn_lt(c->tsn, highest_gap_tsn)) {
                if(c->pr_studio){
                    // RFC 9260 §7.2.4 HTNA, plus bounded PR-media age. A
                    // duplicate gap report is not new loss evidence. Allow
                    // reneging and advancing cumulative ACK during recovery.
                    const int new_evidence=c->studio_reneged_now ||
                        (studio_new_ack&&sctp_tsn_lt(c->tsn,studio_high_new)) ||
                        (studio_was_recovering&&cum_advanced);
                    if(new_evidence&&c->miss_indications<3u)c->miss_indications++;
                    if(c->miss_indications<3u)continue;
                    if(now_ms<c->send_ms||now_ms-c->send_ms<studio_loss_age_ms(sctp))continue;
                    // Reevaluate elapsed age with existing evidence, never
                    // invent a fourth report or retry PCM. T3 still applies.
                } else c->miss_indications++;
                if (c->miss_indications == 3u) {
                    if (c->pr_studio) {
                        sctp_abandon_studio(sctp, c);
                        studio_fast_loss = 1;
                    } else {
                        (void)sctp_send_data_chunk(sctp, c);
                        c->send_ms = now_ms;
                        fast_rtx_budget--;
                    }
                }
            }
        }
    }

    /* Grow cwnd on acked bytes */
    if (newly_acked_bytes > 0 && !sctp->studio_recovery_active) {
        if (sctp->cwnd < sctp->ssthresh) {
            sctp->cwnd += newly_acked_bytes;
        } else {
            sctp->cwnd += SCTP_MAX_CHUNK_PAYLOAD;
        }
        if (sctp->cwnd > SCTP_DEFAULT_RWND) {
            sctp->cwnd = SCTP_DEFAULT_RWND;
        }
    }

    if (studio_fast_loss && !sctp->studio_recovery_active) {
        // RFC 9260 §7.2.4: one congestion reduction per recovery point.
        // Leave cwnd/peer limits, control reserve, and T3 response intact.
        sctp->studio_recovery_active=1u;
        sctp->studio_recovery_exit=sctp->tx_chunks[(sctp->tx_next_send-1u)&SCTP_TX_MASK].tsn;
        sctp->ssthresh = sctp->cwnd / 2u;
        if (sctp->ssthresh < 4u * SCTP_MAX_CHUNK_PAYLOAD) sctp->ssthresh = 4u * SCTP_MAX_CHUNK_PAYLOAD;
        sctp->cwnd = sctp->ssthresh;
    }

    if (sctp->tx_tail == sctp->tx_next_send) {
        sctp->t3_active = 0;
        sctp->rto_ms = 200ULL;
    } else if (cum_advanced) {
        sctp->rto_ms = 200ULL;
        sctp->t3_active = 1;
        sctp->t3_expire_ms = now_ms + sctp->rto_ms;
    }

    sctp_maybe_forward_studio(sctp, now_ms);
    sctp_drain_user_queue(sctp, now_ms);
    sctp_flush_tx(sctp, now_ms);
}
