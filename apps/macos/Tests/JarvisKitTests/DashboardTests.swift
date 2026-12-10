import XCTest
@testable import JarvisKit

final class DashboardTests: XCTestCase {
    private func host(_ json: String) throws -> HostView { try JSONDecoder().decode(HostView.self, from: Data(json.utf8)) }

    func testTheHostDecodesAndAMissingReadingStaysMissing() throws {
        let h = try host(#"{"level":"NORMAL","pressure":"Normal","thermal":"Nominal","swap_used_mib":0,"cpu_percent":12,"ram_used_percent":null,"ssd_used_percent":40,"gpu_percent":null}"#)
        XCTAssertEqual(h.cpu, 12); XCTAssertNil(h.ram); XCTAssertEqual(h.ssd, 40)
        XCTAssertTrue(h.measured)
        XCTAssertEqual(h.readings.map(\.label), ["CPU", "RAM", "Storage", "GPU"])
        XCTAssertNil(h.readings[1].percent, "unavailable is not zero")
        XCTAssertFalse(try host("{}").measured)
    }

    func testHealthIsDerivedTheWindowsWay() throws {
        XCTAssertEqual(HostView().health, 100)
        XCTAssertEqual(HostView(level: "REDUCED", pressure: "Warn", thermal: "Serious").health, 25)
        XCTAssertEqual(HostView(level: "PAUSED", pressure: "Critical", thermal: "Critical").health, 0)
        XCTAssertEqual(HostView(pressure: "Warn").pressureWords, "busy")
    }

    func testGoalsAreCappedAndBlankOnesRefused() {
        var g = Goals()
        XCTAssertFalse(g.add("   "))
        XCTAssertTrue(g.add(String(repeating: "x", count: 200), id: "a"))
        XCTAssertEqual(g.items[0].text.count, 80)
        for i in 1..<12 { XCTAssertTrue(g.add("goal \(i)", id: "g\(i)")) }
        XCTAssertFalse(g.add("one too many"), "at most 12")
        g.toggle("a"); XCTAssertEqual(g.doneCount, 1)
        g.remove("a"); XCTAssertEqual(g.items.count, 11)
    }

    func testGoalsSurviveARestartAndADamagedFileIsEmpty() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("jarvis-goals-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        let s = GoalStore(supportDir: dir)
        XCTAssertEqual(s.load().items, [])
        var g = Goals(); g.add("write the report", id: "1"); g.toggle("1")
        try s.save(g)
        XCTAssertEqual(s.load(), g)
        try Data("not json".utf8).write(to: s.file)
        XCTAssertEqual(s.load().items, [])
    }
}

final class LiveHostTests: XCTestCase {
    func testTheRealCoreReportsTheHost() throws {
        guard let d = ProcessInfo.processInfo.environment["JARVIS_IPC_DIR"] else { throw XCTSkip("no running core") }
        let h = try CoreHost(dir: URL(fileURLWithPath: d)).host()
        XCTAssertFalse(h.pressure.isEmpty)
        XCTAssertTrue((0...100).contains(h.health))
    }
}
