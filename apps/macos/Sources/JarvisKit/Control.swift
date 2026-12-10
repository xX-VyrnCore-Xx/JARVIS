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

public struct AiModel: Decodable, Equatable, Sendable { public var id: String; public var tier: String; public var model: String }
public struct AiCredit: Decodable, Equatable, Sendable {
    public var window: String; public var requests: Int; public var maxRequests: Int; public var tokens: Int; public var maxTokens: Int
    enum CodingKeys: String, CodingKey { case window, requests, maxRequests = "max_requests", tokens, maxTokens = "max_tokens" }
}
public struct AiLink: Decodable, Equatable, Sendable {
    public struct Problem: Decodable, Equatable, Sendable { public var at: Int; public var reason: String }
    public var ok: Int; public var failed: Int; public var lastOkAt: Int?; public var lastLatencyMs: Int?; public var lastError: Problem?
    enum CodingKeys: String, CodingKey { case ok, failed, lastOkAt = "last_ok_at", lastLatencyMs = "last_latency_ms", lastError = "last_error" }
}

/// The cloud answer path: whether it can answer and what is missing.
public struct AiStatus: Decodable, Equatable, Sendable {
    public var configured: Bool
    public var ready: Bool
    public var model: String?
    public var models: [AiModel]
    public var blockers: [String]
    public var credits: [AiCredit]
    public var link: AiLink?
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        configured = try c.decodeIfPresent(Bool.self, forKey: .configured) ?? false
        ready = try c.decodeIfPresent(Bool.self, forKey: .ready) ?? false
        model = try c.decodeIfPresent(String.self, forKey: .model)
        models = try c.decodeIfPresent([AiModel].self, forKey: .models) ?? []
        blockers = try c.decodeIfPresent([String].self, forKey: .blockers) ?? []
        credits = try c.decodeIfPresent([AiCredit].self, forKey: .credits) ?? []
        link = try c.decodeIfPresent(AiLink.self, forKey: .link)
    }
    enum CodingKeys: String, CodingKey { case configured, ready, model, models, blockers, credits, link }

    /// The first line of the page.
    public var headline: String {
        (ready ? "Ready: JARVIS can answer with the cloud model." : configured ? "Not ready yet." : "Off.") + (model.map { " Model: \($0)." } ?? "")
    }
}

public struct AiTestResult: Decodable, Equatable, Sendable {
    public struct Failure: Decodable, Equatable, Sendable { public var model: String; public var reason: String }
    public var model: String
    public var latencyMs: Int
    public var failed: [Failure]
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        model = try c.decodeIfPresent(String.self, forKey: .model) ?? ""
        latencyMs = try c.decodeIfPresent(Int.self, forKey: .latencyMs) ?? 0
        failed = try c.decodeIfPresent([Failure].self, forKey: .failed) ?? []
    }
    enum CodingKeys: String, CodingKey { case model, latencyMs = "latency_ms", failed }
    public var words: String {
        "It works: \(model) answered in \(String(format: "%.1f", Double(latencyMs) / 1000)) s." + failed.map { " \($0.model) did not answer: \($0.reason)." }.joined()
    }
}

public struct CredentialSlot: Decodable, Equatable, Sendable, Identifiable {
    public var id: String
    public var label: String
    public var group: String
    public var saved: Bool
    public var usedBy: String?
    public var note: String
    enum CodingKeys: String, CodingKey { case id, label, group, saved, usedBy = "used_by", note }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        label = try c.decodeIfPresent(String.self, forKey: .label) ?? id
        group = try c.decodeIfPresent(String.self, forKey: .group) ?? "apps"
        saved = try c.decodeIfPresent(Bool.self, forKey: .saved) ?? false
        usedBy = try c.decodeIfPresent(String.self, forKey: .usedBy)
        note = try c.decodeIfPresent(String.self, forKey: .note) ?? ""
    }
}

/// Which key slots hold a key. A key itself is never returned by the core, so it cannot be shown.
public struct CredentialsView: Decodable, Equatable, Sendable {
    public var keychain: Bool
    public var reason: String?
    public var slots: [CredentialSlot]
    public init(keychain: Bool = false, reason: String? = nil, slots: [CredentialSlot] = []) { self.keychain = keychain; self.reason = reason; self.slots = slots }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        keychain = try c.decodeIfPresent(Bool.self, forKey: .keychain) ?? false
        reason = try c.decodeIfPresent(String.self, forKey: .reason)
        slots = try c.decodeIfPresent([CredentialSlot].self, forKey: .slots) ?? []
    }
    enum CodingKeys: String, CodingKey { case keychain, reason, slots }
}

/// What the Control Center may ask of the core. The interface depends on this, not on sockets.
public protocol ControlAPI: Sendable {
    func policy() throws -> PolicyView
    func setOverall(level: String) throws -> PolicyView
    func memory(query: String) throws -> [MemoryItem]
    func forget(memory id: String) throws
    func stopEverything(reason: String) throws
    func resume() throws
    func ai() throws -> AiStatus
    func aiTest() throws -> AiTestResult
    func credentials() throws -> CredentialsView
    func saveCredential(id: String, value: String) throws
    func clearCredential(id: String) throws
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

    public func ai() throws -> AiStatus { try JSONDecoder().decode(AiStatus.self, from: Data(try call("get.ai"))) }
    public func aiTest() throws -> AiTestResult { try JSONDecoder().decode(AiTestResult.self, from: Data(try call("ai.test", "{}", effect: true))) }
    public func credentials() throws -> CredentialsView { try JSONDecoder().decode(CredentialsView.self, from: Data(try call("get.credentials"))) }

    public func saveCredential(id: String, value: String) throws {
        let body = try JSONSerialization.data(withJSONObject: ["id": id, "value": value])
        _ = try call("credential.set", String(decoding: body, as: UTF8.self), effect: true)
    }

    public func clearCredential(id: String) throws {
        let body = try JSONSerialization.data(withJSONObject: ["id": id])
        _ = try call("credential.clear", String(decoding: body, as: UTF8.self), effect: true)
    }
}
