import XCTest
@testable import JarvisKit

final class EnvelopeTests: XCTestCase {
    private func golden() throws -> [UInt8] {
        // protocols/envelope.v1.golden.hex is pinned by the Rust test `test_communication_003_wire_format_matches_golden`.
        let url = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("protocols/envelope.v1.golden.hex")
        let hex = try String(contentsOf: url, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)
        return stride(from: 0, to: hex.count, by: 2).map {
            let a = hex.index(hex.startIndex, offsetBy: $0)
            return UInt8(hex[a..<hex.index(a, offsetBy: 2)], radix: 16)!
        }
    }

    private var demo: Request {
        Request(requestId: "req-demo", schemaVersion: 1, actorId: "owner", deadlineUnixMs: 1_893_456_000_000,
                idempotencyKey: "demo-1", method: "task.create", payload: Array("hi".utf8))
    }

    func testTheRequestEncodesToTheSameBytesAsTheRustCore() throws {
        XCTAssertEqual(demo.encode(), try golden())
    }

    func testTheGoldenBytesDecodeBackToTheSameRequest() throws {
        XCTAssertEqual(try Request.decode(try golden()), demo)
    }

    func testDefaultValuesAreLeftOutAsProto3Does() {
        XCTAssertEqual(Request().encode(), [])
        XCTAssertEqual(Hello(token: [], schemaVersion: 0).encode(), [])
        XCTAssertEqual(Hello(token: [1, 2], schemaVersion: 1).encode(), [0x0a, 0x02, 0x01, 0x02, 0x10, 0x01])
    }

    func testAResponseRoundTripsAndUnknownFieldsAreSkipped() throws {
        let r = Response(requestId: "a", status: "OK", retryable: true, traceId: "t", message: "m", payload: [9, 8])
        XCTAssertEqual(try Response.decode(r.encode()), r)
        // A newer core adds field 15 (a varint) and field 16 (bytes): this client must still read the rest.
        let extra: [UInt8] = [0x78, 0x05, 0x82, 0x01, 0x01, 0x7f]
        XCTAssertEqual(try Response.decode(r.encode() + extra), r)
    }

    func testBrokenInputIsRefusedNotGuessed() {
        XCTAssertThrowsError(try Response.decode([0x12, 0x05, 0x41])) { XCTAssertEqual($0 as? WireError, .truncated) }
        XCTAssertThrowsError(try Response.decode([0x0d, 0x00, 0x00, 0x00, 0x00])) { XCTAssertEqual($0 as? WireError, .badWireType) }
        XCTAssertThrowsError(try Response.decode([0x12, 0x01, 0xff])) { XCTAssertEqual($0 as? WireError, .notText) }
    }

    func testFramesCarryAFourByteBigEndianLengthAndAreBounded() throws {
        XCTAssertEqual(try Frame.wrap([1, 2, 3]), [0, 0, 0, 3, 1, 2, 3])
        XCTAssertEqual(try Frame.length(header: [0, 0, 1, 0]), 256)
        XCTAssertThrowsError(try Frame.length(header: [0, 0x10, 0, 1])) { XCTAssertEqual($0 as? WireError, .frameTooLarge) }
        XCTAssertThrowsError(try Frame.wrap([UInt8](repeating: 0, count: maxFrame + 1))) { XCTAssertEqual($0 as? WireError, .frameTooLarge) }
    }
}
