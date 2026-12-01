import XCTest
@testable import JarvisNative

final class SmokeTests: XCTestCase {
    func testTechStack001SwiftToolchain() {
        XCTAssertEqual(ping(), "pong")
    }
}
