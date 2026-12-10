import XCTest
@testable import JarvisKit

final class AppearanceTests: XCTestCase {
    func testContrastIsComputedTheWCAGWay() {
        XCTAssertEqual(Palette.contrast("#000000", "#ffffff"), 21, accuracy: 0.001)
        XCTAssertEqual(Palette.contrast("#ffffff", "#ffffff"), 1, accuracy: 0.001)
        XCTAssertEqual(Palette.contrast("#777777", "#ffffff"), 4.48, accuracy: 0.01)
    }

    func testEveryThemeIsReadable() {
        for t in ThemeName.allCases {
            let p = Palette.of(t)
            XCTAssertGreaterThanOrEqual(Palette.contrast(p.text, p.bg), 7, "\(t) text on background")
            XCTAssertGreaterThanOrEqual(Palette.contrast(p.muted, p.bg), 4.5, "\(t) muted on background")
            XCTAssertGreaterThanOrEqual(Palette.contrast(p.onAccent, p.accent), 4.5, "\(t) label on accent")
            for hex in [p.bg, p.surface, p.raised, p.text, p.muted, p.accent, p.onAccent, p.danger, p.warn, p.ok, p.border, p.focus] {
                XCTAssertNotNil(Palette.rgb(hex), "\(t) \(hex)")
            }
        }
        XCTAssertEqual(Palette.rgb("nonsense")?.0, nil)
    }

    func testAStoredChoiceIsReadAndABadOneIsTheDefault() {
        XCTAssertEqual(AppearancePrefs.parse(Data(#"{"theme":"light","followSystem":true}"#.utf8)), AppearancePrefs(theme: .light, followSystem: true))
        XCTAssertEqual(AppearancePrefs.parse(Data(#"{"theme":"neon"}"#.utf8)), AppearancePrefs())
        XCTAssertEqual(AppearancePrefs.parse(Data("not json".utf8)), AppearancePrefs())
        XCTAssertEqual(AppearancePrefs.parse(nil), AppearancePrefs())
    }

    func testFollowingTheSystemPicksLightOrDarkButKeepsTheChoice() {
        let p = AppearancePrefs(theme: .contrast, followSystem: true)
        XCTAssertEqual(p.effective(systemLight: true), .light)
        XCTAssertEqual(p.effective(systemLight: false), .dark)
        XCTAssertEqual(AppearancePrefs(theme: .midnight).effective(systemLight: true), .midnight)
    }

    func testTheChoiceIsSavedAndReadBack() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("jarvis-appearance-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        let s = AppearanceStore(supportDir: dir)
        XCTAssertEqual(s.load(), AppearancePrefs(), "nothing saved yet")
        try s.save(AppearancePrefs(theme: .midnight, followSystem: false))
        XCTAssertEqual(s.load().theme, .midnight)
    }
}
