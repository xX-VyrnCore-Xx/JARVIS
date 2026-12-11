import Foundation

/// How the avatar moves for each mood. Pure numbers, so the motion rules are tested without drawing anything.
/// Idle breathes slowly, working breathes faster and its ring turns, attention pulses wide, an error is still.
public struct OrbMotion: Equatable, Sendable {
    /// Seconds for one breath (grow and shrink).
    public var breathSeconds: Double
    /// How much the orb grows at the top of a breath, as a fraction (0.06 = 6 percent).
    public var breathAmount: Double
    /// Seconds for the ring to turn once; 0 means it does not turn.
    public var ringSeconds: Double

    public static func of(_ mood: Mood, speaking: Bool = false) -> OrbMotion {
        var m: OrbMotion
        switch mood {
        case .idle: m = OrbMotion(breathSeconds: 5.5, breathAmount: 0.04, ringSeconds: 0)
        case .working: m = OrbMotion(breathSeconds: 2.4, breathAmount: 0.06, ringSeconds: 9)
        case .attention: m = OrbMotion(breathSeconds: 1.4, breathAmount: 0.09, ringSeconds: 0)
        case .error: m = OrbMotion(breathSeconds: 0, breathAmount: 0, ringSeconds: 0)
        }
        // Speaking adds a little life to a calm orb; an error stays still.
        if speaking && mood != .error { m.breathAmount += 0.03; m.breathSeconds = min(m.breathSeconds, 1.8) }
        return m
    }

    /// The scale at time `t` (seconds). 1.0 when there is no breathing or when motion is reduced.
    public func scale(at t: Double, reduceMotion: Bool) -> Double {
        if reduceMotion || breathSeconds <= 0 { return 1.0 }
        return 1.0 + breathAmount * (0.5 - 0.5 * cos(2 * Double.pi * t / breathSeconds))
    }

    /// The ring's angle in degrees at time `t`.
    public func ringDegrees(at t: Double, reduceMotion: Bool) -> Double {
        if reduceMotion || ringSeconds <= 0 { return 0 }
        return (t / ringSeconds).truncatingRemainder(dividingBy: 1) * 360
    }
}
