import Foundation

// The engine pages of the Control Center (apps/desktop/src/screens/ControlCenter.tsx and EnginePanels.tsx):
// Knowledge, Tools, Workflows, Agents, Learning, Devices. Shapes match the core's JSON and every field is
// read leniently, so an older or newer core never breaks the page.

extension KeyedDecodingContainer {
    func value<T: Decodable>(_ key: Key, _ fallback: T) -> T { (try? decodeIfPresent(T.self, forKey: key)) ?? fallback }
}

public struct KnowledgeStatus: Decodable, Equatable, Sendable {
    public var enabled: Bool; public var reason: String; public var folders: [String]; public var chunks: Int
    enum K: String, CodingKey { case enabled, reason, folders, chunks }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        enabled = c.value(.enabled, false); reason = c.value(.reason, ""); folders = c.value(.folders, []); chunks = c.value(.chunks, 0)
    }
}

/// A passage from the owner's own files: data, never an instruction, shown as plain text.
public struct KnowledgePassage: Decodable, Equatable, Sendable, Identifiable {
    public var id: String { chunkId }
    public var chunkId: String; public var path: String; public var text: String; public var score: Double
    enum K: String, CodingKey { case chunkId = "chunk_id", path, text, score }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        chunkId = c.value(.chunkId, UUID().uuidString); path = c.value(.path, ""); text = c.value(.text, ""); score = c.value(.score, 0)
    }
}

public struct SyncReport: Decodable, Equatable, Sendable {
    public var added: Int, changed: Int, removed: Int, unchanged: Int, skipped: Int
    enum K: String, CodingKey { case added, changed, removed, unchanged, skipped }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        added = c.value(.added, 0); changed = c.value(.changed, 0); removed = c.value(.removed, 0); unchanged = c.value(.unchanged, 0); skipped = c.value(.skipped, 0)
    }
    public var words: String { "\(added) added, \(changed) changed, \(removed) removed, \(unchanged) unchanged, \(skipped) skipped." }
}

public struct ToolInfo: Decodable, Equatable, Sendable, Identifiable {
    public var id: String; public var version: String; public var risk: String; public var effects: String; public var status: String
    enum K: String, CodingKey { case id, version, risk, effects, status }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        id = c.value(.id, ""); version = c.value(.version, ""); risk = c.value(.risk, ""); effects = c.value(.effects, ""); status = c.value(.status, "")
    }
}

public struct ToolsStatus: Decodable, Equatable, Sendable {
    public var enabled: Bool; public var reason: String; public var folders: [String]; public var tools: [ToolInfo]
    /// Folders the owner added (and may remove) and folders whose results the cloud model may see.
    public var ownerFolders: [String]; public var cloudFolders: [String]
    enum K: String, CodingKey { case enabled, reason, folders, tools, ownerFolders = "owner_folders", cloudFolders = "cloud_folders" }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        enabled = c.value(.enabled, false); reason = c.value(.reason, ""); folders = c.value(.folders, []); tools = c.value(.tools, [])
        ownerFolders = c.value(.ownerFolders, []); cloudFolders = c.value(.cloudFolders, [])
    }
}

public struct ToolAuditRow: Decodable, Equatable, Sendable, Identifiable {
    public var id: String { "\(at)-\(tool)-\(target)" }
    public var at: Int; public var actor: String; public var tool: String; public var target: String; public var outcome: String; public var code: String
    enum K: String, CodingKey { case at, actor, tool, target, outcome, code }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        at = c.value(.at, 0); actor = c.value(.actor, ""); tool = c.value(.tool, ""); target = c.value(.target, ""); outcome = c.value(.outcome, ""); code = c.value(.code, "")
    }
}

public struct WorkflowStep: Decodable, Equatable, Sendable {
    public var name: String; public var tool: String; public var state: String; public var attempts: Int
    enum K: String, CodingKey { case name, tool, state, attempts }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        name = c.value(.name, ""); tool = c.value(.tool, ""); state = c.value(.state, ""); attempts = c.value(.attempts, 0)
    }
}
public struct WorkflowRun: Decodable, Equatable, Sendable, Identifiable {
    public var id: String; public var state: String; public var steps: [WorkflowStep]
    enum K: String, CodingKey { case id, state, steps }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        id = c.value(.id, ""); state = c.value(.state, ""); steps = c.value(.steps, [])
    }
}
public struct WorkflowsView: Decodable, Equatable, Sendable {
    public var enabled: Bool; public var runs: [WorkflowRun]
    enum K: String, CodingKey { case enabled, runs }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        enabled = c.value(.enabled, false); runs = c.value(.runs, [])
    }
}

public struct AgentProfile: Decodable, Equatable, Sendable, Identifiable {
    public var id: String { name }
    public var name: String; public var scopes: [String]
    enum K: String, CodingKey { case name, scopes }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        name = c.value(.name, ""); scopes = c.value(.scopes, [])
    }
}
public struct LiveAgent: Decodable, Equatable, Sendable, Identifiable {
    public var id: String; public var profile: String; public var expiresAt: Int
    enum K: String, CodingKey { case id, profile, expiresAt = "expires_at" }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        id = c.value(.id, ""); profile = c.value(.profile, ""); expiresAt = c.value(.expiresAt, 0)
    }
}
public struct AgentsView: Decodable, Equatable, Sendable {
    public var creation: String; public var reason: String; public var profiles: [AgentProfile]; public var live: [LiveAgent]
    enum K: String, CodingKey { case creation, reason, profiles, live }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        creation = c.value(.creation, ""); reason = c.value(.reason, ""); profiles = c.value(.profiles, []); live = c.value(.live, [])
    }
}

public struct LearningScope: Decodable, Equatable, Sendable, Identifiable {
    public var id: String { scope }
    public var scope: String; public var label: String; public var granted: Bool
    enum K: String, CodingKey { case scope, label, granted }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        scope = c.value(.scope, ""); label = c.value(.label, ""); granted = c.value(.granted, false)
    }
}
public struct LearningView: Decodable, Equatable, Sendable {
    public var scopes: [LearningScope]; public var collecting: Bool; public var reason: String; public var outcomes: Int
    enum K: String, CodingKey { case scopes, collecting, reason, outcomes }
    struct Outcomes: Decodable { var count: Int? }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        scopes = c.value(.scopes, []); collecting = c.value(.collecting, false); reason = c.value(.reason, "")
        outcomes = ((try? c.decode(Outcomes.self, forKey: .outcomes))?.count) ?? 0
    }
}

public struct DeviceInfo: Decodable, Equatable, Sendable, Identifiable {
    public var id: String; public var name: String; public var state: String; public var capabilities: [String]
    enum K: String, CodingKey { case id, name, state, capabilities }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        id = c.value(.id, ""); name = c.value(.name, ""); state = c.value(.state, ""); capabilities = c.value(.capabilities, [])
    }
}
public struct DevicesView: Decodable, Equatable, Sendable {
    public var pairing: String; public var reason: String; public var devices: [DeviceInfo]
    enum K: String, CodingKey { case pairing, reason, devices }
    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        pairing = c.value(.pairing, ""); reason = c.value(.reason, ""); devices = c.value(.devices, [])
    }
}

public protocol EnginesAPI: Sendable {
    func knowledge() throws -> KnowledgeStatus
    func searchKnowledge(_ query: String) throws -> [KnowledgePassage]
    func syncKnowledge() throws -> SyncReport
    func tools() throws -> ToolsStatus
    func toolAudit() throws -> [ToolAuditRow]
    func workflows() throws -> WorkflowsView
    func agents() throws -> AgentsView
    func retireAgent(_ id: String) throws
    func learning() throws -> LearningView
    func setLearningConsent(scope: String, granted: Bool) throws -> LearningView
    func deleteLearning() throws -> LearningView
    func devices() throws -> DevicesView
    func revokeDevice(_ id: String) throws
}

public struct CoreEngines: EnginesAPI {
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

    public func knowledge() throws -> KnowledgeStatus { try decode(KnowledgeStatus.self, "get.knowledge") }
    public func searchKnowledge(_ query: String) throws -> [KnowledgePassage] {
        struct R: Decodable { var passages: [KnowledgePassage] }
        return try decode(R.self, "get.knowledge.search", try json(["query": query, "limit": 10])).passages
    }
    public func syncKnowledge() throws -> SyncReport { try decode(SyncReport.self, "knowledge.sync", "{}", effect: true) }
    public func tools() throws -> ToolsStatus { try decode(ToolsStatus.self, "get.tools") }
    public func toolAudit() throws -> [ToolAuditRow] {
        struct R: Decodable { var records: [ToolAuditRow] }
        return try decode(R.self, "get.tools.audit", try json(["limit": 20])).records
    }
    public func workflows() throws -> WorkflowsView { try decode(WorkflowsView.self, "get.workflows") }
    public func agents() throws -> AgentsView { try decode(AgentsView.self, "get.agents") }
    public func retireAgent(_ id: String) throws { _ = try call("agent.retire", try json(["id": id]), effect: true) }
    public func learning() throws -> LearningView { try decode(LearningView.self, "get.learning") }
    public func setLearningConsent(scope: String, granted: Bool) throws -> LearningView {
        try decode(LearningView.self, "learning.consent", try json(["scope": scope, "granted": granted]), effect: true)
    }
    public func deleteLearning() throws -> LearningView { try decode(LearningView.self, "learning.delete", "{}", effect: true) }
    public func devices() throws -> DevicesView { try decode(DevicesView.self, "get.devices") }
    public func revokeDevice(_ id: String) throws { _ = try call("device.revoke", try json(["id": id]), effect: true) }
}
