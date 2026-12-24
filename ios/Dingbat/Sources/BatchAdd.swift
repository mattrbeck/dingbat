import SwiftUI

/// Several files picked together in Add games: every game goes into the
/// library and none opens, a battery save goes to the game of its name
/// added with it, and nothing is asked. A file that would raise a question
/// is left out and listed (NotAddedView), where Review asks it.
final class BatchAdd: ObservableObject {
    static let shared = BatchAdd()

    enum Reason: Equatable {
        case notGame, badZip, nameTaken, fileCheck, hasProgress
        case noGame, twoGames, hasSave, badSave
        case failed(String)

        var text: String {
            switch self {
            case .notGame: return "Not a game file"
            case .badZip: return "Couldn't read the zip"
            case .nameTaken: return RomLibrary.ImportError.nameTaken.errorDescription ?? ""
            case .fileCheck: return RomLibrary.ImportError.suspect.errorDescription ?? ""
            case .hasProgress: return "It has saves in it: add it on its own"
            case .noGame: return "No game with this name"
            case .twoGames: return "More than one game with this name"
            case .hasSave: return "This game already has a save"
            case .badSave: return "Couldn't read the save"
            case .failed(let why): return why
            }
        }

        /// Left out only for want of an answer: Review asks.
        var reviewable: Bool { self == .nameTaken || self == .fileCheck }
    }

    struct Skipped: Identifiable {
        let id = UUID()
        let url: URL
        var reason: Reason
        var name: String { url.lastPathComponent }
    }

    @Published private(set) var skipped: [Skipped] = []
    @Published private(set) var added = 0
    @Published private(set) var withSaves = 0

    private var pending: [URL] = []
    private var running = false
    private var reviewing = false
    /// The games picked and the one being read, for the toast that counts
    /// them (web's "Adding games: 3 of 12", with its Stop).
    private var total = 0, at = 0
    private var progress: UUID?
    private var reading: PickedRead?
    private var stopped = false
    /// The games added, by the name a save would carry: the picked file's
    /// (a zip's too) and the game's own, without extension, lowercased.
    private var games: [String: [RomEntry]] = [:]

    /// Files picked while a batch runs join it.
    func add(_ urls: [URL]) {
        if !running {
            reviewing = false
            skipped = []
            added = 0
            withSaves = 0
            games = [:]
            total = 0
            at = 0
            stopped = false
        }
        guard !stopped else { return }
        pending += urls
        total += urls.filter { !Self.isSave($0) }.count
        guard !running else {
            say()
            return
        }
        running = true
        Task { @MainActor in
            while !pending.isEmpty {
                let round = pending
                pending = []
                await take(round)
            }
            running = false
            if let progress { AppModel.shared.dismissToast(progress) }
            progress = nil
            if !skipped.isEmpty { AppModel.shared.openSheet(.notAdded) }
            else if stopped { AppModel.shared.toast("\(added) of \(total) games added") }
            else { finish() }
        }
    }

    private static func isSave(_ url: URL) -> Bool {
        RomLibrary.saveExtensions.contains(url.pathExtension.lowercased())
    }

    private func say() {
        guard total > 1, !stopped else { return }
        let text = "Adding games: \(max(at, 1)) of \(total)"
        if let progress, AppModel.shared.setToast(progress, text: text) { return }
        progress = AppModel.shared.busyToast(text, action: ("Stop", { [weak self] in self?.stop() }))
    }

    /// The games not yet read stay out; the saves of those that are in
    /// still go to them.
    private func stop() {
        stopped = true
        pending = []
        reading?.cancel()
    }

    /// Games first, in the order picked, then the saves that go with them.
    @MainActor
    private func take(_ urls: [URL]) async {
        var saves: [URL] = []
        for url in urls {
            if Self.isSave(url) {
                saves.append(url)
                continue
            }
            if stopped { continue }
            at += 1
            say()
            // One game picked with its save has no count to show: its own
            // read speaks up if it is slow.
            let read = total > 1 ? PickedRead() : nil
            reading = read
            do {
                note(try await RomLibrary.shared.importRom(from: url, asking: false, read: read), from: url)
            } catch RomLibrary.ImportError.declined {
            } catch {
                skipped.append(Skipped(url: url, reason: Self.reason(error)))
            }
            reading = nil
        }
        for url in saves {
            if let why = attach(url) { skipped.append(Skipped(url: url, reason: why)) }
        }
    }

    private func note(_ e: RomEntry, from url: URL) {
        added += 1
        for key in Set([Self.stem(url), e.stem.lowercased()]) where games[key]?.contains(e) != true {
            games[key, default: []].append(e)
        }
    }

    private static func stem(_ url: URL) -> String {
        url.deletingPathExtension().lastPathComponent.lowercased()
    }

    private static func reason(_ error: Error) -> Reason {
        switch error {
        case RomLibrary.ImportError.unsupported: return .notGame
        case RomLibrary.ImportError.noRomInZip: return .badZip
        case RomLibrary.ImportError.nameTaken: return .nameTaken
        case RomLibrary.ImportError.suspect: return .fileCheck
        case RomLibrary.ImportError.hasProgress: return .hasProgress
        default: return .failed(error.localizedDescription)
        }
    }

    /// The save becomes its game's, or the reason it does not. Never over a
    /// save the game has, nor under a game that is running (which counts as
    /// having one: its own is in memory).
    private func attach(_ url: URL) -> Reason? {
        let matches = games[Self.stem(url)] ?? []
        guard let g = matches.first else { return .noGame }
        if matches.count > 1 { return .twoGames }
        if g.hasSave || GameSession.shared.game == g { return .hasSave }
        guard let data = SheetFiles.read(url), !data.isEmpty else { return .badSave }
        var bytes = data
        // A DS save is stored whole (ManageSavesView.importSave).
        if !g.isNDS {
            guard case .success(let r) = SaveImport.unwrap(data, fileName: url.lastPathComponent) else { return .badSave }
            bytes = r.bytes
        }
        guard ManageSavesView.store(bytes, for: g) else { return .failed("Couldn't keep that file") }
        withSaves += 1
        return nil
    }

    /// One left-out file again, with its questions. Added, its row goes,
    /// and with it the row of a save that was waiting for this game.
    @MainActor
    func review(_ row: Skipped) async {
        guard !reviewing else { return }
        reviewing = true
        do {
            note(try await RomLibrary.shared.importRom(from: row.url), from: row.url)
        } catch {
            if case RomLibrary.ImportError.declined = error {} else {
                AppModel.shared.toast(error.localizedDescription, duration: 4)
            }
            reviewing = false
            return
        }
        var left = skipped.filter { $0.id != row.id }
        for i in left.indices.reversed() where left[i].reason == .noGame {
            if let why = attach(left[i].url) { left[i].reason = why } else { left.remove(at: i) }
        }
        // The last rows stay on the sheet's way out, their Review spent.
        if left.isEmpty, AppModel.shared.sheet == .notAdded {
            SheetNav.close()
        } else {
            skipped = left
            reviewing = false
        }
    }

    /// The closing toast: at once when nothing was left out, else as the
    /// sheet goes.
    func finish() {
        guard added > 0 else { return }
        AppModel.shared.toast(Self.toastText(added, withSaves))
    }

    static func toastText(_ games: Int, _ saves: Int) -> String {
        if games == 1 { return "1 game added" + (saves == 1 ? " with its save" : "") }
        return "\(games) games added" + (saves == 0 ? "" : saves == 1 ? ", 1 with a save" : ", \(saves) with saves")
    }

    /// What did go in, for the sheet.
    var summary: String {
        switch (added, withSaves) {
        case (0, _): return "No games were added."
        case (1, 0): return "1 game was added."
        case (1, _): return "1 game was added, with its save."
        case (_, 0): return "\(added) games were added."
        case (_, 1): return "\(added) games were added, 1 with its save."
        default: return "\(added) games were added, \(withSaves) with their saves."
        }
    }
}

/// "3 Files Not Added": what a batch left out, a row per file with the
/// reason. Review asks what the batch would not (the same-name question,
/// the file check), over this sheet.
struct NotAddedView: View {
    @ObservedObject private var batch = BatchAdd.shared
    @Environment(\.palette) private var palette

    var body: some View {
        let rows = batch.skipped
        SheetChrome(title: rows.count == 1 ? "1 File Not Added" : "\(rows.count) Files Not Added") {
            SheetHint(batch.summary)
            VStack(spacing: 0) {
                ForEach(Array(rows.enumerated()), id: \.element.id) { i, row in
                    if i > 0 { Rectangle().fill(palette.border).frame(height: 1).padding(.leading, 14) }
                    HStack(spacing: 12) {
                        VStack(alignment: .leading, spacing: 3) {
                            Text(row.name)
                                .font(.system(size: 14.5, weight: .medium))
                                .foregroundColor(palette.text)
                                .lineLimit(1)
                                .truncationMode(.middle)
                            Text(row.reason.text)
                                .font(.system(size: 12))
                                .foregroundColor(palette.textDim)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .accessibilityElement(children: .combine)
                        if row.reason.reviewable {
                            PadButton("Review", id: "review:" + row.id.uuidString) {
                                Task { @MainActor in await batch.review(row) }
                            }
                            .buttonStyle(SheetButtonStyle())
                            .accessibilityLabel("Review " + row.name)
                        }
                    }
                    .padding(.horizontal, 14)
                    .frame(minHeight: 56)
                }
            }
            .background(RoundedRectangle(cornerRadius: 12).fill(palette.surface2))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(palette.border2, lineWidth: 1))
            .padding(.bottom, 18)
            HStack {
                Spacer()
                PadButton("Done") { SheetNav.close() }.buttonStyle(SheetButtonStyle(kind: .primary))
            }
        }
        .romQuestions()
        .onDisappear { batch.finish() }
    }
}
