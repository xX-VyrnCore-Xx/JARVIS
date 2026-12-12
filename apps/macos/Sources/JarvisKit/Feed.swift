import Foundation

/// Keeps a `CoreView` current: a snapshot first, then the event stream from the snapshot's cursor.
/// When an event needs a new snapshot, or the core refuses the cursor, it takes one. When the link drops
/// it reports `.reconnecting` and tries again. Everything here is blocking and meant to run off the main
/// thread; `stop()` ends it from any thread.
public final class CoreFeed: @unchecked Sendable {
    private let dir: URL
    private let actor: String
    private let lock = NSLock()
    private var stopped = false
    private var streamClient: CoreClient?
    private let onChange: @Sendable (CoreView, CoreLink) -> Void
    private let onProblem: (@Sendable (String) -> Void)?
    private let retryDelay: TimeInterval

    /// `onProblem` is told why the link is down each time it fails (plain words), and with an empty text once it is live.
    public init(dir: URL, actor: String = "owner", retryDelay: TimeInterval = 1,
                onProblem: (@Sendable (String) -> Void)? = nil,
                onChange: @escaping @Sendable (CoreView, CoreLink) -> Void) {
        self.dir = dir; self.actor = actor; self.retryDelay = retryDelay; self.onChange = onChange; self.onProblem = onProblem
    }

    public func stop() {
        lock.lock(); stopped = true; let c = streamClient; lock.unlock()
        c?.close()
    }

    private var isStopped: Bool { lock.lock(); defer { lock.unlock() }; return stopped }
    private func setStream(_ c: CoreClient?) { lock.lock(); streamClient = c; lock.unlock() }

    /// Runs until `stop()`.
    public func run() {
        var link = CoreLink.connecting
        onChange(CoreView(), link)
        while !isStopped {
            do {
                try session(&link)
            } catch {
                if isStopped { return }
                onProblem?(connectionProblem(error))
                link = .reconnecting
                onChange(CoreView(), link)
                Thread.sleep(forTimeInterval: retryDelay)
            }
        }
    }

    private func session(_ link: inout CoreLink) throws {
        let caller = try CoreClient.connect(dir: dir, actor: actor)
        defer { caller.close() }
        var view = try caller.snapshot()
        link = .live
        onProblem?("")
        onChange(view, link)
        let stream = try CoreClient.connect(dir: dir, actor: actor)
        setStream(stream)
        defer { setStream(nil); stream.close() }
        try stream.subscribe(after: view.cursor)
        while !isStopped {
            switch try stream.nextFrame() {
            case .events(let frame):
                let next = view.applying(frame)
                // An approval, an incident...: the event alone does not say enough, take the whole picture again.
                view = next.stale ? try caller.snapshot() : next
                if !frame.events.isEmpty { onChange(view, link) }
            case .end:
                return
            case .refused:
                return   // the cursor is not ours any more: start again from a snapshot
            }
        }
    }
}
