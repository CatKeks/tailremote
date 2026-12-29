#pragma once
#include <atomic>
#include <cstdint>
#include <cstdlib>
#include <optional>
#include <string_view>

namespace tv {
struct StudioPCMProfile {
    uint32_t rate = 0;
    uint8_t bits = 0;
    uint64_t authorization = 0; // local gate epoch; never serialized
    uint8_t version = 2;
    uint16_t frames = 120;
};

// Process-local host-owner consent, default OFF. The old explicit developer
// opt-in still works, but the authenticated native panel can change the gate.
// Revocation increments the local epoch: re-enabling never resurrects an
// already-authorized session or a concurrently negotiated old offer.
inline std::atomic<uint64_t>& studioPCMHostGate() {
    static std::atomic<uint64_t> gate{[] {
        const char* value = std::getenv("TAILREMOTE_STUDIO_PCM_OUT");
        return uint64_t(2) | uint64_t(value && std::string_view(value) == "1");
    }()};
    return gate;
}
inline uint64_t studioPCMHostAuthorization() {
    return studioPCMHostGate().load(std::memory_order_acquire);
}
inline bool studioPCMHostEnabled() { return (studioPCMHostAuthorization() & 1u) != 0; }
inline bool studioPCMHostAuthorized(uint64_t authorization) {
    return (authorization & 1u) && studioPCMHostAuthorization() == authorization;
}
inline uint64_t setStudioPCMHostEnabled(bool enabled) {
    auto& gate = studioPCMHostGate();
    auto old = gate.load(std::memory_order_acquire);
    while (bool(old & 1u) != enabled) {
        const auto next = ((old & ~uint64_t(1)) + 2u) | uint64_t(enabled);
        if (gate.compare_exchange_weak(old,next,std::memory_order_acq_rel)) return next;
    }
    return old;
}

inline std::optional<StudioPCMProfile> selectStudioPCM(bool hostEnabled, bool audio,
                                                       int64_t version, int64_t rate, int64_t bits, int64_t frames=0) {
    if (!hostEnabled || !audio ||
        (rate != 44100 && rate != 48000) || (bits != 16 && bits != 24)) return std::nullopt;
    if (version == 2) {
        if (frames != 0 && frames != 120) return std::nullopt;
        frames = 120;
    } else if (version == 3) {
        if (frames != (bits == 16 ? 240 : 160)) return std::nullopt;
    } else return std::nullopt;
    return StudioPCMProfile{static_cast<uint32_t>(rate),static_cast<uint8_t>(bits),0u,
                            static_cast<uint8_t>(version),static_cast<uint16_t>(frames)};
}
// Mic-only experiment uses one isolated reverse lane; program output stays Opus.
inline bool selectStudioMic(bool hostSelected, bool studioOutputRequested, int64_t version, int64_t rate, int64_t bits) {
    return hostSelected && !studioOutputRequested && version == 2 && rate == 48000 && bits == 16;
}
} // namespace tv
