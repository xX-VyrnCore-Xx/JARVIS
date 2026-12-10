import XCTest
@testable import JarvisKit

final class OverviewTests: XCTestCase {
    private func ai(_ json: String) throws -> AiStatus { try JSONDecoder().decode(AiStatus.self, from: Data(json.utf8)) }
    private func policy(_ json: String) throws -> PolicyView { try JSONDecoder().decode(PolicyView.self, from: Data(json.utf8)) }

    func testAQuietCoreSaysNothingNeedsYouExceptTheMissingLimit() throws {
        var v = CoreView(); v.coreState = "READY"
        let o = Overview(view: v, policy: PolicyView(), ai: nil, memories: 1)
        XCTAssertEqual(o.attention.map(\.id), ["autonomy"])
        XCTAssertEqual(o.attention.first?.page, "autonomy")
        XCTAssertEqual(o.cards.first { $0.title == "Core" }?.value, "Ready")
        XCTAssertEqual(o.cards.first { $0.title == "Memory" }?.value, "1 item")
        XCTAssertEqual(o.cards.first { $0.title == "Cloud AI" }?.value, "Unknown")
    }

    func testALimitClearsTheAttentionAndSafeModeIsABadCore() throws {
        var v = CoreView(); v.coreState = "READY"
        let p = try policy(#"{"ceilings":[{"layer":"global","subject":"*","level":"L2"}],"safe_mode":true}"#)
        let o = Overview(view: v, policy: p, ai: nil, memories: 0)
        XCTAssertTrue(o.attention.isEmpty)
        let core = o.cards.first { $0.title == "Core" }
        XCTAssertEqual(core?.value, "Safe mode")
        XCTAssertEqual(core?.tone, .bad)
        XCTAssertEqual(o.cards.first { $0.title == "Autonomy" }?.value, "L2")
    }

    func testWorkIsCountedByState() throws {
        var v = CoreView()
        v.tasks = [TaskRow(id: "a", state: "RUNNING", origin: nil), TaskRow(id: "b", state: "QUEUED", origin: nil),
                   TaskRow(id: "c", state: "CANCEL_REQUESTED", origin: nil), TaskRow(id: "d", state: "DONE", origin: nil)]
        let o = Overview(view: v, policy: PolicyView(), ai: nil, memories: 0)
        XCTAssertEqual(o.workload, Workload(running: 1, queued: 1, stopping: 1))
        XCTAssertEqual(o.workload.total, 3)
        XCTAssertEqual(o.cards.first { $0.title == "Work" }?.value, "1 running, 2 waiting")
    }

    func testACloudThatIsConfiguredButNotReadyNeedsAttention() throws {
        let a = try ai(#"{"configured":true,"ready":false,"blockers":["no key"],"credits":[]}"#)
        let o = Overview(view: CoreView(), policy: PolicyView(), ai: a, memories: 0)
        XCTAssertTrue(o.attention.contains { $0.id == "cloud" && $0.page == "cloud" })
        let c = o.cards.first { $0.title == "Cloud AI" }
        XCTAssertEqual(c?.value, "Not ready")
        XCTAssertEqual(c?.detail, "1 thing missing, see Cloud AI")
    }

    func testCreditUseIsTheTightestWindow() throws {
        XCTAssertNil(Overview.creditUse(nil))
        XCTAssertNil(Overview.creditUse(try ai("{}")))
        let a = try ai(#"{"credits":[{"window":"day","requests":1,"max_requests":10,"tokens":50,"max_tokens":100},{"window":"month","requests":2,"max_requests":0,"tokens":0,"max_tokens":100}]}"#)
        XCTAssertEqual(Overview.creditUse(a), 100, "a window with no allowance counts as used up")
        let b = try ai(#"{"credits":[{"window":"day","requests":1,"max_requests":10,"tokens":50,"max_tokens":100}]}"#)
        XCTAssertEqual(Overview.creditUse(b), 50)
    }

    func testTheHostCardReadsTheLoadAndIsUnknownWithoutAReading() throws {
        let none = Overview(view: CoreView(), policy: PolicyView(), ai: nil, memories: 0)
        XCTAssertEqual(none.cards.first { $0.title == "Host" }?.value, "Unknown")
        let busy = Overview(view: CoreView(), policy: PolicyView(), ai: nil, memories: 0, host: HostView(pressure: "Warn", thermal: "Fair"))
        let c = busy.cards.first { $0.title == "Host" }
        XCTAssertEqual(c?.value, "Busy load"); XCTAssertEqual(c?.detail, "Heat: fair"); XCTAssertEqual(c?.tone, .warn)
    }
}
