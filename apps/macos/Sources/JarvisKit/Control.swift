import Foundation

// The owner's control surface (apps/desktop/src/screens/ControlCenter.tsx): how much JARVIS may do by
// itself, what it remembers, and the stop button. Shapes match the core's JSON.

public struct PolicyCeiling: Decodable, Equatable, Sendable {
    public var layer: String
    public var subject: String
    public var level: String
}

public struct PolicyView: Decodable, Equatable, Sendable {
    public var ceilings: [PolicyCeiling]
    public var safeMode: Bool
    enum CodingKeys: String, CodingKey { case ceilings, safeMode = "safe_mode" }
    public init(ceilings: [PolicyCeiling] = [], safeMode: Bool = false) { self.ceilings = ceilings; self.safeMode = safeMode }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        ceilings = try c.decodeIfPresent([PolicyCeiling].self, forKey: .ceilings) ?? []
        safeMode = try c.decodeIfPresent(Bool.self, forKey: .safeMode) ?? false
    }
    /// The overall limit (`global`, `*`); anything not set counts as L0.
    public var overall: String { ceilings.first { $0.layer == "global" && $0.subject == "*" }?.level ?? "L0" }
}

public struct MemoryItem: Decodable, Equatable, Sendable, Identifiable {
    public var id: String
    public var text: String
    public var type: String
    public var scope: String
    public var state: String
    public var sources: [String]
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        text = try c.decode(String.self, forKey: .text)
        type = try c.decodeIfPresent(String.self, forKey: .type) ?? ""
        scope = try c.decodeIfPresent(String.self, forKey: .scope) ?? ""
        state = try c.decodeIfPresent(String.self, forKey: .state) ?? ""
        sources = try c.decodeIfPresent([String].self, forKey: .sources) ?? []
    }
    enum CodingKeys: String, CodingKey { case id, text, type, scope, state, sources }
}

public enum Autonomy {
    public static let levels = ["L0", "L1", "L2", "L3", "L4", "L5"]
    /// The same words as the Windows interface.
    public static let help: [String: String] = [
        "L0": "observe only", "L1": "advise only", "L2": "ask before every action", "L3": "act alone on low risk",
        "L4": "act alone up to moderate risk", "L5": "proactive, supervised",
    ]
    public static func label(_ level: String) -> String { "\(level): \(help[level] ?? "")" }
}

/// What the Control Center may ask of the core. The interface depends on this, not on sockets.
public protocol ControlAPI: Sendable {
    func policy() throws -> PolicyView
    func setOverall(level: String) throws -> PolicyView
    func memory(query: String) throws -> [MemoryItem]
    func forget(memory id: String) throws
    func stopEverything(reason: String) throws
    func resume() throws
}

/// The real thing: one short connection per call.
public struct CoreControl: ControlAPI {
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

    public func policy() throws -> PolicyView {
        try JSONDecoder().decode(PolicyView.self, from: Data(try call("get.policy")))
    }

    public func setOverall(level: String) throws -> PolicyView {
        let body = try JSONSerialization.data(withJSONObject: ["layer": "global", "subject": "*", "level": level])
        return try JSONDecoder().decode(PolicyView.self, from: Data(try call("set.policy", String(decoding: body, as: UTF8.self), effect: true)))
    }

    public func memory(query: String) throws -> [MemoryItem] {
        struct List: Decodable { var items: [MemoryItem] }
        let body = try JSONSerialization.data(withJSONObject: ["query": query, "limit": 100] as [String: Any])
        return try JSONDecoder().decode(List.self, from: Data(try call("get.memory", String(decoding: body, as: UTF8.self)))).items
    }

    public func forget(memory id: String) throws { _ = try call("memory.forget", id, effect: true) }
    public func stopEverything(reason: String) throws { _ = try call("emergency.trip", reason, effect: true) }
    public func resume() throws { _ = try call("emergency.resume", "", effect: true) }
}
