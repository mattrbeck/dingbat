import SwiftUI
import UIKit

/// App-level state: which screen is up, the hero, toasts and sheets (web:
/// body.running / showMainMenu / the hero / the toast stack / the modals).
final class AppModel: ObservableObject {
    static let shared = AppModel()

    enum Screen { case home, play }

    /// Sheets and modals (web: #states-modal, #saves-modal, ...). One at a
    /// time; the game stays paused while any is up.
    enum Sheet: Identifiable, Equatable {
        case settings(section: String?)
        case states, saves, rewind, cheats, prints, report, clip, link
        /// The core stopped on a bug of its own (FaultView).
        case fault
        case tileMenu(RomEntry), rename(RomEntry), export(RomEntry)
        /// Save Center; `crash`: the "stopped unexpectedly" form.
        case moments(RomEntry, crash: Bool)
        case addPictures
        case supporter
        /// What several files picked together left out (BatchAdd).
        case notAdded
        var id: String {
            switch self {
            case .settings: return "settings"
            case .states: return "states"
            case .saves: return "saves"
            case .rewind: return "rewind"
            case .cheats: return "cheats"
            case .prints: return "prints"
            case .report: return "report"
            case .clip: return "clip"
            case .link: return "link"
            case .fault: return "fault"
            case .tileMenu(let e): return "tile:" + e.id
            case .rename(let e): return "rename:" + e.id
            case .export(let e): return "export:" + e.id
            case .moments(let e, _): return "moments:" + e.id
            case .addPictures: return "addPictures"
            case .supporter: return "supporter"
            case .notAdded: return "notAdded"
            }
        }
    }

    struct Toast: Identifiable {
        let id = UUID()
        var text: String
        var action: (label: String, run: () -> Void)?
        var duration: Double
        /// Dismissed when the player goes back to the home screen.
        var game: Bool
        /// Bumped when a repeat extends it, so an older timer lets it be.
        var gen = 0
        /// Work under way: a spinner, and it stays until dismissed.
        var busy = false
    }

    @Published var screen: Screen = .home
    /// The game played this visit, which heads the home screen (web
    /// playedThisVisit). Paused while it is the one in memory, else closed.
    @Published var heroGame: RomEntry?
    @Published var sheet: Sheet?
    @Published private(set) var toasts: [Toast] = []
    /// The in-game menu (hamburger) is open.
    @Published var menuOpen = false
    /// Phone landscape: the top bar is down (a tap on the picture toggles it).
    @Published var topbarOpen = false
    /// A controller is connected and Settings hides the touch controls.
    @Published var gamepadHidesTouch = false
    /// Unseen printed photos (the menu's dot).
    /// A print not yet looked at: the dot trail to Printed Photos, kept
    /// across launches (web printer-photos seen flag).
    @Published var newPrints = UserDefaults.standard.bool(forKey: "prints-new") {
        didSet { UserDefaults.standard.set(newPrints, forKey: "prints-new") }
    }
    /// A game with no ROM here whose file the person is picking again
    /// ("Find the File…").
    @Published var relinking: RomEntry?
    /// A picked file of a different size than the game had: asked first.
    @Published var relinkConfirm: (entry: RomEntry, bytes: Data)?
    /// A Drive-only game coming down to be opened (the tile's "Opening…").
    @Published var opening: String?
    /// Tiles whose download failed (until the next tap), or just finished
    /// (a check for 2 s).
    @Published var tileFailed = Set<String>()
    @Published var tileDone = Set<String>()

    /// "Games removed on another device": the games, answered by Continue
    /// (false) or Restore (true).
    @Published var tombstonePrompt: [String]?
    /// Sheets on screen that draw their own toast stack (sheetToasts); while
    /// one is up the root stack under it stays hidden, or a toast shows twice.
    @Published var sheetToastHosts = 0
    /// One question about a file before it is accepted (web askRomWarn).
    @Published var romWarn: (title: String, text: String, go: String)?
    private var romWarnAnswer: CheckedContinuation<Bool, Never>?
    /// Replace what is here or keep both (web askReplaceOrBoth).
    enum RomClashAnswer { case replace, both }
    struct ReplaceOrBoth {
        var title: String, text: String
        var replace: String, replaceSub: String, bothSub: String
    }
    @Published var romClash: ReplaceOrBoth?
    private var romClashAnswer: CheckedContinuation<RomClashAnswer?, Never>?
    /// A restore's file picker (GameRestore): the export, then, when its game
    /// is not here, the game.
    enum RestorePick { case zip, game }
    @Published var restorePick: RestorePick?
    private(set) var restoreTake: (URL) -> Void = { _ in }
    /// A plain notice with OK (web alert()).
    @Published var notice: String? {
        didSet { if let notice { NSLog("notice: %@", notice) } }  // ios/e2e, as with toasts
    }
    /// A save or state handed to the app ("Open in dingbat"), waiting for
    /// Manage Saves to take it through its confirms.
    var pendingImport: (data: Data, fileName: String)?
    private var tombstoneAnswer: CheckedContinuation<Bool, Never>?

    let session = GameSession.shared
    let library = RomLibrary.shared
    let settings = Settings.shared

    private init() {
        session.onPrint = { [weak self] img in self?.printed(img) }
    }

    var heroPaused: Bool { heroGame != nil && session.game == heroGame }

    /// A game in a session that cannot just be closed: an online link or
    /// local 2P (web gameFlags.busy). The hero cannot draw it, and every
    /// action on its files waits for the session to end.
    var sessionBusy: Bool { session.game != nil && (NetLink.shared.holdsCore || session.twoPlayer) }

    // MARK: toasts

    /// web pushToast: the newest goes on top and older ones stay put; a
    /// repeated plain message extends the one showing, and a repeated offer
    /// replaces it so the freshest action runs. At most three.
    func toast(_ text: String, action: (String, () -> Void)? = nil, duration: Double? = nil, game: Bool = false) {
        #if DEBUG
        NSLog("toast: %@", text)  // ios/e2e reads what the player was told
        #endif
        // VoiceOver reads every toast; an offer stays until it is taken or
        // dismissed, since finding it by swiping takes longer than 8 s.
        let voiceOver = UIAccessibility.isVoiceOverRunning
        let ms = action != nil && voiceOver ? .infinity : duration ?? (action == nil ? 2.2 : 8)
        if voiceOver {
            UIAccessibility.post(notification: .announcement,
                                 argument: action.map { "\(text). \($0.0)" } ?? text)
        }
        for live in toasts where live.text == text {
            if action == nil && live.action == nil {
                if let i = toasts.firstIndex(where: { $0.id == live.id }) {
                    toasts[i].gen += 1
                    armToast(toasts[i], ms)
                }
                return
            }
            if let action, live.action?.label == action.0 { dismissToast(live.id) }
        }
        let t = Toast(text: text, action: action.map { (label: $0.0, run: $0.1) }, duration: ms, game: game)
        toasts.insert(t, at: 0)
        if toasts.count > 3 { toasts.removeLast(toasts.count - 3) }
        armToast(t, ms)
    }

    /// A toast for work under way (web's "Adding games" one): it stays, its
    /// text follows the work (setToast), and its action calls the work off.
    func busyToast(_ text: String, action: (String, () -> Void)) -> UUID {
        #if DEBUG
        NSLog("toast: %@", text)
        #endif
        if UIAccessibility.isVoiceOverRunning {
            UIAccessibility.post(notification: .announcement, argument: "\(text). \(action.0)")
        }
        let t = Toast(text: text, action: (label: action.0, run: action.1), duration: .infinity, game: false, busy: true)
        toasts.insert(t, at: 0)
        if toasts.count > 3 { toasts.removeLast(toasts.count - 3) }
        return t.id
    }

    /// False once the toast is gone.
    @discardableResult
    func setToast(_ id: UUID, text: String) -> Bool {
        guard let i = toasts.firstIndex(where: { $0.id == id }) else { return false }
        toasts[i].text = text
        return true
    }

    /// A picked file's bytes (PickedRead). Once the read has taken a moment
    /// it says so, with a Cancel: the file is on its way down from iCloud.
    @MainActor
    func readPicked(_ url: URL, saying verb: String = "Opening") async throws -> Data {
        final class Shown { var id: UUID? }
        let read = PickedRead(), shown = Shown()
        let late = Task { @MainActor in
            try? await Task.sleep(nanoseconds: 400_000_000)
            guard !Task.isCancelled else { return }
            shown.id = busyToast("\(verb) \(url.lastPathComponent)", action: ("Cancel", { read.cancel() }))
        }
        defer {
            late.cancel()
            if let id = shown.id { dismissToast(id) }
        }
        return try await read.data(url)
    }

    private func armToast(_ t: Toast, _ seconds: Double) {
        guard seconds.isFinite else { return }
        let id = t.id, gen = t.gen
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { [weak self] in
            guard let self, self.toasts.first(where: { $0.id == id })?.gen == gen else { return }
            self.dismissToast(id)
        }
    }

    func dismissToast(_ id: UUID) {
        toasts.removeAll { $0.id == id }
    }

    // MARK: navigation

    /// Open a game and go to the play screen. `resume`: put its session back
    /// in during the boot (the hero's Resume, a tile in Resume mode).
    /// `moment`: an earlier moment chosen in Save Center, which goes in with
    /// its battery; `fresh`: from the in-game save, no offer. False: a moment
    /// did not go in.
    @discardableResult
    func launch(_ entry: RomEntry, resume: Bool, moment: Data? = nil, fresh: Bool = false) -> Bool {
        tapGen &+= 1 // a tap held for the boot's pull gives way to this
        // No ROM here: Drive hands it back, or the person finds the file.
        if !entry.isLocal {
            if DriveSync.shared.driveHasRom(entry.fileName) { fetchThenLaunch(entry, resume: resume) }
            else {
                // A tap on a game whose file is gone: found, it opens (web
                // relinkGameAction {launch}).
                relinking = entry
                relinkLaunch = true
            }
            return false
        }
        toasts.removeAll { $0.game }
        let result = session.open(entry, resume: resume)
        guard result != .failed else {
            heroGame = heroGame.flatMap { library.entry(named: $0.fileName) }
            screen = .home
            toast("Couldn't start “\(entry.name)” — the file may not be a game", duration: 4)
            return false
        }
        heroGame = entry
        menuOpen = false
        topbarOpen = false
        // Measured while the tapped picture is still on screen.
        if moment == nil { Flights.shared.launching(entry, resumed: result == .resumed) }
        withAnimation(Motion.arrive(Motion.base)) { screen = .play }
        if let moment {
            if let why = session.apply(state: moment, keepRewind: false) {
                toast(why, duration: 6, game: true)
                return false
            }
            // Its battery is the game's save now (the newer one was kept).
            dingbat_flush_save()
            return true
        }
        switch result {
        case .savedSince:
            toast("The game has saved since — starting from that save", duration: 4, game: true)
        case .resumeRejected(let why):
            toast(why + " Started from the in-game save instead.", duration: 6, game: true)
        case .ok where !resume && !fresh:
            offerSession(entry)
        default:
            break
        }
        return true
    }

    /// Local 2P on this game (the tile's 2P, behind `-2p`).
    func launchTwoPlayer(_ entry: RomEntry) {
        toasts.removeAll { $0.game }
        guard session.openTwoPlayer(entry) else { return }
        heroGame = entry
        menuOpen = false
        topbarOpen = false
        withAnimation(Motion.arrive(Motion.base)) { screen = .play }
    }

    /// Booted from the save with a session still standing: offer it (web
    /// offerAutoResume, "Last session saved 5m ago [Resume]").
    private func offerSession(_ entry: RomEntry) {
        guard let s = library.resumableSession(entry) else { return }
        toast("Last session saved \(Self.fmtAgo(s.meta.ts))", action: ("Resume", { [weak self] in
            guard let self, self.session.game == entry else { return }
            guard let now = self.library.resumableSession(entry) else {
                self.toast("The game has saved since — that session is gone")
                return
            }
            if self.session.apply(state: now.bytes, keepRewind: false) == nil {
                self.toast("Resumed")
            }
        }), duration: 8, game: true)
    }

    /// A tile tap (web openLibraryGame): the hero's game in memory resumes
    /// as it is; otherwise "Opening a game from the library" decides.
    func openLibraryGame(_ entry: RomEntry) {
        Flights.shared.source("tile:" + entry.id, entry)
        if session.game == entry {
            resumeFromHero()
            return
        }
        tapGame(entry, resume: settings.libraryOpen == .resume)
    }

    /// A tap that opens a game (a tile, the closed hero): one that has
    /// stopped unexpectedly twice in a row asks first (web crashGate).
    func tapGame(_ entry: RomEntry, resume: Bool, fresh: Bool = false) {
        if CrashWatch.streak(entry.fileName) >= CrashWatch.askStreak && session.game != entry && entry.isLocal {
            openSheet(.moments(entry, crash: true))
            return
        }
        // A local game tapped while the boot's pull is out waits for Drive's
        // newer moment of it, if there is one (DriveSync.holdForBootPull); a
        // later tap or open takes the open from it.
        if DriveSync.shared.checking.contains(entry.fileName) { return } // already held: this tap adds nothing
        guard DriveSync.shared.bootPullOut, entry.isLocal, session.game != entry else {
            launch(entry, resume: resume, fresh: fresh)
            return
        }
        tapGen &+= 1
        let gen = tapGen
        Task { @MainActor in
            await DriveSync.shared.holdForBootPull(entry.fileName)
            if gen == tapGen { launch(entry, resume: resume, fresh: fresh) }
        }
    }
    /// Which tap is the latest (tapGame).
    private var tapGen = 0

    /// Back into an earlier moment (web resumeMoment): the game boots on its
    /// save and the moment goes in. One from before the last in-game save
    /// takes its battery back with it; the newer save is kept aside first.
    func resumeMoment(_ e: RomEntry, _ m: Checkpoints.Moment) {
        if session.game == e && NetLink.shared.holdsCore {
            toast("Exit the online session first")
            return
        }
        // The running game's battery as it is now is the one that may go.
        if session.game == e { dingbat_flush_save() }
        guard let bytes = Checkpoints.bytes(e, m), !bytes.isEmpty else {
            toast("That moment is no longer stored")
            return
        }
        let before = try? Data(contentsOf: e.oldSaveURL)
        var kept: Data?
        if let cur = try? Data(contentsOf: e.saveURL), !cur.isEmpty,
           m.saveSig != RomLibrary.saveSignature(cur) {
            DriveSync.shared.keepReplacedSave(e.fileName, cur)
            kept = try? Data(contentsOf: e.oldSaveURL)
        }
        // A moment that did not go in replaced nothing: the old save kept
        // until now is still the one to offer.
        if !launch(e, resume: false, moment: bytes), let kept { DriveSync.shared.unkeep(e.fileName, kept, back: before) }
    }

    /// Back to the game in memory.
    func resumeFromHero() {
        guard session.game != nil else {
            if let h = heroGame { launch(h, resume: true) }
            return
        }
        menuOpen = false
        if let g = session.game { Flights.shared.resuming(g) }
        withAnimation(Motion.arrive(Motion.base)) { screen = .play }
        session.setPaused(false)
    }

    /// The menu's Library: pause, store the picture and the session, flush
    /// the save, go home (web showMainMenu).
    func showMainMenu() {
        menuOpen = false
        topbarOpen = false
        session.setPaused(true)
        session.persistSession()
        session.storeLastFrame()
        session.flushSave()
        toasts.removeAll { $0.game }
        // Where the screen is, before it goes: the picture flies from here.
        Flights.shared.goingHome()
        withAnimation(Motion.arrive(Motion.base)) { screen = .home }
    }

    /// The paused hero's Close: the session is kept, the core goes.
    func closeGame() {
        session.close()
        library.refresh()
    }

    /// Whether opening the sheet paused the game, so its dismissal resumes
    /// it; a game the player had paused stays paused.
    var sheetPausedGame = false

    /// Whether the open menu paused the game (a controller's menu shortcut
    /// does; the hamburger does not), so closing it resumes.
    private var menuPausedGame = false

    /// The end of a pause put on the game for the player (systemRelease):
    /// it plays on only with nothing over it. Under a sheet or the menu it
    /// is theirs to give back when they close, as for a game that was
    /// running when they opened; on the home screen, Resume's (web giveBackHold).
    func giveBackHold() {
        guard screen == .play else { return }
        if sheet != nil { sheetPausedGame = true }
        else if menuOpen { menuPausedGame = true }
        else { session.setPaused(false) }
    }

    func openMenu(paused: Bool) {
        // One left by a way out that skipped closeMenu (Library) is not this menu's.
        if !menuOpen { menuPausedGame = false }
        if paused, session.game != nil, !session.paused {
            session.setPaused(true)
            menuPausedGame = true
        }
        withAnimation(Motion.shown(true)) { menuOpen = true }
    }

    func closeMenu() {
        withAnimation(Motion.shown(false)) { menuOpen = false }
        if menuPausedGame && sheet == nil && screen == .play { session.setPaused(false) }
        menuPausedGame = false
    }

    /// A tap on the bar with the menu open: the menu goes and the tap does
    /// its own thing. A pause the menu made stays (the player is at the
    /// controls); Pause / Resume is theirs.
    func closeMenuForBar() {
        withAnimation(Motion.shown(false)) { menuOpen = false }
        menuPausedGame = false
    }

    func toggleMenu() {
        if menuOpen { closeMenu() } else { openMenu(paused: false) }
    }

    func openSheet(_ s: Sheet) {
        menuOpen = false
        menuPausedGame = false
        sheetPausedGame = screen == .play && session.game != nil && !session.paused
        if sheetPausedGame { session.setPaused(true) }
        sheet = s
    }

    /// Ask whether games deleted on another device go here too (web
    /// confirmTombstones). True = Restore.
    @MainActor
    func confirmTombstones(_ games: [String]) async -> Bool {
        #if DEBUG
        // Dev hook for headless tests: `-answer-tombstones continue|restore`.
        let args = ProcessInfo.processInfo.arguments
        if let i = args.firstIndex(of: "-answer-tombstones"), i + 1 < args.count {
            return args[i + 1] == "restore"
        }
        #endif
        tombstoneAnswer?.resume(returning: false)
        return await withCheckedContinuation { cont in
            tombstoneAnswer = cont
            tombstonePrompt = games
        }
    }

    @MainActor
    func askRomWarn(_ title: String, _ text: String, go: String = "Load Anyway") async -> Bool {
        #if DEBUG
        // Dev hook for headless tests: `-answer-rom-warn` says yes.
        if ProcessInfo.processInfo.arguments.contains("-answer-rom-warn") {
            NSLog("asked: %@", title)
            return true
        }
        #endif
        romWarnAnswer?.resume(returning: false)
        return await withCheckedContinuation { cont in
            romWarnAnswer = cont
            romWarn = (title, text, go)
        }
    }

    /// Replace (this file takes the name and the save that goes by it),
    /// both (it goes in under `numbered`), or nil (nothing is added).
    @MainActor
    func askRomClash(_ asked: String, _ numbered: String) async -> RomClashAnswer? {
        let name = DriveSync.display(asked)
        return await askReplaceOrBoth(ReplaceOrBoth(
            title: "You already have a game named “\(name)”",
            text: "The file you added is a different game with the same name.",
            replace: "Replace the game",
            replaceSub: "Use this file for “\(name)”. Its save and save states stay with it.",
            bothSub: "Add this one as “\(DriveSync.display(numbered))”. It starts with no save."))
    }

    @MainActor
    func askReplaceOrBoth(_ ask: ReplaceOrBoth) async -> RomClashAnswer? {
        #if DEBUG
        // Dev hook for headless tests: `-answer-rom-clash replace|both|cancel`.
        let args = ProcessInfo.processInfo.arguments
        if let i = args.firstIndex(of: "-answer-rom-clash"), i + 1 < args.count {
            return args[i + 1] == "replace" ? .replace : args[i + 1] == "both" ? .both : nil
        }
        #endif
        romClashAnswer?.resume(returning: nil)
        return await withCheckedContinuation { cont in
            romClashAnswer = cont
            romClash = ask
        }
    }

    /// The picker for a restore; nothing is called when it is left.
    func pickForRestore(_ what: RestorePick, then take: @escaping (URL) -> Void) {
        #if DEBUG
        // Dev hook for headless tests: `-restore-game a.gb,b.gb`, the files
        // in Documents picked when asked for the game, one each time.
        if what == .game, let i = ProcessInfo.processInfo.arguments.firstIndex(of: "-restore-game") {
            let names = ProcessInfo.processInfo.arguments[i + 1].split(separator: ",").map(String.init)
            defer { restorePicks += 1 }
            if restorePicks < names.count { take(RomLibrary.docs.appendingPathComponent(names[restorePicks])) }
            return
        }
        #endif
        restoreTake = take
        restorePick = what
    }
    #if DEBUG
    private var restorePicks = 0
    #endif

    func answerRomClash(_ answer: RomClashAnswer?) {
        romClash = nil
        romClashAnswer?.resume(returning: answer)
        romClashAnswer = nil
    }

    func answerRomWarn(_ go: Bool) {
        romWarn = nil
        romWarnAnswer?.resume(returning: go)
        romWarnAnswer = nil
    }

    /// "Open in dingbat" (web handleDroppedFile): a save or state goes into
    /// the running game; anything else is a ROM or zip to add and open.
    @MainActor
    func openIncoming(_ url: URL) async {
        let ext = url.pathExtension.lowercased()
        if RomLibrary.saveExtensions.contains(ext) || ext == "state" {
            let kind = ext == "state" ? "save state" : "save file"
            if sessionBusy {
                notice = "Can't import a \(kind) while a link cable is connected. Disconnect first, then try again."
                return
            }
            guard session.game != nil else {
                notice = "Open a game first, then open its \(kind) to import it."
                return
            }
            let data: Data
            do { data = try SheetFiles.coordinated(url) } catch {
                notice = error is SheetFiles.TooLarge ? "That file is too large to open." : "Couldn't read that file."
                return
            }
            pendingImport = (data, url.lastPathComponent)
            openSheet(.saves)
            return
        }
        do {
            let e = try await library.importRom(from: url)
            launch(e, resume: false)
        } catch RomLibrary.ImportError.hasProgress(let got) {
            await GameRestore.restore(got)
        } catch RomLibrary.ImportError.declined {
        } catch {
            toast(error.localizedDescription, duration: 4)
        }
    }

    /// Files picked in Add games. One is added and opened, booting from its
    /// save (then offers its session; web openRomPicker → addRecentRom →
    /// loadRom); several go into the library together and none opens.
    func addPicked(_ urls: [URL]) {
        guard urls.count == 1 else {
            BatchAdd.shared.add(urls)
            return
        }
        Task { @MainActor in
            do {
                let e = try await library.importRom(from: urls[0])
                launch(e, resume: false)
            } catch RomLibrary.ImportError.hasProgress(let got) {
                await GameRestore.restore(got)
            } catch RomLibrary.ImportError.declined {
            } catch {
                toast(error.localizedDescription, duration: 4)
            }
        }
    }

    func answerTombstones(restore: Bool) {
        tombstonePrompt = nil
        tombstoneAnswer?.resume(returning: restore)
        tombstoneAnswer = nil
    }

    // MARK: games with no ROM here

    /// A Drive-only game's tap (web fetchTileGame): down, then open. A tap
    /// on another tile meanwhile is the later word: this one just downloads.
    private func fetchThenLaunch(_ e: RomEntry, resume: Bool) {
        let name = e.fileName
        opening = name
        tileFailed.remove(name)
        Task { @MainActor in
            let ok = await DriveSync.shared.downloadGame(name)
            let mine = opening == name
            if mine { opening = nil }
            guard ok else { tileFailed.insert(name); return }
            if mine { launch(RomEntry(fileName: name), resume: resume) } else { markDone(name) }
        }
    }

    /// The tile's ↓ and the menu's Download to This Device.
    func downloadOnly(_ e: RomEntry) {
        let name = e.fileName
        tileFailed.remove(name)
        Task { @MainActor in
            if await DriveSync.shared.downloadGame(name) {
                markDone(name)
                toast("Synced to this device")
            } else {
                tileFailed.insert(name)
            }
        }
    }

    /// "Download and Export…" (web): the game comes down, then Export… opens.
    func downloadThenExport(_ e: RomEntry) {
        let name = e.fileName
        tileFailed.remove(name)
        Task { @MainActor in
            if await DriveSync.shared.downloadGame(name) {
                markDone(name)
                openSheet(.export(RomEntry(fileName: name)))
            } else {
                tileFailed.insert(name)
            }
        }
    }

    private func markDone(_ name: String) {
        tileDone.insert(name)
        DispatchQueue.main.asyncAfter(deadline: .now() + 2) { [weak self] in self?.tileDone.remove(name) }
    }

    /// Find the File: the picked bytes go under the game's own name, so its
    /// save pairs with it again (web relinkGameAction).
    func relink(_ e: RomEntry, to url: URL) {
        guard url.pathExtension.lowercased() == e.ext else {
            toast("“\(e.name)” needs a .\(e.ext) file", duration: 4)
            return
        }
        Task { @MainActor in
            let data: Data
            do { data = try await readPicked(url, saying: "Getting") } catch {
                if !(error is CancellationError) { toast("Couldn't read that file", duration: 4) }
                return
            }
            guard !data.isEmpty else {
                toast("Couldn't read that file", duration: 4)
                return
            }
            let noted = library.romSize(e.fileName)
            if noted > 0 && noted != data.count {
                relinkConfirm = (e, data)
                return
            }
            guard await RomLibrary.confirmSuspect(data, name: url.lastPathComponent, ext: e.ext) else { return }
            finishRelink(e, data)
        }
    }

    func finishRelink(_ e: RomEntry, _ data: Data) {
        relinkConfirm = nil
        let open = relinkLaunch
        relinkLaunch = false
        do { try data.write(to: e.url, options: .atomic) } catch {
            toast("Couldn't keep that file", duration: 4)
            return
        }
        library.noteRomSize(e.fileName, data.count)
        AddPictures.clearBlank([e.fileName])  // a new file: the next run may picture it
        DriveSync.shared.markGameUpload(e.fileName)
        library.pictureGen += 1
        library.refresh()
        toast("“\(e.name)” is back on this device")
        if open { launch(e, resume: false) }
    }

    /// The pending Find the File came from a tap on the game, so it opens
    /// once found; from the tile menu it does not.
    var relinkLaunch = false

    // MARK: printer

    func printed(_ img: UIImage) {
        PrintStore.add(img, game: session.game?.fileName)
        newPrints = true
        toast("Photo printed", action: ("View", { [weak self] in self?.openSheet(.prints) }), duration: 6)
    }

    static func fmtAgo(_ ts: Double) -> String {
        let m = Int(((Date().timeIntervalSince1970 * 1000 - ts) / 60000).rounded())
        if m < 1 { return "moments ago" }
        if m < 60 { return "\(m)m ago" }
        let h = Int((Double(m) / 60).rounded())
        if h < 48 { return "\(h)h ago" }
        return "\(Int((Double(h) / 24).rounded()))d ago"
    }
}

/// Game Boy Printer photos (web `prints`, newest first, up to 30).
enum PrintStore {
    static func all() -> [URL] {
        let files = (try? FileManager.default.contentsOfDirectory(
            at: RomLibrary.printsDir, includingPropertiesForKeys: nil)) ?? []
        return files.filter { $0.pathExtension == "png" }
            .sorted { $0.lastPathComponent > $1.lastPathComponent }
    }

    /// Each print remembers its game (web photo.game): stored as
    /// print-<ms>--<game>.png, so the newest still sorts first.
    static func game(of url: URL) -> String? {
        let n = url.deletingPathExtension().lastPathComponent
        guard let r = n.range(of: "--") else { return nil }
        return String(n[r.upperBound...])
    }

    /// The name it is shared under (web: <game>-print-<stamp>.png).
    static func shareName(_ url: URL) -> String {
        let n = url.deletingPathExtension().lastPathComponent
        let stamp = n.dropFirst("print-".count).prefix { $0.isNumber }
        guard let g = game(of: url) else { return url.lastPathComponent }
        return (g as NSString).deletingPathExtension + "-print-" + stamp + ".png"
    }

    /// A renamed game's prints follow it.
    static func rename(from old: String, to new: String) {
        for u in all() where game(of: u) == old {
            let stamp = u.deletingPathExtension().lastPathComponent.components(separatedBy: "--")[0]
            try? FileManager.default.moveItem(at: u, to: RomLibrary.printsDir.appendingPathComponent("\(stamp)--\(new).png"))
        }
    }

    static func add(_ img: UIImage, game: String? = nil) {
        // 2x nearest neighbour, as the web gallery shows them.
        let size = CGSize(width: img.size.width * 2, height: img.size.height * 2)
        let fmt = UIGraphicsImageRendererFormat()
        fmt.scale = 1
        let big = UIGraphicsImageRenderer(size: size, format: fmt).image { ctx in
            ctx.cgContext.interpolationQuality = .none
            img.draw(in: CGRect(origin: .zero, size: size))
        }
        let stamp = Int(Date().timeIntervalSince1970 * 1000)
        let name = "print-\(stamp)" + (game.map { "--" + $0 } ?? "") + ".png"
        try? big.pngData()?.write(to: RomLibrary.printsDir.appendingPathComponent(name))
        for old in all().dropFirst(30) { try? FileManager.default.removeItem(at: old) }
    }
}
