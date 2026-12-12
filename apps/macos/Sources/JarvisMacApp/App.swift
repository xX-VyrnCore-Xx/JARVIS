import SwiftUI
import UserNotifications
import JarvisKit
import JarvisUI

@main
struct JarvisApp: App {
    @StateObject private var model = AppModel()

    var body: some Scene {
        WindowGroup("JARVIS") {
            Themed(model: model.appearance) {
                if model.showControl {
                    ControlCenterScreen(view: model.view, model: model.control, workspace: model.workspace, appearance: model.appearance, engines: model.engines, actions: model.actions, services: model.services, dashboard: model.dashboard, onCancel: model.cancel, onDecide: model.decide, onBack: { model.showControl = false })
                } else {
                    CoreScreen(view: model.view, link: model.link, onDecide: model.decide, onCancel: model.cancel,
                               onControl: { model.showControl = true }, dashboard: model.dashboard,
                               onOpen: { p in model.control.page = p; model.showControl = true })
                }
            }
                .frame(minWidth: 1100, minHeight: 700)
                .overlay(alignment: .bottom) {
                    // Shown only while there is no link to the core, and only when starting it went wrong.
                    if model.link != .live && !model.problemText.isEmpty {
                        VStack(alignment: .leading, spacing: 8) {
                            Text(model.problemText).font(.callout).textSelection(.enabled)
                            Button("Restart the core") { model.restartCore() }
                        }
                        .padding(10).background(.thinMaterial, in: RoundedRectangle(cornerRadius: 8)).padding()
                        .accessibilityElement(children: .contain)
                        .accessibilityLabel("Problem with the core: \(model.problemText)")
                    }
                }
                .task { model.start() }
        }
    }
}

/// Starts the core the app carries (unless one already answers), keeps the view current through
/// `CoreFeed` and sends the owner's two choices (decide, cancel) back. It adds no permission of its own.
@MainActor
final class AppModel: ObservableObject {
    @Published var view = CoreView()
    @Published var link = CoreLink.connecting
    @Published var showControl = false
    /// Why the core is not there, in plain words; empty while all is well.
    @Published var coreProblem = ""
    /// Why the link to a running core failed the last time (plain words); empty while it is live.
    @Published var linkProblem = ""
    private var linkDownSince: Date?
    private var coreRestarts = 0
    lazy var control = ControlModel(api: CoreControl(dir: ipc))
    lazy var appearance = AppearanceModel(store: AppearanceStore(supportDir: support))
    lazy var engines = EnginesModel(api: CoreEngines(dir: ipc))
    lazy var actions = ActionsModel(api: CoreActions(dir: ipc))
    lazy var services = ServicesModel(api: CoreServices(dir: ipc))
    lazy var dashboard = DashboardModel(host: CoreHost(dir: ipc), engines: CoreEngines(dir: ipc), workspace: CoreWorkspace(dir: ipc), goals: GoalStore(supportDir: support))
    lazy var workspace = WorkspaceModel(api: CoreWorkspace(dir: ipc))
    private var feed: CoreFeed?
    private var core: Process?
    private var started = false

    private let support = CoreLauncher.supportDir(home: FileManager.default.homeDirectoryForCurrentUser)
    private var ipc: URL { support.appendingPathComponent("ipc") }

    func start() {
        guard !started else { return }
        started = true
        let ipc = self.ipc
        Task.detached {
            await MainActor.run { self.startCoreIfNeeded() }
            let feed = CoreFeed(dir: ipc, onProblem: { text in
                Task { @MainActor in
                    if text.isEmpty { self.linkDownSince = nil } else if self.linkDownSince == nil { self.linkDownSince = Date() }
                    self.linkProblem = text
                }
            }) { v, l in
                Task { @MainActor in
                    if l == .live || self.link != .live { self.view = v }
                    self.link = l
                }
            }
            await MainActor.run { self.feed = feed }
            feed.run()
        }
        startReminderBanner()
    }

    /// Every five seconds asks the core for the inbox and shows one banner with fixed words when a new
    /// reminder note appeared. Needs the app to be a real bundle (a plain `swift run` has none) and the
    /// owner's permission, which macOS asks for once; refused means no banner and nothing else changes.
    private func startReminderBanner() {
        guard Bundle.main.bundleIdentifier != nil else { return }
        let api = CoreServices(dir: ipc)
        Task.detached {
            _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound])
            var watch = ReminderWatch()
            while !Task.isCancelled {
                if let notes = try? api.dot(), watch.shouldNotify(notes: notes) {
                    let c = UNMutableNotificationContent()
                    c.title = "JARVIS"
                    c.body = ReminderWatch.words
                    try? await UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: UUID().uuidString, content: c, trigger: nil))
                }
                try? await Task.sleep(nanoseconds: 5_000_000_000)
            }
        }
    }

    private func startCoreIfNeeded() {
        // A core that already answers (for example one the owner runs) is used and left alone.
        if let c = try? CoreClient.connect(dir: ipc, actor: "owner") {
            let alive = (try? c.ping()) == true
            c.close()
            if alive { return }
        }
        guard let exe = Bundle.main.executableURL, let parts = CoreLauncher.bundled(executable: exe) else {
            if Bundle.main.bundleIdentifier != nil { coreProblem = "The core is missing from the app: jarvisd and jarvis-worker were not found next to the program." }
            return
        }
        if let res = Bundle.main.resourceURL { CoreLauncher.installDefaultSettings(from: res, into: support) }
        try? FileManager.default.createDirectory(at: support.appendingPathComponent("data"), withIntermediateDirectories: true)
        launchCore(parts)
    }

    /// Starts the core with its words going to `core.log` (one log per start), and starts it again, at most three
    /// times, if it stops by itself. What it said is shown to the owner when it keeps stopping.
    private func launchCore(_ parts: (daemon: URL, worker: URL)) {
        let logURL = support.appendingPathComponent("core.log")
        FileManager.default.createFile(atPath: logURL.path, contents: nil)
        let log = try? FileHandle(forWritingTo: logURL)
        let p = Process()
        p.executableURL = parts.daemon
        p.arguments = CoreLauncher.arguments(support: support, worker: parts.worker)
        p.standardInput = FileHandle.nullDevice
        p.standardOutput = log; p.standardError = log
        p.terminationHandler = { [weak self] proc in
            let status = proc.terminationStatus
            Task { @MainActor in self?.coreEnded(status: status, parts: parts, logURL: logURL) }
        }
        do { try p.run(); core = p } catch {
            coreProblem = "The core could not be started: \(error.localizedDescription). If macOS blocked it, open System Settings, Privacy & Security and allow JARVIS."
        }
    }

    private func coreEnded(status: Int32, parts: (daemon: URL, worker: URL), logURL: URL) {
        let tail = CoreLauncher.logTail((try? String(contentsOf: logURL, encoding: .utf8)) ?? "")
        let left = max(0, 3 - coreRestarts)
        coreProblem = CoreLauncher.endedWords(status: status, tail: tail, retriesLeft: left)
        guard left > 0 else { return }
        coreRestarts += 1
        Task { @MainActor in
            try? await Task.sleep(nanoseconds: 2_000_000_000)
            launchCore(parts)
        }
    }

    /// What to tell the owner while the link is down: a start problem first, else why the link fails.
    var problemText: String {
        if !coreProblem.isEmpty { return coreProblem }
        // A core that is still starting is not a problem yet: say something only after a few seconds.
        guard !linkProblem.isEmpty, let since = linkDownSince, Date().timeIntervalSince(since) >= 6 else { return "" }
        let tail = CoreLauncher.logTail((try? String(contentsOf: support.appendingPathComponent("core.log"), encoding: .utf8)) ?? "")
        return "The app cannot talk to the core: \(linkProblem)." + (tail.isEmpty ? "" : " The core's last words: \(tail)")
    }

    /// Stops the core this app started and starts it again (the owner's button when the link will not come up).
    func restartCore() {
        coreProblem = ""; linkProblem = ""; linkDownSince = nil
        coreRestarts = 3 // the stop below must not trigger a second start
        core?.terminate()
        Task { @MainActor in
            try? await Task.sleep(nanoseconds: 1_500_000_000)
            coreRestarts = 0
            startCoreIfNeeded()
        }
    }

    func decide(_ id: String, _ grant: Bool) {
        send("approval.decide", Array("\(grant ? "grant" : "deny") \(id)".utf8))
    }

    func cancel(_ id: String) {
        send("task.cancel", Array(id.utf8))
    }

    private func send(_ method: String, _ payload: [UInt8]) {
        let dir = ipc
        DispatchQueue.global().async {
            guard let c = try? CoreClient.connect(dir: dir, actor: "owner") else { return }
            defer { c.close() }
            _ = try? c.call(method, payload: payload, key: UUID().uuidString.lowercased())
        }
    }
}
