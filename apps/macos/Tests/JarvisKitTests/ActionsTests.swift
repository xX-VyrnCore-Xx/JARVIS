import XCTest
@testable import JarvisKit

final class ActionsDecodeTests: XCTestCase {
    private func dec<T: Decodable>(_ t: T.Type, _ json: String) throws -> T { try JSONDecoder().decode(T.self, from: Data(json.utf8)) }

    func testRequestedAndFileShapes() throws {
        XCTAssertEqual(try dec(Requested.self, #"{"approval":"a1","summary":"Allow /x"}"#), try dec(Requested.self, #"{"approval":"a1","summary":"Allow /x"}"#))
        let l = try dec(FsListing.self, #"{"entries":["a","b"],"dirs":["b"]}"#)
        XCTAssertEqual(l.dirs, ["b"])
        XCTAssertEqual(try dec(FsListing.self, "{}").entries, [])
        XCTAssertTrue(try dec(FsFile.self, #"{"text":"hi","offset":0,"size":2,"eof":true}"#).eof)
        let m = try dec(FsMatch.self, #"{"path":"a.txt","line":3,"snippet":"hello"}"#)
        XCTAssertEqual(m.line, 3)
    }

    func testAFileChangeBecomesTheCoresRequest() {
        XCTAssertEqual(FileChange.move(path: "/a", to: "/b").json["to"] as? String, "/b")
        XCTAssertEqual(FileChange.create(path: "/a", content: "x").json["op"] as? String, "create")
        XCTAssertEqual(FileChange.delete(path: "/a").json["op"] as? String, "delete")
    }

    func testACommandTimeoutStaysBetweenOneAndOneTwentySeconds() {
        XCTAssertEqual(CommandRequest(program: "p", args: [], cwd: "/", timeoutS: 0).timeoutS, 1)
        XCTAssertEqual(CommandRequest(program: "p", args: [], cwd: "/", timeoutS: 9999).timeoutS, 120)
        XCTAssertEqual(CommandRequest(program: "p", args: [], cwd: "/", timeoutS: 30).timeoutS, 30)
    }

    func testCommandResultsReadInWords() throws {
        XCTAssertEqual(try dec(CommandResult.self, #"{"state":"done","status":0,"stdout":"ok","ms":12}"#).headline, "Finished with code 0 in 12 ms.")
        XCTAssertEqual(try dec(CommandResult.self, #"{"state":"done","timed_out":true,"ms":5}"#).headline, "Stopped at the time limit. in 5 ms.")
        XCTAssertEqual(try dec(CommandResult.self, #"{"state":"failed","error":"refused"}"#).headline, "It did not run: refused")
    }

    func testTheAgentViewReadsRunsAndEndings() throws {
        let v = try dec(AgentView.self, #"{"roles":[{"name":"reader","tools":[]}],"cloud":true,"run":{"running":false,"role":"reader","goal":"g","steps":[{"n":1,"tool":"fs.read","target":"/a","outcome":"ok","withheld":true,"shown":"x"}],"ending":"done","reason":null,"answer":"42"}}"#)
        XCTAssertEqual(v.roles.first?.name, "reader")
        XCTAssertEqual(v.run?.headline, "Finished: reader")
        XCTAssertEqual(v.run?.steps.first?.withheld, true)
        XCTAssertEqual(v.run?.answer, "42")
        XCTAssertNil(try dec(AgentView.self, "{}").run)
        XCTAssertEqual(try dec(AgentRun.self, #"{"running":true,"role":"r"}"#).headline, "Working: r")
    }
}

final class LiveActionsTests: XCTestCase {
    private var dir: URL!
    private func actions() throws -> CoreActions {
        guard let d = ProcessInfo.processInfo.environment["JARVIS_IPC_DIR"] else { throw XCTSkip("no running core") }
        dir = URL(fileURLWithPath: d)
        return CoreActions(dir: dir)
    }
    /// The owner's "no" to a pending request, sent the way the app sends it.
    private func deny(_ approval: String) throws {
        let c = try CoreClient.connect(dir: dir, actor: "owner")
        defer { c.close() }
        _ = try c.call("approval.decide", payload: Array("deny \(approval)".utf8), key: UUID().uuidString.lowercased())
    }

    func testAskingForAFolderOnlyAsksAndANoLeavesTheListUnchanged() throws {
        let a = try actions()
        let before = try a.tools().folders
        let r = try a.requestFolder(FileManager.default.temporaryDirectory.path)
        XCTAssertFalse(r.approval.isEmpty, "the request waits for the owner")
        XCTAssertFalse(r.summary.isEmpty)
        XCTAssertEqual(try a.tools().folders, before, "nothing was allowed by asking")
        try deny(r.approval)
        XCTAssertEqual(try a.tools().folders, before, "a no changes nothing")
    }

    func testReadingOutsideAnAllowedFolderIsRefused() throws {
        let a = try actions()
        XCTAssertThrowsError(try a.list("/"))
        XCTAssertThrowsError(try a.read("/etc/hosts"))
    }

    func testAChangeOrACommandWithoutAnAllowedFolderIsRefused() throws {
        let a = try actions()
        XCTAssertThrowsError(try a.requestChange(.create(path: "/tmp/jarvis-not-allowed.txt", content: "x")))
        XCTAssertThrowsError(try a.requestCommand(CommandRequest(program: "/bin/echo", args: ["hi"], cwd: "/")))
    }

    func testTheAgentViewReadsAndNoRunIsInProgress() throws {
        let a = try actions()
        let v = try a.agent()
        XCTAssertFalse(v.run?.running ?? false)
        XCTAssertFalse(v.cloud, "no cloud key on the test core")
    }
}
