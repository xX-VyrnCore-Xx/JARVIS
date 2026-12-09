import XCTest
@testable import JarvisKit

/// The same cases as the second block of apps/desktop/src/__tests__/parity.test.ts.
final class PanelsTests: XCTestCase {
    private struct Cases: Decodable {
        struct N: Decodable { var name: String; var snapshot: Snapshot; var expect: [[String]] }
        var notices: [N]
        var activity: [N]
    }

    private func cases() throws -> Cases {
        let url = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("protocols/view.v1.cases.json")
        return try JSONDecoder().decode(Cases.self, from: Data(contentsOf: url))
    }

    func testEverySharedNoticeCaseGivesTheSameList() throws {
        let all = try cases().notices
        XCTAssertFalse(all.isEmpty)
        for c in all {
            let got = CoreView(snapshot: c.snapshot).notices.map { [$0.title, $0.text] }
            XCTAssertEqual(got, c.expect, c.name)
        }
    }

    func testEverySharedActivityCaseGivesTheSameRows() throws {
        let all = try cases().activity
        XCTAssertFalse(all.isEmpty)
        for c in all {
            let got = CoreView(snapshot: c.snapshot).activity.map { [$0.id, $0.words, $0.tone.rawValue] }
            XCTAssertEqual(got, c.expect, c.name)
        }
    }
}
