import SwiftUI
import AppKit
import JarvisKit

/// A reply drawn from the fixed set of blocks `SafeMarkdown` produces. Text is text: nothing here runs, opens or
/// follows anything, and a code block only offers to copy its words to the clipboard.
public struct MarkdownView: View {
    private let blocks: [MdBlock]

    public init(_ text: String) { blocks = SafeMarkdown.blocks(text) }

    public var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { _, block in
                view(for: block)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .textSelection(.enabled)
    }

    @ViewBuilder private func view(for block: MdBlock) -> some View {
        switch block {
        case .heading(let level, let text):
            Text(SafeMarkdown.inline(text))
                .font(level <= 1 ? Font.title2.bold() : (level == 2 ? Font.title3.bold() : Font.headline))
                .foregroundStyle(Theme.text)
        case .paragraph(let text):
            Text(SafeMarkdown.inline(text)).foregroundStyle(Theme.text)
        case .bullets(let items):
            VStack(alignment: .leading, spacing: 3) {
                ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Text("•").foregroundStyle(Theme.accent)
                        Text(SafeMarkdown.inline(item)).foregroundStyle(Theme.text)
                    }
                }
            }
        case .numbered(let items):
            VStack(alignment: .leading, spacing: 3) {
                ForEach(Array(items.enumerated()), id: \.offset) { n, item in
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Text("\(n + 1).").foregroundStyle(Theme.accent).monospacedDigit()
                        Text(SafeMarkdown.inline(item)).foregroundStyle(Theme.text)
                    }
                }
            }
        case .code(let lang, let text):
            CodeBlockView(lang: lang, text: text)
        case .table(let header, let rows):
            Grid(alignment: .leading, horizontalSpacing: 14, verticalSpacing: 4) {
                GridRow {
                    ForEach(Array(header.enumerated()), id: \.offset) { _, h in
                        Text(SafeMarkdown.inline(h)).bold().foregroundStyle(Theme.text)
                    }
                }
                Divider()
                ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                    GridRow {
                        ForEach(Array(row.enumerated()), id: \.offset) { _, cell in
                            Text(SafeMarkdown.inline(cell)).foregroundStyle(Theme.text)
                        }
                    }
                }
            }
            .padding(8)
            .background(Theme.raised, in: RoundedRectangle(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).stroke(Theme.border))
        case .quote(let text):
            HStack(spacing: 8) {
                Rectangle().fill(Theme.accent).frame(width: 3)
                Text(SafeMarkdown.inline(text)).foregroundStyle(Theme.muted)
            }
        }
    }
}

private struct CodeBlockView: View {
    let lang: String
    let text: String
    @State private var copied = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text(lang.isEmpty ? "code" : lang).font(.caption).foregroundStyle(Theme.muted)
                Spacer()
                Button(copied ? "Copied" : "Copy") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(text, forType: .string)
                    copied = true
                }
                .buttonStyle(.plain).font(.caption).foregroundStyle(Theme.accent)
                .accessibilityLabel("Copy code")
            }
            .padding(.horizontal, 10).padding(.vertical, 5)
            Divider()
            ScrollView(.horizontal) {
                Text(text).font(.system(.callout, design: .monospaced)).foregroundStyle(Theme.text)
                    .padding(10).fixedSize(horizontal: true, vertical: false)
            }
        }
        .background(Theme.raised, in: RoundedRectangle(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).stroke(Theme.border))
    }
}
