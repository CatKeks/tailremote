/* Single-producer/single-consumer outbound PCM handoff. Caller owns the audio
 * clock and authorization; this queue is not a receiver jitter buffer. */
#ifndef TR_PCM_SPSC_H
#define TR_PCM_SPSC_H

#include "pcm_long_packet.h"
#include <stdatomic.h>

#define TR_PCM_SPSC_MAX_CAPACITY 32u

typedef struct {
    size_t len;
    uint64_t enqueue_us;
    uint8_t payload[TR_PCM_TX_MAX_PACKET];
} tr_pcm_spsc_item;

typedef struct {
    uint32_t capacity;
    unsigned version;
    _Atomic(uint32_t) head;
    _Atomic(uint32_t) tail;
    _Atomic(uint32_t) full_drops;
    _Atomic(uint32_t) stale_drops;
#ifdef TAILRTC_TEST_STUDIO_AGE_METRICS
    _Atomic(uint32_t) high_water;
#endif
    tr_pcm_spsc_item items[TR_PCM_SPSC_MAX_CAPACITY];
} tr_pcm_spsc;

/* Both threads must be stopped before initialization/reset; refuse platforms
 * on which the required atomics would silently become blocking operations. */
static inline int tr_pcm_spsc_init_version(tr_pcm_spsc *q, uint32_t capacity,unsigned version) {
    if ((version!=TR_PCM_VERSION&&version!=TR_PCM_LONG_VERSION)||!q || capacity < 1u || capacity > TR_PCM_SPSC_MAX_CAPACITY) return 0;
    /* Slot indexing uses a power-of-two capacity so uint32 position wrap does
     * not create a slot collision. */
    if (capacity & (capacity - 1u)) return 0;
    q->capacity = capacity;
    q->version = version;
    atomic_init(&q->head, 0u);
    atomic_init(&q->tail, 0u);
    atomic_init(&q->full_drops, 0u);
    atomic_init(&q->stale_drops, 0u);
#ifdef TAILRTC_TEST_STUDIO_AGE_METRICS
    atomic_init(&q->high_water,0u);
#endif
    int lock_free = atomic_is_lock_free(&q->head) && atomic_is_lock_free(&q->tail) &&
        atomic_is_lock_free(&q->full_drops) && atomic_is_lock_free(&q->stale_drops);
    if (!lock_free) q->capacity = 0u;
    return lock_free;
}

static inline int tr_pcm_spsc_init(tr_pcm_spsc *q,uint32_t capacity){return tr_pcm_spsc_init_version(q,capacity,TR_PCM_VERSION);}

/* Producer only. Copy into one preallocated slot; the producer never changes
 * the consumer's tail or overwrites unread memory. Use the same monotonic
 * time source in producer and consumer for queue age, separate from media time. */
static inline int tr_pcm_spsc_push(tr_pcm_spsc *q, const uint8_t *packet, size_t len,
                                   uint64_t enqueue_us) {
    if (!q || !packet || !q->capacity || q->capacity > TR_PCM_SPSC_MAX_CAPACITY ||
        (q->version==TR_PCM_LONG_VERSION?
            (len!=TR_PCM_TX_MAX_PACKET||memcmp(packet,"TRP3",4u)!=0):
            ((len != TR_PCM_HEADER + TR_PCM_SAMPLES * 2u && len != TR_PCM_MAX_PACKET) || memcmp(packet,"TRP2",4u)!=0))) return 0;
    uint32_t head = atomic_load_explicit(&q->head, memory_order_relaxed);
    uint32_t tail = atomic_load_explicit(&q->tail, memory_order_acquire);
    if (head - tail >= q->capacity) {
        atomic_fetch_add_explicit(&q->full_drops, 1u, memory_order_relaxed);
        return 0;
    }
    tr_pcm_spsc_item *item = &q->items[head & (q->capacity - 1u)];
    item->len = len;
    item->enqueue_us = enqueue_us;
    memcpy(item->payload, packet, len);
#ifdef TAILRTC_TEST_STUDIO_AGE_METRICS
    // Producer's observed occupancy at publication, using original capacity.
    // Consumer may have advanced tail concurrently: this is a bounded high-water estimate.
    uint32_t occupancy=head-tail+1u;
    if(occupancy>atomic_load_explicit(&q->high_water,memory_order_relaxed))
        atomic_store_explicit(&q->high_water,occupancy,memory_order_relaxed);
#endif
    atomic_store_explicit(&q->head, head + 1u, memory_order_release);
    return 1;
}

/* Consumer only. Reject stale queue items before trying the network. If a
 * producer publishes after the consumer sampled now_us, leave the future item
 * for the next fresh time sample; an actual clock reset needs external rebase.
 * No waiting/retry of old audio. Returns payload
 * length, zero if no fresh packet, -1 on invalid output capacity/argument.
 * If a packet cannot fit out, it is left for a later correctly sized pop. */
static inline int tr_pcm_spsc_pop(tr_pcm_spsc *q, uint64_t now_us, uint64_t max_age_us,
                                  uint8_t *out, size_t out_capacity, uint64_t *enqueue_us) {
    if (!q || !out || !q->capacity || q->capacity > TR_PCM_SPSC_MAX_CAPACITY) return -1;
    /* At most one queue's capacity is inspected per call even while a producer
     * concurrently fills newly freed slots. */
    for (uint32_t i = 0; i < q->capacity; ++i) {
        uint32_t tail = atomic_load_explicit(&q->tail, memory_order_relaxed);
        uint32_t head = atomic_load_explicit(&q->head, memory_order_acquire);
        if (tail == head) return 0;
        const tr_pcm_spsc_item *item = &q->items[tail & (q->capacity - 1u)];
        if (now_us < item->enqueue_us) return 0;
        if (now_us - item->enqueue_us > max_age_us) {
            atomic_fetch_add_explicit(&q->stale_drops, 1u, memory_order_relaxed);
            atomic_store_explicit(&q->tail, tail + 1u, memory_order_release);
            continue;
        }
        if (item->len > out_capacity) return -1;
        size_t len = item->len;
        memcpy(out, item->payload, len);
        if (enqueue_us) *enqueue_us = item->enqueue_us;
        atomic_store_explicit(&q->tail, tail + 1u, memory_order_release);
        return (int)len;
    }
    return 0;
}

#ifdef TAILRTC_TEST_STUDIO_FRESH_RETRY
/* Lab-only: consumer holds the current head in its original SPSC slot.
 * It may retry pre-allocation admission while the original age is valid.
 * Producer cannot overwrite the held slot. Peek still expires stale items. */
static inline int tr_pcm_spsc_peek_fresh(tr_pcm_spsc *q, uint64_t now_us, uint64_t max_age_us,
                                  uint8_t *out, size_t out_capacity, uint64_t *enqueue_us) {
    if (!q || !out || !q->capacity || q->capacity > TR_PCM_SPSC_MAX_CAPACITY) return -1;
    /* At most one queue's capacity is inspected per call even while a producer
     * concurrently fills newly freed slots. */
    for (uint32_t i = 0; i < q->capacity; ++i) {
        uint32_t tail = atomic_load_explicit(&q->tail, memory_order_relaxed);
        uint32_t head = atomic_load_explicit(&q->head, memory_order_acquire);
        if (tail == head) return 0;
        const tr_pcm_spsc_item *item = &q->items[tail & (q->capacity - 1u)];
        if (now_us < item->enqueue_us) return 0;
        if (now_us - item->enqueue_us > max_age_us) {
            atomic_fetch_add_explicit(&q->stale_drops, 1u, memory_order_relaxed);
            atomic_store_explicit(&q->tail, tail + 1u, memory_order_release);
            continue;
        }
        if (item->len > out_capacity) return -1;
        size_t len = item->len;
        memcpy(out, item->payload, len);
        if (enqueue_us) *enqueue_us = item->enqueue_us;
        return (int)len;
    }
    return 0;
}

/* Called by the one consumer only after a successful peek; no intervening peek. */
static inline void tr_pcm_spsc_consume_peeked(tr_pcm_spsc *q) {
    uint32_t tail=atomic_load_explicit(&q->tail,memory_order_relaxed);
    atomic_store_explicit(&q->tail,tail+1u,memory_order_release);
}
#endif

#endif
