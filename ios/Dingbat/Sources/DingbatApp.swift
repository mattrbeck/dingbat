import SwiftUI

@main
struct DingbatApp: App {
    @StateObject private var model = AppModel.shared
    @StateObject private var settings = Settings.shared
    @StateObject private var session = GameSession.shared
    @StateObject private var library = RomLibrary.shared

    init() {
        // Builds 10 and 11 kept a choice of core here; nothing reads it now.
        UserDefaults.standard.removeObject(forKey: "coreRust")
        // Before anything opens a game: a run that ended unseen is counted.
        CrashWatch.noteCrashedRun()
        // A link session the last run never ended (the app was killed): its
        // friend may still be redialing; leave the goodbye now.
        NetLink.byeOnRelaunch()
        #if DEBUG
        StallLog.startIfAsked()
        DebugEvents.startIfAsked()
        #endif
        // Before the first frame: the home page starts ready to rise in.
        _ = LaunchIntro.shared
        dingbat_init()
        Settings.shared.apply()
        DispatchQueue.global(qos: .utility).async { LinkHeldRoms.expire() }
        Supporter.installLifecycle()
        Peripherals.shared.install()
        Task { @MainActor in
            await RomLibrary.shared.removeInstalledDemo()
            await DriveSync.shared.resumeOnBoot()
        }
    }

    /// Dev hook: `simctl launch booted com.mattrb.dingbat -autoplay [name]`
    /// jumps straight into the named (or first) library ROM, so headless
    /// tooling can exercise the play screen without synthesizing taps.
    ///
    /// More hooks for screenshots, applied in order after it:
    ///   -landscape            rotate to landscape
    ///   -theme <name>         app theme (saved, as a pick in Settings is)
    ///   -home                 the menu's Library (the paused hero)
    ///   -menu                 open the in-game menu
    ///   -sheet <id>           open a sheet: settings[:section], states,
    ///                         saves, rewind, cheats, prints, report,
    ///                         tile (first game's menu), rename, export,
    ///                         supporter
    ///   -supporter on|off     (DEBUG) pretend the unlock is or isn't bought
    private func autoplay() {
        let args = ProcessInfo.processInfo.arguments
        func value(_ flag: String) -> String? {
            guard let i = args.firstIndex(of: flag), i + 1 < args.count,
                  !args[i + 1].hasPrefix("-") else { return nil }
            return args[i + 1]
        }
        let model = AppModel.shared
        let entries = RomLibrary.shared.entries
        if args.contains("-autoplay") {
            let name = value("-autoplay")
            // A game a first Drive pull is bringing is waited for (10 s).
            // `-resume` opens it as the hero's Resume does.
            func attempt(_ left: Int) {
                let all = RomLibrary.shared.entries
                if let e = all.first(where: { $0.name == name || $0.fileName == name }) ?? (name == nil ? all.first : nil) {
                    // `-tap`: as a tap on the game (a crash streak asks first).
                    // `-from tile|hero`: the tap came from that picture (its
                    // flight plays; give the home screen a moment first).
                    if let from = value("-from"), left == 20 {
                        let key = from == "hero" ? "hero" : "tile:" + e.id
                        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
                            Flights.shared.source(key, e)
                            if from == "hero" && model.session.game == e { model.resumeFromHero() }
                            else { model.tapGame(e, resume: args.contains("-resume")) }
                        }
                    } else if args.contains("-2p-start") {
                        model.launchTwoPlayer(e)
                    } else if let n = value("-resume-moment").flatMap(Int.init), Checkpoints.moments(e).indices.contains(n) {
                        model.resumeMoment(e, Checkpoints.moments(e)[n])
                    } else if args.contains("-tap") { model.tapGame(e, resume: args.contains("-resume")) }
                    else { model.launch(e, resume: args.contains("-resume")) }
                    // `-home-after N`: Library N seconds into the game
                    // (its session is taken), counted from the game opening
                    // (a Drive-only game downloads first).
                    if let h = value("-home-after").flatMap(Double.init) {
                        func whenRunning(_ tries: Int) {
                            if model.screen == .play && model.session.game != nil {
                                DispatchQueue.main.asyncAfter(deadline: .now() + h) {
                                    model.showMainMenu()
                                    // `-back-after M`: the hero's Resume M
                                    // seconds later (its flight back).
                                    if let b = value("-back-after").flatMap(Double.init) {
                                        DispatchQueue.main.asyncAfter(deadline: .now() + b) {
                                            Flights.shared.source("hero", e)
                                            model.resumeFromHero()
                                        }
                                    }
                                }
                            } else if tries > 0 {
                                DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { whenRunning(tries - 1) }
                            }
                        }
                        whenRunning(120)
                    }
                    // `-clip-after N`: Clip that! of everything so far, N
                    // seconds into the game (a headless check of the export).
                    // `-record-for N`: Record from the start for N seconds.
                    if let r = value("-record-for").flatMap(Double.init) {
                        DispatchQueue.main.asyncAfter(deadline: .now() + 2) {
                            ClipExporter.shared.toggleRecording()
                            DispatchQueue.main.asyncAfter(deadline: .now() + r) { ClipExporter.shared.stopRecording() }
                        }
                    }
                    #if DEBUG
                    // `-load-state FILE`: that state (in Documents) goes in
                    // once the game runs, before any `-link` (ios/e2e/trade.mjs).
                    if let st = value("-load-state") {
                        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
                            let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
                            if let d = try? Data(contentsOf: docs.appendingPathComponent(st)),
                               let why = model.session.apply(state: d, keepRewind: false) {
                                NSLog("load-state: %@", why)
                            }
                        }
                    }
                    // `-latency-test N`: N timed presses (GameSession).
                    if let n = value("-latency-test").flatMap(Int.init) {
                        DispatchQueue.main.asyncAfter(deadline: .now() + 3) { model.session.startLatencyTest(n) }
                    }
                    #endif
                    // `-speed 2x|slow|ff`: that speed once the game runs.
                    if let sp = value("-speed") {
                        DispatchQueue.main.asyncAfter(deadline: .now() + 2) {
                            model.session.setSpeed(sp == "2x" ? .double : sp == "slow" ? .slow : sp == "ff" ? .fastForward : .normal)
                        }
                    }
                    // `-link CODE`: Link Cable with that code once the game
                    // runs (DEBUG `-signal ws://host:8790` picks the server).
                    // `-link-manual`: the manual code exchange (codes through
                    // files in tmp/, see NetLink.debugManual).
                    #if DEBUG
                    if args.contains("-link-manual") {
                        DispatchQueue.main.asyncAfter(deadline: .now() + 2) { NetLink.shared.debugManual() }
                    }
                    if args.contains("-link-cmd") { model.session.startLinkCommands() }
                    #endif
                    if let code = value("-link") {
                        DispatchQueue.main.asyncAfter(deadline: .now() + 2) {
                            NetLink.shared.openSheet()
                            NetLink.shared.connectTapped(code: code)
                        }
                    }
                    if let c = value("-clip-after").flatMap(Double.init) {
                        DispatchQueue.main.asyncAfter(deadline: .now() + c) {
                            ClipExporter.shared.exportClip(startAgo: 3600, endAgo: 0, slug: "clipcheck", label: "Everything")
                        }
                    }
                } else if left > 0 {
                    DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { attempt(left - 1) }
                }
            }
            attempt(20)
        }
        if args.contains("-landscape"),
           let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene {
            scene.requestGeometryUpdate(.iOS(interfaceOrientations: .landscapeRight))
        }
        // `-portrait`: upright, for a screen that opens sideways (the iPhone
        // Duo unfolded).
        if args.contains("-portrait"),
           let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene {
            scene.requestGeometryUpdate(.iOS(interfaceOrientations: .portrait))
        }
        if let t = value("-theme"), let theme = ThemeName(rawValue: t) {
            Settings.shared.theme = theme
        }
        #if DEBUG
        // `-probe-cutout`: what the system says about the notch / Dynamic
        // Island on this model, to tmp/cutout.txt (the table in
        // PhoneCutout.swift is built from these; the shipped app never asks).
        if args.contains("-probe-cutout") {
            DispatchQueue.main.asyncAfter(deadline: .now() + 2) {
                let screen = UIScreen.main
                var line = "model \(PhoneCutout.modelIdentifier) bounds \(screen.bounds.size) scale \(screen.scale)"
                if let w = (UIApplication.shared.connectedScenes.first as? UIWindowScene)?.windows.first {
                    line += " safe \(w.safeAreaInsets)"
                }
                for key in ["_exclusionArea", "_displayCornerRadius", "_peripheryInsets", "_sensorRegion"]
                    where screen.responds(to: NSSelectorFromString(key)) {
                    line += " \(key) \(String(describing: screen.value(forKey: key) ?? "nil"))"
                }
                try? (line + "\n").write(to: URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("cutout.txt"),
                                         atomically: true, encoding: .utf8)
            }
        }
        // `-game-action rename:Game.gb:New` or `delete:Game.gb`.
        if let act = value("-game-action")?.components(separatedBy: ":"), act.count > 1,
           let e = entries.first(where: { $0.fileName == act[1] }) {
            if act[0] == "delete" { HomeActions.delete(e) }
            else if act.count > 2 { HomeActions.rename(e, to: act[2]) }
        }
        // `-add-files DIR`: every file in Documents/DIR, as picked together
        // in Add games (one file: added and opened).
        if let dir = value("-add-files") {
            let at = RomLibrary.docs.appendingPathComponent(dir, isDirectory: true)
            let files = (try? FileManager.default.contentsOfDirectory(at: at, includingPropertiesForKeys: nil)) ?? []
            DispatchQueue.main.asyncAfter(deadline: .now() + 2) {
                model.addPicked(files.sorted { $0.lastPathComponent < $1.lastPathComponent })
            }
        }
        // `-toast TEXT`: that toast 3 s in, held a minute (where a long one
        // lands over a game: ios/e2e/uitest NativeTouchesUITests).
        if let t = value("-toast") {
            DispatchQueue.main.asyncAfter(deadline: .now() + 3) { model.toast(t, duration: 60) }
        }
        if let keys = value("-keys") {
            for (i, name) in keys.split(separator: " ").enumerated() {
                DispatchQueue.main.asyncAfter(deadline: .now() + 3 + Double(i) * 0.6) {
                    Keyboard.shared.debugTap(String(name))
                }
            }
        }
        // DS: `-nds-layout auto|stack|side|focus|single` and `-nds-swap`
        // (saved, as a pick is), `-topbar-open` (the folded bar brought
        // down, as a tap on the picture does), `-nds-panel` (the Screens
        // panel), `-nds-lid` (closed), `-nds-touch X,Y[,seconds held]` (the
        // stylus self-test: the bottom screen's pixel aimed through the
        // layout and sent through the finger's mapping, `-nds-touch-after S`
        // seconds in, default 6), `-nds-hd 1|2|3|4` (3D resolution, saved),
        // `-nds-gpu 1|0|auto` (3D drawn by, saved: NdsState.gpu).
        if let l = value("-nds-layout").flatMap(NdsUtil.Arrangement.init(rawValue:)) { NdsState.shared.arrangement = l }
        if args.contains("-nds-swap") { NdsState.shared.swap = true }
        if let g = value("-nds-gap").flatMap(NdsUtil.Gap.init(rawValue:)) { NdsState.shared.gap = g }
        if let r = value("-nds-rot").flatMap(Int.init) { NdsState.shared.rot = r }
        if let k = value("-nds-hd").flatMap(Int.init), NdsState.hdScales.contains(k) { NdsState.shared.hd = k }
        if let g = value("-nds-gpu") { NdsState.shared.gpu = g == "1" ? .gpu : g == "0" ? .cpu : .auto }
        DispatchQueue.main.asyncAfter(deadline: .now() + 3) {
            if args.contains("-topbar-open") { model.topbarOpen = true }
            if args.contains("-nds-panel") { NdsState.shared.panelOpen = true }
            if args.contains("-nds-lid") { NdsState.shared.setLid(true) }
        }
        if let t = value("-nds-touch") {
            let n = t.split(separator: ",").compactMap { Double($0) }
            let after = value("-nds-touch-after").flatMap(Double.init) ?? 6
            if n.count >= 2 {
                DispatchQueue.main.asyncAfter(deadline: .now() + after) {
                    NdsStylusView.current?.selfTest(Int(n[0]), Int(n[1]), hold: n.count > 2 ? n[2] : 1)
                }
            }
        }
        if let script = value("-pad") {
            for (i, name) in script.split(separator: " ").enumerated() {
                DispatchQueue.main.asyncAfter(deadline: .now() + 2.5 + Double(i) * 0.6) {
                    Controllers.shared.debugPress(String(name))
                }
            }
        }
        #endif
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.0) {
            if args.contains("-home") { model.showMainMenu() }
            if args.contains("-menu") { model.openMenu(paused: true) }
            if let s = value("-sheet") {
                let parts = s.split(separator: ":").map(String.init)
                switch parts[0] {
                case "settings": model.openSheet(.settings(section: parts.count > 1 ? parts[1] : nil))
                case "states": model.openSheet(.states)
                case "saves": model.openSheet(.saves)
                case "rewind": model.openSheet(.rewind)
                case "cheats": model.openSheet(.cheats)
                case "prints": model.openSheet(.prints)
                case "report": model.openSheet(.report)
                case "clip": model.openSheet(.clip)
                case "addPictures": model.openSheet(.addPictures)
                case "supporter":
                    if parts.count > 1, let p = Supporter.Perk.allCases.first(where: { "\($0)" == parts[1] }) {
                        Supporter.shared.startOn(p)
                    }
                    model.openSheet(.supporter)
                case "moments": if let e = entries.first { model.openSheet(.moments(e, crash: CrashWatch.streak(e.fileName) >= CrashWatch.askStreak)) }
                case "link": NetLink.shared.openSheet()
                #if DEBUG
                case "link-transfer": NetLink.shared.debugTransferScene(peerCrown: parts.count > 1 && parts[1] == "crown")
                #endif
                case "tile": if let e = entries.first { model.openSheet(.tileMenu(e)) }
                case "rename": if let e = entries.first { model.openSheet(.rename(e)) }
                case "export": if let e = entries.first(where: { $0.fileName == value("-autoplay") }) ?? entries.first { model.openSheet(.export(e)) }
                default: break
                }
            }
        }
    }

    var body: some Scene {
        WindowGroup {
            RootView()
                .environmentObject(model)
                .environmentObject(settings)
                .environmentObject(session)
                .environmentObject(library)
                .environment(\.palette, settings.palette)
                // System pieces (menus, checkmarks, the cursor, alerts) in
                // the theme's accent, not iOS blue.
                .tint(settings.palette.accent)
                .preferredColorScheme(settings.palette.colorScheme)
                .typeCap()
                .onAppear(perform: autoplay)
                .onOpenURL { url in
                    // "Open in dingbat" from Files or another app.
                    Task { @MainActor in await AppModel.shared.openIncoming(url) }
                }
        }
    }
}

struct RootView: View {
    @EnvironmentObject var model: AppModel
    @ObservedObject private var status = AppStatus.shared
    @Environment(\.palette) var palette
    @State private var windowHeight: CGFloat = 0

    var body: some View {
        ZStack {
            palette.bg.ignoresSafeArea()
            // For a sheet that sizes itself by the window (Save States).
            GeometryReader { g in
                Color.clear
                    .onAppear { windowHeight = g.size.height }
                    .onChange(of: g.size.height) { windowHeight = $0 }
            }
            .ignoresSafeArea()
            if model.screen == .play && model.session.game != nil {
                PlayView()
                    .transition(.opacity)
            } else {
                HomeView()
                    .transition(.opacity)
            }
            FlightOverlay()
            LaunchIntroOverlay()
            if let required = status.required {
                RequiredUpdateView(required: required)
                    .transition(.opacity)
            }
            ToastStack()
                .sheet(isPresented: Binding(get: { model.tombstonePrompt != nil },
                                            set: { if !$0 && model.tombstonePrompt != nil { model.answerTombstones(restore: false) } })) {
                    TombstoneSheet(games: model.tombstonePrompt ?? [])
                        .environment(\.palette, palette)
                        .typeCap()
                }
                // Files Not Added asks them itself, over itself.
                .romQuestions(active: model.sheet != .notAdded)
        }
        .alert(model.notice ?? "", isPresented: Binding(get: { model.notice != nil },
                                                         set: { if !$0 { model.notice = nil } })) {
            Button("OK", role: .cancel) {}
        }
        .onChange(of: status.required) { if $0 != nil { model.sheet = nil } }
        .onAppear { status.check() }
        .sheet(item: $model.sheet, onDismiss: sheetDismissed) { sheet in
            SheetHost(sheet: sheet)
                .environment(\.palette, palette)
                .environment(\.padScope, sheet.id)
                .environment(\.windowHeight, windowHeight)
                .tint(palette.accent)
                .preferredColorScheme(palette.colorScheme)
                .typeCap()
        }
        .onAppear { tintWindows(palette.accent) }
        .onChange(of: palette.accent) { tintWindows($0) }
    }

    /// UIKit's own pieces (alerts, the file picker, the share sheet) take
    /// the window's tint, which SwiftUI's .tint does not reach.
    private func tintWindows(_ c: Color) {
        for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
            scene.windows.forEach { $0.tintColor = UIColor(c) }
        }
    }

    private func sheetDismissed() {
        // The game paused for the sheet; it runs again only on the play
        // screen (web: modals pause, closing resumes).
        if model.screen == .play && model.sheet == nil && !model.menuOpen && model.sheetPausedGame {
            model.session.setPaused(false)
        }
        model.sheetPausedGame = false
    }
}

/// Routes each sheet to its view.
struct SheetHost: View {
    let sheet: AppModel.Sheet

    var body: some View {
        switch sheet {
        case .settings(let section): SettingsView(initialSection: section).iPadSheet(width: 1000, height: 1100)
        case .states: SaveStatesView()
        case .saves: ManageSavesView()
        case .rewind: RewindScrubberView()
        case .cheats: CheatsView()
        case .prints: PrintsView()
        case .report: ReportBugView()
        case .clip: ClipRangeView()
        case .moments(let e, let crash): MomentsView(entry: e, crash: crash)
        case .addPictures: AddPicturesView()
        case .link: LinkCableView()
        case .fault: FaultView()
        case .tileMenu(let e): TileMenuView(entry: e)
        case .rename(let e): RenameView(entry: e)
        case .export(let e): ExportView(entry: e)
        case .supporter: SupporterView().iPadSheet(width: 560, height: 780)
        case .notAdded: NotAddedView()
        }
    }
}

extension View {
    /// Settings rows and system controls follow the text size up to the
    /// largest standard one; past it they outgrow an SE. A sheet takes the
    /// system's size afresh, so each one says it again.
    func typeCap() -> some View { dynamicTypeSize(...DynamicTypeSize.xxxLarge) }

    /// On iPad, a bigger card than the form sheet's: Settings gets its
    /// sidebar, the Support sheet fits whole. Clamped to the window.
    @ViewBuilder func iPadSheet(width: CGFloat, height: CGFloat) -> some View {
        if #available(iOS 18, *), UIDevice.current.userInterfaceIdiom == .pad {
            frame(idealWidth: width, idealHeight: height).presentationSizing(.fitted)
        } else {
            self
        }
    }
}

/// The toast stack (web #toast): bottom-centre, at most three; an action
/// toast is one tap target with a close button.
struct ToastStack: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.palette) var palette
    @Environment(\.verticalSizeClass) private var vSize
    /// The copy a sheet draws over itself (sheetToasts).
    var inSheet = false
    /// The copy the play screen draws under its menu (PlayView): the open
    /// game menu covers the stack, as the web's (body.game-menu-open
    /// #toast). The root's draws nothing while it is there.
    var inPlay = false

    /// L and R's column at each side of a phone held sideways (PlayLayout
    /// phoneLandscape: 6 pt in, up to 120 wide), and a gap: the toasts stay
    /// between them, clear of a DS's Select and Start in the rail under R.
    static let sidewaysClear: CGFloat = 6 + 120 + 8

    var body: some View {
        let playing = model.screen == .play && model.session.game != nil
        // One copy at a time: the play screen's while a game is up (its
        // own fade out included, so a toast is never in the tree twice),
        // the root's otherwise, a sheet's over both.
        let covered = (!inSheet && model.sheetToastHosts > 0) || (inPlay ? !playing : (!inSheet && playing))
        GeometryReader { geo in
            ZStack {
                Color.clear
                if !covered { stack(geo.size) }
            }
        }
        .allowsHitTesting(!covered && !model.toasts.isEmpty)
            .onAppear { if inSheet { model.sheetToastHosts += 1 } }
            .onDisappear { if inSheet { model.sheetToastHosts -= 1 } }
    }

    private func stack(_ size: CGSize) -> some View {
        // In a game the stack sits under the top bar, clear of the touch
        // controls; on the home screen it is bottom-centre as on the web.
        // A phone held sideways (web max-height 500; PlayLayout
        // .phoneLandscape) keeps it between the shoulder columns.
        let top = model.screen == .play
        // PlayLayout's own test for its phone-landscape layout.
        let sideways = top && vSize == .compact && size.width > size.height
        // In from its edge, out a step sooner. Under Reduce Motion a toast
        // only fades, and the ones that stay do not slide.
        let still = Motion.reduced
        let slide = AnyTransition.move(edge: top ? .top : .bottom).combined(with: .opacity)
        let change: AnyTransition = still
            ? .opacity.animation(Motion.arrive(Motion.quick))
            : .asymmetric(insertion: slide, removal: slide.animation(Motion.leave(Motion.quick)))
        return VStack(spacing: 8) {
            if !top { Spacer() }
            ForEach(model.toasts) { t in
                HStack(spacing: 10) {
                    if t.busy { ProgressView().controlSize(.small).tint(palette.textDim) }
                    Text(t.text)
                        .font(.system(size: 13, weight: .medium))
                        .foregroundColor(palette.text)
                        .multilineTextAlignment(.leading)
                    if let a = t.action {
                        Text(a.label)
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundColor(palette.accent)
                        // Work under way has one way out: its action.
                        if !t.busy { Button {
                            model.dismissToast(t.id)
                        } label: {
                            Image(systemName: "xmark")
                                .font(.system(size: 11, weight: .semibold))
                                .foregroundColor(palette.textDim)
                                .frame(width: 22, height: 22)
                                .touchTarget(width: 22, height: 22)
                        }
                        .accessibilityLabel("Dismiss") }
                    }
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 10)
                .background(Capsule().fill(palette.surface2))
                .overlay(Capsule().stroke(palette.border2, lineWidth: 1))
                .shadow(color: .black.opacity(0.35), radius: 12, y: 4)
                .contentShape(Capsule())
                .onTapGesture {
                    if let a = t.action {
                        model.dismissToast(t.id)
                        a.run()
                    }
                }
                .transition(change)
            }
            if top { Spacer() }
        }
        .frame(maxWidth: sideways ? max(200, size.width - 2 * Self.sidewaysClear) : .infinity)
        .frame(maxWidth: .infinity)
        .padding(.horizontal, 16)
        .padding(.bottom, top ? 0 : 24)
        .padding(.top, top ? 60 : 0)
        .animation(still ? nil : Motion.arrive(Motion.base), value: model.toasts.map(\.id))
    }
}
