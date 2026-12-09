import Foundation

// The interface's whole picture of the core: rebuilt from a snapshot and moved forward by events.
// A port of apps/desktop/src/core/state.ts; both are checked against protocols/view.v1.cases.json.

public struct TaskRow: Codable, Equatable, Sendable {
    public var id: String
    public var state: String
    public var origin: String?
}
public struct ApprovalRow: Codable, Equatable, Sendable {
    public var id: String
    public var tool: String
    public var summary: String
}
public struct IncidentRow: Codable, Equatable, Sendable {
    public var id: String
    public var kind: String
    public var detail: String
}
public struct Reconciliation: Codable, Equatable, Sendable {
    public var id: String
    public var taskId: String
    public var reason: String
    enum CodingKeys: String, CodingKey { case id, taskId = "task_id", reason }
}
public struct CaptureRow: Codable, Equatable, Sendable {
    public var id: String
    public var kind: String
}
public struct EventRow: Codable, Equatable, Sendable {
    public var gseq: Int
    public var aggregate: String
    public var kind: String
    public init(gseq: Int, aggregate: String, kind: String) {
        self.gseq = gseq; self.aggregate = aggregate; self.kind = kind
    }
}
public struct EventFrame: Codable, Equatable, Sendable {
    public var cursor: Int
    public var events: [EventRow]
}

public struct Snapshot: Decodable, Equatable, Sendable {
    public var cursor: Int
    public var state: String
    public var tasks: [TaskRow]
    public var approvals: [ApprovalRow]
    public var incidents: [IncidentRow]
    public var reconciliations: [Reconciliation]
    public var capture: [CaptureRow]
    public var speaking: Bool
    public var thinking: Bool

    private enum Keys: String, CodingKey { case cursor, state, tasks, approvals, incidents, reconciliations, capture, speech }
    private struct Capture: Decodable { var active: [CaptureRow]? }
    private struct Speech: Decodable { var speaking: Bool?; var thinking: Bool? }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        cursor = try c.decode(Int.self, forKey: .cursor)
        state = try c.decode(String.self, forKey: .state)
        tasks = try c.decodeIfPresent([TaskRow].self, forKey: .tasks) ?? []
        approvals = try c.decodeIfPresent([ApprovalRow].self, forKey: .approvals) ?? []
        incidents = try c.decodeIfPresent([IncidentRow].self, forKey: .incidents) ?? []
        reconciliations = try c.decodeIfPresent([Reconciliation].self, forKey: .reconciliations) ?? []
        capture = try c.decodeIfPresent(Capture.self, forKey: .capture)?.active ?? []
        let s = try c.decodeIfPresent(Speech.self, forKey: .speech)
        speaking = s?.speaking ?? false
        thinking = s?.thinking ?? false
    }
}

public enum Mood: String, Equatable, Sendable { case idle, working, attention, error }

public struct CoreView: Equatable, Sendable {
    public var cursor = 0
    public var coreState = "UNKNOWN"
    public var tasks: [TaskRow] = []
    public var approvals: [ApprovalRow] = []
    public var incidents: [IncidentRow] = []
    public var reconciliations: [Reconciliation] = []
    public var listening = false
    public var speaking = false
    public var thinking = false
    public var voiceError: String?
    /// Something happened that the event alone does not describe: take a new snapshot.
    public var stale = false

    public init() {}

    public static let voiceFailed = "Voice input failed. Check microphone access, the installed model, and macOS Privacy & Security settings."

    public init(snapshot s: Snapshot) {
        cursor = s.cursor; coreState = s.state; tasks = s.tasks; approvals = s.approvals
        incidents = s.incidents; reconciliations = s.reconciliations
        // Only a microphone counts as listening: an open screen capture is not the assistant hearing you.
        listening = s.capture.contains { $0.kind == "microphone" }
        speaking = s.speaking; thinking = s.thinking
    }

    /// What the avatar and the status line say. Derived only from facts the core reported.
    public var mood: Mood {
        if coreState != "READY" { return .error }
        if !incidents.isEmpty { return .error }
        if !approvals.isEmpty { return .attention }
        if tasks.contains(where: { $0.state == "RUNNING" || $0.state == "QUEUED" }) { return .working }
        return .idle
    }

    private static let taskState: [String: String] = [
        "task.queued": "QUEUED", "task.done": "DONE", "task.cancelled": "CANCELLED",
        "task.cancel_requested": "CANCEL_REQUESTED", "task.deadline_exceeded": "DEADLINE_EXCEEDED",
        "task.running": "RUNNING", "task.requeued": "QUEUED", "task.resumed": "RUNNING",
        "task.pause_requested": "PAUSE_REQUESTED", "task.pause_sent": "PAUSING",
        "task.paused": "PAUSED", "task.pause_unsupported": "RUNNING",
    ]

    /// Events that change what the owner must decide or see beyond a task's state.
    static func needsSnapshot(_ kind: String) -> Bool {
        ["approval.", "incident.", "reconciliation.", "capture.", "speech.", "conversation."].contains { kind.hasPrefix($0) }
            || kind == "task.queued" || kind == "task.resume_requested"
    }

    /// Apply events in order. An event at or before the cursor was already seen and is ignored, so a
    /// repeated or overlapping frame never changes the view.
    public func applying(_ events: [EventRow]) -> CoreView {
        var out = self
        for e in events where e.gseq > out.cursor {
            if let next = Self.taskState[e.kind], let i = out.tasks.firstIndex(where: { $0.id == e.aggregate }) {
                out.tasks[i].state = next
            }
            if e.kind == "voice.error" { out.voiceError = Self.voiceFailed }
            else if e.kind == "voice.listening" { out.voiceError = nil }
            out.cursor = e.gseq
            out.stale = out.stale || Self.needsSnapshot(e.kind)
        }
        return out
    }

    public func applying(_ frame: EventFrame) -> CoreView {
        var out = applying(frame.events)
        if frame.cursor > out.cursor { out.cursor = frame.cursor }
        return out
    }
}
