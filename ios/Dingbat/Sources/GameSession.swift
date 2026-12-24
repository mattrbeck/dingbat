import AVFoundation
import QuartzCore
import SwiftUI
import UIKit

/// The running game: the CADisplayLink loop and every call into
/// libdingbat.a that is about playing (web/index.js tick, loadRom, the speed
/// flags, rewind, save states, sessions). Core calls stay on the main thread;
/// the audio render block only touches the realtime-safe dingbat_audio_* API.
///
/// Pacing: the display clock, as the web paces by requestAnimationFrame.
/// Each tick owes frames for the time since the last one; on a 60 Hz display
/// (or a multiple) the game runs at exactly 60 frames a second, one per
/// refresh, 0.46% above the GBA's 59.73 so no refresh repeats or skips a
/// frame. The audio reader absorbs the difference between the two clocks by
/// resampling a hair (dingbat_ios_audio.c). 2x halves the samples per frame
/// and slow motion doubles them, so the same rule runs both. Fast-forward
/// runs frames for most of each display interval and plays what it can.
final class GameSession: NSObject, ObservableObject {
    static let shared = GameSession()

    enum Speed { case normal, fastForward, double, slow }

    @Published private(set) var game: RomEntry?
    @Published private(set) var paused = false {
        didSet {
            #if DEBUG
            if paused != oldValue { NSLog("game: %@", paused ? "paused" : "running") }  // ios/e2e reads it
            #endif
        }
    }
    /// Frames stepped by hand since the pause: the player is reading the
    /// picture, so it shows undimmed (PictureVeil).
    @Published private(set) var stepping = false
    @Published private(set) var speed: Speed = .normal
    @Published private(set) var rewinding = false
    @Published private(set) var fps: Int = 0
    /// web: the fps readout shows only when the count is not what the mode
    /// expects (always while fast-forwarding).
    @Published private(set) var fpsUnusual = false
    @Published private(set) var sleeping = false
    @Published private(set) var isGB = false
    /// A Nintendo DS game: its own core, screens, controls and gates (web
    /// body.nds-mode).
    @Published private(set) var isNDS = false
    @Published private(set) var mp2kAvailable = false
    @Published private(set) var hleActive = false
    /// Settings › Audio's HLE switched off for this game only (the top-bar
    /// note); never saved.
    @Published var hleSessionOff = false
    @Published private(set) var tiltKind: Int = 0
    @Published private(set) var hasCamera = false
    /// Not published here (a rumble game's motor can flip every tick in
    /// fast-forward, rebuilding every view observing the session): the
    /// screen's shake observes RumbleState.
    private(set) var rumbling = false {
        didSet { if RumbleState.shared.on != rumbling { RumbleState.shared.on = rumbling } }
    }
    /// The presented picture's size in native pixels (256x224 once an SGB
    /// border arrives). Published only when it changes: a per-frame value
    /// here would rebuild every view observing the session 60 times a second.
    @Published private(set) var outSize = CGSize(width: 240, height: 160)
    /// Inputs currently held, by id (touch, controller and hardware keys
    /// merged). Not published here: every view observing the session would
    /// rebuild on each press. The input display observes HeldInputs instead.
    private(set) var held: Set<Int> = [] {
        didSet { if HeldInputs.shared.held != held { HeldInputs.shared.held = held } }
    }
    /// Local 2P: both players' cores run (TwoPlayer).
    @Published private(set) var twoPlayer = false
    /// The player the touch controls (and keyboard) drive in 2P.
    @Published private(set) var focusPlayer = 0

    private var link: CADisplayLink?
    /// The renderer's CAMetalDisplayLink paces the game instead (a DS game).
    private var metalLinked = false
    private var framesThisSecond = 0
    private var fpsWindowStart: CFTimeInterval = 0
    /// Pauses iOS puts on the game: "inactive" (Control Center, the app
    /// switcher, a call, the background) and "audio" (an interruption: an
    /// alarm, Siri, a call). The game runs again when the last one lifts if
    /// one of them paused it; any pause or resume of the player's own in
    /// between wins.
    private var systemHolds: Set<String> = []
    private var pausedBySystem = false
    private var lastRewindPop: CFTimeInterval = 0
    private var playTime: CFTimeInterval = 0          // seconds run since the last checkpoint
    /// Seconds this run has played, and the game's play clock (ms) before
    /// it: the clock checkpoints are spaced on (Checkpoints).
    private var runPlay: CFTimeInterval = 0
    private var playBase: Double = 0
    private var playClock: Double { playBase + runPlay * 1000 }
    /// Seconds of play between checkpoints (web CHECKPOINT_PLAY_MS); DEBUG
    /// builds take `-ckpt-every N` for tests.
    static let checkpointEvery: CFTimeInterval = {
        #if DEBUG
        let a = ProcessInfo.processInfo.arguments
        if let i = a.firstIndex(of: "-ckpt-every"), i + 1 < a.count, let n = Double(a[i + 1]) { return n }
        #endif
        return 60
    }()
    /// The audio ring's depth at normal speed, in 32768 Hz frames (~33 ms):
    /// enough to carry the refresh with no new frame at true speed. DEBUG
    /// builds take `-audio-target-ms N` for tests.
    static let audioTarget: Int32 = {
        #if DEBUG
        let a = ProcessInfo.processInfo.arguments
        if let i = a.firstIndex(of: "-audio-target-ms"), i + 1 < a.count, let n = Double(a[i + 1]) {
            return Int32(n * 32.768)
        }
        #endif
        return 1081
    }()
    private var shotTime: CFTimeInterval = 0          // seconds run since the last library picture
    private var saveCheckTime: CFTimeInterval = 0
    private var lastTick: CFTimeInterval = 0
    private var frameDebt: Double = 0                 // frames owed to the display clock
    private var ffFrameCost: Double = 0               // a recent fast-forward frame's cost (s), decaying peak
    private var sources: [String: Set<Int>] = [:]     // held inputs per source ("touch", "pad"...)
    /// Whether the game in memory moved since its last session snapshot
    /// (web sessionMoved): a game sitting paused takes no new snapshot.
    private(set) var sessionMoved = true
    private var lastSaveSig: String?
    private var rumbleWasOn = false

    /// Hooks the app installs (haptics, printer gallery, controllers).
    var onRumble: ((Bool) -> Void)?
    var onPrint: ((UIImage) -> Void)?
    var onTick: (() -> Void)?

    private override init() {
        super.init()
        NotificationCenter.default.addObserver(
            self, selector: #selector(appWillResignActive),
            name: UIApplication.willResignActiveNotification, object: nil)
        NotificationCenter.default.addObserver(
            self, selector: #selector(appDidEnterBackground),
            name: UIApplication.didEnterBackgroundNotification, object: nil)
        NotificationCenter.default.addObserver(
            self, selector: #selector(appDidBecomeActive),
            name: UIApplication.didBecomeActiveNotification, object: nil)
        NotificationCenter.default.addObserver(
            self, selector: #selector(appWillTerminate),
            name: UIApplication.willTerminateNotification, object: nil)
    }

    var biosPath: String? {
        guard let g = game, !g.isNDS else { return nil }
        let url = g.isGBA ? RomLibrary.gbaBiosURL : RomLibrary.gbcBootromURL
        return FileManager.default.fileExists(atPath: url.path) ? url.path : nil
    }

    // MARK: open / close

    enum OpenResult: Equatable { case ok, failed, resumed, savedSince, resumeRejected(String) }

    /// Boot a game. `resume` puts its session back in during the boot when
    /// one still counts (web launchRom {resume}); otherwise it boots from the
    /// in-game save.
    @discardableResult
    func open(_ entry: RomEntry, resume: Bool) -> OpenResult {
        ClipExporter.shared.gameLeaving()
        NetLink.shared.shutdown()
        AddPictures.shared.cancel()  // the launch takes the core
        if game != nil { leaveGame() }
        endTwoPlayer()
        dingbat_init()
        let bios = entry.isGBA ? RomLibrary.gbaBiosURL : RomLibrary.gbcBootromURL
        // A DS game boots on dingbat_set_nds_bios's dumps (or the HLE BIOS
        // and the built-in firmware) and this device's flash.
        if entry.isNDS { NdsState.prepareLoad() }
        let biosArg = !entry.isNDS && FileManager.default.fileExists(atPath: bios.path) ? bios.path : nil
        let path = RomLibrary.shared.prepareCoreLink(entry)?.path ?? entry.url.path
        let rc = biosArg.map { dingbat_load_rom(path, $0) } ?? dingbat_load_rom(path, nil)
        guard rc == 0 else {
            // The old game was already left; nothing of it may stay loaded
            // (a later flush would write its battery over this one's files).
            dingbat_unload(1)
            stopLink()
            game = nil
            isNDS = false
            NdsState.shared.left()
            paused = false
            clearInputs()
            UIApplication.shared.isIdleTimerDisabled = false
            AudioOutput.shared.refreshSession()
            return .failed
        }
        game = entry
        isGB = dingbat_is_gb() != 0
        isNDS = dingbat_is_nds() != 0
        NdsState.shared.left()
        if isNDS { NdsState.shared.booted() }
        hleSessionOff = false
        applyHle()
        sessionMoved = true
        speed = .normal
        dingbat_set_fast_forward(0); dingbat_set_turbo(0); dingbat_set_slowmo(0)
        rewinding = false
        playTime = 0
        shotTime = 0
        runPlay = 0
        let idx = Checkpoints.readIndex(entry)
        playBase = max(idx.play, idx.list.map(\.play).max() ?? 0)
        lastSaveSig = RomLibrary.currentSaveSig(entry)
        lastFrameSig = nil
        RomLibrary.shared.touch(entry)
        AddPictures.clearBlank([entry.fileName])  // played: the next run may picture it
        RomLibrary.shared.noteRomSize(entry.fileName, entry.bytes)
        CheatStore.restore(for: entry)
        tiltKind = Int(dingbat_cart_has_tilt())
        hasCamera = dingbat_cart_has_camera() != 0
        var result = OpenResult.ok
        if resume {
            if let s = RomLibrary.shared.resumableSession(entry) {
                if let why = apply(state: s.bytes, keepRewind: false) {
                    result = .resumeRejected(why)
                } else {
                    result = .resumed
                    sessionMoved = false
                }
            } else if FileManager.default.fileExists(atPath: entry.sessionURL.path) {
                result = .savedSince
            }
        }
        paused = false
        systemHolds.removeAll()
        pausedBySystem = false
        if isNDS { NdsState.shared.syncPower() }
        dingbat_audio_set_target(speed == .slow ? 1800 : Self.audioTarget)
        AudioOutput.shared.start()
        Peripherals.shared.warmTap()
        // The ring's rate moves with the core (DS 32728 Hz, else 32768).
        AudioOutput.shared.syncRate()
        AudioOutput.shared.setAnalogFilter(Settings.shared.analogFilter && entry.isGBA)
        AudioOutput.shared.refreshSession()
        startLink()
        GameRenderer.shared.present()
        UIApplication.shared.isIdleTimerDisabled = true
        #if DEBUG
        // `-fault-after N`: a core fault N frames in, to see FaultView.
        let a = ProcessInfo.processInfo.arguments
        if let i = a.firstIndex(of: "-fault-after"), i + 1 < a.count, let n = Int32(a[i + 1]) {
            dingbat_debug_fault_after(n)
        }
        #endif
        return result
    }

    /// Leave the game in memory for another (web: a switch): snapshot the
    /// session, store the picture, flush the save.
    private func leaveGame() {
        CrashWatch.stopped(game?.fileName, played: runPlay)
        persistSession()
        storeLastFrame()
        flushSave()
    }

    /// Close: the session and picture are kept, the core goes (web
    /// unloadGame). The hero turns to closed.
    func close() {
        guard game != nil else { return }
        ClipExporter.shared.gameLeaving()
        NetLink.shared.shutdown()
        leaveGame()
        endTwoPlayer()
        stopLink()
        dingbat_unload(1)
        game = nil
        isNDS = false
        NdsState.shared.left()
        paused = false
        speed = .normal
        rewinding = false
        clearInputs()
        UIApplication.shared.isIdleTimerDisabled = false
        AudioOutput.shared.refreshSession()
    }

    /// Let the game in memory go with nothing of it written: no session, no
    /// picture, no battery flush (Drive hand-off: another device's newer
    /// save and session land in its place).
    func discard() {
        guard game != nil else { return }
        ClipExporter.shared.gameLeaving()
        NetLink.shared.shutdown()
        CrashWatch.stopped(game?.fileName, played: runPlay)
        twoPlayer = false
        stopLink()
        dingbat_unload(0)
        game = nil
        isNDS = false
        NdsState.shared.left()
        paused = false
        speed = .normal
        rewinding = false
        clearInputs()
        UIApplication.shared.isIdleTimerDisabled = false
        AudioOutput.shared.refreshSession()
    }

    /// A DS game is paced by a CAMetalDisplayLink on the picture's layer
    /// (iOS 17): its pictures show 33 ms after their tick, every time, where
    /// a CADisplayLink's show 37-48 ms after (a DS present waits for a
    /// drawable). GB/GBA keep the CADisplayLink: their light frames make
    /// its 20 ms handover, and its longer fast-forward budget runs ~13% more
    /// frames (docs/dev/ios-display-link.md).
    private func startLink() {
        var metal = false
        if #available(iOS 17, *) { metal = isNDS }
        #if DEBUG
        if Self.noMetalLink { metal = false }
        #endif
        if metal ? metalLinked : link != nil { return }
        stopLink()
        lastTick = 0
        fpsWindowStart = 0
        framesThisSecond = 0
        if metal, #available(iOS 17, *) {
            metalLinked = true
            GameRenderer.shared.startMetalLink { [weak self] t in self?.step(t) }
            return
        }
        let link = CADisplayLink(target: self, selector: #selector(tick))
        link.preferredFrameRateRange = CAFrameRateRange(minimum: 30, maximum: 120, preferred: 60)
        link.add(to: .main, forMode: .common)
        self.link = link
    }

    private func stopLink() {
        link?.invalidate()
        link = nil
        if metalLinked {
            metalLinked = false
            GameRenderer.shared.stopMetalLink()
        }
    }

    // MARK: lifecycle

    /// Control Center, Notification Center, the app switcher, a call or
    /// Siri: the game stops under them, not only once in the background.
    @objc private func appWillResignActive() { systemHold("inactive") }

    @objc private func appDidEnterBackground() {
        guard game != nil else { return }
        systemHold("inactive")
        persistSession()
        storeLastFrame()
        flushSave()
    }

    @objc private func appDidBecomeActive() {
        systemRelease("inactive")
        if game != nil { Peripherals.shared.warmTap() }
    }

    func systemHold(_ why: String) {
        guard game != nil else { return }
        systemHolds.insert(why)
        holdsBegun += 1
        if !paused {
            setPaused(true)
            pausedBySystem = true
        }
    }

    /// `resume: false` when iOS says not to (an interruption that ended
    /// without shouldResume): the game stays paused for the player.
    func systemRelease(_ why: String, resume: Bool = true) {
        guard systemHolds.remove(why) != nil else { return }
        if !resume { pausedBySystem = false }
        guard systemHolds.isEmpty, pausedBySystem else { return }
        pausedBySystem = false
        AppModel.shared.giveBackHold()
    }

    /// An interruption or the app's trip away is holding the game.
    var systemHeld: Bool { !systemHolds.isEmpty }
    /// Holds begun so far (ClipExporter: one during an export).
    private(set) var holdsBegun = 0

    /// Headphones unplugged or a controller gone mid-play: the game stops
    /// with the menu open, as the controller's menu shortcut leaves it, and
    /// waits for the player.
    func stopForPlayer() {
        let model = AppModel.shared
        guard game != nil, !paused, model.screen == .play, model.sheet == nil else { return }
        model.openMenu(paused: true)
    }

    @objc private func appWillTerminate() {
        guard game != nil else { return }
        persistSession()
        flushSave()
    }

    // MARK: local 2P

    /// Both players' battery saves, or the one game's.
    /// Writes the battery and, where it changed, queues it for Drive: every
    /// way out of a game comes through here (web persistSave marks on each),
    /// so a save made in its last second is never left off Drive.
    func flushSave() {
        if twoPlayer { dingbat_link_flush_saves() } else { dingbat_flush_save() }
        checkSaveChanged()
        if twoPlayer, let g = game {
            let sig = RomLibrary.saveSignature(try? Data(contentsOf: g.dir.appendingPathComponent("rom-p2.sav")))
            if sig != lastP2SaveSig {
                lastP2SaveSig = sig
                DriveSync.shared.markUpload("save:" + g.fileName + "-p2")
            }
        }
    }
    private var lastP2SaveSig: String?

    /// Two cores of this game on one screen (web launchLinkRom). Player 2
    /// starts from a copy of player 1's save the first time.
    @discardableResult
    func openTwoPlayer(_ entry: RomEntry) -> Bool {
        guard entry.isLocal else { return false }
        guard open(entry, resume: false) != .failed, let p1 = RomLibrary.shared.prepareCoreLink(entry) else { return false }
        let fm = FileManager.default
        let p2 = entry.dir.appendingPathComponent("rom-p2." + entry.ext)
        let p2Save = entry.dir.appendingPathComponent("rom-p2.sav")
        try? fm.removeItem(at: p2)
        guard (try? fm.createSymbolicLink(at: p2, withDestinationURL: entry.url)) != nil else { return false }
        if !fm.fileExists(atPath: p2Save.path), fm.fileExists(atPath: entry.saveURL.path) {
            try? fm.copyItem(at: entry.saveURL, to: p2Save)
        }
        // The solo boot set the BIOS; the pair replaces its core.
        guard dingbat_link_init(p1.path, p2.path) == 1 else {
            close()
            AppModel.shared.toast("Couldn't start 2P link mode")
            return false
        }
        twoPlayer = true
        focusPlayer = 0
        sessionMoved = false
        setSpeed(.normal)
        present()
        TwoPlayer.refresh()
        return true
    }

    /// Touch (and keys) to the other player: nothing held may stick.
    func setFocusPlayer(_ p: Int) {
        guard twoPlayer, p != focusPlayer else { return }
        for i in 0..<10 { dingbat_link_input(0, Int32(i), 0); dingbat_link_input(1, Int32(i), 0) }
        sources = [:]
        held = []
        focusPlayer = p
    }

    /// The pair ends with the game (close, another game): both saves
    /// written, and player 2's goes to Drive too.
    private func endTwoPlayer() {
        guard twoPlayer, let g = game else { return }
        dingbat_link_flush_saves()
        twoPlayer = false
        focusPlayer = 0
        DriveSync.shared.markUpload("save:" + g.fileName + "-p2")
    }

    // MARK: frame loop

    /// A clip's replay owns the core: no frames of the live game meanwhile.
    private(set) var clipHold = false
    func holdForClip(_ on: Bool) {
        clipHold = on
        if !on { lastTick = 0 }
    }

    /// A picture flying onto the screen holds the game until it lands
    /// (Flights): no frame runs underneath.
    private(set) var flightHold = false
    func holdForFlight(_ on: Bool) {
        guard flightHold != on else { return }
        flightHold = on
        if !on { lastTick = 0 }
    }

    @objc private func tick(_ link: CADisplayLink) {
        step(DisplayTick(timestamp: link.timestamp, targetTimestamp: link.targetTimestamp,
                         period: link.targetTimestamp - link.timestamp))
    }

    /// One refresh: run the frames it owes, then present.
    private func step(_ link: DisplayTick) {
        guard game != nil, !clipHold, !flightHold else { return }
        let now = link.timestamp
        let dt = lastTick == 0 ? 0 : min(now - lastTick, 0.25)
        lastTick = now
        if paused {
            fpsAccount(now, ran: 0)
            return
        }
        var ran = 0
        if rewinding {
            // ~30 snapshots a second (10 frames each, ~5x realtime backward);
            // the pop presents the frame itself and queues no audio.
            if now - lastRewindPop >= 0.033 {
                lastRewindPop = now
                if dingbat_rewind_pop() != 0 {
                    sessionMoved = true
                    present()
                }
            }
            fpsAccount(now, ran: 0)
            return
        }
        if NetLink.shared.linked {
            ran = linkedFrames(link, dt: dt)
            if dingbat_fault() != 0 {
                coreFaulted()
                fpsAccount(now, ran: 0)
                return
            }
            if ran > 0 {
                sessionMoved = true
                saveCheckTime += dt
                present()
                if saveCheckTime >= 1 {
                    saveCheckTime = 0
                    checkSaveChanged()
                }
            }
            watchLinkStall(now)
            fpsAccount(now, ran: ran)
            onTick?()
            return
        }
        // Whether any frame this tick changed the picture: the last of several
        // can be unchanged (a fade that has just settled) while the screen
        // still shows the one before them.
        var changed = false
        #if DEBUG
        let trace = FFTrace.on
        if trace { FFTrace.shared.tickBegin(link) }
        #endif
        switch speed {
        case .fastForward:
            // As many frames as fit in most of this display interval (of the
            // next one or two as well where they are dear: ffRefreshes), and
            // never fewer than 1x would run.
            #if DEBUG
            var target = link.targetTimestamp
            var reserve = 0.003
            // `-ff-grid-target`: a callback that runs after its own target
            // (the simulator's link always does) aims at the next refresh on
            // the link's grid, as a device's callback does, instead of 4 ms.
            let nowG = CACurrentMediaTime(), periodG = link.period
            if Self.ffGridTarget && periodG > 0 && target < nowG {
                target += periodG * ((nowG - target) / periodG).rounded(.up)
            }
            if let r = Self.ffReserve { reserve = r }
            #else
            let target = link.targetTimestamp, reserve = 0.003
            #endif
            let interval = max(0.004, target - CACurrentMediaTime() - reserve)
            let aim = Self.ffRefreshes(cost: ffFrameCost, budget: interval, period: link.period)
            let budget = interval + Double(aim - 1) * link.period
            let owed = framesOwed(link, dt: dt)
            #if DEBUG
            if trace { FFTrace.shared.budget(budget, target: target) }
            #endif
            let t0 = CACurrentMediaTime()
            var last = t0
            repeat {
                if isNDS { NdsState.shared.blowFrame() }
                #if DEBUG
                let pf0 = PerfStats.on ? CACurrentMediaTime() : 0
                #endif
                dingbat_run_frame()
                #if DEBUG
                if PerfStats.on { PerfStats.shared.frame(CACurrentMediaTime() - pf0) }
                #endif
                ran += 1
                if dingbat_frame_static() == 0 { changed = true }
                #if DEBUG
                if trace { FFTrace.shared.frame(changed: dingbat_frame_static() == 0) }
                #endif
                // Another frame only if one as dear as the recent ones still
                // fits: a frame that starts just inside the budget can end
                // well past it (a DS frame costs several ms), and the
                // present is then late for its refresh.
                let now = CACurrentMediaTime()
                ffFrameCost = max(now - last, ffFrameCost * 0.97)
                last = now
            } while ran < 40 && (ran < owed || ffFrameCost + (CACurrentMediaTime() - t0) < budget)
        case .normal, .double, .slow:
            // Run-ahead is the GB/GBA cores' (a DS frame is a plain one).
            let ahead = speed == .normal && !isNDS ? Settings.shared.runahead : 0
            let owed = framesOwed(link, dt: dt)
            for _ in 0..<owed {
                if isNDS { NdsState.shared.blowFrame() }
                #if DEBUG
                let pf0 = PerfStats.on ? CACurrentMediaTime() : 0
                #endif
                if twoPlayer { dingbat_link_tick() }
                else if ahead > 0 { dingbat_run_frame_ahead(Int32(ahead)) } else { dingbat_run_frame() }
                #if DEBUG
                if PerfStats.on { PerfStats.shared.frame(CACurrentMediaTime() - pf0) }
                #endif
                ran += 1
                if dingbat_frame_static() == 0 { changed = true }
                #if DEBUG
                if trace { FFTrace.shared.frame(changed: dingbat_frame_static() == 0) }
                #endif
            }
            keepAudioAlive()
        }
        if dingbat_fault() != 0 {
            coreFaulted()
            fpsAccount(now, ran: 0)
            return
        }
        if ran > 0 && isNDS && NdsState.shared.syncPower() { ndsPoweredOff() }
        if ran > 0 {
            sessionMoved = true
            playTime += dt
            shotTime += dt
            runPlay += min(dt, 0.25)
            if let g = game { CrashWatch.playing(g.fileName, played: runPlay) }
            saveCheckTime += dt
            if changed || twoPlayer { present() }
            if twoPlayer { TwoPlayer.refresh() }
            #if DEBUG
            latencyCheck()
            if Self.presentCheck { checkPresented() }
            #endif
            ClipExporter.shared.recordTick()
            pollPeripherals()
            // Checkpoint: the session again every minute of play, so an app
            // the system kills in the background (or a crash) resumes about
            // a minute back (web CHECKPOINT_PLAY_MS).
            if playTime >= Self.checkpointEvery {
                playTime = 0
                persistSession(checkpoint: true)
            }
            if shotTime >= 60 {
                shotTime = 0
                storeLastFrame(inBackground: true)
            }
            if saveCheckTime >= 1 {
                saveCheckTime = 0
                checkSaveChanged()
            }
        }
        // Only a change: assigning a @Published, even the same value, rebuilds
        // every view observing the session (milliseconds, every tick).
        let stopped = dingbat_is_stopped() != 0
        if stopped != sleeping { sleeping = stopped }
        fpsAccount(now, ran: ran)
        onTick?()
        #if DEBUG
        if trace { FFTrace.shared.tickEnd(ran: ran, speed: speed) }
        #endif
    }

    /// How many refreshes a fast-forward tick may take: the fewest in which
    /// more frames than refreshes fit, up to three (20 pictures a second),
    /// else one. After play at 1x a phone runs slow, and a DS frame costs
    /// several times what it does once busy. Held to one refresh, a tick ran
    /// a frame or two and idled, so the phone stayed slow: SoulSilver at
    /// 90-100 fps instead of 850 and up (iPhone 18 Pro).
    static func ffRefreshes(cost: Double, budget: Double, period: Double) -> Int {
        guard cost > 0 else { return 1 }
        return (1...3).first { Int((budget + Double($0 - 1) * period) / cost) > $0 } ?? 1
    }

    /// Frames this display tick owes (web: the RAF accumulator). Rounded,
    /// not floored, so a refresh that lands a hair early or late still runs
    /// its one frame; a missed refresh is made up on the next.
    private func framesOwed(_ link: DisplayTick, dt: CFTimeInterval) -> Int {
        // The console's true rate at every refresh rate, as the web runs:
        // at 60 Hz a refresh every ~3.7 s shows the frame before again
        // (a DS's 59.83 every ~6 s); at 30 Hz, mostly two frames a refresh.
        let base = isNDS ? NdsUtil.fps : 59.7275
        let mult = speed == .double ? 2.0 : speed == .slow ? 0.5 : 1.0
        let cap = speed == .double ? 8 : 4
        frameDebt += dt * base * mult
        let n = max(0, min(cap, Int(frameDebt.rounded())))
        frameDebt = min(1, max(-1, frameDebt - Double(n)))
        return n
    }

    /// No audio engine to drain the ring (stopped by an interruption that
    /// never reported its end): drop what queued so it cannot back up, and
    /// keep trying the engine.
    private func keepAudioAlive() {
        guard !AudioOutput.shared.isRunning else { return }
        dingbat_audio_clear()
        AudioOutput.shared.restartIfNeeded()
    }

    #if DEBUG
    static let ffGridTarget = ProcessInfo.processInfo.arguments.contains("-ff-grid-target")
    /// `-no-metal-link`: a DS game on the CADisplayLink too (A/B).
    static let noMetalLink = ProcessInfo.processInfo.arguments.contains("-no-metal-link")
    static let ffReserve: Double? = {
        let a = ProcessInfo.processInfo.arguments
        guard let i = a.firstIndex(of: "-ff-reserve"), i + 1 < a.count, let ms = Double(a[i + 1]) else { return nil }
        return ms / 1000
    }()
    static let audioStats = ProcessInfo.processInfo.arguments.contains("-audio-stats")

    /// `-latency-test N` (with tonc's m7_demo, where Up moves the view the
    /// next frame): N presses of Up at random moments; each is timed from the
    /// press to the present of the first changed frame. Also the audio path:
    /// the ring's depth, sampled every tick, plus iOS's IO buffer and output
    /// latency. Results in tmp/latency.txt.
    private var latPress: CFTimeInterval = 0
    private var latBase: UInt64 = 0
    private var latTimes: [Double] = []
    private var latRing: [Double] = []
    private var latLeft = 0

    func startLatencyTest(_ n: Int) {
        latLeft = n
        scheduleLatencyPress()
    }

    private func fbHash() -> UInt64 {
        guard let fb = dingbat_framebuffer() else { return 0 }
        var h: UInt64 = 1469598103934665603
        for i in 0 ..< Int(dingbat_fb_width() * dingbat_fb_height()) { h = (h ^ UInt64(fb[i])) &* 1099511628211 }
        return h
    }

    private func scheduleLatencyPress() {
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.25 + Double.random(in: 0..<0.25)) { [weak self] in
            guard let self else { return }
            self.latBase = self.fbHash()
            self.latPress = CACurrentMediaTime()
            self.setInput(0, true, source: "test")
        }
    }

    /// `-present-check`: after every display tick that ran frames, is the
    /// picture on the screen the game's current one? Ticks where it is not,
    /// and the longest run of them, into tmp/present.txt.
    static let presentCheck = ProcessInfo.processInfo.arguments.contains("-present-check")
    private var pcTicks = 0, pcStale = 0, pcRun = 0, pcLongest = 0

    static func hash16(_ p: UnsafePointer<UInt16>, _ n: Int) -> UInt64 {
        var h: UInt64 = 1469598103934665603
        for i in 0 ..< n { h = (h ^ UInt64(p[i] & 0x7FFF)) &* 1099511628211 }
        return h
    }

    private func checkPresented() {
        guard let pic = GameRenderer.picture() else { return }
        pcTicks += 1
        if Self.hash16(pic.ptr, pic.w * pic.h) != GameRenderer.shared.uploadedHash {
            pcStale += 1
            pcRun += 1
            pcLongest = max(pcLongest, pcRun)
        } else { pcRun = 0 }
        guard pcTicks % 30 == 0 else { return }
        let dir = FileManager.default.temporaryDirectory
        try? "ticks \(pcTicks) stale \(pcStale) longest \(pcLongest) now \(pcRun)\n"
            .write(to: dir.appendingPathComponent("present.txt"), atomically: true, encoding: .utf8)
    }

    private func latencyCheck() {
        latRing.append(Double(dingbat_audio_queued_frames()) / 32.768)
        guard latPress > 0, fbHash() != latBase else { return }
        latTimes.append((CACurrentMediaTime() - latPress) * 1000)
        latPress = 0
        setInput(0, false, source: "test")
        latLeft -= 1
        if latLeft > 0 { scheduleLatencyPress(); return }
        let t = latTimes.sorted(), r = latRing.sorted()
        let av = AVAudioSession.sharedInstance()
        let out = String(format: """
            presses=%d press->present ms: min %.1f p50 %.1f avg %.1f max %.1f
            ring ms: min %.1f p50 %.1f avg %.1f max %.1f
            ioBuffer ms %.1f outputLatency ms %.1f sampleRate %.0f

            """, t.count, t.first ?? 0, t[t.count / 2],
            t.reduce(0, +) / Double(t.count), t.last ?? 0,
            r.first ?? 0, r[r.count / 2], r.reduce(0, +) / Double(r.count), r.last ?? 0,
            av.ioBufferDuration * 1000, av.outputLatency * 1000, av.sampleRate)
        try? out.write(to: URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("latency.txt"),
                       atomically: true, encoding: .utf8)
    }
    #endif

    // MARK: online link

    // A link ends only by a player or the network, never by the cable
    // falling quiet (web index.js, rbStallSince).
    /// When rollback_tick began answering "stalled", or 0.
    private var linkStallSince: CFTimeInterval = 0
    /// Whole seconds of a stall nothing explains (no away message), from
    /// 2 s (web #net-stall "Waiting for your friend…"); 0 hides the badge.
    @Published private(set) var linkWaiting = 0

    /// One tick of linked play: frames while the audio wants them (or the
    /// clock, with no audio engine), each sent to the friend with this
    /// player's buttons. A stall (-1) waits for the friend's input.
    private func linkedFrames(_ link: DisplayTick, dt: CFTimeInterval) -> Int {
        var bits: UInt16 = 0
        for id in held where id >= 0 && id < 10 { bits |= UInt16(1) << UInt16(id) }
        var ran = 0
        #if DEBUG
        if let stop = Self.linkStopAt, dingbat_rollback_head() >= stop {
            linkDebugDump()
            return 0
        }
        if Self.linkPress {
            // A changing pattern, so the friend mispredicts and rolls back.
            let h = Int(dingbat_rollback_head())
            bits = (h / 23) % 2 == 0 ? 1 << 4 : (h / 37) % 2 == 0 ? 1 << 3 : 0
        }
        #endif
        func step() -> Bool {
            #if DEBUG
            if let stop = Self.linkStopAt, dingbat_rollback_head() >= stop { return false }
            if let script = Self.linkScript() { bits = script.bits(at: Int(dingbat_rollback_head())) }
            #endif
            // A re-sync's stop frame (NetLink.atBarrier): wait there, as at a stall.
            if NetLink.shared.atBarrier { return false }
            let f = dingbat_rollback_tick(Int32(bits))
            guard f >= 0 else {
                if linkStallSince == 0 { linkStallSince = CACurrentMediaTime() }
                return false
            }
            linkStallSince = 0
            NetLink.shared.sendInput(frame: f, bits: bits)
            ran += 1
            return true
        }
        // Redialing a dropped link: the game waits, as at a stall, and the
        // player's buttons go nowhere (it would stop at the window anyway).
        if NetLink.shared.reconnectingSince != nil {
            if linkStallSince == 0 { linkStallSince = CACurrentMediaTime() }
            frameDebt = 0
            keepAudioAlive()
            return 0
        }
        for _ in 0..<framesOwed(link, dt: dt) {
            // Stalled at the prediction window: wait for the friend.
            if !step() { frameDebt = 0; break }
        }
        NetLink.shared.onLinkedFrame()
        keepAudioAlive()
        return ran
    }

    #if DEBUG
    /// `-link-stop-at F`: stop ticking at frame F; once the friend's inputs
    /// have caught up, log both cores' state hashes (ios/e2e/link.mjs
    /// compares them with the browser's). `-link-press`: scripted buttons.
    static let linkStopAt: Int32? = {
        let a = ProcessInfo.processInfo.arguments
        guard let i = a.firstIndex(of: "-link-stop-at"), i + 1 < a.count else { return nil }
        return Int32(a[i + 1])
    }()
    static let linkPress = ProcessInfo.processInfo.arguments.contains("-link-press")
    /// `-link-script NAME`: this player's buttons by linked frame, from
    /// NAME.p<player>.txt in Documents: "<frame> <mask>" lines, each held
    /// until the next (the cores' bit order: Up Down Left Right A B Select
    /// Start L R). ios/e2e/trade.mjs.
    struct LinkScript {
        let at: [(frame: Int, bits: UInt16)]
        func bits(at f: Int) -> UInt16 {
            var b: UInt16 = 0
            for e in at { if e.frame <= f { b = e.bits } else { break } }
            return b
        }
    }
    private static var linkScripts: [Int: LinkScript] = [:]
    static func linkScript() -> LinkScript? {
        guard let p = NetLink.shared.localPlayer else { return nil }
        if let s = linkScripts[p] { return s }
        let a = ProcessInfo.processInfo.arguments
        guard let i = a.firstIndex(of: "-link-script"), i + 1 < a.count else { return nil }
        let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
        guard let text = try? String(contentsOf: docs.appendingPathComponent(a[i + 1] + ".p\(p).txt"),
                                     encoding: .utf8) else { return nil }
        let rows = text.split(separator: "\n").compactMap { line -> (frame: Int, bits: UInt16)? in
            let p = line.split(separator: " ")
            guard p.count == 2, let f = Int(p[0]), let b = UInt16(p[1]) else { return nil }
            return (f, b)
        }
        let s = LinkScript(at: rows.sorted { $0.frame < $1.frame })
        linkScripts[p] = s
        return s
    }
    /// `-link-cmd`: the player's own presses, from ios/e2e/link-resume.mjs,
    /// through tmp/linkcmd.txt (polled; a command a line): "pause" and
    /// "double" go through togglePause / toggleDouble as the bar's buttons
    /// do; every command logs the state after it ("state" only that).
    private var linkCmdTimer: Timer?
    func startLinkCommands() {
        let url = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("linkcmd.txt")
        linkCmdTimer = Timer.scheduledTimer(withTimeInterval: 0.05, repeats: true) { [weak self] _ in
            guard let self, let text = try? String(contentsOf: url, encoding: .utf8) else { return }
            try? FileManager.default.removeItem(at: url)
            for cmd in text.split(separator: "\n") {
                if cmd == "pause" { self.togglePause() } else if cmd == "double" { self.toggleDouble() }
                NSLog("linkcmd: %@ paused=%d double=%d head=%d", String(cmd), self.paused ? 1 : 0,
                      self.speed == .double ? 1 : 0, Int(dingbat_rollback_head()))
            }
        }
    }

    private var linkDumped = false
    private func linkDebugDump() {
        guard !linkDumped else { return }
        let head = dingbat_rollback_head(), conf = dingbat_rollback_confirmed()
        let file = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("linkdump.txt")
        guard conf == head - 1 else {
            try? "waiting head=\(head) confirmed=\(conf)\n".write(to: file, atomically: true, encoding: .utf8)
            return
        }
        linkDumped = true
        var out = "LINKDUMP head=\(head) confirmed=\(conf)"
        for p in Int32(0)...1 {
            let n = Int(dingbat_rollback_dump_size(p))
            var h: UInt32 = 0x811c9dc5
            if n > 0, let d = dingbat_rollback_dump_data() {
                let b = d.assumingMemoryBound(to: UInt8.self)
                for i in 0 ..< n { h = (h ^ UInt32(b[i])) &* 0x01000193 }
            }
            out += " p\(p)=\(n):\(String(h, radix: 16))"
        }
        try? (out + "\n").write(to: file, atomically: true, encoding: .utf8)
    }
    #endif

    /// The "Waiting for your friend" badge: a stall nothing explains.
    private func watchLinkStall(_ now: CFTimeInterval) {
        let explained = NetLink.shared.peerIsAway || NetLink.shared.reconnectingSince != nil
        let waited = linkStallSince > 0 && !explained ? Int(now - linkStallSince) : 0
        let shown = waited >= 2 ? waited : 0
        if shown != linkWaiting { linkWaiting = shown }
    }

    /// The session is about to take the core: nothing of the solo game's
    /// extras may run on into it.
    func linkWillStart() {
        ClipExporter.shared.gameLeaving()
        rewinding = false
        setSpeed(.normal)
    }

    /// Linked: the session's core is the game now (web enterRollbackMode).
    func enterLinked() {
        linkStallSince = 0
        linkWaiting = 0
        lastTick = 0
        frameDebt = 0
        // Not relayed: the friend unfreezes on its own start.
        if paused {
            paused = false
            pausedBySystem = false // the session started it: a hold's end is not to give it back
            UIApplication.shared.isIdleTimerDisabled = true
            AudioOutput.shared.refreshSession()
        }
        present()
    }

    /// The session handed this player's core back as the solo game.
    func leaveLinked() {
        linkWaiting = 0
        if speed != .normal { setSpeed(.normal) }
        // A save made in the session (a trade's) goes to Drive.
        checkSaveChanged()
        sessionMoved = true
        guard let g = game, dingbat_loaded() != 0 else { return }
        // The kept core is the session's own: what the solo core carried
        // goes back on, as after a reset.
        CheatStore.restore(for: g)
        if hasCamera { _ = dingbat_camera_attach() }
        applyHle()
        present()
    }

    /// A session that took the core and could not run gives the game back
    /// as it was, still frozen under the link sheet.
    func restoreAfterFailedLink(_ state: Data) {
        guard let g = game, dingbat_loaded() == 0 else { return }
        open(g, resume: false)
        apply(state: state, keepRewind: false)
        setPaused(true, relay: false)
    }

    /// The friend paused or resumed: match without sending it back. A sheet
    /// holding the game keeps it, and closing the sheet gives the friend's
    /// choice back (web applyRemotePause).
    func remotePause(_ on: Bool) {
        let model = AppModel.shared
        if model.sheet != nil {
            model.sheetPausedGame = !on
            if on && !paused { setPaused(true, relay: false) }
            return
        }
        guard model.screen == .play else { return }
        setPaused(on, relay: false)
    }

    func remoteSpeed(_ on: Bool) {
        setSpeed(on ? .double : .normal, relay: false)
    }

    private func present() {
        #if DEBUG
        if FFTrace.on { FFTrace.shared.beforePresent() }
        let pp0 = PerfStats.on ? CACurrentMediaTime() : 0
        defer { if PerfStats.on { PerfStats.shared.present(CACurrentMediaTime() - pp0) } }
        #endif
        GameRenderer.shared.present()
        let size = CGSize(width: Int(dingbat_out_width()), height: Int(dingbat_out_height()))
        if size != outSize { outSize = size }
    }

    private func fpsAccount(_ now: CFTimeInterval, ran: Int) {
        framesThisSecond += ran
        if fpsWindowStart == 0 { fpsWindowStart = now }
        guard now - fpsWindowStart >= 1.0 else { return }
        let f = Double(framesThisSecond) / (now - fpsWindowStart)
        framesThisSecond = 0
        fpsWindowStart = now
        let expected: Double
        switch (paused || rewinding, speed) {
        case (true, _): expected = 0
        case (_, .double): expected = 119.5
        case (_, .slow): expected = 29.9
        case (_, .fastForward): expected = -1
        default: expected = 59.7
        }
        let rounded = Int(f + 0.5)
        if fps != rounded { fps = rounded }
        #if DEBUG
        // `-audio-stats`: a line a second (fps, ring depth, reader underruns)
        // into Documents/audiostats.txt, for checking pacing in the simulator.
        if Self.audioStats {
            let line = String(format: "fps=%.1f speed=%@ depth=%d underruns=%d\n", f, "\(speed)",
                              dingbat_audio_queued_frames(), dingbat_audio_underruns())
            let url = RomLibrary.docs.appendingPathComponent("audiostats.txt")
            if let h = try? FileHandle(forWritingTo: url) {
                h.seekToEndOfFile(); h.write(line.data(using: .utf8)!); try? h.close()
            } else {
                try? line.write(to: url, atomically: true, encoding: .utf8)
            }
        }
        #endif
        let unusual = expected < 0 || abs(f - expected) > max(3, expected * 0.05)
        if fpsUnusual != unusual { fpsUnusual = unusual }
        let hle = dingbat_hle_audio_active() != 0
        if hleActive != hle { hleActive = hle }
        let avail = dingbat_mp2k_available() != 0
        if mp2kAvailable != avail { mp2kAvailable = avail }
    }

    /// The core stopped on a bug of its own (dingbat_fault): it runs no more
    /// frames until something replaces it, so pause, stop the motor, and ask
    /// the player what to do (FaultView). The core flushed the battery save
    /// itself; checkpoints skip it (it gives no state), so the last one from
    /// before the fault stands.
    private func coreFaulted() {
        if !paused { setPaused(true, relay: false) }
        if rumbleWasOn {
            rumbleWasOn = false
            rumbling = false
            onRumble?(false)
        }
        let model = AppModel.shared
        guard model.sheet != .fault else { return }
        model.openSheet(.fault)
        UIAccessibility.post(notification: .announcement,
                             argument: "\(game?.name ?? "The game") stopped because of an internal error")
    }

    /// FaultView put a sound core back (going back, a reset): play on.
    func faultRecovered() {
        sessionMoved = true
        present()
        setPaused(false, relay: false)
    }

    private func pollPeripherals() {
        let on = Settings.shared.rumble && dingbat_rumble() != 0
        if on != rumbleWasOn {
            rumbleWasOn = on
            rumbling = on
            onRumble?(on)
        }
        while dingbat_printer_poll() > 0 {
            let h = Int(dingbat_printer_take())
            guard h > 0, let ptr = dingbat_printer_take_ptr() else { break }
            if let img = Self.grayImage(ptr, width: 160, height: h) { onPrint?(img) }
        }
    }

    /// An in-game save written since the last check (the core writes the
    /// .sav itself): the session that carried the old save is retired by
    /// its signature, and the save webhook hears about it.
    private func checkSaveChanged() {
        guard let g = game else { return }
        let sig = RomLibrary.currentSaveSig(g)
        guard sig != lastSaveSig else { return }
        lastSaveSig = sig
        DriveSync.shared.markUpload("save:" + g.fileName)
        SaveWebhook.post(game: g)
    }

    // MARK: input

    /// source: "touch", "pad", "key" — each source's held set is tracked so
    /// a release on one never lifts a press held on another.
    func setInput(_ id: Int, _ down: Bool, source: String = "touch") {
        if twoPlayer {
            // A controller is always player 2; touch and keys the focused one.
            dingbat_link_input(source == "pad" ? 1 : Int32(focusPlayer), Int32(id), down ? 1 : 0)
            return
        }
        var set = sources[source] ?? []
        if down { set.insert(id) } else { set.remove(id) }
        sources[source] = set
        let wasHeld = held.contains(id)
        let nowHeld = sources.values.contains { $0.contains(id) }
        if wasHeld != nowHeld {
            #if DEBUG
            if FFTrace.on { FFTrace.shared.input(id, nowHeld, source) }
            #endif
            dingbat_set_input(Int32(id), nowHeld ? 1 : 0)
            if nowHeld { held.insert(id) } else { held.remove(id) }
        }
    }

    func clearInputs() {
        for id in held { dingbat_set_input(Int32(id), 0) }
        held = []
        sources = [:]
    }

    // MARK: pause / speed / rewind

    func setPaused(_ p: Bool, relay: Bool = true) {
        guard game != nil, paused != p else { return }
        paused = p
        if stepping { stepping = false }
        if relay && NetLink.shared.linked { NetLink.shared.sendPause(p) }
        // A CAMetalDisplayLink presents every refresh: it stops while paused.
        if p && metalLinked {
            stopLink()
            // No paused ticks to settle the readout (expected 0, ran 0).
            if fpsUnusual { fpsUnusual = false }
        } else if !p {
            startLink()
        }
        pausedBySystem = false
        if !p { systemHolds.removeAll() }  // a hold whose end never came
        // The screen stays awake while a game runs (web: Screen Wake Lock).
        UIApplication.shared.isIdleTimerDisabled = !p
        if p {
            CrashWatch.stopped(game?.fileName, played: runPlay)
            rewinding = false
            if rumbleWasOn {
                rumbleWasOn = false
                rumbling = false
                onRumble?(false)
            }
            flushSave()
            storeLastFrame()
        }
        AudioOutput.shared.refreshSession()
    }

    /// The player's Pause (the bar, Space). Not while a dropped link
    /// redials: the game waits on it, and the reconnect decides pause for
    /// both (tools/formal/WebState/LinkResume.lean regress_no_press_in_drop).
    func togglePause() {
        guard NetLink.shared.reconnectingSince == nil else { return }
        setPaused(!paused)
    }

    func setSpeed(_ s: Speed, relay: Bool = true) {
        // 2P: lockstep at 1x.
        if twoPlayer && s != .normal { return }
        // Linked, only 2x: both sides run it together.
        if NetLink.shared.linked {
            guard s == .normal || s == .double else { return }
            if relay && s != speed { NetLink.shared.sendSpeed(s == .double) }
        }
        speed = s
        dingbat_set_fast_forward(s == .fastForward ? 1 : 0)
        dingbat_set_turbo(s == .double ? 1 : 0)
        dingbat_set_slowmo(s == .slow ? 1 : 0)
        dingbat_audio_set_free(s == .fastForward ? 1 : 0)
        // Slow motion's frames each bring 33 ms of sound at once: a deeper
        // ring (~55 ms) so it never runs dry between them.
        dingbat_audio_set_target(s == .slow ? 1800 : Self.audioTarget)
    }

    func toggleFastForward() { setSpeed(speed == .fastForward ? .normal : .fastForward) }
    /// The player's 2x; as Pause, not while a dropped link redials.
    func toggleDouble() {
        guard NetLink.shared.reconnectingSince == nil else { return }
        setSpeed(speed == .double ? .normal : .double)
    }

    func toggleSlowMotion() {
        setSpeed(speed == .slow ? .normal : .slow)
        AppModel.shared.toast(speed == .slow ? "Slow motion on (0.5x)" : "Slow motion off")
    }

    /// Hold-to-fast-forward (controller RT): restores the speed before it.
    private var speedBeforeHold: Speed = .normal
    func holdFastForward(_ down: Bool) {
        if down {
            speedBeforeHold = speed == .fastForward ? .normal : speed
            setSpeed(.fastForward)
        } else if speed == .fastForward {
            setSpeed(speedBeforeHold)
        }
    }

    func setRewinding(_ r: Bool) {
        guard game != nil, Settings.shared.rewind, !NetLink.shared.linked, !twoPlayer else {
            rewinding = false
            return
        }
        if r && paused { setPaused(false) }
        rewinding = r
        if r { dingbat_audio_clear() }
    }

    /// One frame while paused; its audio is dropped.
    func stepFrame() {
        guard game != nil, !NetLink.shared.linked, !twoPlayer else { return }
        if !paused { setPaused(true) }
        if !stepping { stepping = true }
        dingbat_run_frame()
        dingbat_audio_clear()
        sessionMoved = true
        if isNDS && NdsState.shared.syncPower() { ndsPoweredOff() }
        present()
    }

    func applyHle() {
        dingbat_set_mp2k_hle(Settings.shared.mp2kHle && !hleSessionOff ? 1 : 0)
    }

    // MARK: states

    /// The full state image (same bytes as desktop .state files).
    func captureState() -> Data? {
        guard game != nil else { return nil }
        // (a DS state carries its screens and a thumbnail: the GPU's, with
        // the 3D the core's lack under the skip)
        if isNDS { GameRenderer.shared.syncNdsScreens() }
        let size = dingbat_state_size()
        guard size > 0, let ptr = dingbat_state_data() else { return nil }
        return Data(bytes: ptr, count: Int(size))
    }

    /// captureState in two halves: copied out here, then hashed and deflated
    /// by `sealState` on any thread (a DS's took tens of ms of the tick). nil
    /// when the core gives none.
    private func openState() -> Data? {
        guard game != nil else { return nil }
        if isNDS { GameRenderer.shared.syncNdsScreens() }
        let size = dingbat_state_open()
        guard size > 0, let ptr = dingbat_state_data() else { return nil }
        return Data(bytes: ptr, count: Int(size))
    }

    private static func sealState(_ open: Data) -> Data? {
        var cap = dingbat_state_seal_bound(open.count)
        while cap > 0 {
            var out = Data(count: cap)
            let n = out.withUnsafeMutableBytes { o in
                open.withUnsafeBytes { i in dingbat_state_seal(i.baseAddress, open.count, o.baseAddress, cap) }
            }
            guard n > 0 else { return nil }
            if n <= cap {
                out.count = n
                return out
            }
            cap = n
        }
        return nil
    }

    /// Apply a state; nil on success, else the sentence saying why not (web
    /// STATE_REJECT_COPY).
    @discardableResult
    func apply(state data: Data, keepRewind: Bool) -> String? {
        guard game != nil else { return "Load a game first" }
        let ok = data.withUnsafeBytes { buf -> Int32 in
            dingbat_load_state(buf.baseAddress, Int32(buf.count), keepRewind ? 1 : 0)
        }
        if ok == 1 {
            sessionMoved = true
            // A state taken switched off loads off, and one taken running
            // switches an off console on (the lid stays the app's).
            if isNDS {
                if NdsState.shared.syncPower() { ndsPoweredOff() }
            }
            present()
            return nil
        }
        return Self.rejectCopy(data)
    }

    static func rejectCopy(_ data: Data) -> String {
        if data.count < 8 || String(decoding: data.prefix(8), as: UTF8.self) != "DGBSTATE" {
            return "That file isn't a dingbat save state."
        }
        switch dingbat_state_error_kind() {
        case 1: return "That file isn't a dingbat save state."
        case 2: return "That save state is for the other system — a Game Boy state can't load into a GBA game, or the reverse."
        case 3: return "That save state belongs to a different game. Load the game it was made in, then try again."
        case 4: return "That save state was made by a newer version of dingbat than this one. Update dingbat, then try again."
        case 5: return "That save state file is incomplete — the download or copy was cut short. Try getting the file again."
        case 6: return "That save state is damaged and can't be loaded. The game is still running and nothing was changed."
        case 7: return "There's no save state in that slot yet."
        case 8: return "That save state was made by another version of dingbat's DS core, or with a different BIOS or GBA-slot cart, and can't be loaded here. The game is still running and nothing was changed."
        default:
            let why = String(cString: dingbat_state_error())
            return why.isEmpty ? "That save state couldn't be loaded." : why.prefix(1).uppercased() + why.dropFirst()
        }
    }

    struct SlotInfo {
        var date: Date
        var thumb: UIImage?
    }

    /// A slot's time and thumbnail, from its meta record (web
    /// statemeta:<name>[:slotN] = { thumb: data URL, ts }); a slot with no
    /// meta (another build's) dates from its file.
    func slotInfo(_ slot: Int) -> SlotInfo? {
        guard let g = game else { return nil }
        let url = g.stateURL(slot: slot)
        guard let attrs = try? FileManager.default.attributesOfItem(atPath: url.path),
              let date = attrs[.modificationDate] as? Date else { return nil }
        guard let meta = try? Data(contentsOf: g.stateMetaURL(slot: slot)),
              let o = (try? JSONSerialization.jsonObject(with: meta)) as? [String: Any] else {
            return SlotInfo(date: date, thumb: nil)
        }
        var thumb: UIImage?
        if let s = o["thumb"] as? String, let comma = s.firstIndex(of: ","),
           let d = Data(base64Encoded: String(s[s.index(after: comma)...])) {
            thumb = UIImage(data: d)
        }
        let ts = (o["ts"] as? NSNumber).map { Date(timeIntervalSince1970: $0.doubleValue / 1000) } ?? date
        return SlotInfo(date: ts, thumb: thumb)
    }

    /// Save to a slot (0 = Quick). Returns false when nothing was written.
    @discardableResult
    func saveState(slot: Int) -> Bool {
        if isNDS && NdsState.shared.poweredOff {
            AppModel.shared.toast("The DS is switched off - restart it first")
            return false
        }
        guard let g = game, let data = captureState() else {
            AppModel.shared.toast("Couldn't capture the emulator state")
            return false
        }
        storeLastFrame()  // a save is a moment worth a picture (web storeLastFrame force)
        do {
            try RomLibrary.ensureDir(g.dir)
            try data.write(to: g.stateURL(slot: slot), options: .atomic)
            // 160 px wide, as the web's (which writes WebP; a JPEG data URL
            // reads the same everywhere).
            var meta = JSObject()
            if let jpg = currentImage(maxWidth: 160)?.jpegData(compressionQuality: 0.7) {
                meta["thumb"] = .string("data:image/jpeg;base64," + jpg.base64EncodedString())
            } else {
                meta["thumb"] = .null
            }
            meta["ts"] = .number(DriveSync.now())
            try? JSValue.object(meta).data().write(to: g.stateMetaURL(slot: slot), options: .atomic)
            DriveSync.shared.markUpload(RomLibrary.slotStateKey(g.fileName, slot))
            DriveSync.shared.markUpload(RomLibrary.slotMetaKey(g.fileName, slot))
            return true
        } catch {
            AppModel.shared.toast("Save state failed: \(error.localizedDescription)")
            return false
        }
    }

    /// Load a slot with an Undo toast; false if empty or refused.
    @discardableResult
    func loadState(slot: Int) -> Bool {
        guard let g = game else { return false }
        guard let data = try? Data(contentsOf: g.stateURL(slot: slot)) else {
            AppModel.shared.toast(slot == 0 ? "No saved state for this game" : "Slot \(slot + 1) is empty")
            return false
        }
        let undo = captureState()
        if let why = apply(state: data, keepRewind: false) {
            AppModel.shared.toast(why, duration: 6)
            return false
        }
        AppModel.shared.toast("State loaded", action: undo.map { u in
            ("Undo", { [weak self] in
                self?.apply(state: u, keepRewind: false)
                AppModel.shared.toast("Back to before the load")
            })
        }, duration: 6, game: true)
        return true
    }

    func deleteState(slot: Int) {
        guard let g = game else { return }
        try? FileManager.default.removeItem(at: g.stateURL(slot: slot))
        try? FileManager.default.removeItem(at: g.stateMetaURL(slot: slot))
        DriveSync.shared.markDelete(RomLibrary.slotStateKey(g.fileName, slot))
        DriveSync.shared.markDelete(RomLibrary.slotMetaKey(g.fileName, slot))
    }

    /// Hard reset from the save, with Undo (web #reset).
    func reset() {
        guard game != nil, !NetLink.shared.holdsCore, !twoPlayer else { return }
        let undo = captureState()
        _ = dingbat_reset()
        if isNDS { ndsBooted() }
        // A reset builds a fresh core: cheats and the camera's feed go with
        // the old one (the web's reset is a whole loadRom, which restores both).
        if let g = game { CheatStore.restore(for: g) }
        if hasCamera { _ = dingbat_camera_attach() }
        applyHle()
        sessionMoved = true
        present()
        AppModel.shared.toast("Game reset", action: undo.map { u in
            ("Undo", { [weak self] in
                self?.apply(state: u, keepRewind: false)
                AppModel.shared.toast("Back to before the reset")
            })
        }, duration: 8, game: true)
    }

    // MARK: sessions and pictures

    /// Snapshot the session (web persistAutoState) when the game moved since
    /// the last one: the state, what save it carries, and its picture.
    /// `checkpoint`: the minute's snapshot, kept among the earlier moments
    /// too.
    func persistSession(checkpoint: Bool = false) {
        // Earlier background writes land first: a caller may go on to read,
        // replace or delete these files.
        if !checkpoint { waitForSessionWrites() }
        guard let g = game, sessionMoved else { return }
        // A linked core's state is not the game's session (its clock, its
        // partner): the battery only.
        guard !NetLink.shared.holdsCore, !twoPlayer else { flushSave(); return }
        // During play nothing slow runs here: the battery write is queued
        // (its fsync and rename land on the core's writer thread) and the
        // state copied out; the I/O queue hashes and deflates it and reads
        // the save's signature once the file has landed. Every other caller
        // waits for the file (flushSave) and takes the state whole.
        let open: Data?
        if checkpoint {
            dingbat_flush_save_queued()
            open = openState()
        } else {
            open = nil
        }
        let whole: (bytes: Data, saveSig: String?)?
        if open == nil {
            flushSave()
            guard let b = captureState() else { return }
            whole = (b, RomLibrary.currentSaveSig(g))
        } else {
            whole = nil
        }
        let ts = DriveSync.now(), by = DriveSync.deviceID, dev = DriveSync.deviceLabel
        let picture = picturePixels()
        let play = playClock
        let crashSince = CrashWatch.info(g.fileName)?.since ?? 0
        let write: () -> Bool = {
            let bytes: Data
            let saveSig: String?
            if let whole {
                (bytes, saveSig) = whole
            } else if let open {
                // The signature first: a save the game makes after the tick
                // must not be taken for this state's.
                dingbat_writer_drain()
                saveSig = RomLibrary.currentSaveSig(g)
                guard let sealed = Self.sealState(open) else { return false }
                bytes = sealed
            } else {
                return false
            }
            let meta = SessionMeta(ts: ts, saveSig: saveSig, by: by, dev: dev)
            do {
                try RomLibrary.ensureDir(g.dir)
                // The old picture goes first: one left beside a newer snapshot
                // would be taken for its own (web sessionpic's ts check).
                try? FileManager.default.removeItem(at: g.sessionPicURL)
                try bytes.write(to: g.sessionURL, options: .atomic)
                try meta.header(state: bytes.count, pic: 0).write(to: g.sessionMetaURL, options: .atomic)
                let jpg = picture.flatMap(Self.pictureJPEG)
                if let jpg { try? jpg.write(to: g.sessionPicURL, options: .atomic) }
                Checkpoints.notePlay(g, play)
                if checkpoint {
                    Checkpoints.add(g, bytes: bytes, pic: jpg, ts: meta.ts, play: play,
                                    crashSince: crashSince, saveSig: meta.saveSig)
                }
                return true
            } catch { return false }
        }
        let stored = {
            RomLibrary.shared.pictureGen += 1
            DriveSync.shared.markUpload("stateauto:" + g.fileName)
        }
        if checkpoint {
            // During play: encoding and writing here would hold up the display
            // tick for tens of ms, enough to run the audio dry.
            sessionMoved = false
            sessionIO.async {
                let ok = write()
                DispatchQueue.main.async {
                    if ok { stored() } else { self.sessionMoved = true }
                }
            }
        } else {
            var ok = false
            sessionIO.sync { ok = write() }
            if ok {
                sessionMoved = false
                stored()
            }
        }
    }

    /// Background session and picture writes, in order.
    private let sessionIO = DispatchQueue(label: "dingbat.session-io", qos: .utility)
    /// Returns once every write already started has landed.
    func waitForSessionWrites() { sessionIO.sync {} }

    /// Signature of the last picture stored, so an unchanged screen (a title
    /// screen left running) is neither rewritten nor sent again.
    private var lastFrameSig: String?
    /// Whether this game has stored a picture of its own since it loaded:
    /// until then a queued picture of it may be an older one (DriveSync's pull).
    var pictureTaken: Bool { lastFrameSig != nil }

    /// The library picture: the last screen, a JPEG at 2x native as the
    /// web's (frame:<name>), mirrored on Drive.
    func storeLastFrame(inBackground: Bool = false) {
        // A switched-off DS keeps the last picture played (web storeLastFrame).
        if isNDS && NdsState.shared.poweredOff { return }
        // Not even on a pause: the picture already stored (or the cartridge)
        // is a better face than a blank screen.
        if screenBlank() { return }
        guard let g = game, let picture = picturePixels() else { return }
        let write: (Data) -> Void = { jpg in
            try? RomLibrary.ensureDir(g.dir)
            try? jpg.write(to: g.shotURL, options: .atomic)
        }
        let stored = {
            AddPictures.clearBlank([g.fileName])
            RomLibrary.shared.pictureGen += 1
            DriveSync.shared.markUpload("frame:" + g.fileName)
        }
        guard inBackground else {
            guard let jpg = Self.pictureJPEG(picture) else { return }
            let sig = DriveSync.sig(jpg)
            guard sig != lastFrameSig else { return }
            lastFrameSig = sig
            write(jpg)
            stored()
            return
        }
        sessionIO.async {
            guard let jpg = Self.pictureJPEG(picture) else { return }
            let sig = DriveSync.sig(jpg)
            DispatchQueue.main.async {
                guard self.game?.fileName == g.fileName, sig != self.lastFrameSig else { return }
                self.lastFrameSig = sig
                self.sessionIO.async {
                    write(jpg)
                    DispatchQueue.main.async(execute: stored)
                }
            }
        }
    }

    /// The picture's pixels now (RGBA): a copy, quick enough for the display
    /// tick, that any thread can turn into the stored JPEG.
    private func picturePixels() -> (px: [UInt32], width: Int, height: Int)? {
        guard game != nil else { return nil }
        if isNDS {
            GameRenderer.shared.syncNdsScreens()
            guard let top = dingbat_nds_top_rgba() else { return nil }
            return (Array(UnsafeBufferPointer(start: top, count: 256 * 192)), 256, 192)
        }
        guard let ptr = dingbat_framebuffer_rgba() else { return nil }
        let w = Int(dingbat_fb_width()), h = Int(dingbat_fb_height())
        var px = Array(UnsafeBufferPointer(start: ptr, count: w * h))
        if let shades = Self.pictureShades(), let raw = dingbat_framebuffer() {
            for i in 0..<(w * h) { if let c = Self.shadeRGBA(raw[i], shades) { px[i] = c } }
        }
        return (px, w, h)
    }

    private static func pictureJPEG(_ p: (px: [UInt32], width: Int, height: Int)) -> Data? {
        p.px.withUnsafeBufferPointer { rgbaImage($0.baseAddress!, width: p.width, height: p.height) }?
            .jpegData(compressionQuality: 0.75)
    }

    /// The screen a picture is taken of (a DS game's top one) is one colour:
    /// a boot's white, a fade's black (framebufferBlank).
    func screenBlank() -> Bool {
        guard game != nil else { return false }
        if isNDS {
            GameRenderer.shared.syncNdsScreens()
            guard let top = dingbat_nds_top_rgba() else { return false }
            return Self.framebufferBlank(top, width: 256, height: 192)
        }
        guard let p = dingbat_framebuffer_rgba() else { return false }
        return Self.framebufferBlank(p, width: Int(dingbat_fb_width()), height: Int(dingbat_fb_height()))
    }

    /// A screen of one colour - a boot's white, a fade's black - is not a
    /// picture of the game, and stored it shows as a slab (web
    /// framebufferBlank). A 32x32 grid of samples: blank when all but two
    /// match the first (within 24, the three channels summed). Fine enough
    /// that a small logo or a thin line of text on black still counts as a
    /// picture (a title screen often is just that).
    static func framebufferBlank(_ px: UnsafePointer<UInt32>, width w: Int, height h: Int) -> Bool {
        let grid = 32
        var first: (Int, Int, Int)?
        var off = 0
        for y in 0..<grid {
            let row = (2 * y + 1) * h / (2 * grid) * w
            for x in 0..<grid {
                let v = px[row + (2 * x + 1) * w / (2 * grid)]
                let r = Int(v & 0xFF), g = Int((v >> 8) & 0xFF), b = Int((v >> 16) & 0xFF)
                guard let f = first else { first = (r, g, b); continue }
                if abs(r - f.0) + abs(g - f.1) + abs(b - f.2) > 24 {
                    off += 1
                    if off > 2 { return false }
                }
            }
        }
        return true
    }

    /// The picture now, colour corrected and in the shade palette (no
    /// filters), optionally scaled down.
    func currentImage(maxWidth: Int? = nil) -> UIImage? {
        guard game != nil else { return nil }
        // A DS game's picture is its top screen (web ndsTopRgba: the
        // library, the paused hero, the slot thumbnail).
        if isNDS { GameRenderer.shared.syncNdsScreens() }
        if isNDS, let top = dingbat_nds_top_rgba() {
            return Self.rgbaImage(top, width: 256, height: 192, maxWidth: maxWidth)
        }
        return Self.coreImage(maxWidth: maxWidth)
    }

    // MARK: Nintendo DS

    /// A DS boot in place (Reset, Restart): the lid open, nothing held, the
    /// power read again.
    private func ndsBooted() {
        NdsState.shared.booted()
        NdsState.shared.syncPower()
    }

    /// The game switched the DS off (web ndsSyncPower): no sound, the
    /// battery and flash stored at once, and the session over: its resume
    /// snapshot goes (a tile starts the game afresh, which is what
    /// switching on again is), and no picture of the black screens is kept.
    private func ndsPoweredOff() {
        dingbat_audio_clear()
        flushSave()
        sessionMoved = false
        waitForSessionWrites()
        if let g = game {
            for u in [g.sessionURL, g.sessionMetaURL, g.sessionPicURL] { try? FileManager.default.removeItem(at: u) }
            RomLibrary.shared.pictureGen += 1
        }
    }

    /// The power-off layer's Restart: the DS reboots in place on the save
    /// just stored (web: loadRom in place, no Undo).
    func ndsRestart() {
        guard isNDS else { return }
        _ = dingbat_reset()
        ndsBooted()
        sessionMoved = true
        if paused { setPaused(false) }
        present()
    }

    /// Whatever the core holds (Add pictures boots games it never loads).
    static func coreImage(maxWidth: Int? = nil) -> UIImage? {
        guard let ptr = dingbat_framebuffer_rgba() else { return nil }
        let w = Int(dingbat_fb_width()), h = Int(dingbat_fb_height())
        guard let shades = pictureShades(), let raw = dingbat_framebuffer() else {
            return rgbaImage(ptr, width: w, height: h, maxWidth: maxWidth)
        }
        var px = Array(UnsafeBufferPointer(start: ptr, count: w * h))
        for i in 0..<(w * h) { if let s = shadeRGBA(raw[i], shades) { px[i] = s } }
        return px.withUnsafeBufferPointer { rgbaImage($0.baseAddress!, width: w, height: h, maxWidth: maxWidth) }
    }

    /// The shade palette the app's pictures of the core's game wear, as the
    /// presenter's (web pictureShades): the four 0xRRGGBB shades for a
    /// monochrome game, nil where the screen shows the core's own colours.
    /// Exports (clips, Record, screenshots) keep the console's own picture.
    static func pictureShades() -> [UInt32]? {
        guard dingbat_is_gb() != 0, dingbat_is_cgb() == 0, dingbat_sgb_active() == 0 else { return nil }
        return Settings.shared.dmgPalette
    }

    /// A raw BGR555 pixel under the shades: the core's four greys (gb.rs
    /// DMG_COLORS) become their palette entries as RGBA (R first); nil for
    /// anything else, which keeps its own colour.
    static func shadeRGBA(_ v: UInt16, _ shades: [UInt32]) -> UInt32? {
        let i: Int
        switch v & 0x7FFF {
        case 0x7FFF: i = 0
        case 0x56B5: i = 1
        case 0x294A: i = 2
        case 0x0000: i = 3
        default: return nil
        }
        guard shades.count == 4 else { return nil }
        let c = shades[i]
        return 0xFF00_0000 | ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
    }

    /// RGBA8888 (R first) to an image, 2x native (or `maxWidth` wide),
    /// nearest neighbour.
    static func rgbaImage(_ ptr: UnsafePointer<UInt32>, width w: Int, height h: Int, maxWidth: Int? = nil) -> UIImage? {
        let data = Data(bytes: UnsafeRawPointer(ptr), count: w * h * 4)
        guard let provider = CGDataProvider(data: data as CFData),
              let cg = CGImage(width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 32,
                               bytesPerRow: w * 4, space: CGColorSpaceCreateDeviceRGB(),
                               bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
                               provider: provider, decode: nil, shouldInterpolate: false,
                               intent: .defaultIntent) else { return nil }
        // 2x native, nearest neighbour, so the picture stays crisp when shown.
        let scale = maxWidth.map { CGFloat($0) / CGFloat(w) } ?? 2
        let size = CGSize(width: CGFloat(w) * scale, height: CGFloat(h) * scale)
        let fmt = UIGraphicsImageRendererFormat()
        fmt.scale = 1
        return UIGraphicsImageRenderer(size: size, format: fmt).image { ctx in
            ctx.cgContext.interpolationQuality = .none
            ctx.cgContext.translateBy(x: 0, y: size.height)
            ctx.cgContext.scaleBy(x: 1, y: -1)
            ctx.cgContext.draw(cg, in: CGRect(origin: .zero, size: size))
        }
    }

    static func grayImage(_ ptr: UnsafePointer<UInt8>, width: Int, height: Int) -> UIImage? {
        let data = Data(bytes: ptr, count: width * height)
        guard let provider = CGDataProvider(data: data as CFData),
              let cg = CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 8,
                               bytesPerRow: width, space: CGColorSpaceCreateDeviceGray(),
                               bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.none.rawValue),
                               provider: provider, decode: nil, shouldInterpolate: false,
                               intent: .defaultIntent) else { return nil }
        return UIImage(cgImage: cg)
    }

    /// BGR555 thumbnails (rewind strips, state trailers) to an image;
    /// `shades` (pictureShades) and `lut` (dingbat_color_lut) for the strips
    /// the app shows, coloured as the screen is.
    static func bgr555Image(_ ptr: UnsafeRawPointer, width: Int, height: Int, shades: [UInt32]? = nil,
                            lut: UnsafePointer<UInt32>? = nil) -> UIImage? {
        let src = ptr.assumingMemoryBound(to: UInt16.self)
        var rgba = [UInt32](repeating: 0, count: width * height)
        for i in 0..<(width * height) {
            if let shades, let s = shadeRGBA(src[i], shades) { rgba[i] = s; continue }
            if let lut { rgba[i] = lut[Int(src[i] & 0x7FFF)]; continue }
            let v = UInt32(src[i])
            let r = (v & 31) * 255 / 31, g = ((v >> 5) & 31) * 255 / 31, b = ((v >> 10) & 31) * 255 / 31
            rgba[i] = 0xFF00_0000 | (b << 16) | (g << 8) | r
        }
        let data = rgba.withUnsafeBufferPointer { Data(buffer: $0) }
        guard let provider = CGDataProvider(data: data as CFData),
              let cg = CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
                               bytesPerRow: width * 4, space: CGColorSpaceCreateDeviceRGB(),
                               bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
                               provider: provider, decode: nil, shouldInterpolate: false,
                               intent: .defaultIntent) else { return nil }
        return UIImage(cgImage: cg)
    }
}

/// A refresh the game is paced by: the refresh before it (a CADisplayLink's
/// timestamp), when its work must be done, and the refresh period.
struct DisplayTick {
    let timestamp: CFTimeInterval
    let targetTimestamp: CFTimeInterval
    let period: CFTimeInterval
}

/// The held inputs, published for the input display alone.
final class HeldInputs: ObservableObject {
    static let shared = HeldInputs()
    @Published var held: Set<Int> = []
}

/// Whether the rumble motor runs, published for the screen's shake alone.
final class RumbleState: ObservableObject {
    static let shared = RumbleState()
    @Published var on = false
}

/// Cheats per game, as .cht text (web cheats:<name>), re-applied on load.
enum CheatStore {
    static func load(for e: RomEntry) -> String {
        (try? String(contentsOf: e.cheatsURL, encoding: .utf8)) ?? ""
    }

    /// Store and apply; returns the core's parse errors ("" when clean).
    @discardableResult
    static func save(_ text: String, for e: RomEntry) -> String {
        if text.isEmpty { try? FileManager.default.removeItem(at: e.cheatsURL) }
        else { try? text.write(to: e.cheatsURL, atomically: true, encoding: .utf8) }
        return String(cString: dingbat_load_cheats(text))
    }

    static func restore(for e: RomEntry) {
        let text = load(for: e)
        if !text.isEmpty { _ = dingbat_load_cheats(text) }
    }
}

/// Settings › General › Advanced › Save webhook: every in-game save is also
/// POSTed there as multipart form data (save, game, savedAt); the response
/// is never read.
enum SaveWebhook {
    /// The last send's outcome, for Settings (web setSaveHookStatus).
    final class Status: ObservableObject {
        static let shared = Status()
        @Published var text = ""
    }

    /// https anywhere; http only to this device or the local network, where
    /// an unencrypted save stays off the internet.
    static func allowed(_ s: String) -> Bool {
        guard let u = URL(string: s), let scheme = u.scheme?.lowercased(),
              let host = u.host?.lowercased().trimmingCharacters(in: CharacterSet(charactersIn: "[]")),
              !host.isEmpty else { return false }
        if scheme == "https" { return true }
        return scheme == "http" && isLocal(host)
    }

    /// Loopback, .local, RFC 1918, and IPv6 unique-local and link-local.
    static func isLocal(_ host: String) -> Bool {
        if host == "localhost" || host.hasSuffix(".local") || host == "::1" { return true }
        let parts = host.split(separator: ".", omittingEmptySubsequences: false)
        let v4 = parts.compactMap { UInt8($0) }
        if parts.count == 4 && v4.count == 4 {
            return v4[0] == 127 || v4[0] == 10 || (v4[0] == 172 && (16...31).contains(v4[1]))
                || (v4[0] == 192 && v4[1] == 168)
        }
        guard host.contains(":"), let first = UInt16(host.split(separator: ":").first ?? "", radix: 16),
              !host.hasPrefix(":") else { return false }
        return first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80
    }

    static func post(game: RomEntry) {
        let urlString = Settings.shared.saveWebhook.trimmingCharacters(in: .whitespaces)
        guard Supporter.storedUnlocked, !urlString.isEmpty, allowed(urlString), let url = URL(string: urlString),
              let save = try? Data(contentsOf: game.saveURL), !save.isEmpty else { return }
        let boundary = "dingbat-\(UUID().uuidString)"
        var body = Data()
        func field(_ name: String, _ value: String) {
            body.append("--\(boundary)\r\nContent-Disposition: form-data; name=\"\(name)\"\r\n\r\n\(value)\r\n".data(using: .utf8)!)
        }
        field("game", game.fileName)
        field("savedAt", ISO8601DateFormatter().string(from: Date()))
        body.append("--\(boundary)\r\nContent-Disposition: form-data; name=\"save\"; filename=\"\(game.stem).sav\"\r\nContent-Type: application/octet-stream\r\n\r\n".data(using: .utf8)!)
        body.append(save)
        body.append("\r\n--\(boundary)--\r\n".data(using: .utf8)!)
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.setValue("multipart/form-data; boundary=\(boundary)", forHTTPHeaderField: "Content-Type")
        req.httpBody = body
        let name = game.name
        URLSession.shared.dataTask(with: req) { _, _, err in
            let time = DateFormatter.localizedString(from: Date(), dateStyle: .none, timeStyle: .medium)
            DispatchQueue.main.async {
                Status.shared.text = err == nil ? "Last sent \(time) · \(name)" : "Couldn't reach it at \(time)"
            }
        }.resume()
    }
}
