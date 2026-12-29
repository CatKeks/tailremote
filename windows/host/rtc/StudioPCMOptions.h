#pragma once
#include <cstdint>
#include <cstdlib>
#include <optional>
#include <string_view>

namespace tv {
struct StudioPCMProfile {
    uint32_t rate = 0;
    uint8_t bits = 0;
};

// Host-local, explicit experimental send permission; never enabled by an offer.
// The user must start the host process with this opt-in environment setting.
inline bool studioPCMHostEnabled() {
    const char* value = std::getenv("TAILREMOTE_STUDIO_PCM_OUT");
    return value && std::string_view(value) == "1";
}

inline std::optional<StudioPCMProfile> selectStudioPCM(bool hostEnabled, bool audio,
                                                       int64_t version, int64_t rate, int64_t bits) {
    if (!hostEnabled || !audio || version != 2 ||
        (rate != 44100 && rate != 48000) || (bits != 16 && bits != 24)) return std::nullopt;
    return StudioPCMProfile{static_cast<uint32_t>(rate), static_cast<uint8_t>(bits)};
}
// Mic-only experiment uses one isolated reverse lane; program output stays Opus.
inline bool selectStudioMic(bool hostSelected, bool studioOutputRequested, int64_t version, int64_t rate, int64_t bits) {
    return hostSelected && !studioOutputRequested && version == 2 && rate == 48000 && bits == 16;
}
} // namespace tv
