import Foundation

/// The last few core faults, kept after their sheet closes: a bug report
/// about the same game made later still carries what the core said.
enum FaultLog {
    private static let key = "faults.recent"
    private static let keep = 5

    /// The fault the core is in now. Once per fault, however often its sheet
    /// opens.
    static func note(game: String) {
        guard dingbat_fault() != 0 else { return }
        let entry: [String: Any] = [
            "game": game,
            "message": String(cString: dingbat_fault_message()),
            "frame": Int(dingbat_fault_frame()),
            "count": Int(dingbat_fault_count()),
            "at": ISO8601DateFormatter().string(from: Date()),
            "build": AppBuild.label,
        ]
        var all = entries()
        if let last = all.last, same(last, entry) { return }
        all.append(entry)
        UserDefaults.standard.set(Array(all.suffix(keep)), forKey: key)
    }

    /// Only the game's own: a report names no other game.
    static func of(_ game: String) -> [[String: Any]] {
        entries().filter { $0["game"] as? String == game }
    }

    private static func entries() -> [[String: Any]] {
        UserDefaults.standard.array(forKey: key) as? [[String: Any]] ?? []
    }

    private static func same(_ a: [String: Any], _ b: [String: Any]) -> Bool {
        ["game", "message"].allSatisfy { a[$0] as? String == b[$0] as? String }
            && ["frame", "count"].allSatisfy { a[$0] as? Int == b[$0] as? Int }
    }
}
