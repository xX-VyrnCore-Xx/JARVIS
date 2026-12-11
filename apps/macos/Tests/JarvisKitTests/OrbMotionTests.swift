import XCTest
@testable import JarvisKit

final class OrbMotionTests: XCTestCase {
    func testAnErrorIsStillAndReducedMotionStopsEverything() {
        let e = OrbMotion.of(.error, speaking: true)
        XCTAssertEqual(e.scale(at: 3.3, reduceMotion: false), 1.0)
        let w = OrbMotion.of(.working)
        XCTAssertEqual(w.scale(at: 1.1, reduceMotion: true), 1.0)
        XCTAssertEqual(w.ringDegrees(at: 4.0, reduceMotion: true), 0)
    }

    func testBreathingStaysWithinItsAmountAndWorkingIsFasterThanIdle() {
        let idle = OrbMotion.of(.idle), working = OrbMotion.of(.working)
        XCTAssertLessThan(working.breathSeconds, idle.breathSeconds)
        for i in 0..<200 {
            let s = working.scale(at: Double(i) * 0.05, reduceMotion: false)
            XCTAssertGreaterThanOrEqual(s, 1.0 - 1e-9)
            XCTAssertLessThanOrEqual(s, 1.0 + working.breathAmount + 1e-9)
        }
        XCTAssertEqual(idle.scale(at: 0, reduceMotion: false), 1.0, accuracy: 1e-9)
    }

    func testOnlyWorkingTurnsTheRing() {
        XCTAssertEqual(OrbMotion.of(.idle).ringDegrees(at: 5, reduceMotion: false), 0)
        let w = OrbMotion.of(.working)
        XCTAssertEqual(w.ringDegrees(at: w.ringSeconds / 2, reduceMotion: false), 180, accuracy: 1e-6)
    }
}
