import XCTest
@testable import JarvisKit

final class LauncherTests: XCTestCase {
    private let support = URL(fileURLWithPath: "/Users/o/Library/Application Support/JARVIS")

    func testTheSupportFolderIsTheOneTheWindowsShellUsesOnAMac() {
        XCTAssertEqual(CoreLauncher.supportDir(home: URL(fileURLWithPath: "/Users/o")).path, support.path)
    }

    func testTheCoreEndsWithTheApp() {
        let a = CoreLauncher.arguments(support: support, worker: URL(fileURLWithPath: "/App/jarvis-worker"), fileExists: { _ in false })
        XCTAssertEqual(a, ["--data", support.path + "/data", "--ipc", support.path + "/ipc", "--worker", "/App/jarvis-worker", "--exit-with-parent"])
    }

    func testTheOwnersSettingsArePassedOnlyWhenTheyExist() {
        let only = support.path + "/config/default.toml"
        let a = CoreLauncher.arguments(support: support, worker: URL(fileURLWithPath: "/w"), fileExists: { $0 == only })
        XCTAssertEqual(Array(a.suffix(2)), ["--config", only])
        XCTAssertFalse(a.contains("--providers"))
    }

    func testTheBundledCoreNeedsBothPrograms() {
        let exe = URL(fileURLWithPath: "/A/JARVIS.app/Contents/MacOS/JARVIS")
        XCTAssertNil(CoreLauncher.bundled(executable: exe, fileExists: { $0.hasSuffix("jarvisd") }))
        let ok = CoreLauncher.bundled(executable: exe, fileExists: { _ in true })
        XCTAssertEqual(ok?.daemon.path, "/A/JARVIS.app/Contents/MacOS/jarvisd")
        XCTAssertEqual(ok?.worker.path, "/A/JARVIS.app/Contents/MacOS/jarvis-worker")
    }
}
