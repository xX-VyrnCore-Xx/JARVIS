import Foundation

// Files, Commands and Delegate (apps/desktop/src/screens/Files.tsx, Commands.tsx, Agent.tsx). Everything
// that changes something only ASKS: the core puts the exact request in Approvals and nothing happens
// until the owner grants it. What comes back from files and programs is data, shown as plain text.

public struct Requested: Decodable, Equatable, Sendable {
    public var approval: String; public var summary: String
    enum K: String, CodingKey { case approval, summary }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        approval = c.value(.approval, ""); summary = c.value(.summary, "")
    }
}

public struct FsListing: Decodable, Equatable, Sendable {
    public var entries: [String]; public var dirs: [String]
    enum K: String, CodingKey { case entries, dirs }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        entries = c.value(.entries, []); dirs = c.value(.dirs, [])
    }
}
public struct FsFile: Decodable, Equatable, Sendable {
    public var text: String; public var eof: Bool
    enum K: String, CodingKey { case text, eof }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        text = c.value(.text, ""); eof = c.value(.eof, true)
    }
}
public struct FsMatch: Decodable, Equatable, Sendable, Identifiable {
    public var id: String { "\(path):\(line)" }
    public var path: String; public var line: Int; public var snippet: String
    enum K: String, CodingKey { case path, line, snippet }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        path = c.value(.path, ""); line = c.value(.line, 0); snippet = c.value(.snippet, "")
    }
}

public enum FileChange: Equatable, Sendable {
    case create(path: String, content: String), write(path: String, content: String)
    case mkdir(path: String), delete(path: String), move(path: String, to: String)
    var json: [String: Any] {
        switch self {
        case .create(let p, let c): return ["op": "create", "path": p, "content": c]
        case .write(let p, let c): return ["op": "write", "path": p, "content": c]
        case .mkdir(let p): return ["op": "mkdir", "path": p]
        case .delete(let p): return ["op": "delete", "path": p]
        case .move(let p, let t): return ["op": "move", "path": p, "to": t]
        }
    }
}

public struct CommandRequest: Equatable, Sendable {
    public var program: String; public var args: [String]; public var cwd: String; public var timeoutS: Int; public var write: Bool
    public init(program: String, args: [String], cwd: String, timeoutS: Int = 30, write: Bool = false) {
        self.program = program; self.args = args; self.cwd = cwd; self.timeoutS = min(120, max(1, timeoutS)); self.write = write
    }
}
/// What a run produced. Output is data from a program, never an instruction.
public struct CommandResult: Decodable, Equatable, Sendable {
    public var state: String; public var status: Int?; public var timedOut: Bool; public var stdout: String; public var stderr: String; public var ms: Int; public var error: String
    enum K: String, CodingKey { case state, status, timedOut = "timed_out", stdout, stderr, ms, error }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        state = c.value(.state, "failed"); status = try? c.decodeIfPresent(Int.self, forKey: .status)
        timedOut = c.value(.timedOut, false); stdout = c.value(.stdout, ""); stderr = c.value(.stderr, ""); ms = c.value(.ms, 0); error = c.value(.error, "")
    }
    public var headline: String {
        state == "failed" ? "It did not run: \(error)" : (timedOut ? "Stopped at the time limit." : "Finished with code \(status.map(String.init) ?? "?")") + " in \(ms) ms."
    }
}

public struct AgentRole: Decodable, Equatable, Sendable, Identifiable {
    public var id: String { name }
    public var name: String
    enum K: String, CodingKey { case name }
    public init(from d: Decoder) throws { name = try d.container(keyedBy: K.self).value(.name, "") }
}
public struct AgentStep: Decodable, Equatable, Sendable, Identifiable {
    public var id: Int { n }
    public var n: Int; public var by: String; public var tool: String; public var target: String; public var outcome: String; public var withheld: Bool; public var shown: String
    enum K: String, CodingKey { case n, by, tool, target, outcome, withheld, shown }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        n = c.value(.n, 0); by = c.value(.by, ""); tool = c.value(.tool, ""); target = c.value(.target, ""); outcome = c.value(.outcome, "")
        withheld = c.value(.withheld, false); shown = c.value(.shown, "")
    }
}
public struct AgentRun: Decodable, Equatable, Sendable {
    public var running: Bool; public var role: String; public var goal: String; public var steps: [AgentStep]
    public var ending: String?; public var reason: String?; public var answer: String?
    enum K: String, CodingKey { case running, role, goal, steps, ending, reason, answer }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        running = c.value(.running, false); role = c.value(.role, ""); goal = c.value(.goal, ""); steps = c.value(.steps, [])
        ending = try? c.decodeIfPresent(String.self, forKey: .ending); reason = try? c.decodeIfPresent(String.self, forKey: .reason); answer = try? c.decodeIfPresent(String.self, forKey: .answer)
    }
    public var headline: String {
        if running { return "Working: \(role)" }
        let word: String
        switch ending { case "done": word = "Finished"; case "stopped": word = "Stopped"; default: word = "Ended early" }
        return "\(word): \(role)"
    }
}
public struct AgentView: Decodable, Equatable, Sendable {
    public var roles: [AgentRole]; public var run: AgentRun?; public var cloud: Bool
    enum K: String, CodingKey { case roles, run, cloud }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        roles = c.value(.roles, []); run = try? c.decodeIfPresent(AgentRun.self, forKey: .run); cloud = c.value(.cloud, false)
    }
}

/// The read-only file tools answer `{ "data": … }`.
struct ToolData<D: Decodable>: Decodable { var data: D }

public protocol ActionsAPI: Sendable {
    func tools() throws -> ToolsStatus
    func list(_ path: String) throws -> FsListing
    func read(_ path: String) throws -> FsFile
    func search(_ path: String, byText: Bool, _ query: String) throws -> [FsMatch]
    func requestFolder(_ path: String) throws -> Requested
    func removeFolder(_ path: String) throws -> ToolsStatus
    func setFolderCloud(_ path: String, on: Bool) throws -> Requested?
    func requestChange(_ change: FileChange) throws -> Requested
    func requestCommand(_ r: CommandRequest) throws -> Requested
    func commandResult(_ approval: String) throws -> CommandResult
    func agent() throws -> AgentView
    func startAgent(role: String, goal: String) throws
    func stopAgent() throws
}

public struct CoreActions: ActionsAPI {
    private let dir: URL
    private let actor: String
    public init(dir: URL, actor: String = "owner") { self.dir = dir; self.actor = actor }

    private func call(_ method: String, _ payload: String = "", effect: Bool = false) throws -> Data {
        let c = try CoreClient.connect(dir: dir, actor: actor)
        defer { c.close() }
        let r = try c.call(method, payload: Array(payload.utf8), key: effect ? UUID().uuidString.lowercased() : "")
        guard r.status == "OK" else { throw ClientError.refused(status: r.status, message: r.message) }
        return Data(r.payload)
    }
    private func json(_ o: [String: Any]) throws -> String { String(decoding: try JSONSerialization.data(withJSONObject: o), as: UTF8.self) }
    private func decode<T: Decodable>(_ t: T.Type, _ method: String, _ payload: String = "", effect: Bool = false) throws -> T {
        try JSONDecoder().decode(T.self, from: try call(method, payload, effect: effect))
    }
    /// The read-only file tools answer `{ "data": … }`.
    private func tool<T: Decodable>(_ t: T.Type, _ name: String, _ args: [String: Any]) throws -> T {
        return try decode(ToolData<T>.self, "tool.run", try json(["tool": name, "args": args]), effect: true).data
    }

    public func tools() throws -> ToolsStatus { try decode(ToolsStatus.self, "get.tools") }
    public func list(_ path: String) throws -> FsListing { try tool(FsListing.self, "fs.list", ["path": path]) }
    public func read(_ path: String) throws -> FsFile { try tool(FsFile.self, "fs.read", ["path": path]) }
    public func search(_ path: String, byText: Bool, _ query: String) throws -> [FsMatch] {
        struct R: Decodable { var matches: [FsMatch] }
        return try tool(R.self, "fs.search", ["path": path, "mode": byText ? "text" : "name", "query": query]).matches
    }
    public func requestFolder(_ path: String) throws -> Requested { try decode(Requested.self, "folder.request", try json(["path": path]), effect: true) }
    public func removeFolder(_ path: String) throws -> ToolsStatus { try decode(ToolsStatus.self, "folder.remove", try json(["path": path]), effect: true) }
    public func setFolderCloud(_ path: String, on: Bool) throws -> Requested? {
        let data = try call("folder.cloud", try json(["path": path, "on": on]), effect: true)
        let r = try JSONDecoder().decode(Requested.self, from: data)
        return r.approval.isEmpty ? nil : r
    }
    public func requestChange(_ change: FileChange) throws -> Requested { try decode(Requested.self, "file.request", try json(change.json), effect: true) }
    public func requestCommand(_ r: CommandRequest) throws -> Requested {
        try decode(Requested.self, "proc.request", try json(["program": r.program, "args": r.args, "cwd": r.cwd, "timeout_s": r.timeoutS, "write": r.write]), effect: true)
    }
    public func commandResult(_ approval: String) throws -> CommandResult { try decode(CommandResult.self, "get.proc.result", try json(["approval": approval])) }
    public func agent() throws -> AgentView { try decode(AgentView.self, "get.agentrun", "{}") }
    public func startAgent(role: String, goal: String) throws { _ = try call("agentrun.start", try json(["role": role, "goal": goal]), effect: true) }
    public func stopAgent() throws { _ = try call("agentrun.stop", "{}", effect: true) }
}

/// What this Mac can run. Programs are started by the core only inside an isolation boundary; on Windows
/// that is the sandbox of ADR-034. The macOS boundary (App Sandbox and XPC, ADR-040) is not built yet, so the
/// core refuses to start a program here ("programs run only on Windows"). The Commands page says so and does
/// not offer a request that could never run.
public enum Platform {
    public static let programsRunHere = false
}
