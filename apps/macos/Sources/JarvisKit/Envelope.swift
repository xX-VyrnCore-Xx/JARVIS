import Foundation

/// The largest frame the core accepts (`MAX_FRAME` in `jarvis-ipc`).
public let maxFrame = 1 << 20

public struct Hello: Equatable {
    public var token: [UInt8]
    public var schemaVersion: UInt32
    public init(token: [UInt8], schemaVersion: UInt32) {
        self.token = token
        self.schemaVersion = schemaVersion
    }

    public func encode() -> [UInt8] {
        var w = Writer()
        w.data(1, token)
        w.uint(2, UInt64(schemaVersion))
        return w.bytes
    }
}

public struct Request: Equatable {
    public var requestId = ""
    public var schemaVersion: UInt32 = 0
    public var actorId = ""
    public var deadlineUnixMs: UInt64 = 0
    public var idempotencyKey = ""
    public var method = ""
    public var payload: [UInt8] = []

    public init(requestId: String = "", schemaVersion: UInt32 = 0, actorId: String = "", deadlineUnixMs: UInt64 = 0,
                idempotencyKey: String = "", method: String = "", payload: [UInt8] = []) {
        self.requestId = requestId
        self.schemaVersion = schemaVersion
        self.actorId = actorId
        self.deadlineUnixMs = deadlineUnixMs
        self.idempotencyKey = idempotencyKey
        self.method = method
        self.payload = payload
    }

    public func encode() -> [UInt8] {
        var w = Writer()
        w.string(1, requestId)
        w.uint(2, UInt64(schemaVersion))
        w.string(3, actorId)
        w.uint(4, deadlineUnixMs)
        w.string(5, idempotencyKey)
        w.string(6, method)
        w.data(7, payload)
        return w.bytes
    }

    public static func decode(_ b: [UInt8]) throws -> Request {
        var r = Reader(b), q = Request()
        while !r.done {
            switch try r.next() {
            case (1, .bytes(let v)): q.requestId = try text(v)
            case (2, .varint(let v)): q.schemaVersion = UInt32(truncatingIfNeeded: v)
            case (3, .bytes(let v)): q.actorId = try text(v)
            case (4, .varint(let v)): q.deadlineUnixMs = v
            case (5, .bytes(let v)): q.idempotencyKey = try text(v)
            case (6, .bytes(let v)): q.method = try text(v)
            case (7, .bytes(let v)): q.payload = v
            default: break
            }
        }
        return q
    }
}

public struct Response: Equatable {
    public var requestId = ""
    public var status = ""
    public var retryable = false
    public var traceId = ""
    public var message = ""
    public var payload: [UInt8] = []

    public init(requestId: String = "", status: String = "", retryable: Bool = false, traceId: String = "",
                message: String = "", payload: [UInt8] = []) {
        self.requestId = requestId
        self.status = status
        self.retryable = retryable
        self.traceId = traceId
        self.message = message
        self.payload = payload
    }

    public func encode() -> [UInt8] {
        var w = Writer()
        w.string(1, requestId)
        w.string(2, status)
        w.bool(3, retryable)
        w.string(4, traceId)
        w.string(5, message)
        w.data(6, payload)
        return w.bytes
    }

    public static func decode(_ b: [UInt8]) throws -> Response {
        var r = Reader(b), p = Response()
        while !r.done {
            switch try r.next() {
            case (1, .bytes(let v)): p.requestId = try text(v)
            case (2, .bytes(let v)): p.status = try text(v)
            case (3, .varint(let v)): p.retryable = v != 0
            case (4, .bytes(let v)): p.traceId = try text(v)
            case (5, .bytes(let v)): p.message = try text(v)
            case (6, .bytes(let v)): p.payload = v
            default: break
            }
        }
        return p
    }
}

/// One frame on the socket: a 4-byte big-endian length, then the message.
public enum Frame {
    public static func wrap(_ message: [UInt8]) throws -> [UInt8] {
        guard message.count <= maxFrame else { throw WireError.frameTooLarge }
        let n = UInt32(message.count)
        return [UInt8(n >> 24), UInt8((n >> 16) & 0xff), UInt8((n >> 8) & 0xff), UInt8(n & 0xff)] + message
    }

    /// The length a frame header announces; refused above `maxFrame` before anything is read.
    public static func length(header: [UInt8]) throws -> Int {
        guard header.count == 4 else { throw WireError.truncated }
        let n = header.reduce(0) { $0 << 8 | Int($1) }
        guard n <= maxFrame else { throw WireError.frameTooLarge }
        return n
    }
}
