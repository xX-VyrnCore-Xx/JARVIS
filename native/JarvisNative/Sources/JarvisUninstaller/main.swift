import AppKit
import Foundation
import JarvisNative

private enum UninstallError: LocalizedError {
    case missingDaemon
    case serviceFailed(String)

    var errorDescription: String? {
        switch self {
        case .missingDaemon:
            "The JARVIS background service is installed, but its app bundle could not be found. Reinstall JARVIS, then run this uninstaller again."
        case .serviceFailed(let output):
            output.isEmpty ? "The JARVIS background service could not be removed." : output
        }
    }
}

@main
struct JarvisUninstaller {
    @MainActor
    static func main() async {
        let application = NSApplication.shared
        application.setActivationPolicy(.accessory)
        application.activate(ignoringOtherApps: true)

        let targets = UninstallTargets(home: FileManager.default.homeDirectoryForCurrentUser)
        let deleteData = confirmUninstall()
        guard let deleteData else { return }

        do {
            try await uninstall(targets: targets, deleteData: deleteData)
            showMessage("JARVIS was moved to the Trash. You can empty the Trash when you are ready.")
        } catch {
            showError(error.localizedDescription)
        }
    }

    @MainActor
    private static func confirmUninstall() -> Bool? {
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = "Uninstall JARVIS?"
        alert.informativeText = "The app and its optional background service will be removed. Your settings, projects, local models, and logs are kept unless you choose the option below."
        let removeData = NSButton(
            checkboxWithTitle: "Also move JARVIS settings, projects, models, and logs to the Trash",
            target: nil,
            action: nil
        )
        removeData.state = .off
        alert.accessoryView = removeData
        alert.addButton(withTitle: "Uninstall")
        alert.addButton(withTitle: "Cancel")
        guard alert.runModal() == .alertFirstButtonReturn else { return nil }
        return removeData.state == .on
    }

    private static func uninstall(targets: UninstallTargets, deleteData: Bool) async throws {
        let fileManager = FileManager.default
        let installedApps = targets.applications.filter { fileManager.fileExists(atPath: $0.path) }

        if !installedApps.isEmpty {
            guard let app = installedApps.first else { throw UninstallError.missingDaemon }
            try removeBackgroundService(from: app, agent: targets.launchAgent)
        } else if fileManager.fileExists(atPath: targets.launchAgent.path) {
            throw UninstallError.missingDaemon
        }

        for runningApp in NSRunningApplication.runningApplications(withBundleIdentifier: "app.jarvis.desktop") {
            runningApp.terminate()
            let deadline = Date().addingTimeInterval(5)
            while !runningApp.isTerminated && Date() < deadline {
                try await Task.sleep(for: .milliseconds(100))
            }
            if !runningApp.isTerminated {
                runningApp.forceTerminate()
                try await Task.sleep(for: .milliseconds(500))
            }
            guard runningApp.isTerminated else {
                throw UninstallError.serviceFailed("JARVIS is still running. Quit it and try uninstalling again.")
            }
        }

        var items = installedApps
        if deleteData {
            items += targets.userData.filter { fileManager.fileExists(atPath: $0.path) }
        }
        guard !items.isEmpty else {
            throw UninstallError.serviceFailed("No installed JARVIS app or data was found.")
        }
        try await moveToTrash(items)
    }

    private static func removeBackgroundService(from app: URL, agent: URL) throws {
        let daemon = app.appendingPathComponent("Contents/MacOS/jarvisd")
        guard FileManager.default.isExecutableFile(atPath: daemon.path) else {
            throw UninstallError.missingDaemon
        }

        let process = Process()
        process.executableURL = daemon
        process.arguments = ["service", "uninstall", "--label", "dev.jarvis.core", "--yes"]
        let output = Pipe()
        process.standardOutput = output
        process.standardError = output
        try process.run()
        process.waitUntilExit()
        let message = String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard process.terminationStatus == 0, !FileManager.default.fileExists(atPath: agent.path) else {
            throw UninstallError.serviceFailed(message)
        }
    }

    private static func moveToTrash(_ urls: [URL]) async throws {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            NSWorkspace.shared.recycle(urls) { _, error in
                if let error {
                    continuation.resume(throwing: error)
                } else {
                    continuation.resume()
                }
            }
        }
    }

    @MainActor
    private static func showMessage(_ text: String) {
        let alert = NSAlert()
        alert.messageText = "JARVIS uninstalled"
        alert.informativeText = text
        alert.runModal()
    }

    @MainActor
    private static func showError(_ text: String) {
        let alert = NSAlert()
        alert.alertStyle = .critical
        alert.messageText = "JARVIS could not be fully uninstalled"
        alert.informativeText = text
        alert.runModal()
    }
}
