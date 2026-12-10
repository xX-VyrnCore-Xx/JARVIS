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

final class CloudDecodeTests: XCTestCase {
    func testTheCloudStatusReadsLikeTheWindowsPage() throws {
        let json = #"{"configured":true,"ready":false,"model":"m1","models":[{"id":"a","tier":"fast","model":"x/y"}],"blockers":["no key"],"credits":[{"window":"day","requests":1,"max_requests":10,"tokens":5,"max_tokens":100}],"link":{"ok":2,"failed":1,"last_ok_at":5,"last_latency_ms":1200,"last_error":{"at":6,"reason":"timeout"}}}"#
        let a = try JSONDecoder().decode(AiStatus.self, from: Data(json.utf8))
        XCTAssertEqual(a.headline, "Not ready yet. Model: m1.")
        XCTAssertEqual(a.blockers, ["no key"])
        XCTAssertEqual(a.credits.first?.maxRequests, 10)
        XCTAssertEqual(a.link?.lastError?.reason, "timeout")
        XCTAssertEqual(try JSONDecoder().decode(AiStatus.self, from: Data("{}".utf8)).headline, "Off.")
    }

    func testATestResultSaysWhichModelsFailed() throws {
        let r = try JSONDecoder().decode(AiTestResult.self, from: Data(#"{"ok":true,"model":"a","latency_ms":1500,"failed":[{"model":"b","reason":"410"}]}"#.utf8))
        XCTAssertEqual(r.words, "It works: a answered in 1.5 s. b did not answer: 410.")
    }

    func testKeySlotsNeverCarryAKey() throws {
        let v = try JSONDecoder().decode(CredentialsView.self, from: Data(#"{"keychain":true,"slots":[{"id":"nvidia","label":"NVIDIA","group":"ai","saved":true,"used_by":"cloud answers","note":""}]}"#.utf8))
        XCTAssertEqual(v.slots.first?.saved, true)
        XCTAssertEqual(v.slots.first?.usedBy, "cloud answers")
    }
}
