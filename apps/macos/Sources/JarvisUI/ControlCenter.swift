import SwiftUI
import JarvisKit

public enum ControlPage: String, CaseIterable, Identifiable {
    case overview, chat, autonomy, work, memory, knowledge, tools, files, commands, delegate, workflows, agents, learning, devices, voice, cloud, analytics, keys, apps, appearance, storage, updates, realtime, emergency
    public var id: String { rawValue }
    var title: String {
        switch self {
        case .overview: return "Overview"
        case .chat: return "Conversations"
        case .autonomy: return "Autonomy"
        case .work: return "Running work"
        case .memory: return "Memory"
        case .knowledge: return "Knowledge"
        case .tools: return "Tools"
        case .files: return "Files"
        case .commands: return "Commands"
        case .delegate: return "Delegate"
        case .workflows: return "Workflows"
        case .agents: return "Agents"
        case .learning: return "Learning"
        case .devices: return "Devices"
        case .voice: return "Voice"
        case .apps: return "Connections"
        case .cloud: return "Cloud AI"
        case .analytics: return "AI analytics"
        case .keys: return "API keys"
        case .appearance: return "Appearance"
        case .storage: return "Storage"
        case .updates: return "Updates"
        case .realtime: return "Live facts"
        case .emergency: return "Emergency"
        }
    }
    var icon: String {
        switch self {
        case .overview: return "square.grid.2x2"
        case .chat: return "bubble.left.and.bubble.right"
        case .autonomy: return "dial.medium"
        case .work: return "bolt"
        case .memory: return "brain"
        case .knowledge: return "book"
        case .tools: return "wrench.and.screwdriver"
        case .files: return "folder"
        case .commands: return "terminal"
        case .delegate: return "person.crop.circle.badge.checkmark"
        case .workflows: return "arrow.triangle.branch"
        case .agents: return "person.2"
        case .learning: return "sparkles"
        case .devices: return "iphone"
        case .voice: return "mic"
        case .apps: return "link"
        case .cloud: return "cloud"
        case .analytics: return "chart.bar"
        case .keys: return "key"
        case .appearance: return "paintpalette"
        case .storage: return "internaldrive"
        case .updates: return "arrow.down.circle"
        case .realtime: return "location"
        case .emergency: return "exclamationmark.octagon"
        }
    }
    /// One line under the title, the same words as the Windows Control Center.
    var note: String {
        switch self {
        case .overview: return "What needs you now, and how JARVIS is doing."
        case .chat: return "Projects and conversations: talk to JARVIS and read what was said."
        case .autonomy: return "How much JARVIS may do by itself, from observe-only to supervised."
        case .work: return "Tasks that are running or waiting, and the ones you can stop."
        case .memory: return "What JARVIS remembers, where it came from, and how to forget it."
        case .knowledge: return "Your folders, read locally, that answers can come from."
        case .tools: return "What JARVIS may use on your Mac, and every call it made."
        case .files: return "The folders JARVIS may read, and changes it asks you to approve."
        case .commands: return "Programs you ask JARVIS to run. Each waits for your approval, runs with no network, and shows its output here."
        case .delegate: return "Give a goal and watch an agent work, step by step. Changes wait for your approval."
        case .workflows: return "Multi-step runs, and tasks that wait for your decision."
        case .agents: return "Helpers you create; each needs your approval first."
        case .learning: return "Learning from how work ends, only if you allow it."
        case .devices: return "Paired devices, each one approved and revocable by you."
        case .voice: return "Speech models, the voice JARVIS speaks with, and the wake word."
        case .apps: return "Read-only connections to GitHub, Gmail and Calendar."
        case .cloud: return "The cloud answer path (NVIDIA NIM): status and a connection test."
        case .analytics: return "Tokens used, and what the same use would cost on Claude models, so you can see what real spending would be."
        case .keys: return "Keys kept in the macOS Keychain, never shown again."
        case .appearance: return "How JARVIS looks: the colours."
        case .storage: return "What JARVIS keeps on this Mac, and what you can safely clear to free space."
        case .updates: return "The version you run, and where new ones are published."
        case .realtime: return "The date and time, and optionally your place and the weather, so answers are current."
        case .emergency: return "Stop everything, now."
        }
    }
}

/// What the Control Center shows and does. Every call goes through `ControlAPI` off the main thread; a
/// failure is shown as words, never swallowed.
@MainActor
public final class ControlModel: ObservableObject {
    @Published public var policy = PolicyView()
    @Published public var items: [MemoryItem] = []
    @Published public var query = ""
    @Published public var message = ""
    @Published public var failed = false
    /// Counts confirmations, so the same sentence twice still shows the pop-up again.
    @Published public var stamp = 0
    @Published public var ai: AiStatus?
    @Published public var aiNote = ""
    @Published public var creds = CredentialsView()
    /// Kept here so a theme change, which rebuilds the screen, does not send the owner back to the first page.
    @Published public var page = ControlPage.overview { didSet { if page != oldValue { message = ""; aiNote = ""; failed = false } } }
    private let api: any ControlAPI

    public init(api: any ControlAPI) { self.api = api }

    public func refresh() async {
        if let p = await run(nil, { try self.api.policy() }) { policy = p }
        if let a = await run(nil, { try self.api.ai() }) { ai = a }
        if let c = await run(nil, { try self.api.credentials() }) { creds = c }
        await search()
    }

    public func testConnection() async {
        aiNote = "Testing the connection…"
        do {
            let r = try await Task.detached { try self.api.aiTest() }.value
            aiNote = r.words
        } catch {
            aiNote = "It does not work yet. \(Self.reason(error))"
        }
        if let a = await run(nil, { try self.api.ai() }) { ai = a }
    }

    public func saveKey(_ id: String, _ value: String) async {
        let v = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !v.isEmpty else { message = "Type or paste the key first."; failed = true; return }
        if await run("Saved. The key is in the Keychain and is never shown again.", { try self.api.saveCredential(id: id, value: v) }) != nil { await refresh() }
    }

    public func clearKey(_ id: String) async {
        if await run("Key removed", { try self.api.clearCredential(id: id) }) != nil { await refresh() }
    }

    static func reason(_ error: Error) -> String {
        if case ClientError.refused(_, let m) = error, !m.isEmpty { return m }
        return "Check the key and the connection."
    }

    public func search() async {
        let q = query
        if let m = await run(nil, { try self.api.memory(query: q) }) { items = m }
    }

    public func setOverall(_ level: String) async {
        if let p = await run("Limit set to \(level)", { try self.api.setOverall(level: level) }) { policy = p }
    }

    public func forget(_ item: MemoryItem) async {
        if await run("Memory deleted", { try self.api.forget(memory: item.id) }) != nil { await search() }
    }

    public func stopEverything() async {
        if await run("Everything was stopped", { try self.api.stopEverything(reason: "stopped from the Control Center") }) != nil { await refresh() }
    }

    public func resume() async {
        if await run("Work can start again", { try self.api.resume() }) != nil { await refresh() }
    }

    private func run<T: Sendable>(_ done: String?, _ work: @escaping @Sendable () throws -> T) async -> T? {
        do {
            let value = try await Task.detached(priority: .userInitiated) { try work() }.value
            if let done { message = done; failed = false; stamp += 1 }
            return value
        } catch {
            message = "That did not work. Check that the core is running and try again."
            failed = true
            return nil
        }
    }
}

public struct ControlCenterScreen: View {
    let view: CoreView
    @ObservedObject var model: ControlModel
    @ObservedObject var workspace: WorkspaceModel
    @ObservedObject var appearance: AppearanceModel
    @ObservedObject var engines: EnginesModel
    @ObservedObject var actions: ActionsModel
    @ObservedObject var services: ServicesModel
    @ObservedObject var dashboard: DashboardModel
    let onCancel: (String) -> Void
    let onDecide: (String, Bool) -> Void
    let onBack: () -> Void
    private var page: ControlPage { get { model.page } nonmutating set { model.page = newValue } }
    @State private var confirmStop = false

    public init(view: CoreView, model: ControlModel, workspace: WorkspaceModel, appearance: AppearanceModel, engines: EnginesModel, actions: ActionsModel, services: ServicesModel, dashboard: DashboardModel, onCancel: @escaping (String) -> Void, onDecide: @escaping (String, Bool) -> Void, onBack: @escaping () -> Void) {
        self.view = view; self.model = model; self.workspace = workspace; self.appearance = appearance; self.engines = engines; self.actions = actions; self.services = services; self.dashboard = dashboard; self.onCancel = onCancel; self.onDecide = onDecide; self.onBack = onBack
    }

    private var tint: Color { Theme.tint(view.mood) }

    public var body: some View {
        ZStack {
            Theme.bg.ignoresSafeArea()
            HStack(alignment: .top, spacing: 16) {
                sidebar
                VStack(alignment: .leading, spacing: 12) {
                    Text(page.title).font(.largeTitle.weight(.semibold)).foregroundStyle(Theme.text)
                    Text(page.note).foregroundStyle(Theme.muted)
                    content
                    if !model.message.isEmpty && model.failed {
                        Text(model.message).foregroundStyle(Theme.danger)
                            .accessibilityAddTraits(.updatesFrequently)
                    }
                    Spacer(minLength: 0)
                }
                .frame(maxWidth: .infinity, alignment: .topLeading)
            }
            .padding(20)
            // A decision never waits behind another page.
            if let a = view.approvals.first {
                Color.black.opacity(0.55).ignoresSafeArea()
                DecisionDialog(approval: a, tint: tint, onDecide: onDecide)
                    .transition(.scale(scale: 0.96).combined(with: .opacity))
            }
        }
        .animation(.easeOut(duration: 0.18), value: view.approvals.first?.id)
        .buttonStyle(.jarvis)
        .overlay(alignment: .bottomTrailing) {
            if !model.message.isEmpty && !model.failed {
                ToastView(text: model.message) { model.message = "" }
                    .padding(20)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
                    .id(model.stamp)
            }
        }
        .animation(.easeOut(duration: 0.18), value: model.stamp)
        .task(id: model.stamp) {
            guard model.stamp > 0, !model.failed else { return }
            try? await Task.sleep(nanoseconds: 4_500_000_000)
            if !Task.isCancelled { model.message = "" }
        }
        .task { await model.refresh(); await dashboard.refresh() }
        .confirmationDialog("Stop everything?", isPresented: $confirmStop) {
            Button("Stop everything", role: .destructive) { Task { await model.stopEverything() } }
            Button("Keep working", role: .cancel) {}
        } message: {
            Text("Running and queued work is cancelled and nothing new is accepted until you leave safe mode.")
        }
    }

    /// The pages in groups, so twenty-two entries do not read as one list (the same groups as the Windows app).
    private static let groups: [(String, [ControlPage])] = [
        ("Today", [.overview, .chat, .work]),
        ("Mind", [.memory, .knowledge, .learning, .autonomy]),
        ("Actions", [.tools, .files, .commands, .delegate, .workflows, .agents]),
        ("Connections", [.cloud, .analytics, .keys, .apps, .devices, .voice, .realtime]),
        ("System", [.appearance, .updates, .storage, .emergency]),
    ]

    /// What waits on the owner, shown beside the page where it is handled.
    private func waiting(_ p: ControlPage) -> Int {
        switch p {
        case .work: return view.tasks.filter { $0.state == "RUNNING" || $0.state == "QUEUED" }.count
        case .overview: return view.approvals.count
        default: return 0
        }
    }

    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 6) {
            Button { onBack() } label: { Label("JARVIS", systemImage: "chevron.left") }
                .buttonStyle(.borderless).foregroundStyle(tint)
            Divider().padding(.vertical, 4)
            ScrollView {
                VStack(alignment: .leading, spacing: 10) {
                    ForEach(Array(Self.groups.enumerated()), id: \.offset) { i, group in
                        if i > 0 { Divider().padding(.horizontal, 10) }
                        VStack(alignment: .leading, spacing: 3) {
                            Text(group.0.uppercased()).font(.caption2.weight(.semibold)).foregroundStyle(Theme.muted)
                                .padding(.horizontal, 10).accessibilityAddTraits(.isHeader)
                            ForEach(group.1) { p in
                                Button { page = p } label: {
                                    HStack {
                                        Label(p.title, systemImage: p.icon).font(.body).frame(maxWidth: .infinity, alignment: .leading)
                                        if waiting(p) > 0 {
                                            Text("\(waiting(p))").font(.caption.weight(.semibold)).foregroundStyle(Theme.onAccent)
                                                .padding(.horizontal, 6).padding(.vertical, 1)
                                                .background(Theme.accent, in: Capsule())
                                                .accessibilityLabel("\(waiting(p)) waiting")
                                        }
                                    }
                                    .padding(.vertical, 9).padding(.horizontal, 12)
                                    .background(page == p ? tint.opacity(0.2) : Color.clear, in: RoundedRectangle(cornerRadius: 10))
                                    .overlay(alignment: .leading) {
                                        if page == p { Capsule().fill(tint).frame(width: 3, height: 20).offset(x: 2) }
                                    }
                                }
                                .buttonStyle(.plain)
                                .foregroundStyle(page == p ? Theme.text : Theme.muted)
                                .accessibilityAddTraits(page == p ? .isSelected : [])
                            }
                        }
                    }
                }
            }
            Spacer(minLength: 0)
            HStack(spacing: 6) {
                Circle().fill(model.policy.safeMode ? Theme.danger : Theme.ok).frame(width: 8, height: 8)
                Text(model.policy.safeMode ? "Safe mode" : "Running normally").font(.caption).foregroundStyle(Theme.muted)
            }
            .padding(.horizontal, 10).accessibilityElement(children: .combine)
        }
        .frame(width: 260)
    }

    @ViewBuilder private var content: some View {
        switch page {
        case .overview: overview
        case .chat: WorkspaceView(model: workspace, tint: tint)
        case .autonomy: autonomy
        case .work: work
        case .memory: memory
        case .voice, .apps, .updates, .realtime, .analytics, .storage: ServicesPage(page: page, model: services, control: model, tint: tint)
        case .files, .commands, .delegate: ActionPage(page: page, model: actions, tint: tint)
        case .knowledge, .tools, .workflows, .agents, .learning, .devices: EnginePage(page: page, model: engines, tint: tint)
        case .cloud: cloud
        case .keys: keys
        case .appearance: AppearanceView(model: appearance, tint: tint)
        case .emergency: emergency
        }
    }

    private var overview: some View {
        let o = Overview(view: view, policy: model.policy, ai: model.ai, memories: model.items.count, host: dashboard.host)
        return VStack(alignment: .leading, spacing: 12) {
            Panel(title: "Needs your attention", icon: "exclamationmark.bubble", tint: tint) {
                if o.attention.isEmpty { Text("Nothing needs your attention.").foregroundStyle(Theme.muted) }
                ForEach(o.attention) { a in
                    if let target = a.page.flatMap(ControlPage.init(rawValue:)) {
                        Button(a.text) { page = target }.buttonStyle(.link)
                    } else {
                        Text(a.text).foregroundStyle(Theme.text)
                    }
                }
            }
            Panel(title: "Task pipeline", icon: "bolt", tint: tint) {
                Text("\(o.workload.running) running, \(o.workload.queued) queued, \(o.workload.stopping) stopping").foregroundStyle(Theme.text)
                ProgressView(value: Double(o.workload.running), total: Double(max(o.workload.total, 1)))
                    .accessibilityLabel("Running share of active work")
                Button("Open running work") { page = .work }.buttonStyle(.link)
            }
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 200), spacing: 10)], alignment: .leading, spacing: 10) {
                ForEach(o.cards) { c in
                    VStack(alignment: .leading, spacing: 2) {
                        HStack { Text(c.title).font(.caption).foregroundStyle(Theme.muted); Spacer(); if !c.tone.word.isEmpty { Text(c.tone.word).font(.caption2).foregroundStyle(c.tone == .bad ? Theme.danger : c.tone == .warn ? Theme.focus : Theme.accent) } }
                        Text(c.value).font(.headline).foregroundStyle(Theme.text)
                        if let d = c.detail { Text(d).font(.caption).foregroundStyle(Theme.muted) }
                    }
                    .padding(10).frame(maxWidth: .infinity, alignment: .leading)
                    .background(Theme.raised, in: RoundedRectangle(cornerRadius: 8))
                    .accessibilityElement(children: .combine)
                }
            }
            if let used = o.creditUse {
                HStack {
                    ProgressView(value: Double(used), total: 100).frame(maxWidth: 240).accessibilityLabel("Cloud usage")
                    Text("\(used)% of the tightest window\(used >= 90 ? ": almost used up" : "")").font(.callout).foregroundStyle(Theme.muted)
                }
            }
        }
    }

    private var autonomy: some View {
        Panel(title: "How much JARVIS may do by itself", icon: "dial.medium", tint: tint) {
            Picker("Overall limit", selection: Binding(get: { model.policy.overall }, set: { l in Task { await model.setOverall(l) } })) {
                ForEach(Autonomy.levels, id: \.self) { Text(Autonomy.label($0)).tag($0) }
            }
            .pickerStyle(.menu).frame(maxWidth: 360)
            Text("The lowest of the overall, agent, tool and context limits applies. Anything not set counts as L0.")
                .font(.callout).foregroundStyle(Theme.muted)
            if !model.policy.ceilings.isEmpty {
                ForEach(Array(model.policy.ceilings.enumerated()), id: \.offset) { _, c in
                    HStack { Text(c.layer).frame(width: 90, alignment: .leading); Text(c.subject); Spacer(); Text(c.level) }
                        .font(.callout).foregroundStyle(Theme.text)
                }
            }
        }
    }

    private var work: some View {
        let running = view.tasks.filter { $0.state == "RUNNING" || $0.state == "QUEUED" || $0.state == "CANCEL_REQUESTED" }
        return Panel(title: "Running work", icon: "bolt", tint: tint) {
            if running.isEmpty { Text("Nothing is running.").foregroundStyle(Theme.muted) }
            ForEach(running, id: \.id) { t in
                HStack {
                    Text("\(String(t.id.prefix(8))) \(t.state.lowercased())").foregroundStyle(Theme.text)
                    Spacer()
                    Button("Cancel", role: .destructive) { onCancel(t.id) }
                        .accessibilityLabel("Cancel task \(String(t.id.prefix(8)))")
                }
            }
        }
    }

    private var memory: some View {
        Panel(title: "What JARVIS remembers", icon: "brain", tint: tint) {
            HStack {
                TextField("Search memory", text: $model.query).textFieldStyle(.plain).jarvisField().onSubmit { Task { await model.search() } }
                Button("Search") { Task { await model.search() } }
            }
            if model.items.isEmpty { Text("Nothing is stored\(model.query.isEmpty ? "" : " for that search").").foregroundStyle(Theme.muted) }
            ForEach(model.items) { m in
                VStack(alignment: .leading, spacing: 2) {
                    Text(m.text).foregroundStyle(Theme.text)
                    Text("\(m.type) · \(m.state) · from \(m.sources.isEmpty ? "unknown" : m.sources.joined(separator: ", "))")
                        .font(.caption).foregroundStyle(Theme.muted)
                    Button("Delete", role: .destructive) { Task { await model.forget(m) } }
                        .accessibilityLabel("Delete memory: \(String(m.text.prefix(40)))")
                }
            }
        }
    }

    private var cloud: some View {
        Panel(title: "Cloud AI (NVIDIA NIM)", icon: "cloud", tint: tint) {
            if let a = model.ai {
                Text(a.headline).foregroundStyle(Theme.text)
                Text("Your message and up to 10 earlier turns of this conversation are sent (restricted text is held back): never memory, knowledge or files. NVIDIA limits or bills your key; JARVIS cannot see it.")
                    .font(.callout).foregroundStyle(Theme.muted)
                ForEach(a.models, id: \.id) { m in Text("\(m.tier): \(m.model)").foregroundStyle(Theme.text) }
                ForEach(a.blockers, id: \.self) { Text($0).foregroundStyle(Theme.focus) }
                ForEach(Array(a.credits.enumerated()), id: \.offset) { _, c in
                    Text("\(c.window == "day" ? "Per day" : "Per month"): \(c.requests) of \(c.maxRequests) requests, \(c.tokens) of \(c.maxTokens) tokens")
                        .font(.callout).foregroundStyle(Theme.muted)
                }
                if a.configured {
                    Button("Test connection") { Task { await model.testConnection() } }
                    if !model.aiNote.isEmpty { Text(model.aiNote).foregroundStyle(Theme.muted).accessibilityAddTraits(.updatesFrequently) }
                }
            } else {
                Text("Reading the status…").foregroundStyle(Theme.muted)
            }
        }
    }

    private var keys: some View {
        Panel(title: "AI keys", icon: "key", tint: tint) {
            if !model.creds.keychain {
                Text("Not available. \(model.creds.reason ?? "")").foregroundStyle(Theme.muted)
            } else {
                Text("Keys are kept in the macOS Keychain. They are never shown again, never written to a file and never sent anywhere except to the service they belong to.")
                    .font(.callout).foregroundStyle(Theme.muted)
            }
            ForEach(model.creds.slots.filter { $0.group == "ai" }) { slot in
                KeyRow(slot: slot, enabled: model.creds.keychain,
                       onSave: { v in Task { await model.saveKey(slot.id, v) } },
                       onClear: { Task { await model.clearKey(slot.id) } })
            }
        }
    }

    private var emergency: some View {
        Panel(title: "Emergency", icon: "exclamationmark.octagon", tint: Theme.danger) {
            if model.policy.safeMode {
                Text("JARVIS is in safe mode: nothing new is accepted.").foregroundStyle(Theme.danger)
                Button("Leave safe mode") { Task { await model.resume() } }
            } else {
                Button("Stop everything", role: .destructive) { confirmStop = true }
            }
        }
    }
}

/// One key slot: whether a key is saved, a field to paste one, and Remove. The field is cleared after Save
/// and no key is ever shown.
struct KeyRow: View {
    let slot: CredentialSlot
    let enabled: Bool
    let onSave: (String) -> Void
    let onClear: () -> Void
    @State private var value = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(slot.label).foregroundStyle(Theme.text)
                Text(slot.saved ? "saved" : "not saved").font(.caption).foregroundStyle(slot.saved ? Theme.accent : Theme.muted)
                if let u = slot.usedBy { Text("used by \(u)").font(.caption).foregroundStyle(Theme.muted) }
            }
            HStack {
                SecureField("Key", text: $value).textFieldStyle(.plain).jarvisField().frame(maxWidth: 360)
                    .accessibilityLabel("\(slot.label) key")
                Button("Save") { onSave(value); value = "" }.disabled(!enabled || value.isEmpty)
                if slot.saved { Button("Remove", role: .destructive) { onClear() } }
            }
            if !slot.note.isEmpty { Text(slot.note).font(.caption).foregroundStyle(Theme.muted) }
        }
    }
}
