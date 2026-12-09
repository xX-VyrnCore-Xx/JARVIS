import Foundation

// What the side panels say, derived only from the core's facts. A port of `noticesOf` and
// `ActivityPanel` in apps/desktop/src/screens/Hud.tsx; both are checked against protocols/view.v1.cases.json.

public struct Notice: Equatable, Sendable {
    public var key: String
    public var title: String
    public var text: String
}

public enum Tone: String, Equatable, Sendable { case ok, warn, idle }

public struct ActivityRow: Equatable, Sendable {
    public var id: String
    public var words: String
    public var tone: Tone
}

private let stateWords: [String: String] = [
    "QUEUED": "waiting", "RUNNING": "running", "DONE": "done", "CANCELLED": "cancelled",
    "CANCEL_REQUESTED": "stopping", "DEADLINE_EXCEEDED": "timed out",
]

extension CoreView {
    /// Decisions, problems, then the latest finished tasks; at most five.
    public var notices: [Notice] {
        var out: [Notice] = []
        for a in approvals { out.append(Notice(key: "a\(a.id)", title: "Decision waiting", text: String(a.summary.prefix(120)))) }
        for i in incidents { out.append(Notice(key: "i\(i.id)", title: "Problem", text: String(i.kind.prefix(80)))) }
        for t in tasks.filter({ $0.state == "DONE" || $0.state == "DEADLINE_EXCEEDED" }).prefix(2) {
            out.append(Notice(key: "t\(t.id)", title: t.state == "DONE" ? "Task finished" : "Task timed out", text: String(t.id.prefix(8))))
        }
        return Array(out.prefix(5))
    }

    /// The four most recent tasks, in plain words.
    public var activity: [ActivityRow] {
        tasks.prefix(4).map { t in
            let tone: Tone = t.state == "DONE" ? .ok : (t.state == "RUNNING" || t.state == "QUEUED") ? .warn : .idle
            let words = (stateWords[t.state] ?? t.state) + (t.origin == "autonomous" ? ", by JARVIS" : "")
            return ActivityRow(id: String(t.id.prefix(8)), words: words, tone: tone)
        }
    }
}
