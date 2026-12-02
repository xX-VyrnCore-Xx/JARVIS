import XCTest
@testable import JarvisNative

final class ScreenFrameTests: XCTestCase {
    func testSecureFieldsLoseTheirValueAndNothingElseChanges() {
        let out = blankSecret([
            ScreenElement(role: "AXStaticText", value: "hello"),
            ScreenElement(role: "AXSecureTextField", value: "hunter2"),
            ScreenElement(role: "AXPasswordField", value: "x"),
        ])
        XCTAssertEqual(out.map(\.value), ["hello", "", ""])
        XCTAssertEqual(out.map(\.role), ["AXStaticText", "AXSecureTextField", "AXPasswordField"])
    }

    func testApplicationPatternsMatchExactlyOrByPrefixIgnoringCase() {
        XCTAssertTrue(appDenied("com.1Password.1password", ["com.1password.*"]))
        XCTAssertTrue(appDenied("com.apple.loginwindow", ["com.apple.loginwindow"]))
        XCTAssertFalse(appDenied("com.apple.loginwindow2", ["com.apple.loginwindow"]))
        XCTAssertFalse(appDenied("com.example.app", ["com.1password.*", "org.keepassxc.*"]))
    }

    func testTheFrameLayoutIsWhatTheCoreExpects() {
        let f = encodeTextFrame(seq: 3, tMs: 300, app: "a.b", title: "T", elements: [ScreenElement(role: "AXStaticText", value: "hi")])
        XCTAssertEqual(Array(f[0..<4]), Array("JSF1".utf8))
        XCTAssertEqual(Array(f[4..<12]), [3, 0, 0, 0, 0, 0, 0, 0])
        XCTAssertEqual(Array(f[12..<20]), [0x2c, 0x01, 0, 0, 0, 0, 0, 0])
        XCTAssertEqual(f[20], 1)
        XCTAssertEqual(Array(f[21..<23]), [3, 0])
        XCTAssertEqual(String(decoding: f[23..<26], as: UTF8.self), "a.b")
        let body = String(decoding: f.suffix(from: 31), as: UTF8.self)
        XCTAssertTrue(body.contains("\"role\":\"AXStaticText\"") && body.contains("\"value\":\"hi\""), body)
        let framedBytes = framed(f)
        XCTAssertEqual(Array(framedBytes[0..<4]), [UInt8(f.count), 0, 0, 0])
        XCTAssertEqual(framedBytes.count, f.count + 4)
    }
}
