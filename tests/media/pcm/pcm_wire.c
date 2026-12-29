#include "../../../shared/pcm_audio_wire.h"
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>

static tr_pcm_format format_from(const char *rate, const char *bits) {
    tr_pcm_format f = {(uint32_t)strtoul(rate, NULL, 10), (uint8_t)strtoul(bits, NULL, 10)};
    assert(tr_pcm_format_valid(f));
    return f;
}
static tr_pcm_position fixture_position(void) {
    tr_pcm_position p = {UINT32_MAX, UINT64_C(0xfedcba9876543210)};
    return p;
}
static void fixture_samples(tr_pcm_format f, int32_t *samples) {
    int32_t lo = tr_pcm_sample_min(f), hi = tr_pcm_sample_max(f);
    for (size_t i = 0; i < TR_PCM_SAMPLES; ++i) {
        switch (i % 8u) {
            case 0: samples[i] = lo; break;
            case 1: samples[i] = hi; break;
            case 2: samples[i] = -1; break;
            case 3: samples[i] = 0; break;
            case 4: samples[i] = 1; break;
            case 5: samples[i] = lo + (int32_t)i; break;
            case 6: samples[i] = hi - (int32_t)i; break;
            default: samples[i] = -(int32_t)(i * 17u); break;
        }
    }
}
static void test_format(tr_pcm_format f) {
    uint8_t packet[TR_PCM_MAX_PACKET], changed[TR_PCM_MAX_PACKET];
    int32_t samples[TR_PCM_SAMPLES], result[TR_PCM_SAMPLES], tmp;
    tr_pcm_position pos = fixture_position(), decoded = {0, 0};
    fixture_samples(f, samples);
    size_t length = tr_pcm_packet_size(f);
    assert(length == (f.bits == 16u ? 504u : 744u));
    assert(tr_pcm_encode(packet, sizeof packet, f, pos, samples, TR_PCM_SAMPLES) == length);
    assert(!memcmp(packet, "TRP2", 4));
    assert(tr_pcm_decode(packet, length, f, &decoded, result, TR_PCM_SAMPLES));
    assert(decoded.sequence == pos.sequence && decoded.frame_start == pos.frame_start);
    assert(!memcmp(samples, result, sizeof samples));
    assert(!tr_pcm_decode(packet, length - 1u, f, &decoded, result, TR_PCM_SAMPLES));
    assert(!tr_pcm_decode(packet, length + 1u, f, &decoded, result, TR_PCM_SAMPLES));
    tr_pcm_format other_rate = {f.rate == 48000u ? 44100u : 48000u, f.bits};
    assert(!tr_pcm_decode(packet, length, other_rate, &decoded, result, TR_PCM_SAMPLES));
    tr_pcm_format other_bits = {f.rate, f.bits == 16u ? 24u : 16u};
    assert(!tr_pcm_decode(packet, length, other_bits, &decoded, result, TR_PCM_SAMPLES));
    memcpy(changed, packet, length); changed[3] = '1';
    assert(!tr_pcm_decode(changed, length, f, &decoded, result, TR_PCM_SAMPLES));
    memcpy(changed, packet, length); changed[12] = 1;
    assert(!tr_pcm_decode(changed, length, f, &decoded, result, TR_PCM_SAMPLES));
    memcpy(changed, packet, length); changed[13] = 1;
    assert(!tr_pcm_decode(changed, length, f, &decoded, result, TR_PCM_SAMPLES));
    memcpy(changed, packet, length); changed[14] = 121;
    assert(!tr_pcm_decode(changed, length, f, &decoded, result, TR_PCM_SAMPLES));
    memcpy(changed, packet, length);
    samples[0] = tr_pcm_sample_min(f) - 1;
    assert(!tr_pcm_encode(packet, length, f, pos, samples, TR_PCM_SAMPLES));
    assert(!memcmp(packet, changed, length));
    samples[0] = tr_pcm_sample_max(f) + 1;
    assert(!tr_pcm_encode(packet, length, f, pos, samples, TR_PCM_SAMPLES));
    assert(!tr_pcm_encode(packet, length - 1u, f, pos, samples, TR_PCM_SAMPLES));
    assert(tr_pcm_quantize(-1.5, f, &tmp) && tmp == tr_pcm_sample_min(f));
    assert(tr_pcm_quantize(1.5, f, &tmp) && tmp == tr_pcm_sample_max(f));
    assert(tr_pcm_quantize(0.0, f, &tmp) && tmp == 0);
    double half_lsb = -0.5 / tr_pcm_sample_min(f);
    assert(tr_pcm_quantize(half_lsb, f, &tmp) && tmp == 1);
    assert(tr_pcm_quantize(-half_lsb, f, &tmp) && tmp == -1);
    assert(!tr_pcm_quantize(NAN, f, &tmp));
    assert(!tr_pcm_quantize(INFINITY, f, &tmp));
}
int main(int argc, char **argv) {
    if (argc == 1) {
        const uint32_t rates[] = {44100u, 48000u};
        const uint8_t bits[] = {16u, 24u};
        for (size_t r = 0; r < 2u; r++)
            for (size_t b = 0; b < 2u; b++) {
                tr_pcm_format f = {rates[r], bits[b]};
                test_format(f);
            }
        tr_pcm_format invalid = {96000u, 16u};
        assert(!tr_pcm_packet_size(invalid));
        puts("Native PCM codec: 4 formats passed");
        return 0;
    }
    if (argc != 4) return 2;
    tr_pcm_format f = format_from(argv[2], argv[3]);
    tr_pcm_position pos = fixture_position();
    uint8_t packet[TR_PCM_MAX_PACKET];
    int32_t samples[TR_PCM_SAMPLES];
    fixture_samples(f, samples);
    if (!strcmp(argv[1], "emit")) {
        size_t length = tr_pcm_encode(packet, sizeof packet, f, pos, samples, TR_PCM_SAMPLES);
        return length && fwrite(packet, 1u, length, stdout) == length ? 0 : 1;
    }
    if (!strcmp(argv[1], "check")) {
        size_t length = tr_pcm_packet_size(f);
        if (fread(packet, 1u, length, stdin) != length || fgetc(stdin) != EOF) return 1;
        tr_pcm_position decoded;
        int32_t result[TR_PCM_SAMPLES];
        return tr_pcm_decode(packet, length, f, &decoded, result, TR_PCM_SAMPLES) &&
            pos.sequence == decoded.sequence && pos.frame_start == decoded.frame_start &&
            !memcmp(samples, result, sizeof samples) ? 0 : 1;
    }
    return 2;
}
