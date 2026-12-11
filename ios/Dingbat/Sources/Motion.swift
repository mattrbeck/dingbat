// The app's motion scale (the web's --t-* and --ease-* tokens): five durations
// and two curves. What arrives or moves takes `arrive`; what leaves takes
// `leave`, one step shorter than it came. The picture flights' power-on, the
// home rise, the controls' rise, the launch intro, every loop and the
// switch's spring keep their own timings.
import SwiftUI
import UIKit

enum Motion {
    #if DEBUG
    /// `-motion-slow N`: N times slower, for screenshots and ios/e2e/uitest.
    static let slow: Double = {
        let a = ProcessInfo.processInfo.arguments
        guard let i = a.firstIndex(of: "-motion-slow"), i + 1 < a.count else { return 1 }
        return Double(a[i + 1]) ?? 1
    }()
    #else
    static let slow = 1.0
    #endif

    /// A button's release, small things leaving.
    static let press = 0.09 * slow
    /// Menus, popovers, fades, lit states.
    static let quick = 0.14 * slow
    /// Dialogs, thumbnails, a tile arriving, one screen for another.
    static let base = 0.22 * slow
    /// Grid reflow, Settings panes, a carousel's page.
    static let move = 0.30 * slow
    /// A picture's flight between a tile and the screen (Flights).
    static let flight = 0.46

    /// Arriving or moving: cubic-bezier(.2, .8, .2, 1).
    static func arrive(_ d: Double) -> Animation { .timingCurve(0.2, 0.8, 0.2, 1, duration: d) }
    /// Leaving: cubic-bezier(.4, 0, 1, 1).
    static func leave(_ d: Double) -> Animation { .timingCurve(0.4, 0, 1, 1, duration: d) }
    /// A pressed look or a flash letting go: most of it at once, the rest
    /// settling (the web's ease-out).
    static func letGo(_ d: Double = press) -> Animation { .easeOut(duration: d) }

    /// Shown in `d`, hidden a step sooner.
    static func shown(_ on: Bool, _ d: Double = quick) -> Animation {
        on ? arrive(d) : leave(d > base ? base : d > quick ? quick : press)
    }

    /// Reduce Motion: nothing moves, grows, flashes or dims its way in. A
    /// plain fade may stay.
    static var reduced: Bool { UIAccessibility.isReduceMotionEnabled }

    /// `withAnimation` for a change that moves things: at once under Reduce
    /// Motion.
    static func moving(_ a: Animation, _ body: () -> Void) {
        withAnimation(reduced ? nil : a, body)
    }

    #if DEBUG
    /// Which tagged animations have been drawn part-way through, and how
    /// dark the picture's veil is: what ios/e2e/uitest reads back through
    /// DebugEvents to tell an animation from a cut.
    static var seen: Set<String> = []
    static var veil = 0.0
    #endif
}

/// A dropdown's way in and out: a fade and, unless Reduce Motion is on, a
/// slight growth from its corner.
private struct Pop: ViewModifier, Animatable {
    var k: Double
    let anchor: UnitPoint
    let grows: Bool
    let tag: String

    var animatableData: Double {
        get { k }
        set {
            k = newValue
            #if DEBUG
            if newValue > 0.05 && newValue < 0.95 {
                Motion.seen.insert(tag)
                if grows { Motion.seen.insert(tag + "-grows") }
            }
            #endif
        }
    }

    func body(content: Content) -> some View {
        content
            .scaleEffect(grows ? 0.97 + 0.03 * k : 1, anchor: anchor)
            .opacity(k)
    }
}

/// A sheet's way in and out, seen by the debug probe: it slides (the move is
/// the transition's other half), or under Reduce Motion fades.
private struct Rise: ViewModifier, Animatable {
    var k: Double
    let slides: Bool
    let tag: String

    var animatableData: Double {
        get { k }
        set {
            k = newValue
            #if DEBUG
            if newValue > 0.05 && newValue < 0.95 {
                Motion.seen.insert(tag)
                if slides { Motion.seen.insert(tag + "-grows") }
            }
            #endif
        }
    }

    func body(content: Content) -> some View { content.opacity(slides ? 1 : k) }
}

extension AnyTransition {
    /// Up from the bottom edge and back down to it; a fade under Reduce
    /// Motion. `tag` as for `pop`.
    static func rise(tag: String) -> AnyTransition {
        let slides = !Motion.reduced
        func at(_ k: Double, _ dir: String) -> Rise { Rise(k: k, slides: slides, tag: tag + dir) }
        let seen = AnyTransition.asymmetric(insertion: .modifier(active: at(0, "-in"), identity: at(1, "-in")),
                                            removal: .modifier(active: at(0, "-out"), identity: at(1, "-out")))
        return slides ? seen.combined(with: .move(edge: .bottom)) : seen
    }

    /// `tag` names it to the debug probe (Motion.seen: "<tag>-in", "-out").
    static func pop(from anchor: UnitPoint, tag: String) -> AnyTransition {
        let grows = !Motion.reduced
        func at(_ k: Double, _ dir: String) -> Pop { Pop(k: k, anchor: anchor, grows: grows, tag: tag + dir) }
        return .asymmetric(insertion: .modifier(active: at(0, "-in"), identity: at(1, "-in")),
                           removal: .modifier(active: at(0, "-out"), identity: at(1, "-out")))
    }

    /// Fades and settles from `scale`, or only fades under Reduce Motion.
    static func settle(from scale: CGFloat) -> AnyTransition {
        Motion.reduced ? .opacity : .scale(scale: scale).combined(with: .opacity)
    }
}

/// A black veil over the picture alone (the web dims its canvas with a
/// filter): a paused or link-held game, deeper under the away card. Never in
/// a screenshot, clip, thumbnail or tile picture: those read the core's own
/// frame. Nothing is drawn over the picture while the game runs.
struct PictureVeil: View {
    static let paused = 0.22
    static let away = 0.55

    let level: Double

    /// Paused with the picture left alone: no sheet up (Settings shows its
    /// choices on it), no frames stepped by hand since the pause, and not
    /// the pause that goes home (the picture leaves as it was).
    static func held(_ session: GameSession, _ model: AppModel) -> Bool {
        session.paused && !session.stepping && model.screen == .play
            && model.sheet == nil && !model.sheetPausedGame
    }

    var body: some View {
        #if DEBUG
        let _ = (Motion.veil = level)
        #endif
        ZStack {
            if level > 0 {
                Color.black.opacity(level).transition(.opacity)
            }
        }
        .animation(Motion.reduced ? nil : Motion.shown(level > 0), value: level)
        .allowsHitTesting(false)
    }
}

/// One soft white flash over the picture as a screenshot is taken (the
/// screenshot is the core's frame, so the flash is never in it).
final class ShotFlash: ObservableObject {
    static let shared = ShotFlash()
    @Published private(set) var count = 0
    func fire() { if !Motion.reduced { count += 1 } }
}

struct ShotFlashView: View {
    @ObservedObject private var flash = ShotFlash.shared

    var body: some View {
        ZStack {
            // Each shot is a new view: it appears lit and lets go.
            if flash.count > 0 { Once().id(flash.count) }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private struct Once: View {
        @State private var lit = true
        var body: some View {
            Color.white
                .opacity(lit ? 0.18 : 0)
                .onAppear { withAnimation(Motion.letGo(Motion.base)) { lit = false } }
        }
    }
}
