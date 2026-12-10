import Foundation

public enum StreamFrame: Equatable {
    case events(EventFrame)
    case end
    case refused(String)
}

public enum ClientError: Error, Equatable {
    case noToken
    case pathTooLong
    case notReachable
    case connectionLost
    case refused(status: String, message: String)
}

/// The owner's session with the core over its Unix socket (`core.sock` in the private data folder).
/// Handshake first (the session token in `token`), then one request, one answer. Blocking on purpose:
/// the interface calls it off the main thread.
public final class CoreClient {
    private var fd: Int32
    private let actor: String
    public static let schemaMajor: UInt32 = 1

    private init(fd: Int32, actor: String) {
        self.fd = fd
        self.actor = actor
    }

    deinit { close() }

    public func close() {
        if fd >= 0 {
            Darwin.close(fd)
            fd = -1
        }
    }

    public static func connect(dir: URL, actor: String, timeoutSeconds: Int = 5) throws -> CoreClient {
        guard let token = try? Data(contentsOf: dir.appendingPathComponent("token")), !token.isEmpty else {
            throw ClientError.noToken
        }
        let fd = try open(path: dir.appendingPathComponent("core.sock").path, timeoutSeconds: timeoutSeconds)
        let client = CoreClient(fd: fd, actor: actor)
        try client.send(Hello(token: Array(token), schemaVersion: schemaMajor).encode())
        let ack = try Response.decode(try client.receive())
        guard ack.status == "OK" else {
            client.close()
            throw ClientError.refused(status: ack.status, message: ack.message)
        }
        return client
    }

    /// One request and its answer. `key` is the idempotency key effectful methods need.
    public func call(_ method: String, payload: [UInt8] = [], key: String = "", deadlineMs: UInt64 = 10_000) throws -> Response {
        let now = UInt64(Date().timeIntervalSince1970 * 1000)
        let request = Request(requestId: UUID().uuidString.lowercased(), schemaVersion: Self.schemaMajor, actorId: actor,
                              deadlineUnixMs: now + deadlineMs, idempotencyKey: key, method: method, payload: payload)
        try send(request.encode())
        return try Response.decode(try receive())
    }

    /// `ping` answers "pong" while the core is alive.
    public func ping() throws -> Bool {
        let r = try call("ping")
        return r.status == "OK" && r.payload == Array("pong".utf8)
    }

    /// The core's whole picture right now (`get.snapshot`), as the interface's view.
    public func snapshot() throws -> CoreView {
        let r = try call("get.snapshot")
        guard r.status == "OK" else { throw ClientError.refused(status: r.status, message: r.message) }
        return CoreView(snapshot: try JSONDecoder().decode(Snapshot.self, from: Data(r.payload)))
    }

    /// Start the event stream after `cursor` (`events.subscribe`). From then on this connection only
    /// receives frames: use a second client for calls.
    public func subscribe(after cursor: Int) throws {
        let now = UInt64(Date().timeIntervalSince1970 * 1000)
        let request = Request(requestId: "sub", schemaVersion: Self.schemaMajor, actorId: actor,
                              deadlineUnixMs: now + 86_400_000, idempotencyKey: "", method: "events.subscribe",
                              payload: Array(String(cursor).utf8))
        try send(request.encode())
    }

    /// The next frame of an open stream. The core sends an empty frame every two seconds when idle, so a
    /// read that times out means the core is gone.
    public func nextFrame() throws -> StreamFrame {
        let r = try Response.decode(try receive())
        if r.status == "OK" && r.message == "end" { return .end }
        guard r.status == "OK" else { return .refused(r.status) }
        return .events(try JSONDecoder().decode(EventFrame.self, from: Data(r.payload)))
    }

    /// Ask the core to end the stream (the socket is closed anyway when the client goes).
    public func cancelStream() throws {
        let now = UInt64(Date().timeIntervalSince1970 * 1000)
        let request = Request(requestId: "cancel", schemaVersion: Self.schemaMajor, actorId: actor,
                              deadlineUnixMs: now + 5_000, idempotencyKey: "", method: "stream.cancel", payload: [])
        try send(request.encode())
    }

    // MARK: sockets

    private static func open(path: String, timeoutSeconds: Int) throws -> Int32 {
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8)
        // sun_path is 104 bytes on macOS, including the final zero.
        guard bytes.count < MemoryLayout.size(ofValue: addr.sun_path) else { throw ClientError.pathTooLong }
        withUnsafeMutableBytes(of: &addr.sun_path) { raw in
            for (i, b) in bytes.enumerated() { raw[i] = b }
            raw[bytes.count] = 0
        }
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw ClientError.notReachable }
        // A write to a core that has gone must be an error, not a signal that ends the app.
        var noSigPipe: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &noSigPipe, socklen_t(MemoryLayout<Int32>.size))
        var timeout = timeval(tv_sec: timeoutSeconds, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))
        setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))
        let rc = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard rc == 0 else {
            Darwin.close(fd)
            throw ClientError.notReachable
        }
        return fd
    }

    private func send(_ message: [UInt8]) throws {
        let frame = try Frame.wrap(message)
        var sent = 0
        while sent < frame.count {
            let n = frame[sent...].withUnsafeBytes { Darwin.write(fd, $0.baseAddress, $0.count) }
            guard n > 0 else { throw ClientError.connectionLost }
            sent += n
        }
    }

    private func receive() throws -> [UInt8] {
        let length = try Frame.length(header: try readExactly(4))
        return try readExactly(length)
    }

    private func readExactly(_ count: Int) throws -> [UInt8] {
        var out = [UInt8](repeating: 0, count: count)
        var got = 0
        while got < count {
            let n = out.withUnsafeMutableBytes { Darwin.read(fd, $0.baseAddress! + got, count - got) }
            guard n > 0 else { throw ClientError.connectionLost }
            got += n
        }
        return out
    }
}
