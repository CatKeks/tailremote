import Foundation

// Host-local output-only experiment. ScreenCaptureKit's existing path is
// configured for 48 kHz: do not silently label it 44.1 or invent a resampler.
struct MacStudioPCMProfile: Equatable, Sendable {
    let rate: UInt32
    let bits: UInt8

    static var hostEnabled: Bool {
        ProcessInfo.processInfo.environment["TAILREMOTE_STUDIO_PCM_OUT"] == "1"
    }

    static func select(hostEnabled: Bool, audio: Bool, offer: [String: Any]?) -> Self? {
        guard hostEnabled, audio, let offer,
              JSONObject.int(offer, "version") == 2,
              JSONObject.int(offer, "rate") == 48_000,
              let bits = JSONObject.int(offer, "bits"), bits == 16 || bits == 24 else { return nil }
        return Self(rate: 48_000, bits: UInt8(bits))
    }
}
