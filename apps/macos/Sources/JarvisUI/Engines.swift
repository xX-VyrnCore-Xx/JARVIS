import SwiftUI
import JarvisKit

/// Knowledge, Tools, Workflows, Agents, Learning and Devices. Everything shown from files, programs or
/// devices is data and appears as plain text. Calls run off the main thread; a failure is words.
@MainActor
public final class EnginesModel: ObservableObject {
    @Published public var knowledge: KnowledgeStatus?
    @Published public var passages: [KnowledgePassage] = []
    @Published public var query = ""
    @Published public var tools: ToolsStatus?
    @Published public var audit: [ToolAuditRow] = []
    @Published public var workflows: WorkflowsView?
    @Published public var agents: AgentsView?
    @Published public var learning: LearningView?
    @Published public var devices: DevicesView?
    @Published public var message = ""
    @Published public var failed = false
    private let api: any EnginesAPI

    public init(api: any EnginesAPI) { self.api = api }

    public func refresh() async {
        if let v = await run(nil, { try self.api.knowledge() }) { knowledge = v }
        if let v = await run(nil, { try self.api.tools() }) {
            tools = v
            if v.enabled, let rows = await run(nil, { try self.api.toolAudit() }) { audit = rows } else { audit = [] }
        }
        if let v = await run(nil, { try self.api.workflows() }) { workflows = v }
        if let v = await run(nil, { try self.api.agents() }) { agents = v }
        if let v = await run(nil, { try self.api.learning() }) { learning = v }
        if let v = await run(nil, { try self.api.devices() }) { devices = v }
    }

    public func search() async {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !q.isEmpty else { passages = []; return }
        if let p = await run(nil, { try self.api.searchKnowledge(q) }) {
            passages = p
            message = p.isEmpty ? "Nothing found for that." : ""; failed = false
        }
    }

    public func sync() async {
        if let r = await run(nil, { try self.api.syncKnowledge() }) { message = "Read your folders: \(r.words)"; failed = false; await refresh() }
    }

    public func consent(_ scope: String, _ granted: Bool) async {
        if let l = await run(granted ? "Allowed" : "Not allowed", { try self.api.setLearningConsent(scope: scope, granted: granted) }) { learning = l }
    }

    public func deleteLearning() async {
        if let l = await run("Everything collected was deleted", { try self.api.deleteLearning() }) { learning = l }
    }

    public func revoke(_ device: DeviceInfo) async {
        if await run("Access taken away", { try self.api.revokeDevice(device.id) }) != nil { await refresh() }
    }

    public func retire(_ agent: LiveAgent) async {
        if await run("Agent retired", { try self.api.retireAgent(agent.id) }) != nil { await refresh() }
    }

    private func run<T: Sendable>(_ done: String?, _ work: @escaping @Sendable () throws -> T) async -> T? {
        do {
            let v = try await Task.detached(priority: .userInitiated) { try work() }.value
            if let done { message = done; failed = false }
            return v
        } catch {
            if case ClientError.refused(_, let m) = error, !m.isEmpty { message = "The core refused that: \(m)" } else { message = "That did not work. Check that the core is running and try again." }
            failed = true
            return nil
        }
    }
}

struct EnginePage: View {
    let page: ControlPage
    @ObservedObject var model: EnginesModel
    let tint: Color

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            switch page {
            case .knowledge: knowledge
            case .tools: tools
            case .workflows: workflows
            case .agents: agents
            case .learning: learning
            case .devices: devices
            default: EmptyView()
            }
            if !model.message.isEmpty { Text(model.message).foregroundStyle(model.failed ? Theme.danger : Theme.muted).accessibilityAddTraits(.updatesFrequently) }
        }
        .task { await model.refresh() }
    }

    private func off(_ words: String, _ reason: String) -> some View {
        Text(reason.isEmpty ? words : "\(words) \(reason)").foregroundStyle(Theme.muted)
    }

    private var knowledge: some View {
        Panel(title: "Your folders, read locally", icon: "book", tint: tint) {
            if let k = model.knowledge {
                if !k.enabled { off("Off.", k.reason) } else {
                    Text("\(k.chunks) passages from \(k.folders.count) \(k.folders.count == 1 ? "folder" : "folders").").foregroundStyle(Theme.text)
                    ForEach(k.folders, id: \.self) { Text($0).font(.callout.monospaced()).foregroundStyle(Theme.muted) }
                    Button("Read the folders again") { Task { await model.sync() } }
                    HStack {
                        TextField("Search your files", text: $model.query).textFieldStyle(.plain).jarvisField().onSubmit { Task { await model.search() } }
                        Button("Search") { Task { await model.search() } }
                    }
                    ForEach(model.passages) { p in
                        VStack(alignment: .leading, spacing: 2) {
                            // Text from a file: data, shown as it is, never interpreted.
                            Text(p.text).foregroundStyle(Theme.text).textSelection(.enabled)
                            Text(p.path).font(.caption).foregroundStyle(Theme.muted)
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
            } else { Text("Reading…").foregroundStyle(Theme.muted) }
        }
    }

    private var tools: some View {
        Panel(title: "Tools", icon: "wrench.and.screwdriver", tint: tint) {
            if let t = model.tools {
                if !t.enabled { off("Off.", t.reason) } else {
                    Text("Folders JARVIS may read:").foregroundStyle(Theme.muted)
                    if t.folders.isEmpty { Text("None.").foregroundStyle(Theme.muted) }
                    ForEach(t.folders, id: \.self) { Text($0).font(.callout.monospaced()).foregroundStyle(Theme.text) }
                    ForEach(t.tools) { x in
                        Text("\(x.id) \(x.version): \(x.risk) risk, \(x.effects), \(x.status)").font(.callout).foregroundStyle(Theme.text)
                    }
                    Text("Recent calls").font(.headline).foregroundStyle(Theme.text)
                    if model.audit.isEmpty { Text("No calls yet.").foregroundStyle(Theme.muted) }
                    ForEach(model.audit) { r in
                        Text("\(r.tool) \(r.target): \(r.outcome)\(r.code.isEmpty ? "" : " (\(r.code))")").font(.callout).foregroundStyle(Theme.muted)
                    }
                }
            } else { Text("Reading…").foregroundStyle(Theme.muted) }
        }
    }

    private var workflows: some View {
        Panel(title: "Workflows", icon: "arrow.triangle.branch", tint: tint) {
            if let w = model.workflows {
                if !w.enabled { off("Off.", "") }
                if w.enabled && w.runs.isEmpty { Text("No runs yet.").foregroundStyle(Theme.muted) }
                ForEach(w.runs) { r in
                    VStack(alignment: .leading, spacing: 2) {
                        Text("\(String(r.id.prefix(8))) \(r.state.lowercased())").foregroundStyle(Theme.text)
                        ForEach(Array(r.steps.enumerated()), id: \.offset) { _, s in
                            Text("\(s.name): \(s.state.lowercased()) (\(s.tool), \(s.attempts) \(s.attempts == 1 ? "try" : "tries"))").font(.caption).foregroundStyle(Theme.muted)
                        }
                    }
                    .accessibilityElement(children: .combine)
                }
            } else { Text("Reading…").foregroundStyle(Theme.muted) }
        }
    }

    private var agents: some View {
        Panel(title: "Agents", icon: "person.2", tint: tint) {
            if let a = model.agents {
                Text(a.reason.isEmpty ? "Creating an agent needs your approval." : a.reason).foregroundStyle(Theme.muted)
                ForEach(a.profiles) { p in
                    Text("\(p.name): \(p.scopes.isEmpty ? "no scopes" : p.scopes.joined(separator: ", "))").font(.callout).foregroundStyle(Theme.text)
                }
                Text("Live agents").font(.headline).foregroundStyle(Theme.text)
                if a.live.isEmpty { Text("None.").foregroundStyle(Theme.muted) }
                ForEach(a.live) { l in
                    HStack {
                        Text("\(l.profile) \(String(l.id.prefix(8)))").foregroundStyle(Theme.text)
                        Spacer()
                        Button("Retire", role: .destructive) { Task { await model.retire(l) } }.accessibilityLabel("Retire agent \(l.profile)")
                    }
                }
            } else { Text("Reading…").foregroundStyle(Theme.muted) }
        }
    }

    private var learning: some View {
        Panel(title: "Learning", icon: "sparkles", tint: tint) {
            if let l = model.learning {
                Text(l.collecting ? "Collecting, because you allowed it." : (l.reason.isEmpty ? "Nothing is collected until you allow it." : l.reason)).foregroundStyle(Theme.text)
                ForEach(l.scopes) { s in
                    Toggle(s.label, isOn: Binding(get: { s.granted }, set: { v in Task { await model.consent(s.scope, v) } }))
                }
                Text("\(l.outcomes) \(l.outcomes == 1 ? "outcome" : "outcomes") kept. Only counts are shown, never what was kept.").font(.callout).foregroundStyle(Theme.muted)
                Button("Delete everything collected", role: .destructive) { Task { await model.deleteLearning() } }
            } else { Text("Reading…").foregroundStyle(Theme.muted) }
        }
    }

    private var devices: some View {
        Panel(title: "Devices", icon: "iphone", tint: tint) {
            if let d = model.devices {
                if !d.reason.isEmpty { Text(d.reason).foregroundStyle(Theme.muted) }
                if d.devices.isEmpty { Text("No paired devices.").foregroundStyle(Theme.muted) }
                ForEach(d.devices) { x in
                    HStack {
                        VStack(alignment: .leading) {
                            Text(x.name).foregroundStyle(Theme.text)
                            Text("\(x.state)\(x.capabilities.isEmpty ? "" : " · " + x.capabilities.joined(separator: ", "))").font(.caption).foregroundStyle(Theme.muted)
                        }
                        Spacer()
                        if x.state == "approved" || x.state == "pending" {
                            Button("Revoke", role: .destructive) { Task { await model.revoke(x) } }.accessibilityLabel("Revoke \(x.name)")
                        }
                    }
                }
            } else { Text("Reading…").foregroundStyle(Theme.muted) }
        }
    }
}
