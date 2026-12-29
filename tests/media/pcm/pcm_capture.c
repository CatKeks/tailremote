#include "../../../shared/pcm_capture.h"
#include "../../../shared/pcm_spsc.h"

#include <assert.h>
#include <pthread.h>
#include <sched.h>
#include <stdio.h>

typedef struct {
    size_t n;
    size_t bytes[8];
    uint8_t packets[8][TR_PCM_MAX_PACKET];
    int drop_second;
} sink_t;

static int capture_emit(void *opaque, const uint8_t *packet, size_t len) {
    sink_t *sink = (sink_t *)opaque;
    assert(sink->n < 8u && len <= TR_PCM_MAX_PACKET);
    size_t at = sink->n++;
    sink->bytes[at] = len;
    memcpy(sink->packets[at], packet, len);
    return !(sink->drop_second && at == 1u);
}

static void test_float_precision_and_epochs(void) {
    const float exact24 = 1.0f / 8388608.0f;
    for (uint32_t rate = 44100u; rate <= 48000u; rate += 3900u) {
        for (uint8_t bits = 16u; bits <= 24u; bits += 8u) {
            tr_pcm_format fmt = {rate, bits};
            tr_pcm_position pos = {UINT32_MAX - 1u, UINT64_MAX - 119u};
            tr_pcm_capture cap;
            sink_t sink = {0};
            sink.drop_second = 1;
            assert(tr_pcm_capture_init(&cap, fmt, pos, capture_emit, &sink));
            float samples[360u * 2u];
            for (size_t i = 0; i < 720u; ++i)
                samples[i] = (float)((int)(i % 100u) - 50) / 64.0f;
            samples[0] = exact24;
            samples[1] = -1.0f;
            samples[2] = 1.0f;
            samples[3] = -exact24;
            samples[4] = 1.5f;
            samples[5] = -2.0f;
            size_t chunks[] = {37u, 1u, 82u, 121u, 119u};
            size_t offset = 0u;
            for (size_t i = 0; i < sizeof(chunks)/sizeof(chunks[0]); ++i) {
                size_t n = chunks[i];
                assert(tr_pcm_capture_push(&cap, TR_PCM_CAPTURE_FLOAT32, samples + offset * 2u, n,
                                           rate, pos.frame_start + offset) == TR_PCM_CAPTURE_OK);
                offset += n;
            }
            assert(offset == 360u && sink.n == 3u && cap.pending_frames == 0u);
            assert(cap.generated_packets == 3u && cap.dropped_packets == 1u);
            for (size_t i = 0; i < sink.n; ++i) {
                tr_pcm_position decoded;
                int32_t out[TR_PCM_SAMPLES];
                assert(tr_pcm_decode(sink.packets[i], sink.bytes[i], fmt, &decoded, out, TR_PCM_SAMPLES));
                assert(decoded.sequence == pos.sequence + (uint32_t)i);
                assert(decoded.frame_start == pos.frame_start + (uint64_t)i * TR_PCM_FRAMES);
                for (size_t j = 0; j < TR_PCM_SAMPLES; ++j) {
                    int32_t expected;
                    assert(tr_pcm_quantize(samples[i * TR_PCM_SAMPLES + j], fmt, &expected));
                    assert(out[j] == expected);
                }
                if (i == 0u) assert(out[0] == (bits == 24u ? 1 : 0) && out[3] == (bits == 24u ? -1 : 0));
            }
            assert(cap.next_sequence == 1u && cap.next_packet_frame == 240u);
            uint64_t current = cap.next_packet_frame;
            assert(tr_pcm_capture_push(&cap, TR_PCM_CAPTURE_FLOAT32, samples, 10u, rate, current) == 0);
            assert(cap.pending_frames == 10u);
            assert(tr_pcm_capture_push(&cap, TR_PCM_CAPTURE_FLOAT32, samples, 1u, rate, current+11u) ==
                   TR_PCM_CAPTURE_DISCONTINUITY);
            assert(tr_pcm_capture_push(&cap, TR_PCM_CAPTURE_FLOAT32, samples, 1u,
                                       rate == 48000u ? 44100u : 48000u, current+10u) == TR_PCM_CAPTURE_INVALID);
            float invalid[] = {NAN, 0.0f};
            assert(tr_pcm_capture_push(&cap, TR_PCM_CAPTURE_FLOAT32, invalid, 1u, rate, current+10u) ==
                   TR_PCM_CAPTURE_INVALID);
            assert(cap.pending_frames == 10u && sink.n == 3u);
            tr_pcm_position new_epoch = {100u, 65536u};
            tr_pcm_capture_rebase(&cap, new_epoch);
            assert(cap.discarded_partial_frames == 10u && cap.pending_frames == 0u);
            assert(tr_pcm_capture_push(&cap, TR_PCM_CAPTURE_FLOAT32, samples, 120u, rate, new_epoch.frame_start) == 0);
            tr_pcm_position decoded;
            int32_t out[TR_PCM_SAMPLES];
            assert(tr_pcm_decode(sink.packets[3], sink.bytes[3], fmt, &decoded, out, TR_PCM_SAMPLES));
            assert(decoded.sequence == new_epoch.sequence && decoded.frame_start == new_epoch.frame_start);
        }
    }
}

static void test_integer_sources(void) {
    int16_t i16[TR_PCM_SAMPLES];
    int32_t i24[TR_PCM_SAMPLES];
    for (size_t i = 0; i < TR_PCM_SAMPLES; ++i) {
        i16[i] = (int16_t)((int)i * 31 - 32768);
        i24[i] = (int32_t)((int)i * 277 - 8388608);
    }
    i16[1] = 32767;
    i24[1] = 8388607;
    tr_pcm_position start = {0u,0u}, pos;
    tr_pcm_capture cap;
    sink_t sink = {0};
    int32_t out[TR_PCM_SAMPLES];
    tr_pcm_format fmt = {48000u,24u};
    assert(tr_pcm_capture_init(&cap, fmt, start, capture_emit, &sink));
    /* Never up-pad an already truncated 16-bit source as "24-bit capture". */
    assert(tr_pcm_capture_push(&cap, TR_PCM_CAPTURE_S16, i16, 120u, 48000u, 0u) == TR_PCM_CAPTURE_INVALID);
    i24[5] = 8388608;
    assert(tr_pcm_capture_push(&cap, TR_PCM_CAPTURE_S24_IN_I32, i24, 120u, 48000u, 0u) ==
           TR_PCM_CAPTURE_INVALID);
    i24[5] = -8388607;
    assert(tr_pcm_capture_push(&cap, TR_PCM_CAPTURE_S24_IN_I32, i24, 120u, 48000u, 0u) == 0);
    assert(tr_pcm_decode(sink.packets[0], sink.bytes[0], fmt, &pos, out, TR_PCM_SAMPLES));
    assert(memcmp(i24, out, sizeof(i24)) == 0);
    fmt.bits = 16u;
    assert(tr_pcm_capture_init(&cap, fmt, start, capture_emit, &sink));
    assert(tr_pcm_capture_push(&cap, TR_PCM_CAPTURE_S16, i16, 120u, 48000u, 0u) == 0);
    assert(tr_pcm_decode(sink.packets[1], sink.bytes[1], fmt, &pos, out, TR_PCM_SAMPLES));
    for (size_t i = 0; i < TR_PCM_SAMPLES; ++i) assert(out[i] == i16[i]);
    assert(tr_pcm_capture_push(&cap, TR_PCM_CAPTURE_S24_IN_I32, i24, 120u, 48000u, 120u) == 0);
    assert(tr_pcm_decode(sink.packets[2], sink.bytes[2], fmt, &pos, out, TR_PCM_SAMPLES));
    for (size_t i = 0; i < TR_PCM_SAMPLES; ++i) {
        int32_t value;
        assert(tr_pcm_quantize((double)i24[i]/8388608.0, fmt, &value));
        assert(out[i] == value);
    }
}

static size_t make_packet(uint8_t *packet, uint32_t seq) {
    tr_pcm_format fmt = {48000u,24u};
    tr_pcm_position pos = {seq, (uint64_t)seq * 120u};
    int32_t samples[TR_PCM_SAMPLES];
    for (size_t i = 0; i < TR_PCM_SAMPLES; ++i)
        samples[i] = (int32_t)((seq * 13u + (uint32_t)i) % 16777216u) - 8388608;
    return tr_pcm_encode(packet, TR_PCM_MAX_PACKET, fmt, pos, samples, TR_PCM_SAMPLES);
}

static uint32_t verify_packet(const uint8_t *packet, size_t bytes) {
    tr_pcm_format fmt = {48000u,24u};
    tr_pcm_position pos;
    int32_t decoded[TR_PCM_SAMPLES];
    assert(tr_pcm_decode(packet, bytes, fmt, &pos, decoded, TR_PCM_SAMPLES));
    assert(pos.frame_start == (uint64_t)pos.sequence * 120u);
    for (size_t i = 0; i < TR_PCM_SAMPLES; ++i)
        assert(decoded[i] == (int32_t)((pos.sequence * 13u + (uint32_t)i) % 16777216u) - 8388608);
    return pos.sequence;
}

static void test_spsc_bounds_and_age(void) {
    tr_pcm_spsc q;
    assert(!tr_pcm_spsc_init(&q, 3u));
    assert(tr_pcm_spsc_init(&q, 4u));
    atomic_store(&q.head, UINT32_MAX - 1u);
    atomic_store(&q.tail, UINT32_MAX - 1u);
    uint8_t packet[TR_PCM_MAX_PACKET], out[TR_PCM_MAX_PACKET];
    for (uint32_t i = 0; i < 4u; ++i) {
        size_t len = make_packet(packet, i);
        assert(tr_pcm_spsc_push(&q, packet, len, 10000u + (uint64_t)i*2500u));
    }
    size_t len = make_packet(packet, 4u);
    assert(!tr_pcm_spsc_push(&q, packet, len, 20000u));
    assert(atomic_load(&q.full_drops) == 1u);
    /* First two items are too old; third fits exactly; ring indices wrap. */
    uint64_t at = 0u;
    int n = tr_pcm_spsc_pop(&q, 20000u, 5000u, out, sizeof(out), &at);
    assert(n == (int)len && verify_packet(out, (size_t)n) == 2u && at == 15000u);
    assert(atomic_load(&q.stale_drops) == 2u);
    assert(tr_pcm_spsc_pop(&q, 20000u, 5000u, out, 10u, NULL) == -1);
    n = tr_pcm_spsc_pop(&q, 20000u, 5000u, out, sizeof(out), NULL);
    assert(n == (int)len && verify_packet(out, (size_t)n) == 3u);
    assert(tr_pcm_spsc_pop(&q, 20000u, 5000u, out, sizeof(out), NULL) == 0);
    /* A fresh publication just after the consumer's clock sample is not stale. */
    assert(tr_pcm_spsc_push(&q, packet, len, 21000u));
    assert(tr_pcm_spsc_pop(&q, 20999u, 5000u, out, sizeof(out), NULL) == 0);
    n = tr_pcm_spsc_pop(&q, 21001u, 5000u, out, sizeof(out), NULL);
    assert(n == (int)len && verify_packet(out, (size_t)n) == 4u);
}

#define CONCURRENT_FRAMES 100000u
typedef struct {
    tr_pcm_spsc queue;
    _Atomic(uint32_t) finished;
    uint32_t accepted;
    uint32_t consumed;
} stress_t;

static void *produce(void *opaque) {
    stress_t *s = (stress_t *)opaque;
    uint8_t packet[TR_PCM_MAX_PACKET];
    for (uint32_t seq = 0; seq < CONCURRENT_FRAMES; ++seq) {
        size_t len = make_packet(packet, seq);
        if (tr_pcm_spsc_push(&s->queue, packet, len, seq)) ++s->accepted;
        else sched_yield(); /* drop this packet; do not retry stale audio */
    }
    atomic_store_explicit(&s->finished, 1u, memory_order_release);
    return NULL;
}

static void *consume(void *opaque) {
    stress_t *s = (stress_t *)opaque;
    uint8_t packet[TR_PCM_MAX_PACKET];
    uint32_t prev = 0;
    for (;;) {
        int n = tr_pcm_spsc_pop(&s->queue, UINT64_MAX, UINT64_MAX, packet, sizeof(packet), NULL);
        assert(n >= 0);
        if (n > 0) {
            uint32_t seq = verify_packet(packet, (size_t)n);
            if (s->consumed) assert(seq > prev);
            prev = seq;
            ++s->consumed;
        } else if (atomic_load_explicit(&s->finished, memory_order_acquire)) {
            if (atomic_load_explicit(&s->queue.head, memory_order_acquire) ==
                atomic_load_explicit(&s->queue.tail, memory_order_relaxed)) break;
        } else sched_yield();
    }
    return NULL;
}

static void test_spsc_concurrent(void) {
    stress_t s;
    assert(tr_pcm_spsc_init(&s.queue, 8u));
    atomic_init(&s.finished, 0u);
    s.accepted = s.consumed = 0u;
    pthread_t producer, consumer;
    assert(pthread_create(&producer, NULL, produce, &s) == 0);
    assert(pthread_create(&consumer, NULL, consume, &s) == 0);
    assert(pthread_join(producer, NULL) == 0);
    assert(pthread_join(consumer, NULL) == 0);
    assert(s.accepted > 0u && s.accepted == s.consumed);
    assert(s.accepted + atomic_load(&s.queue.full_drops) == CONCURRENT_FRAMES);
    assert(atomic_load(&s.queue.stale_drops) == 0u);
    printf("Native PCM SPSC: %u accepted/checked, %u capacity drops, no corruption\n",
           s.accepted, atomic_load(&s.queue.full_drops));
}

int main(void) {
    test_float_precision_and_epochs();
    test_integer_sources();
    test_spsc_bounds_and_age();
    test_spsc_concurrent();
    puts("Native PCM capture packetizer/queue: PASS");
    return 0;
}
