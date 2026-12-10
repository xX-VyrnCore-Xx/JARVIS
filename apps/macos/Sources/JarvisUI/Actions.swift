import SwiftUI
import JarvisKit

/// Files, Commands and Delegate. Everything here only ASKS: the exact request waits in the approval
/// dialog. What files and programs return is data and is shown as plain text.
@MainActor
public final class ActionsModel: ObservableObject {
    @Published public var tools: ToolsStatus?
    @Published public var dir: String?
    @Published public var listing: FsListing?
    @Published public var file: (path: String, text: String, eof: Bool)?
    @Published public var matches: [FsMatch]?
    @Published public var draft = ""
    @Published public var asked: Requested?
    @Published public var result: CommandResult?
    @Published public var agent: AgentView?
    @Published public var message = ""
    @Published public var failed = false
    private let api: any ActionsAPI

    public init(api: any ActionsAPI) { self.api = api }

    public var folders: [String] { (tools?.enabled ?? false) ? tools!.folders : [] }

    public func refresh() async {
        if let t = await run(nil, { try self.api.tools() }) { tools = t }
        if let a = await run(nil, { try self.api.agent() }) { agent = a }
    }

    public func open(_ path: String) async {
        if let l = await run(nil, { try self.api.list(path) }) { dir = path; listing = l; file = nil; matches = nil }
    }

    public func openFile(_ path: String) async {
        if let r = await run(nil, { try self.api.read(path) }) { file = (path, r.text, r.eof); draft = r.text }
    }

    public func search(byText: Bool, _ query: String) async {
        guard let d = dir, !query.trimmingCharacters(in: .whitespaces).isEmpty else { return }
        if let m = await run(nil, { try self.api.search(d, byText: byText, query) }) { matches = m }
    }

    public func askFolder(_ path: String) async {
        if let r = await run(nil, { try self.api.requestFolder(path) }) { say(r) }
    }

    public func removeFolder(_ path: String) async {
        if let t = await run("Folder removed", { try self.api.removeFolder(path) }) { tools = t; if dir == path { dir = nil; listing = nil; file = nil } }
    }

    public func setCloud(_ path: String, on: Bool) async {
        if let r = await run(nil, { try self.api.setFolderCloud(path, on: on) }) {
            if let r { say(r) } else { message = on ? "" : "The cloud model no longer sees results from there."; failed = false }
            await refresh()
        }
    }

    public func ask(_ change: FileChange) async {
        if let r = await run(nil, { try self.api.requestChange(change) }) { say(r) }
    }

    public func askCommand(_ r: CommandRequest) async {
        result = nil
        if let q = await run(nil, { try self.api.requestCommand(r) }) { asked = q; say(q) }
    }

    public func showResult() async {
        guard let a = asked else { return }
        do { result = try await Task.detached { try self.api.commandResult(a.approval) }.value; message = ""; failed = false }
        catch { message = "There is no result yet: approve the command first."; failed = true }
    }

    public func startAgent(role: String, goal: String) async {
        if await run("Started. Anything that changes something waits for your approval.", { try self.api.startAgent(role: role, goal: goal) }) != nil { await pollAgent() }
    }

    public func stopAgent() async {
        if await run("Stopping at the next step.", { try self.api.stopAgent() }) != nil { await refresh() }
    }

    /// While a run is going, read it every second; it stops by itself when the run ends.
    public func pollAgent() async {
        for _ in 0..<600 {
            if let a = await run(nil, { try self.api.agent() }) { agent = a; if !(a.run?.running ?? false) { return } } else { return }
            try? await Task.sleep(nanoseconds: 1_000_000_000)
            if Task.isCancelled { return }
        }
    }

    private func say(_ r: Requested) { message = "\(r.summary) Waiting for your approval."; failed = false }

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

struct ActionPage: View {
    let page: ControlPage
    @ObservedObject var model: ActionsModel
    let tint: Color
    @State private var folder = ""
    @State private var name = ""
    @State private var content = ""
    @State private var dirName = ""
    @State private var moveTo = ""
    @State private var query = ""
    @State private var byText = false
    @State private var program = ""
    @State private var args = ""
    @State private var cwd = ""
    @State private var timeout = "30"
    @State private var write = false
    @State private var role = ""
    @State private var goal = ""

    private func join(_ base: String, _ n: String) -> String { base.hasSuffix("/") ? base + n : base + "/" + n }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                switch page {
                case .files: files
                case .commands: commands
                case .delegate: delegate
                default: EmptyView()
                }
                if !model.message.isEmpty { Text(model.message).foregroundStyle(model.failed ? Theme.danger : Theme.muted).accessibilityAddTraits(.updatesFrequently) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .task {
            await model.refresh()
            if model.agent?.run?.running == true { await model.pollAgent() }
        }
    }

    private var files: some View {
        VStack(alignment: .leading, spacing: 12) {
            Panel(title: "Allowed folders", icon: "folder", tint: tint) {
                Text("JARVIS can read and search only inside the folders you allow. Creating, replacing, moving and deleting always wait for your approval, and passwords, keys and similar files stay locked.").font(.callout).foregroundStyle(Theme.muted)
                if model.folders.isEmpty { Text("No folder is allowed yet.").foregroundStyle(Theme.text) }
                ForEach(model.folders, id: \.self) { f in
                    HStack {
                        Text(f).font(.callout.monospaced()).foregroundStyle(Theme.text)
                        Spacer()
                        Button("Browse") { Task { await model.open(f) } }.accessibilityLabel("Open \(f)")
                        Toggle("Cloud model may see results", isOn: Binding(get: { model.tools?.cloudFolders.contains(f) ?? false }, set: { v in Task { await model.setCloud(f, on: v) } }))
                            .accessibilityLabel("Send results from \(f) to the cloud model")
                        if model.tools?.ownerFolders.contains(f) ?? false { Button("Remove", role: .destructive) { Task { await model.removeFolder(f) } }.accessibilityLabel("Remove \(f)") }
                    }
                }
                HStack {
                    TextField("Folder to allow (full path)", text: $folder).textFieldStyle(.roundedBorder).autocorrectionDisabled()
                    Button("Ask to allow") { let f = folder.trimmingCharacters(in: .whitespaces); folder = ""; Task { await model.askFolder(f) } }.disabled(folder.trimmingCharacters(in: .whitespaces).isEmpty)
                }
            }
            if let d = model.dir, let l = model.listing {
                Panel(title: d, icon: "folder.badge.gearshape", tint: tint) {
                    if !model.folders.contains(d) { Button("Up") { Task { await model.open((d as NSString).deletingLastPathComponent) } } }
                    if l.entries.isEmpty { Text("Empty.").foregroundStyle(Theme.muted) }
                    ForEach(l.entries, id: \.self) { n in
                        if l.dirs.contains(n) { Button("\(n)/") { Task { await model.open(join(d, n)) } }.buttonStyle(.link) }
                        else { Button(n) { Task { await model.openFile(join(d, n)) } }.buttonStyle(.link) }
                    }
                    HStack {
                        Picker("Search by", selection: $byText) { Text("file name").tag(false); Text("text inside").tag(true) }.frame(maxWidth: 240)
                        TextField("Search for", text: $query).textFieldStyle(.roundedBorder).onSubmit { Task { await model.search(byText: byText, query) } }
                        Button("Search") { Task { await model.search(byText: byText, query) } }
                    }
                    if let m = model.matches {
                        if m.isEmpty { Text("Nothing found.").foregroundStyle(Theme.muted) }
                        ForEach(m) { x in
                            Button("\(x.path)\(x.line > 0 ? ":\(x.line)" : "")") { Task { await model.openFile(join(d, x.path)) } }.buttonStyle(.link)
                            if !x.snippet.isEmpty { Text(x.snippet).font(.caption).foregroundStyle(Theme.muted) }
                        }
                    }
                    Divider()
                    HStack {
                        TextField("New file name", text: $name).textFieldStyle(.roundedBorder)
                        TextField("Content", text: $content).textFieldStyle(.roundedBorder)
                        Button("Ask to create the file") { let n = name.trimmingCharacters(in: .whitespaces); let c = content; name = ""; content = ""; Task { await model.ask(.create(path: join(d, n), content: c)) } }.disabled(name.trimmingCharacters(in: .whitespaces).isEmpty)
                    }
                    HStack {
                        TextField("New folder name", text: $dirName).textFieldStyle(.roundedBorder)
                        Button("Ask to create the folder") { let n = dirName.trimmingCharacters(in: .whitespaces); dirName = ""; Task { await model.ask(.mkdir(path: join(d, n))) } }.disabled(dirName.trimmingCharacters(in: .whitespaces).isEmpty)
                    }
                }
            }
            if let f = model.file {
                Panel(title: (f.path as NSString).lastPathComponent, icon: "doc.text", tint: tint) {
                    // File text is data: plain text, never interpreted.
                    Text(f.text).font(.callout.monospaced()).foregroundStyle(Theme.text).textSelection(.enabled)
                    if !f.eof { Text("Only the first part is shown, so it cannot be replaced from here.").font(.callout).foregroundStyle(Theme.muted) }
                    else {
                        TextEditor(text: $model.draft).frame(minHeight: 80).font(.callout.monospaced())
                        Button("Ask to replace the content") { Task { await model.ask(.write(path: f.path, content: model.draft)) } }
                    }
                    HStack {
                        TextField("Move to (full path)", text: $moveTo).textFieldStyle(.roundedBorder)
                        Button("Ask to move") { let t = moveTo.trimmingCharacters(in: .whitespaces); moveTo = ""; Task { await model.ask(.move(path: f.path, to: t)) } }.disabled(moveTo.trimmingCharacters(in: .whitespaces).isEmpty)
                        Button("Ask to move to the Trash", role: .destructive) { Task { await model.ask(.delete(path: f.path)) } }
                    }
                }
            }
        }
    }

    private var commands: some View {
        Panel(title: "Run a program", icon: "terminal", tint: tint) {
            if !Platform.programsRunHere {
                Text("Programs do not run on the Mac yet. They start only inside an isolation boundary, and the macOS one (App Sandbox and XPC) is not built: the core refuses to start any program here. Nothing can be asked from this page until then.").foregroundStyle(Theme.focus)
            } else {
                Text("Nothing runs until you approve the exact command. It runs with no network and can read only the working folder (and write there only if you tick the box). Dangerous commands are refused outright.").font(.callout).foregroundStyle(Theme.muted)
            }
            if !Platform.programsRunHere { EmptyView() }
            else if model.folders.isEmpty { Text("No folder is allowed yet: allow one in Files first.").foregroundStyle(Theme.muted) }
            else {
                TextField("Program (a full path)", text: $program).textFieldStyle(.roundedBorder).autocorrectionDisabled()
                Text("Arguments, one per line").font(.caption).foregroundStyle(Theme.muted)
                TextEditor(text: $args).frame(height: 70).font(.callout.monospaced())
                Picker("Working folder", selection: Binding(get: { cwd.isEmpty ? model.folders[0] : cwd }, set: { cwd = $0 })) { ForEach(model.folders, id: \.self) { Text($0).tag($0) } }
                TextField("Stop after (seconds, 1 to 120)", text: $timeout).textFieldStyle(.roundedBorder).frame(maxWidth: 260)
                Toggle("May change files in the working folder", isOn: $write)
                Button("Ask to run") {
                    let a = args.split(separator: "\n", omittingEmptySubsequences: true).map(String.init)
                    Task { await model.askCommand(CommandRequest(program: program.trimmingCharacters(in: .whitespaces), args: a, cwd: cwd.isEmpty ? model.folders[0] : cwd, timeoutS: Int(timeout) ?? 30, write: write)) }
                }.disabled(program.trimmingCharacters(in: .whitespaces).isEmpty)
            }
            if model.asked != nil { Button("Show the result") { Task { await model.showResult() } } }
            if let r = model.result {
                Text(r.headline).foregroundStyle(r.state == "failed" ? Theme.danger : Theme.text)
                if !r.stdout.isEmpty { Text("Output").font(.headline).foregroundStyle(Theme.text); Text(r.stdout).font(.callout.monospaced()).foregroundStyle(Theme.text).textSelection(.enabled) }
                if !r.stderr.isEmpty { Text("Errors").font(.headline).foregroundStyle(Theme.text); Text(r.stderr).font(.callout.monospaced()).foregroundStyle(Theme.muted).textSelection(.enabled) }
            }
        }
    }

    private var delegate: some View {
        Panel(title: "Delegate to an agent", icon: "person.crop.circle.badge.checkmark", tint: tint) {
            Text("Describe a goal and pick a role. The agent uses the cloud model, at most 12 steps and 5 minutes, only the tools of its role, and only inside the folders you allowed. Anything that changes something waits for your approval.").font(.callout).foregroundStyle(Theme.muted)
            if let a = model.agent {
                if !a.cloud { Text("The cloud model is not set up: connect it in Cloud AI first.").foregroundStyle(Theme.focus) }
                let running = a.run?.running ?? false
                Picker("Role", selection: Binding(get: { role.isEmpty ? (a.roles.first?.name ?? "") : role }, set: { role = $0 })) { ForEach(a.roles) { Text($0.name).tag($0.name) } }.disabled(running)
                TextEditor(text: $goal).frame(height: 70).disabled(running).accessibilityLabel("Goal")
                if running { Button("Stop", role: .destructive) { Task { await model.stopAgent() } } }
                else {
                    Button("Start") { Task { await model.startAgent(role: role.isEmpty ? (a.roles.first?.name ?? "") : role, goal: goal.trimmingCharacters(in: .whitespacesAndNewlines)) } }
                        .disabled(!a.cloud || goal.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || a.roles.isEmpty)
                }
                if let run = a.run {
                    Divider()
                    Text(run.headline).font(.headline).foregroundStyle(Theme.text)
                    Text(run.goal).foregroundStyle(Theme.muted)
                    ForEach(run.steps) { s in
                        VStack(alignment: .leading, spacing: 2) {
                            Text("\(s.by.isEmpty ? "" : s.by + ": ")\(s.tool) \(s.target) — \(s.outcome)\(s.withheld ? " (kept from the cloud model)" : "")").foregroundStyle(Theme.text)
                            if !s.shown.isEmpty { DisclosureGroup("Result") { Text(s.shown).font(.callout.monospaced()).foregroundStyle(Theme.muted).textSelection(.enabled) } }
                        }
                    }
                    if !run.running, let r = run.reason, run.ending != "done" { Text(r).foregroundStyle(Theme.danger) }
                    if let ans = run.answer { Text("Answer").font(.headline).foregroundStyle(Theme.text); Text(ans).foregroundStyle(Theme.text).textSelection(.enabled) }
                }
            } else { Text("Reading…").foregroundStyle(Theme.muted) }
        }
    }
}
