import SwiftUI

/// Which core runs in a build that holds both (DINGBAT_CORE=dual,
/// ios/build-dual-core.sh): the Rust one, or the Nim one it was ported
/// from, kept as the fallback. Chosen in Settings › General › Advanced
/// (Rust until Nim is picked); read once at launch, before the first
/// core call, so a change waits until the app is closed and reopened.
/// Games, saves, states and settings are the same files for both.
/// `-coreRust YES|NO` on the launch line picks it for that launch.
enum CoreChoice {
    static let key = "coreRust"

    /// "nim" or "rust", the core this run is on, in every build: bug
    /// reports and diagnostics name it.
    static var runningName: String {
        #if DINGBAT_DUAL_CORE
        return runningRust ? "rust" : "nim"
        #elseif DINGBAT_RUST_CORE
        return "rust"
        #else
        return "nim"
        #endif
    }

    #if DINGBAT_DUAL_CORE
    /// The core this run is on; the stored choice may differ until the
    /// next launch.
    private(set) static var runningRust = false

    /// First thing in DingbatApp.init: nothing may call the core before it.
    static func applyAtLaunch() {
        UserDefaults.standard.register(defaults: [key: true])
        runningRust = UserDefaults.standard.bool(forKey: key)
        dingbat_core_rust = runningRust ? 1 : 0
    }

    static func name(rust: Bool) -> String { rust ? "Rust" : "Nim" }
    #else
    static func applyAtLaunch() {}
    #endif
}

#if DINGBAT_DUAL_CORE
/// Advanced › Core: the core the next launch runs, beside the running one.
/// Picking the other one says it takes a reopen.
struct CoreRow: View {
    @AppStorage(CoreChoice.key) private var rust = true
    @State private var telling = false
    @Environment(\.palette) private var palette

    var body: some View {
        let selection = Binding<Int>(get: { rust ? 1 : 0 }, set: {
            let r = $0 == 1
            guard r != rust else { return }
            rust = r
            telling = r != CoreChoice.runningRust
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
        .alert("Close and reopen dingbat to switch to " + CoreChoice.name(rust: rust) + ".", isPresented: $telling) {
            Button("OK", role: .cancel) {}
        }
    }
}
#endif
