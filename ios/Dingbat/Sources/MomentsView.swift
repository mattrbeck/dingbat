import SwiftUI

/// Save Center (web #moments-modal): the game's session and its checkpoints,
/// newest first, each with its picture, how much play earlier it is and when;
/// under them the old save, Export… and Restore from ZIP…. Two ways in: the
/// game's menu, and - after the game has stopped unexpectedly twice in a row -
/// a tap on the game, which opens the `crash` form ("… stopped unexpectedly",
/// with Start from in-game save) instead of resuming the moment that may be
/// the cause.
struct MomentsView: View {
    let entry: RomEntry
    let crash: Bool
    @Environment(\.palette) private var palette
    @Environment(\.windowHeight) private var windowHeight
    @State private var moments: [Checkpoints.Moment] = []
    @State private var pictures: [String: UIImage] = [:]
    @State private var pick = 0
    @State private var saveSig: String?
    @State private var kept: DriveSync.KeptSave?

    /// Short of room the rest scrolls with the moments, which keep the space.
    private var pinned: Bool { windowHeight >= 700 }

    var body: some View {
        SheetChrome(title: crash ? entry.name + " stopped unexpectedly" : "Save Center", scroll: false) {
            VStack(spacing: 0) {
                ScrollViewReader { proxy in
                    ScrollView {
                        VStack(alignment: .leading, spacing: 8) {
                            SheetHint(crash ? crashHint : entry.name)
                                .padding(.bottom, -4)
                            if moments.isEmpty {
                                SheetHint("Moments to go back to appear here as you play.")
                            }
                            ForEach(Array(moments.enumerated()), id: \.element.id) { i, m in
                                row(i, m)
                            }
                            if !crash && !pinned { more.padding(.top, 8) }
                        }
                        .padding(.horizontal, 22)
                        .padding(.top, 2)
                        .padding(.bottom, 14)
                    }
                    .padScrollFollow(proxy)
                }
                Rectangle().fill(palette.border).frame(height: 1)
                VStack(spacing: 14) {
                    if !crash && pinned { more }
                    if crash || !moments.isEmpty { foot }
                }
                .padding(.horizontal, 22)
                .padding(.vertical, crash || pinned || !moments.isEmpty ? 14 : 0)
            }
        }
        .onAppear(perform: load)
    }

    private var crashHint: String {
        let n = CrashWatch.streak(entry.fileName)
        return "It closed without warning the last " + (n == 2 ? "two" : "\(n)") + " times. If the " +
            "moment it resumes from is what's stopping it, pick an earlier one."
    }

    // MARK: under the moments

    private var more: some View {
        VStack(spacing: 12) {
            if let kept {
                SheetRow(label: kept.title, sub: ManageSavesView.keptSub(kept)) {
                    SheetConfirmButton(label: "Restore", confirmLabel: "Restore old save?") {
                        SheetNav.close()
                        DriveSync.shared.restoreKeptSave(entry.fileName)
                    }
                    .fixedSize()
                }
            }
            HStack(spacing: 8) {
                PadButton("Export…") { AppModel.shared.sheet = .export(entry) }
                    .buttonStyle(SheetButtonStyle(fill: true))
                PadButton("Restore from ZIP…") { GameRestore.pick() }
                    .buttonStyle(SheetButtonStyle(fill: true))
            }
        }
    }

    /// The note sits beside Resume, which holds still as it comes and goes.
    @ViewBuilder private var foot: some View {
        let note = Text(selected.map(before) == true
            ? "Your in-game save goes back too. The one you have now is kept"
                + (kept == nil ? " for 30 days." : ", in place of the old one.")
            : "")
            .font(.system(size: 12.5))
            .foregroundColor(palette.text)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, minHeight: moments.contains(where: before) ? 48 : 0, alignment: .leading)
        if crash {
            if moments.contains(where: before) { note }
            HStack(spacing: 10) {
                PadButton("Start from in-game save") {
                    SheetNav.close()
                    AppModel.shared.launch(entry, resume: false, fresh: true)
                }
                .buttonStyle(SheetButtonStyle())
                Spacer()
                resumeButton
            }
        } else {
            HStack(spacing: 16) {
                note
                resumeButton
            }
        }
    }

    private var resumeButton: some View {
        Button("Resume", action: resume)
            .buttonStyle(SheetButtonStyle(kind: .primary))
            .disabled(selected == nil)
            .padFocus("moment-resume", press: resume)
    }

    // MARK: moments

    private var selected: Checkpoints.Moment? { moments.indices.contains(pick) ? moments[pick] : nil }

    /// From before the save stored now (its battery would go back with it).
    private func before(_ m: Checkpoints.Moment) -> Bool { saveSig != nil && m.saveSig != saveSig }

    private func load() {
        // The game waiting behind the hero may be ahead of what is stored.
        if GameSession.shared.game == entry { GameSession.shared.persistSession() }
        moments = Checkpoints.moments(entry)
        saveSig = RomLibrary.currentSaveSig(entry)
        kept = DriveSync.shared.keptSave(entry.fileName)
        pick = 0
        for m in moments { pictures[m.id] = Checkpoints.picture(entry, m) }
    }

    private func resume() {
        guard let m = selected else { return }
        SheetNav.close()
        AppModel.shared.resumeMoment(entry, m)
    }

    private func row(_ i: Int, _ m: Checkpoints.Moment) -> some View {
        let on = i == pick
        return HStack(spacing: 14) {
            ZStack {
                RoundedRectangle(cornerRadius: 4).fill(palette.surface3)
                if let img = pictures[m.id] {
                    Image(uiImage: img).resizable().interpolation(.none).aspectRatio(contentMode: .fit)
                }
            }
            .frame(width: 112, height: 75)
            .clipShape(RoundedRectangle(cornerRadius: 4))
            VStack(alignment: .leading, spacing: 3) {
                Text(i == 0 ? "Latest" : Checkpoints.fmtPlayGap((moments.first?.play ?? m.play) - m.play))
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundColor(palette.text)
                Text(Self.when(m.ts))
                    .font(.system(size: 12.5))
                    .foregroundColor(palette.textDim)
                if before(m) {
                    Text("Before your last save")
                        .font(.system(size: 12.5))
                        .foregroundColor(palette.text)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(6)
        .background(RoundedRectangle(cornerRadius: 9).fill(on ? palette.accent.opacity(0.14) : palette.surface2))
        .overlay(RoundedRectangle(cornerRadius: 9).stroke(on ? palette.accent : palette.border2, lineWidth: 2))
        .contentShape(Rectangle())
        .onTapGesture(count: 2) { pick = i; if !before(m) { resume() } }
        .onTapGesture { pick = i }
        .padFocus("moment\(i)") { pick = i }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
    }

    /// web fmtMomentTime: today the time, otherwise the day too.
    static func when(_ ms: Double) -> String {
        let d = Date(timeIntervalSince1970: ms / 1000)
        let f = DateFormatter()
        f.setLocalizedDateFormatFromTemplate(Calendar.current.isDateInToday(d) ? "jjmm" : "MMMdjjmm")
        return f.string(from: d)
    }
}
