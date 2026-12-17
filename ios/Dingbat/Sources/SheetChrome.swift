// The shared modal look (web .modal, styles.css "Modals"): a surface-1
// panel with a 17pt title and a close ×, rows of label + helper text with a
// control beside them, uppercase subheads with a rule, and the web's button
// family — plain, primary (accent), ghost, danger, and the two-tap confirm
// that arms red. Every sheet in StubsSheets' place is built from these.
import SwiftUI

enum SheetNav {
    /// Close whatever sheet is up; RootView resumes the game on dismiss.
    static func close() { AppModel.shared.sheet = nil }
}

/// Title bar + scrolling body on the modal surface. `fit`: the sheet is as
/// tall as its content (web: a short modal is a small box, not a page).
struct SheetChrome<Content: View, Actions: View>: View {
    let title: String
    var scroll = true
    var fit = false
    var onClose: () -> Void = SheetNav.close
    /// Buttons in the title's row, before the × (Save States held sideways).
    @ViewBuilder var actions: () -> Actions
    @ViewBuilder var content: () -> Content
    @Environment(\.palette) private var palette
    @State private var headerH: CGFloat = 0
    @State private var bodyH: CGFloat = 0

    var body: some View {
        let chrome = VStack(spacing: 0) {
            SheetHeader(title: title, onClose: onClose, leading: { EmptyView() }, trailing: actions)
                .background(GeometryReader { g in
                    Color.clear.onAppear { headerH = g.size.height }
                        .onChange(of: g.size.height) { headerH = $0 }
                })
            if scroll {
                ScrollViewReader { proxy in
                    ScrollView {
                        VStack(alignment: .leading, spacing: 0) { content() }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.horizontal, 22)
                            .padding(.top, 4)
                            .padding(.bottom, 28)
                            .background(GeometryReader { g in
                                Color.clear.onAppear { bodyH = g.size.height }
                                    .onChange(of: g.size.height) { bodyH = $0 }
                            })
                    }
                    .padScrollFollow(proxy)
                }
            } else {
                content()
            }
        }
        .foregroundColor(palette.text)
        .background(palette.surface1.ignoresSafeArea())
        .sheetToasts()
        if fit && scroll && bodyH > 0 {
            chrome.presentationDetents([.height(headerH + bodyH + 8)])
        } else {
            chrome
        }
    }
}

private struct WindowHeightKey: EnvironmentKey { static let defaultValue: CGFloat = 0 }

extension EnvironmentValues {
    /// The window's whole height, as the root measured it, in a sheet.
    var windowHeight: CGFloat {
        get { self[WindowHeightKey.self] }
        set { self[WindowHeightKey.self] = newValue }
    }
}

extension SheetChrome where Actions == EmptyView {
    init(title: String, scroll: Bool = true, fit: Bool = false, onClose: @escaping () -> Void = SheetNav.close,
         @ViewBuilder content: @escaping () -> Content) {
        self.init(title: title, scroll: scroll, fit: fit, onClose: onClose, actions: { EmptyView() }, content: content)
    }
}

extension View {
    /// The toast stack again, over the sheet: the one on the root view sits
    /// underneath it ("Saved to slot 2" must show while Save States is up),
    /// and hides while this one is up.
    func sheetToasts() -> some View {
        overlay(ToastStack(inSheet: true).environmentObject(AppModel.shared))
    }
}

/// web .modal h2 + .modal-close; `leading` holds the settings back chevron.
struct SheetHeader<Leading: View, Trailing: View>: View {
    let title: String
    var onClose: (() -> Void)?
    @ViewBuilder var leading: () -> Leading
    @ViewBuilder var trailing: () -> Trailing
    @Environment(\.palette) private var palette

    var body: some View {
        HStack(spacing: 6) {
            leading()
            Text(title)
                .font(.system(size: 17, weight: .bold))
                .foregroundColor(palette.text)
                .lineLimit(2)
            Spacer(minLength: 8)
            trailing()
            if let onClose { SheetCloseButton(action: onClose) }
        }
        .padding(.leading, 22)
        .padding(.trailing, 12)
        .padding(.top, 16)
        .padding(.bottom, 14)
    }
}

extension SheetHeader where Leading == EmptyView, Trailing == EmptyView {
    init(title: String, onClose: (() -> Void)?) {
        self.init(title: title, onClose: onClose, leading: { EmptyView() }, trailing: { EmptyView() })
    }
}

extension View {
    /// At least Apple's 44 pt to touch, around something drawn smaller; the
    /// layout keeps the drawn size. `width`/`height` are the drawn size.
    func touchTarget(width w: CGFloat, height h: CGFloat, min m: CGFloat = 44) -> some View {
        let dx = max(0, m - w) / 2, dy = max(0, m - h) / 2
        return padding(.horizontal, dx).padding(.vertical, dy)
            .contentShape(Rectangle())
            .padding(.horizontal, -dx).padding(.vertical, -dy)
    }
}

struct SheetCloseButton: View {
    let action: () -> Void
    @Environment(\.palette) private var palette

    var body: some View {
        Button(action: action) {
            Image(systemName: "xmark")
                .font(.system(size: 15, weight: .semibold))
                .foregroundColor(palette.textFaint)
                .frame(width: 36, height: 36)
                .touchTarget(width: 36, height: 36)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Close")
        .padFocus("close", press: action)
    }
}

// MARK: buttons

/// The one armed look (web :root .armed): a destructive control waiting for
/// its second tap, wherever it is and in every theme. The deeper red, its
/// border the fill's own, no glow (the red is the signal). Its ink is
/// `palette.dangerInk`, glyphs too, and the label goes semibold; each site
/// sets those, since only it knows its fonts.
struct ArmedFill<S: InsettableShape>: View {
    let shape: S
    @Environment(\.palette) private var palette

    var body: some View {
        shape.fill(LinearGradient(colors: [palette.dangerFillHi, palette.dangerFill],
                                  startPoint: .top, endPoint: .bottom))
            .overlay(shape.strokeBorder(palette.dangerFill, lineWidth: 1))
    }
}

extension View {
    /// The armed fill behind a control while `on`.
    func armedFill<S: InsettableShape>(_ on: Bool, _ shape: S) -> some View {
        background(Group { if on { ArmedFill(shape: shape) } })
    }

    /// A quiet text button that arms (Sign out everywhere, web .acct-links):
    /// dim until armed, then the one armed look. The fill bleeds past the
    /// text, its padding taken back outside it, so the layout is the same
    /// armed or not; a longer armed label shrinks to its one line.
    func armedLink(_ on: Bool) -> some View {
        modifier(ArmedLink(on: on))
    }
}

/// A quiet text button that arms (Sign out everywhere): the first tap asks
/// `question` in the armed look, with the warning haptic; a second within
/// 3.5 s runs `action`, as every other armed control (SheetConfirmButton).
struct ArmedLinkButton: View {
    let label: String
    let question: String
    let action: () -> Void
    @State private var armed = false
    @State private var armGen = 0

    var body: some View {
        Button(armed ? question : label, action: tap)
            .armedLink(armed)
            .padFocus("armlink:" + label, press: tap)
    }

    private func tap() {
        if !armed {
            armed = true
            Haptic.warning()
            armGen += 1
            let gen = armGen
            DispatchQueue.main.asyncAfter(deadline: .now() + 3.5) {
                if armGen == gen { armed = false }
            }
            return
        }
        armed = false
        action()
    }
}

private struct ArmedLink: ViewModifier {
    let on: Bool
    @Environment(\.palette) private var palette

    func body(content: Content) -> some View {
        content
            .fontWeight(on ? .semibold : nil)
            .lineLimit(1)
            .minimumScaleFactor(0.8)
            .foregroundColor(on ? palette.dangerInk : palette.textDim)
            .padding(.horizontal, 8)
            .padding(.vertical, 5)
            .armedFill(on, RoundedRectangle(cornerRadius: 6))
            .padding(.horizontal, -8)
            .padding(.vertical, -5)
    }
}

/// web .button / .button-primary / .button-ghost / .button-danger, and the
/// one armed look (ArmedFill).
enum SheetButtonKind { case normal, primary, ghost, danger, armed }

struct SheetButtonStyle: ButtonStyle {
    var kind: SheetButtonKind = .normal
    var small = true
    var fill = false
    @Environment(\.palette) private var palette
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        let pressed = configuration.isPressed
        return configuration.label
            .font(.system(size: small ? 12.5 : 13.5, weight: kind == .primary || kind == .armed ? .semibold : .medium))
            .foregroundColor(ink)
            .lineLimit(1)
            .padding(.horizontal, small ? 12 : 16)
            .padding(.vertical, small ? 7 : 9)
            .frame(maxWidth: fill ? .infinity : nil, minHeight: 32)
            .background(Group {
                if kind == .armed && enabled {
                    ArmedFill(shape: RoundedRectangle(cornerRadius: 8))
                } else {
                    RoundedRectangle(cornerRadius: 8).fill(background(pressed))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(border, lineWidth: 1))
                }
            })
            .opacity(enabled ? 1 : 0.45)
            .offset(y: pressed ? 1 : 0)
            .touchTarget(width: 44, height: 32)
    }

    private var ink: Color {
        guard enabled else { return palette.textFaint }
        switch kind {
        case .normal: return palette.text
        case .primary: return palette.accentInk
        case .ghost: return palette.textDim
        case .danger: return palette.danger
        case .armed: return palette.dangerInk
        }
    }

    private func background(_ pressed: Bool) -> LinearGradient {
        func grad(_ a: Color, _ b: Color) -> LinearGradient {
            LinearGradient(colors: [a, b], startPoint: .top, endPoint: .bottom)
        }
        if !enabled { return grad(palette.surface3, palette.surface2) }
        switch kind {
        case .normal, .danger:
            return pressed ? grad(palette.surfaceHover, palette.surface3) : grad(palette.surface3, palette.surface2)
        case .primary:
            return pressed ? grad(palette.accentHi, palette.accent2) : grad(palette.accent2, palette.accent)
        case .ghost, .armed:  // armed: ArmedFill draws it
            return grad(.clear, .clear)
        }
    }

    private var border: Color {
        guard enabled else { return palette.border2 }
        switch kind {
        case .normal: return palette.border2
        case .primary: return palette.accent.opacity(0.6)
        case .ghost: return palette.border
        case .danger: return palette.danger.opacity(0.4)
        case .armed: return .clear
        }
    }
}

/// Two-step inline confirm (web makeConfirmButton): the first tap arms it
/// (red, `confirmLabel`), a second within 3.5 s runs `action`. Armed, it
/// says one thing: its own action again, as a question ("Disconnect?",
/// "Reset all settings?"), so there is no default.
struct SheetConfirmButton: View {
    let label: String
    let confirmLabel: String
    var kind: SheetButtonKind = .normal
    var fill = false
    let action: () -> Void
    @State private var armed = false
    @State private var armGen = 0

    var body: some View {
        Button(armed ? confirmLabel : label, action: tap)
            .buttonStyle(SheetButtonStyle(kind: armed ? .armed : kind, fill: fill))
            .padFocus("confirm:" + label, press: tap)
    }

    private func tap() {
        if !armed {
            armed = true
            Haptic.warning()
            armGen += 1
            let gen = armGen
            DispatchQueue.main.asyncAfter(deadline: .now() + 3.5) {
                if armGen == gen { armed = false }
            }
            return
        }
        armed = false
        action()
    }
}

// MARK: rows

/// web .modal-row-label + .modal-toggle-sub.
struct SheetLabel: View {
    let label: String
    var sub: String?
    @Environment(\.palette) private var palette
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(label)
                .font(.system(size: 14.5, weight: .medium))
                .foregroundColor(palette.text)
            if let sub, !sub.isEmpty {
                Text(sub)
                    .font(.system(size: 12))
                    .foregroundColor(palette.textFaint)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .opacity(enabled ? 1 : 0.45)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// Label and helper text with a control on the right (web .modal-toggle-row).
struct SheetRow<Control: View>: View {
    let label: String
    var sub: String?
    @ViewBuilder var control: () -> Control

    var body: some View {
        HStack(alignment: .center, spacing: 16) {
            SheetLabel(label: label, sub: sub)
            control()
        }
        .padding(.bottom, 18)
    }
}

/// A row whose control is wide (chips, a picker): beside the label when it
/// fits, under it when not; the helper text below (web .row-flow).
struct SheetFlowRow<Control: View>: View {
    let label: String
    var sub: String?
    @ViewBuilder var control: () -> Control
    @Environment(\.palette) private var palette
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 12) {
                    labelText.fixedSize()
                    Spacer(minLength: 8)
                    control().fixedSize()
                }
                VStack(alignment: .leading, spacing: 8) {
                    labelText
                    control()
                }
            }
            if let sub, !sub.isEmpty {
                Text(sub)
                    .font(.system(size: 12))
                    .foregroundColor(palette.textFaint)
                    .fixedSize(horizontal: false, vertical: true)
                    .opacity(enabled ? 1 : 0.45)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.bottom, 18)
    }

    private var labelText: some View {
        Text(label)
            .font(.system(size: 14.5, weight: .medium))
            .foregroundColor(palette.text)
            .opacity(enabled ? 1 : 0.45)
    }
}

struct SheetToggleRow: View {
    let label: String
    var sub: String?
    @Binding var isOn: Bool

    var body: some View {
        SheetRow(label: label, sub: sub) {
            Toggle("", isOn: $isOn)
                .labelsHidden()
                .toggleStyle(SheetSwitchStyle())
                .accessibilityLabel(label)
                .padFocus("toggle:" + label, radius: 13) {
                    withAnimation(.spring(response: 0.22, dampingFraction: 0.8)) { isOn.toggle() }
                }
        }
    }
}

/// web .switch: 42x24 track, accent gradient when on.
struct SheetSwitchStyle: ToggleStyle {
    @Environment(\.palette) private var palette
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        let on = configuration.isOn
        return ZStack(alignment: on ? .trailing : .leading) {
            Capsule()
                .fill(on ? AnyShapeStyle(LinearGradient(colors: [palette.accent2, palette.accent],
                                                        startPoint: .top, endPoint: .bottom))
                         : AnyShapeStyle(palette.surface3))
                .overlay(Capsule().stroke(on ? palette.accent.opacity(0.6) : palette.border2, lineWidth: 1))
                .frame(width: 44, height: 26)
            Circle()
                .fill(Color.white)
                .shadow(color: .black.opacity(0.4), radius: 1.5, y: 1)
                .frame(width: 20, height: 20)
                .padding(3)
        }
        .frame(width: 44, height: 26)
        .opacity(enabled ? 1 : 0.45)  // the one disabled opacity (web --disabled-opacity)
        .contentShape(Rectangle())
        .onTapGesture {
            withAnimation(.spring(response: 0.22, dampingFraction: 0.8)) { configuration.isOn.toggle() }
            Haptic.selection()
        }
        // Read and worked as a system switch ("switch button, on").
        .accessibilityRepresentation {
            Toggle(isOn: configuration.$isOn) { configuration.label }
        }
    }
}

/// The app's UI haptics (a switch flipped, a state saved or loaded, a confirm
/// armed, a game's menu held open), off with Settings › Controls › Haptic
/// feedback as the touch controls' are. One generator of each kind, made
/// ready again after each use, so a haptic lands with what it answers.
enum Haptic {
    private static let picker = UISelectionFeedbackGenerator()
    private static let notifier = UINotificationFeedbackGenerator()
    private static let thump = UIImpactFeedbackGenerator(style: .medium)

    static func selection() {
        guard Settings.shared.haptics else { return }
        picker.selectionChanged()
        picker.prepare()
    }
    /// A long press that took.
    static func impact() {
        guard Settings.shared.haptics else { return }
        thump.impactOccurred()
        thump.prepare()
    }
    static func success() { notify(.success) }
    static func warning() { notify(.warning) }
    static func error() { notify(.error) }
    private static func notify(_ type: UINotificationFeedbackGenerator.FeedbackType) {
        guard Settings.shared.haptics else { return }
        notifier.notificationOccurred(type)
        notifier.prepare()
    }
}

/// web .modal-subhead: small caps over a rule.
struct SheetSubhead: View {
    let text: String
    var rule = true
    @Environment(\.palette) private var palette

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if rule { Rectangle().fill(palette.border).frame(height: 1).padding(.bottom, 14) }
            Text(text.uppercased())
                .font(.system(size: 11, weight: .semibold))
                .tracking(0.9)
                .foregroundColor(palette.textFaint)
        }
        .padding(.top, rule ? 2 : 4)
        .padding(.bottom, 12)
    }
}

/// web .modal-hint.
struct SheetHint: View {
    let text: String
    var color: Color?
    @Environment(\.palette) private var palette

    init(_ text: String, color: Color? = nil) {
        self.text = text
        self.color = color
    }

    var body: some View {
        Text(text)
            .font(.system(size: 12.5))
            .foregroundColor(color ?? palette.textDim)
            .lineSpacing(2)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.bottom, 14)
    }
}

/// web .choice-chip.
struct SheetChip<Leading: View>: View {
    let label: String
    let selected: Bool
    /// Stretch to the width it is given (a grid cell).
    var fill = false
    /// What VoiceOver reads when the chip's text is short (web aria-label:
    /// "1" is read "1 frame").
    var spoken: String? = nil
    /// A pad key to reach this chip by (PadNav.handOff); otherwise its own.
    var padKey: String? = nil
    let action: () -> Void
    @ViewBuilder var leading: () -> Leading
    @Environment(\.palette) private var palette

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                leading()
                Text(label)
                    .font(.system(size: 12.5, weight: .semibold))
                    .multilineTextAlignment(.leading)
            }
            .frame(maxWidth: fill ? .infinity : nil, minHeight: fill ? 26 : nil, alignment: .leading)
            .foregroundColor(selected ? palette.text : palette.textDim)
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .background(RoundedRectangle(cornerRadius: 8).fill(selected ? palette.accent.opacity(0.07) : .clear))
            .overlay(RoundedRectangle(cornerRadius: 8)
                .stroke(selected ? palette.accent.opacity(0.55) : palette.border, lineWidth: 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(spoken ?? label)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .padFocus("chip:" + (padKey ?? padID), press: action)
    }

    @State private var padID = UUID().uuidString
}

extension SheetChip where Leading == EmptyView {
    init(label: String, selected: Bool, spoken: String? = nil, padKey: String? = nil, action: @escaping () -> Void) {
        self.init(label: label, selected: selected, fill: false, spoken: spoken, padKey: padKey, action: action,
                  leading: { EmptyView() })
    }
}

/// A radiogroup of chips over any value (web .chip-row): `spoken` gives a
/// chip whose text is too short to read on its own a fuller name (web
/// aria-label), `accessibilityLabel` names the group (the row's label).
struct SheetChipPicker<Value: Hashable>: View {
    @Binding var selection: Value
    let options: [(Value, String)]
    var spoken: [Value: String] = [:]
    var accessibilityLabel = ""
    /// Pad keys for the chips, "chip:<padKey>:<label>" (PadNav.handOff).
    var padKey: String? = nil

    var body: some View {
        let row = HStack(spacing: 6) {
            ForEach(options, id: \.0) { opt in
                SheetChip(label: opt.1, selected: selection == opt.0, spoken: spoken[opt.0],
                          padKey: padKey.map { $0 + ":" + opt.1 }) { selection = opt.0 }
            }
        }
        if accessibilityLabel.isEmpty { row }
        else { row.accessibilityElement(children: .contain).accessibilityLabel(accessibilityLabel) }
    }
}

/// web .kb-select: a native menu styled as the web's select.
struct SheetSelect<Value: Hashable>: View {
    @Binding var selection: Value
    let options: [(Value, String)]
    var accessibilityLabel = ""
    @Environment(\.palette) private var palette

    var body: some View {
        Menu {
            ForEach(options, id: \.0) { opt in
                Button {
                    selection = opt.0
                } label: {
                    if opt.0 == selection { Label(opt.1, systemImage: "checkmark") } else { Text(opt.1) }
                }
            }
        } label: {
            HStack(spacing: 8) {
                Text(options.first { $0.0 == selection }?.1 ?? "")
                    .font(.system(size: 13.5))
                    .foregroundColor(palette.text)
                Image(systemName: "chevron.up.chevron.down")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundColor(palette.textDim)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .background(RoundedRectangle(cornerRadius: 8).fill(palette.surface2))
            .overlay(RoundedRectangle(cornerRadius: 8).stroke(palette.border2, lineWidth: 1))
        }
        .accessibilityLabel(accessibilityLabel)
        // A pad cannot open the menu: A steps to the next option.
        .padFocus("select:" + padID) {
            let i = options.firstIndex { $0.0 == selection } ?? -1
            if !options.isEmpty { selection = options[(i + 1) % options.count].0 }
        }
    }

    @State private var padID = UUID().uuidString
}

/// web .settings-disclosure: a folding section header.
struct SheetDisclosure: View {
    let title: String
    @Binding var open: Bool
    @Environment(\.palette) private var palette

    var body: some View {
        Button {
            withAnimation(Motion.arrive(Motion.quick)) { open.toggle() }
        } label: {
            HStack(spacing: 6) {
                Text(title)
                    .font(.system(size: 14.5, weight: .semibold))
                    .foregroundColor(palette.text)
                Image(systemName: "chevron.right")
                    .font(.system(size: 11, weight: .bold))
                    .foregroundColor(palette.textDim)
                    .rotationEffect(.degrees(open ? 90 : 0))
                Spacer()
            }
            .padding(.vertical, 10)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padFocus("disclosure:" + title) { withAnimation(Motion.arrive(Motion.quick)) { open.toggle() } }
        .padding(.bottom, open ? 6 : 12)
        .accessibilityValue(open ? "Expanded" : "Collapsed")
    }
}

/// web .rewind-warn: a callout above the confirm.
struct SheetWarning: View {
    let text: String
    var severe = false
    @Environment(\.palette) private var palette

    var body: some View {
        Text(text)
            .font(.system(size: 12.5))
            .foregroundColor(severe ? palette.danger : palette.text)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(10)
            .background(RoundedRectangle(cornerRadius: 8)
                .fill(severe ? palette.danger.opacity(0.14) : palette.accent.opacity(0.10)))
            .overlay(RoundedRectangle(cornerRadius: 8)
                .stroke(severe ? palette.danger.opacity(0.5) : palette.accent.opacity(0.35), lineWidth: 1))
    }
}

/// A core picture shown large (web paintPreview): enlarged a whole number of
/// times, nearest neighbour, to at least its size on screen; smooth scaling
/// takes it the rest of the way, so its pixels stay even at any ratio. Fits
/// the space it is given, centred.
struct PicturePreview: View {
    let image: UIImage
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        GeometryReader { geo in
            let fit = min(geo.size.width / max(1, image.size.width),
                          geo.size.height / max(1, image.size.height))
            Image(uiImage: Self.enlarged(image, by: min(6, max(1, Int((fit * displayScale).rounded(.up))))))
                .resizable()
                .interpolation(.high)
                .frame(width: image.size.width * fit, height: image.size.height * fit)
                .frame(width: geo.size.width, height: geo.size.height)
        }
        .onDisappear { Self.last = nil }
    }

    /// The last picture enlarged: a sheet redraws far more often than its
    /// preview changes.
    private static var last: (src: UIImage, k: Int, out: UIImage)?

    private static func enlarged(_ image: UIImage, by k: Int) -> UIImage {
        guard k > 1, let cg = image.cgImage else { return image }
        if let l = last, l.src === image, l.k == k { return l.out }
        let w = cg.width * k, h = cg.height * k
        guard let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                                  space: CGColorSpaceCreateDeviceRGB(),
                                  bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { return image }
        ctx.interpolationQuality = .none
        ctx.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h))
        guard let big = ctx.makeImage() else { return image }
        let out = UIImage(cgImage: big)
        last = (image, k, out)
        return out
    }
}

/// A modal confirm (web confirm()) as a SwiftUI alert payload.
struct SheetAsk: Identifiable {
    let id = UUID()
    let title: String
    let message: String
    let confirm: String
    var destructive = false
    let run: () -> Void
}

extension View {
    func sheetAsk(_ ask: Binding<SheetAsk?>) -> some View {
        alert(ask.wrappedValue?.title ?? "", isPresented: Binding(
            get: { ask.wrappedValue != nil },
            set: { if !$0 { ask.wrappedValue = nil } }
        ), presenting: ask.wrappedValue) { a in
            Button(a.confirm, role: a.destructive ? .destructive : nil) { a.run() }
            Button("Cancel", role: .cancel) {}
        } message: { a in
            Text(a.message)
        }
    }
}

// MARK: shared helpers

enum SheetFiles {
    /// A temporary copy named for sharing (the share sheet shows its name).
    static func temp(_ data: Data, name: String) -> URL? {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("share", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let url = dir.appendingPathComponent(name)
        do {
            try data.write(to: url, options: .atomic)
            return url
        } catch {
            return nil
        }
    }

    /// Read a picked file (security-scoped URL from fileImporter).
    static func read(_ url: URL) -> Data? { try? coordinated(url) }

    /// The largest DS ROM (512 MiB), with room for a zip's box art: a bigger
    /// file read whole could get the app killed.
    static let maxBytes = 528 << 20

    struct TooLarge: LocalizedError {
        var errorDescription: String? { "That file is too large to open" }
    }

    /// The read goes through a file coordinator: a file that is only in
    /// iCloud, or with another provider, is brought down first.
    static func coordinated(_ url: URL, _ coordinator: NSFileCoordinator = NSFileCoordinator()) throws -> Data {
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        var failed: NSError?
        var got: Result<Data, Error>?
        coordinator.coordinate(readingItemAt: url, options: [], error: &failed) { at in
            got = Result {
                if let n = try? at.resourceValues(forKeys: [.fileSizeKey]).fileSize, n > maxBytes { throw TooLarge() }
                return try Data(contentsOf: at)
            }
        }
        return try (got ?? .failure(failed ?? CocoaError(.userCancelled))).get()
    }
}

/// One picked file's bytes, read off the main thread (SheetFiles
/// .coordinated): a game still in iCloud takes as long as the network does,
/// and the app stays live, and can call it off, meanwhile.
final class PickedRead: @unchecked Sendable {
    private let coordinator = NSFileCoordinator()
    private let lock = NSLock()
    private var called = false

    var cancelled: Bool { lock.withLock { called } }

    func cancel() {
        lock.withLock { called = true }
        coordinator.cancel()
    }

    /// Throws CancellationError once `cancel` was called. iOS cancels a
    /// read still waiting when the app is suspended, and with the error a
    /// person's own cancel has: that one is passed on as it is, and the
    /// read asks for time in the background so a short trip away does not
    /// end it.
    @MainActor
    func data(_ url: URL) async throws -> Data {
        let app = UIApplication.shared
        var held = UIBackgroundTaskIdentifier.invalid
        held = app.beginBackgroundTask(withName: "picked-read") {
            app.endBackgroundTask(held)
            held = .invalid
        }
        defer { if held != .invalid { app.endBackgroundTask(held) } }
        return try await withCheckedThrowingContinuation { cont in
            DispatchQueue.global(qos: .userInitiated).async { [self] in
                #if DEBUG
                // `-read-delay SECONDS`: a slow provider, for ios/e2e.
                let until = Date().addingTimeInterval(UserDefaults.standard.double(forKey: "read-delay"))
                while Date() < until && !cancelled { Thread.sleep(forTimeInterval: 0.05) }
                #endif
                cont.resume(with: Result {
                    if cancelled { throw CancellationError() }
                    do { return try SheetFiles.coordinated(url, coordinator) } catch {
                        throw cancelled ? CancellationError() : error
                    }
                })
            }
        }
    }
}

/// "8.4s" / "2m 14s" from tenths of a second (web fmtDuration).
func fmtDuration(tenths: Int) -> String {
    let s = Double(tenths) / 10
    if s < 60 { return s < 10 ? String(format: "%.1fs", s) : "\(Int(s.rounded()))s" }
    let m = Int(s / 60)
    return "\(m)m \(Int((s - Double(m) * 60).rounded()))s"
}
