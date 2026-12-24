import XCTest
import notify

/// The native touches (docs/dev/manual-verification.md, "iOS: native touches")
/// driven in the simulator: the system pauses, the deferred edge gestures,
/// the 44 pt targets and the switches as VoiceOver sees them. The app runs
/// with `-debug-events` (DebugEvents.swift): this test posts the system's
/// notifications to it as Darwin notifications and reads the game's state
/// back the same way. Run by ios/e2e/native-touches.mjs.
final class NativeTouchesUITests: XCTestCase {
    private var token: Int32 = 0
    private let game = ProcessInfo.processInfo.environment["DB_GAME"] ?? "linktest.gba"

    override func setUp() {
        continueAfterFailure = true
        notify_register_check("com.mattrb.dingbat.debug.state", &token)
        // A run killed inside testBiosRemoveOffWhileNotSet would leave its
        // all-zero boot ROM, and every GBC game after it would boot through it.
        clearDummyBootROM()
    }

    /// testBiosRemoveOffWhileNotSet's dummy GBC boot ROM, by its name file.
    private static let dummyName = "dummy_boot.bin"
    private static func dummyBootROM(in data: URL) -> (rom: URL, name: URL) {
        let rom = data.appendingPathComponent("Library/Application Support/dingbat/bios/gbc_bootrom.bin")
        return (rom, rom.appendingPathExtension("name"))
    }
    /// Takes the dummy away: only a boot ROM whose name file says it is ours.
    private func clearDummyBootROM() {
        guard let data = appContainer() else { return }
        let (rom, name) = Self.dummyBootROM(in: data)
        guard (try? String(contentsOf: name, encoding: .utf8)) == Self.dummyName else { return }
        try? FileManager.default.removeItem(at: rom)
        try? FileManager.default.removeItem(at: name)
    }

    private func state() -> UInt64 {
        var v: UInt64 = 0
        notify_get_state(token, &v)
        return v
    }
    private var paused: Bool { state() & 1 != 0 }
    private var menuOpen: Bool { state() & 2 != 0 }
    private var running: Bool { state() & 4 != 0 && state() & 1 == 0 }
    // Motion (DebugEvents bits 40-45).
    private var menuSeenIn: Bool { state() & (1 << 40) != 0 }
    private var menuSeenOut: Bool { state() & (1 << 41) != 0 }
    private var menuGrew: Bool { state() & (1 << 42) != 0 }
    private var dimmed: Bool { state() & (1 << 43) != 0 }
    private var reduceMotion: Bool { state() & (1 << 44) != 0 }

    private func post(_ name: String) { notify_post("com.mattrb.dingbat.debug." + name) }

    @discardableResult
    private func until(_ what: String, _ timeout: Double = 5, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(timeout)
        while Date() < end {
            if cond() { return true }
            usleep(50_000)
        }
        XCTFail("timed out: \(what) (state \(String(state(), radix: 16)))")
        return false
    }

    /// Stays so for `seconds` (a pause that should not lift).
    private func holds(_ what: String, _ seconds: Double, _ cond: () -> Bool) {
        let end = Date().addingTimeInterval(seconds)
        while Date() < end {
            if !cond() { XCTFail("did not hold: \(what) (state \(String(state(), radix: 16)))"); return }
            usleep(50_000)
        }
    }

    private func launch(_ extra: [String] = []) -> XCUIApplication {
        let app = XCUIApplication()
        app.launchArguments = ["-audio.muted", "YES", "-debug-events", "-autoplay", game] + extra
        app.launch()
        // A sheet opened at launch pauses the game: wait for it to load only.
        if extra.contains("-sheet") { until("the game loads", 60) { state() & 4 != 0 } }
        else { until("the game runs", 60) { running } }
        return app
    }

    /// The toast an Add pictures run ends on (AddPictures.runToast).
    private static let runToast = "label CONTAINS ' added' OR label CONTAINS 'skipped until played' OR label == 'Stopped'"

    /// The app's data container (Documents, Library, tmp), found by its
    /// bundle id beside the runner's own: the simulator's containers are
    /// plain folders on the Mac's disk, and the folder moves when the app is
    /// installed again, so it is looked up once the app runs.
    private func appContainer() -> URL? {
        let parent = URL(fileURLWithPath: NSHomeDirectory()).deletingLastPathComponent()
        let dirs = (try? FileManager.default.contentsOfDirectory(at: parent, includingPropertiesForKeys: nil)) ?? []
        return dirs.first { d in
            let meta = d.appendingPathComponent(".com.apple.mobile_container_manager.metadata.plist")
            return NSDictionary(contentsOf: meta)?["MCMMetadataIdentifier"] as? String == "com.mattrb.dingbat"
        }
    }

    /// Opens the game's menu and waits for it to come to rest: a tap on a
    /// row still on its way in lands where the row was.
    private func openMenu(_ app: XCUIApplication) {
        let menu = app.buttons["Menu"].firstMatch
        // A bar folded off the top: a tap on the picture brings it down, and
        // a tap on the button still sliding in with it lands beside it.
        if !menu.isHittable {
            app.otherElements["Game screen"].firstMatch.tap()
            var was = CGRect.null
            until("the bar comes down") {
                let f = menu.frame
                defer { was = f }
                return f == was && menu.isHittable
            }
        }
        menu.tap()
        until("the menu opens") { menuOpen }
        let row = app.buttons["Library"].firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 3), "the menu's rows")
        var last = CGRect.null
        until("the menu comes to rest") {
            let f = row.frame
            defer { last = f }
            return f == last
        }
    }

    private func snap(_ app: XCUIApplication, _ name: String) {
        let a = XCTAttachment(screenshot: app.screenshot())
        a.name = name
        a.lifetime = .keepAlways
        add(a)
    }

    // MARK: motion

    /// The game menu is drawn part-way on its way in and on its way out (a
    /// transition on the wrong view cuts instead), growing from its corner,
    /// or as a phone's sheet sliding from the bottom edge, unless Reduce
    /// Motion is on; once closed it is gone. DB_REDUCE_MOTION=1
    /// (native-touches.mjs) runs this with the simulator's Reduce Motion on.
    func testMenuAnimatesInAndOut() {
        let app = launch()
        let wantReduced = ProcessInfo.processInfo.environment["DB_REDUCE_MOTION"] != nil
        XCTAssertEqual(reduceMotion, wantReduced, "Reduce Motion as the run asked")
        XCTAssertFalse(menuSeenIn || menuSeenOut, "no menu yet")
        let menu = app.buttons["Menu"].firstMatch
        menu.tap()
        until("the menu opens") { menuOpen }
        until("the menu animates in") { menuSeenIn }
        XCTAssertTrue(app.buttons["Save States"].waitForExistence(timeout: 3))
        snap(app, "menu-open")
        menu.tap()
        until("the menu closes") { !menuOpen }
        until("the menu animates out") { menuSeenOut }
        until("the closed menu is gone") { !app.buttons["Save States"].exists }
        XCTAssertEqual(menuGrew, !wantReduced, "it grows or slides only without Reduce Motion")
        until("the game is back") { running }
    }

    /// A paused game's picture dims; stepping frames shows it as it is, and
    /// so does a sheet over it.
    func testPauseDimsThePicture() {
        let app = launch()
        XCTAssertFalse(dimmed, "a running game is not dimmed")
        let pause = app.buttons["Pause / Resume"].firstMatch
        pause.tap()
        until("paused") { paused }
        until("the paused picture dims") { dimmed }
        snap(app, "paused-dimmed")
        app.buttons["Step one frame"].firstMatch.tap()
        until("a stepped frame shows undimmed") { !dimmed }
        XCTAssertTrue(paused, "still paused")
        pause.tap()
        until("resumed") { running }
        XCTAssertFalse(dimmed)
        pause.tap()
        until("paused again dims again") { paused && dimmed }
        openMenu(app)
        app.buttons["Save States"].firstMatch.tap()
        XCTAssertTrue(app.buttons["Close"].firstMatch.waitForExistence(timeout: 5))
        until("under a sheet the picture is not dimmed") { !dimmed }
        app.buttons["Close"].firstMatch.tap()
        until("the sheet gone, it is dimmed again") { dimmed }
        XCTAssertTrue(paused, "the player's pause outlives the sheet")
    }

    /// Back home from a game, the page's rise ends: while it lasts, what is
    /// laid out starts hidden, and it once never ended.
    func testHomeArrivalEnds() {
        let app = launch()
        post("home")
        XCTAssertTrue(app.buttons["Resume"].firstMatch.waitForExistence(timeout: 5), "the paused hero")
        until("the home screen has arrived", 2) { state() & (1 << 45) == 0 }
    }

    // MARK: system pauses

    func testAudioInterruptions() {
        let app = launch()
        post("audio-began")
        until("an interruption pauses") { paused }
        XCTAssertFalse(menuOpen, "no menu for a system pause")
        post("audio-resume")
        until("shouldResume resumes") { running }

        post("audio-began")
        until("paused again") { paused }
        post("audio-ended")
        holds("no shouldResume: it stays paused", 1.5) { paused }
        snap(app, "paused-after-interruption")
        // The play bar's resume is the player's way back.
        app.buttons["Pause / Resume"].firstMatch.tap()
        until("the player resumes") { running }

        // The player's own pause during the hold wins over the resume.
        post("audio-began")
        until("paused") { paused }
        app.buttons["Pause / Resume"].firstMatch.tap()   // resume by hand: the hold is dropped
        until("resumed by hand") { running }
        app.buttons["Pause / Resume"].firstMatch.tap()   // and paused by hand
        until("paused by hand") { paused }
        post("audio-resume")
        holds("a resume after the player's pause leaves it paused", 1.5) { paused }
    }

    func testBackgroundAndControlCenter() {
        let app = launch()
        XCUIDevice.shared.press(.home)
        until("background pauses") { paused }
        app.activate()
        until("foreground resumes") { running }

        // Control Center from the top right: on the play screen the first
        // swipe is deferred (defersSystemGestures), the second opens it.
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        func pullControlCenterAt(_ x: CGFloat) {
            let from = springboard.coordinate(withNormalizedOffset: CGVector(dx: x, dy: 0.0))
            let to = springboard.coordinate(withNormalizedOffset: CGVector(dx: x, dy: 0.5))
            from.press(forDuration: 0.05, thenDragTo: to)
        }
        func pullControlCenter() { pullControlCenterAt(0.95) }
        func waitPaused(_ t: Double) -> Bool {
            let end = Date().addingTimeInterval(t)
            while Date() < end { if paused { return true }; usleep(50_000) }
            return false
        }
        pullControlCenter()
        usleep(300_000)
        let first = state()
        snap(app, "after-first-swipe")
        if first & 1 == 0 { pullControlCenter() }
        if !waitPaused(3) {
            // Notification Center from the deferral's grabber, top centre.
            pullControlCenterAt(0.5)
            pullControlCenterAt(0.5)
        }
        until("Control Center / Notification Center pauses (inactive)", 5) { paused }
        snap(app, "control-center")
        print("NATIVE: first swipe left the game \(first & 1 == 0 ? "running (deferred)" : "paused (not deferred)")")
        // Away again: a tap on the game's half of the screen closes it.
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.9)).tap()
        until("Control Center gone, the game resumes", 8) { running }
    }

    func testHeadphonesOutOpensTheMenu() {
        _ = launch()
        post("headphones-out")
        until("the menu opens, paused") { paused && menuOpen }
    }

    /// A GCVirtualController connected and disconnected. A pad already
    /// connected to the Mac passes through to the simulator; with one there
    /// the virtual pad is not the last and its going must not stop the game.
    func testLastPadGone() {
        _ = launch()
        sleep(1)
        let before = state() >> 32 & 0xFF
        post("pad-connect")
        until("a pad connects", 10) { state() >> 32 & 0xFF == before + 1 }
        XCTAssertEqual(state() >> 8 & 0xFF, 1, "the first pad is player 1 (index1 + 1)")
        holds("a pad connecting does not stop the game", 1) { running }
        post("pad-disconnect")
        until("a disconnect seen", 5) { state() >> 16 & 0xFF != 0 }
        let listed = (state() >> 16 & 0xFF) - 1
        print("NATIVE: pads before \(before); at the disconnect listed \(listed), the one gone listed: \(state() >> 25 & 1)")
        XCTAssertEqual(state() >> 25 & 1, 0, "the pad going is no longer listed when its notification comes")
        XCTAssertEqual(listed, before, "only the virtual pad went")
        if before == 0 {
            until("the last pad gone stops the game with the menu open") { paused && menuOpen }
        } else {
            holds("another pad still connected: the game plays on", 1.5) { running }
        }
    }

    // MARK: touch targets, switches

    func testCloseButtonTouchTarget() {
        // A sheet at its full height: the system draws a shorter one (Save
        // States at half) a little smaller, its targets with it.
        let app = launch(["-sheet", "saves"])
        let close = app.buttons["Close"].firstMatch
        XCTAssertTrue(close.waitForExistence(timeout: 10), "the sheet's Close")
        let f = close.frame
        print("NATIVE: Close frame \(f)")
        snap(app, "saves-sheet")
        XCTAssertEqual(f.width, 44, "the target is 44 pt wide (drawn 36)")
        XCTAssertEqual(f.height, 44, "and 44 pt tall")
        // 1 pt in from the target's left edge: 3 pt outside the drawn 36 pt
        // button, inside the 44 pt target only.
        let origin = app.coordinate(withNormalizedOffset: .zero)
        origin.withOffset(CGVector(dx: f.minX + 1, dy: f.midY)).tap()
        XCTAssertTrue(close.waitForNonExistence(timeout: 3), "a tap 3 pt outside the drawn Close closes")
    }

    // MARK: Save States

    /// Held sideways: the nine slots five across, and Delete, Load and Save
    /// in the title's row beside the ×, there with nothing scrolled.
    func testSaveStatesHeldSideways() {
        let app = launch(["-landscape", "-sheet", "states"])
        let close = app.buttons["Close"].firstMatch
        XCTAssertTrue(close.waitForExistence(timeout: 10), "the sheet's Close")
        sleep(2)
        let w = app.windows.firstMatch.frame
        XCTAssertLessThan(w.height, w.width, "held sideways")
        snap(app, "states-sideways")
        for label in ["Delete", "Load", "Save"] {
            let b = app.buttons[label].firstMatch
            print("NATIVE: sideways \(label) \(b.frame), Close \(close.frame)")
            XCTAssertTrue(b.exists && b.frame.maxY <= w.height, "\(label) is on screen")
            XCTAssertEqual(b.frame.midY, close.frame.midY, accuracy: 6, "\(label) in the title's row")
            XCTAssertLessThanOrEqual(b.frame.maxX, close.frame.minX + 0.5, "before the ×")
        }
        XCTAssertTrue(app.buttons["Save"].firstMatch.isHittable, "Save takes a tap")
        let slot = { (n: Int) in app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "Slot \(n)")).firstMatch.frame }
        print("NATIVE: sideways slots 1 \(slot(1)), 5 \(slot(5)), 6 \(slot(6)), 9 \(slot(9))")
        XCTAssertEqual(slot(5).minY, slot(1).minY, accuracy: 0.5, "five in the first row")
        XCTAssertGreaterThan(slot(5).minX, slot(1).maxX, "side by side")
        XCTAssertEqual(slot(6).minX, slot(1).minX, accuracy: 0.5, "the sixth starts the second")
        XCTAssertGreaterThanOrEqual(slot(6).minY, slot(1).maxY, "under the first")
        XCTAssertLessThanOrEqual(slot(9).maxY, w.height, "all nine on screen")
    }

    /// Upright on a tall phone the sheet opens at half the height, the game
    /// in view above it, with Delete, Load and Save kept on it; pulled up, it
    /// grows. Skipped on a short phone and on an iPad.
    func testSaveStatesHalfSheet() throws {
        let app = launch(["-sheet", "states"])
        let w = app.windows.firstMatch.frame
        try XCTSkipIf(w.width >= 700 || w.height < 760, "a tall phone held upright only")
        let title = app.staticTexts["Save States"].firstMatch
        XCTAssertTrue(title.waitForExistence(timeout: 10), "the sheet")
        sleep(1)
        snap(app, "states-half")
        print("NATIVE: window \(w.size), Save States at \(title.frame), Save \(app.buttons["Save"].firstMatch.frame)")
        XCTAssertGreaterThan(title.frame.minY, w.height * 0.4, "the sheet leaves the top of the screen to the game")
        for label in ["Delete", "Load", "Save"] {
            XCTAssertTrue(app.buttons[label].firstMatch.isHittable, "\(label) shows on the half sheet")
        }
        title.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
            .press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.1)))
        sleep(1)
        snap(app, "states-grown")
        XCTAssertLessThan(title.frame.minY, w.height * 0.25, "pulled up, it grows")
        XCTAssertTrue(app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Slot 9'")).firstMatch.isHittable,
                      "and the ninth slot shows")
    }

    // MARK: Save a Clip

    /// The clip strip (ClipViews.swift ClipStrip, as the web's): a drag on
    /// the film scrolls it and moves neither marker, a tap moves the nearer
    /// one to the frame under it, a drag on a marker carries it, and a marker
    /// held at the strip's end scrolls the film on to the oldest picture.
    func testClipStripDrags() {
        let app = launch()
        sleep(25)   // a picture a second for the strip
        post("sheet-clip")
        let range = app.otherElements["Clip range"].firstMatch
        XCTAssertTrue(range.waitForExistence(timeout: 10), "Save a Clip, with a history")
        let when = app.staticTexts.matching(
            NSPredicate(format: "label BEGINSWITH 'the last ' OR label CONTAINS ' ago · '")).firstMatch
        // The strip stands over the "ago ... now" row, as wide as the slider.
        let w = range.frame.width
        let mid = app.staticTexts["now"].firstMatch.frame.minY - 10 - 24
        let origin = app.coordinate(withNormalizedOffset: .zero)
        func at(_ x: CGFloat) -> XCUICoordinate {
            origin.withOffset(CGVector(dx: range.frame.minX + x, dy: mid))
        }
        func drag(_ a: CGFloat, _ b: CGFloat, hold: Double = 0) {
            at(a).press(forDuration: 0.1, thenDragTo: at(b), withVelocity: .slow, thenHoldForDuration: hold)
        }
        let opened = when.label
        print("NATIVE: clip opens on '\(opened)', strip \(w) pt")
        XCTAssertTrue(opened.hasPrefix("the last "), "it opens on the last ten seconds")
        snap(app, "clip-open")

        drag(w / 2, w / 2 + 90)
        XCTAssertEqual(when.label, opened, "a drag on the film moves neither marker")
        snap(app, "clip-film-dragged")

        at(w / 2).tap()
        print("NATIVE: clip after a tap '\(when.label)'")
        XCTAssertNotEqual(when.label, opened, "a tap moves the nearer marker")

        app.buttons["Last 10s"].firstMatch.tap()
        XCTAssertEqual(when.label, opened, "the preset puts it back")
        // The out marker stands at the strip's right end.
        drag(w - 4, w - 94)
        print("NATIVE: clip out marker carried '\(when.label)'")
        XCTAssertTrue(when.label.contains(" ago · "), "a drag on the out marker carries it")
        snap(app, "clip-out-carried")

        app.buttons["Everything"].firstMatch.tap()
        let everything = when.label
        app.buttons["Last 10s"].firstMatch.tap()
        // A tap puts the in marker on the left edge of the frame under it;
        // from there it is pulled to the strip's left end and held.
        var fw = min(40, max(26, w / 11)).rounded()
        fw = max(16, min(fw, (w / 11).rounded(.down) - 2))
        let pitch = fw + 2
        at(60).tap()
        let xIn = w - ((w - 60) / pitch).rounded(.up) * pitch
        drag(xIn + 4, 8, hold: 3)
        print("NATIVE: clip in marker held at the end '\(when.label)', everything '\(everything)'")
        XCTAssertEqual(when.label, everything, "held at the end, the film scrolls to the oldest picture")
        snap(app, "clip-in-at-oldest")
    }

    /// A toast raised while a sheet is up shows once, on the sheet: the root
    /// stack underneath stays hidden while the sheet draws its own.
    func testToastOverASheetShowsOnce() {
        // Raised with the sheet up and held a minute: Save's own toast is gone
        // in 2.2 s, about when XCTest gets to counting it.
        let app = launch(["-sheet", "states", "-toast", "Held"])
        let save = app.buttons["Save"].firstMatch
        XCTAssertTrue(save.waitForExistence(timeout: 10), "Save States' Save")
        let toast = app.staticTexts.matching(NSPredicate(format: "label == %@", "Held"))
        XCTAssertTrue(toast.firstMatch.waitForExistence(timeout: 10), "the toast shows over the sheet")
        XCTAssertTrue(save.exists, "the sheet is still up")
        snap(app, "toast-over-sheet")
        let n = toast.count
        print("NATIVE: a toast over a sheet drawn \(n) time(s)")
        XCTAssertEqual(n, 1, "one toast, not one on the sheet and one behind it")
        app.buttons["Close"].firstMatch.tap()
        XCTAssertTrue(save.waitForNonExistence(timeout: 3), "the sheet closes")
        post("toast")
        XCTAssertTrue(app.staticTexts["Debug toast"].waitForExistence(timeout: 3),
                      "with the sheet gone the root stack shows toasts again")
    }

    /// The same under a short sheet in a game, where the root stack's copy
    /// would show above the sheet's top edge.
    func testToastOverAShortSheetShowsOnce() {
        let app = launch(["-sheet", "link"])
        XCTAssertTrue(app.staticTexts["Connect Link Cable"].waitForExistence(timeout: 10), "the link sheet")
        post("toast")
        let toast = app.staticTexts.matching(NSPredicate(format: "label == %@", "Debug toast"))
        XCTAssertTrue(toast.firstMatch.waitForExistence(timeout: 3), "the toast shows")
        snap(app, "toast-over-short-sheet")
        print("NATIVE: \"Debug toast\" under the link sheet drawn \(toast.count) time(s) at \(toast.firstMatch.frame)")
        XCTAssertEqual(toast.count, 1, "one toast")
    }

    // MARK: the in-game menu

    /// Fast forward and 2x keep their labels on and off: VoiceOver hears
    /// "selected" while one is on, and not once it is off again.
    func testBarOnSaysSelected() {
        let app = launch()
        let ff = app.buttons["Fast Forward"].firstMatch
        if !ff.isHittable { app.otherElements["Game screen"].firstMatch.tap(); sleep(1) }
        XCTAssertFalse(ff.isSelected, "off: not selected")
        ff.tap()
        XCTAssertTrue(ff.isSelected, "fast forward on: selected")
        let double = app.buttons["2x Speed"].firstMatch
        double.tap()
        XCTAssertTrue(double.isSelected, "2x on: selected")
        XCTAssertFalse(ff.isSelected, "and fast forward, now off, is not")
        double.tap()
        XCTAssertFalse(double.isSelected, "2x off again")
    }

    /// With the menu open the bar still works: Pause pauses and the menu
    /// goes (web: the click hides the dropdown and goes on); the hamburger
    /// still toggles it; a tap on the game only closes it.
    func testBarWorksWithTheMenuOpen() {
        let app = launch()
        let menu = app.buttons["Menu"].firstMatch
        // A folded bar (the iPhone Duo folded): a tap on the picture first.
        if !menu.isHittable { app.otherElements["Game screen"].firstMatch.tap() }
        menu.tap()
        until("the menu opens") { menuOpen }
        holds("the menu leaves the game running", 0.5) { running }
        app.buttons["Pause / Resume"].firstMatch.tap()
        until("Pause pauses with the menu open, and the menu goes") { paused && !menuOpen }
        app.buttons["Pause / Resume"].firstMatch.tap()
        until("and resumes") { running }
        menu.tap()
        until("the hamburger opens it") { menuOpen }
        menu.tap()
        until("and closes it") { !menuOpen }
        holds("closed, the game runs", 0.5) { running && !menuOpen }
        menu.tap()
        until("open again") { menuOpen }
        // On the picture: clear of the menu, dropped from the bar's left
        // end or, on a phone held upright, a sheet over the controls.
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.8, dy: 0.3)).tap()
        until("a tap below the bar closes it") { !menuOpen }
        XCTAssertTrue(running, "and the game runs")
    }

    /// Held sideways the menu's rows go in two columns, and all of it, the
    /// volume under them too, fits under the bar with nothing to scroll.
    func testMenuFitsInLandscape() {
        let app = launch(["-landscape"])
        sleep(2)
        let menu = app.buttons["Menu"].firstMatch
        if !menu.isHittable {
            // The bar folds off the top: a tap on the picture brings it down.
            app.otherElements["Game screen"].firstMatch.tap()
        }
        XCTAssertTrue(menu.waitForExistence(timeout: 3) && menu.isHittable, "the bar is down")
        menu.tap()
        until("the menu opens") { menuOpen }
        let screenH = app.windows.firstMatch.frame.height
        XCTAssertLessThan(screenH, app.windows.firstMatch.frame.width, "held sideways")
        let first = app.buttons["Library"].firstMatch
        let last = app.buttons["Report a Bug"].firstMatch
        XCTAssertTrue(last.waitForExistence(timeout: 3), "Report a Bug is in the menu")
        sleep(1)
        snap(app, "menu-landscape")
        let volume = app.descendants(matching: .any).matching(NSPredicate(format: "label == 'Volume'")).firstMatch
        print("NATIVE: landscape height \(screenH), Library \(first.frame), Report a Bug \(last.frame), volume \(volume.frame)")
        XCTAssertGreaterThanOrEqual(last.frame.minX, first.frame.maxX, "two columns: the last row beside the first's")
        for label in ["Quick Save", "Library", "Save States", "Manage Saves", "Capture", "Settings", "Report a Bug"] {
            let row = app.buttons[label].firstMatch
            XCTAssertTrue(row.isHittable, "\(label) shows with nothing scrolled")
            XCTAssertLessThanOrEqual(row.frame.maxY, screenH, "\(label) is on screen")
        }
        XCTAssertTrue(volume.isHittable, "and the volume under them")
        XCTAssertLessThanOrEqual(volume.frame.maxY, screenH, "on screen")
    }

    /// On a phone held upright the menu is a sheet over the touch controls:
    /// the picture stays in view above it, its rows are in two columns 48 pt
    /// tall, and a pull on its handle closes it. Skipped on an iPad, whose
    /// menu drops from the bar.
    func testMenuSheetUpright() throws {
        let app = launch()
        let w = app.windows.firstMatch.frame
        try XCTSkipIf(w.width >= 700 || w.width > w.height, "a phone held upright only")
        let menu = app.buttons["Menu"].firstMatch
        try XCTSkipIf(!menu.isHittable, "a folded bar: the picture runs under the sheet there")
        menu.tap()
        until("the menu opens") { menuOpen }
        let quick = app.buttons["Quick Save"].firstMatch
        let first = app.buttons["Library"].firstMatch
        let last = app.buttons["Report a Bug"].firstMatch
        XCTAssertTrue(last.waitForExistence(timeout: 3), "the menu's rows")
        sleep(1)
        snap(app, "menu-sheet")
        // The stage's element is the touch layer, not the picture: a 3:2
        // picture as wide as the screen, right under the bar, is the room
        // the sheet has to leave.
        let picture = CGRect(x: 0, y: menu.frame.maxY + 9, width: w.width, height: (w.width * 2 / 3).rounded())
        let volume = app.descendants(matching: .any).matching(NSPredicate(format: "label == 'Volume'")).firstMatch
        print("NATIVE: window \(w.size), picture \(picture), Quick Save \(quick.frame), Library \(first.frame), Report a Bug \(last.frame), volume \(volume.frame)")
        XCTAssertGreaterThanOrEqual(quick.frame.minY - 18, picture.maxY, "the picture stays in view above the sheet")
        XCTAssertEqual(first.frame.height, 48, accuracy: 0.5, "48 pt rows")
        XCTAssertGreaterThanOrEqual(last.frame.minX, first.frame.maxX, "two columns")
        XCTAssertGreaterThan(volume.frame.minY, last.frame.maxY - 0.5, "the volume under the rows")
        XCTAssertTrue(volume.isHittable && last.isHittable && quick.isHittable, "all of it shows")
        XCTAssertLessThanOrEqual(volume.frame.maxY, w.height, "on screen")
        holds("the menu leaves the game running", 0.5) { running }
        // Capture's own items open two across under both columns, and the
        // volume stays where it was, under them.
        let capture = app.buttons["Capture"].firstMatch
        let volumeWas = volume.frame
        capture.tap()
        let shot = app.buttons["Screenshot"].firstMatch
        let record = app.buttons["Record"].firstMatch
        XCTAssertTrue(shot.waitForExistence(timeout: 3) && record.waitForExistence(timeout: 3), "Capture's items")
        sleep(1)
        print("NATIVE: Capture \(capture.frame), Screenshot \(shot.frame), Record \(record.frame), volume \(volume.frame)")
        XCTAssertEqual(shot.frame.minY, record.frame.minY, accuracy: 0.5, "two across")
        XCTAssertGreaterThanOrEqual(record.frame.minX, shot.frame.maxX, "side by side")
        XCTAssertGreaterThanOrEqual(shot.frame.minY, max(capture.frame.maxY, last.frame.maxY) - 0.5, "under both columns")
        XCTAssertEqual(volume.frame.minY, volumeWas.minY, accuracy: 0.5, "the volume has not moved")
        XCTAssertTrue(quick.isHittable && volume.isHittable, "all of it still shows")
        capture.tap()
        until("Capture folds") { !shot.exists }
        sleep(1)
        let handle = app.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: w.midX, dy: quick.frame.minY - 9))
        handle.press(forDuration: 0.05, thenDragTo: handle.withOffset(CGVector(dx: 0, dy: 160)))
        until("a pull on the handle closes it") { !menuOpen }
        XCTAssertTrue(running, "and the game runs")
    }

    /// The home screen on a phone held sideways, with a game in the library:
    /// the brand is in the bar from the start, not a block over the page,
    /// and the library's head follows the bar. Skipped on an iPad.
    func testHomeHeldSideways() throws {
        let app = XCUIApplication()
        app.launchArguments = ["-audio.muted", "YES", "-debug-events", "-landscape"]
        app.launch()
        let notNow = app.buttons["Not now"]
        if notNow.waitForExistence(timeout: 6) { notNow.tap(); sleep(1) }
        let head = app.descendants(matching: .any)
            .matching(NSPredicate(format: "label BEGINSWITH 'Library, '")).firstMatch
        XCTAssertTrue(head.waitForExistence(timeout: 10), "the library's head")
        sleep(2)
        let w = app.windows.firstMatch.frame
        try XCTSkipIf(w.height >= 500, "a phone held sideways only")
        XCTAssertLessThan(w.height, w.width, "held sideways")
        snap(app, "home-sideways")
        let brand = app.buttons["Back to the top"].firstMatch
        let settings = app.buttons["Settings"].firstMatch
        print("NATIVE: window \(w.size), bar brand \(brand.frame), Settings \(settings.frame), LIBRARY \(head.frame)")
        XCTAssertTrue(brand.exists, "the brand is in the bar")
        XCTAssertEqual(brand.frame.midY, settings.frame.midY, accuracy: 6, "in the bar's row")
        XCTAssertLessThan(brand.frame.maxX, w.width / 2, "at its start, not its middle")
        XCTAssertFalse(app.staticTexts["a game boy & game boy advance emulator"].exists, "no brand block over the page")
        XCTAssertLessThan(head.frame.minY - settings.frame.maxY, 44, "the library's head follows the bar")
    }

    /// Settings' list: every row is one line, the longest labels too (on
    /// the narrowest phone the value beside one gives way, not the label).
    func testSettingsRowsOneLine() {
        let app = XCUIApplication()
        app.launchArguments = ["-audio.muted", "YES", "-debug-events", "-sheet", "settings"]
        app.launch()
        let row = { (label: String) in
            app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", label)).firstMatch
        }
        XCTAssertTrue(row("Display & Appearance").waitForExistence(timeout: 10), "Settings")
        sleep(1)
        snap(app, "settings-rows")
        let short = row("Controls").frame.height
        for label in ["Display & Appearance", "Game Boy Advance", "Game Boy"] {
            let r = row(label)
            print("NATIVE: Settings row '\(r.label)' \(r.frame)")
            XCTAssertTrue(r.label.hasPrefix(label), "the whole label: \(r.label)")
            XCTAssertEqual(r.frame.height, short, accuracy: 0.5, "\(label) is one line, as tall as Controls")
        }
    }

    /// Back on the home screen held sideways, the paused game's picture sits
    /// on the left and its name and buttons beside it (web ≥760px: the whole
    /// screen's width, the notch's insets too).
    func testHeroSideBySideInLandscape() {
        let app = launch(["-landscape"])
        sleep(2)
        openMenu(app)
        app.buttons["Library"].firstMatch.tap()
        let picture = app.buttons["Resume game"].firstMatch
        let resume = app.buttons["Resume"].firstMatch
        XCTAssertTrue(picture.waitForExistence(timeout: 5) && resume.waitForExistence(timeout: 5), "the paused hero")
        sleep(1)
        snap(app, "hero-landscape")
        let w = app.windows.firstMatch.frame
        print("NATIVE: window \(w.size), picture \(picture.frame), Resume \(resume.frame)")
        XCTAssertLessThan(w.height, w.width, "held sideways")
        XCTAssertLessThanOrEqual(picture.frame.maxX, resume.frame.minX, "Resume is beside the picture, not under it")
        XCTAssertLessThanOrEqual(picture.frame.maxY, w.height, "the picture fits on screen")
    }

    /// The in-game bar, held upright (portrait only), with the fps readout
    /// up (fast-forward), and whatever else DB_BAR_ARGS adds (`-drive-stub`
    /// for the sync icon; DB_GAME a tilt cart for its button; DB_MUTE the
    /// channel-mute pill): nothing overlaps and all of it is on screen.
    /// DB_TIGHT: the row with no room for a reading, where none showing is
    /// right. Prints every item's frame (NATIVE: bar …) for comparing builds.
    /// In the suite as it stands; with the knobs, on its own, from the repo:
    ///   DB_BAR_ARGS="-drive-stub http://127.0.0.1:9" DB_MUTE=1 \
    ///     node ios/e2e/native-touches.mjs <dd> [udid]
    /// (a tilt cart for its button: DB_ROMS=<path> DB_GAME=<its name>; the
    /// SE's tightest row adds DB_TIGHT=1).
    func testTopBarFits() {
        let extra = (ProcessInfo.processInfo.environment["DB_BAR_ARGS"] ?? "")
            .split(separator: " ").map(String.init)
        let env = ProcessInfo.processInfo.environment
        var app = launch(["-speed", "ff"] + extra)
        // DB_MUTE: a channel muted (never saved, so through Settings › Audio),
        // for the bar's channel-mute pill beside the readout.
        if env["DB_MUTE"] == "1" {
            app.terminate()
            app = launch(["-speed", "ff", "-sheet", "settings:audio"] + extra)
            let channels = app.buttons["Channels"].firstMatch
            XCTAssertTrue(channels.waitForExistence(timeout: 5), "Settings › Audio › Channels")
            channels.tap()
            let muteAll = app.buttons["Mute all"].firstMatch
            XCTAssertTrue(muteAll.waitForExistence(timeout: 3), "a channel group's Mute all")
            muteAll.tap()
            app.buttons.matching(NSPredicate(format: "label == 'Close'")).allElementsBoundByIndex
                .last { $0.isHittable }?.tap()
            sleep(1)
        }
        let menu = app.buttons["Menu"].firstMatch
        XCTAssertTrue(menu.waitForExistence(timeout: 10), "the bar")
        if !menu.isHittable { app.otherElements["Game screen"].firstMatch.tap(); sleep(1) }
        let bar = menu.frame
        let width = app.windows.firstMatch.frame.width
        let inBar = { (e: XCUIElement) -> Bool in
            let f = e.frame
            return f.height > 0 && f.midY > bar.minY - 4 && f.midY < bar.maxY + 4
        }
        // The buttons (the sync icon is one), left to right, and the readout.
        // Any reading, with or without its unit (an older build's bare number).
        let readout = app.staticTexts.matching(NSPredicate(format: "label MATCHES '[0-9,]+( fps)?'")).firstMatch
        _ = readout.waitForExistence(timeout: 10)
        print("NATIVE: bar text '\(readout.label)' \(readout.frame)")
        let buttons = app.buttons.allElementsBoundByIndex.filter(inBar).sorted { $0.frame.minX < $1.frame.minX }
        var last: CGRect?
        for b in buttons {
            print("NATIVE: bar button '\(b.label)' \(b.frame)")
            XCTAssertGreaterThanOrEqual(b.frame.minX, 0, "\(b.label) on screen")
            XCTAssertLessThanOrEqual(b.frame.maxX, width, "\(b.label) on screen")
            if let l = last { XCTAssertLessThanOrEqual(l.maxX, b.frame.minX + 0.5, "\(b.label) clear of the one before") }
            last = b.frame
            // The readout sits between buttons, touching none.
            XCTAssertFalse(b.frame.insetBy(dx: 0.5, dy: 0.5).intersects(readout.frame), "the readout clear of \(b.label)")
        }
        // Nothing overflows: the bar keeps its 10 pt ends (an overflowing
        // HStack spills both ways and every button moves).
        if let first = buttons.first, let end = buttons.last {
            XCTAssertEqual(first.frame.minX, 10, accuracy: 0.5, "the bar's left end")
            XCTAssertEqual(end.frame.maxX, width - 10, accuracy: 0.5, "the bar's right end")
        }
        XCTAssertTrue(readout.label.hasSuffix(" fps"), "the readout says fps: \(readout.label)")
        if ProcessInfo.processInfo.environment["DB_TIGHT"] != "1" {
            XCTAssertGreaterThan(readout.frame.width, 0, "the reading shows")
        }
        snap(app, "topbar")
    }

    /// The library head's Add pictures (web .lib-thumbs): drawn 28 pt tall,
    /// smaller than Add games (34), its touch area 44 pt (what VoiceOver
    /// and this test see as its frame), so a tap 5 pt under the drawn
    /// capsule still lands. It relies on linktest.gba never getting a
    /// picture (its screen is blank white), so the button is up until a run
    /// marks it blank (testBlankGameLeavesAddPictures, which plays it again
    /// after); this one runs first after the fresh install.
    func testAddPicturesButton() {
        let app = XCUIApplication()
        app.launchArguments = ["-audio.muted", "YES"]
        app.launch()
        // The first-run offer: with no Drive in use there is no pull to wait
        // for, so it comes once the home screen settles (2 s).
        let t0 = Date()
        let notNow = app.buttons["Not now"]
        XCTAssertTrue(notNow.waitForExistence(timeout: 8), "the first-run offer, no Drive to wait for")
        print("NATIVE: offer after \(String(format: "%.1f", Date().timeIntervalSince(t0))) s")
        if notNow.exists { notNow.tap(); sleep(1) }
        let thumbs = app.buttons["Add pictures"].firstMatch
        let add = app.buttons["Add games"].firstMatch
        XCTAssertTrue(thumbs.waitForExistence(timeout: 5) && add.exists, "the library head's two buttons")
        print("NATIVE: Add pictures \(thumbs.frame), Add games \(add.frame)")
        snap(app, "library-head")
        XCTAssertEqual(thumbs.frame.height, 44, accuracy: 0.5, "a 44 pt touch area")
        XCTAssertEqual(thumbs.frame.midY, add.frame.midY, accuracy: 1, "on Add games' line")
        XCTAssertLessThanOrEqual(thumbs.frame.maxX, add.frame.minX, "beside it, before it")
        // The drawn capsule is the middle 28 pt: 19 pt under the middle is
        // 5 pt below it.
        let under = app.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: thumbs.frame.midX, dy: thumbs.frame.midY + 19))
        under.tap()
        XCTAssertTrue(app.staticTexts["Add pictures to your library?"].waitForExistence(timeout: 3),
                      "a tap 5 pt under the capsule opens the offer")
        XCTAssertFalse(app.staticTexts["You can do this later from Add pictures, above your library."].exists,
                       "opened from the button, no pointer to the button")
        snap(app, "pictures-offer-from-button")
    }

    /// Add pictures over a library whose games are on DB_ROMS (copied in by
    /// the runner): a game whose screen stays one colour (linktest.gba's
    /// white) gets no picture and keeps its cartridge; one with a real
    /// screen gets its picture. Prints the toast (NATIVE: pictures …). Run
    /// on its own (the suite's library is linktest.gba alone), from the repo:
    ///   DB_ROMS=tests/roms/gbedge.gb \
    ///     DB_PICTURES="1 picture added — 1 blank, skipped until played" \
    ///     node ios/e2e/native-touches.mjs <dd>
    func testAddPicturesSkipsBlank() throws {
        guard let want = ProcessInfo.processInfo.environment["DB_PICTURES"] else {
            throw XCTSkip("no DB_PICTURES (the pictures the run should add)")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-audio.muted", "YES", "-sheet", "addPictures"]
        app.launch()
        XCTAssertTrue(app.staticTexts["Add pictures to your library?"].waitForExistence(timeout: 10), "the offer")
        sleep(1)
        // The sheet's, not the library head's behind it.
        let go = app.buttons.matching(NSPredicate(format: "label == 'Add pictures'")).allElementsBoundByIndex
            .last { $0.isHittable }
        XCTAssertNotNil(go, "the offer's Add pictures")
        go?.tap()
        // No longer a question while it runs (pictured if the run is still
        // going: no wait, which could outlast the toast after it).
        if app.staticTexts["Adding pictures"].exists { snap(app, "pictures-running") }
        let done = app.staticTexts.matching(NSPredicate(format: Self.runToast)).firstMatch
        XCTAssertTrue(done.waitForExistence(timeout: 60), "the run ends")
        print("NATIVE: pictures \(done.label)")
        XCTAssertEqual(done.label, want, "only the real screens are pictured")
        sleep(1)
        snap(app, "pictures-added")
    }

    /// Add pictures with a pad, and a swipe: the ring starts on the offer's
    /// Add pictures (A answers the question), A starts the run and the ring
    /// moves to Stop, and a swipe down on the sheet stops the run at once,
    /// as its x does. The run is held on "Waiting for Drive…" (a Drive that
    /// never answers: an unroutable address), which the suite's one blank
    /// game would otherwise end in well under a second.
    func testAddPicturesPadThenSwipeStops() throws {
        let app = XCUIApplication()
        app.launchArguments = ["-audio.muted", "YES", "-debug-events", "-sheet", "addPictures",
                               "-drive-stub", "http://10.255.255.1"]
        app.launch()
        let data = try XCTUnwrap(appContainer(), "the app's data container, beside the runner's")
        XCTAssertTrue(app.staticTexts["Add pictures to your library?"].waitForExistence(timeout: 10), "the offer")
        sleep(1)
        let dump = data.appendingPathComponent("tmp/padnav.txt")
        let ring = { () -> String in
            let first = ((try? String(contentsOf: dump, encoding: .utf8)) ?? "").split(separator: "\n").first
            return first.map { String($0.dropFirst("focused ".count)) } ?? ""
        }
        try? FileManager.default.removeItem(at: dump)
        // Right of the primary, the last button, is nothing: the first move
        // shows the ring where it starts.
        post("nav-right")
        usleep(400_000)
        XCTAssertEqual(ring(), "addPictures|button:Add pictures", "the ring starts on the offer's Add pictures")
        post("nav-a")
        XCTAssertTrue(app.staticTexts["Adding pictures"].waitForExistence(timeout: 5), "A starts the run")
        let toast = app.staticTexts.matching(NSPredicate(format: Self.runToast)).firstMatch
        usleep(600_000)
        if toast.exists { throw XCTSkip("the run ended before the pad and the swipe could reach it: \(toast.label)") }
        // Below Stop, the sheet's last button, is nothing: the ring stays.
        post("nav-down")
        usleep(400_000)
        XCTAssertEqual(ring(), "addPictures|button:Stop", "the ring moved to Stop")
        snap(app, "pictures-pad-stop")
        // A drag from the title to the foot of the screen (an element's own
        // swipe stays inside its bounds, too short to dismiss a sheet).
        let title = app.staticTexts["Adding pictures"].frame
        let origin = app.coordinate(withNormalizedOffset: .zero)
        let from = origin.withOffset(CGVector(dx: title.midX, dy: title.minY - 14))
        from.press(forDuration: 0.1, thenDragTo: origin.withOffset(CGVector(dx: title.midX, dy: app.frame.height - 10)))
        // The toast first: it is up 2.2 s.
        XCTAssertTrue(toast.waitForExistence(timeout: 3), "the swipe ends the run")
        print("NATIVE: swiped run \(toast.label)")
        XCTAssertEqual(toast.label, "Stopped", "a swipe before the first picture stops it")
        XCTAssertFalse(app.staticTexts["Adding pictures"].exists, "the sheet is gone")
        let log = (try? String(contentsOf: data.appendingPathComponent("tmp/addpictures.txt"), encoding: .utf8)) ?? ""
        XCTAssertTrue(log.contains("end Stopped"), "the run ended there: \(log)")
    }

    /// A game whose screen stays blank (linktest.gba's white, the suite's
    /// one game) is remembered: after a run Add pictures leaves the library
    /// head, as nothing is left a run would open, stays gone on a relaunch,
    /// and comes back once the game is played (which leaves the mark gone
    /// for the tests after this one).
    func testBlankGameLeavesAddPictures() {
        var app = XCUIApplication()
        app.launchArguments = ["-audio.muted", "YES", "-sheet", "addPictures"]
        app.launch()
        XCTAssertTrue(app.staticTexts["Add pictures to your library?"].waitForExistence(timeout: 10), "the offer")
        XCTAssertTrue(app.staticTexts["You can do this later from Add pictures, above your library."].exists,
                      "the offer (not from the button) points at the button")
        sleep(1)
        snap(app, "pictures-offer")
        let go = app.buttons.matching(NSPredicate(format: "label == 'Add pictures'")).allElementsBoundByIndex
            .last { $0.isHittable }
        XCTAssertNotNil(go, "the offer's Add pictures")
        go?.tap()
        let toast = app.staticTexts.matching(NSPredicate(format: Self.runToast)).firstMatch
        XCTAssertTrue(toast.waitForExistence(timeout: 60), "the run ends")
        print("NATIVE: blank run \(toast.label)")
        XCTAssertEqual(toast.label, "1 game stayed blank, skipped until played", "the toast says so")
        sleep(1)
        XCTAssertFalse(app.buttons["Add pictures"].exists, "nothing left that a run would open")
        snap(app, "pictures-blank-remembered")
        app.terminate()

        app = XCUIApplication()
        app.launchArguments = ["-audio.muted", "YES"]
        app.launch()
        XCTAssertTrue(app.buttons["Add games"].firstMatch.waitForExistence(timeout: 10), "home")
        sleep(3)
        XCTAssertFalse(app.buttons["Add pictures"].exists, "still gone after a relaunch, and no offer")
        app.terminate()

        // Played: the mark goes.
        app = launch()
        app.terminate()
        app = XCUIApplication()
        app.launchArguments = ["-audio.muted", "YES"]
        app.launch()
        let notNow = app.buttons["Not now"]
        if notNow.waitForExistence(timeout: 8) { notNow.tap(); sleep(1) }
        XCTAssertTrue(app.buttons["Add pictures"].firstMatch.waitForExistence(timeout: 5), "back once played")
    }

    /// A game's toasts (web 720bc7e3): under the bar, never over its buttons;
    /// held sideways, between the shoulder columns (clear of L, R and a DS's
    /// Select and Start under R), and the menu dropped from the bar there
    /// draws over them. A phone's sheet, upright, is clear of them.
    func testToastsInPlay() {
        let long = "Play by tilting your device? Your game reads the tilt sensor instead of the buttons while this is on"
        var app = launch(["-toast", long])
        let toast = app.staticTexts[long].firstMatch
        XCTAssertTrue(toast.waitForExistence(timeout: 8), "the toast")
        let menu = app.buttons["Menu"].firstMatch
        print("NATIVE: toast \(toast.frame), bar's Menu \(menu.frame)")
        XCTAssertGreaterThanOrEqual(toast.frame.minY, menu.frame.maxY, "under the bar's buttons")
        menu.tap()
        XCTAssertTrue(app.buttons["Library"].firstMatch.waitForExistence(timeout: 3), "the menu opens")
        sleep(1)
        snap(app, "toast-with-menu")
        // A menu dropped from the bar has its quick row where the toast is:
        // on top, it takes the tap. A sheet starts under the toast.
        let quickSave = app.buttons["Quick Save"].firstMatch
        if !quickSave.frame.intersects(toast.frame) {
            XCTAssertGreaterThanOrEqual(quickSave.frame.minY, toast.frame.maxY, "the sheet is under the toast")
        }
        XCTAssertTrue(quickSave.isHittable, "the open menu is never under the toast")
        app.terminate()

        app = launch(["-landscape", "-toast", long])
        let side = app.staticTexts[long].firstMatch
        XCTAssertTrue(side.waitForExistence(timeout: 8), "the toast, held sideways")
        sleep(1)
        let w = app.windows.firstMatch.frame
        print("NATIVE: sideways window \(w.size), toast \(side.frame)")
        XCTAssertLessThan(w.height, w.width, "held sideways")
        // The safe region's edges, from the bar slid in: its ends sit 10 pt
        // inside them.
        app.otherElements["Game screen"].firstMatch.tap()
        let barMenu = app.buttons["Menu"].firstMatch, mute = app.buttons["Unmute"].firstMatch
        XCTAssertTrue(barMenu.waitForExistence(timeout: 3) && mute.exists, "the bar")
        sleep(1)
        let lead = barMenu.frame.minX - 10, trail = mute.frame.maxX + 10
        print("NATIVE: sideways safe region \(lead)…\(trail), toast \(side.frame)")
        // 134: ToastStack.sidewaysClear (6 in, L/R up to 120 wide, 8 clear).
        XCTAssertGreaterThanOrEqual(side.frame.minX, lead + 134 - 0.5, "clear of L's column")
        XCTAssertLessThanOrEqual(side.frame.maxX, trail - 134 + 0.5, "clear of R's column and the rail under it")
        snap(app, "toast-sideways")
        barMenu.tap()
        // The quick row's last button: the toast starts past its first.
        let slow = app.buttons["Slow Motion"].firstMatch
        XCTAssertTrue(slow.waitForExistence(timeout: 3), "the menu opens")
        sleep(1)
        snap(app, "toast-under-menu")
        print("NATIVE: sideways toast \(side.frame), the menu's Slow \(slow.frame)")
        XCTAssertTrue(slow.frame.intersects(side.frame), "the quick row under the toast's place")
        XCTAssertTrue(slow.isHittable, "the open menu draws over the toast")
    }

    /// One armed look in every theme (web :root .armed): the game menu's
    /// Delete, armed, pictured per theme (Theme.swift dangerFill). Settings'
    /// Reset All Settings asks with the system's confirmation instead
    /// (docs/dev/settings-design.md), pictured per theme too.
    func testArmedLookPerTheme() {
        // -theme is saved: the default back for the tests after this one.
        addTeardownBlock { [self] in launch(["-theme", "night", "-sheet", "tile"]).terminate() }
        func armed(_ app: XCUIApplication, _ question: String) -> XCUIElement {
            app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", question)).firstMatch
        }
        for theme in ["night", "light", "indigo", "famicom"] {
            let app = launch(["-theme", theme, "-sheet", "tile"])
            let delete = app.buttons["Delete"].firstMatch
            XCTAssertTrue(delete.waitForExistence(timeout: 5), "\(theme): the game's menu")
            delete.tap()
            XCTAssertTrue(armed(app, "Delete this game?").waitForExistence(timeout: 2),
                          "\(theme): Delete armed")
            snap(app, "armed-menu-\(theme)")
            app.terminate()
            let again = launch(["-theme", theme, "-sheet", "settings:general"])
            let reset = again.buttons["Reset All Settings"].firstMatch
            XCTAssertTrue(reset.waitForExistence(timeout: 5), "\(theme): Settings › General")
            for _ in 0..<5 where !reset.isHittable { again.swipeUp() }
            XCTAssertTrue(reset.isHittable, "\(theme): scrolled to Reset All Settings")
            reset.tap()
            XCTAssertTrue(again.staticTexts["Reset all settings?"].waitForExistence(timeout: 2),
                          "\(theme): Reset All Settings asks first")
            snap(again, "confirm-reset-\(theme)")
            again.terminate()
        }
    }

    /// Sign out everywhere (a fake Drive account, `-drive-stub` at a closed
    /// port: signed in, nothing syncs): Settings › Google Drive asks with the
    /// system's confirmation; the account popover's arms in place, the fill
    /// bleeding past the text and nothing moving.
    func testSignOutEverywhereArmed() {
        let app = XCUIApplication()
        app.launchArguments = ["-audio.muted", "YES", "-drive-stub", "http://127.0.0.1:9",
                               "-sheet", "settings:drive"]
        app.launch()
        let out = app.buttons["Sign Out Everywhere"].firstMatch
        XCTAssertTrue(out.waitForExistence(timeout: 10), "Settings › Google Drive: signed in")
        XCTAssertTrue(app.staticTexts["player@example.com"].exists, "the account")
        snap(app, "signout-settings")
        out.tap()
        XCTAssertTrue(app.staticTexts["Sign out everywhere?"].waitForExistence(timeout: 2), "asks first")
        snap(app, "signout-settings-confirm")
        app.terminate()

        app.launchArguments = ["-audio.muted", "YES", "-drive-stub", "http://127.0.0.1:9"]
        app.launch()
        // The first-run offer to add pictures, once the boot pull is done.
        let notNow = app.buttons["Not now"]
        if notNow.waitForExistence(timeout: 10) { notNow.tap(); sleep(1) }
        let account = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Google Drive:'")).firstMatch
        XCTAssertTrue(account.waitForExistence(timeout: 5), "the account button")
        print("NATIVE: account \(account.label) \(account.frame)")
        snap(app, "signout-home")
        account.tap()
        sleep(1)
        let pop = app.buttons["Sign out everywhere"].firstMatch
        XCTAssertTrue(pop.waitForExistence(timeout: 3), "the account popover")
        let sync = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Sync'")).firstMatch
        let popBefore = pop.frame
        print("NATIVE: popover unarmed \(popBefore), sync \(sync.frame)")
        snap(app, "signout-popover")
        pop.tap()
        let popArmed = app.buttons["Sign out everywhere?"].firstMatch
        XCTAssertTrue(popArmed.waitForExistence(timeout: 2), "armed in the popover")
        print("NATIVE: popover armed \(popArmed.frame)")
        XCTAssertEqual(popArmed.frame.minY, popBefore.minY, accuracy: 0.5, "the row does not move")
        XCTAssertEqual(popArmed.frame.height, popBefore.height, accuracy: 0.5, "still one line")
        XCTAssertEqual(popArmed.frame.maxX, popBefore.maxX, accuracy: 0.5, "its right edge stays")
        snap(app, "signout-popover-armed")
        app.terminate()
    }

    /// Held sideways, the game's menu scrolls under its head, and the
    /// head's × stays and closes it.
    func testGameMenuCloseHeldSideways() {
        let app = launch(["-landscape"])
        sleep(2)
        openMenu(app)
        app.buttons["Library"].firstMatch.tap()
        let more = app.buttons["More for this game"].firstMatch
        XCTAssertTrue(more.waitForExistence(timeout: 5), "the paused hero's ⋯")
        more.tap()
        let states = app.buttons["Save States"].firstMatch
        XCTAssertTrue(states.waitForExistence(timeout: 3), "the menu, Play group and all")
        sleep(1)
        // Down to Delete: the rows scroll under the head, the × stays.
        let delete = app.buttons["Delete"].firstMatch
        for _ in 0..<3 where !delete.isHittable { states.swipeUp(); usleep(500_000) }
        XCTAssertTrue(delete.isHittable, "scrolled to Delete")
        let closeX = { app.buttons.matching(NSPredicate(format: "label == 'Close'")).allElementsBoundByIndex
            .last { $0.isHittable } }
        let x = closeX()
        print("NATIVE: sideways menu scrolled, Delete \(delete.frame), × \(x?.frame ?? .zero)")
        snap(app, "game-menu-sideways-scrolled")
        XCTAssertNotNil(x, "the × still there")
        if let x { XCTAssertLessThan(x.frame.maxY, delete.frame.minY, "above the rows, in the head") }
        x?.tap()
        XCTAssertTrue(delete.waitForNonExistence(timeout: 3), "and it closes the menu")
    }

    /// One menu per game (web openTileMenu): the paused hero's ⋯ opens the
    /// game's menu with its Play group above the file items; Delete arms on
    /// one tap and disarms after 3.5 s; a Play row opens its sheet; closed,
    /// the same ⋯ has no Play group.
    func testOneMenuPerGame() {
        let app = launch()
        sleep(2)
        openMenu(app)
        app.buttons["Library"].firstMatch.tap()
        let more = app.buttons["More for this game"].firstMatch
        XCTAssertTrue(more.waitForExistence(timeout: 5), "the paused hero's ⋯")
        more.tap()
        // Title Case, as the game's own menu words them.
        let states = app.buttons["Save States"].firstMatch
        XCTAssertTrue(states.waitForExistence(timeout: 3), "Play: Save States")
        for label in ["Manage Saves", "Link Cable", "Cheats", "Report a Bug", "Save Center", "Rename",
                      "Export…", "Reset Save Data", "Delete"] {
            XCTAssertTrue(app.buttons[label].firstMatch.exists, "\(label) is in the menu")
        }
        XCTAssertTrue(app.staticTexts["PLAY"].exists && app.staticTexts["GAME"].exists, "the two groups' headings")
        snap(app, "game-menu-paused")
        let delete = app.buttons["Delete"].firstMatch
        XCTAssertTrue(delete.isHittable, "Delete fits on screen")
        delete.tap()
        let armed = app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@",
                                                     "Delete this game?")).firstMatch
        XCTAssertTrue(armed.waitForExistence(timeout: 2), "one tap arms Delete")
        XCTAssertTrue(armed.label.contains("Closes the game; the ROM and its save data go"),
                      "the line under it says what goes: \(armed.label)")
        snap(app, "game-menu-armed")
        XCTAssertTrue(delete.waitForExistence(timeout: 5), "and it disarms")
        XCTAssertFalse(armed.exists, "its question gone")
        states.tap()
        // The menu's row has the sheet's title now: the row goes first.
        XCTAssertTrue(states.waitForNonExistence(timeout: 3), "the menu gives way")
        XCTAssertTrue(app.staticTexts["Save States"].firstMatch.waitForExistence(timeout: 3), "Save States opens its sheet")
        sleep(1)
        // The sheet's Close, not the hero's under it.
        app.buttons.matching(NSPredicate(format: "label == 'Close'")).allElementsBoundByIndex
            .last { $0.isHittable }?.tap()
        sleep(1)
        XCTAssertFalse(app.staticTexts["Save States"].exists, "the sheet closed")
        let close = app.buttons["Close"].firstMatch
        XCTAssertTrue(close.waitForExistence(timeout: 3), "the hero's Close")
        close.tap()
        sleep(1)
        more.tap()
        XCTAssertTrue(app.buttons["Rename"].firstMatch.waitForExistence(timeout: 3), "closed: the game's menu")
        XCTAssertFalse(app.buttons["Save States"].exists, "closed: no Play group")
        XCTAssertFalse(app.staticTexts["PLAY"].exists, "nor its heading")
        snap(app, "game-menu-closed")
        // Its own × closes it (held sideways it has no grabber or scrim).
        let x = app.buttons.matching(NSPredicate(format: "label == 'Close'")).allElementsBoundByIndex
            .last { $0.isHittable }
        XCTAssertNotNil(x, "the menu's ×")
        x?.tap()
        XCTAssertTrue(app.buttons["Rename"].firstMatch.waitForNonExistence(timeout: 3), "the × closes the menu")
    }

    /// The iPhone Duo folded, upright: the bar folds away, the stage takes
    /// the top edge, and a tap on the picture brings the bar down. Skipped
    /// on any other simulator.
    func testFoldedDuoPicture() throws {
        let model = ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] ?? ""
        try XCTSkipUnless(model == "iPhone19,4", "the iPhone Duo's cover screen only (this is \(model))")
        let app = launch()
        sleep(1)
        let w = app.windows.firstMatch.frame
        try XCTSkipIf(w.width > 466, "folded only (this is the inner screen)")
        let picture = app.otherElements["Game screen"].firstMatch
        let menu = app.buttons["Menu"].firstMatch
        print("NATIVE: Duo window \(w.size), picture \(picture.frame), Menu \(menu.frame)")
        XCTAssertLessThan(w.width, w.height, "held upright")
        XCTAssertLessThan(menu.frame.maxY, 1, "the bar is folded off the top")
        // Where the picture sits (clear of the column) is in the snapshot:
        // the accessibility element is the stage, not the picture.
        XCTAssertEqual(picture.frame.minY, 0, "the stage starts at the top edge")
        snap(app, "duo-folded")
        picture.tap()
        XCTAssertTrue(menu.waitForExistence(timeout: 2), "a tap on the picture")
        until("brings the bar down") { menu.frame.minY >= 0 && menu.isHittable }
    }

    /// The same with "Full width, smaller buttons": the bar stays, the
    /// controls take the DS cluster's measures. Skipped elsewhere.
    func testFoldedDuoFullWidth() throws {
        let model = ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] ?? ""
        try XCTSkipUnless(model == "iPhone19,4", "the iPhone Duo's cover screen only (this is \(model))")
        let app = launch(["-video.uprightPicture", "full"])
        sleep(1)
        try XCTSkipIf(app.windows.firstMatch.frame.width > 466, "folded only (this is the inner screen)")
        let menu = app.buttons["Menu"].firstMatch
        print("NATIVE: Duo full width, Menu \(menu.frame)")
        XCTAssertTrue(menu.isHittable, "the bar stays")
        snap(app, "duo-full-width")
        menu.tap()
        until("the menu opens from it") { menuOpen }
    }

    /// The iPhone Duo unfolded, upright: flat, the bar stays over a picture
    /// the screen's width; half-folded (the hinge partly open, forced here
    /// by -half-folded), the bar folds and the stage ends above the crease
    /// (the screen's middle). Skipped anywhere but the Duo's inner screen.
    func testUnfoldedDuo() throws {
        let model = ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] ?? ""
        try XCTSkipUnless(model == "iPhone19,4", "the iPhone Duo only (this is \(model))")
        var app = launch(["-no-hinge", "-portrait"])
        sleep(2)
        var w = app.windows.firstMatch.frame
        try XCTSkipIf(w.width <= 466 || w.width > w.height, "the inner screen upright only (\(w.size))")
        XCTAssertTrue(app.buttons["Menu"].firstMatch.isHittable, "flat: the bar stays")
        snap(app, "duo-unfolded-flat")
        app.terminate()
        app = launch(["-half-folded", "-portrait"])
        sleep(2)
        w = app.windows.firstMatch.frame
        let stage = app.otherElements["Game screen"].firstMatch.frame
        print("NATIVE: half-folded window \(w.size), stage \(stage)")
        XCTAssertFalse(app.buttons["Menu"].firstMatch.isHittable, "half-folded: the bar folds")
        XCTAssertLessThanOrEqual(stage.maxY, w.height / 2, "the picture stays above the crease")
        snap(app, "duo-half-folded")
    }

    func testSwitchesAreSwitches() {
        let app = launch(["-sheet", "settings:controls"])
        let haptics = app.switches["Haptic feedback"].firstMatch
        XCTAssertTrue(haptics.waitForExistence(timeout: 10), "Haptic feedback is a switch to accessibility")
        let before = haptics.value as? String
        // The switch at the row's end; as in iOS Settings, the label doesn't flip it.
        let knob = haptics.coordinate(withNormalizedOffset: CGVector(dx: 0.94, dy: 0.5))
        knob.tap()
        var after = haptics.value as? String
        for _ in 0..<20 where after == before { usleep(100_000); after = haptics.value as? String }
        print("NATIVE: Haptic feedback switch \(before ?? "?") -> \(after ?? "?")")
        XCTAssertNotEqual(before, after, "a tap flips it")
        knob.tap()
        snap(app, "settings-controls")
    }

    /// Settings › Game Boy Advance with no BIOS file (the suite has none) and
    /// Your BIOS and the intro stored: the rows show what the core will do,
    /// the built-in calls and no intro, disabled.
    func testGbaWithNoBiosShowsHle() {
        let app = launch(["-gbaBiosMode", "1", "-gbaRunBios", "YES", "-sheet", "settings:gba"])
        let intro = app.switches["Play BIOS intro"].firstMatch
        XCTAssertTrue(intro.waitForExistence(timeout: 10), "Settings › Game Boy Advance")
        XCTAssertTrue(app.staticTexts["None"].exists, "the suite has no GBA BIOS file")
        XCTAssertEqual(intro.value as? String, "0", "no BIOS: the intro shows off")
        XCTAssertFalse(intro.isEnabled, "and can't be turned on")
        let check = { (name: String) in app.buttons[name].firstMatch }
        XCTAssertTrue(check("Built-in").isSelected, "no BIOS: Built-in shows selected")
        XCTAssertFalse(check("Your BIOS").isSelected, "the stored Your BIOS does not")
        XCTAssertFalse(check("Built-in").isEnabled, "the calls can't be changed")
        snap(app, "settings-gba-no-bios")
    }

    /// A BIOS file row is a menu: Choose File… alone while nothing is set
    /// ("None"), Remove beside it once a file is there; with the pad, Y on the
    /// row removes the file and the ring stays on the row. The file is a dummy
    /// GBC boot ROM this test puts in the app's container and takes away
    /// again whatever happens.
    func testBiosRemoveOffWhileNotSet() throws {
        var app = launch(["-sheet", "settings:gb"])
        let data = try XCTUnwrap(appContainer(), "the app's data container, beside the runner's")
        let fm = FileManager.default
        let (rom, name) = Self.dummyBootROM(in: data)
        defer { clearDummyBootROM() }
        let rowButton = { app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'GBC boot ROM'")).firstMatch }
        XCTAssertTrue(rowButton().waitForExistence(timeout: 10), "Settings › Game Boy's boot ROM row")
        XCTAssertTrue(app.staticTexts["None"].exists, "no boot ROM")
        rowButton().tap()
        XCTAssertTrue(app.buttons["Choose File…"].waitForExistence(timeout: 3), "the row's menu")
        XCTAssertFalse(app.buttons["Remove"].exists, "nothing set: no Remove")
        snap(app, "bios-menu-none")
        app.terminate()

        func putFile() throws {
            try fm.createDirectory(at: rom.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data(count: 2304).write(to: rom)
            try Self.dummyName.write(to: name, atomically: true, encoding: .utf8)
        }
        try putFile()
        app = launch(["-sheet", "settings:gb"])
        XCTAssertTrue(app.staticTexts[Self.dummyName].waitForExistence(timeout: 10), "the file shows")
        rowButton().tap()
        let remove = app.buttons["Remove"].firstMatch
        XCTAssertTrue(remove.waitForExistence(timeout: 3), "a file set: Remove in the menu")
        snap(app, "bios-menu-file")
        remove.tap()
        XCTAssertTrue(app.staticTexts["None"].waitForExistence(timeout: 3), "Remove takes the file away")
        XCTAssertFalse(fm.fileExists(atPath: rom.path), "the file is gone")
        app.terminate()

        // The pad, down to the row (PadNav's DEBUG dump says where the ring is), then Y.
        try putFile()
        app = launch(["-sheet", "settings:gb"])
        XCTAssertTrue(app.staticTexts[Self.dummyName].waitForExistence(timeout: 10), "the file shows")
        let dump = data.appendingPathComponent("tmp/padnav.txt")
        let ring = { () -> String in
            let first = ((try? String(contentsOf: dump, encoding: .utf8)) ?? "").split(separator: "\n").first
            return first.map { String($0.dropFirst("focused ".count)) } ?? ""
        }
        let row = "settings|file:GBC boot ROM"
        try? fm.removeItem(at: dump)
        for _ in 0..<40 where ring() != row { post("nav-down"); usleep(300_000) }
        XCTAssertEqual(ring(), row, "the pad reaches the boot ROM row")
        post("nav-y")
        XCTAssertTrue(app.staticTexts["None"].waitForExistence(timeout: 3), "Y on the row takes the file away")
        XCTAssertFalse(fm.fileExists(atPath: rom.path), "the file is gone")
        post("nav-left")
        usleep(300_000)
        XCTAssertEqual(ring(), row, "the ring stays on the row")
        snap(app, "bios-remove-pad")
    }

    /// The custom palette's Reset (a Supporter extra) is off at the default
    /// shades and on once they differ; A on it with the pad puts the defaults
    /// back and steps the ring up to Custom as it greys.
    func testGbPaletteResetOffAtDefaults() throws {
        var app = launch(["-supporter", "on", "-gb-palette.mode", "custom",
                          "-gb-palette.custom", "(16249855, 13021439, 10645455, 3810403)",
                          "-sheet", "settings:gb"])
        let data = try XCTUnwrap(appContainer(), "the app's data container, beside the runner's")
        var reset = app.buttons["Reset the custom shades"].firstMatch
        XCTAssertTrue(reset.waitForExistence(timeout: 10), "Settings › Game Boy's custom shades")
        XCTAssertFalse(reset.isEnabled, "the default shades: Reset is off")
        app.terminate()

        app = launch(["-supporter", "on", "-gb-palette.mode", "custom",
                      // XML: an old-style plist's numbers arrive as strings, which Settings drops.
                      "-gb-palette.custom",
                      "<array><integer>16777215</integer><integer>11184810</integer><integer>5592405</integer><integer>0</integer></array>",
                      "-sheet", "settings:gb"])
        reset = app.buttons["Reset the custom shades"].firstMatch
        XCTAssertTrue(reset.waitForExistence(timeout: 10), "the custom shades")
        XCTAssertTrue(reset.isEnabled, "other shades: Reset is on")
        snap(app, "gb-palette-reset-on")

        let dump = data.appendingPathComponent("tmp/padnav.txt")
        let ring = { () -> String in
            let first = ((try? String(contentsOf: dump, encoding: .utf8)) ?? "").split(separator: "\n").first
            return first.map { String($0.dropFirst("focused ".count)) } ?? ""
        }
        try? FileManager.default.removeItem(at: dump)
        for _ in 0..<40 where ring() != "settings|wells:reset" { post("nav-down"); usleep(300_000) }
        XCTAssertEqual(ring(), "settings|wells:reset", "the pad reaches Reset")
        post("nav-a")
        usleep(500_000)
        XCTAssertFalse(reset.isEnabled, "A on Reset puts the default shades back, and Reset goes off")
        // Left of Custom is nothing: the ring stays put, where a ring left on
        // the greyed Reset would start again at the top.
        post("nav-left")
        usleep(300_000)
        XCTAssertEqual(ring(), "settings|check:Custom", "the ring stepped up to Custom")
        snap(app, "gb-palette-reset-off")
    }

    /// Run-ahead's chips read "1", "2", "3": VoiceOver hears "1 frame",
    /// "2 frames", "3 frames" (web aria-label), and a tap selects one.
    func testShortChipsSpeakTheirNames() {
        // Off at the start whatever an earlier run left.
        let app = launch(["-runahead", "0", "-sheet", "settings:play"])
        let one = app.buttons["1 frame"].firstMatch
        XCTAssertTrue(one.waitForExistence(timeout: 10), "Run-ahead's 1 chip is \"1 frame\"")
        XCTAssertTrue(app.buttons["3 frames"].exists, "Run-ahead's 3 chip is \"3 frames\"")
        XCTAssertFalse(one.isSelected, "run-ahead starts off")
        one.tap()
        XCTAssertTrue(one.isSelected, "a tap selects it")
        app.buttons["Off"].firstMatch.tap()
        XCTAssertFalse(one.isSelected, "Off again")
    }

    /// Signed in to a fake Drive (`-drive-stub`, DB_DRIVE): a pull down on
    /// the home screen runs a sync. The fake's request log, read by the
    /// runner, has to show requests after the printed pull time.
    func testPullToRefresh() throws {
        guard let stub = ProcessInfo.processInfo.environment["DB_DRIVE"] else {
            throw XCTSkip("no fake Drive (DB_DRIVE)")
        }
        let app = XCUIApplication()
        app.launchArguments = ["-audio.muted", "YES", "-drive-stub", stub]
        app.launch()
        sleep(12)  // the boot sync, done
        // The first-run offer to add pictures, if it came up.
        let notNow = app.buttons["Not now"]
        if notNow.exists { notNow.tap(); sleep(2) }
        snap(app, "home-before-pull")
        let top = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3))
        let down = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.8))
        print("NATIVE: pull at \(Int(Date().timeIntervalSince1970 * 1000))")
        top.press(forDuration: 0.05, thenDragTo: down)
        usleep(400_000)
        snap(app, "home-pulled")
        sleep(5)
    }

    func testTintedCursor() {
        let app = launch(["-sheet", "link"])
        let field = app.textFields.firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 10), "the link code field")
        field.tap()
        sleep(1)
        snap(app, "link-field-cursor")
    }
}
