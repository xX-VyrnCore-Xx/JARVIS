import XCTest
@testable import JarvisKit

final class WorkspaceDecodeTests: XCTestCase {
    func testAProjectViewDecodesTheCoresJSON() throws {
        let json = #"{"id":"p1","name":"Trip","conversations":[{"id":"c1","title":"Plan","messages":[{"id":"m1","role":"user","format":"text","body":"hi","at":5},{"id":"m2","role":"assistant","format":"markdown","body":"**hello**","at":6}]}],"artifacts":[],"tasks":[{"task_id":"t1","title":"Book","state":"RUNNING","percent":40,"progress":[]}]}"#
        let p = try JSONDecoder().decode(ProjectView.self, from: Data(json.utf8))
        XCTAssertEqual(p.name, "Trip")
        XCTAssertEqual(p.conversations.first?.messages.count, 2)
        XCTAssertTrue(p.conversations[0].messages[0].fromOwner)
        XCTAssertFalse(p.conversations[0].messages[1].fromOwner)
        XCTAssertEqual(p.tasks.first?.percent, 40)
    }

    func testASummaryAndASayResultToleratMissingFields() throws {
        let s = try JSONDecoder().decode([ProjectSummary].self, from: Data(#"[{"id":"p","name":"N","updated_at":1}]"#.utf8))
        XCTAssertEqual(s.first?.tasks, 0)
        let r = try JSONDecoder().decode(SayResult.self, from: Data(#"{"conversation":"c","reply":"ok"}"#.utf8))
        XCTAssertEqual(r.reply, "ok")
        XCTAssertFalse(r.spoken)
    }
}

final class LiveWorkspaceTests: XCTestCase {
    private func ws() throws -> CoreWorkspace {
        guard let d = ProcessInfo.processInfo.environment["JARVIS_IPC_DIR"] else { throw XCTSkip("no running core") }
        return CoreWorkspace(dir: URL(fileURLWithPath: d))
    }

    func testAProjectCanBeCreatedListedAndOpened() throws {
        let w = try ws()
        let id = try w.createProject(name: "macOS test project")
        XCTAssertTrue(try w.projects().contains { $0.id == id })
        let v = try w.project(id)
        XCTAssertEqual(v.name, "macOS test project")
        XCTAssertTrue(v.conversations.isEmpty)
        XCTAssertThrowsError(try w.project("not-a-project"))
    }

    func testTheOwnersWordsAreKeptEvenWhenNoAnswerIsAvailable() throws {
        let w = try ws()
        let id = try w.createProject(name: "macOS chat test")
        // Without a cloud key the answer may fail; the owner's turn must still be stored first.
        _ = try? w.say(project: id, conversation: nil, text: "hello from the Mac client")
        let v = try w.project(id)
        let all = v.conversations.flatMap(\.messages)
        XCTAssertTrue(all.contains { $0.fromOwner && $0.body == "hello from the Mac client" })
        XCTAssertThrowsError(try w.say(project: id, conversation: nil, text: "   "))
    }
}
