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

    /// The settings the app starts with (ADR-024): written only where the owner has no file of their own, so
    /// a file the owner edited is never touched. They come from `config/app` in this repository, copied into the
    /// app, so the Windows and Mac apps start from the same text. Returns the files it wrote.
    @discardableResult
    public static func installDefaultSettings(from resources: URL, into support: URL, fileManager fm: FileManager = .default) -> [String] {
        let dir = support.appendingPathComponent("config", isDirectory: true)
        guard (try? fm.createDirectory(at: dir, withIntermediateDirectories: true)) != nil else { return [] }
        var wrote: [String] = []
        for name in ["default.toml", "providers.toml"] {
            let target = dir.appendingPathComponent(name)
            let source = resources.appendingPathComponent("config").appendingPathComponent(name)
            if !fm.fileExists(atPath: target.path), fm.fileExists(atPath: source.path), (try? fm.copyItem(at: source, to: target)) != nil {
                wrote.append(name)
            } else if name == "providers.toml", fm.fileExists(atPath: source.path), retiredProviders(at: target),
                      (try? fm.copyItem(at: target, to: dir.appendingPathComponent("providers.toml.bak"))) != nil || fm.fileExists(atPath: dir.appendingPathComponent("providers.toml.bak").path),
                      (try? fm.removeItem(at: target)) != nil, (try? fm.copyItem(at: source, to: target)) != nil {
                wrote.append(name)
            }
        }
        return wrote
    }

    /// True when the providers file is one of the app's own older defaults: the 0.8.x trio of which two models do not
    /// work (the fast one answers 404, the strong one is too slow), or the three Nemotron models of 0.8.3 that have no
    /// spare per tier. The app replaces it and keeps the old text as `providers.toml.bak`; a file where the owner chose
    /// other models is left alone.
    static func retiredProviders(at file: URL) -> Bool {
        guard let text = try? String(contentsOf: file, encoding: .utf8) else { return false }
        func has(_ id: String) -> Bool { text.contains("model = \"\(id)\"") }
        let firstTrio = has("google/gemma-3-12b-it") && has("mistralai/mistral-large-4-1t-a52b") && has("nvidia/nemotron-3.5-lightning-30b-a3b")
        let secondTrio = has("nvidia/nemotron-3.5-bolt-e4b") && has("nvidia/nemotron-3.5-super-vl-120b-a12b") && has("nvidia/nemotron-3-ultra-550b-a55b") && !has("poolside/laguna-xs-2.1")
        return firstTrio || secondTrio
    }

    /// The last lines of the core's own log, as plain text for the owner: control characters are dropped and at most
    /// `limit` characters are kept. Empty when there is no log.
    public static func logTail(_ text: String, limit: Int = 600) -> String {
        var scalars = String.UnicodeScalarView()
        for u in text.unicodeScalars where u == "\n" || (u.value >= 32 && u.value != 127) { scalars.append(u) }
        let clean = String(scalars)
        let t = clean.trimmingCharacters(in: .whitespacesAndNewlines)
        return t.count <= limit ? t : "…" + String(t.suffix(limit))
    }

    /// What the app tells the owner when the core it started has stopped.
    public static func endedWords(status: Int32, tail: String, retriesLeft: Int) -> String {
        var s = "The core stopped (code \(status))."
        if !tail.isEmpty { s += " Its last words: \(tail)" }
        s += retriesLeft > 0 ? " Starting it again." : " The log is in ~/Library/Application Support/JARVIS/core.log."
        return s
    }
}
