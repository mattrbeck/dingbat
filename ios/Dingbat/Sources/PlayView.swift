import SwiftUI
import Metal
import UIKit

/// The play screen (web body.running): the top bar, the game on the stage,
/// and the touch controls, arranged per device and orientation by
/// PlayLayout. The in-game menu drops down from the bar's hamburger, or on a
/// phone held upright rises as a sheet over the controls.
struct PlayView: View {
    @EnvironmentObject var model: AppModel
    @EnvironmentObject var session: GameSession
    @Environment(\.horizontalSizeClass) private var hSize
    @Environment(\.verticalSizeClass) private var vSize
    @ObservedObject private var nds = NdsState.shared

    var body: some View {
        PlayLayout(stage: StageOrPair(), bar: TopBar())
            // The toasts under the menu: the open menu draws over them.
            .overlay { ToastStack(inPlay: true) }
            // Each dropdown's transition is on the view that comes and goes,
            // and its animation here, so it plays however the flag was set.
            // On its way out it takes no touches: the game has them back.
            .overlay {
                let form = GameMenu.Form(h: hSize, v: vSize)
                GeometryReader { geo in
                    // A sheet's panel runs down through the home indicator's
                    // inset, so it slides wholly off the bottom edge.
                    let under = form == .sheet ? geo.safeAreaInsets.bottom : 0
                    ZStack(alignment: form == .sheet ? .bottom : .topLeading) {
                        if model.menuOpen {
                            // Scrim: a tap outside closes the menu and
                            // resumes. It starts under the bar, whose own
                            // taps close it (TopBar).
                            Color.black.opacity(0.001)
                                .padding(.top, PlayGeometry.barHeight)
                                .ignoresSafeArea(edges: [.bottom, .horizontal])
                                .onTapGesture { model.closeMenu() }
                                .accessibilityHidden(true)
                            GameMenu(form: form, room: geo.size.height, safeBottom: under)
                                .transition(form == .sheet ? .rise(tag: "menu")
                                                           : .pop(from: .topLeading, tag: "menu"))
                        }
                    }
                    .frame(width: geo.size.width, height: geo.size.height + under,
                           alignment: form == .sheet ? .bottom : .topLeading)
                    .animation(Motion.shown(model.menuOpen, form == .sheet ? Motion.base : Motion.quick),
                               value: model.menuOpen)
                }
                .allowsHitTesting(model.menuOpen)
            }
            .overlay(alignment: .topTrailing) {
                let panel = nds.panelOpen && session.isNDS && !model.menuOpen
                ZStack(alignment: .topTrailing) {
                    if panel {
                        NdsPanel().transition(.pop(from: .topTrailing, tag: "nds-panel"))
                    }
                }
                .animation(Motion.shown(panel), value: panel)
                .allowsHitTesting(panel)
            }
            .overlay { ClipProgressView() }
            .statusBarHidden(true)
            .persistentSystemOverlays(.hidden)
            // A press that slides off the d-pad or Start toward an edge is
            // not a swipe home or to Notification Center: the first swipe
            // only shows the indicator, a second one goes.
            .defersSystemGestures(on: .all)
    }
}

// MARK: - The stage

/// What PlayLayout tells the stage about its place (web: the media queries
/// the stage's CSS reads).
struct StageContext: Equatable {
    /// The bar folds off the top and a tap on the picture brings it down:
    /// a phone held sideways, and a DS game on a phone held upright with
    /// "Hide the top bar" on.
    var barFolds = false
    /// DS on a phone held sideways: the widest the screens may be, between
    /// the d-pad and the face buttons and clear of the pills (web ndsAvail).
    var ndsMaxWidth: CGFloat?
    /// DS on a phone held upright: the screens sit at the stage's top, the
    /// room they do not fill below them.
    var ndsTop = false
    /// Where the picture goes on the stage (PlayGeometry.foldBesideColumn):
    /// contain-fit in it and centred on it; nil for the whole stage.
    var pictureBox: CGRect?
    /// DS half-folded: the screens' places, fixed, over the whole stage.
    var ndsFixed: NdsUtil.Layout?
}

private struct StageContextKey: EnvironmentKey {
    static let defaultValue = StageContext()
}

extension EnvironmentValues {
    var stageContext: StageContext {
        get { self[StageContextKey.self] }
        set { self[StageContextKey.self] = newValue }
    }
}

/// The game picture on the stage: contain-fit (whole multiples with integer
/// scaling), the ambient glow behind it, pinch zoom, the rumble shake, and in
/// phone landscape a tap on the picture shows and hides the top bar.
struct GameStage: View {
    @EnvironmentObject var model: AppModel
    @EnvironmentObject var session: GameSession
    @EnvironmentObject var settings: Settings
    @Environment(\.palette) var palette
    @Environment(\.verticalSizeClass) var vSize
    @Environment(\.displayScale) private var displayScale
    @Environment(\.stageContext) var ctx
    @ObservedObject private var nds = NdsState.shared
    @ObservedObject private var link = NetLink.shared

    @State private var zoom: CGFloat = 1
    @State private var zoomBase: CGFloat = 1
    @State private var pan: CGSize = .zero
    @State private var panBase: CGSize = .zero
    @State private var lastGame: RomEntry?

    /// Phone landscape (web: coarse pointer, landscape, max-height 500).
    private var phoneLandscape: Bool { vSize == .compact }

    var body: some View {
        GeometryReader { geo in
            let lay = session.isNDS ? (ctx.ndsFixed ?? ndsLayout(in: geo.size)) : nil
            let box = session.isNDS ? nil : ctx.pictureBox
            let size = lay.map(ndsPictureSize) ?? pictureSize(in: box?.size ?? geo.size)
            // The picture's centre: its box's, else the stage's (a DS game
            // upright: at the top). Always placed, so the picture's view is
            // one tree whichever it is.
            let centre = box.map { CGPoint(x: $0.midX, y: $0.midY) }
                ?? CGPoint(x: geo.size.width / 2,
                           y: lay != nil && ctx.ndsTop ? size.height / 2 : geo.size.height / 2)
            ZStack(alignment: lay != nil && ctx.ndsTop ? .top : .center) {
                (palette.chromeTransparent ? Color.clear : palette.stage)
                // The glow is the GB/GBA presenter's (web: a DS game skips it).
                if settings.ambientGlow && !session.isNDS {
                    GlowView(box: size)
                        .frame(width: size.width, height: size.height)
                        .scaleEffect(1.45)
                        .opacity(0.8)
                        .allowsHitTesting(false)
                        .position(centre)
                }
                GameScreenView()
                    .frame(width: size.width, height: size.height)
                    // The lid closed: the screens dim, as the web's brightness(0.35)
                    // (web nds-lid-closed). Only an overlay, so a GB/GBA game's
                    // view carries no effect at all.
                    .overlay { if session.isNDS && nds.lidClosed { Color.black.opacity(0.65).allowsHitTesting(false) } }
                    .overlay { if session.isNDS { NdsStylus() } }
                    .overlay { PictureVeil(level: veil) }
                    .overlay { ShotFlashView() }
                    .flightAnchor("screen")
                    .flightHidden(.screen)
                    .modifier(RumbleShake())
                    .scaleEffect(zoom)
                    .offset(pan)
                    .accessibilityLabel("Game screen")
                    .position(centre)
                // web #input-overlay: the stage's bottom-left corner, only
                // while a controller has the touch pad hidden (the touch
                // controls already show every press), never in local 2P.
                if settings.inputDisplay && model.gamepadHidesTouch && !session.twoPlayer {
                    InputOverlay(gb: session.isGB)
                        .padding(14)
                        .frame(width: geo.size.width, height: geo.size.height, alignment: .bottomLeading)
                        .allowsHitTesting(false)
                }
                if session.isNDS { NdsStageLayers() }
            }
            .frame(width: geo.size.width, height: geo.size.height)
            .onAppear { if let lay { pushNds(lay) } }
            .onChange(of: lay) { if let l = $0 { pushNds(l) } }
            .onChange(of: palette.name) { _ in if let lay { pushNds(lay) } }
            // OLED black: the chrome is see-through and the glow bleeds
            // behind it (web: the stage stops clipping).
            .clipped(antialiased: false, if: !palette.chromeTransparent)
            .contentShape(Rectangle())
            // A DS game's screens are the stylus's: no pinch zoom (web
            // body.nds-mode #canvas touch-action: none).
            .gesture(session.isNDS ? nil : magnify(geo.size, picture: size))
            .simultaneousGesture(zoom > 1 ? panGesture(geo.size, picture: size) : nil)
            .gesture(taps(geo.size, picture: size))
            .onChange(of: session.game) { g in
                if g != lastGame { lastGame = g; resetZoom(animated: false) }
            }
            .onChange(of: model.screen) { s in if s == .home { resetZoom(animated: false) } }
            // Online link: outside the stage's tap gestures, so the card's
            // Disconnect gets its taps.
            .overlay {
                // 0 nothing, 1 redialing, 2 the friend away, 3 waiting.
                let status = link.reconnectingSince != nil ? 1 : link.peerAwayShown != nil ? 2
                    : session.linkWaiting > 0 ? 3 : 0
                ZStack {
                    if let since = link.reconnectingSince {
                        LinkAwayCard(since: since, reconnecting: true, awayDrop: link.reconnectAway)
                            .transition(.opacity)
                    } else if let since = link.peerAwayShown {
                        LinkAwayCard(since: since)
                            .transition(.opacity)
                    } else if session.linkWaiting > 0 {
                        LinkWaitingBadge(seconds: session.linkWaiting)
                            .padding(.top, 10)
                            .padding(.trailing, 12)
                            .frame(width: geo.size.width, height: geo.size.height, alignment: .topTrailing)
                            .allowsHitTesting(false)
                            .transition(.opacity)
                    }
                }
                .animation(Motion.shown(status != 0), value: status)
                // A card on its way out takes no taps.
                .allowsHitTesting(status != 0)
            }
        }
    }

    /// How dark the picture is held: under the away card, or as a paused
    /// game's (and one the link is waiting on). A sheet up, or frames
    /// stepped by hand, and the picture is being read: it shows as it is.
    private var veil: Double {
        if link.peerAwayShown != nil || link.reconnectingSince != nil { return PictureVeil.away }
        if session.linkWaiting > 0 { return PictureVeil.paused }
        return PictureVeil.held(session, model) ? PictureVeil.paused : 0
    }

    /// The picture's box: contain-fit of the presented size (an SGB border
    /// makes it 256x224), in whole device-pixel multiples with integer
    /// scaling.
    private func pictureSize(in box: CGSize) -> CGSize {
        let w = max(session.outSize.width, 1), h = max(session.outSize.height, 1)
        let fit = min(box.width / w, box.height / h)
        guard fit > 0 else { return .zero }
        let px = displayScale
        // web: whole multiples of the native size in points with integer
        // scaling, else a plain contain-fit (the edges land on device pixels).
        let scale = settings.integerScale && fit >= 1 ? floor(fit) : fit
        return CGSize(width: (w * scale * px).rounded(.down) / px,
                      height: (h * scale * px).rounded(.down) / px)
    }

    /// The DS arrangement for the room there is (web ndsUpdateLayout with
    /// ndsAvail's box).
    private func ndsLayout(in box: CGSize) -> NdsUtil.Layout {
        let w = min(box.width, ctx.ndsMaxWidth ?? .infinity)
        return NdsUtil.layout(w, box.height, nds.arrangement, gap: nds.gap.px,
                              integer: settings.integerScale, swap: nds.swap, rot: nds.rot)
    }

    /// The arrangement's picture, in whole device pixels.
    private func ndsPictureSize(_ lay: NdsUtil.Layout) -> CGSize {
        let px = displayScale
        return CGSize(width: (lay.w * lay.scale * px).rounded(.down) / px,
                      height: (lay.h * lay.scale * px).rounded(.down) / px)
    }

    /// The presenter and the stylus follow the arrangement.
    private func pushNds(_ lay: NdsUtil.Layout) {
        nds.layout = lay
        let r = GameRenderer.shared
        r.ndsViews = NdsUtil.views(lay)
        r.ndsSize = CGSize(width: lay.w, height: lay.h)
        var red: CGFloat = 0, green: CGFloat = 0, blue: CGFloat = 0, alpha: CGFloat = 0
        UIColor(palette.chromeTransparent ? .black : palette.stage).getRed(&red, green: &green, blue: &blue, alpha: &alpha)
        r.ndsClear = MTLClearColor(red: Double(red), green: Double(green), blue: Double(blue), alpha: 1)
        NdsStylusView.current?.lift()
        NdsStylusView.current?.notePicture()
        r.redraw()
    }

    private func clampPan(_ p: CGSize, zoom z: CGFloat, box: CGSize, picture: CGSize) -> CGSize {
        // Inside the stage when smaller, covering it when larger (web clamp).
        let pw = picture.width * z, ph = picture.height * z
        let mx = abs(pw - box.width) / 2, my = abs(ph - box.height) / 2
        return CGSize(width: min(mx, max(-mx, p.width)), height: min(my, max(-my, p.height)))
    }

    private func magnify(_ box: CGSize, picture: CGSize) -> some Gesture {
        MagnificationGesture()
            .onChanged { v in
                zoom = min(6, max(1, zoomBase * v))
                pan = clampPan(pan, zoom: zoom, box: box, picture: picture)
            }
            .onEnded { _ in
                zoomBase = zoom
                panBase = pan
                if zoom <= 1.01 { resetZoom(animated: true) }
            }
    }

    private func panGesture(_ box: CGSize, picture: CGSize) -> some Gesture {
        DragGesture(minimumDistance: 4)
            .onChanged { v in
                pan = clampPan(CGSize(width: panBase.width + v.translation.width,
                                      height: panBase.height + v.translation.height),
                               zoom: zoom, box: box, picture: picture)
            }
            .onEnded { _ in panBase = pan }
    }

    /// Zoomed: a double tap resets (the single tap waits it out). Phone
    /// landscape: a single tap clear of every control toggles the top bar.
    private func taps(_ box: CGSize, picture: CGSize) -> some Gesture {
        let single = SpatialTapGesture(count: 1, coordinateSpace: .global)
            .onEnded { v in toggleBar(at: v.location) }
        let double = TapGesture(count: 2).onEnded { resetZoom(animated: true) }
        return double.exclusively(before: single)
    }

    private func toggleBar(at p: CGPoint) {
        guard ctx.barFolds || phoneLandscape, model.session.game != nil else { return }
        let clear = PadGeometry.shared.rects.allSatisfy { !$0.insetBy(dx: -20, dy: -20).contains(p) }
        guard clear else { return }
        // Never the DS's touch screen, nor (Focus, One screen) the top
        // screen, whose tap swaps them (web ndsTapTaken).
        guard !nds.tapTaken(p) else { return }
        let open = !model.topbarOpen
        Motion.moving(Motion.shown(open, Motion.base)) { model.topbarOpen = open }
        BarTapHint.markUsed()
    }

    private func resetZoom(animated: Bool) {
        let apply = { zoom = 1; zoomBase = 1; pan = .zero; panBase = .zero }
        if animated { Motion.moving(Motion.arrive(Motion.base), apply) } else { apply() }
    }
}

/// The one-time "Tap the picture to show the bar" toast for phone landscape.
enum BarTapHint {
    private static let key = "dingbat_bar_tap_hint"
    static func showIfNeeded() {
        guard !UserDefaults.standard.bool(forKey: key) else { return }
        UserDefaults.standard.set(true, forKey: key)
        AppModel.shared.toast("Tap the picture to show the bar", duration: 4)
    }
    static func markUsed() { UserDefaults.standard.set(true, forKey: key) }
}

/// The rumble motor shakes the picture (web body.rumbling).
/// One view tree either way: switching between two would rebuild the
/// picture's Metal view each time the motor starts or stops.
struct RumbleShake: ViewModifier {
    @ObservedObject private var rumble = RumbleState.shared
    func body(content: Content) -> some View {
        // Reduce Motion: the motor still runs (Core Haptics), the picture stays put.
        let active = rumble.on && !Motion.reduced
        TimelineView(.animation(paused: !active)) { ctx in
            let t = ctx.date.timeIntervalSinceReferenceDate
            content.offset(x: active ? CGFloat(sin(t * 95)) * 1.6 : 0,
                           y: active ? CGFloat(cos(t * 83)) * 1.2 : 0)
        }
    }
}

/// Ambient glow: a coarse sample of the picture, saturated x1.5, blended
/// over the last at 0.3 and blurred behind the screen (web glow composer),
/// sampled ~10 times a second.
private extension View {
    @ViewBuilder func clipped(antialiased: Bool, if on: Bool) -> some View {
        if on { clipped(antialiased: antialiased) } else { self }
    }
}

struct GlowView: View {
    /// The picture's box, in points (the glow is composed for it).
    let box: CGSize
    @EnvironmentObject var session: GameSession
    @EnvironmentObject var settings: Settings
    @State private var image: CGImage?
    @State private var fresh = true
    @State private var composer = GlowComposer(sw: 24, sh: 16)

    var body: some View {
        Group {
            if let image {
                // Stretched bilinearly, as the browser stretches the canvas.
                Image(decorative: image, scale: 1)
                    .resizable()
                    .interpolation(.medium)
            } else {
                Color.clear
            }
        }
        // 10 Hz, for as long as the view lives (a timer publisher stored on
        // the struct is rebuilt with it and never fires).
        .task {
            while !Task.isCancelled {
                sample()
                try? await Task.sleep(nanoseconds: 100_000_000)
            }
        }
        .onChange(of: session.game) { _ in fresh = true }
        .onChange(of: settings.ambientGlow) { _ in fresh = true }
    }

    /// web updateGlow: the core samples (it owns the LUT and the SGB
    /// border); a monochrome Game Boy's chosen shade palette is passed in.
    private func sample() {
        guard session.game != nil else { return }
        composer.layout(width: box.width, height: box.height)
        func abgr(_ c: UInt32) -> UInt32 {
            0xFF00_0000 | ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
        }
        let mono = dingbat_is_gb() != 0 && dingbat_is_cgb() == 0 && dingbat_sgb_active() == 0
        let pal = mono ? settings.dmgPalette : nil
        let p = pal.map { $0.map(abgr) } ?? [0, 0, 0, 0]
        guard let rgba = dingbat_glow_sample(Int32(composer.sw), Int32(composer.sh), pal == nil ? 0 : 1,
                                             p[0], p[1], p[2], p[3]) else { return }
        if let img = composer.compose(rgba, fresh: fresh) { image = img }
        fresh = false
    }
}

/// "Show inputs on screen": the held buttons, bottom-left of the picture.
/// "Show inputs on screen" (web #input-overlay): a small controller drawn in
/// the touch pad's own colours, each button lighting while held. A mirror of
/// input, never a control; it lights instantly (one that eases would lie).
/// Game Boy games have no shoulder row.
struct InputOverlay: View {
    let gb: Bool
    @ObservedObject private var inputs = HeldInputs.shared
    @Environment(\.palette) var palette
    private let u: CGFloat = 11

    private func on(_ id: Int) -> Bool { inputs.held.contains(id) }

    var body: some View {
        VStack(alignment: .leading, spacing: u * 0.55) {
            if !gb {
                HStack(spacing: u * 0.6) {
                    shoulder("L", 8, left: true)
                    shoulder("R", 9, left: false)
                }
            }
            HStack(spacing: u * 0.9) {
                dpad
                VStack(spacing: u * 0.45) {
                    pill("SELECT", 6)
                    pill("START", 7)
                }
                HStack(spacing: u * 0.5) {
                    round("B", 5).offset(y: u * 0.26)
                    round("A", 4).offset(y: -u * 0.26)
                }
            }
        }
        .fixedSize()
        .padding(u * 0.9)
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 8))
        .background(RoundedRectangle(cornerRadius: 8).fill(palette.stage.opacity(0.45)))
        .overlay(RoundedRectangle(cornerRadius: 8).stroke(palette.frameLine, lineWidth: 1))
    }

    private func fill(_ lit: Bool, _ top: Color, _ bottom: Color) -> LinearGradient {
        LinearGradient(colors: lit ? [palette.accentTintTop, palette.padPressedBottom] : [top, bottom],
                       startPoint: .top, endPoint: .bottom)
    }

    private func shoulder(_ t: String, _ id: Int, left: Bool) -> some View {
        let lit = on(id)
        let shape = UnevenRoundedRectangle(topLeadingRadius: u * 0.5, bottomLeadingRadius: u * 0.25,
                                           bottomTrailingRadius: u * 0.25, topTrailingRadius: u * 0.5)
        return Text(t)
            .font(.system(size: u * 0.95, weight: .bold))
            .tracking(u * 0.095)
            .foregroundColor(lit ? palette.accent : palette.padLabel)
            .frame(maxWidth: .infinity, minHeight: u * 1.5, maxHeight: u * 1.5)
            .background(shape.fill(fill(lit, palette.padTop, palette.padBottom)))
            .overlay(shape.stroke(lit ? palette.accent.opacity(0.7) : palette.padBorder, lineWidth: 1))
            .shadow(color: lit ? palette.accent.opacity(0.5) : .clear, radius: u * 0.65)
    }

    /// A cross: four arms and a hub that never lights.
    private var dpad: some View {
        let s = u * 1.5
        func arm(_ id: Int, _ shape: UnevenRoundedRectangle) -> some View {
            let lit = on(id)
            return shape.fill(fill(lit, palette.padTop, palette.padBottom))
                .overlay(shape.stroke(lit ? palette.accent.opacity(0.7) : palette.dpadBorderC, lineWidth: 1))
                .shadow(color: lit ? palette.accent.opacity(0.5) : .clear, radius: u * 0.65)
                .frame(width: s, height: s)
        }
        let r = s * 0.25
        return VStack(spacing: 0) {
            arm(0, UnevenRoundedRectangle(topLeadingRadius: r, topTrailingRadius: r))
            HStack(spacing: 0) {
                arm(2, UnevenRoundedRectangle(topLeadingRadius: r, bottomLeadingRadius: r))
                Rectangle().fill(fill(false, palette.padTop, palette.padBottom)).frame(width: s, height: s)
                arm(3, UnevenRoundedRectangle(bottomTrailingRadius: r, topTrailingRadius: r))
            }
            arm(1, UnevenRoundedRectangle(bottomLeadingRadius: r, bottomTrailingRadius: r))
        }
    }

    private func pill(_ t: String, _ id: Int) -> some View {
        let lit = on(id)
        return Text(t)
            .font(.system(size: u * 0.72, weight: .bold))
            .tracking(u * 0.058)
            .foregroundColor(lit ? palette.accent : palette.pillLabelC)
            .frame(width: u * 4.4, height: u * 1.3)
            .background(Capsule().fill(fill(lit, palette.pillTopC, palette.pillBottomC)))
            .overlay(Capsule().stroke(lit ? palette.accent.opacity(0.7) : palette.padBorder, lineWidth: 1))
            .shadow(color: lit ? palette.accent.opacity(0.5) : .clear, radius: u * 0.65)
    }

    private func round(_ t: String, _ id: Int) -> some View {
        let lit = on(id)
        return Text(t)
            .font(.system(size: u, weight: .bold))
            .foregroundColor(lit ? palette.accent : palette.abLabelC)
            .frame(width: u * 2.1, height: u * 2.1)
            .background(Circle().fill(fill(lit, palette.abTopC, palette.abBottomC)))
            .overlay(Circle().stroke(lit ? palette.accent.opacity(0.7) : palette.abBorderC, lineWidth: 1))
            .shadow(color: lit ? palette.accent.opacity(0.5) : .clear, radius: u * 0.65)
    }
}

// MARK: - Top bar

/// The in-game top bar (web #topbar while running), in markup order.
struct TopBar: View {
    @EnvironmentObject var model: AppModel
    @EnvironmentObject var session: GameSession
    @EnvironmentObject var settings: Settings
    @Environment(\.palette) var palette
    @Environment(\.horizontalSizeClass) var hSize
    @ObservedObject private var link = NetLink.shared
    @State private var menuButton: CGRect = .zero

    private var wide: Bool { hSize == .regular }

    var body: some View {
        HStack(spacing: 6) {
            if wide {
                // The way home, named as the menu's Library item is.
                Button { model.showMainMenu() } label: { BarBrand() }
                    .accessibilityLabel("Library")
            }
            BarIconButton(system: "line.3.horizontal", label: "Menu", dot: model.newPrints) {
                model.toggleMenu()
            }
            .background(GeometryReader { g in
                Color.clear
                    .onAppear { menuButton = g.frame(in: .named("topbar")) }
                    .onChange(of: g.frame(in: .named("topbar"))) { menuButton = $0 }
            })
            PlaybackCluster()
            if session.tiltKind > 0 {
                BarIconButton(system: "scope", label: "Recenter tilt") {
                    Peripherals.shared.recenterTilt()
                }
            }
            if session.hasCamera {
                BarIconButton(system: Peripherals.shared.cameraOn ? "arrow.triangle.2.circlepath.camera" : "camera",
                              label: "Camera") {
                    Peripherals.shared.cameraButton()
                }
            }
            // 0, not 2: in the tightest row (an SE with a tilt cart's
            // button, the sync icon and the channel-mute pill) those 2 pt
            // are what the bar is short of.
            Spacer(minLength: 0)
            if link.linked { LinkDisconnectPill(wide: wide) }
            SyncIndicator()
            StatusReadout()
            if settings.channelMutes != 0 {
                Button {
                    model.openSheet(.settings(section: "audio"))
                } label: {
                    HStack(spacing: 3) {
                        Image(systemName: "speaker.slash")
                        Text(wide ? "\(settings.channelMutes.nonzeroBitCount) off" : "\(settings.channelMutes.nonzeroBitCount)")
                    }
                    .font(.system(size: 11, weight: .semibold, design: .monospaced))
                    .foregroundColor(palette.chromeInkDim)
                    .padding(.horizontal, 7)
                    .frame(height: 26)
                    .overlay(Capsule().stroke(palette.chromeBtnBorder, lineWidth: 1))
                }
                .accessibilityLabel("Muted channels")
            }
            if settings.mp2kHle && session.mp2kAvailable && !(link.linked || session.twoPlayer) {
                let on = session.hleActive && !session.hleSessionOff
                BarIconButton(system: "music.note", label: "Enhanced music",
                              active: on, quiet: true, saysOn: on) {
                    session.hleSessionOff.toggle()
                    session.applyHle()
                    model.toast(session.hleSessionOff ? "Enhanced music off for this game"
                                                      : "Enhanced music on")
                }
            }
            VolumeControl(showSlider: wide)
            if session.isNDS { NdsBarButtons() }
        }
        .padding(.horizontal, 10)
        .clearOfWindowControls()
        .frame(height: 52)
        .background(
            Group {
                if palette.chromeTransparent && !(model.topbarOpen) {
                    Color.clear
                } else {
                    LinearGradient(colors: [palette.topbarTop, palette.topbarBottom],
                                   startPoint: .top, endPoint: .bottom)
                }
            }
        )
        .overlay(Rectangle().fill(palette.frameLine).frame(height: 1), alignment: .bottom)
        // The menu's scrim stops at the bar: a tap on the bar closes the menu
        // and still does its own thing (web: the document's click hides the
        // dropdown and the click goes on), so Pause pauses with it open.
        // The hamburger toggles it itself.
        .contentShape(Rectangle())
        .coordinateSpace(name: "topbar")
        .simultaneousGesture(SpatialTapGesture(coordinateSpace: .named("topbar")).onEnded { v in
            if model.menuOpen && !menuButton.insetBy(dx: -6, dy: -9).contains(v.location) {
                model.closeMenuForBar()
            }
        })
    }
}

/// web #rb-disconnect: linked, a pill in the bar; two taps end the session.
struct LinkDisconnectPill: View {
    let wide: Bool
    @Environment(\.palette) var palette
    @State private var armed = false

    var body: some View {
        Button {
            if armed {
                armed = false
                NetLink.shared.disconnect()
            } else {
                armed = true
                Haptic.warning()
                DispatchQueue.main.asyncAfter(deadline: .now() + 3.5) { armed = false }
            }
        } label: {
            HStack(spacing: 5) {
                if wide && !armed { Image(systemName: "cable.connector") }
                Text(armed ? "Disconnect?" : wide ? "Disconnect Link Cable" : "Disconnect")
            }
            .font(.system(size: 12, weight: .semibold))
            .foregroundColor(armed ? palette.dangerInk : palette.barAccentC)
            .padding(.horizontal, 12)
            .frame(height: 28)
            .background(Group {
                // On a shell-coloured bar, the icon buttons' face.
                if !armed && palette.barAccent != nil {
                    Capsule().fill(LinearGradient(colors: [palette.chromeBtnTop, palette.chromeBtnBottom],
                                                  startPoint: .top, endPoint: .bottom))
                        .overlay(Capsule().stroke(palette.chromeBtnBorder, lineWidth: 1))
                } else if !armed {
                    Capsule().fill(palette.accentGlow.opacity(0.4))
                }
            })
            .armedFill(armed, Capsule())
        }
        .accessibilityLabel(armed ? "Disconnect?" : "Disconnect link cable")
    }
}

extension View {
    /// A bar's row starts clear of the window's own controls, which iPadOS
    /// draws in the top corner of a window that is not the whole screen.
    @ViewBuilder func clearOfWindowControls() -> some View {
        if #available(iOS 26.0, *) { containerCornerOffset(.leading, sizeToFit: true) } else { self }
    }
}

struct BarBrand: View {
    @Environment(\.palette) var palette
    var body: some View {
        HStack(spacing: 6) {
            Image("Logo")
                .resizable()
                .interpolation(.none)
                .aspectRatio(contentMode: .fit)
                .frame(width: 42)
            Text("dingbat")
                .font(.system(size: 16, weight: .bold))
                .foregroundColor(palette.chromeInk)
        }
        .padding(.trailing, 6)
    }
}

/// A top-bar icon button (web .icon-btn), shell-skinned on device themes.
struct BarIconButton: View {
    @Environment(\.palette) var palette
    let system: String
    var label: String
    var active = false
    /// On is a coloured glyph, off a faded one, and the face never lights
    /// (web #hle-indicator): for a button that stays on all game.
    var quiet = false
    /// On, for VoiceOver ("selected"): for a button whose label stays the
    /// same either way (Enhanced music, the DS swap), where Mute's says it
    /// already ("Unmute").
    var saysOn = false
    /// The glyph upside down (the DS swap, on).
    var flipped = false
    var dot = false
    var width: CGFloat = 34
    let action: () -> Void

    var body: some View {
        button.padFocus("bar:" + label, radius: 9, press: action)
    }

    private var button: some View {
        Button(action: action) {
            ZStack {
                // A glyph that changes (Pause to Play) gives way to the next.
                Image(systemName: system)
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundColor(quiet ? (active ? palette.barAccentC : palette.chromeInk.opacity(0.4))
                                           : active ? palette.barOnInk : palette.chromeInk)
                    .scaleEffect(y: flipped ? -1 : 1)
                    .transition(.settle(from: 0.7))
                    .id(system)
            }
            .animation(Motion.arrive(Motion.quick), value: system)
            .frame(width: width, height: 34)
            .barFace(active: active && !quiet)
            .overlay(alignment: .topTrailing) {
                if dot {
                    Circle().fill(palette.accent)
                        .frame(width: 7, height: 7).offset(x: -4, y: 4)
                }
            }
        }
        .accessibilityLabel(label)
        // Here, not outside padFocus: its ring would widen the element.
        .accessibilityAddTraits(saysOn ? .isSelected : [])
    }
}

/// A top-bar button's face (web .icon-btn): the chrome button, or, on, lit
/// like the primary button (Palette.barOn*). The size is the caller's; the
/// glow is a shadow, so it takes no room.
private struct BarFace: ViewModifier {
    @Environment(\.palette) var palette
    let active: Bool

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: 9)
        func face(_ top: Color, _ bottom: Color) -> some View {
            shape.fill(LinearGradient(colors: [top, bottom], startPoint: .top, endPoint: .bottom))
        }
        // Each face is its own layer (a theme's may be see-through), so going
        // on and off is a fade whatever the two gradients are.
        return content
            .background(
                ZStack {
                    face(palette.chromeBtnTop, palette.chromeBtnBottom)
                        .opacity(active ? 0 : 1)
                    face(palette.barOnTop, palette.barOnBottom)
                        .shadow(color: palette.barOnGlow, radius: 5)
                        .opacity(active ? 1 : 0)
                }
            )
            .overlay(alignment: .top) {
                // The lit face's top edge catches the light.
                Rectangle().fill(palette.barOnHighlight).frame(height: 1)
                    .padding(.horizontal, 7).padding(.top, 1)
                    .opacity(active ? 1 : 0)
            }
            .overlay(shape.stroke(active ? palette.barOnBorder : palette.chromeBtnBorder, lineWidth: 1))
            .animation(Motion.arrive(Motion.quick), value: active)
    }
}

extension View {
    func barFace(active: Bool) -> some View { modifier(BarFace(active: active)) }
}

/// Reset · Rewind · Pause · (paused: Step | running: 2x · Fast forward).
struct PlaybackCluster: View {
    @EnvironmentObject var model: AppModel
    @EnvironmentObject var session: GameSession
    @EnvironmentObject var settings: Settings
    @Environment(\.palette) var palette
    @Environment(\.horizontalSizeClass) var hSize

    @State private var lastRewindTap: Date = .distantPast
    @State private var rewindDown: Date?
    @State private var stepTimer: Timer?
    // Held states that SwiftUI resets when the touch ends OR is cancelled
    // (Control Centre, the app going inactive), so neither button can stick.
    @GestureState private var rewindHeld = false
    @GestureState private var stepHeld = false

    @ObservedObject private var link = NetLink.shared

    var body: some View {
        let w: CGFloat = hSize == .regular ? 34 : 30
        HStack(spacing: hSize == .regular ? 6 : 2) {
            if !(link.linked || session.twoPlayer) {
                BarIconButton(system: "arrow.counterclockwise", label: "Reset", width: w) { session.reset() }
            }
            if settings.rewind && !(link.linked || session.twoPlayer) {
                rewindButton(width: w)
            }
            // Off while a dropped link redials: the game waits on it, and the
            // reconnect decides pause and 2x for both (web rbRenderCard).
            let redialing = link.reconnectingSince != nil
            BarIconButton(system: session.paused ? "play.fill" : "pause.fill",
                          label: "Pause / Resume", active: session.paused, width: w) {
                model.closeMenu()
                session.togglePause()
            }
            .disabled(redialing)
            .opacity(redialing ? 0.45 : 1)
            if session.paused && !(link.linked || session.twoPlayer) {
                stepButton(width: w)
            } else if !session.paused {
                Button { session.toggleDouble() } label: {
                    SpeedGlyph(count: 2, active: session.speed == .double, width: w)
                }
                .accessibilityLabel("2x Speed")
                // On, VoiceOver hears "selected": the label stays the same.
                .accessibilityAddTraits(session.speed == .double ? .isSelected : [])
                .disabled(redialing)
                .opacity(redialing ? 0.45 : 1)
                if !(link.linked || session.twoPlayer) {
                    Button { session.toggleFastForward() } label: {
                        SpeedGlyph(count: 3, active: session.speed == .fastForward, width: w)
                    }
                    .accessibilityLabel("Fast Forward")
                    .accessibilityAddTraits(session.speed == .fastForward ? .isSelected : [])
                }
            }
        }
    }

    /// Hold to rewind; a quick double tap opens the scrubber (web: <=250 ms
    /// press, <=300 ms gap).
    private func rewindButton(width: CGFloat) -> some View {
        SpeedGlyph(count: 2, active: session.rewinding, width: width, backward: true)
            .gesture(DragGesture(minimumDistance: 0).updating($rewindHeld) { _, held, _ in held = true })
            .onChange(of: rewindHeld) { held in
                if held {
                    rewindDown = Date()
                    session.setRewinding(true)
                    return
                }
                session.setRewinding(false)
                let press = Date().timeIntervalSince(rewindDown ?? Date())
                rewindDown = nil
                guard press <= 0.25 else { lastRewindTap = .distantPast; return }
                if Date().timeIntervalSince(lastRewindTap) <= 0.3 + 0.25 {
                    lastRewindTap = .distantPast
                    model.openSheet(.rewind)
                } else {
                    lastRewindTap = Date()
                }
            }
            .accessibilityLabel("Rewind: hold to rewind, double-tap to pick a moment")
            .accessibilityAddTraits(session.rewinding ? [.isButton, .isSelected] : .isButton)
    }

    /// Tap = one frame; hold 400 ms, then a frame every 100 ms.
    private func stepButton(width: CGFloat) -> some View {
        BarIconButtonLabel(system: "forward.frame.fill", width: width)
            .gesture(DragGesture(minimumDistance: 0).updating($stepHeld) { _, held, _ in held = true })
            .onChange(of: stepHeld) { held in
                stopStepping()
                guard held else { return }
                session.stepFrame()
                stepTimer = Timer.scheduledTimer(withTimeInterval: 0.4, repeats: false) { _ in
                    stepTimer = Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { _ in
                        guard session.paused else { stopStepping(); return }
                        session.stepFrame()
                    }
                }
            }
            .onDisappear(perform: stopStepping)
            .accessibilityLabel("Step one frame")
            .accessibilityAddTraits(.isButton)
    }

    private func stopStepping() {
        stepTimer?.invalidate()
        stepTimer = nil
    }
}

struct BarIconButtonLabel: View {
    @Environment(\.palette) var palette
    let system: String
    var width: CGFloat = 34
    var body: some View {
        Image(systemName: system)
            .font(.system(size: 15, weight: .semibold))
            .foregroundColor(palette.chromeInk)
            .frame(width: width, height: 34)
            .barFace(active: false)
    }
}

/// The web's double (2x, rewind) and triple (fast-forward) triangles.
struct SpeedGlyph: View {
    @Environment(\.palette) var palette
    let count: Int
    let active: Bool
    var width: CGFloat = 34
    var backward = false

    var body: some View {
        Triangles(count: count)
            .fill(active ? palette.barOnInk : palette.chromeInk)
            .frame(width: count == 3 ? 18 : 15, height: 11)
            .rotationEffect(backward ? .degrees(180) : .zero)
            .frame(width: width, height: 34)
            .barFace(active: active)
            .contentShape(Rectangle())
    }

    struct Triangles: Shape {
        let count: Int
        func path(in r: CGRect) -> Path {
            var p = Path()
            let w = r.width / CGFloat(count)
            for i in 0..<count {
                let x = r.minX + CGFloat(i) * w
                p.move(to: CGPoint(x: x, y: r.minY))
                p.addLine(to: CGPoint(x: x + w, y: r.midY))
                p.addLine(to: CGPoint(x: x, y: r.maxY))
                p.closeSubpath()
            }
            return p
        }
    }
}

/// fps when it is not what the mode expects, or SLEEPING.
struct StatusReadout: View {
    @EnvironmentObject var session: GameSession
    @Environment(\.palette) var palette
    @Environment(\.horizontalSizeClass) var hSize
    @ObservedObject private var drive = DriveSync.shared

    var body: some View {
        if session.sleeping {
            Text("SLEEPING")
                .font(.system(size: 10, weight: .semibold, design: .monospaced))
                .foregroundColor(palette.barAccentC)
        } else if session.fpsUnusual {
            // The unit always shows: a bare number is not a reading (web
            // .fps-unit). A phone's bar sets it smaller beside the number,
            // or under it beside the sync icon or wherever the bar is short
            // of room (an SE with a tilt cart's button and the channel-mute
            // pill), so no button moves. Each form is as wide as four
            // digits whatever the reading, so the room alone picks it: 999
            // and 1000 never flip it, nor move what sits beside it.
            let n = String(session.fps)
            ZStack {
                if hSize == .regular {
                    Text(n + " fps").font(.system(size: 11, design: .monospaced))
                } else if drive.linked && drive.status != .idle {
                    sized(stacked) { stacked(n) }
                } else {
                    ViewThatFits(in: .horizontal) {
                        sized(inline) { inline(n) }
                        sized(stacked) { stacked(n) }
                    }
                }
            }
            .foregroundColor(palette.statusInk)
            .lineLimit(1)
            .fixedSize(horizontal: hSize == .regular, vertical: true)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(n + " fps")
            .accessibilityAddTraits(.isStaticText)
        }
    }

    /// The unit beside the number, a size smaller.
    private func inline(_ n: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 2) {
            Text(n).font(.system(size: 11, design: .monospaced))
            Text("fps").font(.system(size: 10, design: .monospaced))
        }
    }

    /// The unit under the number, smaller and fainter.
    private func stacked(_ n: String) -> some View {
        VStack(spacing: 0) {
            Text(n).font(.system(size: 11, design: .monospaced))
            Text("fps").font(.system(size: 9, design: .monospaced))
                .foregroundColor(palette.textFaint)
        }
    }

    /// A form at the width of its four-digit reading (a hidden template),
    /// the real one right-aligned in it.
    private func sized<V: View>(_ form: (String) -> V, _ real: () -> V) -> some View {
        ZStack(alignment: .trailing) {
            form("0000").hidden().accessibilityHidden(true)
            real()
        }
    }
}

/// Mute button + slider (0–100, step 5). In game on phones the slider lives
/// in the menu instead. Muted, only the glyph changes: people play muted for
/// good, and a lit button would sit in the bar the whole time.
struct VolumeControl: View {
    @EnvironmentObject var settings: Settings
    @Environment(\.palette) var palette
    var showSlider: Bool
    var sliderWidth: CGFloat = 96

    var body: some View {
        HStack(spacing: 4) {
            BarIconButton(system: settings.silent ? "speaker.slash.fill" : "speaker.wave.2.fill",
                          label: settings.muted ? "Unmute" : "Mute") {
                settings.toggleMute()
            }
            if showSlider {
                VolumeSlider(silentInk: palette.chromeInkDim)
                    .frame(width: sliderWidth)
            }
        }
    }
}

/// The volume range (web .vol-range): a thin track and a small thumb, so it
/// fits the 64 pt phone home bar as well as the menu row.
struct VolumeSlider: View {
    @EnvironmentObject var settings: Settings
    @Environment(\.palette) var palette
    /// Its colour while silent, where it keeps the level sound comes back
    /// at (web .vol-range.muted): the dim ink of what it sits on.
    let silentInk: Color

    var body: some View {
        GeometryReader { geo in
            let w = geo.size.width
            let f = CGFloat(settings.volume) / 100
            ZStack(alignment: .leading) {
                Capsule().fill(palette.surface3).frame(height: 4)
                Capsule().fill(settings.silent ? silentInk.opacity(0.55) : palette.accent)
                    .frame(width: max(4, w * f), height: 4)
                Circle()
                    .fill(settings.silent ? silentInk : palette.accent2)
                    .overlay(Circle().stroke(palette.accentInk.opacity(0.35), lineWidth: 1))
                    .frame(width: 14, height: 14)
                    .offset(x: (w - 14) * f)
            }
            .frame(height: geo.size.height)
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance: 0).onChanged { v in
                let x = min(max(0, v.location.x - 7), w - 14) / max(1, w - 14)
                settings.volume = Int((x * 20).rounded()) * 5
                if settings.muted && settings.volume > 0 { settings.muted = false }
            })
        }
        .frame(height: 30)
        .accessibilityElement()
        .accessibilityLabel("Volume")
        .accessibilityValue("\(settings.volume)")
        .accessibilityAdjustableAction { dir in
            switch dir {
            case .increment: settings.volume = min(100, settings.volume + 5)
            case .decrement: settings.volume = max(0, settings.volume - 5)
            @unknown default: break
            }
        }
    }
}

// MARK: - The in-game menu

/// The game's menu (web #menu-dropdown), in order. A phone held upright has
/// it as a sheet over the touch controls, under the thumbs, with the picture
/// left in view; elsewhere it drops from the bar's hamburger. On a phone,
/// either way up, its rows go in two columns, so none needs a scroll.
struct GameMenu: View {
    enum Form {
        case sheet, sideways, dropdown

        init(h: UserInterfaceSizeClass?, v: UserInterfaceSizeClass?) {
            self = v == .compact ? .sideways : h == .compact ? .sheet : .dropdown
        }
    }

    let form: Form
    /// The height under the status area, down to the home indicator's inset.
    let room: CGFloat
    /// That inset: the sheet's panel runs down through it.
    var safeBottom: CGFloat = 0

    @EnvironmentObject var model: AppModel
    @EnvironmentObject var session: GameSession
    @EnvironmentObject var settings: Settings
    @Environment(\.palette) var palette
    @Environment(\.horizontalSizeClass) var hSize
    @State private var captureOpen = false
    @State private var disconnectArmed = false
    @ObservedObject private var clips = ClipExporter.shared
    @ObservedObject private var link = NetLink.shared
    /// The sheet follows a drag on its handle; let go short, it comes back.
    @GestureState(resetTransaction: Transaction(animation: Motion.arrive(Motion.quick)))
    private var pulled: CGFloat = 0

    var body: some View {
        Group {
            if form == .sheet { sheet } else { dropdown }
        }
        // A dialog to VoiceOver: the game behind is out of reach, and
        // the two-finger scrub closes it.
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .accessibilityAction(.escape) { model.closeMenu() }
        .environment(\.padScope, "menu")
    }

    private var dropdown: some View {
        ScrollViewReader { proxy in
            ScrollView {
                Group {
                    if form == .sideways { columns } else { list }
                }
                .padding(6)
            }
            .padScrollFollow(proxy)
        }
        .frame(width: form == .sideways ? 380 : 252)
        // As tall as its items, up to the room under the bar (web
        // max-height: 100dvh - bar - 20px), and it scrolls past that
        // (Capture's own items, opened, on a phone held sideways).
        .frame(maxHeight: max(120, room - 56 - 10))
        .fixedSize(horizontal: false, vertical: true)
        .background(RoundedRectangle(cornerRadius: 14).fill(palette.surface1))
        .overlay(RoundedRectangle(cornerRadius: 14).stroke(palette.border2, lineWidth: 1))
        .shadow(color: .black.opacity(0.45), radius: 24, y: 10)
        .padding(.top, 56)
        .padding(.leading, hSize == .regular ? 120 : 10)
    }

    private var sheet: some View {
        let shape = UnevenRoundedRectangle(topLeadingRadius: 18, topTrailingRadius: 18)
        return VStack(spacing: 0) {
            Capsule().fill(palette.textFaint.opacity(0.45))
                .frame(width: 36, height: 4)
                .frame(maxWidth: .infinity)
                .frame(height: 18)
                .contentShape(Rectangle())
                .gesture(DragGesture(minimumDistance: 4, coordinateSpace: .global)
                    .updating($pulled) { v, pulled, _ in pulled = max(0, v.translation.height) }
                    .onEnded { v in
                        if v.translation.height > 60 || v.predictedEndTranslation.height > 160 { model.closeMenu() }
                    })
                .accessibilityHidden(true)
            ScrollViewReader { proxy in
                ScrollView {
                    columns
                        .padding(.horizontal, 12)
                        .padding(.bottom, 12)
                }
                .bounceOnlyIfScrolling()
                .padScrollFollow(proxy)
            }
        }
        // The bar stays in reach above it.
        .frame(maxHeight: max(120, room - PlayGeometry.barHeight - 8))
        .fixedSize(horizontal: false, vertical: true)
        .padding(.bottom, safeBottom)
        .background(shape.fill(palette.surface1).ignoresSafeArea(edges: .horizontal))
        .overlay(shape.stroke(palette.border2, lineWidth: 1).ignoresSafeArea(edges: .horizontal))
        .shadow(color: .black.opacity(0.45), radius: 24, y: -6)
        .offset(y: pulled)
    }

    // MARK: rows

    private enum Row: Hashable {
        case library, states, saves, capture, link, cheats, settings, report

        /// A rule parts the groups where the rows are one list.
        var group: Int {
            switch self {
            case .library: return 0
            case .states, .saves, .capture: return 1
            case .link, .cheats, .settings: return 2
            case .report: return 3
            }
        }
    }

    /// No link or second player: the game's own states, saves and speed.
    private var solo: Bool { !(link.linked || session.twoPlayer) }

    private var rows: [Row] {
        var r: [Row] = [.library]
        if solo { r += [.states, .saves, .capture] }
        // The link cable and the cheat engines are the GB/GBA cores' (web
        // body.nds-mode #net-connect, #open-cheats).
        if !session.twoPlayer && !session.isNDS { r.append(.link) }
        if solo && !session.isNDS { r.append(.cheats) }
        return r + [.settings, .report]
    }

    /// One list (iPad): the quick row, then the rows in their groups.
    private var list: some View {
        let rows = self.rows
        return VStack(alignment: .leading, spacing: 2) {
            if solo { quickRow }
            ForEach(Array(rows.enumerated()), id: \.element) { i, r in
                if i > 0 && rows[i - 1].group != r.group { sep }
                row(r)
            }
        }
    }

    /// Two columns (a phone): the quick row, the rows read down the left
    /// column and then the right, the volume last.
    private var columns: some View {
        let rows = self.rows
        let half = (rows.count + 1) / 2
        return VStack(alignment: .leading, spacing: form == .sheet ? 8 : 4) {
            if solo { quickRow }
            VStack(spacing: 0) {
                HStack(alignment: .top, spacing: 8) {
                    ForEach([rows.prefix(half), rows.dropFirst(half)], id: \.first) { part in
                        VStack(alignment: .leading, spacing: 0) {
                            ForEach(Array(part), id: \.self) { row($0) }
                        }
                        .frame(maxWidth: .infinity, alignment: .topLeading)
                    }
                }
                // Capture's own items, under both columns.
                if rows.contains(.capture) {
                    captureFold { captureGrid.padding(.top, 4) }
                }
            }
            // The bar has no room for the slider there.
            if hSize != .regular {
                HStack(spacing: 10) {
                    // The waves' width either way, so the slider stays put.
                    Image(systemName: "speaker.wave.2").hidden()
                        .overlay(alignment: .leading) {
                            Image(systemName: settings.silent ? "speaker.slash" : "speaker.wave.2")
                        }
                        .foregroundColor(palette.textDim)
                    VolumeSlider(silentInk: palette.textDim)
                }
                .padding(.horizontal, 12)
                .frame(height: 44)
                .overlay(alignment: .top) { Rectangle().fill(palette.border).frame(height: 1) }
            }
        }
    }

    @ViewBuilder private func row(_ r: Row) -> some View {
        switch r {
        case .library: item("house", "Library") { model.showMainMenu() }
        case .states: item("square.grid.2x2", "Save States") { model.openSheet(.states) }
        case .saves: item("folder", "Manage Saves") { model.openSheet(.saves) }
        case .capture:
            if form == .dropdown {
                VStack(alignment: .leading, spacing: 0) {
                    captureToggle
                    captureFold {
                        VStack(alignment: .leading, spacing: 2) {
                            ForEach(shots, id: \.self) { shot($0, sub: true) }
                        }
                        .padding(.top, 2)
                    }
                }
            } else {
                captureToggle
            }
        case .link: linkItem
        case .cheats: item("star", "Cheats") { model.openSheet(.cheats) }
        case .settings: item("gearshape", "Settings") { model.openSheet(.settings(section: nil)) }
        case .report: item("ladybug", "Report a Bug") { model.openSheet(.report) }
        }
    }

    /// Link Cable, or while linked a two-step Disconnect (a mis-tap would
    /// end the session for both).
    @ViewBuilder private var linkItem: some View {
        if link.linked {
            item("cable.connector", disconnectArmed ? "Disconnect?" : "Disconnect",
                 armed: disconnectArmed, focusID: "menu:disconnect") {
                if disconnectArmed {
                    disconnectArmed = false
                    model.closeMenu()
                    link.disconnect()
                } else {
                    disconnectArmed = true
                    Haptic.warning()
                    DispatchQueue.main.asyncAfter(deadline: .now() + 3.5) { disconnectArmed = false }
                }
            }
        } else {
            item("cable.connector", "Link Cable") { link.openSheet() }
        }
    }

    private var captureToggle: some View {
        item("camera", "Capture", trailing: captureOpen ? "chevron.down" : "chevron.right",
             dot: model.newPrints) {
            withAnimation(Motion.arrive(Motion.quick)) { captureOpen.toggle() }
        }
    }

    /// Capture's own items once opened, shown only as far as the room made
    /// for them has grown: none is drawn over the rows still moving apart.
    private func captureFold<V: View>(@ViewBuilder _ items: () -> V) -> some View {
        VStack(spacing: 0) {
            if captureOpen { items().transition(.opacity) }
        }
        .frame(maxWidth: .infinity, alignment: .top)
        .clipped()
    }

    private enum Shot: Hashable { case screenshot, record, clip, prints }

    private var shots: [Shot] {
        var s: [Shot] = [.screenshot]
        // Clip that! replays the GB/GBA core's history; Record goes with
        // it (web body.nds-mode #clip-last, #record-clip).
        if !session.isNDS { s += [.record, .clip] }
        if !PrintStore.all().isEmpty { s.append(.prints) }
        return s
    }

    @ViewBuilder private func shot(_ s: Shot, sub: Bool) -> some View {
        switch s {
        case .screenshot: item("camera.viewfinder", "Screenshot", sub: sub) { Share.screenshot() }
        case .record:
            item(clips.recording ? "stop.circle.fill" : "record.circle",
                 clips.recording ? "Stop Recording" : "Record", sub: sub,
                 tint: clips.recording ? palette.danger : nil) {
                model.closeMenu()
                clips.toggleRecording()
            }
        case .clip: item("film.stack", "Clip that!", sub: sub) { model.openSheet(.clip) }
        case .prints:
            item("printer", "Printed Photos", sub: sub, dot: model.newPrints) { model.openSheet(.prints) }
        }
    }

    /// Two across (a phone), on a ground of their own (web #capture-sub).
    private var captureGrid: some View {
        let shots = self.shots
        return VStack(spacing: 0) {
            ForEach(Array(stride(from: 0, to: shots.count, by: 2)), id: \.self) { i in
                HStack(spacing: 8) {
                    shot(shots[i], sub: false)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    // An odd one out keeps to its column.
                    Group {
                        if i + 1 < shots.count { shot(shots[i + 1], sub: false) } else { Color.clear.frame(height: 1) }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
        .background(RoundedRectangle(cornerRadius: 8).fill(palette.surface2))
    }

    private var quickRow: some View {
        HStack(spacing: form == .sheet ? 8 : 6) {
            quick("tray.and.arrow.down", "Save", "Quick Save") {
                if session.saveState(slot: 0) { model.toast("State saved"); Haptic.success() }
                model.closeMenu()
            }
            quick("tray.and.arrow.up", "Load", "Quick Load") {
                if session.loadState(slot: 0) { Haptic.success() }
                model.closeMenu()
            }
            if settings.rewind {
                quick("film", "Rewind", "Rewind to a Moment") { model.openSheet(.rewind) }
            }
            quick("tortoise", "Slow", "Slow Motion", active: session.speed == .slow) {
                session.toggleSlowMotion()
            }
        }
        .padding(.bottom, form == .dropdown ? 4 : 0)
    }

    private var sep: some View {
        Rectangle().fill(palette.border).frame(height: 1).padding(.vertical, 4)
    }

    /// `short` is drawn under the glyph; `label` is the action's whole name.
    private func quick(_ icon: String, _ short: String, _ label: String, active: Bool = false,
                       action: @escaping () -> Void) -> some View {
        Button(action: action) {
            VStack(spacing: 4) {
                Image(systemName: icon)
                    .font(.system(size: 16, weight: .medium))
                    .frame(height: 19)
                Text(short)
                    .font(.system(size: 10.5, weight: .medium))
                    .lineLimit(1)
            }
            .foregroundColor(active ? palette.accent : palette.text)
            .frame(maxWidth: .infinity)
            .frame(height: form == .sheet ? 56 : 52)
            .background(RoundedRectangle(cornerRadius: 10)
                .fill(active ? palette.accentTintTop : palette.surface2))
            .overlay(RoundedRectangle(cornerRadius: 10)
                .stroke(active ? palette.accent.opacity(0.5) : palette.border, lineWidth: 1))
        }
        .accessibilityLabel(label)
        .padFocus("quick:" + label, radius: 10, press: action)
    }

    /// `tint`: the glyph and label's colour (Stop Recording's red). `armed`:
    /// waiting for its second tap, in the one armed look (its glyph takes
    /// the ink with the label).
    /// `focusID`: the row's controller key where its label changes (the
    /// armed Disconnect asks "Disconnect?"), so the focus stays on it and a
    /// second press confirms.
    private func item(_ icon: String, _ label: String, trailing: String? = nil, sub: Bool = false,
                      dot: Bool = false, tint: Color? = nil, armed: Bool = false, focusID: String? = nil,
                      action: @escaping () -> Void) -> some View {
        let tint = armed ? palette.dangerInk : tint
        return Button(action: action) {
            HStack(spacing: 12) {
                Image(systemName: icon)
                    .font(.system(size: 15))
                    .frame(width: 22)
                    .foregroundColor(tint ?? palette.textDim)
                // Half the width holds every label but, on the narrowest
                // phone, the longest: that one shrinks a little.
                Text(label)
                    .font(.system(size: 14, weight: armed ? .semibold : .medium))
                    .foregroundColor(tint ?? palette.text)
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)
                if dot { Circle().fill(palette.accent).frame(width: 6, height: 6) }
                Spacer(minLength: 0)
                if let trailing {
                    Image(systemName: trailing)
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundColor(palette.textFaint)
                }
            }
            .padding(.leading, sub ? 26 : 12)
            .padding(.trailing, 12)
            .frame(height: form == .sheet ? 48 : 42)
            .armedFill(armed, RoundedRectangle(cornerRadius: 8))
            .contentShape(Rectangle())
        }
        .padFocus(focusID ?? "menu:" + label, armed: armed, press: action)
    }
}

extension Share {
    /// The console's own picture at 4x (no filters, colour correction or
    /// border; a black-and-white game in the shade palette, as on screen),
    /// as the web's screenshot (the menu, F9).
    static func screenshot() {
        ShotFlash.shared.fire()
        if GameSession.shared.isNDS { GameRenderer.shared.syncNdsScreens() }
        guard let g = GameSession.shared.game, let fb = dingbat_framebuffer() else { return }
        let w = Int(dingbat_fb_width()), h = Int(dingbat_fb_height())
        guard let img = GameSession.bgr555Image(UnsafeRawPointer(fb), width: w, height: h,
                                                shades: GameSession.pictureShades()) else { return }
        let size = CGSize(width: w * 4, height: h * 4)
        let fmt = UIGraphicsImageRendererFormat()
        fmt.scale = 1
        let big = UIGraphicsImageRenderer(size: size, format: fmt).image { ctx in
            ctx.cgContext.interpolationQuality = .none
            img.draw(in: CGRect(origin: .zero, size: size))
        }
        guard let png = big.pngData() else { return }
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("\(g.stem).png")
        try? png.write(to: url)
        Share.present([url])
    }
}

/// UIActivityViewController from SwiftUI (exports: screenshots, saves,
/// states, prints, bug reports). `done` hears where the items went once the
/// sheet has sent them (not on a cancel).
enum Share {
    static func present(_ items: [Any], done: ((UIActivity.ActivityType?) -> Void)? = nil) {
        guard let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene,
              var top = scene.windows.first(where: { $0.isKeyWindow })?.rootViewController else { return }
        while let p = top.presentedViewController { top = p }
        let vc = UIActivityViewController(activityItems: items, applicationActivities: nil)
        if let done {
            vc.completionWithItemsHandler = { type, completed, _, _ in
                if completed { DispatchQueue.main.async { done(type) } }
            }
        }
        vc.popoverPresentationController?.sourceView = top.view
        vc.popoverPresentationController?.sourceRect = CGRect(x: top.view.bounds.midX, y: 60, width: 1, height: 1)
        top.present(vc, animated: true)
    }
}
