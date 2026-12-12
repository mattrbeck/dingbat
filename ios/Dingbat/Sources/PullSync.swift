// Pull down on the home screen to sync with Drive while signed in (the
// account menu's Sync now). The bat winds up as the page comes down, flaps
// while Drive syncs and settles when it is done. It stands in for the
// system's refresh control, which cannot draw a picture of its own.
//
// Over the big brand, its logo is the bat. Without it (a hero heads the
// page, or the bar holds the brand) the gap above the page gets a bat of
// its own, coming out from under the bar.
import SwiftUI
import UIKit

final class PullSync: NSObject, ObservableObject {
    static let shared = PullSync()

    /// Pull this far and let go to sync: less on a short page (a phone held
    /// sideways), where the scroll view's rubber band gives less.
    private(set) var threshold: CGFloat = 96

    enum Phase { case idle, pulling, syncing, done, closing }

    @Published private(set) var phase = Phase.idle
    /// The gap above the page as drawn: the pull, plus `hold`.
    @Published private(set) var gap: CGFloat = 0
    /// The room the page keeps above itself while Drive syncs.
    @Published private(set) var hold: CGFloat = 0
    /// Past the threshold with the finger still down.
    @Published private(set) var armed = false
    /// When `phase` began.
    private(set) var since = Date()

    /// The gap draws its own bat (no big brand on the page).
    var ownBat = false
    private var rest: CGFloat { ownBat ? 104 : 44 }

    /// How far the scroll view is from its top: under 0 while pulled down.
    private var y: CGFloat = 0
    private var releasedAt: CGFloat = 0
    private var synced = false
    private var link: CADisplayLink?

    // MARK: from the scroll view

    func scrolled(_ y: CGFloat, height: CGFloat, dragging: Bool) {
        self.y = y
        if phase == .idle {
            guard dragging, y < 0, DriveSync.shared.linked else { return }
            threshold = min(96, max(56, height * 0.2))
            set(.pulling)
        }
        if phase == .pulling {
            let over = max(0, -y)
            let arm = dragging && over >= threshold
            if arm && !armed { Haptic.selection() }
            if arm != armed { armed = arm }
            if over == 0 { set(.idle) }
        }
        draw()
    }

    func released() {
        guard phase == .pulling, -y >= threshold else { return }
        releasedAt = -y
        armed = false
        synced = false
        set(.syncing)
        let l = CADisplayLink(target: self, selector: #selector(tick))
        l.add(to: .main, forMode: .common)
        link = l
        Task { @MainActor in
            await DriveSync.shared.runFullSync()
            self.synced = true
        }
    }

    // MARK: the clock

    @objc private func tick() {
        let t = Date().timeIntervalSince(since)
        switch phase {
        case .syncing:
            // The page settles from where it was let go to its rest; the
            // scroll view's own bounce covers what it still holds.
            let u = 1 - pow(1 - min(1, t / 0.22), 3)
            let want = releasedAt + (rest - releasedAt) * u
            setHold(min(rest, max(0, want - max(0, -y))))
            // Onto the settling beat from the logo's own frame, a full flap in.
            if synced, t >= 0.9, loopFrame(t) == 0 { set(.done) }
        case .done:
            setHold(rest)
            if t >= 0.7 { set(.closing) }
        case .closing:
            let u = min(1, t / 0.36)
            let ease = u < 0.5 ? 4 * u * u * u : 1 - pow(-2 * u + 2, 3) / 2
            setHold(rest * (1 - ease))
            if u >= 1 {
                link?.invalidate()
                link = nil
                set(.idle)
            }
        case .idle, .pulling:
            break
        }
        draw()
    }

    private func set(_ p: Phase) {
        since = Date()
        phase = p
    }

    private func setHold(_ h: CGFloat) {
        if h != hold { hold = h }
    }

    private func draw() {
        let g = phase == .idle ? 0 : max(0, hold - y)
        if g != gap { gap = g }
    }

    // MARK: the picture

    private func loopFrame(_ t: Double) -> Int { (8 + Int(t * LaunchIntro.fps)) % 16 }

    /// The flap strip's frame: the pull draws the wings in over frames 0-8,
    /// letting go finishes the stroke, and the end is the settling beat.
    func frame(at now: Date) -> Int {
        let t = now.timeIntervalSince(since)
        switch phase {
        case .pulling: return Int((min(1, gap / threshold) * 8).rounded())
        case .syncing: return loopFrame(max(0, t))
        case .done:
            let n = Int(max(0, t) * LaunchIntro.fps)
            return n > 14 ? 0 : 16 + n
        case .idle, .closing: return 0
        }
    }

    /// The bat's own movement on top: a shiver while armed, a bob in flight.
    func sway(at now: Date) -> CGSize {
        let s = now.timeIntervalSinceReferenceDate
        if armed { return CGSize(width: Int(s * LaunchIntro.fps) % 2 == 0 ? 1 : -1, height: 0) }
        if phase == .syncing {
            let into = min(1, max(0, now.timeIntervalSince(since)) / 0.3)
            return CGSize(width: 0, height: (sin(s / 0.38) * 2 * into).rounded())
        }
        return .zero
    }

    var label: String {
        switch phase {
        case .pulling: return armed ? "Release to sync" : ""
        case .syncing: return DriveSync.Status.syncing.word
        case .done, .closing:
            let s = DriveSync.shared.status
            return s.stalled ? s.word : DriveSync.Status.done.word
        case .idle: return ""
        }
    }

    /// The picture changes with the clock, not only with the pull.
    var moving: Bool { armed || phase == .syncing || phase == .done || phase == .closing }
}

/// One frame of the flap strip at 2 points to the art pixel, still under
/// Reduce Motion.
private struct PullBat: View {
    @ObservedObject var pull: PullSync
    let now: Date
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let frames = LaunchIntroOverlay.frames
        let i = reduceMotion ? 0 : pull.frame(at: now)
        if i < frames.count {
            Image(uiImage: frames[i])
                .resizable()
                .interpolation(.none)
                .frame(width: LaunchIntro.box.width * 2, height: LaunchIntro.box.height * 2)
                .offset(reduceMotion ? .zero : pull.sway(at: now))
        }
    }
}

/// The gap the pull opens above the page: the words and, under a hero, the
/// bat. Lies over the scroll view's top.
struct PullSyncGap: View {
    @ObservedObject private var pull = PullSync.shared
    @Environment(\.palette) private var palette
    let ownBat: Bool

    var body: some View {
        Group {
            if pull.gap > 0 {
                TimelineView(.animation(minimumInterval: 1 / LaunchIntro.fps, paused: !pull.moving)) { tl in
                    ZStack(alignment: .top) {
                        if ownBat {
                            // The bat and the words, centred in the resting gap.
                            PullBat(pull: pull, now: tl.date).offset(y: (pull.gap - 82) / 2)
                        }
                        Text(pull.label)
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundColor(pull.armed ? palette.accent : palette.textDim)
                            .frame(height: 18)
                            .opacity(pull.phase == .closing ? max(0, 1 - tl.date.timeIntervalSince(pull.since) / 0.14) : 1)
                            .offset(y: pull.gap - 28)
                    }
                    .frame(maxWidth: .infinity)
                    .frame(height: pull.gap, alignment: .top)
                    .clipped()
                    // Edge to edge, as the bar over it is.
                    .background(palette.stage.opacity(ownBat ? 1 : 0).ignoresSafeArea(edges: .horizontal))
                }
            }
        }
        .allowsHitTesting(false)
        .onAppear { pull.ownBat = ownBat }
        .onChange(of: ownBat) { pull.ownBat = $0 }
    }
}

/// The brand's logo, which is the pull's bat while it is on the page.
struct BrandLogo: View {
    @ObservedObject private var pull = PullSync.shared

    var body: some View {
        let acting = pull.phase != .idle && !pull.ownBat
        Image("Logo")
            .resizable()
            .interpolation(.none)
            .aspectRatio(contentMode: .fit)
            // 42 x 19 art px at 2x: whole pixels.
            .frame(width: LaunchIntro.logo.width * 2)
            .opacity(acting ? 0 : 1)
            .overlay(alignment: .topLeading) {
                if acting {
                    TimelineView(.animation(minimumInterval: 1 / LaunchIntro.fps, paused: !pull.moving)) { tl in
                        PullBat(pull: pull, now: tl.date)
                    }
                    .offset(x: -LaunchIntro.logoAt.x * 2, y: -LaunchIntro.logoAt.y * 2)
                }
            }
    }
}

/// The room the page keeps while Drive syncs, at the top of the scroll
/// view's content, which is also where it finds the scroll view to watch.
struct PullSyncHold: View {
    @ObservedObject private var pull = PullSync.shared

    var body: some View {
        Probe().frame(height: pull.hold)
    }

    private struct Probe: UIViewRepresentable {
        func makeUIView(context: Context) -> ProbeView { ProbeView() }
        func updateUIView(_ view: ProbeView, context: Context) {}
    }

    private final class ProbeView: UIView {
        private weak var scroll: UIScrollView?
        private var watch: NSKeyValueObservation?

        override func didMoveToWindow() {
            super.didMoveToWindow()
            guard window != nil, scroll == nil else { return }
            var v = superview
            while let s = v, !(s is UIScrollView) { v = s.superview }
            guard let s = v as? UIScrollView else { return }
            scroll = s
            s.panGestureRecognizer.addTarget(self, action: #selector(panned(_:)))
            watch = s.observe(\.contentOffset) { s, _ in
                PullSync.shared.scrolled(s.contentOffset.y + s.adjustedContentInset.top,
                                         height: s.bounds.height, dragging: s.isTracking)
            }
        }

        @objc private func panned(_ g: UIPanGestureRecognizer) {
            if g.state == .ended || g.state == .cancelled { PullSync.shared.released() }
        }
    }
}
