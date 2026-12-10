import SwiftUI
import JarvisKit

/// The Windows interface's colours (apps/desktop/src/styles.css :root), so both clients read as one product.
public enum Theme {
    /// The colours in use. Views read `Theme.x` while they are built, so changing this and rebuilding the
    /// view tree (see `Themed`) redraws everything.
    public nonisolated(unsafe) static var palette = Palette.of(.dark)

    static func color(_ hex: String) -> Color {
        let (r, g, b) = Palette.rgb(hex) ?? (0, 0, 0)
        return Color(red: r, green: g, blue: b)
    }
    public static var bg: Color { color(palette.bg) }
    public static var surface: Color { color(palette.surface) }
    public static var raised: Color { color(palette.raised) }
    public static var text: Color { color(palette.text) }
    public static var muted: Color { color(palette.muted) }
    public static var accent: Color { color(palette.accent) }
    public static var onAccent: Color { color(palette.onAccent) }
    public static var danger: Color { color(palette.danger) }
    public static var warn: Color { color(palette.warn) }
    public static var ok: Color { color(palette.ok) }
    public static var border: Color { color(palette.border) }
    public static var focus: Color { color(palette.focus) }

    /// The tint the whole screen takes from the core's mood (same mapping as the `.core[data-mood]` rules).
    public static func tint(_ mood: Mood) -> Color {
        switch mood {
        case .idle, .working: return accent
        case .attention: return focus
        case .error: return danger
        }
    }
}
