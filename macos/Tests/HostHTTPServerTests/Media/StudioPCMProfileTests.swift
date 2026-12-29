import XCTest
@testable import TailRemote

final class StudioPCMProfileTests: XCTestCase {
    func testExplicitMacOutputProfileGate() {
        let requested: [String: Any] = ["version": 2, "rate": 48_000, "bits": 24]
        XCTAssertNil(MacStudioPCMProfile.select(hostEnabled: false, audio: true, offer: requested))
        XCTAssertNil(MacStudioPCMProfile.select(hostEnabled: true, audio: false, offer: requested))
        XCTAssertNil(MacStudioPCMProfile.select(hostEnabled: true, audio: true,
                                               offer: ["version":2, "rate":44_100, "bits":24]))
        XCTAssertNil(MacStudioPCMProfile.select(hostEnabled: true, audio: true,
                                               offer: ["version":true, "rate":48_000, "bits":24]))
        XCTAssertEqual(MacStudioPCMProfile.select(hostEnabled: true, audio: true, offer: requested),
                       MacStudioPCMProfile(rate: 48_000, bits: 24))
        XCTAssertEqual(MacStudioPCMProfile.select(hostEnabled: true, audio: true,
                                                 offer: ["version":2,"rate":48_000,"bits":16]),
                       MacStudioPCMProfile(rate: 48_000,bits:16))
    }
}
