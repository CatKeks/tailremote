/* Experimental native capture packetizer. Caller owns device permissions,
 * resampling and calibrated sample-clock epochs. No capture is started here. */
#ifndef TR_PCM_CAPTURE_H
#define TR_PCM_CAPTURE_H

#include "pcm_long_packet.h"

#define TR_PCM_CAPTURE_MAX_FRAMES 8192u

enum tr_pcm_capture_result {
    TR_PCM_CAPTURE_OK = 0,
    TR_PCM_CAPTURE_INVALID = -1,
    TR_PCM_CAPTURE_DISCONTINUITY = -2
};

/* Input types describe the actual source precision, not the requested wire
 * bit depth. An S16 source cannot be advertised as a 24-bit capture. */
enum tr_pcm_capture_input {
    TR_PCM_CAPTURE_FLOAT32,
    TR_PCM_CAPTURE_S16,
    TR_PCM_CAPTURE_S24_IN_I32
};

/* I/O must not be performed from the audio callback: emit must be a bounded
 * copy into a separate nonblocking queue. The packet pointer is ephemeral.
 * Return nonzero for accepted, zero for dropped; timeline advances either way. */
typedef int (*tr_pcm_capture_emit)(void *context, const uint8_t *packet, size_t bytes);

typedef struct {
    tr_pcm_format format;
    tr_pcm_capture_emit emit;
    void *context;
    uint32_t next_sequence;
    uint64_t next_packet_frame;
    unsigned version;
    unsigned frames_per_packet;
    size_t pending_frames;
    int32_t pending[TR_PCM_TX_MAX_SAMPLES];
    uint64_t generated_packets;
    uint64_t dropped_packets;
    uint64_t discarded_partial_frames;
} tr_pcm_capture;

static inline int tr_pcm_capture_init_version(tr_pcm_capture *p, tr_pcm_format format,
                                      unsigned version, unsigned frames,
                                      tr_pcm_position start, tr_pcm_capture_emit emit,
                                      void *context) {
    if (!p || (version != TR_PCM_VERSION && version != TR_PCM_LONG_VERSION) ||
        frames == 0u || !tr_pcm_tx_profile_valid(format, version, frames) || !emit) return 0;
    memset(p, 0, sizeof(*p));
    p->format = format;
    p->version = version;
    p->frames_per_packet = frames;
    p->emit = emit;
    p->context = context;
    p->next_sequence = start.sequence;
    p->next_packet_frame = start.frame_start;
    return 1;
}

static inline int tr_pcm_capture_init(tr_pcm_capture *p, tr_pcm_format format,
                                      tr_pcm_position start, tr_pcm_capture_emit emit,
                                      void *context) {
    return tr_pcm_capture_init_version(p, format, TR_PCM_VERSION, TR_PCM_FRAMES, start, emit, context);
}

/* Explicit epoch reset, after authenticated device/clock discontinuity handling.
 * The caller must also reset the receiver's queue and stop producers while changing
 * profiles. This helper never silently switches sample rate or replays stale audio. */
static inline void tr_pcm_capture_rebase(tr_pcm_capture *p, tr_pcm_position start) {
    if (!p) return;
    p->discarded_partial_frames += p->pending_frames;
    p->pending_frames = 0u;
    p->next_sequence = start.sequence;
    p->next_packet_frame = start.frame_start;
}

/* One producer thread. The provided first_frame is its sample clock position in
 * the explicitly established stream epoch. Source rate must already match the
 * selected profile; resampling must happen before this boundary. Inputs are
 * interleaved stereo, actual source precision as described by the input type.
 * Validate the complete input block before changing any state. */
static inline int tr_pcm_capture_push(tr_pcm_capture *p, enum tr_pcm_capture_input kind,
                                      const void *input, size_t frames, uint32_t source_rate,
                                      uint64_t first_frame) {
    if (!p || !p->emit || !tr_pcm_tx_profile_valid(p->format,p->version,p->frames_per_packet) ||
        p->frames_per_packet == 0u || p->pending_frames >= p->frames_per_packet || source_rate != p->format.rate ||
        frames > TR_PCM_CAPTURE_MAX_FRAMES || (!input && frames) ||
        (kind != TR_PCM_CAPTURE_FLOAT32 && kind != TR_PCM_CAPTURE_S16 &&
         kind != TR_PCM_CAPTURE_S24_IN_I32) ||
        (kind == TR_PCM_CAPTURE_S16 && p->format.bits != 16u)) return TR_PCM_CAPTURE_INVALID;
    if (first_frame != p->next_packet_frame + (uint64_t)p->pending_frames)
        return TR_PCM_CAPTURE_DISCONTINUITY;

    const size_t count = frames * TR_PCM_CHANNELS;
    if (kind == TR_PCM_CAPTURE_FLOAT32) {
        const float *src = (const float *)input;
        for (size_t i = 0; i < count; ++i)
            if (!isfinite(src[i])) return TR_PCM_CAPTURE_INVALID;
    } else if (kind == TR_PCM_CAPTURE_S24_IN_I32) {
        const int32_t *src = (const int32_t *)input;
        for (size_t i = 0; i < count; ++i)
            if (src[i] < -8388608 || src[i] > 8388607) return TR_PCM_CAPTURE_INVALID;
    }

    for (size_t i = 0; i < frames; ++i) {
        for (size_t ch = 0; ch < TR_PCM_CHANNELS; ++ch) {
            size_t at = i * TR_PCM_CHANNELS + ch;
            int32_t sample = 0;
            if (kind == TR_PCM_CAPTURE_FLOAT32) {
                (void)tr_pcm_quantize((double)((const float *)input)[at], p->format, &sample);
            } else if (kind == TR_PCM_CAPTURE_S16) {
                sample = ((const int16_t *)input)[at];
            } else {
                int32_t source = ((const int32_t *)input)[at];
                if (p->format.bits == 24u) sample = source;
                else (void)tr_pcm_quantize((double)source / 8388608.0, p->format, &sample);
            }
            p->pending[p->pending_frames * TR_PCM_CHANNELS + ch] = sample;
        }
        if (++p->pending_frames == p->frames_per_packet) {
            uint8_t packet[TR_PCM_TX_MAX_PACKET];
            tr_pcm_position pos = {p->next_sequence, p->next_packet_frame};
            size_t len = tr_pcm_tx_encode(packet, sizeof(packet), p->format, p->version,p->frames_per_packet,pos,p->pending,p->frames_per_packet*TR_PCM_CHANNELS);
            ++p->generated_packets;
            if (!len || !p->emit(p->context, packet, len)) ++p->dropped_packets;
            p->next_sequence += 1u;
            p->next_packet_frame += p->frames_per_packet;
            p->pending_frames = 0u;
        }
    }
    return TR_PCM_CAPTURE_OK;
}

#endif
