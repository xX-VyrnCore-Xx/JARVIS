import Foundation

// How JARVIS looks (apps/desktop/src/theme.ts): the same four colour sets as the Windows interface.
// Colours are the only thing a theme changes; layout is shared, so switching cannot move anything.

public enum ThemeName: String, CaseIterable, Codable, Sendable, Identifiable {
    case dark, midnight, light, contrast
    public var id: String { rawValue }
    public var label: String {
        switch self { case .dark: return "Dark"; case .midnight: return "Midnight"; case .light: return "Light"; case .contrast: return "High contrast" }
    }
    public var isLight: Bool { self == .light }
}

/// Colours as `#rrggbb`, copied from `THEMES` in theme.ts.
public struct Palette: Equatable, Sendable {
    public var bg, surface, raised, text, muted, accent, onAccent, danger, warn, ok, border, focus: String

    public static func of(_ t: ThemeName) -> Palette {
        switch t {
        case .dark: return Palette(bg: "#0a0e14", surface: "#111827", raised: "#172033", text: "#e6edf6", muted: "#9fb0c6", accent: "#38bdf8", onAccent: "#04202e", danger: "#ff8a8a", warn: "#fbbf24", ok: "#34d399", border: "#5f7699", focus: "#7dd3fc")
        case .midnight: return Palette(bg: "#070b1a", surface: "#0d1430", raised: "#141d42", text: "#e8eeff", muted: "#a5b4dc", accent: "#22d3ee", onAccent: "#03222a", danger: "#ff8f9a", warn: "#fcd34d", ok: "#4ade80", border: "#53669a", focus: "#67e8f9")
        case .light: return Palette(bg: "#f4f7fb", surface: "#ffffff", raised: "#e8eef6", text: "#0b1220", muted: "#44546a", accent: "#0369a1", onAccent: "#ffffff", danger: "#b42318", warn: "#8a5a00", ok: "#0b6b3a", border: "#6b7f99", focus: "#0b5cad")
        case .contrast: return Palette(bg: "#000000", surface: "#000000", raised: "#111111", text: "#ffffff", muted: "#d0d0d0", accent: "#00e5ff", onAccent: "#000000", danger: "#ff6b6b", warn: "#ffd400", ok: "#3dff8a", border: "#ffffff", focus: "#ffff00")
        }
    }

    /// Red, green and blue of a `#rrggbb` string as 0...1, or nil when it is not one.
    public static func rgb(_ hex: String) -> (Double, Double, Double)? {
        guard hex.count == 7, hex.hasPrefix("#"), let v = UInt32(hex.dropFirst(), radix: 16) else { return nil }
        return (Double((v >> 16) & 255) / 255, Double((v >> 8) & 255) / 255, Double(v & 255) / 255)
    }

    private static func luminance(_ hex: String) -> Double {
        guard let (r, g, b) = rgb(hex) else { return 0 }
        func lin(_ c: Double) -> Double { c <= 0.03928 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4) }
        return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
    }

    /// The contrast ratio as WCAG 2.2 defines it.
    public static func contrast(_ a: String, _ b: String) -> Double {
        let x = luminance(a), y = luminance(b)
        return (max(x, y) + 0.05) / (min(x, y) + 0.05)
    }
}

/// What the owner chose. It stays on this computer.
public struct AppearancePrefs: Equatable, Codable, Sendable {
    public var theme: ThemeName = .dark
    /// Follow the system's light or dark setting instead of the chosen theme (the choice is kept).
    public var followSystem = false
    public init(theme: ThemeName = .dark, followSystem: Bool = false) { self.theme = theme; self.followSystem = followSystem }

    /// The theme to draw: the chosen one, or light/dark from the system when following it.
    public func effective(systemLight: Bool) -> ThemeName { followSystem ? (systemLight ? .light : .dark) : theme }

    /// Whatever was stored: a bad file must never break the screen, so anything unreadable is the default.
    public static func parse(_ data: Data?) -> AppearancePrefs {
        guard let data, let o = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { return AppearancePrefs() }
        return AppearancePrefs(theme: (o["theme"] as? String).flatMap(ThemeName.init(rawValue:)) ?? .dark, followSystem: o["followSystem"] as? Bool ?? false)
    }
}

/// `appearance.json` in the support folder; nothing else is written.
public struct AppearanceStore: Sendable {
    public let file: URL
    public init(supportDir: URL) { file = supportDir.appendingPathComponent("appearance.json") }
    public func load() -> AppearancePrefs { AppearancePrefs.parse(try? Data(contentsOf: file)) }
    public func save(_ p: AppearancePrefs) throws {
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try JSONEncoder().encode(p).write(to: file, options: .atomic)
    }
}
