import Foundation

/// The small part of the Protocol Buffers wire format that the JARVIS envelope uses (varints and
/// length-delimited fields). Hand-written on purpose: no dependency, nothing to trust but this file and
/// the golden bytes in `protocols/envelope.v1.golden.hex`.
public enum WireError: Error, Equatable {
    case truncated
    case badVarint
    case badWireType
    case frameTooLarge
    case notText
}

struct Writer {
    private(set) var bytes: [UInt8] = []

    mutating func varint(_ value: UInt64) {
        var v = value
        while v >= 0x80 {
            bytes.append(UInt8(v & 0x7f) | 0x80)
            v >>= 7
        }
        bytes.append(UInt8(v))
    }

    /// proto3 leaves a field out when it has its default value.
    mutating func string(_ tag: UInt64, _ s: String) {
        guard !s.isEmpty else { return }
        data(tag, Array(s.utf8))
    }

    mutating func data(_ tag: UInt64, _ d: [UInt8]) {
        guard !d.isEmpty else { return }
        varint(tag << 3 | 2)
        varint(UInt64(d.count))
        bytes.append(contentsOf: d)
    }

    mutating func uint(_ tag: UInt64, _ v: UInt64) {
        guard v != 0 else { return }
        varint(tag << 3)
        varint(v)
    }

    mutating func bool(_ tag: UInt64, _ v: Bool) {
        uint(tag, v ? 1 : 0)
    }
}

enum Value {
    case varint(UInt64)
    case bytes([UInt8])
}

struct Reader {
    private let bytes: [UInt8]
    private var at = 0

    init(_ bytes: [UInt8]) { self.bytes = bytes }

    var done: Bool { at >= bytes.count }

    private mutating func varint() throws -> UInt64 {
        var result: UInt64 = 0
        var shift: UInt64 = 0
        while true {
            guard at < bytes.count else { throw WireError.truncated }
            let b = bytes[at]
            at += 1
            guard shift < 64 else { throw WireError.badVarint }
            result |= UInt64(b & 0x7f) << shift
            if b & 0x80 == 0 { return result }
            shift += 7
        }
    }

    /// The next field as (tag, value). Fields this client does not know are still read, so newer cores can
    /// add fields without breaking it.
    mutating func next() throws -> (UInt64, Value) {
        let key = try varint()
        let tag = key >> 3
        switch key & 7 {
        case 0:
            return (tag, .varint(try varint()))
        case 2:
            let n = try varint()
            guard n <= UInt64(bytes.count - at) else { throw WireError.truncated }
            let end = at + Int(n)
            defer { at = end }
            return (tag, .bytes(Array(bytes[at..<end])))
        default:
            throw WireError.badWireType
        }
    }
}

func text(_ b: [UInt8]) throws -> String {
    guard let s = String(bytes: b, encoding: .utf8) else { throw WireError.notText }
    return s
}
