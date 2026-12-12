import SwiftUI
import JarvisKit

/// The Core Interface, laid out as on Windows: a header (brand and status chip), a button bar, then three
/// columns (left panels, the stage with the avatar and status, right panels). Decisions arrive as a dialog.
public struct CoreScreen: View {
    public var view: CoreView
    public var link: CoreLink
    public var onDecide: (String, Bool) -> Void
    public var onCancel: (String) -> Void
    public var onControl: (() -> Void)?
    public var dashboard: DashboardModel?
    public var onOpen: ((ControlPage) -> Void)?

    @State private var tray = false
    @State private var draft = ""

    public init(view: CoreView, link: CoreLink, onDecide: @escaping (String, Bool) -> Void, onCancel: @escaping (String) -> Void, onControl: (() -> Void)? = nil, dashboard: DashboardModel? = nil, onOpen: ((ControlPage) -> Void)? = nil) {
        self.onOpen = onOpen
        self.view = view; self.link = link; self.onDecide = onDecide; self.onCancel = onCancel; self.onControl = onControl; self.dashboard = dashboard
    }

    private var mood: Mood { view.mood }
    private var status: String { statusLine(mood: mood, link: link) }
    private var tint: Color { Theme.tint(mood) }

    public var body: some View {
        ZStack {
            Theme.bg.ignoresSafeArea()
            RadialGradient(colors: [tint.opacity(0.22), .clear], center: .center, startRadius: 10, endRadius: 420)
                .ignoresSafeArea()
            VStack(spacing: 16) {
                header
                bar
                HStack(alignment: .top, spacing: 16) {
                    leftColumn
                    stage
                    rightColumn
                }
                .frame(maxHeight: .infinity)
            }
            .padding(20)
            if let d = dashboard { Color.clear.frame(width: 0, height: 0).task { await d.keepFresh() } }
            if let a = view.approvals.first {
                Color.black.opacity(0.55).ignoresSafeArea()
                DecisionDialog(approval: a, tint: tint, onDecide: onDecide)
                    .transition(.scale(scale: 0.96).combined(with: .opacity))
            }
        }
        .animation(.easeOut(duration: 0.18), value: view.approvals.first?.id)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("JARVIS")
        .buttonStyle(.jarvis)
    }

    private var header: some View {
        HStack(spacing: 18) {
            Text("JARVIS").font(.system(size: 20, weight: .semibold, design: .rounded)).tracking(2).foregroundStyle(Theme.text)
            Spacer(minLength: 8)
            HStack(spacing: 4) {
                Label("Overview", systemImage: "square.grid.2x2")
                    .padding(.horizontal, 14).padding(.vertical, 7)
                    .background(tint.opacity(0.2), in: Capsule())
                    .overlay(Capsule().stroke(tint.opacity(0.45)))
                    .foregroundStyle(Theme.text)
                    .accessibilityAddTraits(.isSelected)
                tab("Activity", "waveform.path.ecg") { tray.toggle() }
                tab("Conversations", "bubble.left") { open(.chat) }
                tab("Agents", "person.2") { open(.agents) }
                tab("Memory", "brain") { open(.memory) }
                tab("Settings", "gearshape") { onControl?() }
            }
            Spacer(minLength: 8)
            HStack(spacing: 8) {
                Circle().fill(tint).frame(width: 9, height: 9).shadow(color: tint.opacity(0.8), radius: 5)
                Text(fine ? "All Systems Operational" : status).font(.callout).foregroundStyle(Theme.text)
            }
            .padding(.horizontal, 13).padding(.vertical, 5)
            .background(.ultraThinMaterial, in: Capsule())
            .overlay(Capsule().stroke(Theme.border.opacity(0.55)))
            Button { onControl?() } label: { Image(systemName: "bell") }
                .buttonStyle(.plain).foregroundStyle(Theme.muted)
                .accessibilityLabel("\(view.notices.count) notices")
                .overlay(alignment: .topTrailing) {
                    if !view.notices.isEmpty {
                        Text("\(view.notices.count)").font(.caption2.weight(.bold)).foregroundStyle(Theme.onAccent)
                            .padding(.horizontal, 4).background(Theme.danger, in: Capsule()).offset(x: 8, y: -6)
                            .accessibilityHidden(true)
                    }
                }
            TimelineView(.periodic(from: .now, by: 20)) { ctx in
                VStack(alignment: .trailing, spacing: 0) {
                    Text(ctx.date, format: .dateTime.hour().minute()).font(.title3.weight(.medium)).foregroundStyle(Theme.text)
                    Text(ctx.date, format: .dateTime.weekday(.abbreviated).day().month(.abbreviated)).font(.caption).foregroundStyle(Theme.muted)
                }
                .accessibilityElement(children: .combine)
            }
        }
    }

    private var fine: Bool { link == .live && mood != .error && mood != .attention }

    private func open(_ p: ControlPage) { if let onOpen { onOpen(p) } else { onControl?() } }

    private func tab(_ title: String, _ icon: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) { Label(title, systemImage: icon).padding(.horizontal, 12).padding(.vertical, 7) }
            .buttonStyle(.plain).foregroundStyle(Theme.muted)
    }

    private var bar: some View {
        VStack(alignment: .leading, spacing: 8) {
            if tray {
                Panel(title: "Recent work", icon: "bolt", tint: tint) {
                    if view.tasks.isEmpty {
                        Text("Nothing has run yet.").foregroundStyle(Theme.muted)
                    } else {
                        ForEach(view.tasks.prefix(20), id: \.id) { t in
                            HStack {
                                Text(t.id).font(.system(.callout, design: .monospaced)).foregroundStyle(Theme.muted)
                                Text(t.state).foregroundStyle(Theme.text)
                                Spacer()
                                if t.state == "RUNNING" || t.state == "QUEUED" {
                                    Button("Cancel") { onCancel(t.id) }
                                }
                            }
                        }
                    }
                }
            }
        }
        .buttonStyle(.bordered)
        .tint(tint)
    }

    private var leftColumn: some View {
        VStack(spacing: 12) {
            if let d = dashboard { SystemPanel(model: d, activeTasks: activeCount(view.tasks), tint: tint); AgentsPanel(model: d, tint: tint) }
            else { placeholder("System"); placeholder("Agents") }
            Panel(title: "Recent Activity", icon: "bolt", tint: tint) {
                if view.activity.isEmpty {
                    Text("Nothing has run yet.").foregroundStyle(Theme.muted)
                } else {
                    ForEach(view.activity, id: \.id) { row in
                        HStack(spacing: 8) {
                            Circle().fill(color(row.tone)).frame(width: 8, height: 8)
                            Text(row.id).font(.system(.callout, design: .monospaced)).foregroundStyle(Theme.text)
                            Spacer()
                            Text(row.words).font(.caption).foregroundStyle(Theme.muted)
                        }
                    }
                }
            }
            Spacer(minLength: 0)
        }
        .frame(width: 280)
    }

    private var rightColumn: some View {
        VStack(spacing: 12) {
            if let d = dashboard { GoalsPanel(model: d, tint: tint); ProjectsPanel(model: d, tint: tint) }
            else { placeholder("Goals"); placeholder("Projects") }
            Panel(title: "Notifications", icon: "exclamationmark.bubble", tint: tint) {
                if view.notices.isEmpty {
                    Text("Nothing new.").foregroundStyle(Theme.muted)
                } else {
                    ForEach(view.notices, id: \.key) { n in
                        VStack(alignment: .leading, spacing: 1) {
                            Text(n.title).font(.caption).foregroundStyle(Theme.muted)
                            Text(n.text).foregroundStyle(Theme.text)
                        }
                    }
                }
            }
            Spacer(minLength: 0)
        }
        .frame(width: 280)
    }

    private func placeholder(_ title: String) -> some View {
        Panel(title: title, icon: "circle.grid.2x2", tint: tint) {
            Text("—").foregroundStyle(Theme.muted)
        }
    }

    private func color(_ tone: Tone) -> Color {
        switch tone {
        case .ok: return Theme.accent
        case .warn: return Theme.focus
        case .idle: return Theme.border
        }
    }

    private var stage: some View {
        VStack(spacing: 12) {
            Spacer()
            Orb(mood: mood, speaking: view.speaking, tint: tint)
                .background(alignment: .bottom) { rings.offset(y: 26) }
                .padding(.bottom, 24)
            Text(status).font(.callout).foregroundStyle(tint).accessibilityHidden(true)
            Text("How can I help you today?").font(.system(size: 30, weight: .light)).foregroundStyle(Theme.text).accessibilityHidden(true)
            if let p = problemLine(view.incidents.count) {
                Text(p).foregroundStyle(Theme.danger).accessibilityAddTraits(.isStaticText)
            }
            askBox
            HStack(spacing: 10) {
                chip("Research", "magnifyingglass", "Research: ")
                chip("Code", "chevron.left.forwardslash.chevron.right", "Write code: ")
                chip("Plan", "list.clipboard", "Make a plan for: ")
                chip("Automate", "bolt", "Automate: ")
            }
            Spacer()
        }
        .frame(maxWidth: .infinity)
    }

    private var rings: some View {
        ZStack {
            ForEach(0..<4, id: \.self) { i in
                Ellipse().stroke(tint.opacity(0.6 - 0.13 * Double(i)), lineWidth: 1.5)
                    .frame(width: 150 + CGFloat(i) * 90, height: 30 + CGFloat(i) * 22)
                    .shadow(color: tint.opacity(0.45), radius: 8)
            }
        }
        .accessibilityHidden(true)
    }

    private var askBox: some View {
        HStack(spacing: 10) {
            Image(systemName: "paperclip").foregroundStyle(Theme.muted)
            TextField("Ask JARVIS anything…", text: $draft).textFieldStyle(.plain).foregroundStyle(Theme.text)
                .accessibilityLabel("Ask JARVIS")
                .onSubmit { send() }
            Image(systemName: view.listening ? "mic.fill" : "mic.slash").foregroundStyle(view.listening ? tint : Theme.muted)
                .accessibilityLabel(view.listening ? "Microphone open" : "Microphone off")
            Button { send() } label: {
                Image(systemName: "arrow.up").font(.body.weight(.bold)).foregroundStyle(Theme.onAccent)
                    .frame(width: 34, height: 34).background(tint, in: Circle())
            }
            .buttonStyle(.plain).accessibilityLabel("Send")
            .disabled(draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || dashboard == nil)
        }
        .padding(.leading, 16).padding(.trailing, 6).padding(.vertical, 6)
        .background(.ultraThinMaterial, in: Capsule())
        .overlay(Capsule().stroke(tint.opacity(0.5)))
        .shadow(color: tint.opacity(0.25), radius: 12)
        .frame(maxWidth: 520)
        .overlay(alignment: .bottom) {
            if let d = dashboard, !d.askProblem.isEmpty { Text(d.askProblem).font(.caption).foregroundStyle(Theme.danger).offset(y: 22) }
        }
    }

    private func chip(_ title: String, _ icon: String, _ prefix: String) -> some View {
        Button { draft = prefix } label: {
            Label(title, systemImage: icon).padding(.horizontal, 14).padding(.vertical, 7)
                .background(.ultraThinMaterial, in: Capsule()).overlay(Capsule().stroke(Theme.border.opacity(0.55)))
        }
        .buttonStyle(.plain).foregroundStyle(Theme.text)
    }

    private func send() {
        guard let d = dashboard else { return }
        let t = draft
        Task { if await d.ask(t) { draft = ""; open(.chat) } }
    }
}

/// A HUD panel: a titled card with a soft glow in the mood's tint.
struct Panel<Content: View>: View {
    let title: String
    let icon: String
    let tint: Color
    @ViewBuilder var content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Label(title, systemImage: icon)
                .font(.headline).foregroundStyle(Theme.text)
            content()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 16).padding(.vertical, 12)
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 16))
        .overlay(RoundedRectangle(cornerRadius: 16).stroke(Theme.border.opacity(0.5)))
        .shadow(color: tint.opacity(0.12), radius: 10)
    }
}

/// The owner's decision: what is asked, and Allow / Deny. It blocks the screen until answered.
struct DecisionDialog: View {
    let approval: ApprovalRow
    let tint: Color
    let onDecide: (String, Bool) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Your decision is needed").font(.title3.weight(.semibold)).foregroundStyle(Theme.text)
            Text(approval.summary).foregroundStyle(Theme.text)
            Text(approval.tool).font(.system(.callout, design: .monospaced)).foregroundStyle(Theme.muted)
            HStack {
                Spacer()
                Button("Deny") { onDecide(approval.id, false) }.buttonStyle(.bordered)
                Button("Allow") { onDecide(approval.id, true) }.buttonStyle(.borderedProminent).tint(tint)
            }
        }
        .padding(24)
        .frame(maxWidth: 520)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).stroke(tint, lineWidth: 2))
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
    }
}
