import Foundation

// The dashboard at the top of the Control Center (apps/desktop/src/screens/Overview.tsx): one glance at
// what JARVIS is doing and what is missing. Derived only from what the core reported; it changes nothing.

public enum CardTone: String, Sendable { case ok, warn, bad, idle
    /// The tone is also written in words, never colour alone.
    public var word: String { switch self { case .ok: return "OK"; case .warn: return "Check"; case .bad: return "Problem"; case .idle: return "" } }
}

public struct OverviewCard: Equatable, Sendable, Identifiable {
    public var id: String { title }
    public var title: String
    public var value: String
    public var detail: String?
    public var tone: CardTone
}

public struct Attention: Equatable, Sendable, Identifiable {
    public var id: String
    public var text: String
    /// The Control Center page that fixes it, if any (a `ControlPage` raw value).
    public var page: String?
}

public struct Workload: Equatable, Sendable {
    public var running: Int, queued: Int, stopping: Int
    public var total: Int { running + queued + stopping }
}

public struct Overview: Equatable, Sendable {
    public var attention: [Attention]
    public var workload: Workload
    public var cards: [OverviewCard]
    /// Share of the tightest free-credit window already used, 0 to 100, or nil without a quota.
    public var creditUse: Int?

    static let stateText = ["READY": "Ready", "UNKNOWN": "Connecting", "SAFE_MODE": "Safe mode", "STOPPED": "Stopped"]

    public static func creditUse(_ ai: AiStatus?) -> Int? {
        guard let ai, !ai.credits.isEmpty else { return nil }
        let shares = ai.credits.flatMap { c in [
            c.maxRequests > 0 ? Double(c.requests) / Double(c.maxRequests) : 1,
            c.maxTokens > 0 ? Double(c.tokens) / Double(c.maxTokens) : 1,
        ] }
        return min(100, Int(((shares.max() ?? 0) * 100).rounded()))
    }

    public init(view: CoreView, policy: PolicyView, ai: AiStatus?, memories: Int, host: HostView? = nil) {
        let running = view.tasks.filter { $0.state == "RUNNING" }.count
        let queued = view.tasks.filter { $0.state == "QUEUED" }.count
        let stopping = view.tasks.filter { $0.state == "CANCEL_REQUESTED" }.count
        workload = Workload(running: running, queued: queued, stopping: stopping)
        let level = policy.overall
        creditUse = Self.creditUse(ai)
        let state = policy.safeMode ? "Safe mode" : (Self.stateText[view.coreState] ?? view.coreState)

        var a: [Attention] = []
        let n = view.approvals.count, p = view.incidents.count
        if n > 0 { a.append(Attention(id: "decisions", text: "\(n) \(n == 1 ? "decision is" : "decisions are") waiting for you (answer in the main window)", page: nil)) }
        if p > 0 { a.append(Attention(id: "problems", text: "\(p) \(p == 1 ? "problem is" : "problems are") open", page: nil)) }
        if let ai, ai.configured, !ai.ready { a.append(Attention(id: "cloud", text: "Cloud AI is not ready", page: "cloud")) }
        if policy.ceilings.isEmpty { a.append(Attention(id: "autonomy", text: "No autonomy limit is set: the strictest level applies", page: "autonomy")) }
        attention = a

        let waiting = queued + stopping
        let cloud = ai == nil ? "Unknown" : (ai!.ready ? "Ready" : ai!.configured ? "Not ready" : "Off")
        var cloudDetail: String?
        if let ai { cloudDetail = ai.ready ? ai.model : (ai.blockers.isEmpty ? nil : "\(ai.blockers.count) thing\(ai.blockers.count == 1 ? "" : "s") missing, see Cloud AI") }
        cards = [
            OverviewCard(title: "Core", value: state, detail: policy.safeMode ? "No new work is accepted" : nil,
                         tone: policy.safeMode ? .bad : (view.coreState == "READY" ? .ok : .warn)),
            OverviewCard(title: "Work", value: "\(running) running, \(waiting) waiting", detail: nil, tone: running + waiting > 0 ? .warn : .idle),
            OverviewCard(title: "Decisions", value: n == 0 ? "None pending" : "\(n) waiting for you", detail: nil, tone: n > 0 ? .warn : .ok),
            OverviewCard(title: "Problems", value: p == 0 ? "None" : "\(p) open", detail: nil, tone: p > 0 ? .bad : .ok),
            OverviewCard(title: "Autonomy", value: level, detail: policy.ceilings.isEmpty ? "Nothing set: the strictest level applies" : nil, tone: .idle),
            OverviewCard(title: "Memory", value: "\(memories) \(memories == 1 ? "item" : "items")", detail: nil, tone: .idle),
            OverviewCard(title: "Host", value: host.map { "\($0.pressureWords.capitalized) load" } ?? "Unknown", detail: host.map { "Heat: \($0.thermal.lowercased())" },
                         tone: host == nil ? .idle : (host!.pressure == "Normal" ? .ok : .warn)),
            OverviewCard(title: "Cloud AI", value: cloud, detail: cloudDetail, tone: ai?.ready == true ? .ok : .warn),
        ]
    }
}
