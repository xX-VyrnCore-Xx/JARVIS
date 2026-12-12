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
                               onControl: { model.showControl = true }, dashboard: model.dashboard)
                }
            }
                .frame(minWidth: 1100, minHeight: 700)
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
            let feed = CoreFeed(dir: ipc) { v, l in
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
        guard let exe = Bundle.main.executableURL, let parts = CoreLauncher.bundled(executable: exe) else { return }
        if let res = Bundle.main.resourceURL { CoreLauncher.installDefaultSettings(from: res, into: support) }
        try? FileManager.default.createDirectory(at: support.appendingPathComponent("data"), withIntermediateDirectories: true)
        let p = Process()
        p.executableURL = parts.daemon
        p.arguments = CoreLauncher.arguments(support: support, worker: parts.worker)
        p.standardInput = nil; p.standardOutput = nil; p.standardError = nil
        try? p.run()
        core = p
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
