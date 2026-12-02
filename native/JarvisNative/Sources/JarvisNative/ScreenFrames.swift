import Foundation

// The frame format and the privacy filter of the screen helper. The Rust core checks every frame again
// whatever this code did; this is the first line, so that a secret never even leaves the helper.

public struct ScreenElement: Equatable {
    public var role: String
    public var value: String
    public init(role: String, value: String) { self.role = role; self.value = value }
}

/// Roles whose value is never passed on.
public let secretRoles: Set<String> = ["AXSecureTextField", "AXPasswordField"]

/// An application identifier against a pattern that may end in `*`, ignoring case.
public func appMatches(_ pattern: String, _ app: String) -> Bool {
    let p = pattern.lowercased(), a = app.lowercased()
    if p.hasSuffix("*") { return a.hasPrefix(String(p.dropLast())) }
    return p == a
}

public func appDenied(_ app: String, _ patterns: [String]) -> Bool {
    patterns.contains { appMatches($0, app) }
}

/// Secure fields lose their value; nothing else is changed here.
public func blankSecret(_ elements: [ScreenElement]) -> [ScreenElement] {
    elements.map { secretRoles.contains($0.role) ? ScreenElement(role: $0.role, value: "") : $0 }
}

private func le<T: FixedWidthInteger>(_ v: T) -> [UInt8] {
    withUnsafeBytes(of: v.littleEndian) { Array($0) }
}

/// `JSF1` | seq u64 | time u64 | kind u8 (1 text) | app len u16 | app | title len u16 | title | body len u32 | body,
/// little endian; the body of a text frame is a JSON array of {role, value}.
public func encodeTextFrame(seq: UInt64, tMs: UInt64, app: String, title: String, elements: [ScreenElement]) -> [UInt8] {
    let list = elements.map { ["role": $0.role, "value": $0.value] }
    let body = (try? JSONSerialization.data(withJSONObject: list, options: [])) ?? Data("[]".utf8)
    let a = Array(app.utf8.prefix(256)), t = Array(title.utf8.prefix(512))
    var o: [UInt8] = Array("JSF1".utf8)
    o += le(seq) + le(tMs) + [1] + le(UInt16(a.count)) + a + le(UInt16(t.count)) + t + le(UInt32(body.count)) + Array(body)
    return o
}

/// The frame as the helper writes it to its output: a 4-byte little-endian length, then the frame.
public func framed(_ frame: [UInt8]) -> [UInt8] { le(UInt32(frame.count)) + frame }
