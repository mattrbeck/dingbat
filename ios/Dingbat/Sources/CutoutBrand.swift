import SwiftUI
import UIKit

/// The logo and name behind the notch or Dynamic Island while a game is
/// played upright: out of sight on the phone, and in the system's own
/// screenshots and recordings, which have no cut-out. iOS tells an app of a
/// screenshot only once it is taken, so they are there all along.
///
/// They hang from the window, not the play screen: a tall sheet slides the
/// page behind it down, and would bring them out from under the cut-out.
struct CutoutBrand: UIViewRepresentable {
    /// The play area (PhoneCutout.rect: the whole screen, held upright).
    let size: CGSize
    let ink: Color

    func makeUIView(context: Context) -> Anchor { Anchor() }

    func updateUIView(_ v: Anchor, context: Context) {
        v.brand.name.textColor = UIColor(ink)
        v.size = size
    }

    /// Puts the brand in the window it is in, and keeps it out of sight
    /// whenever the cut-out may not cover it.
    final class Anchor: UIView {
        let brand = BrandView()
        var size = CGSize.zero { didSet { if size != oldValue { settle() } } }
        private var showing: DispatchWorkItem?

        /// A turn of the phone and the way back from the app switcher still
        /// move the whole screen for a while after UIKit says they are over.
        private static let settling = 0.6

        override init(frame: CGRect) {
            super.init(frame: frame)
            isUserInteractionEnabled = false
            let nc = NotificationCenter.default
            // The app switcher and the swipe home shrink the screen.
            nc.addObserver(self, selector: #selector(hide), name: UIApplication.willResignActiveNotification, object: nil)
            nc.addObserver(self, selector: #selector(settle), name: UIApplication.didBecomeActiveNotification, object: nil)
        }

        required init?(coder: NSCoder) { fatalError() }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            brand.removeFromSuperview()
            window?.addSubview(brand)
            settle()
        }

        @objc private func hide() {
            showing?.cancel()
            brand.isHidden = true
        }

        @objc private func settle() {
            hide()
            guard window != nil, let cut = PhoneCutout.rect(screen: size) else { return }
            brand.place(in: cut)
            let show = DispatchWorkItem { [weak self] in
                guard UIApplication.shared.applicationState == .active else { return }
                self?.brand.isHidden = false
            }
            showing = show
            DispatchQueue.main.asyncAfter(deadline: .now() + Self.settling, execute: show)
        }
    }

    final class BrandView: UIView {
        let name = UILabel()
        private let bat = UIImageView(image: UIImage(named: "Logo"))

        init() {
            super.init(frame: .zero)
            isUserInteractionEnabled = false
            accessibilityElementsHidden = true
            bat.layer.magnificationFilter = .nearest
            name.text = "dingbat"
            addSubview(bat)
            addSubview(name)
        }

        required init?(coder: NSCoder) { fatalError() }

        /// As the home bar has them, or smaller in a narrow island: the bat
        /// at 3 or 2 screen pixels to the art pixel.
        func place(in cut: PhoneCutout.Rect) {
            let roomy = cut.size.width >= 120
            let art: CGFloat = roomy ? 1 : 2 / 3, gap: CGFloat = roomy ? 8 : 6
            name.font = .systemFont(ofSize: roomy ? 15 : 13, weight: .bold)
            name.sizeToFit()
            bat.bounds.size = CGSize(width: LaunchIntro.logo.width * art, height: LaunchIntro.logo.height * art)
            let w = bat.bounds.width + gap + name.bounds.width
            let px = UIScreen.main.scale
            func snap(_ v: CGFloat) -> CGFloat { (v * px).rounded() / px }
            transform = .identity
            frame = CGRect(origin: cut.origin, size: cut.size)
            bat.frame.origin = CGPoint(x: snap((cut.size.width - w) / 2), y: snap((cut.size.height - bat.bounds.height) / 2))
            name.frame.origin = CGPoint(x: bat.frame.maxX + gap, y: snap((cut.size.height - name.bounds.height) / 2))
            // Display Zoom: everything about the screen's top left corner.
            center = CGPoint(x: center.x * cut.zoom, y: center.y * cut.zoom)
            transform = CGAffineTransform(scaleX: cut.zoom, y: cut.zoom)
        }
    }
}
