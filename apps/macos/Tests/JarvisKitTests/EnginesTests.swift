import XCTest
@testable import JarvisKit

final class EnginesDecodeTests: XCTestCase {
    private func dec<T: Decodable>(_ t: T.Type, _ json: String) throws -> T { try JSONDecoder().decode(T.self, from: Data(json.utf8)) }

    func testEverythingDecodesFromAnEmptyObject() throws {
        XCTAssertFalse(try dec(KnowledgeStatus.self, "{}").enabled)
        XCTAssertEqual(try dec(ToolsStatus.self, "{}").tools, [])
        XCTAssertEqual(try dec(WorkflowsView.self, "{}").runs, [])
        XCTAssertEqual(try dec(AgentsView.self, "{}").live, [])
        XCTAssertFalse(try dec(LearningView.self, "{}").collecting)
        XCTAssertEqual(try dec(DevicesView.self, "{}").devices, [])
    }

    func testKnowledgeAndSearchShapes() throws {
        let k = try dec(KnowledgeStatus.self, #"{"enabled":true,"folders":["/a"],"chunks":12}"#)
        XCTAssertEqual(k.chunks, 12); XCTAssertEqual(k.folders, ["/a"])
        let p = try dec(KnowledgePassage.self, #"{"chunk_id":"c1","path":"/a/x.md","text":"hello","score":0.5,"untrusted":true}"#)
        XCTAssertEqual(p.id, "c1"); XCTAssertEqual(p.text, "hello")
        let r = try dec(SyncReport.self, #"{"added":1,"changed":2,"removed":3,"unchanged":4,"skipped":5}"#)
        XCTAssertEqual(r.words, "1 added, 2 changed, 3 removed, 4 unchanged, 5 skipped.")
    }

    func testToolsAndAuditShapes() throws {
        let t = try dec(ToolsStatus.self, #"{"enabled":true,"folders":["/w"],"tools":[{"id":"fs.read","version":"1","risk":"low","effects":"none","status":"enabled"}]}"#)
        XCTAssertEqual(t.tools.first?.id, "fs.read")
        let a = try dec(ToolAuditRow.self, #"{"at":5,"actor":"owner","tool":"fs.read","target":"/w/a","outcome":"ok","code":""}"#)
        XCTAssertEqual(a.tool, "fs.read")
    }

    func testWorkflowAgentLearningAndDeviceShapes() throws {
        let w = try dec(WorkflowsView.self, #"{"enabled":true,"runs":[{"id":"r1","state":"RUNNING","steps":[{"name":"a","tool":"t","state":"DONE","attempts":1,"result":null}]}]}"#)
        XCTAssertEqual(w.runs.first?.steps.first?.attempts, 1)
        let a = try dec(AgentsView.self, #"{"creation":"approval","reason":"","profiles":[{"name":"reader","tools":[],"scopes":["fs.read"]}],"live":[{"id":"a1","profile":"reader","expires_at":9}]}"#)
        XCTAssertEqual(a.profiles.first?.scopes, ["fs.read"]); XCTAssertEqual(a.live.first?.expiresAt, 9)
        let l = try dec(LearningView.self, #"{"scopes":[{"scope":"outcomes","label":"Outcomes","granted":true}],"collecting":true,"reason":"","outcomes":{"count":3,"since":null}}"#)
        XCTAssertTrue(l.scopes[0].granted); XCTAssertEqual(l.outcomes, 3)
        let d = try dec(DevicesView.self, #"{"pairing":"on","reason":"","devices":[{"id":"d1","name":"Phone","state":"approved","capabilities":["read"],"expires_at":1}]}"#)
        XCTAssertEqual(d.devices.first?.state, "approved")
    }
}

final class LiveEnginesTests: XCTestCase {
    private func engines() throws -> CoreEngines {
        guard let d = ProcessInfo.processInfo.environment["JARVIS_IPC_DIR"] else { throw XCTSkip("no running core") }
        return CoreEngines(dir: URL(fileURLWithPath: d))
    }

    func testEveryEnginePageReadsFromTheRealCore() throws {
        let e = try engines()
        XCTAssertNoThrow(try e.knowledge())
        XCTAssertNoThrow(try e.tools())
        XCTAssertNoThrow(try e.workflows())
        XCTAssertNoThrow(try e.agents())
        XCTAssertNoThrow(try e.learning())
        XCTAssertNoThrow(try e.devices())
    }

    func testNothingIsCollectedForLearningWithoutAConsent() throws {
        let e = try engines()
        let l = try e.learning()
        XCTAssertFalse(l.collecting, "learning is off until the owner allows it")
        XCTAssertTrue(l.scopes.allSatisfy { !$0.granted })
    }

    func testDeletingWhatLearningCollectedIsHarmlessWhenNothingWasCollected() throws {
        let e = try engines()
        XCTAssertEqual(try e.deleteLearning().outcomes, 0)
    }

    func testAnUnknownDeviceOrAgentIsRefusedOrIgnoredNeverCrashes() throws {
        let e = try engines()
        _ = try? e.revokeDevice("no-such-device")
        _ = try? e.retireAgent("no-such-agent")
        XCTAssertNoThrow(try e.devices())
    }
}
