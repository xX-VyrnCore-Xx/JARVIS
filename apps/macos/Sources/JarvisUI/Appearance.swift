import SwiftUI
import JarvisKit

/// The owner's look choice, remembered in `appearance.json`. A failed save is said in words; the choice
/// still applies for this run.
@MainActor
public final class AppearanceModel: ObservableObject {
    @Published public var prefs: AppearancePrefs
    @Published public var message = ""
    private let store: AppearanceStore?

    public init(store: AppearanceStore?) {
        self.store = store
        prefs = store?.load() ?? AppearancePrefs()
    }

    public func set(theme: ThemeName? = nil, followSystem: Bool? = nil) {
        if let theme { prefs.theme = theme }
        if let followSystem { prefs.followSystem = followSystem }
        do { try store?.save(prefs); message = "" } catch { message = "The choice could not be saved, so it applies only until you quit." }
    }
}

/// Draws its content with the chosen palette. The palette is set before the content is built and the
/// content is rebuilt when the theme changes, so every `Theme.x` reads the new colours.
public struct Themed<Content: View>: View {
    @ObservedObject var model: AppearanceModel
    @Environment(\.colorScheme) private var scheme
    let content: () -> Content
    public init(model: AppearanceModel, @ViewBuilder content: @escaping () -> Content) { self.model = model; self.content = content }

    public var body: some View {
        let name = model.prefs.effective(systemLight: scheme == .light)
        Theme.palette = Palette.of(name)
        return content()
            .id(name)
            // Following the system: leave the window alone so the environment keeps reporting the real setting.
            .preferredColorScheme(model.prefs.followSystem ? nil : (name.isLight ? .light : .dark))
    }
}

struct AppearanceView: View {
    @ObservedObject var model: AppearanceModel
    let tint: Color

    var body: some View {
        Panel(title: "Theme", icon: "paintpalette", tint: tint) {
            ForEach(ThemeName.allCases) { t in
                let p = Palette.of(t)
                Button { model.set(theme: t) } label: {
                    HStack {
                        Text("Aa").frame(width: 40, height: 26)
                            .background(Theme.color(p.bg), in: RoundedRectangle(cornerRadius: 6))
                            .overlay(RoundedRectangle(cornerRadius: 6).stroke(Theme.color(p.accent)))
                            .foregroundStyle(Theme.color(p.text))
                        Text(t.label)
                        Spacer()
                        if model.prefs.theme == t { Image(systemName: "checkmark") }
                    }
                }
                .buttonStyle(.plain).foregroundStyle(Theme.text)
                .disabled(model.prefs.followSystem)
                .accessibilityLabel(t.label)
                .accessibilityAddTraits(model.prefs.theme == t ? .isSelected : [])
            }
            Toggle("Follow the system (light by day, dark by night)", isOn: Binding(get: { model.prefs.followSystem }, set: { model.set(followSystem: $0) }))
            Text("Your choices stay on this computer.").font(.callout).foregroundStyle(Theme.muted)
            if !model.message.isEmpty { Text(model.message).foregroundStyle(Theme.danger) }
        }
    }
}
