#if DEBUG
import AVFAudio
import Foundation
import GameController
import notify

/// Dev hook for ios/e2e/uitest/NativeTouchesUITests.swift, on with
/// `-debug-events`: the system events the app answers, posted from a UI test
/// as Darwin notifications (the test runner and the app share the
/// simulator's notify centre), and the game's state published back.
///
///   com.mattrb.dingbat.debug.audio-began        an audio interruption begins
///   com.mattrb.dingbat.debug.audio-ended        ... ends, iOS says not to resume
///   com.mattrb.dingbat.debug.audio-resume       ... ends with shouldResume
///   com.mattrb.dingbat.debug.headphones-out     route change, old device unavailable
///   com.mattrb.dingbat.debug.pad-connect        a GCVirtualController connects
///   com.mattrb.dingbat.debug.pad-disconnect     ... and disconnects
///   com.mattrb.dingbat.debug.nav-up|down|left|right|a|b|y
///                                               a pad press as the UI gets it
///                                               (Controllers.debugPress)
///   com.mattrb.dingbat.debug.pictures-run       Add pictures from the library
///                                               head, and its run started
///   com.mattrb.dingbat.debug.pictures-stop      the run's Stop
///   com.mattrb.dingbat.debug.sheet-clip         Save a Clip, over the game
///   com.mattrb.dingbat.debug.sheet-close        the sheet up closes
///   com.mattrb.dingbat.debug.clip-export        Clip that! of the last 10 s
///   com.mattrb.dingbat.debug.open-next          "Open in dingbat" of the file
///                                               in tmp/e2e-open/<n>, n = 1, 2, ...
///   com.mattrb.dingbat.debug.rom-clash-both     the same-name question's Keep both
///   com.mattrb.dingbat.debug.pull               a quiet Drive pull, as the poll's
///
/// The interruption and route notifications are the ones AVAudioSession
/// posts, with the userInfo it gives them, so what runs is the app's own
/// observers; the pad is a real GameController connection.
///
/// State: `com.mattrb.dingbat.debug.state` (notify_get_state), bit 0 the game
/// paused, bit 1 the menu open, bit 2 a game running, bit 3 the sync's ring
/// (DriveSync.Status.syncing), bits 8-15 the first
/// extended gamepad's playerIndex + 1 (0 none), bits 16-24 what the last
/// GCControllerDidDisconnect saw (lastDisconnect). Motion: bit 40 the game
/// menu has been drawn part-way in, bit 41 part-way out, bit 42 either with
/// its growth or slide (never under Reduce Motion), bit 43 the picture is dimmed
/// (PictureVeil), bit 44 Reduce Motion is on, bit 45 the home screen is
/// still arriving (Flights: a tile laid out now starts hidden).
enum DebugEvents {
    static let prefix = "com.mattrb.dingbat.debug."
    private static var stateToken: Int32 = 0
    private static var tokens: [Int32] = []
    private static var pad: GCVirtualController?

    static func startIfAsked() {
        guard ProcessInfo.processInfo.arguments.contains("-debug-events") else { return }
        notify_register_check(prefix + "state", &stateToken)
        let handlers: [(String, () -> Void)] = [
            ("audio-began", { interruption(.began, resume: false) }),
            ("audio-ended", { interruption(.ended, resume: false) }),
            ("audio-resume", { interruption(.ended, resume: true) }),
            ("headphones-out", {
                NotificationCenter.default.post(
                    name: AVAudioSession.routeChangeNotification, object: AVAudioSession.sharedInstance(),
                    userInfo: [AVAudioSessionRouteChangeReasonKey:
                                AVAudioSession.RouteChangeReason.oldDeviceUnavailable.rawValue])
            }),
            ("pad-connect", {
                let cfg = GCVirtualController.Configuration()
                cfg.elements = [GCInputDirectionPad, GCInputButtonA, GCInputButtonB]
                let v = GCVirtualController(configuration: cfg)
                pad = v
                v.connect { _ in }
            }),
            ("pad-disconnect", { pad?.disconnect(); pad = nil }),
            ("toast", { AppModel.shared.toast("Debug toast") }),
            ("nav-up", { Controllers.shared.debugPress("up") }),
            ("nav-down", { Controllers.shared.debugPress("down") }),
            ("nav-left", { Controllers.shared.debugPress("left") }),
            ("nav-right", { Controllers.shared.debugPress("right") }),
            ("nav-a", { Controllers.shared.debugPress("a") }),
            ("nav-b", { Controllers.shared.debugPress("b") }),
            ("nav-y", { Controllers.shared.debugPress("y") }),
            ("home", { AppModel.shared.showMainMenu() }),
            // The library head's Add pictures, then the sheet's Add pictures;
            // and its Stop (ios/e2e/pictures-hold.mjs).
            ("pictures-run", {
                AddPictures.shared.open()
                Task { @MainActor in await AddPictures.shared.run(includeDrive: false) }
            }),
            ("pictures-stop", { AddPictures.debugLog("stop"); AddPictures.shared.cancel() }),
            ("sheet-clip", { AppModel.shared.openSheet(.clip) }),
            ("sheet-close", { SheetNav.close() }),
            ("clip-export", {
                ClipExporter.shared.exportClip(startAgo: 600, endAgo: 0, slug: "clip10s", label: "The last 10s")
            }),
            ("open-next", {
                opened += 1
                let dir = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("e2e-open/\(opened)")
                guard let f = (try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil))?.first
                else { return }
                Task { @MainActor in await AppModel.shared.openIncoming(f) }
            }),
            ("rom-clash-both", { AppModel.shared.answerRomClash(.both) }),
            ("pull", { Task { @MainActor in await DriveSync.shared.pull() } }),
        ]
        for (name, run) in handlers {
            var token: Int32 = 0
            notify_register_dispatch(prefix + name, &token, .main) { _ in run() }
            tokens.append(token)
        }
        NotificationCenter.default.addObserver(
            forName: .GCControllerDidDisconnect, object: nil, queue: .main) { n in
            let listed = GCController.controllers().filter { $0.extendedGamepad != nil }
            let gone = n.object as? GCController
            let had = gone?.extendedGamepad != nil
            let same = listed.contains { $0 === gone }
            lastDisconnect = UInt64(min(listed.count, 254) + 1) | (had ? 0x100 : 0) | (same ? 0x200 : 0)
        }
        Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { _ in publish() }
    }

    /// At the last GCControllerDidDisconnect: extended pads still listed + 1,
    /// and bit 8 whether the one gone had an extended profile.
    private static var lastDisconnect: UInt64 = 0
    /// Files opened so far through open-next.
    private static var opened = 0

    private static func interruption(_ type: AVAudioSession.InterruptionType, resume: Bool) {
        var info: [AnyHashable: Any] = [AVAudioSessionInterruptionTypeKey: type.rawValue]
        if type == .ended {
            info[AVAudioSessionInterruptionOptionKey] =
                resume ? AVAudioSession.InterruptionOptions.shouldResume.rawValue : UInt(0)
        }
        NotificationCenter.default.post(name: AVAudioSession.interruptionNotification,
                                        object: AVAudioSession.sharedInstance(), userInfo: info)
    }

    private static func publish() {
        let s = GameSession.shared, m = AppModel.shared
        var v: UInt64 = 0
        if s.paused { v |= 1 }
        if m.menuOpen { v |= 2 }
        if s.game != nil { v |= 4 }
        if DriveSync.shared.status == .syncing { v |= 8 }
        if let c = GCController.controllers().first(where: { $0.extendedGamepad != nil }) {
            v |= UInt64((c.playerIndex.rawValue + 1) & 0xFF) << 8
        }
        v |= lastDisconnect << 16
        v |= UInt64(min(GCController.controllers().filter { $0.extendedGamepad != nil }.count, 255)) << 32
        if Motion.seen.contains("menu-in") { v |= 1 << 40 }
        if Motion.seen.contains("menu-out") { v |= 1 << 41 }
        if Motion.seen.contains("menu-in-grows") || Motion.seen.contains("menu-out-grows") { v |= 1 << 42 }
        if Motion.veil > 0 { v |= 1 << 43 }
        if Motion.reduced { v |= 1 << 44 }
        if Flights.shared.arriving { v |= 1 << 45 }
        notify_set_state(stateToken, v)
    }
}
#endif
