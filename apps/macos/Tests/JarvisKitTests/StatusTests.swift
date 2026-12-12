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

final class ConnectionProblemTests: XCTestCase {
    func testEachWayTheLinkCanFailHasPlainWords() {
        XCTAssertTrue(connectionProblem(ClientError.noToken).contains("still starting"))
        XCTAssertTrue(connectionProblem(ClientError.notReachable).contains("socket"))
        XCTAssertTrue(connectionProblem(ClientError.pathTooLong).contains("too long"))
        XCTAssertTrue(connectionProblem(ClientError.connectionLost).contains("closed"))
        XCTAssertTrue(connectionProblem(ClientError.refused(status: "UNAUTHENTICATED", message: "bad token")).contains("UNAUTHENTICATED: bad token"))
        let decode = DecodingError.dataCorrupted(.init(codingPath: [], debugDescription: "x"))
        XCTAssertTrue(connectionProblem(decode).contains("different versions"))
    }

    func testAMessageFromTheCoreIsBoundedAndHasNoControlCharacters() {
        let long = "a\u{1b}[31m" + String(repeating: "b", count: 500)
        let words = connectionProblem(ClientError.refused(status: "X", message: long))
        XCTAssertFalse(words.unicodeScalars.contains { $0.value < 32 })
        XCTAssertLessThan(words.count, 260)
    }
}
