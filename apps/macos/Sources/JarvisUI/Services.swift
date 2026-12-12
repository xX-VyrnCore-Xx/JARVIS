import SwiftUI
import JarvisKit

/// Voice and Connections. Anything that opens the microphone or downloads a model asks first (the approval
/// dialog); the connections are read only. What Google or GitHub return is shown as plain text.
@MainActor
public final class ServicesModel: ObservableObject {
    @Published public var models: ModelsView?
    @Published public var speech = SpeechChoice()
    @Published public var voices: [SystemVoice] = []
    @Published public var wake: Bool?
    @Published public var google: GoogleView?
    @Published public var mail: MailView?
    @Published public var events: [CalendarItem]?
    @Published public var login: String?
    @Published public var repos: [GithubRepo]?
    @Published public var notes: [DotNote]?
    @Published public var dotName = "Dot"
    @Published public var dotAuto = false
    @Published public var analytics: AiAnalytics?
    @Published public var storage: StorageView?
    @Published public var message = ""
    @Published public var failed = false
    private let api: any ServicesAPI

    public init(api: any ServicesAPI) { self.api = api }

    public func refreshVoice() async {
        if let m = await run(nil, { try self.api.models() }) { models = m }
        if let s = await run(nil, { try self.api.speech() }) { speech = s }
        if let v = await run(nil, { try self.api.voices() }) { voices = v }
        if let w = await run(nil, { try self.api.wake() }) { wake = w.wake }
        // A download reports progress: read it again every two seconds while one is going.
        while models?.downloading == true {
            try? await Task.sleep(nanoseconds: 2_000_000_000)
            if Task.isCancelled { return }
            guard let m = await run(nil, { try self.api.models() }) else { return }
            models = m
        }
    }

    public func download(_ id: String) async {
        if await run("Approve the download to start it", { try self.api.requestModel(id) }) != nil { await refreshVoice() }
    }
    public func remove(_ id: String) async {
        if let m = await run("Removed", { try self.api.removeModel(id) }) { models = m }
    }
    public func choose(voice: String?, rate: Int?) async {
        if let s = await run(nil, { try self.api.setSpeech(voice: voice, rate: rate) }) { speech = s; message = ""; failed = false }
    }
    public func preview() async { _ = await run(nil, { try self.api.preview() }) }
    public func setWake(_ on: Bool) async {
        if let w = await run(on ? "Approve the wake word to switch it on" : "Wake word off", { try self.api.setWake(on) }) { wake = w.wake }
    }

    public func refreshDot() async {
        if let n = await run(nil, { try self.api.dot() }) { notes = n }
        if let s = await run(nil, { try self.api.dotName() }) { dotName = s }
        if let a = await run(nil, { try self.api.dotAutonomy() }) { dotAuto = a }
    }
    public func refreshStorage() async {
        if let v = await run(nil, { try self.api.storage() }) { storage = v }
        if let m = await run(nil, { try self.api.models() }) { models = m }
    }
    public func clearStorage(_ id: String) async {
        if let r = await run(nil, { try self.api.storageClear(id) }) {
            message = "Freed \(StorageView.words(r.freed))."; failed = false
            await refreshStorage()
        }
    }
    public func removeInstalled(_ id: String) async {
        if await run("Removed", { try self.api.removeModel(id) }) != nil { await refreshStorage() }
    }
    public func refreshAnalytics() async { if let a = await run(nil, { try self.api.analytics() }) { analytics = a } }
    public func saveBudget(_ usd: Double) async { if await run("Budget saved", { try self.api.setAnalyticsBudget(usd) }) != nil { await refreshAnalytics() } }
    public func setDotAuto(_ on: Bool) async { if let a = await run(on ? "Safe things will be done by itself" : "Only proposals now", { try self.api.dotSetAutonomy(on) }) { dotAuto = a } }
    public func renameDot(_ name: String) async { if let s = await run("Name saved", { try self.api.dotRename(name) }) { dotName = s } }
    public func actNote(_ id: String) async { if await run("Approve it in the approvals list; nothing happens before that", { try self.api.dotAct(id) }) != nil { await refreshDot() } }
    public func dismissNote(_ id: String) async { if await run(nil, { try self.api.dotDismiss(id) }) != nil { await refreshDot() } }

    public func refreshConnections() async {
        if let g = await run(nil, { try self.api.google() }) { google = g }
        while google?.waiting == true {
            try? await Task.sleep(nanoseconds: 2_000_000_000)
            if Task.isCancelled { return }
            guard let g = await run(nil, { try self.api.google() }) else { return }
            google = g
        }
    }
    public func begin(_ service: String) async { if await run(nil, { try self.api.googleBegin(service) }) != nil { await refreshConnections() } }
    public func disconnect(_ service: String) async { if await run("Disconnected", { try self.api.googleDisconnect(service) }) != nil { await refreshConnections() } }
    public func showMail() async { if let m = await run(nil, { try self.api.gmail() }) { mail = m } }
    public func showEvents() async { if let e = await run(nil, { try self.api.calendar() }) { events = e } }
    public func checkGithub() async { if let l = await run(nil, { try self.api.githubCheck() }) { login = l.login } }
    public func showRepos() async { if let r = await run(nil, { try self.api.githubRepos() }) { repos = r } }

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

struct ServicesPage: View {
    let page: ControlPage
    @ObservedObject var model: ServicesModel
    @State private var nameDraft = ""
    @ObservedObject var control: ControlModel
    let tint: Color
    @State private var clearing: StorageItem?
    @State private var removing: VoiceModel?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                if page == .storage { storagePage } else if page == .voice { voice } else if page == .dot { dotInbox } else if page == .analytics { analyticsView } else { connections }
                if !model.message.isEmpty { Text(model.message).foregroundStyle(model.failed ? Theme.danger : Theme.muted).accessibilityAddTraits(.updatesFrequently) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .task(id: page) { if page == .storage { await model.refreshStorage() } else if page == .voice { await model.refreshVoice() } else if page == .dot { await model.refreshDot() } else if page == .analytics { await model.refreshAnalytics() } else { await model.refreshConnections(); await control.refresh() } }
    }

    private var storagePage: some View {
        VStack(alignment: .leading, spacing: 12) {
            Panel(title: "Storage", icon: "internaldrive", tint: tint) {
                if let v = model.storage {
                    Text("\(StorageView.words(v.dataBytes)) is JARVIS's own data folder. Your own files, memory and keys are never listed here.").foregroundStyle(Theme.muted)
                    ForEach(v.items) { i in
                        VStack(alignment: .leading, spacing: 2) {
                            HStack { Text(i.title).foregroundStyle(Theme.text); Text(StorageView.words(i.bytes)).font(.caption).foregroundStyle(Theme.muted) }
                            Text(i.note).font(.caption).foregroundStyle(Theme.muted)
                            Button("Clear") { clearing = i }.disabled(i.bytes == 0).accessibilityLabel("Clear \(i.title)")
                        }
                    }
                } else { Text("Reading what is stored…").foregroundStyle(Theme.muted) }
            }
            Panel(title: "Voice models you installed", icon: "waveform", tint: tint) {
                let installed = (model.models?.models ?? []).filter { $0.state == "installed" }
                if installed.isEmpty { Text("No model is installed.").foregroundStyle(Theme.muted) }
                ForEach(installed) { x in
                    HStack { Text("\(x.title) (\(x.megabytes) MB)").foregroundStyle(Theme.text); Spacer()
                        Button("Remove", role: .destructive) { removing = x }.accessibilityLabel("Remove \(x.title)") }
                }
            }
        }
        .confirmationDialog("Clear this?", isPresented: Binding(get: { clearing != nil }, set: { if !$0 { clearing = nil } }), presenting: clearing) { i in
            Button("Clear \(i.title)", role: .destructive) { Task { await model.clearStorage(i.id) } }
            Button("Keep it", role: .cancel) {}
        } message: { i in Text("\(i.note) This cannot be undone.") }
        .confirmationDialog("Remove this model?", isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }), presenting: removing) { x in
            Button("Remove \(x.title)", role: .destructive) { Task { await model.removeInstalled(x.id) } }
            Button("Keep it", role: .cancel) {}
        } message: { _ in Text("The model is deleted from this Mac; you can download it again later.") }
    }

    private var voice: some View {
        VStack(alignment: .leading, spacing: 12) {
            Panel(title: "Voice models", icon: "waveform", tint: tint) {
                Text("Speech recognition runs on this Mac with Whisper.cpp after you install its model. Raw audio is not sent or saved. Model downloads start only after your approval and each file is checked against a fixed SHA-256.").font(.callout).foregroundStyle(Theme.muted)
                if let m = model.models {
                    Text("\(m.recognitionReady ? "Offline speech recognition is ready." : "Offline speech recognition is not installed.") \(m.voiceReady ? "A natural speech voice is ready." : "Speech output uses the macOS voice.")").foregroundStyle(Theme.text)
                    ForEach(m.models) { x in
                        VStack(alignment: .leading, spacing: 2) {
                            HStack { Text(x.title).foregroundStyle(Theme.text); Text(x.stateWords).font(.caption).foregroundStyle(x.state == "failed" ? Theme.danger : Theme.muted) }
                            Text("\(x.note) \(x.megabytes) MB.").font(.caption).foregroundStyle(Theme.muted)
                            if x.state == "downloading" { ProgressView(value: Double(x.percent), total: 100).accessibilityLabel("\(x.title) download") }
                            if x.state == "failed" { Text(x.error).foregroundStyle(Theme.danger) }
                            if x.state == "absent" || x.state == "failed" { Button("Download") { Task { await model.download(x.id) } }.accessibilityLabel("Download \(x.title)") }
                            if x.state == "installed" { Button("Remove", role: .destructive) { Task { await model.remove(x.id) } }.accessibilityLabel("Remove \(x.title)") }
                        }
                    }
                } else { Text("Reading the installed models…").foregroundStyle(Theme.muted) }
            }
            Panel(title: "Speaking voice", icon: "speaker.wave.2", tint: tint) {
                Text(model.voices.isEmpty ? "This system lists no voices; the default one is used." : "Choose a voice and listen to it before keeping it.").foregroundStyle(Theme.muted)
                Picker("Voice", selection: Binding(get: { model.speech.voice ?? "" }, set: { v in Task { await model.choose(voice: v, rate: nil) } })) {
                    Text("System default").tag("")
                    ForEach(model.voices) { Text("\($0.name) (\($0.lang))").tag($0.name) }
                }
                HStack {
                    Text("Speed \(model.speech.rate) words per minute").foregroundStyle(Theme.text)
                    Stepper("", value: Binding(get: { model.speech.rate }, set: { r in Task { await model.choose(voice: nil, rate: r) } }), in: 80...300, step: 10).labelsHidden()
                        .accessibilityLabel("Speed")
                    Button("Preview") { Task { await model.preview() } }
                }
            }
            Panel(title: "Wake word (experimental)", icon: "mic", tint: tint) {
                Text("Switching it on asks for your approval first; switching it off is immediate. When on, JARVIS listens to the microphone for the word \"Jarvis\" and answers in the project \"Voice\". Speech is recognised on this Mac only. macOS asks for microphone and speech permission the first time. Off by default; not tested on every Mac yet.").font(.callout).foregroundStyle(Theme.muted)
                if let w = model.wake {
                    Toggle("Listen for \"Jarvis\"", isOn: Binding(get: { w }, set: { v in Task { await model.setWake(v) } }))
                }
            }
        }
    }

    @State private var budgetDraft = ""

    private func periodLine(_ title: String, _ p: AiAnalytics.Period) -> some View {
        Text("\(title): \(p.requests) requests, \(p.inputTokens) tokens in, \(p.outputTokens) out, about \(AiAnalytics.usd(p.mixedCostMicros)) on Claude with the same routing").foregroundStyle(Theme.text)
    }

    private var analyticsView: some View {
        Panel(title: "AI analytics", icon: "chart.bar", tint: tint) {
            Text("Tokens JARVIS sent to and received from the cloud models, and what the same tokens would cost at Claude's list prices. Nothing here is charged: the cloud path runs on free credits.").font(.callout).foregroundStyle(Theme.muted)
            if let a = model.analytics {
                periodLine("Today", a.today)
                periodLine("This month", a.month)
                periodLine("All time", a.all)
                Text("This month at each Claude model").font(.headline).foregroundStyle(Theme.text)
                ForEach(a.month.claude) { c in Text("\(c.name): \(AiAnalytics.usd(c.costMicros))").foregroundStyle(Theme.text) }
                Text("Projection for 30 days, at the pace of the last \(a.basisDays) day(s): about \(AiAnalytics.usd(a.projectedMicros)) with the same routing").font(.headline).foregroundStyle(Theme.text)
                ForEach(a.projection) { c in
                    Text("\(c.name): \(AiAnalytics.usd(c.costMicros))" + (c.budgetPct.map { " (\($0) % of your budget)" } ?? "")).foregroundStyle(Theme.text)
                }
                HStack {
                    TextField("Monthly budget in USD", text: $budgetDraft).textFieldStyle(.roundedBorder).accessibilityLabel("Monthly budget in USD")
                        .onAppear { if budgetDraft.isEmpty, a.budgetMicros > 0 { budgetDraft = String(Double(a.budgetMicros) / 1_000_000) } }
                    Button("Save budget") { Task { await model.saveBudget(Double(budgetDraft.replacingOccurrences(of: ",", with: ".")) ?? 0) } }
                }
                Text("The budget only frames these figures; it does not limit anything. Prices checked \(a.pricesAsOf): list prices per million tokens, no caching or batch discounts.").font(.callout).foregroundStyle(Theme.muted)
            } else { Text("Reading the figures…").foregroundStyle(Theme.muted) }
        }
    }

    private var dotInbox: some View {
        Panel(title: "Dot inbox", icon: "sparkle", tint: tint) {
            Text("\(model.dotName) looks only at what you allow, and only reads. It leaves notes here. Nothing is changed, sent or saved until you approve it.").font(.callout).foregroundStyle(Theme.muted)
            Toggle("Let \(model.dotName) do safe things by itself", isOn: Binding(get: { model.dotAuto }, set: { v in Task { await model.setDotAuto(v) } }))
            Text(model.dotAuto ? "\(model.dotName) may set reminders and remember facts on its own, up to 10 a day, and tells you each time. Calendar, mail and anything that leaves this Mac still wait for your approval." : "Off: \(model.dotName) only proposes. Switching it on allows reminders and remembered facts without asking each time; calendar and mail still need approval.").font(.callout).foregroundStyle(Theme.muted)
            HStack {
                TextField("Name", text: $nameDraft).textFieldStyle(.roundedBorder).accessibilityLabel("Name").onAppear { if nameDraft.isEmpty { nameDraft = model.dotName } }
                Button("Save name") { Task { await model.renameDot(nameDraft) } }
            }
            if let n = model.notes {
                if n.isEmpty { Text("Nothing is waiting for you.").foregroundStyle(Theme.text) }
                ForEach(n) { x in
                    VStack(alignment: .leading, spacing: 2) {
                        HStack { Text(x.title).foregroundStyle(Theme.text); Text(x.kindWords).font(.caption).foregroundStyle(Theme.muted) }
                        if !x.body.isEmpty { Text(x.body).font(.callout).foregroundStyle(Theme.text) }
                        if !x.sources.isEmpty { Text("from \(x.sources.joined(separator: ", "))").font(.caption).foregroundStyle(Theme.muted) }
                        if let p = x.proposal { Text("Proposed: \(p)").font(.callout).foregroundStyle(Theme.text); Button("Review and approve") { Task { await model.actNote(x.id) } }.accessibilityLabel("Review and approve: \(x.title)") }
                        Button("Dismiss") { Task { await model.dismissNote(x.id) } }.accessibilityLabel("Dismiss: \(x.title)")
                    }
                }
            } else { Text("Reading the inbox…").foregroundStyle(Theme.muted) }
        }
    }

    private var connections: some View {
        VStack(alignment: .leading, spacing: 12) {
            Panel(title: "Connection keys", icon: "key", tint: tint) {
                if !control.creds.keychain { Text("Not available. \(control.creds.reason ?? "")").foregroundStyle(Theme.muted) }
                else { Text("Kept in the macOS Keychain, never shown again. GitHub is read only; Google changes things only with your approval.").font(.callout).foregroundStyle(Theme.muted) }
                ForEach(control.creds.slots.filter { $0.group == "apps" }) { slot in
                    KeyRow(slot: slot, enabled: control.creds.keychain,
                           onSave: { v in Task { await control.saveKey(slot.id, v) } },
                           onClear: { Task { await control.clearKey(slot.id) } })
                }
            }
            if control.creds.slots.contains(where: { $0.id == "connector:github" && $0.saved }) {
                Panel(title: "GitHub (read only)", icon: "chevron.left.forwardslash.chevron.right", tint: tint) {
                    Text("JARVIS can look at whose key this is and at your recent repositories. It cannot change anything on GitHub, and only asks when you press a button.").font(.callout).foregroundStyle(Theme.muted)
                    HStack { Button("Check connection") { Task { await model.checkGithub() } }; Button("Show my repositories") { Task { await model.showRepos() } } }
                    Text(model.login != nil ? "State: connected" : "State: not checked yet").font(.callout).foregroundStyle(model.login != nil ? Theme.text : Theme.muted)
                    if let l = model.login { Text("Connected as \(l).").foregroundStyle(Theme.text) }
                    if let r = model.repos {
                        if r.isEmpty { Text("No repositories were found.").foregroundStyle(Theme.muted) }
                        ForEach(r) { x in
                            HStack {
                                Text(x.name).foregroundStyle(Theme.text)
                                Text(x.isPrivate ? "private" : "public").font(.caption).foregroundStyle(x.isPrivate ? Theme.focus : Theme.muted)
                                Spacer()
                                Text("\(x.openIssues) open \(x.openIssues == 1 ? "issue" : "issues")").font(.caption).foregroundStyle(Theme.muted)
                            }
                        }
                    }
                }
            }
            if let g = model.google, g.attached {
                Panel(title: "Gmail and Google Calendar", icon: "envelope", tint: tint) {
                    Text("Save the client id and secret of your own Google OAuth client (desktop app) above, then sign in. The two read sign-ins show sender and subject and the title and time of events. The two optional sign-ins let a helper add one calendar event or save one mail draft, only after you approve the exact action. JARVIS never sends mail and never deletes anything.").font(.callout).foregroundStyle(Theme.muted)
                    if !g.client { Text("Save both Google client keys first.").foregroundStyle(Theme.focus) }
                    Text(g.step).font(.callout).foregroundStyle(Theme.muted)
                    ForEach(g.services) { s in
                        VStack(alignment: .leading, spacing: 4) {
                            HStack {
                                Text(s.name).foregroundStyle(Theme.text)
                                Text(s.words).font(.caption).foregroundStyle(s.connected ? Theme.ok : s.failed ? Theme.danger : s.state == "waiting" ? Theme.focus : Theme.muted)
                            }
                            Text(s.allows).font(.caption).foregroundStyle(Theme.muted)
                            if let st = s.state, st != "waiting", st != "connected" { Text("\(st).").foregroundStyle(Theme.danger) }
                            HStack {
                                Button(s.connected ? "Sign in again" : "Sign in") { Task { await model.begin(s.service) } }.disabled(!g.client || g.waiting)
                                if s.connected { Button("Disconnect") { Task { await model.disconnect(s.service) } } }
                                if s.connected && s.service == "gmail" { Button("Show unread mail") { Task { await model.showMail() } } }
                                if s.connected && s.service == "calendar" { Button("Show next events") { Task { await model.showEvents() } } }
                            }
                        }
                    }
                    if let m = model.mail {
                        Text("\(m.unread) unread").foregroundStyle(Theme.text)
                        ForEach(m.messages) { x in Text("\(x.from): \(x.subject)").font(.callout).foregroundStyle(Theme.muted) }
                    }
                    if let e = model.events {
                        if e.isEmpty { Text("No upcoming events.").foregroundStyle(Theme.muted) }
                        ForEach(e) { x in Text("\(x.start): \(x.title)").font(.callout).foregroundStyle(Theme.muted) }
                    }
                }
            }
        }
    }
}
