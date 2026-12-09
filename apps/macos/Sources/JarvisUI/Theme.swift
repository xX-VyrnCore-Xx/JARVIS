import SwiftUI
import JarvisKit

/// The Windows interface's colours (apps/desktop/src/styles.css :root), so both clients read as one product.
public enum Theme {
    public static let bg = Color(red: 0x0a / 255, green: 0x0e / 255, blue: 0x14 / 255)
    public static let surface = Color(red: 0x11 / 255, green: 0x18 / 255, blue: 0x27 / 255)
    public static let raised = Color(red: 0x17 / 255, green: 0x20 / 255, blue: 0x33 / 255)
    public static let text = Color(red: 0xe6 / 255, green: 0xed / 255, blue: 0xf6 / 255)
    public static let muted = Color(red: 0x9f / 255, green: 0xb0 / 255, blue: 0xc6 / 255)
    public static let accent = Color(red: 0x38 / 255, green: 0xbd / 255, blue: 0xf8 / 255)
    public static let onAccent = Color(red: 0x04 / 255, green: 0x20 / 255, blue: 0x2e / 255)
    public static let danger = Color(red: 1.0, green: 0x8a / 255, blue: 0x8a / 255)
    public static let border = Color(red: 0x5f / 255, green: 0x76 / 255, blue: 0x99 / 255)
    public static let focus = Color(red: 0x7d / 255, green: 0xd3 / 255, blue: 0xfc / 255)

    /// The tint the whole screen takes from the core's mood (same mapping as the `.core[data-mood]` rules).
    public static func tint(_ mood: Mood) -> Color {
        switch mood {
        case .idle, .working: return accent
        case .attention: return focus
        case .error: return danger
        }
    }
}
