import Foundation

// The owner's projects and conversations (apps/desktop/src/screens/Workspace.tsx). Shapes match the
// core's JSON (`get.projects`, `get.project`, `conversation.say`).

public struct ProjectSummary: Decodable, Equatable, Sendable, Identifiable {
    public var id: String
    public var name: String
    public var tasks: Int
    public var artifacts: Int
    public var tasksDone: Int
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        name = try c.decode(String.self, forKey: .name)
        tasks = try c.decodeIfPresent(Int.self, forKey: .tasks) ?? 0
        artifacts = try c.decodeIfPresent(Int.self, forKey: .artifacts) ?? 0
        tasksDone = try c.decodeIfPresent(Int.self, forKey: .tasksDone) ?? 0
    }
    enum CodingKeys: String, CodingKey { case id, name, tasks, artifacts, tasksDone = "tasks_done" }
}

public struct ChatMessage: Decodable, Equatable, Sendable, Identifiable {
    public var id: String
    public var role: String
    public var format: String
    public var body: String
    public var at: Int
    public var fromOwner: Bool { role == "user" }
}

public struct Conversation: Decodable, Equatable, Sendable, Identifiable {
    public var id: String
    public var title: String
    public var messages: [ChatMessage]
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        messages = try c.decodeIfPresent([ChatMessage].self, forKey: .messages) ?? []
    }
    enum CodingKeys: String, CodingKey { case id, title, messages }
}

public struct ProjectTask: Decodable, Equatable, Sendable, Identifiable {
    public var taskId: String
    public var title: String
    public var state: String
    public var percent: Int
    public var id: String { taskId }
    enum CodingKeys: String, CodingKey { case taskId = "task_id", title, state, percent }
}

public struct ProjectView: Decodable, Equatable, Sendable {
    public var id: String
    public var name: String
    public var conversations: [Conversation]
    public var tasks: [ProjectTask]
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        name = try c.decode(String.self, forKey: .name)
        conversations = try c.decodeIfPresent([Conversation].self, forKey: .conversations) ?? []
        tasks = try c.decodeIfPresent([ProjectTask].self, forKey: .tasks) ?? []
    }
    enum CodingKeys: String, CodingKey { case id, name, conversations, tasks }
}

/// What the core answered to one spoken turn.
public struct SayResult: Decodable, Equatable, Sendable {
    public var conversation: String
    public var reply: String
    public var spoken: Bool
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        conversation = try c.decodeIfPresent(String.self, forKey: .conversation) ?? ""
        reply = try c.decodeIfPresent(String.self, forKey: .reply) ?? ""
        spoken = try c.decodeIfPresent(Bool.self, forKey: .spoken) ?? false
    }
    enum CodingKeys: String, CodingKey { case conversation, reply, spoken }
}

public protocol WorkspaceAPI: Sendable {
    func projects() throws -> [ProjectSummary]
    func project(_ id: String) throws -> ProjectView
    func createProject(name: String) throws -> String
    func say(project: String, conversation: String?, text: String) throws -> SayResult
}

/// The real thing: one short connection per call.
public struct CoreWorkspace: WorkspaceAPI {
    private let dir: URL
    private let actor: String
    public init(dir: URL, actor: String = "owner") { self.dir = dir; self.actor = actor }

    private func call(_ method: String, _ payload: String = "", effect: Bool = false) throws -> [UInt8] {
        let c = try CoreClient.connect(dir: dir, actor: actor)
        defer { c.close() }
        let r = try c.call(method, payload: Array(payload.utf8), key: effect ? UUID().uuidString.lowercased() : "")
        guard r.status == "OK" else { throw ClientError.refused(status: r.status, message: r.message) }
        return r.payload
    }

    public func projects() throws -> [ProjectSummary] {
        try JSONDecoder().decode([ProjectSummary].self, from: Data(try call("get.projects")))
    }

    public func project(_ id: String) throws -> ProjectView {
        try JSONDecoder().decode(ProjectView.self, from: Data(try call("get.project", id)))
    }

    public func createProject(name: String) throws -> String {
        let body = try JSONSerialization.data(withJSONObject: ["name": name])
        return String(decoding: try call("workspace.project.create", String(decoding: body, as: UTF8.self), effect: true), as: UTF8.self)
    }

    public func say(project: String, conversation: String?, text: String) throws -> SayResult {
        var o: [String: Any] = ["project": project, "text": text, "speak": false]
        if let conversation { o["conversation"] = conversation }
        let body = try JSONSerialization.data(withJSONObject: o)
        return try JSONDecoder().decode(SayResult.self, from: Data(try call("conversation.say", String(decoding: body, as: UTF8.self), effect: true)))
    }
}
