import XCTest
@testable import JarvisKit

final class MarkdownTests: XCTestCase {
    func testTheShapesOfAReplyBecomeBlocks() {
        let text = """
        **Canberra.**

        ## Why
        - one
        - two

        1. first
        2) second

        | | A | B |
        | --- | --- | --- |
        | x | 1 | 2 |

        ```python
        print(1)
        ```
        > careful
        """
        let b = SafeMarkdown.blocks(text)
        XCTAssertEqual(b[0], .paragraph("**Canberra.**"))
        XCTAssertEqual(b[1], .heading(2, "Why"))
        XCTAssertEqual(b[2], .bullets(["one", "two"]))
        XCTAssertEqual(b[3], .numbered(["first", "second"]))
        XCTAssertEqual(b[4], .table(header: ["", "A", "B"], rows: [["x", "1", "2"]]))
        XCTAssertEqual(b[5], .code(lang: "python", text: "print(1)"))
        XCTAssertEqual(b[6], .quote("careful"))
    }

    func testAnUnclosedCodeBlockIsStillACodeBlockAndHtmlStaysText() {
        XCTAssertEqual(SafeMarkdown.blocks("```\nls -la"), [.code(lang: "", text: "ls -la")])
        XCTAssertEqual(SafeMarkdown.blocks("<script>alert(1)</script>"), [.paragraph("<script>alert(1)</script>")])
        XCTAssertEqual(SafeMarkdown.blocks(""), [])
        XCTAssertEqual(SafeMarkdown.blocks("#nospace"), [.paragraph("#nospace")])
    }

    func testALinkKeepsItsWordsButNotItsTarget() {
        let a = SafeMarkdown.inline("see [the docs](https://example.com) and **this**")
        XCTAssertTrue(String(a.characters).contains("the docs"))
        XCTAssertFalse(a.runs.contains { $0.link != nil })
    }

    func testAHugeInputIsBounded() {
        let big = String(repeating: "word ", count: 100_000)
        let b = SafeMarkdown.blocks(big)
        guard case .paragraph(let p)? = b.first else { return XCTFail("paragraph expected") }
        XCTAssertLessThanOrEqual(p.count, SafeMarkdown.maxChars)
    }
}
