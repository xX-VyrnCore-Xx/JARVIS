import SwiftUI

/// One confirmation pop-up for a save or a confirm: it says what was just done, stays a few seconds and goes away
/// by itself or with its button. VoiceOver reads it once; pages do not repeat the text.
struct ToastView: View {
    let text: String
    let onClose: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "checkmark.circle.fill").foregroundStyle(Theme.accent).accessibilityHidden(true)
            Text(text).foregroundStyle(Theme.text).fixedSize(horizontal: false, vertical: true)
            Button { onClose() } label: { Image(systemName: "xmark") }
                .buttonStyle(.plain).foregroundStyle(Theme.muted).accessibilityLabel("Dismiss")
        }
        .padding(.horizontal, 14).padding(.vertical, 10)
        .background(RoundedRectangle(cornerRadius: 12).fill(Theme.bg))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(Theme.accent, lineWidth: 1))
        .shadow(radius: 10, y: 4)
        .frame(maxWidth: 420)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.updatesFrequently)
    }
}
