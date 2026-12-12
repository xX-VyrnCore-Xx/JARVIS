import SwiftUI
import JarvisKit

/// The avatar: a glowing orb that breathes, with a ring that turns while the core works. The colour follows
/// the mood and changes smoothly. With "Reduce motion" on, it is drawn still.
struct Orb: View {
    let mood: Mood
    let speaking: Bool
    let tint: Color
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        TimelineView(.animation(minimumInterval: 1.0 / 30.0, paused: reduceMotion)) { context in
            let t = context.date.timeIntervalSinceReferenceDate
            let motion = OrbMotion.of(mood, speaking: speaking)
            let s = motion.scale(at: t, reduceMotion: reduceMotion)
            ZStack {
                Circle().stroke(tint.opacity(0.18), lineWidth: 1).frame(width: 250, height: 250)
                Circle().trim(from: 0, to: 0.28)
                    .stroke(tint.opacity(0.7), style: StrokeStyle(lineWidth: 3, lineCap: .round))
                    .frame(width: 220, height: 220)
                    .rotationEffect(.degrees(motion.ringDegrees(at: t, reduceMotion: reduceMotion)))
                Circle().stroke(tint.opacity(0.3), lineWidth: 1.5).frame(width: 220, height: 220)
                // A second lattice: a dashed shell and a short arc that turn the other way.
                Circle().stroke(tint.opacity(0.25), style: StrokeStyle(lineWidth: 1, dash: [2, 7]))
                    .frame(width: 270, height: 270)
                    .rotationEffect(.degrees(-motion.ringDegrees(at: t, reduceMotion: reduceMotion) * 0.6))
                Circle().trim(from: 0.55, to: 0.72)
                    .stroke(tint.opacity(0.45), style: StrokeStyle(lineWidth: 2, lineCap: .round))
                    .frame(width: 196, height: 196)
                    .rotationEffect(.degrees(-motion.ringDegrees(at: t, reduceMotion: reduceMotion) * 1.4))
                Circle().fill(RadialGradient(colors: [tint.opacity(0.6), tint.opacity(0.05)], center: .center, startRadius: 4, endRadius: 100))
                    .frame(width: 180, height: 180)
                    .scaleEffect(s)
                    .shadow(color: tint.opacity(0.55), radius: 18 + 10 * (s - 1) * 10)
            }
            .animation(.easeInOut(duration: 0.6), value: mood)
        }
        .accessibilityHidden(true)
    }
}
