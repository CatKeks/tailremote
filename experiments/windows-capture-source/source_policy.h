#pragma once

// Portable policy only: no capture device, OS input, sockets, or pixels.
// Callers MUST bind Origin to their verified local UI boundary; an untrusted
// request must never be permitted to supply Origin::Local. Leases are private
// in-process snapshots, not serializable credentials. Only FrameMeta may be
// exposed by an eventual transport, after revalidating its lease.
#include <array>
#include <cstddef>
#include <cstdint>
#include <limits>
#include <mutex>
#include <optional>

namespace studio::capture {

enum class Origin { Local, Remote };
enum class Track : std::uint8_t { Screen, Camera };
enum class SourceKind : std::uint8_t { Monitor, Window, Camera };
enum class PixelFormat : std::uint8_t { BGRA8, RGBA8, NV12 };

struct Source {
    SourceKind kind{};
    std::uint64_t opaqueId{}; // Local identity only: e.g. a broker-owned HWND ID.
    std::uint32_t width{}, height{};
};

// Returned by value. Callers must never modify or expose a lease. Its exact
// tuple is checked on every use; session ID and native source ID reuse cannot
// resurrect old work. There is intentionally no "latest valid lease" accessor.
struct Lease {
    std::uint64_t session{};
    Track track{};
    SourceKind kind{};
    std::uint64_t opaqueId{}, generation{};
    std::uint32_t width{}, height{};
};

// Separate input epoch invalidates delayed input after a revoke/regrant even
// when the capture lease does not change. Local-only, never serialized.
struct InputLease {
    Lease capture;
    std::uint64_t inputEpoch{};
};

struct FrameMeta {
    std::uint32_t width{}, height{};
    PixelFormat format{};
    std::uint64_t timestampNs{}, sequence{};
};

class SourcePolicy final {
public:
    static constexpr std::uint32_t MaxDimension = 8192;
    static constexpr std::uint64_t MaxPixels = 33554432; // covers 7680x4320
    static constexpr std::size_t MaxTracks = 2;

    SourcePolicy() = default;
    SourcePolicy(const SourcePolicy&) = delete;
    SourcePolicy& operator=(const SourcePolicy&) = delete;

    // Selection grants nothing. Even selecting the identical ID/geometry is
    // a new local decision, invalidating the old capture+input and mailbox.
    bool select(Origin origin, Track track, const Source& source) {
        if (origin != Origin::Local || !compatible(track, source.kind) ||
            !source.opaqueId || !dimensions(source.width, source.height)) return false;
        std::lock_guard<std::mutex> lock(mu_);
        auto* slot = find(track);
        if (!slot) return false;
        invalidate(*slot);
        slot->selected.reset();
        if (!advance(*slot)) return false;
        slot->selected = source;
        return true;
    }

    // One explicit local grant per exact selected track/source/session.
    // Granting again, even to the same numeric session, always creates a new
    // generation. Never transfer capture or control to another viewer.
    std::optional<Lease> grant(Origin origin, Track track, std::uint64_t session) {
        if (origin != Origin::Local || !session) return std::nullopt;
        std::lock_guard<std::mutex> lock(mu_);
        auto* slot = find(track);
        if (!slot || !slot->selected) return std::nullopt;
        invalidate(*slot);
        if (!advance(*slot)) return std::nullopt;
        const Source& s = *slot->selected;
        slot->active = Lease{session, track, s.kind, s.opaqueId, slot->generation, s.width, s.height};
        return slot->active;
    }

    // Local revoke retains only selection. Capture is off until another
    // explicit local grant; neither a stale frame nor input can survive.
    bool revoke(Origin origin, Track track) {
        if (origin != Origin::Local) return false;
        std::lock_guard<std::mutex> lock(mu_);
        auto* slot = find(track);
        if (!slot) return false;
        invalidate(*slot);
        advance(*slot);
        return true;
    }

    // Trusted backend callback for the exact capture lease that failed.
    // Late callbacks from a previous HWND/generation cannot stop a new one.
    // No implicit desktop/monitor/camera substitution after loss.
    bool sourceLost(Track track, const Lease& expected) {
        std::lock_guard<std::mutex> lock(mu_);
        auto* slot = find(track);
        if (!slot || track != expected.track || !matches(*slot, expected)) return false;
        invalidate(*slot);
        slot->selected.reset();
        advance(*slot);
        return true;
    }

    // Geometry belongs to the lease. A true resize revokes active capture,
    // input, and mailbox, retaining only this exact local source identity and
    // its new geometry. The local owner must explicitly grant again.
    bool resize(Track track, const Lease& expected, std::uint32_t width, std::uint32_t height) {
        if (!dimensions(width, height)) return false;
        std::lock_guard<std::mutex> lock(mu_);
        auto* slot = find(track);
        if (!slot || track != expected.track || !matches(*slot, expected) || !slot->selected) return false;
        if (width == expected.width && height == expected.height) return true;
        invalidate(*slot);
        if (!advance(*slot)) { slot->selected.reset(); return false; }
        slot->selected->width = width;
        slot->selected->height = height;
        return true;
    }

    // Trusted authenticated association lifecycle. The caller retains every
    // exact lease granted to that association and disconnects each separately.
    // A delayed disconnect of a reused numeric session ID cannot revoke a
    // newer generation, nor can a screen disconnect revoke another camera.
    bool disconnect(const Lease& expected) {
        std::lock_guard<std::mutex> lock(mu_);
        auto* slot = find(expected.track);
        if (!slot || !matches(*slot, expected)) return false;
        invalidate(*slot);
        advance(*slot);
        return true;
    }

    bool valid(const Lease& lease) const {
        std::lock_guard<std::mutex> lock(mu_);
        const auto* slot = find(lease.track);
        return slot && matches(*slot, lease);
    }

    // Local backend producer only. Exactly matching immutable geometry and
    // bounded validated metadata; no device/track identity in the mailbox.
    // At most one newest frame per track. Old, duplicate, malformed and stale
    // generation frames do not replace the currently queued metadata.
    bool submitFrame(const Lease& lease, const FrameMeta& frame) {
        if (!validFrame(frame)) return false;
        std::lock_guard<std::mutex> lock(mu_);
        auto* slot = find(lease.track);
        if (!slot || !matches(*slot, lease) ||
            frame.width != lease.width || frame.height != lease.height) return false;
        if (slot->hasLast && (frame.sequence <= slot->lastSequence ||
                             frame.timestampNs < slot->lastTimestamp)) return false;
        slot->hasLast = true;
        slot->lastSequence = frame.sequence;
        slot->lastTimestamp = frame.timestampNs;
        slot->latest = frame;
        return true;
    }

    // Metadata-only latest mailbox. Consumer must retain the exact lease
    // alongside the returned snapshot and revalidate at any later side-effect
    // boundary; taking a snapshot isn't permission to publish after revoke.
    std::optional<FrameMeta> takeLatest(const Lease& lease) {
        std::lock_guard<std::mutex> lock(mu_);
        auto* slot = find(lease.track);
        if (!slot || !matches(*slot, lease)) return std::nullopt;
        auto frame = slot->latest;
        slot->latest.reset();
        return frame;
    }

    // Distinct local monitor-control grant after capture grant. Window and
    // camera never receive input authority: they are visual-only sources.
    std::optional<InputLease> grantInput(Origin origin, const Lease& lease) {
        if (origin != Origin::Local || lease.track != Track::Screen ||
            lease.kind != SourceKind::Monitor) return std::nullopt;
        std::lock_guard<std::mutex> lock(mu_);
        auto* slot = find(lease.track);
        if (!slot || !matches(*slot, lease)) return std::nullopt;
        // An explicit grant is a fresh authority, even for the same screen.
        slot->input.reset();
        if (slot->inputEpoch == std::numeric_limits<std::uint64_t>::max()) return std::nullopt;
        ++slot->inputEpoch;
        slot->input = InputLease{lease, slot->inputEpoch};
        return slot->input;
    }

    bool revokeInput(Origin origin, const InputLease& input) {
        if (origin != Origin::Local) return false;
        std::lock_guard<std::mutex> lock(mu_);
        auto* slot = find(input.capture.track);
        if (!slot || !matchesInput(*slot, input)) return false;
        slot->input.reset();
        return true;
    }

    // A synchronized snapshot for a future local input dispatcher. No OS
    // input operation is performed here. Revalidate under a shared authority
    // at dispatch time, not merely when an untrusted request is received.
    bool inputAllowed(const InputLease& input) const {
        if (input.capture.track != Track::Screen || input.capture.kind != SourceKind::Monitor) return false;
        std::lock_guard<std::mutex> lock(mu_);
        const auto* slot = find(input.capture.track);
        return slot && matchesInput(*slot, input);
    }

private:
    struct Slot {
        std::optional<Source> selected;
        std::optional<Lease> active;
        std::optional<FrameMeta> latest;
        std::optional<InputLease> input;
        std::uint64_t generation{}, inputEpoch{}, lastSequence{}, lastTimestamp{};
        bool hasLast{};
    };
    mutable std::mutex mu_;
    std::array<Slot, MaxTracks> slots_{};

    static bool dimensions(std::uint32_t w, std::uint32_t h) {
        return w > 0 && h > 0 && w <= MaxDimension && h <= MaxDimension &&
               static_cast<std::uint64_t>(w) * h <= MaxPixels;
    }
    static bool compatible(Track track, SourceKind kind) {
        return (track == Track::Screen && (kind == SourceKind::Monitor || kind == SourceKind::Window)) ||
               (track == Track::Camera && kind == SourceKind::Camera);
    }
    static bool validFrame(const FrameMeta& f) {
        if (!dimensions(f.width, f.height)) return false;
        switch (f.format) {
            case PixelFormat::BGRA8:
            case PixelFormat::RGBA8: return true;
            case PixelFormat::NV12: return (f.width % 2 == 0) && (f.height % 2 == 0);
            default: return false;
        }
    }
    static void invalidate(Slot& slot) {
        slot.active.reset();
        slot.latest.reset();
        slot.hasLast = false;
        slot.lastSequence = slot.lastTimestamp = 0;
        slot.input.reset();
    }
    // Never wrap a generation. At exhaustion this slot is permanently
    // fail-closed; revoke/disconnect still invalidate any active lease.
    static bool advance(Slot& slot) {
        if (slot.generation == std::numeric_limits<std::uint64_t>::max()) return false;
        ++slot.generation;
        return true;
    }
    static bool matches(const Slot& slot, const Lease& candidate) {
        if (!slot.active) return false;
        const Lease& actual = *slot.active;
        return candidate.session == actual.session && candidate.track == actual.track &&
               candidate.kind == actual.kind && candidate.opaqueId == actual.opaqueId &&
               candidate.generation == actual.generation && candidate.width == actual.width &&
               candidate.height == actual.height;
    }
    static bool matchesInput(const Slot& slot, const InputLease& candidate) {
        return slot.input && matches(slot, candidate.capture) &&
               slot.input->inputEpoch == candidate.inputEpoch;
    }
    Slot* find(Track track) {
        switch (track) {
            case Track::Screen: return &slots_[0];
            case Track::Camera: return &slots_[1];
            default: return nullptr;
        }
    }
    const Slot* find(Track track) const {
        switch (track) {
            case Track::Screen: return &slots_[0];
            case Track::Camera: return &slots_[1];
            default: return nullptr;
        }
    }
};

} // namespace studio::capture
