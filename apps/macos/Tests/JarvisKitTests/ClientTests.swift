import XCTest
@testable import JarvisKit

/// A stand-in core: a real Unix socket that speaks the same frames, so the client is tested over a real socket.
private final class FakeCore {
    let dir: URL
    private let listener: Int32
    private(set) var seen: [Request] = []
    private let accept: Bool

    init(accept: Bool = true) throws {
        self.accept = accept
        // The socket path must stay under 104 bytes: a short folder directly in /tmp.
        dir = URL(fileURLWithPath: "/tmp/jk-\(getpid())-\(UInt32.random(in: 0..<UInt32.max))")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        try Data([1, 2, 3, 4]).write(to: dir.appendingPathComponent("token"))
        listener = socket(AF_UNIX, SOCK_STREAM, 0)
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let path = Array(dir.appendingPathComponent("core.sock").path.utf8)
        withUnsafeMutableBytes(of: &addr.sun_path) { raw in
            for (i, b) in path.enumerated() { raw[i] = b }
            raw[path.count] = 0
        }
        let bound = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(listener, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        XCTAssertEqual(bound, 0)
        XCTAssertEqual(listen(listener, 1), 0)
    }

    deinit {
        Darwin.close(listener)
        try? FileManager.default.removeItem(at: dir)
    }

    private func readExactly(_ fd: Int32, _ n: Int) -> [UInt8] {
        var out = [UInt8](repeating: 0, count: n), got = 0
        while got < n {
            let r = out.withUnsafeMutableBytes { Darwin.read(fd, $0.baseAddress! + got, n - got) }
            if r <= 0 { return [] }
            got += r
        }
        return out
    }

    private func write(_ fd: Int32, _ message: [UInt8]) {
        let frame = try! Frame.wrap(message)
        _ = frame.withUnsafeBytes { Darwin.write(fd, $0.baseAddress, $0.count) }
    }

    /// Serve one connection: check the Hello, answer it, then echo each request's payload back.
    func serveOnce(requests: Int) -> Thread {
        let t = Thread { [self] in
            let fd = Darwin.accept(listener, nil, nil)
            defer { Darwin.close(fd) }
            let helloLen = (try? Frame.length(header: readExactly(fd, 4))) ?? 0
            let hello = readExactly(fd, helloLen)
            guard hello == Hello(token: [1, 2, 3, 4], schemaVersion: 1).encode() else {
                write(fd, Response(status: "PERMISSION_DENIED", message: "bad token").encode())
                return
            }
            guard accept else {
                write(fd, Response(status: "PERMISSION_DENIED", message: "not now").encode())
                return
            }
            write(fd, Response(status: "OK").encode())
            for _ in 0..<requests {
                let n = (try? Frame.length(header: readExactly(fd, 4))) ?? 0
                guard let r = try? Request.decode(readExactly(fd, n)) else { return }
                seen.append(r)
                write(fd, Response(requestId: r.requestId, status: "OK", traceId: "t1", payload: r.payload).encode())
            }
        }
        t.start()
        return t
    }
}

final class ClientTests: XCTestCase {
    func testHandshakeThenARequestGetsItsAnswerOverARealSocket() throws {
        let core = try FakeCore()
        _ = core.serveOnce(requests: 1)
        let client = try CoreClient.connect(dir: core.dir, actor: "owner")
        let r = try client.call("get.snapshot", payload: Array("hi".utf8), key: "k1")
        XCTAssertEqual(r.status, "OK")
        XCTAssertEqual(r.payload, Array("hi".utf8))
        XCTAssertEqual(r.traceId, "t1")
        client.close()
    }

    func testTheRequestCarriesTheActorTheSchemaAndAFutureDeadline() throws {
        let core = try FakeCore()
        let t = core.serveOnce(requests: 1)
        let client = try CoreClient.connect(dir: core.dir, actor: "owner")
        let before = UInt64(Date().timeIntervalSince1970 * 1000)
        _ = try client.call("ping", key: "idem")
        while !t.isFinished && core.seen.isEmpty { usleep(10_000) }
        let seen = try XCTUnwrap(core.seen.first)
        XCTAssertEqual(seen.actorId, "owner")
        XCTAssertEqual(seen.schemaVersion, 1)
        XCTAssertEqual(seen.method, "ping")
        XCTAssertEqual(seen.idempotencyKey, "idem")
        XCTAssertGreaterThan(seen.deadlineUnixMs, before)
        XCTAssertFalse(seen.requestId.isEmpty)
    }

    func testARefusedHandshakeIsAnErrorWithTheCoresStatus() throws {
        let core = try FakeCore(accept: false)
        _ = core.serveOnce(requests: 0)
        XCTAssertThrowsError(try CoreClient.connect(dir: core.dir, actor: "owner")) {
            XCTAssertEqual($0 as? ClientError, .refused(status: "PERMISSION_DENIED", message: "not now"))
        }
    }

    func testMissingTokenOrNoCoreAreTypedErrorsNotCrashes() throws {
        let empty = URL(fileURLWithPath: "/tmp/jk-empty-\(getpid())")
        try FileManager.default.createDirectory(at: empty, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: empty) }
        XCTAssertThrowsError(try CoreClient.connect(dir: empty, actor: "owner")) { XCTAssertEqual($0 as? ClientError, .noToken) }
        try Data([9]).write(to: empty.appendingPathComponent("token"))
        XCTAssertThrowsError(try CoreClient.connect(dir: empty, actor: "owner")) { XCTAssertEqual($0 as? ClientError, .notReachable) }
        let long = URL(fileURLWithPath: "/tmp/" + String(repeating: "a", count: 120))
        try? FileManager.default.createDirectory(at: long, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: long) }
        try Data([9]).write(to: long.appendingPathComponent("token"))
        XCTAssertThrowsError(try CoreClient.connect(dir: long, actor: "owner")) { XCTAssertEqual($0 as? ClientError, .pathTooLong) }
    }
}
