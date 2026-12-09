import XCTest
@testable import JarvisKit

final class StatusTests: XCTestCase {
    func testTheWordsMatchTheWindowsInterface() {
        XCTAssertEqual(statusLine(mood: .idle, link: .live), "Ready")
        XCTAssertEqual(statusLine(mood: .working, link: .live), "Working")
        XCTAssertEqual(statusLine(mood: .attention, link: .live), "Waiting for your decision")
        XCTAssertEqual(statusLine(mood: .error, link: .live), "Needs attention")
    }

    func testALostLinkHidesTheMood() {
        XCTAssertEqual(statusLine(mood: .idle, link: .connecting), "Connecting to the core")
        XCTAssertEqual(statusLine(mood: .working, link: .reconnecting), "Reconnecting to the core")
    }

    func testProblemWording() {
        XCTAssertNil(problemLine(0))
        XCTAssertEqual(problemLine(1), "1 problem needs attention")
        XCTAssertEqual(problemLine(3), "3 problems need attention")
    }

    func testOnlyUnfinishedTasksAreActive() {
        let t = ["RUNNING", "QUEUED", "CANCEL_REQUESTED", "DONE", "CANCELLED"].enumerated()
            .map { TaskRow(id: "t\($0.offset)", state: $0.element) }
        XCTAssertEqual(activeCount(t), 3)
    }
}
