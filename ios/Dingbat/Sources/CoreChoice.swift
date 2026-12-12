import SwiftUI

/// Which core runs in a build that holds both (DINGBAT_CORE=dual,
/// ios/build-dual-core.sh): the Nim one or its Rust port. Chosen in
/// Settings › General › Advanced; read once at launch, before the first
/// core call, so a change waits for the next launch. Games, saves, states
/// and settings are the same files for both.
/// `-coreRust YES|NO` on the launch line picks it for that launch.
enum CoreChoice {
    static let key = "coreRust"

    #if DINGBAT_DUAL_CORE
    /// The core this run is on.
    private(set) static var runningRust = false

    /// First thing in DingbatApp.init: nothing may call the core before it.
    static func applyAtLaunch() {
        runningRust = UserDefaults.standard.bool(forKey: key)
        dingbat_core_rust = runningRust ? 1 : 0
    }

    static func name(rust: Bool) -> String { rust ? "Rust" : "Nim" }

    /// Ends the app, the open game written as going to the background
    /// writes it (session, last frame, battery save).
    static func quit() {
        let g = GameSession.shared
        if g.game != nil {
            g.persistSession()
            g.storeLastFrame()
            g.flushSave()
            g.waitForSessionWrites()
        }
        UserDefaults.standard.synchronize()
        exit(0)
    }
    #else
    static func applyAtLaunch() {}
    #endif
}

#if DINGBAT_DUAL_CORE
/// Advanced › Core: the core the next launch runs. A change asks to quit.
struct CoreRow: View {
    @AppStorage(CoreChoice.key) private var rust = false
    @State private var asking = false
    @Environment(\.palette) private var palette

    var body: some View {
        let selection = Binding<Int>(get: { rust ? 1 : 0 }, set: {
            rust = $0 == 1
            asking = rust != CoreChoice.runningRust
        })
        VStack(alignment: .leading, spacing: 9) {
            HStack {
                Text("Core").font(.body).foregroundColor(palette.text)
                Spacer(minLength: 8)
                ValueText("Running " + CoreChoice.name(rust: CoreChoice.runningRust))
            }
            Picker("Core", selection: selection) {
                Text(CoreChoice.name(rust: false)).tag(0)
                Text(CoreChoice.name(rust: true)).tag(1)
            }
            .pickerStyle(.segmented)
            .labelsHidden()
        }
        .padding(.vertical, 6)
        .padFocus("core", adjust: { d in selection.wrappedValue = max(0, min(1, selection.wrappedValue + d)) }) {
            selection.wrappedValue = 1 - selection.wrappedValue
        }
        .alert("Quit to switch to " + CoreChoice.name(rust: rust) + "?", isPresented: $asking) {
            Button("Quit") { CoreChoice.quit() }
            Button("Later", role: .cancel) {}
        }
    }
}
#endif
