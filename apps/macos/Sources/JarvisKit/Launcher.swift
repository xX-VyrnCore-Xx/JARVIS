import Foundation

/// How the app starts the core it carries (the same layout as the Windows shell, apps/desktop/src-tauri).
public enum CoreLauncher {
    /// `~/Library/Application Support/JARVIS`.
    public static func supportDir(home: URL) -> URL {
        home.appendingPathComponent("Library/Application Support/JARVIS", isDirectory: true)
    }

    /// The arguments for `jarvisd`. The core ends with the app (`--exit-with-parent`). The owner's own
    /// settings are passed only when the files exist; nothing is created here.
    public static func arguments(support: URL, worker: URL, fileExists: (String) -> Bool = { FileManager.default.fileExists(atPath: $0) }) -> [String] {
        var args = ["--data", support.appendingPathComponent("data").path,
                    "--ipc", support.appendingPathComponent("ipc").path,
                    "--worker", worker.path,
                    "--exit-with-parent"]
        for (flag, file) in [("--config", "default.toml"), ("--providers", "providers.toml")] {
            let p = support.appendingPathComponent("config").appendingPathComponent(file).path
            if fileExists(p) { args += [flag, p] }
        }
        return args
    }

    /// `jarvisd` and `jarvis-worker` sit next to the app's own executable, inside the bundle.
    public static func bundled(executable: URL, fileExists: (String) -> Bool = { FileManager.default.fileExists(atPath: $0) }) -> (daemon: URL, worker: URL)? {
        let bin = executable.deletingLastPathComponent()
        let daemon = bin.appendingPathComponent("jarvisd"), worker = bin.appendingPathComponent("jarvis-worker")
        return fileExists(daemon.path) && fileExists(worker.path) ? (daemon, worker) : nil
    }
}
