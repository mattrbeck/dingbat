import SwiftUI

/// Save States (web #states-modal): nine slots, slot 1 being the Quick slot
/// the menu's Quick Save/Load use. Pick a slot, then Save, Load or Delete.
/// Upright, three across with the buttons under them; on a tall phone the
/// sheet opens at half height, the game in view above it, and the buttons
/// stay pinned to its foot. Held sideways, five across with the buttons in
/// the title's row, so they never need a scroll.
struct SaveStatesView: View {
    @ObservedObject private var session = GameSession.shared
    @Environment(\.palette) private var palette
    @Environment(\.verticalSizeClass) private var vSize
    @Environment(\.horizontalSizeClass) private var hSize
    @Environment(\.windowHeight) private var windowHeight
    @State private var selected = 0
    @State private var infos: [GameSession.SlotInfo?] = Array(repeating: nil, count: 9)
    /// Saves made into each slot while the sheet is up: a slot's new picture
    /// lands, and its ring goes out, when its count moves.
    @State private var saves = Array(repeating: 0, count: 9)
    @State private var ask: SheetAsk?

    var body: some View {
        let short = vSize == .compact
        let playing = session.game != nil
        // A short phone keeps the whole sheet: an SE's half is one row of slots.
        let half = !short && hSize == .compact && windowHeight >= 760
        SheetChrome(title: "Save States", actions: {
            if short && playing {
                HStack(spacing: 8) { deleteButton; loadButton; saveButton }
            }
        }) {
            if !playing {
                SheetHint("Load a game to use save states.")
            } else {
                // Held sideways the hint's line is a row of slots' worth.
                if !short { SheetHint("Tap a slot, then Save or Load. Slot 1 is the Quick slot.") }
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 10), count: short ? 5 : 3),
                          spacing: 10) {
                    ForEach(0..<9, id: \.self) { slot in
                        SlotCell(slot: slot, info: infos[slot], selected: slot == selected, saves: saves[slot]) {
                            selected = slot
                        }
                    }
                }
                if !short && !half { footButtons.padding(.top, 18) }
            }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if half && playing {
                footButtons
                    .padding(.horizontal, 22)
                    .padding(.vertical, 10)
                    .background(palette.surface1.ignoresSafeArea(edges: .bottom))
                    .overlay(alignment: .top) { Rectangle().fill(palette.border).frame(height: 1) }
            }
        }
        .presentationDetents(half ? [.medium, .large] : [.large])
        .onAppear(perform: reload)
        .sheetAsk($ask)
    }

    private var footButtons: some View {
        HStack(spacing: 10) {
            deleteButton
            Spacer()
            loadButton
            saveButton
        }
    }

    private var deleteButton: some View {
        PadButton("Delete") { askDelete() }
            .buttonStyle(SheetButtonStyle(kind: .danger))
            .disabled(infos[selected] == nil)
    }

    private var loadButton: some View {
        PadButton("Load") {
            if session.loadState(slot: selected) {
                Haptic.success()
                SheetNav.close()
            }
        }
        .buttonStyle(SheetButtonStyle())
        .disabled(infos[selected] == nil)
    }

    private var saveButton: some View {
        PadButton("Save") {
            if session.saveState(slot: selected) {
                AppModel.shared.toast("Saved to slot \(selected + 1)")
                Haptic.success()
                reload()
                saves[selected] += 1
            }
        }
        .buttonStyle(SheetButtonStyle(kind: .primary))
    }

    private func reload() {
        infos = (0..<9).map { session.slotInfo($0) }
    }

    private func askDelete() {
        let slot = selected
        let label = slot == 0 ? "the Quick slot" : "slot \(slot + 1)"
        ask = SheetAsk(title: "Delete save state?",
                       message: "Delete the save state in \(label)? This can't be undone.",
                       confirm: "Delete", destructive: true) {
            session.deleteState(slot: slot)
            AppModel.shared.toast("Deleted \(label)")
            Haptic.success()
            reload()
        }
    }
}

/// One slot: its picture (3:2, letterboxed), then "1 · Quick" and the time,
/// each on its own line (a third of a phone's width holds one of them).
private struct SlotCell: View {
    let slot: Int
    let info: GameSession.SlotInfo?
    let selected: Bool
    /// Saves into this slot since the sheet opened (SaveStatesView.saves).
    let saves: Int
    let action: () -> Void
    @Environment(\.palette) private var palette

    var body: some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 5) {
                ZStack {
                    if let img = info?.thumb {
                        RoundedRectangle(cornerRadius: 3).fill(palette.surface3)
                        // A save's picture is a new view: it settles in from
                        // a little large, over the one it replaces.
                        Image(uiImage: img)
                            .resizable()
                            .interpolation(.none)
                            .aspectRatio(contentMode: .fit)
                            .transition(.asymmetric(insertion: .scale(scale: 1.1).combined(with: .opacity),
                                                    removal: .opacity))
                            .id(saves)
                    } else {
                        RoundedRectangle(cornerRadius: 3)
                            .strokeBorder(palette.border2, style: StrokeStyle(lineWidth: 1, dash: info == nil ? [3, 3] : []))
                    }
                }
                .animation(Motion.reduced ? nil : Motion.arrive(Motion.base), value: saves)
                .aspectRatio(3 / 2, contentMode: .fit)
                .clipShape(RoundedRectangle(cornerRadius: 3))
                VStack(alignment: .leading, spacing: 1) {
                    Text(slot == 0 ? "1 · Quick" : "\(slot + 1)")
                        .font(.system(size: 11, weight: .bold))
                        .foregroundColor(palette.text)
                    // A long date in a narrow cell shrinks before it is cut.
                    Text(info.map { Self.when($0.date) } ?? "empty")
                        .font(.system(size: 11))
                        .foregroundColor(palette.textDim)
                        .minimumScaleFactor(0.75)
                }
                .lineLimit(1)
            }
            .padding(6)
            .background(RoundedRectangle(cornerRadius: 8)
                .fill(selected ? palette.accent.opacity(0.14) : palette.surface2))
            .overlay(RoundedRectangle(cornerRadius: 8)
                .stroke(selected ? palette.accent : palette.border2, lineWidth: 2))
            .animation(Motion.arrive(Motion.quick), value: selected)
            .overlay { if saves > 0 && !Motion.reduced { SaveRing(color: palette.accent).id(saves) } }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padFocus("slot\(slot)", press: action)
        .accessibilityLabel(slot == 0 ? "Slot 1, Quick" : "Slot \(slot + 1)")
        .accessibilityValue(info.map { Self.when($0.date) } ?? "empty")
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    /// One ring going out from the slot a save went to (web @keyframes ring:
    /// 8 pt of spread, fading as it goes). A new one per save.
    private struct SaveRing: View {
        let color: Color
        @State private var out = false

        var body: some View {
            let spread: CGFloat = out ? 8 : 0
            RoundedRectangle(cornerRadius: 8 + spread / 2)
                .stroke(color.opacity(out ? 0 : 0.55), lineWidth: spread)
                .padding(-spread / 2)
                .allowsHitTesting(false)
                .onAppear { withAnimation(Motion.arrive(Motion.flight * Motion.slow)) { out = true } }
        }
    }

    /// web fmtStateTime: month, day, hh:mm.
    static func when(_ d: Date) -> String {
        "\(day.string(from: d)), \(time.string(from: d))"
    }

    private static let day: DateFormatter = {
        let f = DateFormatter()
        f.setLocalizedDateFormatFromTemplate("MMMd")
        return f
    }()

    private static let time: DateFormatter = {
        let f = DateFormatter()
        f.setLocalizedDateFormatFromTemplate("jjmm")
        return f
    }()
}
