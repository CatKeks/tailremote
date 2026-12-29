/* Experimental, versioned stereo PCM wire codec. Not a TailRTC media path yet.
 * TRP2: 24-byte little-endian header + 120 interleaved stereo samples/frames.
 * Frame position counts samples per channel from a stream epoch, not wall time.
 * The authenticated session must negotiate rate/format before accepting packets.
 */
#ifndef TR_PCM_AUDIO_WIRE_H
#define TR_PCM_AUDIO_WIRE_H
#include <stddef.h>
#include <stdint.h>
#include <math.h>
#include <string.h>

#define TR_PCM_VERSION 2u
#define TR_PCM_CHANNELS 2u
#define TR_PCM_FRAMES 120u
#define TR_PCM_SAMPLES (TR_PCM_FRAMES * TR_PCM_CHANNELS)
#define TR_PCM_HEADER 24u
#define TR_PCM_MAX_PACKET (TR_PCM_HEADER + TR_PCM_SAMPLES * 3u)
#define TR_PCM_FMT_S16LE 2u
#define TR_PCM_FMT_S24LE 3u

typedef struct {
    uint32_t rate;
    uint8_t bits;
} tr_pcm_format;

typedef struct {
    uint32_t sequence;
    uint64_t frame_start;
} tr_pcm_position;

static inline int tr_pcm_format_valid(tr_pcm_format f) {
    return (f.rate == 44100u || f.rate == 48000u) && (f.bits == 16u || f.bits == 24u);
}

static inline size_t tr_pcm_packet_size(tr_pcm_format f) {
    return tr_pcm_format_valid(f) ? TR_PCM_HEADER + TR_PCM_SAMPLES * (f.bits / 8u) : 0u;
}

static inline void tr_pcm_put32(uint8_t *p, uint32_t v) {
    p[0] = (uint8_t)v; p[1] = (uint8_t)(v >> 8);
    p[2] = (uint8_t)(v >> 16); p[3] = (uint8_t)(v >> 24);
}

static inline uint32_t tr_pcm_get32(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) |
           ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

static inline int32_t tr_pcm_sample_min(tr_pcm_format f) {
    return f.bits == 16u ? -32768 : -8388608;
}
static inline int32_t tr_pcm_sample_max(tr_pcm_format f) {
    return f.bits == 16u ? 32767 : 8388607;
}

/* Quantization is separate from the wire codec. Round ties away from zero,
 * saturate normalized input, reject non-finite values. No dither, resampling,
 * or dynamics processing; callers own audio-source level and rate conversion.
 */
static inline int tr_pcm_quantize(double value, tr_pcm_format f, int32_t *out) {
    if (!out || !tr_pcm_format_valid(f) || !isfinite(value)) return 0;
    const int32_t lo = tr_pcm_sample_min(f), hi = tr_pcm_sample_max(f);
    if (value <= -1.0) { *out = lo; return 1; }
    if (value >=  1.0) { *out = hi; return 1; }
    double scaled = value * -(double)lo;
    int32_t rounded = (int32_t)(scaled + (scaled < 0.0 ? -0.5 : 0.5));
    if (rounded < lo) rounded = lo;
    if (rounded > hi) rounded = hi;
    *out = rounded;
    return 1;
}

/* Exact range-checked signed integer samples; no quantization in this API.
 * Return bytes written, 0 on failure, without modifying output on failure.
 */
static inline size_t tr_pcm_encode(uint8_t *out, size_t capacity,
                                   tr_pcm_format f, tr_pcm_position pos,
                                   const int32_t *samples, size_t sample_count) {
    const size_t length = tr_pcm_packet_size(f);
    if (!length || !out || !samples || capacity < length ||
        sample_count != TR_PCM_SAMPLES) return 0;
    const int32_t lo = tr_pcm_sample_min(f), hi = tr_pcm_sample_max(f);
    for (size_t i = 0; i < sample_count; ++i)
        if (samples[i] < lo || samples[i] > hi) return 0;

    memcpy(out, "TRP2", 4);
    tr_pcm_put32(out + 4, pos.sequence);
    tr_pcm_put32(out + 8, f.rate);
    out[12] = TR_PCM_CHANNELS;
    out[13] = f.bits == 16u ? TR_PCM_FMT_S16LE : TR_PCM_FMT_S24LE;
    out[14] = TR_PCM_FRAMES; out[15] = 0u;
    tr_pcm_put32(out + 16, (uint32_t)pos.frame_start);
    tr_pcm_put32(out + 20, (uint32_t)(pos.frame_start >> 32));
    size_t o = TR_PCM_HEADER;
    for (size_t i = 0; i < sample_count; ++i) {
        uint32_t value = (uint32_t)samples[i];
        out[o++] = (uint8_t)value;
        out[o++] = (uint8_t)(value >> 8);
        if (f.bits == 24u) out[o++] = (uint8_t)(value >> 16);
    }
    return length;
}

/* expected is the format negotiated for this direction. Do not infer a format
 * or switch rate from untrusted packets. Reject v1 and malformed lengths.
 */
static inline int tr_pcm_decode(const uint8_t *packet, size_t length,
                                tr_pcm_format expected, tr_pcm_position *pos,
                                int32_t *out, size_t sample_count) {
    const size_t expected_length = tr_pcm_packet_size(expected);
    if (!expected_length || length != expected_length || !packet || !pos ||
        !out || sample_count < TR_PCM_SAMPLES) return 0;
    if (memcmp(packet, "TRP2", 4) != 0 ||
        tr_pcm_get32(packet + 8) != expected.rate ||
        packet[12] != TR_PCM_CHANNELS ||
        packet[13] != (expected.bits == 16u ? TR_PCM_FMT_S16LE : TR_PCM_FMT_S24LE) ||
        packet[14] != TR_PCM_FRAMES || packet[15] != 0u) return 0;

    const uint32_t sign = expected.bits == 16u ? 0x8000u : 0x800000u;
    const uint32_t modulus = sign * 2u;
    size_t o = TR_PCM_HEADER;
    for (size_t i = 0; i < TR_PCM_SAMPLES; ++i) {
        uint32_t value = packet[o++];
        value |= (uint32_t)packet[o++] << 8;
        if (expected.bits == 24u) value |= (uint32_t)packet[o++] << 16;
        /* Cast only values <= INT32_MAX to avoid implementation-defined sign extension. */
        out[i] = value >= sign ? (int32_t)value - (int32_t)modulus : (int32_t)value;
    }
    pos->sequence = tr_pcm_get32(packet + 4);
    pos->frame_start = (uint64_t)tr_pcm_get32(packet + 16) |
                       ((uint64_t)tr_pcm_get32(packet + 20) << 32);
    return 1;
}
#endif
