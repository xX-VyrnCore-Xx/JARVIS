// Supervised Swift worker: speaks the core's line protocol (READY, PING/PONG, TASK/DONE, PROPOSE,
// REPLY, CANCEL, EXIT). It only proposes; the Rust core decides and executes. Foundation only.
import Foundation

setvbuf(stdout, nil, _IOLBF, 0)

let outLock = NSLock()
func say(_ line: String) {
    outLock.lock()
    print(line)
    fflush(stdout)
    outLock.unlock()
}

final class Shared: @unchecked Sendable {
    private let condition = NSCondition()
    private var cancelled = Set<String>()
    private var replies = [String: String]()

    func cancel(_ id: String) {
        condition.lock()
        cancelled.insert(id)
        condition.broadcast()
        condition.unlock()
    }

    func isCancelled(_ id: String) -> Bool {
        condition.lock()
        defer { condition.unlock() }
        return cancelled.contains(id)
    }

    func setReply(_ id: String, _ status: String) {
        condition.lock()
        replies[id] = status
        condition.broadcast()
        condition.unlock()
    }

    func waitForReply(_ id: String, timeout: TimeInterval) -> String? {
        condition.lock()
        defer { condition.unlock() }
        let deadline = Date().addingTimeInterval(timeout)
        while replies[id] == nil && !cancelled.contains(id) {
            if !condition.wait(until: deadline) {
                return nil
            }
        }
        if cancelled.contains(id) {
            replies.removeValue(forKey: id)
            return nil
        }
        return replies.removeValue(forKey: id)
    }
}

let shared = Shared()

func runTask(id: String, ms: Int, opt: String) {
    let words = opt.split(separator: " ").map(String.init)
    let proposal = words.first { $0.hasPrefix("propose:") }.map { String($0.dropFirst("propose:".count)) }
    if let spec = proposal {
        let parts = spec.split(separator: ":", maxSplits: 1).map(String.init)
        say("PROPOSE \(id) \(parts[0]) \(parts.count > 1 ? parts[1] : "target")")
    }
    var waited = 0
    while waited < ms {
        if shared.isCancelled(id) { return } // cancelled: no DONE
        usleep(20_000)
        waited += 20
    }
    if shared.isCancelled(id) { return }
    let result: String
    if proposal != nil {
        if let status = shared.waitForReply(id, timeout: 5) {
            result = "proposed:\(status)"
        } else if shared.isCancelled(id) {
            return
        } else {
            result = "proposed:REPLY_TIMEOUT"
        }
    } else {
        result = "ok"
    }
    say("DONE \(id) \(result)")
    if words.contains("dup") { say("DONE \(id) \(result)") }
}

let leaks = ProcessInfo.processInfo.environment.keys.filter { $0.hasPrefix("JARVIS_") }.count
say("READY envleaks=\(leaks)")

while let line = readLine() {
    if line == "PING" {
        say("PONG")
    } else if line == "EXIT" {
        exit(0)
    } else if line.hasPrefix("REPLY ") {
        let parts = String(line.dropFirst(6)).split(separator: " ", maxSplits: 1).map(String.init)
        if parts.count == 2 {
            shared.setReply(parts[0], parts[1])
        }
    } else if line.hasPrefix("CANCEL ") {
        shared.cancel(String(line.dropFirst(7)))
    } else if line.hasPrefix("TASK ") {
        let parts = line.dropFirst(5).split(separator: " ", maxSplits: 2, omittingEmptySubsequences: false).map(String.init)
        let id = parts[0]
        let ms = parts.count > 1 ? (Int(parts[1]) ?? 0) : 0
        let opt = parts.count > 2 ? parts[2] : ""
        DispatchQueue.global().async { runTask(id: id, ms: ms, opt: opt) }
    }
}
