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

    @State private var tray = false

    public init(view: CoreView, link: CoreLink, onDecide: @escaping (String, Bool) -> Void, onCancel: @escaping (String) -> Void, onControl: (() -> Void)? = nil, dashboard: DashboardModel? = nil) {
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
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("JARVIS")
    }

    private var header: some View {
        HStack {
            Text("JARVIS").font(.system(size: 20, weight: .semibold, design: .rounded)).foregroundStyle(Theme.text)
            Spacer()
            HStack(spacing: 8) {
                Circle().fill(tint).frame(width: 9, height: 9).shadow(color: tint.opacity(0.8), radius: 5)
                Text(status).font(.callout).foregroundStyle(Theme.muted)
            }
            .padding(.horizontal, 13).padding(.vertical, 4)
            .background(.ultraThinMaterial, in: Capsule())
            .overlay(Capsule().stroke(Theme.border.opacity(0.55)))
        }
    }

    private var bar: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                let n = activeCount(view.tasks)
                Button { tray.toggle() } label: { Label(n > 0 ? "Activity (\(n))" : "Activity", systemImage: "bolt") }
                    .accessibilityHint(tray ? "Hide recent work" : "Show recent work")
                if let onControl {
                    Button { onControl() } label: { Label("Control Center", systemImage: "shield") }
                }
                Spacer()
            }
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
            Panel(title: "Recent activity", icon: "bolt", tint: tint) {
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
            Panel(title: "Notices", icon: "exclamationmark.bubble", tint: tint) {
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
        VStack(spacing: 14) {
            Spacer()
            ZStack {
                Circle().stroke(tint.opacity(0.35), lineWidth: 2).frame(width: 220, height: 220)
                Circle().fill(RadialGradient(colors: [tint.opacity(0.55), tint.opacity(0.05)], center: .center, startRadius: 4, endRadius: 100))
                    .frame(width: 180, height: 180)
                    .shadow(color: tint.opacity(0.6), radius: 24)
            }
            .accessibilityHidden(true)
            Text(status).font(.title3).foregroundStyle(Theme.muted).accessibilityHidden(true)
            if let p = problemLine(view.incidents.count) {
                Text(p).foregroundStyle(Theme.danger).accessibilityAddTraits(.isStaticText)
            }
            HStack(spacing: 12) {
                Image(systemName: view.listening ? "mic.fill" : "mic.slash").foregroundStyle(view.listening ? tint : Theme.muted)
                Image(systemName: view.speaking ? "speaker.wave.2.fill" : "speaker.slash").foregroundStyle(view.speaking ? tint : Theme.muted)
            }
            .font(.title3)
            Spacer()
        }
        .frame(maxWidth: .infinity)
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
            Label(title.uppercased(), systemImage: icon)
                .font(.caption.weight(.semibold)).tracking(1.2).foregroundStyle(Theme.text)
            content()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 14).padding(.vertical, 10)
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(Theme.border.opacity(0.55)))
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
