import SwiftUI
import JarvisKit

public enum ControlPage: String, CaseIterable, Identifiable {
    case autonomy, work, memory, emergency
    public var id: String { rawValue }
    var title: String {
        switch self {
        case .autonomy: return "Autonomy"
        case .work: return "Running work"
        case .memory: return "Memory"
        case .emergency: return "Emergency"
        }
    }
    var icon: String {
        switch self {
        case .autonomy: return "dial.medium"
        case .work: return "bolt"
        case .memory: return "brain"
        case .emergency: return "exclamationmark.octagon"
        }
    }
    /// One line under the title, the same words as the Windows Control Center.
    var note: String {
        switch self {
        case .autonomy: return "How much JARVIS may do by itself, from observe-only to supervised."
        case .work: return "Tasks that are running or waiting, and the ones you can stop."
        case .memory: return "What JARVIS remembers, where it came from, and how to forget it."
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
    private let api: any ControlAPI

    public init(api: any ControlAPI) { self.api = api }

    public func refresh() async {
        if let p = await run(nil, { try self.api.policy() }) { policy = p }
        await search()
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
            if let done { message = done; failed = false }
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
    let onCancel: (String) -> Void
    let onDecide: (String, Bool) -> Void
    let onBack: () -> Void
    @State private var page = ControlPage.autonomy
    @State private var confirmStop = false

    public init(view: CoreView, model: ControlModel, onCancel: @escaping (String) -> Void, onDecide: @escaping (String, Bool) -> Void, onBack: @escaping () -> Void) {
        self.view = view; self.model = model; self.onCancel = onCancel; self.onDecide = onDecide; self.onBack = onBack
    }

    private var tint: Color { Theme.tint(view.mood) }

    public var body: some View {
        ZStack {
            Theme.bg.ignoresSafeArea()
            HStack(alignment: .top, spacing: 16) {
                sidebar
                VStack(alignment: .leading, spacing: 12) {
                    Text(page.title).font(.title2.weight(.semibold)).foregroundStyle(Theme.text)
                    Text(page.note).foregroundStyle(Theme.muted)
                    content
                    if !model.message.isEmpty {
                        Text(model.message).foregroundStyle(model.failed ? Theme.danger : Theme.muted)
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
            }
        }
        .task { await model.refresh() }
        .confirmationDialog("Stop everything?", isPresented: $confirmStop) {
            Button("Stop everything", role: .destructive) { Task { await model.stopEverything() } }
            Button("Keep working", role: .cancel) {}
        } message: {
            Text("Running and queued work is cancelled and nothing new is accepted until you leave safe mode.")
        }
    }

    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 6) {
            Button { onBack() } label: { Label("JARVIS", systemImage: "chevron.left") }
                .buttonStyle(.borderless).foregroundStyle(tint)
            Divider().padding(.vertical, 4)
            ForEach(ControlPage.allCases) { p in
                Button { page = p } label: {
                    Label(p.title, systemImage: p.icon)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.vertical, 6).padding(.horizontal, 10)
                        .background(page == p ? tint.opacity(0.18) : Color.clear, in: RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.plain)
                .foregroundStyle(page == p ? Theme.text : Theme.muted)
                .accessibilityAddTraits(page == p ? .isSelected : [])
            }
            Spacer()
        }
        .frame(width: 190)
    }

    @ViewBuilder private var content: some View {
        switch page {
        case .autonomy: autonomy
        case .work: work
        case .memory: memory
        case .emergency: emergency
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
                TextField("Search memory", text: $model.query).textFieldStyle(.roundedBorder).onSubmit { Task { await model.search() } }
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
