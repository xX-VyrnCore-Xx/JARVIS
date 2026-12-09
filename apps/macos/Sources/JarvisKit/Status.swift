import Foundation

/// The state of the link to the core, as the interface shows it.
public enum CoreLink: Equatable, Sendable { case connecting, live, reconnecting }

/// The status line under the avatar and in the header chip: the same words as the Windows interface
/// (apps/desktop/src/screens/CoreScreen.tsx, MOOD_TEXT).
public func statusLine(mood: Mood, link: CoreLink) -> String {
    switch link {
    case .connecting: return "Connecting to the core"
    case .reconnecting: return "Reconnecting to the core"
    case .live:
        switch mood {
        case .idle: return "Ready"
        case .working: return "Working"
        case .attention: return "Waiting for your decision"
        case .error: return "Needs attention"
        }
    }
}

/// "1 problem needs attention" / "3 problems need attention"; nil when there is none.
public func problemLine(_ count: Int) -> String? {
    switch count {
    case ..<1: return nil
    case 1: return "1 problem needs attention"
    default: return "\(count) problems need attention"
    }
}

/// Tasks the Activity button counts: the ones still going.
public func activeCount(_ tasks: [TaskRow]) -> Int {
    tasks.filter { ["RUNNING", "QUEUED", "CANCEL_REQUESTED"].contains($0.state) }.count
}
