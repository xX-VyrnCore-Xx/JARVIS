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

/// Why the app cannot talk to the core, in plain words (never a key or a reply body).
public func connectionProblem(_ error: Error) -> String {
    if let e = error as? ClientError {
        switch e {
        case .noToken: return "the core has not written its access token yet: it is still starting, or it never started"
        case .pathTooLong: return "the folder the app lives in has a path too long for the core's socket"
        case .notReachable: return "nothing answers on the core's socket"
        case .connectionLost: return "the core closed the connection"
        case .refused(let status, let message):
            let printable = message.unicodeScalars.filter { $0.value >= 32 && $0.value != 127 }
            let m = String(String.UnicodeScalarView(printable)).prefix(160)
            return m.isEmpty ? "the core refused the connection (\(status))" : "the core refused the connection (\(status): \(String(m)))"
        }
    }
    if error is DecodingError { return "the core answered something this version of the app cannot read: the app and the core may be of different versions" }
    return "the connection failed: \(String(error.localizedDescription.prefix(160)))"
}
