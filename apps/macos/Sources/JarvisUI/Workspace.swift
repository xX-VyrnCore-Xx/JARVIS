import SwiftUI
import JarvisKit

/// Projects, their conversations and the box to talk. Calls run off the main thread; a failure is words.
@MainActor
public final class WorkspaceModel: ObservableObject {
    @Published public var projects: [ProjectSummary] = []
    @Published public var selected: ProjectView?
    @Published public var draft = ""
    @Published public var newName = ""
    @Published public var thinking = false
    @Published public var message = ""
    @Published public var failed = false
    private let api: any WorkspaceAPI
    private var conversation: String?

    public init(api: any WorkspaceAPI) { self.api = api }

    public func refresh() async {
        if let p = await run({ try self.api.projects() }) { projects = p }
        if let s = selected { await open(s.id) }
    }

    public func open(_ id: String) async {
        if let v = await run({ try self.api.project(id) }) {
            selected = v
            if conversation == nil || !v.conversations.contains(where: { $0.id == conversation }) { conversation = v.conversations.last?.id }
        }
    }

    public func create() async {
        let name = newName.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { fail("Type a project name first."); return }
        if let id = await run({ try self.api.createProject(name: name) }) {
            newName = ""; conversation = nil
            await refresh(); await open(id)
        }
    }

    public func send() async {
        let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let project = selected?.id, !text.isEmpty, !thinking else { return }
        draft = ""; thinking = true; message = ""
        let conv = conversation
        defer { thinking = false }
        do {
            let r = try await Task.detached { try self.api.say(project: project, conversation: conv, text: text) }.value
            conversation = r.conversation.isEmpty ? conv : r.conversation
            failed = false
        } catch {
            // The owner's words are kept by the core even when no answer comes; show them and say why.
            if case ClientError.refused(_, let m) = error, !m.isEmpty { fail("No answer: \(m)") } else { fail("No answer. Check the core and the cloud settings.") }
        }
        await open(project)
    }

    var messages: [ChatMessage] {
        guard let s = selected else { return [] }
        return (s.conversations.first { $0.id == conversation } ?? s.conversations.last)?.messages ?? []
    }

    private func fail(_ words: String) { message = words; failed = true }

    private func run<T: Sendable>(_ work: @escaping @Sendable () throws -> T) async -> T? {
        do { return try await Task.detached(priority: .userInitiated) { try work() }.value }
        catch { fail("That did not work. Check that the core is running and try again."); return nil }
    }
}

struct WorkspaceView: View {
    @ObservedObject var model: WorkspaceModel
    let tint: Color

    var body: some View {
        HStack(alignment: .top, spacing: 14) {
            Panel(title: "Projects", icon: "folder", tint: tint) {
                HStack {
                    TextField("New project", text: $model.newName).textFieldStyle(.plain).jarvisField().onSubmit { Task { await model.create() } }
                    Button("Create") { Task { await model.create() } }
                }
                if model.projects.isEmpty { Text("No projects yet.").foregroundStyle(Theme.muted) }
                ForEach(model.projects) { p in
                    Button { Task { await model.open(p.id) } } label: {
                        HStack {
                            Text(p.name).frame(maxWidth: .infinity, alignment: .leading)
                            if p.tasks > 0 { Text("\(p.tasksDone)/\(p.tasks)").font(.caption).foregroundStyle(Theme.muted) }
                        }
                        .padding(6)
                        .background(model.selected?.id == p.id ? tint.opacity(0.18) : Color.clear, in: RoundedRectangle(cornerRadius: 6))
                    }
                    .buttonStyle(.plain).foregroundStyle(Theme.text)
                    .accessibilityAddTraits(model.selected?.id == p.id ? .isSelected : [])
                }
            }
            .frame(width: 260)
            Panel(title: model.selected?.name ?? "Conversation", icon: "bubble.left.and.bubble.right", tint: tint) {
                if model.selected == nil {
                    Text("Pick or create a project to talk.").foregroundStyle(Theme.muted)
                } else {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 8) {
                            if model.messages.isEmpty { Text("Nothing said yet.").foregroundStyle(Theme.muted) }
                            ForEach(model.messages) { m in
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(m.fromOwner ? "You" : "JARVIS").font(.caption).foregroundStyle(m.fromOwner ? Theme.muted : tint)
                                    // The owner's own words stay plain text. JARVIS's replies are drawn from a fixed
                                    // set of blocks (headings, lists, tables, code); nothing in them is run or followed.
                                    if m.fromOwner { Text(m.body).foregroundStyle(Theme.text).textSelection(.enabled) } else { MarkdownView(m.body) }
                                }
                                .accessibilityElement(children: .combine)
                            }
                            if model.thinking { Text("JARVIS is thinking…").foregroundStyle(Theme.muted).accessibilityAddTraits(.updatesFrequently) }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .frame(minHeight: 240)
                    HStack {
                        TextField("Say something", text: $model.draft).textFieldStyle(.plain).jarvisField().onSubmit { Task { await model.send() } }
                        Button("Send") { Task { await model.send() } }.disabled(model.thinking || model.draft.isEmpty)
                    }
                    if !model.message.isEmpty { Text(model.message).foregroundStyle(model.failed ? Theme.danger : Theme.muted) }
                }
            }
        }
        .task { await model.refresh() }
    }
}
