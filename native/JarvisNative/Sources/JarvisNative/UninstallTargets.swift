import Foundation

public struct UninstallTargets: Equatable, Sendable {
    public let applications: [URL]
    public let support: URL
    public let logs: URL
    public let launchAgent: URL

    public var userData: [URL] { [support, logs] }

    public init(home: URL, applicationsDirectory: URL = URL(fileURLWithPath: "/Applications", isDirectory: true)) {
        applications = [
            applicationsDirectory.appendingPathComponent("JARVIS.app", isDirectory: true),
            home.appendingPathComponent("Applications/JARVIS.app", isDirectory: true),
        ]
        support = home.appendingPathComponent("Library/Application Support/JARVIS", isDirectory: true)
        logs = home.appendingPathComponent("Library/Logs/JARVIS", isDirectory: true)
        launchAgent = home.appendingPathComponent("Library/LaunchAgents/dev.jarvis.core.plist")
    }
}
