import Foundation

/// A reply as blocks the window can draw (REQ-UX-002, same rules as the Windows renderer): headings, paragraphs,
/// lists, code, tables and quotes. Nothing is ever interpreted as markup beyond this fixed set: HTML stays as
/// the characters it is made of, and links are shown as text, never followed.
public enum MdBlock: Equatable {
    case heading(Int, String)
    case paragraph(String)
    case bullets([String])
    case numbered([String])
    case code(lang: String, text: String)
    case table(header: [String], rows: [[String]])
    case quote(String)
}

public enum SafeMarkdown {
    /// More than this is not parsed (a reply is far shorter; this keeps a window from being stalled).
    public static let maxChars = 64 * 1024

    public static func blocks(_ source: String) -> [MdBlock] {
        let text = String(source.prefix(maxChars)).replacingOccurrences(of: "\r\n", with: "\n")
        let lines = text.components(separatedBy: "\n")
        var out: [MdBlock] = []
        var para: [String] = []
        var i = 0

        func flush() {
            if !para.isEmpty { out.append(.paragraph(para.joined(separator: "\n"))); para = [] }
        }

        while i < lines.count {
            let line = lines[i]
            let t = line.trimmingCharacters(in: .whitespaces)
            if t.hasPrefix("```") {
                flush()
                let lang = String(t.dropFirst(3)).trimmingCharacters(in: .whitespaces)
                var body: [String] = []
                i += 1
                while i < lines.count, !lines[i].trimmingCharacters(in: .whitespaces).hasPrefix("```") {
                    body.append(lines[i]); i += 1
                }
                i += 1 // the closing fence (or the end)
                out.append(.code(lang: String(lang.prefix(24)), text: body.joined(separator: "\n")))
                continue
            }
            if t.isEmpty { flush(); i += 1; continue }
            if let h = heading(t) { flush(); out.append(h); i += 1; continue }
            if t.contains("|"), i + 1 < lines.count, isSeparator(lines[i + 1]) {
                flush()
                let header = cells(t)
                var rows: [[String]] = []
                i += 2
                while i < lines.count, lines[i].contains("|"), !lines[i].trimmingCharacters(in: .whitespaces).isEmpty {
                    rows.append(cells(lines[i])); i += 1
                }
                out.append(.table(header: header, rows: rows))
                continue
            }
            if bulletText(t) != nil {
                flush()
                var items: [String] = []
                while i < lines.count, let b = bulletText(lines[i].trimmingCharacters(in: .whitespaces)) { items.append(b); i += 1 }
                out.append(.bullets(items))
                continue
            }
            if numberedText(t) != nil {
                flush()
                var items: [String] = []
                while i < lines.count, let n = numberedText(lines[i].trimmingCharacters(in: .whitespaces)) { items.append(n); i += 1 }
                out.append(.numbered(items))
                continue
            }
            if t.hasPrefix(">") {
                flush()
                var q: [String] = []
                while i < lines.count, lines[i].trimmingCharacters(in: .whitespaces).hasPrefix(">") {
                    q.append(String(lines[i].trimmingCharacters(in: .whitespaces).dropFirst()).trimmingCharacters(in: .whitespaces)); i += 1
                }
                out.append(.quote(q.joined(separator: "\n")))
                continue
            }
            para.append(t)
            i += 1
        }
        flush()
        return out
    }

    private static func heading(_ t: String) -> MdBlock? {
        var n = 0
        for c in t { if c == "#" { n += 1 } else { break } }
        guard n >= 1, n <= 6, t.count > n else { return nil }
        let rest = t.dropFirst(n)
        guard rest.first == " " else { return nil }
        return .heading(n, rest.trimmingCharacters(in: .whitespaces))
    }

    private static func bulletText(_ t: String) -> String? {
        for m in ["- ", "* ", "• ", "+ "] where t.hasPrefix(m) { return String(t.dropFirst(2)).trimmingCharacters(in: .whitespaces) }
        return nil
    }

    private static func numberedText(_ t: String) -> String? {
        let digits = t.prefix(while: { $0.isNumber && $0.isASCII })
        guard !digits.isEmpty, digits.count <= 3 else { return nil }
        let rest = t.dropFirst(digits.count)
        guard let sep = rest.first, sep == "." || sep == ")", rest.dropFirst().first == " " else { return nil }
        return rest.dropFirst(2).trimmingCharacters(in: .whitespaces)
    }

    private static func isSeparator(_ line: String) -> Bool {
        let t = line.trimmingCharacters(in: .whitespaces)
        guard t.contains("-"), t.contains("|") || t.hasPrefix("-") else { return false }
        return t.allSatisfy { "|-: ".contains($0) }
    }

    private static func cells(_ line: String) -> [String] {
        var t = line.trimmingCharacters(in: .whitespaces)
        if t.hasPrefix("|") { t.removeFirst() }
        if t.hasSuffix("|") { t.removeLast() }
        return t.components(separatedBy: "|").map { $0.trimmingCharacters(in: .whitespaces) }
    }

    /// Bold, italic, inline code and strike-through from the text of one block, as styled text. Link targets are
    /// dropped: the words stay, the link does not work (a reply is content, never a way to navigate).
    public static func inline(_ text: String) -> AttributedString {
        let options = AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace)
        guard var a = try? AttributedString(markdown: text, options: options) else { return AttributedString(text) }
        let linked = a.runs.filter { $0.link != nil }.map { $0.range }
        for r in linked { a[r].link = nil }
        return a
    }
}
