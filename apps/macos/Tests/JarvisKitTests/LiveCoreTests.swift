import XCTest
@testable import JarvisKit

/// Against the real `jarvisd` (built from this repository). The `macos` workflow starts the core and sets
/// `JARVIS_IPC_DIR`; without it these tests are skipped, so a plain `swift test` still works anywhere.
final class LiveCoreTests: XCTestCase {
    private func client() throws -> CoreClient {
        guard let dir = ProcessInfo.processInfo.environment["JARVIS_IPC_DIR"] else {
            throw XCTSkip("JARVIS_IPC_DIR is not set: no running core")
        }
        return try CoreClient.connect(dir: URL(fileURLWithPath: dir), actor: "owner")
    }

    func testTheRealCoreAnswersPing() throws {
        let c = try client()
        XCTAssertTrue(try c.ping())
    }

    func testTheRealCoreSnapshotReadsAsAReadyIdleView() throws {
        let v = try client().snapshot()
        XCTAssertEqual(v.coreState, "READY")
        XCTAssertEqual(v.mood, .idle)
        XCTAssertTrue(v.tasks.isEmpty)
        XCTAssertTrue(v.approvals.isEmpty)
    }

    func testTheRealCoreRefusesAWrongToken() throws {
        guard let dir = ProcessInfo.processInfo.environment["JARVIS_IPC_DIR"] else { throw XCTSkip("no running core") }
        let copy = FileManager.default.temporaryDirectory.appendingPathComponent("jv-bad-\(UUID().uuidString.prefix(6))")
        try FileManager.default.createDirectory(at: copy, withIntermediateDirectories: true)
        try Data("not-the-token".utf8).write(to: copy.appendingPathComponent("token"))
        // The socket path must be the real one; link it into the copy.
        try FileManager.default.createSymbolicLink(at: copy.appendingPathComponent("core.sock"),
                                                   withDestinationURL: URL(fileURLWithPath: dir).appendingPathComponent("core.sock"))
        XCTAssertThrowsError(try CoreClient.connect(dir: copy, actor: "owner")) { error in
            guard case ClientError.refused = error else { return XCTFail("expected refused, got \(error)") }
        }
    }
}
