import SwiftUI
import JarvisKit

/// What the main screen's side panels show. It only reads (host, helpers, projects) and keeps the owner's
/// goals in `goals.json`. Reading again every ten seconds and whenever the core reports something new.
@MainActor
public final class DashboardModel: ObservableObject {
    @Published public var host: HostView?
    @Published public var agents: AgentsView?
    @Published public var projects: [ProjectSummary]?
    @Published public var goals: Goals
    @Published public var draft = ""
    @Published public var goalsProblem = ""
    @Published public var askProblem = ""
    private let hostAPI: any HostAPI
    private let engines: any EnginesAPI
    private let workspace: any WorkspaceAPI
    private let store: GoalStore?

    public init(host: any HostAPI, engines: any EnginesAPI, workspace: any WorkspaceAPI, goals: GoalStore?) {
        hostAPI = host; self.engines = engines; self.workspace = workspace; store = goals
        self.goals = goals?.load() ?? Goals()
    }

    public func refresh() async {
        // Each panel reads on its own: one that fails leaves the others as they were.
        if let h = try? await Task.detached(operation: { try self.hostAPI.host() }).value { host = h }
        if let a = try? await Task.detached(operation: { try self.engines.agents() }).value { agents = a }
        if let p = try? await Task.detached(operation: { try self.workspace.projects() }).value { projects = p }
    }

    /// Re-read now and then while the screen is open.
    public func keepFresh() async {
        var first = true
        while !Task.isCancelled {
            // Nothing is read while the app is in the background (the same as the Windows window when hidden).
            if first || NSApplication.shared.isActive { await refresh() }
            first = false
            try? await Task.sleep(nanoseconds: 10_000_000_000)
        }
    }

    /// Sends a line from the prompt box to the first project's conversation (made if there is none).
    /// True when the core took it; otherwise `askProblem` says why in words.
    public func ask(_ text: String) async -> Bool {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.isEmpty else { return false }
        askProblem = ""
        let ws = workspace
        do {
            try await Task.detached { () -> Void in
                let list = try ws.projects()
                let id: String
                if let first = list.first { id = first.id } else { id = try ws.createProject(name: "General") }
                _ = try ws.say(project: id, conversation: nil, text: t)
            }.value
            return true
        } catch {
            askProblem = "JARVIS could not take that message. Check that the core is running."
            return false
        }
    }

    public func addGoal() {
        guard goals.add(draft) else { if !draft.trimmingCharacters(in: .whitespaces).isEmpty { goalsProblem = "At most \(Goals.maxCount) goals." }; return }
        draft = ""; goalsProblem = ""; save()
    }
    public func toggleGoal(_ id: String) { goals.toggle(id); save() }
    public func removeGoal(_ id: String) { goals.remove(id); save() }
    private func save() { do { try store?.save(goals) } catch { goalsProblem = "The goals could not be saved, so they last only until you quit." } }
}

struct SystemPanel: View {
    @ObservedObject var model: DashboardModel
    let activeTasks: Int
    let tint: Color
    var body: some View {
        Panel(title: "System Status", icon: "desktopcomputer", tint: tint) {
            if let h = model.host {
                HStack(alignment: .top, spacing: 12) {
                    VStack {
                        Text("\(h.health)%").font(.title3.weight(.semibold)).foregroundStyle(h.health < 60 ? Theme.danger : Theme.text)
                        Text("Health").font(.caption).foregroundStyle(Theme.muted)
                    }
                    .accessibilityElement(children: .combine)
                    VStack(alignment: .leading, spacing: 4) {
                        if h.measured {
                            ForEach(Array(h.readings.enumerated()), id: \.offset) { _, r in bar(r.label, r.percent, r.percent.map { "\($0)%" } ?? "Unavailable") }
                        } else {
                            Text("Load \(h.pressureWords), heat \(h.thermal.lowercased()).").foregroundStyle(Theme.text)
                        }
                    }
                }
                Text("\(activeTasks) task\(activeTasks == 1 ? "" : "s") active. Health is derived from pressure and heat, not measured.").font(.caption).foregroundStyle(Theme.muted)
            } else { Text("Reading…").foregroundStyle(Theme.muted) }
        }
    }
    private func bar(_ label: String, _ pct: Int?, _ text: String) -> some View {
        HStack {
            Text(label).font(.caption).frame(width: 56, alignment: .leading).foregroundStyle(Theme.muted)
            ProgressView(value: Double(pct ?? 0), total: 100).accessibilityHidden(true)
            Text(text).font(.caption).frame(width: 74, alignment: .trailing).foregroundStyle(Theme.text)
        }
        .accessibilityElement(children: .combine)
    }
}

struct AgentsPanel: View {
    @ObservedObject var model: DashboardModel
    let tint: Color
    var body: some View {
        let live = Set((model.agents?.live ?? []).map(\.profile))
        Panel(title: "Agents · \(live.count) active", icon: "person.2", tint: tint) {
            if let a = model.agents {
                if a.profiles.isEmpty { Text("No helpers are defined yet.").foregroundStyle(Theme.muted) }
                ForEach(a.profiles.prefix(8)) { p in
                    HStack {
                        Circle().fill(live.contains(p.name) ? Theme.accent : Theme.border).frame(width: 8, height: 8)
                        Text(p.name).foregroundStyle(Theme.text)
                        Spacer()
                        Text(live.contains(p.name) ? "active" : "idle").font(.caption).foregroundStyle(Theme.muted)
                    }
                    .accessibilityElement(children: .combine)
                }
            } else { Text("Reading…").foregroundStyle(Theme.muted) }
        }
    }
}

struct GoalsPanel: View {
    @ObservedObject var model: DashboardModel
    let tint: Color
    var body: some View {
        Panel(title: "Today's Goals · \(model.goals.doneCount) / \(model.goals.items.count)", icon: "checkmark.circle", tint: tint) {
            ForEach(model.goals.items) { g in
                HStack {
                    Toggle(g.text, isOn: Binding(get: { g.done }, set: { _ in model.toggleGoal(g.id) })).strikethrough(g.done)
                    Spacer()
                    Button { model.removeGoal(g.id) } label: { Image(systemName: "xmark") }.buttonStyle(.plain).accessibilityLabel("Remove goal \(g.text)")
                }
            }
            if model.goals.items.isEmpty { Text("No goals yet. They stay on this Mac.").foregroundStyle(Theme.muted) }
            TextField("+ Add goal", text: $model.draft).textFieldStyle(.plain).jarvisField().onSubmit { model.addGoal() }
            if !model.goalsProblem.isEmpty { Text(model.goalsProblem).font(.caption).foregroundStyle(Theme.danger) }
        }
    }
}

struct ProjectsPanel: View {
    @ObservedObject var model: DashboardModel
    let tint: Color
    var body: some View {
        Panel(title: "Projects", icon: "book", tint: tint) {
            if let p = model.projects {
                if p.isEmpty { Text("No projects yet: make one in Conversations.").foregroundStyle(Theme.muted) }
                ForEach(p.prefix(4)) { x in
                    VStack(alignment: .leading, spacing: 2) {
                        HStack { Text(x.name).foregroundStyle(Theme.text); Spacer()
                            Text(x.tasks > 0 ? "\(Int((Double(x.tasksDone) / Double(x.tasks) * 100).rounded()))%" : "\(x.tasks) tasks, \(x.artifacts) files").font(.caption).foregroundStyle(Theme.muted) }
                        if x.tasks > 0 { ProgressView(value: Double(x.tasksDone), total: Double(x.tasks)).accessibilityLabel("\(x.name) progress") }
                    }
                    .accessibilityElement(children: .combine)
                }
            } else { Text("Reading…").foregroundStyle(Theme.muted) }
        }
    }
}
