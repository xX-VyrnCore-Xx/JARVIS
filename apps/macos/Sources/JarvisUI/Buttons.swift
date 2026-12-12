import SwiftUI
import JarvisKit

/// The look of buttons across the app: a rounded pill with a soft glow in the mood's colour on hover, a small
/// press effect, and a clear dimmed state when disabled. Set once near the root; buttons that choose their own
/// style (`.link`, `.plain`, `.borderless`) keep it.
struct JarvisButtonStyle: ButtonStyle {
    var prominent = false
    @Environment(\.isEnabled) private var enabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var hovering = false

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.callout.weight(.medium))
            .foregroundStyle(prominent ? Theme.onAccent : Theme.text)
            .padding(.horizontal, 14).padding(.vertical, 7)
            .frame(minHeight: 30)
            .background(
                Capsule().fill(prominent ? Theme.accent : Theme.raised.opacity(hovering ? 1.0 : 0.85))
            )
            .overlay(Capsule().stroke(hovering ? Theme.accent : Theme.border.opacity(0.7), lineWidth: 1))
            .shadow(color: Theme.accent.opacity(hovering && enabled ? 0.35 : 0), radius: 8)
            .scaleEffect(configuration.isPressed && !reduceMotion ? 0.97 : 1.0)
            .opacity(enabled ? 1.0 : 0.45)
            .animation(reduceMotion ? nil : .easeOut(duration: 0.15), value: hovering)
            .animation(reduceMotion ? nil : .easeOut(duration: 0.1), value: configuration.isPressed)
            .onHover { hovering = $0 }
            .contentShape(Capsule())
    }
}

extension ButtonStyle where Self == JarvisButtonStyle {
    static var jarvis: JarvisButtonStyle { JarvisButtonStyle() }
    static var jarvisProminent: JarvisButtonStyle { JarvisButtonStyle(prominent: true) }
}

extension View {
    /// A clearer text box: its own filled background, a visible edge and room around the text.
    func jarvisField() -> some View {
        self.padding(.horizontal, 12).padding(.vertical, 9)
            .background(Theme.raised, in: RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).stroke(Theme.border.opacity(0.7)))
            .foregroundStyle(Theme.text)
    }
}
