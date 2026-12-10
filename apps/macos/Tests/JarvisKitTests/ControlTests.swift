import XCTest
@testable import JarvisKit

final class ControlTests: XCTestCase {
    func testThePolicyDecodesTheCoresJSON() throws {
        let json = #"{"ceilings":[{"layer":"global","subject":"*","level":"L3"},{"layer":"tool","subject":"fs.read","level":"L1"}],"safe_mode":true}"#
        let p = try JSONDecoder().decode(PolicyView.self, from: Data(json.utf8))
        XCTAssertEqual(p.overall, "L3")
        XCTAssertTrue(p.safeMode)
        XCTAssertEqual(p.ceilings.count, 2)
    }

    func testAnEmptyPolicyIsL0AndNotSafeMode() throws {
        let p = try JSONDecoder().decode(PolicyView.self, from: Data("{}".utf8))
        XCTAssertEqual(p.overall, "L0")
        XCTAssertFalse(p.safeMode)
    }

    func testAMemoryItemDecodesWithMissingOptionalFields() throws {
        let m = try JSONDecoder().decode(MemoryItem.self, from: Data(#"{"id":"m1","text":"likes tea"}"#.utf8))
        XCTAssertEqual(m.text, "likes tea")
        XCTAssertEqual(m.sources, [])
    }

    func testTheLevelWordsMatchWindows() {
        XCTAssertEqual(Autonomy.levels.count, 6)
        XCTAssertEqual(Autonomy.label("L2"), "L2: ask before every action")
    }
}
