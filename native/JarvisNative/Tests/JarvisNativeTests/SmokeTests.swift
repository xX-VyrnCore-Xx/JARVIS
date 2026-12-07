import XCTest
@testable import JarvisNative

final class SmokeTests: XCTestCase {
    func testTechStack001SwiftToolchain() {
        XCTAssertEqual(ping(), "pong")
    }

    func testUninstallerTargetsOnlyJarvisUserPaths() {
        let home = URL(fileURLWithPath: "/tmp/jarvis-uninstaller-test", isDirectory: true)
        let applications = URL(fileURLWithPath: "/tmp/jarvis-applications", isDirectory: true)
        let targets = UninstallTargets(home: home, applicationsDirectory: applications)

        XCTAssertEqual(targets.applications, [
            applications.appendingPathComponent("JARVIS.app", isDirectory: true),
            home.appendingPathComponent("Applications/JARVIS.app", isDirectory: true),
        ])
        XCTAssertEqual(targets.userData, [
            home.appendingPathComponent("Library/Application Support/JARVIS", isDirectory: true),
            home.appendingPathComponent("Library/Logs/JARVIS", isDirectory: true),
        ])
        XCTAssertEqual(targets.launchAgent, home.appendingPathComponent("Library/LaunchAgents/dev.jarvis.core.plist"))
    }
}
