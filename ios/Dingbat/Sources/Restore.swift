// Restoring an export (web index.js "Restoring an export"): one with a
// game's progress in it goes back into the game it came from. That is the
// library's copy of the ROM, whatever it is called, else the ROM in the zip,
// else the file the person picks.
import Foundation

enum GameRestore {
    private static var model: AppModel { AppModel.shared }
    private static var library: RomLibrary { RomLibrary.shared }

    /// One question or picker has gone before the next comes up: UIKit drops
    /// a presentation made while another is on its way out.
    private static func settle() async { try? await Task.sleep(nanoseconds: 500_000_000) }

    /// "Restore from ZIP…".
    @MainActor
    static func pick() {
        model.sheet = nil
        model.pickForRestore(.zip) { url in
            Task { @MainActor in
                guard let data = await read(url) else { return }
                let zip = await Task.detached(priority: .userInitiated) { ZipReader.read(data) }.value
                guard let zip, zip.progress != nil else {
                    await settle()
                    model.notice = "That ZIP has no saves dingbat can restore"
                    return
                }
                await restore(zip)
            }
        }
    }

    @MainActor
    private static func read(_ url: URL) async -> Data? {
        do { return try await model.readPicked(url) } catch {
            if !(error is CancellationError) { model.toast("Couldn't read that file", duration: 4) }
            return nil
        }
    }

    @MainActor
    static func restore(_ got: ZipReader.Contents) async {
        guard let from = got.progress else { return }
        model.sheet = nil // the questions below would open under it
        let saved = await Task.detached(priority: .userInitiated) { ExportCore.readProgress(from.zip, from.info) }.value
        await settle()
        guard let saved else {
            model.notice = "That export is damaged, so nothing was restored"
            return
        }
        if saved.ext == "nds" && !Settings.dsBetaOn {
            model.notice = "Turn on DS beta in Settings first"
            return
        }
        if let here = await find(saved) { return await restore(saved, into: here) }
        if let rom = got.rom, await isRom(of: saved, rom.rom) { return await restore(saved, with: rom) }
        await askForRom(saved)
    }

    private static func isRom(of saved: ExportCore.Progress, _ rom: Data) async -> Bool {
        guard rom.count == saved.size else { return false }
        return await Task.detached(priority: .userInitiated) { DriveSync.sha256(rom) == saved.sha256 }.value
    }

    /// The library's copy of the export's ROM, the one of its own name first.
    @MainActor
    private static func find(_ saved: ExportCore.Progress) async -> RomEntry? {
        let local = library.entries.filter { $0.isLocal && $0.bytes == saved.size }
        for e in local.filter({ $0.fileName == saved.game }) + local.filter({ $0.fileName != saved.game }) {
            if let rom = try? Data(contentsOf: e.url, options: .mappedIfSafe), await isRom(of: saved, rom) { return e }
        }
        return nil
    }

    /// Not here: the person picks the file, and its bytes say whether it is
    /// the one, not its name. Asked again until it is, or they leave it.
    @MainActor
    private static func askForRom(_ saved: ExportCore.Progress, wrong: Bool = false) async {
        let game = "“\(DriveSync.display(saved.game))”"
        guard await model.askRomWarn(wrong ? "That's a Different Game" : "Restore \(game)?",
                                     wrong ? "These saves need the same file \(game) was played from."
                                         : "Choose the game file these saves go with.",
                                     go: "Choose File…") else { return }
        await settle()
        model.pickForRestore(.game) { url in
            Task { @MainActor in
                guard let data = await read(url) else { return }
                let zipped = url.pathExtension.lowercased() == "zip"
                let rom: ZipReader.Result? = zipped
                    ? await Task.detached(priority: .userInitiated) { ZipReader.extractRom(from: data) }.value
                    : ZipReader.Result(name: url.lastPathComponent, rom: data, art: nil)
                await settle()
                if let rom, await isRom(of: saved, rom.rom) { return await restore(saved, with: rom) }
                await askForRom(saved, wrong: true)
            }
        }
    }

    /// The game goes into the library first, then its progress into it.
    @MainActor
    private static func restore(_ saved: ExportCore.Progress, with rom: ZipReader.Result) async {
        do {
            let stem = (rom.name as NSString).deletingPathExtension
            let e = try await library.add(romData: rom.rom, fileName: stem + "." + saved.ext)
            library.storeArt(rom.art, for: e)
            await restore(saved, into: e)
        } catch RomLibrary.ImportError.declined {
        } catch {
            model.toast(error.localizedDescription, duration: 4)
        }
    }

    @MainActor
    private static func restore(_ saved: ExportCore.Progress, into asked: RomEntry) async {
        var e = asked
        let session = GameSession.shared
        var replace = false
        if session.game == e || hasProgress(e) {
            let copy = (2..<1000).lazy.map { RomLibrary.numberedName(e.fileName, $0) }.first { name in
                !library.hasAnyLocalRecord(name) && !library.recents.contains { $0.string("name") == name }
            } ?? e.fileName
            let swaps = saved.records.contains { $0.kind == .battery && $0.player == 0 } && RomLibrary.hasKey("save:" + e.fileName)
            let when = saved.exportedMs > 0 ? "The export is from \(TileMenuView.fmtTime(saved.exportedMs))." : ""
            let answer = await model.askReplaceOrBoth(.init(
                title: "“\(e.name)” already has saves here", text: when,
                replace: "Replace them",
                replaceSub: "The export's saves take their place."
                    + (swaps ? " The in-game save here is kept for 30 days." : ""),
                bothSub: "Add the export as “\(DriveSync.display(copy))”."))
            switch answer {
            case nil: return
            case .replace:
                replace = true
                if session.game == e {
                    if model.sessionBusy { model.toast("Exit the online session first"); return }
                    model.closeGame()
                }
            case .both:
                do {
                    let rom = try Data(contentsOf: e.url)
                    let art = try? Data(contentsOf: e.artURL)
                    e = try await library.add(romData: rom, fileName: copy)
                    library.storeArt(art, for: e)
                } catch RomLibrary.ImportError.declined { return } catch {
                    model.notice = "No room on this device for a second copy"
                    return
                }
            }
        }
        // Nothing of Drive's lands between the check and the last file.
        var outcome: Outcome = .changed
        await DriveSync.shared.exclusively { outcome = put(saved.records, into: e, replace: replace) }
        switch outcome {
        case .changed:
            model.notice = "“\(e.name)” changed meanwhile, so nothing was restored. Try again."
        case .noRoom:
            model.notice = "Couldn't restore “\(e.name)”: this device is out of room"
        case .restored:
            await settle()
            if saved.records.contains(where: { $0.kind == .session || $0.kind == .checkpoint }) {
                model.openSheet(.moments(e, crash: false))
            }
            model.toast("“\(e.name)” restored")
        }
    }

    private static func hasProgress(_ e: RomEntry) -> Bool {
        library.hasSaveData(e) || Checkpoints.hasAny(e)
    }

    private enum Outcome { case restored, changed, noRoom }

    /// The export's files into the game (web restoreProgress). All of them
    /// are written beside the game's first and only then moved into place, so
    /// running out of room leaves the game as it was. A kind the export
    /// leaves out stays; the battery it replaces is kept (Restore Old Save).
    @MainActor
    private static func put(_ records: [ExportCore.Record], into e: RomEntry, replace: Bool) -> Outcome {
        guard e.isLocal, GameSession.shared.game != e, replace || !hasProgress(e) else { return .changed }
        GameSession.shared.waitForSessionWrites()
        let fm = FileManager.default
        let drive = DriveSync.shared
        let staged = e.dir.appendingPathComponent("restoring", isDirectory: true)
        try? fm.removeItem(at: staged)
        defer { try? fm.removeItem(at: staged) }
        var moves: [(from: URL, to: URL)] = []
        var battery: Data?
        do {
            try RomLibrary.ensureDir(staged)
            func stage(_ d: Data, _ to: URL) throws {
                let at = staged.appendingPathComponent(to.lastPathComponent)
                try d.write(to: at)
                moves.append((at, to))
            }
            var index = Checkpoints.Index()
            func checkpoint(_ slot: Int, _ r: ExportCore.Record) throws {
                try stage(r.data, Checkpoints.stateURL(e, slot))
                if let pic = r.picture { try stage(pic.data, Checkpoints.picURL(e, slot)) }
                index.list.append(.init(slot: slot, ts: r.ts, play: r.play, saveSig: r.saveSig))
            }
            for r in records {
                switch r.kind {
                case .battery:
                    if r.player == 0 { battery = r.data }
                    try stage(r.data, RomLibrary.files(forKey: "save:" + e.fileName + (r.player == 1 ? "-p2" : ""))[0])
                case .previous: break // below, once it is known whose is kept
                case .slot:
                    try stage(r.data, e.stateURL(slot: r.slot))
                    if let meta = slotMeta(r) { try stage(meta, e.stateMetaURL(slot: r.slot)) }
                case .session:
                    try stage(r.data, e.sessionURL)
                    try stage(SessionMeta(ts: r.ts, saveSig: r.saveSig, by: nil, dev: nil)
                        .header(state: r.data.count, pic: 0), e.sessionMetaURL)
                    if let pic = r.picture { try stage(pic.data, e.sessionPicURL) }
                    index.play = max(index.play, r.play)
                    if let slot = r.sharedSlot { try checkpoint(slot, r) }
                case .checkpoint: try checkpoint(r.slot, r)
                }
            }
            if !index.list.isEmpty || index.play > 0 {
                index.play = max(index.play, index.list.map(\.play).max() ?? 0)
                try stage(Checkpoints.json(index), Checkpoints.indexURL(e))
            }
        } catch {
            return .noRoom
        }

        let now = DriveSync.now()
        if let battery, let mine = try? Data(contentsOf: e.saveURL), !mine.isEmpty, mine != battery {
            drive.keepReplacedSave(e.fileName, mine)
        } else if let old = records.first(where: { $0.kind == .previous }), drive.keptSave(e.fileName) == nil {
            // Its 30 days start here.
            drive.keepRestoredSave(e.fileName, DriveSync.KeptSave(data: old.data, at: old.at, del: now, kept: now, why: old.why))
        }
        let keys = RomLibrary.perGameKeys(e.fileName)
        let states = (keys.saves + keys.session).filter { !$0.hasPrefix("save:") && RomLibrary.hasKey($0) }
        if records.contains(where: { [.slot, .session, .checkpoint].contains($0.kind) }) {
            RomLibrary.deleteKeys(states)
            Checkpoints.delete(e)
        }
        for m in moves {
            try? fm.removeItem(at: m.to)
            try? fm.moveItem(at: m.from, to: m.to)
        }
        CrashWatch.forget(e.fileName)
        drive.noteRestored(e.fileName, gone: states.filter { !RomLibrary.hasKey($0) })
        library.pictureGen += 1
        library.refresh()
        return .restored
    }

    /// A slot's thumbnail and time as Save States keeps them.
    private static func slotMeta(_ r: ExportCore.Record) -> Data? {
        guard r.ts > 0 || r.picture != nil else { return nil }
        var o = JSObject()
        o["ts"] = .number(r.ts)
        if let pic = r.picture {
            let type = pic.ext == ".jpg" ? "jpeg" : String(pic.ext.dropFirst())
            o["thumb"] = .string("data:image/\(type);base64,\(pic.data.base64EncodedString())")
        }
        return JSValue.object(o).data()
    }
}
