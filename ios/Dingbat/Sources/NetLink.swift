import Foundation
import Network
import SwiftUI

/// Online link play (web/netplay.js): both players type the same code, the
/// signaling server pairs them, and a WebRTC data channel carries the game.
/// Input rollback (the web's only online path): each side runs both
/// players' cores and only per-frame buttons cross the network, so an iPhone
/// and a browser link as two browsers do.
///
/// Wire protocol, first byte = kind, big-endian (web RB_*):
///   0 hello [epoch u32][romHash u32][len u32][crc32 u32][fnv u32] ... [33] capabilities
///      (bit 0 sync checks, bit 1 the sender supports dingbat), see helloBuildLen
///   1 input [frame i32][bits u16]
///   2 state-begin [len u32]            3 state-chunk [bytes]
///   4 rom-begin [len u32]              5 rom-chunk [bytes]
///   6 ready   7 speed [on u8][n u32]   8 pause [on u8][n u32]   9 have-rom   10 need-rom
///   (n numbers the press, `Press`; builds before it send [kind][on u8])
///   11 away [on u8] (my app or tab is in the background: my game is paused)
///   12 resume-info [sid u32][retry code]   13 resume [sid u32][last frame u32][flags u8]
///   14 bye [why u8] (a deliberate end: don't redial; why 0 = left, 1 = gave
///      up; builds before it send [14])
/// A dropped connection redials on the retry code and resumes ("Resume" below).
/// Core 0 is the host's game, core 1 the guest's. When the ROMs differ (a
/// cross-game trade) each side also needs the other's: a side whose hello
/// names its whole ROM answers the friend's with have-rom (it is in the
/// library, so it is not sent) or need-rom, and a ROM goes over only on
/// need-rom; to an older build (a 9-byte hello, no answer) it goes at once.
///
/// With the server unreachable (or by choice) the manual exchange pairs
/// instead: each side mints a code holding its whole description
/// (SDPCodec), sends it any way it likes and pastes the friend's.
///
/// Left out from the web: the same-browser BroadcastChannel path.
final class NetLink: ObservableObject {
    static let shared = NetLink()

    @Published private(set) var status = ""
    @Published private(set) var statusIsError = false
    /// The games are crossing (or the friend's half is): the sheet shows the
    /// two bats on the cable instead of the code entry (web NET_TRANSFER_STATUS).
    var transferring: Bool {
        !statusIsError && (status.hasPrefix("Transferring games") || status.hasPrefix("Waiting for your friend to agree")
                           || status.hasPrefix("Ready — waiting for your friend"))
    }
    /// Dialing or waiting: the spinner, and Connect reads Cancel.
    @Published private(set) var connecting = false
    /// The session runs: the game ticks linked.
    @Published private(set) var linked = false
    /// The friend supports dingbat (hello capabilities bit 1): their bat
    /// wears the crown on the transfer screen.
    @Published private(set) var peerCrown = false
    /// The different-game question is up (LinkCableView's alert).
    @Published private(set) var askingMismatch = false
    /// The friend's cartridge title for the question ("" when its HELLO
    /// carried none: an older build).
    @Published private(set) var mismatchTitle = ""
    /// The manual exchange is on screen instead of the shared code.
    @Published private(set) var manualView = false
    /// Our code, nil while it is being minted.
    @Published private(set) var manualCode: String?
    /// The friend's code field, and whether it is locked in (confirmed).
    @Published var friendCode = ""
    @Published private(set) var friendLocked = false
    /// The friend went to the background this long ago (their away
    /// message): the play screen's card, a second in so a quick switch
    /// doesn't flash it. nil while they are here.
    @Published private(set) var peerAwayShown: Date?
    /// The connection dropped and the session is redialing since then: the
    /// play screen's "Reconnecting…" card. nil otherwise.
    @Published private(set) var reconnectingSince: Date?
    /// The friend had said it was away when the link dropped (its app in
    /// the background, suspended or killed; nothing says which): the card
    /// waits on the friend instead ("Friend switched away", "Waiting for").
    @Published private(set) var reconnectAway = false
    /// The friend said they're away (from the message, before the card).
    var peerIsAway: Bool { peerAwayAt != nil }

    /// The session owns the core (from rollback_init, before it starts).
    var holdsCore: Bool { session?.rb?.inited == true }
    /// This side's player in the session (0 hosts), once there is one.
    var localPlayer: Int? { session?.rb?.localPlayer }

    // web NET_ICE_SERVERS, timings
    static let iceServers = ["stun:stun.l.google.com:19302"]
    static let dialTimeout: TimeInterval = 4
    static let rendezvousTimeout: TimeInterval = 2
    static let redialDelays: [TimeInterval] = [1, 2, 4]
    static let rtcDeadline: TimeInterval = 20
    /// Manual codes: ICE gathering's cap once a public address is in hand,
    /// and without one (cellular STUN can be slow); a code's useful life.
    static let gatherTimeout: TimeInterval = 3.5
    static let gatherExtended: TimeInterval = 8
    static let codeMaxAge: TimeInterval = 45

    /// Sent with every rendezvous: the server drops a stale seat of ours
    /// instead of pairing us with it (web NET_PAGE_ID).
    /// web SIGNAL_PROTOCOL: sent with every rendezvous; a server whose
    /// SIGNAL_MIN_CLIENT is past it answers {"t":"error","code":"update"}.
    static let signalProtocol = 1

    private static let pageID: String = (0..<4).map { _ in
        String(format: "%08x", UInt32.random(in: 0 ... .max))
    }.joined()

    private final class Session {
        var code = ""
        var ws: LinkSignaling?
        var peer: RTCPeer?
        var isHost: Bool?
        var rtcConnected = false
        var sdpIn = false
        var strikes = 0
        var rewaited = false
        var redials = 0
        var started = false
        var timer: DispatchWorkItem?
        /// Started: the keepalive (web RB_PING_MS).
        var ping: DispatchWorkItem?
        var rb: RB?
        var manual = false
    }

    private final class RB {
        var localPlayer = 0
        var epoch: UInt32 = 0
        var ext = ".gba"
        var gamePath = ""
        var romBytes = Data()
        var romHash: UInt32 = 0
        var romId = RomIdentity(len: 0, crc: 0, fnv: 0)
        var remoteRomId: RomIdentity?
        /// The friend's ROM came from this library; ours is already theirs.
        var romFromLibrary = false
        /// The friend's ROM is held for the next link (LinkHeldRoms).
        var held: RomIdentity?
        var friendHasRom = false
        var localState = Data()
        /// Ours goes once the friend's game is ours too, or after the yes.
        var stateSent = false
        var remoteState: Data?
        var stateBuf = Data()
        var stateLen = 0
        var remoteHello = false
        var needRom = false
        /// The friend's game is not ours: asked once, and until the player
        /// agrees nothing of theirs boots and nothing of ours is sent
        /// (web rbAskMismatch). `romWanted`: the friend asked meanwhile.
        var mismatchAsked = false
        var mismatchOk = false
        var romWanted = false
        /// The friend said yes to the different game too: its have-rom,
        /// need-rom or rom-begin.
        var friendAgreed = false
        var remoteRomHash: UInt32 = 0
        var remoteRomLen = 0
        var romBuf = Data()
        var remoteRom: Data?
        var romSent = 0
        var romSendStarted = false
        var localReady = false
        var remoteReady = false
        var inited = false
        // Resume
        var resumeSid: UInt32 = 0
        var resumeCode = ""
        /// Both sides know the retry code: a drop redials instead of ending.
        var resumeOk = false
        var byeIn = false
        /// Our goodbye note is posted (leaveNote).
        var noteLeft = false
        var lastRx: Int32 = -1
        /// The two cores' ROM paths, for a re-sync's restart.
        var rom0Path = ""
        var rom1Path = ""
        // Sync checks (see "sync checks" below).
        var peerSync = false
        var peerCore: (UInt32, UInt32)?
        var peerBuilt: UInt32 = 0
        /// The GBA BIOS our HELLO named and the friend's (nil: an older build).
        var ownBios: (mode: UInt32, hash: UInt32) = (0, 0)
        var peerBios: (mode: UInt32, hash: UInt32)?
        var peerTitle = ""
        var syncMine: [Int32: (UInt32, UInt32)] = [:]
        var syncTheirs: [Int32: (UInt32, UInt32)] = [:]
        var syncChecks = 0
        var syncMismatches = 0
        var resync: Resync?
        var resyncGen: UInt8 = 0
        var resyncs = 0
        var resyncAt: [Date] = []
        var resyncWarned = false
        /// Wall clock of the friend's last message.
        var lastMsgAt: Date?
        /// The input log (a ring), for the friend's gap.
        var sentFrames = [Int32](repeating: 0, count: NetLink.sentLogMax)
        var sentBits = [UInt16](repeating: 0, count: NetLink.sentLogMax)
        var sentCount = 0
        var reconnecting = false
        var reconnectAt = Date()
        var rsWs: LinkSignaling?
        var rsPeer: RTCPeer?
        var rsOpen = false
        var rsSdpIn = false
        /// The friend's messages on a new channel before its open reached
        /// us (the friend opens first and says RESUME at once): replayed on
        /// our open.
        var rsEarly: [Data] = []
        /// The flags our last RESUME carried: pause and 2x are decided from
        /// both sides' (web rb.rsFlags).
        var rsFlags: UInt8 = 0
        /// The winning pause and 2x presses (`Press`).
        var pauseReg = Press(on: false)
        var speedReg = Press(on: false)
        var rsAttempt = 0
        /// Retry, pairing or RESUME deadline (one at a time).
        var rsTimer: DispatchWorkItem?
        var rsRewait: DispatchWorkItem?
        var discTimer: DispatchWorkItem?
        var giveUp: DispatchWorkItem?
    }

    private var session: Session?

    /// The server's last known liveness (nil: never tried): an open sheet
    /// goes straight to the manual exchange when it was last seen down.
    private var serverUp: Bool?
    private var probeAt = Date.distantPast
    private var online = true
    private let pathMonitor = NWPathMonitor()
    private var codeShared = false
    private var freshTimer: DispatchWorkItem?
    private var hiddenAt = Date()

    private init() {
        pathMonitor.pathUpdateHandler = { [weak self] path in
            DispatchQueue.main.async { self?.online = path.status == .satisfied }
        }
        pathMonitor.start(queue: .global(qos: .utility))
        NotificationCenter.default.addObserver(forName: UIApplication.didEnterBackgroundNotification,
                                               object: nil, queue: .main) { [weak self] _ in
            self?.hiddenAt = Date()
            self?.wentAway()
        }
        NotificationCenter.default.addObserver(forName: UIApplication.willEnterForegroundNotification,
                                               object: nil, queue: .main) { [weak self] _ in
            self?.backFromAway()
            self?.cameBack()
            self?.redialNowIfWaiting()
        }
        NotificationCenter.default.addObserver(forName: UIApplication.willTerminateNotification,
                                               object: nil, queue: .main) { [weak self] _ in
            self?.terminating()
        }
    }

    private var sheetUp: Bool {
        if case .link = AppModel.shared.sheet { return true }
        return false
    }

    // web RB_* kinds
    private static let hello: UInt8 = 0, input: UInt8 = 1, stateBegin: UInt8 = 2, stateChunk: UInt8 = 3
    private static let romBegin: UInt8 = 4, romChunk: UInt8 = 5, ready: UInt8 = 6, speed: UInt8 = 7, pause: UInt8 = 8
    private static let haveRom: UInt8 = 9, needRom: UInt8 = 10, away: UInt8 = 11
    private static let resumeInfo: UInt8 = 12, resumeKind: UInt8 = 13, bye: UInt8 = 14, ping: UInt8 = 15
    private static let syncKind: UInt8 = 16, resyncKind: UInt8 = 17, resyncBeginKind: UInt8 = 18
    private static let resyncChunkKind: UInt8 = 19, resyncReadyKind: UInt8 = 20
    /// A started link says something this often even when nothing else
    /// flows (both paused, a stall): a drop after a long pause is judged by
    /// how long the friend has been silent (`lastMsgAt`).
    private static let pingInterval: TimeInterval = 20
    /// web RB_RESUME_GIVE_UP_MS / RB_RESUME_PAIR_MS / RB_SENT_LOG. DEBUG
    /// builds take `-link-give-up S` (tests; the web's rbResumeGiveUpMs).
    static let resumeGiveUp: TimeInterval = {
        #if DEBUG
        let a = ProcessInfo.processInfo.arguments
        if let i = a.firstIndex(of: "-link-give-up"), i + 1 < a.count, let v = TimeInterval(a[i + 1]) { return v }
        #endif
        return 180
    }()
    static let resumePairDeadline: TimeInterval = 20
    /// DEBUG builds (tests) answer the different-game question themselves:
    /// `-link-accept-mismatch` yes, `-link-decline-mismatch` no, each once
    /// the question has been up `-link-mismatch-after <s>` seconds (0).
    static let autoMismatch: (yes: Bool, after: TimeInterval)? = {
        #if DEBUG
        let a = ProcessInfo.processInfo.arguments
        var after: TimeInterval = 0
        if let i = a.firstIndex(of: "-link-mismatch-after"), i + 1 < a.count,
           let v = TimeInterval(a[i + 1]) { after = v }
        if a.contains("-link-decline-mismatch") { return (false, after) }
        if a.contains("-link-accept-mismatch") { return (true, after) }
        #endif
        return nil
    }()
    /// The friend's gap is at most about twice the prediction window.
    static let sentLogMax = 128
    /// web RB_AWAY_CARD_MS / RB_AWAY_TOAST_MS
    static let awayCardDelay: TimeInterval = 1
    static let awayToastAfter: TimeInterval = 5
    static let backToastDelay: TimeInterval = 1.5
    private static let helloLen = 21  // with the whole-ROM identity
    /// ... and the build (web RB_HELLO_BUILD_LEN): [21] core id, [29] build
    /// time, [33] capabilities (bit 0: sync checks, bit 1: a supporter).
    private static let helloBuildLen = 34
    /// ... and the GBA BIOS: [34] mode, [35] image hash (web RB_HELLO_BIOS_LEN).
    private static let helloBiosLen = 39
    /// ... then the cartridge's own header title: [39] its length, then the
    /// bytes (web RB_TITLE_MAX, rbCartTitle, rbCleanTitle).
    private static let titleMax = 16

    /// The title a cartridge carries in its header: a GBA's 12 bytes at
    /// 0xA0; a Game Boy's 16 at 0x134, or 11 under the newer layout (the
    /// colour flag at 0x143 set; a maker code follows the title).
    static func cartTitle(_ rom: Data, gb: Bool) -> String {
        let at = gb ? 0x134 : 0xA0
        guard rom.count > 0x143 else { return "" }
        let n = gb ? (rom[rom.startIndex + 0x143] & 0x80 != 0 ? 11 : 16) : 12
        return cleanTitle(rom[(rom.startIndex + at) ..< (rom.startIndex + at + n)])
    }

    /// Printable ASCII but quote marks, underscores as spaces, runs of
    /// spaces as one, trimmed, at most titleMax.
    static func cleanTitle(_ raw: Data) -> String {
        var s = ""
        for c in raw {
            if c == 0 { break }
            if c >= 0x20 && c <= 0x7E && c != 0x22 { s.append(c == 0x5F ? " " : Character(UnicodeScalar(c))) }
        }
        let words = s.split(separator: " ", omittingEmptySubsequences: true).joined(separator: " ")
        return String(words.prefix(titleMax))
    }
    private static let chunk = 16384
    private static let highWater = 4 * 1024 * 1024
    private static let romMax = 48 * 1024 * 1024
    /// ... and on a state's (a GBA or GB one is under 0.5 MB).
    private static let stateMax = 8 * 1024 * 1024

    // MARK: the sheet

    /// A fresh connect sheet (web openNetConnect): the game is frozen while
    /// it is up (AppModel.openSheet pauses it).
    func openSheet() {
        if session != nil { shutdown(keepSheet: true) }
        setStatus("")
        connecting = false
        resetManual()
        AppModel.shared.openSheet(.link)
        // The screen stays on while the sheet is up: an auto-lock suspends
        // the app and kills the NAT mappings behind the wait.
        UIApplication.shared.isIdleTimerDisabled = true
        if serverUp == false && online {
            NSLog("netlink: last probe saw the server down — opening onto the manual exchange")
            probeServer(force: true)
            enterManual(attemptFailed: false)
        } else {
            probeServer()
        }
    }

    /// The sheet's Connect button; while connecting it reads Cancel.
    func connectTapped(code raw: String) {
        if connecting {
            dismiss()
            return
        }
        let code = raw.uppercased().filter { ("A"..."Z").contains($0) || ("0"..."9").contains($0) }
        guard code.count >= 3 else {
            setStatus("Pick a code of at least 3 letters/numbers", error: true)
            return
        }
        guard GameSession.shared.game != nil else { return }
        let s = Session()
        s.code = code
        session = s
        connecting = true
        setStatus("Connecting…")
        dial(s)
    }

    /// The sheet went away: a session that has not started ends with it.
    func sheetClosed() {
        if let s = session, !s.started { shutdown(keepSheet: true) }
        connecting = false
        resetManual()
        let gs = GameSession.shared
        UIApplication.shared.isIdleTimerDisabled = gs.game != nil && !gs.paused
    }

    private func dismiss() {
        if let s = session, !s.started { shutdown(keepSheet: true) }
        if case .link = AppModel.shared.sheet { AppModel.shared.sheet = nil }
    }

    /// Liveness probe (web probeSignalServer): at most every 30 s.
    private func probeServer(force: Bool = false) {
        guard force || Date().timeIntervalSince(probeAt) >= 30 else { return }
        probeAt = Date()
        let ws = LinkSignaling()
        var settled = false
        let timeout = DispatchWorkItem { [weak self] in
            guard !settled else { return }
            settled = true
            self?.serverUp = false
            ws.close()
        }
        ws.onOpen = { [weak self] in
            guard !settled else { return }
            settled = true
            timeout.cancel()
            self?.serverUp = true
            ws.close()
        }
        ws.onClose = { [weak self] _ in
            guard !settled else { return }
            settled = true
            timeout.cancel()
            self?.serverUp = false
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 4, execute: timeout)
        ws.connect()
    }

    private func setStatus(_ text: String, error: Bool = false) {
        status = text
        statusIsError = error
        if error { connecting = false }
    }

    // MARK: signaling

    private func dial(_ s: Session) {
        let ws = LinkSignaling()
        s.ws = ws
        ws.onOpen = { [weak self] in
            guard let self, self.session === s, s.ws === ws else { return }
            self.serverUp = true
            ws.send(["t": "rendezvous", "code": s.code, "id": Self.pageID, "v": Self.signalProtocol])
            // No answer in time: the manual exchange instead.
            self.arm(s, after: Self.rendezvousTimeout) { [weak self] in
                self?.serverUp = false
                self?.enterManual(attemptFailed: true)
            }
        }
        ws.onClose = { [weak self] opened in
            guard let self, self.session === s, s.ws === ws else { return }
            s.ws = nil
            if !opened && s.redials == 0 && !s.rewaited {
                self.serverUp = false
                self.fail("Couldn't reach the linking server — check your connection")
                return
            }
            // A drop while waiting: the room died with it, so redial and
            // rendezvous again (a linked session no longer needs the server;
            // a pairing in flight is the deadline's to resolve).
            if s.rtcConnected || s.started || s.peer != nil { return }
            self.redial(s)
        }
        ws.onMessage = { [weak self] msg in
            guard let self, self.session === s, s.ws === ws else { return }
            self.onSignal(msg, s)
        }
        arm(s, after: Self.dialTimeout) { [weak self] in
            self?.serverUp = false
            self?.enterManual(attemptFailed: true)
        }
        ws.connect()
    }

    private func redial(_ s: Session) {
        let attempt = s.redials
        s.redials += 1
        guard attempt < Self.redialDelays.count else {
            serverUp = false
            enterManual(attemptFailed: true)
            return
        }
        setStatus("Reconnecting to the linking server…")
        arm(s, after: Self.redialDelays[attempt]) { [weak self] in
            guard let self, self.session === s, s.peer == nil, !s.started else { return }
            self.dial(s)
        }
    }

    /// One timer per session at a time (dial, rendezvous, redial, pairing).
    private func arm(_ s: Session, after t: TimeInterval, _ f: @escaping () -> Void) {
        s.timer?.cancel()
        let w = DispatchWorkItem { [weak self] in
            guard self?.session === s else { return }
            f()
        }
        s.timer = w
        DispatchQueue.main.asyncAfter(deadline: .now() + t, execute: w)
    }

    private func onSignal(_ msg: [String: Any], _ s: Session) {
        // Any reply is proof of life.
        s.timer?.cancel()
        s.redials = 0
        serverUp = true
        switch msg["t"] as? String {
        case "waiting":
            setStatus("Waiting for your friend…")
        case "paired":
            s.isHost = (msg["role"] as? String) == "host"
            setStatus("Friend found — connecting…")
            startRtc(s)
        case "sdp":
            guard let peer = s.peer, let d = msg["d"] as? [String: Any],
                  let sdp = d["sdp"] as? String, let type = d["type"] as? String else { return }
            s.sdpIn = true
            // The answer, if this was an offer, comes back by itself.
            if !peer.setRemoteDescription(sdp: sdp, type: type) {
                fail("Connection setup failed")
            }
        case "ice":
            guard let peer = s.peer, let c = msg["c"] as? [String: Any],
                  let cand = c["candidate"] as? String else { return }
            peer.addRemoteCandidate(cand, mid: c["sdpMid"] as? String)
        case "peer-closed":
            if s.rtcConnected { return }
            // With the descriptions crossed the friend has most likely linked
            // and left the server a moment before our channel opens.
            if s.sdpIn { return }
            rewait(s, "friend left before pairing")
        case "error":
            if msg["code"] as? String == "update" { AppStatus.shared.check() }
            fail((msg["msg"] as? String) ?? "Connection error")
        default:
            break
        }
    }

    /// This pairing ended before linking but the friend may still come: drop
    /// it and rendezvous again on the same code (web sigRewait).
    private func rewait(_ s: Session, _ why: String) {
        guard session === s, !s.rtcConnected, !s.started else { return }
        NSLog("netlink: %@ — back to waiting", why)
        s.peer?.close()
        s.peer = nil
        s.isHost = nil
        s.sdpIn = false
        s.rewaited = true
        s.ws?.close()
        s.ws = nil
        if s.redials >= Self.redialDelays.count {
            serverUp = false
            enterManual(attemptFailed: true)
            return
        }
        s.redials += 1
        setStatus("Waiting for your friend…")
        dial(s)
    }

    // MARK: WebRTC

    private func startRtc(_ s: Session) {
        guard let isHost = s.isHost, let peer = RTCPeer(iceServers: Self.iceServers, offerer: isHost) else {
            fail("Couldn't start the connection")
            return
        }
        s.peer = peer
        s.sdpIn = false
        arm(s, after: Self.rtcDeadline) { [weak self] in
            self?.rtcGaveUp(s, "no link \(Int(Self.rtcDeadline)) s after pairing")
        }
        peer.onLocalDescription = { [weak s] sdp, type in
            s?.ws?.send(["t": "sdp", "d": ["type": type, "sdp": sdp]])
        }
        peer.onLocalCandidate = { [weak s] cand, mid in
            s?.ws?.send(["t": "ice", "c": ["candidate": cand, "sdpMid": mid, "sdpMLineIndex": 0]])
        }
        wire(peer, s)
    }

    /// The channel's events, for either pairing path.
    private func wire(_ peer: RTCPeer, _ s: Session) {
        peer.onState = { [weak self] st in
            guard let self, self.session === s, s.peer === peer else { return }
            if s.started && self.canResume { self.watchDisconnected(peer, st, s) }
            if st == "failed" {
                if s.started { self.dropped("connection failed", "Lost the connection to your friend") }
                else if s.rtcConnected { self.fail("Lost the connection to your friend") }
                else if s.manual { self.manualFailed() }
                else { self.rtcGaveUp(s, "ICE failed") }
            } else if st == "disconnected" && s.started && self.canResume {
                NSLog("netlink: connection disconnected — waiting")
            } else if st == "disconnected" && s.started && self.peerIsAway {
                // web: a friend who said they're away may be suspended
                // (iPhone Safari); "disconnected" recovers if they wake
                // before "failed", which still ends it above.
                NSLog("netlink: connection disconnected while the friend is away — waiting")
            } else if st == "connected" && s.started && self.peerIsAway {
                NSLog("netlink: connection back while the friend is away")
            } else if (st == "disconnected" || st == "closed") && s.started {
                self.dropped("connection " + st, "Lost the connection to your friend")
            }
        }
        peer.onOpen = { [weak self] in
            guard let self, self.session === s, s.peer === peer, !s.rtcConnected else { return }
            s.rtcConnected = true
            s.timer?.cancel()
            // Linked: closing the socket releases our room on the server.
            s.ws?.close()
            s.ws = nil
            self.setStatus("Connected — linking…")
            self.rbConnect(s)
        }
        peer.onClosed = { [weak self] in
            guard let self, self.session === s, s.peer === peer else { return }
            if s.started { self.dropped("channel closed", "Your friend disconnected") }
            else if let rb = s.rb, !rb.inited {
                // Before the friend said yes to a different game: their no, or they left.
                self.fail(rb.mismatchAsked && !rb.friendAgreed ? "Your friend didn't connect" : "Connection lost during setup")
            }
        }
        peer.onMessage = { [weak self] data in
            guard let self, self.session === s else { return }
            self.rbMessage(data, s)
        }
        peer.onBufferedLow = { [weak self] in
            guard let self, self.session === s else { return }
            self.pumpRom(s)
        }
    }

    /// The pairing deadline or ICE giving up: two crossed pairings that never
    /// opened are the NAT verdict; otherwise wait for the friend again.
    private func rtcGaveUp(_ s: Session, _ why: String) {
        guard session === s, !s.rtcConnected, !s.started else { return }
        if s.sdpIn {
            s.strikes += 1
            if s.strikes >= 2 {
                fail("Couldn't connect directly to your friend (a strict NAT on one side may be blocking it)")
                return
            }
        }
        rewait(s, why)
    }

    // MARK: the manual exchange

    /// Switch the sheet to the manual exchange (web manualEnter).
    /// `attemptFailed`: a live attempt found the server unreachable.
    func enterManual(attemptFailed: Bool) {
        guard sheetUp, !manualView else { return }
        guard online else {
            setStatus("No network connection — join the same Wi-Fi as your friend and retry", error: true)
            return
        }
        if let s = session {
            guard !s.rtcConnected, !s.started else { return }
            s.timer?.cancel()
            s.ws?.close()
            s.ws = nil
        }
        if attemptFailed { NSLog("netlink: server attempt failed — switching to the manual code exchange") }
        connecting = false
        setStatus(attemptFailed ? "Couldn't connect — the linking server didn't respond" : "", error: attemptFailed)
        manualView = true
        prepareManual(keepFriendBox: false)
    }

    /// Back to the shared code; the prepared offer is dropped.
    func manualBack() {
        if let s = session, s.rtcConnected || s.started { return }
        shutdown(keepSheet: true)
        resetManual()
        setStatus("")
    }

    private func resetManual() {
        manualView = false
        manualCode = nil
        friendCode = ""
        friendLocked = false
        codeShared = false
        freshTimer?.cancel()
    }

    /// Mint our code: an offer with ICE gathered to the end (nothing can
    /// trickle), encoded. It waits unwired for which side we turn out to be.
    private func prepareManual(keepFriendBox: Bool) {
        let s = session ?? Session()
        session = s
        s.manual = true
        s.peer?.close()
        s.peer = nil
        manualCode = nil
        codeShared = false
        freshTimer?.cancel()
        if !keepFriendBox {
            friendCode = ""
            friendLocked = false
        }
        guard let peer = RTCPeer(iceServers: Self.iceServers, offerer: true, manual: true) else {
            setStatus("Couldn't prepare a code: the connection could not be made", error: true)
            return
        }
        s.peer = peer
        wire(peer, s)
        let t0 = CACurrentMediaTime()
        var sawSrflx = false
        var done = false
        let finish = { [weak self] in
            guard let self, !done, self.session === s, s.peer === peer else { return }
            done = true
            guard let d = peer.localDescription, let code = SDPCodec.encode(type: d.type, sdp: d.sdp) else {
                self.setStatus("Couldn't prepare a code: couldn't encode the offer", error: true)
                return
            }
            self.manualCode = code
            let kinds = SDPCodec.candidateKinds(d.sdp)
            NSLog("netlink: manual code minted in %dms: %@", Int((CACurrentMediaTime() - t0) * 1000),
                  kinds.isEmpty ? "no candidates" : kinds.joined(separator: " "))
            if !kinds.contains(where: { $0.hasPrefix("srflx") }) {
                NSLog("netlink: manual code has no public address — it can only pair on this network")
            }
            self.armFresh(s)
            #if DEBUG
            self.debugCodeMinted(code)
            #endif
        }
        peer.onLocalCandidate = { cand, _ in if cand.contains(" srflx ") { sawSrflx = true } }
        peer.onGatheringComplete = { finish() }
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.gatherTimeout) { if sawSrflx { finish() } }
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.gatherExtended) { finish() }
    }

    /// NAT mappings behind a code decay within a minute: an unshared code is
    /// minted again before then. A shared one is kept (the friend has it).
    private func armFresh(_ s: Session) {
        freshTimer?.cancel()
        let w = DispatchWorkItem { [weak self] in
            guard let self, self.session === s, !self.codeShared, !s.rtcConnected, self.manualView,
                  self.friendCode.isEmpty, !self.friendLocked else { return }
            self.prepareManual(keepFriendBox: true)
        }
        freshTimer = w
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.codeMaxAge, execute: w)
    }

    /// Back in the foreground: an unshared code is minted again quietly; a
    /// shared one only after long enough away for it to have died.
    private func cameBack() {
        guard sheetUp else { return }
        UIApplication.shared.isIdleTimerDisabled = true
        guard manualView, let s = session, !s.rtcConnected, !s.started, !friendLocked,
              manualCode != nil else { return }
        if !codeShared {
            prepareManual(keepFriendBox: true)
        } else if Date().timeIntervalSince(hiddenAt) > Self.codeMaxAge {
            prepareManual(keepFriendBox: true)
            setStatus("Away a while — your code was refreshed, share the new one")
        }
    }

    func copyCode() {
        guard let code = manualCode else { return }
        codeShared = true
        freshTimer?.cancel()
        UIPasteboard.general.string = code
        AppModel.shared.toast("Code copied")
    }

    /// The share sheet with the bare code: whatever the friend pastes back
    /// must decode.
    func shareCode() {
        guard let code = manualCode else { return }
        codeShared = true
        freshTimer?.cancel()
        Share.present([code])
    }

    /// Confirm: the friend's code becomes the answer to our offer, on both
    /// sides; comparing the two codes picks the DTLS roles and the host seat.
    func confirmManual() {
        guard let s = session, let peer = s.peer, let mine = manualCode, !friendLocked else { return }
        let friend = friendCode.filter { !$0.isWhitespace }
        guard !friend.isEmpty else { return }
        if friend == mine {
            setStatus("That's your own code — paste your friend's", error: true)
            return
        }
        if let fd = SDPCodec.decode(friend) {
            let age = fd.mintedAt.map { "\(max(0, Int(Date().timeIntervalSince1970) - Int($0)))s old" } ?? "age unknown"
            NSLog("netlink: friend's code: %@ — %@", SDPCodec.candidateKinds(fd.sdp).joined(separator: " "), age)
        }
        // Byte order, as the browser compares its strings.
        let isHost = friend.utf8.lexicographicallyPrecedes(mine.utf8)
        guard let remote = SDPCodec.answerFrom(friend, setup: isHost ? "active" : "passive") else {
            setStatus("That code didn't read cleanly — recopy it and try again", error: true)
            return
        }
        s.isHost = isHost
        if isHost { peer.useOwnChannel() } else { peer.useFriendsChannel() }
        guard peer.setRemoteDescription(sdp: remote, type: "answer") else {
            setStatus("Pairing failed: the code was refused", error: true)
            return
        }
        friendLocked = true
        freshTimer?.cancel()
        setStatus("Connecting…")
        // A list with nothing routable leaves ICE checking forever.
        arm(s, after: Self.rtcDeadline) { [weak self] in
            NSLog("netlink: manual pairing deadline — no connection in %ds", Int(Self.rtcDeadline))
            self?.manualFailed()
        }
    }

    /// The traded codes are spent with the connection: both sides fail
    /// together, so both mint again together.
    private func manualFailed() {
        fail("Couldn't connect with those codes")
        if manualView && sheetUp {
            setStatus("Couldn't connect — trade these fresh codes and try again", error: true)
        }
    }

    #if DEBUG
    /// `-sheet link-transfer[:crown]`: the transfer screen for a screenshot,
    /// the friend crowned with `:crown` (no link is made).
    func debugTransferScene(peerCrown: Bool) {
        openSheet()
        self.peerCrown = peerCrown
        setStatus("Transferring games…")
    }

    /// `-link-manual`: the manual exchange, with our code written to
    /// tmp/linkcode.txt and the friend's read from tmp/friendcode.txt
    /// (ios/e2e/link.mjs).
    func debugManual() {
        openSheet()
        enterManual(attemptFailed: false)
        let tmp = URL(fileURLWithPath: NSTemporaryDirectory())
        let theirs = tmp.appendingPathComponent("friendcode.txt")
        try? FileManager.default.removeItem(at: theirs)
        func poll() {
            if let code = try? String(contentsOf: theirs, encoding: .utf8), !code.isEmpty, manualCode != nil {
                friendCode = code
                confirmManual()
                return
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.3, execute: poll)
        }
        poll()
    }

    private func debugCodeMinted(_ code: String) {
        let f = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("linkcode.txt")
        try? code.write(to: f, atomically: true, encoding: .utf8)
    }
    #endif

    // MARK: rollback setup

    private static func fnv1a(_ d: Data) -> UInt32 {
        var h: UInt32 = 0x811c9dc5
        d.prefix(1 << 20).forEach { h = (h ^ UInt32($0)) &* 0x01000193 }
        return h
    }

    private func send(_ bytes: [UInt8], _ s: Session) { s.peer?.send(Data(bytes)) }

    private static func be32(_ v: UInt32) -> [UInt8] {
        [UInt8(v >> 24), UInt8((v >> 16) & 0xff), UInt8((v >> 8) & 0xff), UInt8(v & 0xff)]
    }

    private static func read32(_ d: Data, _ at: Int) -> UInt32 {
        let i = d.startIndex + at
        return UInt32(d[i]) << 24 | UInt32(d[i + 1]) << 16 | UInt32(d[i + 2]) << 8 | UInt32(d[i + 3])
    }

    private func rbConnect(_ s: Session) {
        let gs = GameSession.shared
        guard let game = gs.game, let rom = try? Data(contentsOf: game.url),
              let state = gs.captureState() else {
            fail("Couldn't start the session: no game to link")
            return
        }
        // Frozen at the snapshot so the game cannot run past it.
        if !gs.paused { gs.setPaused(true) }
        let rb = RB()
        rb.localPlayer = s.isHost == true ? 0 : 1
        rb.epoch = s.isHost == true ? UInt32(Date().timeIntervalSince1970) : 0
        rb.ext = "." + game.ext
        rb.gamePath = game.coreURL.path
        rb.romBytes = rom
        rb.romHash = Self.fnv1a(rom)
        rb.romId = RomIdentity(rom)
        rb.localState = state
        s.rb = rb
        peerCrown = false
        setStatus("Syncing…")
        let own = Self.ownBuild()
        var hello: [UInt8] = [Self.hello]
        hello += Self.be32(rb.epoch) + Self.be32(rb.romHash)
        hello += Self.be32(rb.romId.len) + Self.be32(rb.romId.crc) + Self.be32(rb.romId.fnv)
        hello += Self.be32(own.hi) + Self.be32(own.lo) + Self.be32(own.built)
        hello.append(1 | (Supporter.storedUnlocked ? 2 : 0))  // checks sync; supports dingbat (the crown)
        var bios: [UInt32] = [0, 0]
        bios.withUnsafeMutableBufferPointer { dingbat_rollback_bios_identity($0.baseAddress) }
        rb.ownBios = (bios[0], bios[1])
        hello.append(UInt8(truncatingIfNeeded: bios[0]))
        hello += Self.be32(bios[1])
        let title = Array(Self.cartTitle(rom, gb: rb.ext != ".gba").utf8)
        hello.append(UInt8(title.count))
        hello += title
        send(hello, s)
    }

    /// The player's own state (their save's names and progress) goes only to
    /// a friend on the same game, or after this player's yes to a different one.
    private func sendOurState(_ rb: RB, _ s: Session) {
        guard !rb.stateSent, !rb.localState.isEmpty else { return }
        rb.stateSent = true
        let state = rb.localState
        send([Self.stateBegin] + Self.be32(UInt32(state.count)), s)
        var off = 0
        while off < state.count {
            let end = min(off + Self.chunk, state.count)
            var frame = Data([Self.stateChunk])
            frame.append(state[(state.startIndex + off) ..< (state.startIndex + end)])
            s.peer?.send(frame)
            off = end
        }
    }

    /// ROM streaming with backpressure (web rbSendRom): chunks while the
    /// send buffer is under the high water, the rest on bufferedAmountLow.
    private func pumpRom(_ s: Session) {
        guard let rb = s.rb, rb.romSendStarted, let peer = s.peer, rb.romSent < rb.romBytes.count else { return }
        while rb.romSent < rb.romBytes.count && peer.bufferedAmount <= Self.highWater {
            let end = min(rb.romSent + Self.chunk, rb.romBytes.count)
            var frame = Data([Self.romChunk])
            frame.append(rb.romBytes[(rb.romBytes.startIndex + rb.romSent) ..< (rb.romBytes.startIndex + end)])
            guard peer.send(frame) else { return }
            rb.romSent = end
        }
        showTransfer(rb)
    }

    private func sendOurRom(_ s: Session) {
        guard let rb = s.rb, !rb.romSendStarted else { return }
        rb.romSendStarted = true
        s.peer?.setBufferedLowThreshold(Self.highWater)
        send([Self.romBegin] + Self.be32(UInt32(rb.romBytes.count)), s)
        pumpRom(s)
    }

    /// The player's answer to the different-game question.
    func answerMismatch(_ yes: Bool) {
        askingMismatch = false
        guard let s = session, let rb = s.rb, rb.mismatchAsked, !rb.mismatchOk else { return }
        guard yes else {
            shutdown()
            return
        }
        rb.mismatchOk = true
        sendOurState(rb, s)
        holdRemoteRom(rb)  // one that came before this yes
        showTransfer(rb)
        // A friend that names its whole ROM is told whether we have it and
        // asks for ours if it needs it; an older build is just sent ours.
        if let want = rb.remoteRomId { answerRom(want, rb, s) } else { sendOurRom(s) }
        if rb.romWanted { sendOurRom(s) }
        tryInit(s)
    }

    /// Kept only once the player has said yes to the friend's game; one that
    /// arrives first waits in memory. Only a friend that names its whole ROM
    /// can be answered next time.
    private func holdRemoteRom(_ rb: RB) {
        guard rb.mismatchOk, rb.held == nil, let id = rb.remoteRomId, let bytes = rb.remoteRom else { return }
        rb.held = id
        DispatchQueue.global(qos: .utility).async { LinkHeldRoms.hold(id, bytes) }
    }

    private func showTransfer(_ rb: RB) {
        guard rb.needRom, rb.mismatchOk else { return }
        guard rb.friendAgreed else {
            setStatus("Waiting for your friend to agree…")
            return
        }
        // The friend's ROM is estimated at ours until its rom-begin lands.
        let total = rb.romBytes.count + (rb.remoteRomLen > 0 ? rb.remoteRomLen : rb.romBytes.count)
        guard total > 0 else { return }
        let pct = min(100, (rb.romSent + rb.romBuf.count + (rb.remoteRom?.count ?? 0)) * 100 / total)
        setStatus("Transferring games… \(pct)%")
    }

    private func rbMessage(_ data: Data, _ s: Session) {
        guard let rb = s.rb, let kind = data.first else { return }
        rb.lastMsgAt = Date()
        switch kind {
        case Self.input:
            guard rb.inited, data.count >= 7 else { return }
            let frame = Int32(bitPattern: Self.read32(data, 1))
            let i = data.startIndex + 5
            let bits = Int32(UInt16(data[i]) << 8 | UInt16(data[i + 1]))
            if frame > rb.lastRx { rb.lastRx = frame }
            dingbat_rollback_feed(frame, bits)
            syncPoll(s)
            resyncStep(s)
            return
        case Self.syncKind ... Self.resyncReadyKind:
            if rb.inited { syncMessage(kind, data, rb, s) }
            return
        case Self.resumeInfo:
            resumeInfoIn(data, rb, s)
            return
        case Self.resumeKind:
            resumeIn(data, rb, s)
            return
        case Self.ping:
            return
        case Self.bye:
            // Why the friend ended: its own Disconnect, or a failure there
            // (web rbMessage; tools/formal/WebState/LinkResume.lean bye_reason_heard).
            rb.byeIn = true
            let gaveUp = data.count >= 2 && data[data.startIndex + 1] == 1
            if s.started { peerGone(gaveUp ? "Couldn't reconnect" : "Your friend disconnected") }
            return
        case Self.ready:
            rb.remoteReady = true
            startIfReady(s)
            return
        case Self.speed:
            // A press that lost a crossing is dropped.
            if pressIn(data, &rb.speedReg, s) { GameSession.shared.remoteSpeed(rb.speedReg.on) }
            return
        case Self.pause:
            if pressIn(data, &rb.pauseReg, s) { GameSession.shared.remotePause(rb.pauseReg.on) }
            return
        case Self.haveRom:
            // Our ROM is already on the friend's side.
            rb.friendAgreed = true
            rb.friendHasRom = true
            rb.romSendStarted = true
            rb.romSent = rb.romBytes.count
            showTransfer(rb)
            return
        case Self.needRom:
            // Only to a friend this player agreed to connect to.
            rb.friendAgreed = true
            if rb.mismatchOk { sendOurRom(s) } else { rb.romWanted = true }
            showTransfer(rb)
            return
        case Self.away:
            if data.count >= 2 { peerAway(data[data.startIndex + 1] == 1) }
            return
        case Self.hello:
            // One per session: a repeat would rename the friend's game.
            guard data.count >= 9, !rb.remoteHello else { return }
            rb.remoteRomHash = Self.read32(data, 5)
            if s.isHost != true { rb.epoch = Self.read32(data, 1) }  // the host's clock
            rb.remoteHello = true
            // A friend that names its whole ROM also answers for ours; both
            // sides then compare whole ROMs, an older build the first 1 MB.
            let answers = data.count >= Self.helloLen
            if answers {
                rb.remoteRomId = RomIdentity(len: Self.read32(data, 9), crc: Self.read32(data, 13),
                                             fnv: Self.read32(data, 17))
            }
            if data.count >= Self.helloBuildLen {
                rb.peerCore = (Self.read32(data, 21), Self.read32(data, 25))
                rb.peerBuilt = Self.read32(data, 29)
                rb.peerSync = data[data.startIndex + 33] & 1 == 1
                peerCrown = data[data.startIndex + 33] & 2 != 0
            }
            if data.count >= Self.helloBiosLen {
                rb.peerBios = (UInt32(data[data.startIndex + 34]), Self.read32(data, 35))
            }
            if data.count > Self.helloBiosLen {
                let at = data.startIndex + Self.helloBiosLen
                let n = min(Int(data[at]), data.count - Self.helloBiosLen - 1)
                rb.peerTitle = Self.cleanTitle(data[(at + 1) ..< (at + 1 + n)])
            }
            if answers ? rb.remoteRomId != rb.romId : rb.remoteRomHash != rb.romHash {
                if !rb.mismatchAsked {
                    rb.needRom = true
                    rb.mismatchAsked = true
                    mismatchTitle = rb.peerTitle
                    if let auto = Self.autoMismatch, auto.after == 0 {
                        answerMismatch(auto.yes)
                    } else {
                        askingMismatch = true
                        if let auto = Self.autoMismatch {
                            DispatchQueue.main.asyncAfter(deadline: .now() + auto.after) { [weak self] in
                                if self?.askingMismatch == true { self?.answerMismatch(auto.yes) }
                            }
                        }
                    }
                }
            } else {
                sendOurState(rb, s)
            }
        case Self.stateBegin:
            guard data.count >= 5 else { return }
            rb.stateLen = Int(Self.read32(data, 1))
            guard rb.stateLen > 0 && rb.stateLen <= Self.stateMax else {
                fail("Your friend's game state looks invalid — try again")
                return
            }
            rb.stateBuf = Data()
            rb.stateBuf.reserveCapacity(rb.stateLen)
        case Self.stateChunk:
            guard rb.stateLen > 0, rb.stateLen <= Self.stateMax,
                  rb.stateBuf.count + data.count - 1 <= rb.stateLen else { return }
            rb.stateBuf.append(data.dropFirst())
            if rb.stateBuf.count >= rb.stateLen { rb.remoteState = rb.stateBuf }
        case Self.romBegin:
            // Only a friend whose game differs sends one, only once, and only before the start.
            guard data.count >= 5, rb.needRom, !rb.inited, rb.remoteRom == nil, rb.remoteRomLen == 0 else { return }
            let len = Int(Self.read32(data, 1))
            guard len > 0 && len <= Self.romMax else {
                fail("Your friend's game looks invalid — try again")
                return
            }
            rb.friendAgreed = true
            rb.remoteRomLen = len
            rb.romBuf = Data()
            rb.romBuf.reserveCapacity(len)
            showTransfer(rb)
        case Self.romChunk:
            guard rb.remoteRomLen > 0, rb.remoteRom == nil,
                  rb.romBuf.count + data.count - 1 <= rb.remoteRomLen else { return }
            rb.romBuf.append(data.dropFirst())
            showTransfer(rb)
            if rb.romBuf.count >= rb.remoteRomLen {
                guard Self.fnv1a(rb.romBuf) == rb.remoteRomHash,
                      rb.remoteRomId.map({ RomIdentity(rb.romBuf) == $0 }) ?? true else {
                    fail("Game transfer was corrupted — try again")
                    return
                }
                rb.remoteRom = rb.romBuf
                rb.romBuf = Data()
                holdRemoteRom(rb)
            }
        default:
            return
        }
        tryInit(s)
    }

    /// The friend named its whole ROM: look for it in the library (off the
    /// main thread), and say whether it needs to come over.
    private func answerRom(_ want: RomIdentity, _ rb: RB, _ s: Session) {
        let entries = RomLibrary.shared.entries
        DispatchQueue.global(qos: .userInitiated).async {
            let own = LinkRomLookup.find(want, in: entries)
            let bytes = own ?? LinkHeldRoms.find(want)
            DispatchQueue.main.async { [weak self] in
                guard let self, s.rb === rb else { return }
                if let bytes {
                    rb.remoteRom = bytes
                    rb.remoteRomLen = bytes.count
                    rb.romFromLibrary = own != nil
                    if own == nil { rb.held = want }
                    NSLog("%@", own != nil ? "netlink: the friend's game is in the library — not transferred"
                                           : "netlink: the friend's game is still here from an earlier link — not transferred")
                    self.send([Self.haveRom], s)
                } else {
                    self.send([Self.needRom], s)
                }
                self.showTransfer(rb)
                self.tryInit(s)
            }
        }
    }

    /// The friend's hello, state and (cross-game) ROM in hand: build both
    /// cores, load each player's snapshot, say ready.
    private func tryInit(_ s: Session) {
        guard let rb = s.rb, !rb.inited, rb.remoteHello, let remoteState = rb.remoteState else { return }
        if rb.needRom && (rb.remoteRom == nil || !rb.mismatchOk) { return }
        rb.inited = true
        // This player's core runs on the game's own files (its battery save
        // is the game's); the friend's on a copy in Caches/link.
        let fm = FileManager.default
        let dir = fm.urls(for: .cachesDirectory, in: .userDomainMask)[0].appendingPathComponent("link")
        try? fm.createDirectory(at: dir, withIntermediateDirectories: true)
        let remote = dir.appendingPathComponent("rbrom\(1 - rb.localPlayer)\(rb.ext)")
        try? fm.removeItem(at: remote)
        try? fm.removeItem(at: remote.deletingPathExtension().appendingPathExtension("sav"))
        do {
            try (rb.needRom ? rb.remoteRom! : rb.romBytes).write(to: remote)
        } catch {
            fail("Couldn't start the session: \(error.localizedDescription)")
            return
        }
        let rom0 = rb.localPlayer == 0 ? rb.gamePath : remote.path
        let rom1 = rb.localPlayer == 0 ? remote.path : rb.gamePath
        rb.rom0Path = rom0
        rb.rom1Path = rom1
        GameSession.shared.linkWillStart()
        dingbat_rollback_set_bios_hle(Self.biosHle(rb) ? 1 : 0)
        guard dingbat_rollback_init(rom0, rom1, Int32(rb.localPlayer), Double(rb.epoch)) == 1 else {
            let state = rb.localState
            fail("Couldn't start the link session")
            GameSession.shared.restoreAfterFailedLink(state)
            return
        }
        let host = rb.localPlayer == 0 ? rb.localState : remoteState
        let guest = rb.localPlayer == 0 ? remoteState : rb.localState
        func load(_ p: Int32, _ d: Data) -> Bool {
            d.withUnsafeBytes { dingbat_rollback_load_state(p, $0.baseAddress, Int32($0.count)) == 1 }
        }
        guard load(0, host), load(1, guest) else {
            fail("Couldn't sync game state — are you both on the latest dingbat?")
            return
        }
        rb.localReady = true
        send([Self.ready], s)
        setStatus(rb.needRom ? "Ready — waiting for your friend…" : "Waiting for your friend…")
        startIfReady(s)
    }

    private func startIfReady(_ s: Session) {
        guard let rb = s.rb, rb.inited, rb.localReady, rb.remoteReady, !s.started else { return }
        s.started = true
        linked = true
        connecting = false
        setStatus("")
        let model = AppModel.shared
        model.sheetPausedGame = false
        if case .link = model.sheet { model.sheet = nil }
        // Begun from the paused hero's ⋯: the session plays on the play screen.
        if model.screen != .play { withAnimation(Motion.arrive(Motion.base)) { model.screen = .play } }
        GameSession.shared.enterLinked()
        model.toast(s.isHost == true ? "Player 2 connected — full speed" : "Connected — full speed")
        Haptic.success()
        if s.isHost == true { offerResume(rb, s) }
        schedulePing(s)
        // The ROMs and states now live in the cores.
        rb.romBytes = Data()
        rb.remoteRom = nil
        rb.romBuf = Data()
        rb.localState = Data()
        rb.remoteState = nil
        rb.stateBuf = Data()
    }

    // MARK: sync checks (web netplay.js "Sync checks"; tools/formal/WebState/LinkSync.lean)

    /// Both games' fingerprints cross every 120 frames (gba/rollback.rs
    /// sync_every). They differ: both stop at the later of two proposed
    /// frames, send the friend their own game's state, and start the session
    /// again from the two states. Only to a friend whose HELLO says it checks.
    private final class Resync {
        let gen: UInt8
        let mineT: Int32
        var target: Int32 = -1
        var mine: Data?
        var sent = false
        var inBuf = Data()
        var inLen = -1
        var applied = false
        var friendReady = false
        let t0 = CACurrentMediaTime()
        init(gen: UInt8, mineT: Int32) { self.gen = gen; self.mineT = mineT }
    }

    private static let resyncMargin: Int32 = 60
    private static let resyncWarnCount = 3
    private static let resyncWarnWindow: TimeInterval = 600
    private static let syncKeep = 8

    /// This build's emulation-core id and build time, for the HELLO.
    private static func ownBuild() -> (hi: UInt32, lo: UInt32, built: UInt32) {
        var id: [UInt32] = [0, 0]
        id.withUnsafeMutableBufferPointer { dingbat_core_id($0.baseAddress) }
        let built = AppStatus.buildTime.map { UInt32(max(0, $0.timeIntervalSince1970)) } ?? 0
        return (id[0], id[1], built)
    }

    /// The friend's GBA BIOS differs: both sides' session cores run HLE
    /// without an image (the same answer on both). An older friend names
    /// none: each runs its own, as before.
    private static func biosHle(_ rb: RB) -> Bool {
        guard let t = rb.peerBios else { return false }
        return t.mode != rb.ownBios.mode || t.hash != rb.ownBios.hash
    }

    /// The session the engine is in: a re-sync's once this side restarted.
    private func sessionGen(_ rb: RB) -> UInt8 {
        if let r = rb.resync, r.applied { return r.gen }
        return rb.resyncGen
    }

    private func keep(_ d: inout [Int32: (UInt32, UInt32)]) {
        while d.count > Self.syncKeep, let oldest = d.keys.min() { d.removeValue(forKey: oldest) }
    }

    /// Fingerprints the core has made final: send each, compare.
    private func syncPoll(_ s: Session) {
        guard let rb = s.rb, rb.inited else { return }
        var out: [UInt32] = [0, 0, 0]
        while out.withUnsafeMutableBufferPointer({ dingbat_rollback_sync_poll($0.baseAddress) }) == 1 {
            let frame = Int32(bitPattern: out[0])
            rb.syncMine[frame] = (out[1], out[2])
            keep(&rb.syncMine)
            if rb.peerSync && !rb.reconnecting {
                send([Self.syncKind, sessionGen(rb)] + Self.be32(out[0]) + Self.be32(out[1]) + Self.be32(out[2]), s)
            }
            syncCompare(rb, frame, s)
        }
    }

    private func syncCompare(_ rb: RB, _ frame: Int32, _ s: Session) {
        guard rb.resync == nil || rb.resync?.applied == true,
              let m = rb.syncMine[frame], let t = rb.syncTheirs[frame] else { return }
        rb.syncMine.removeValue(forKey: frame)
        rb.syncTheirs.removeValue(forKey: frame)
        rb.syncChecks += 1
        if m == t { return }
        rb.syncMismatches += 1
        NSLog("netlink: out of sync at frame %d — re-syncing", frame)
        resyncBegin(rb, s)
    }

    private func resyncBegin(_ rb: RB, _ s: Session) {
        guard rb.resync == nil, rb.inited, !rb.reconnecting, rb.peerSync else { return }
        let r = Resync(gen: rb.resyncGen &+ 1, mineT: dingbat_rollback_head() + Self.resyncMargin)
        rb.resync = r
        send([Self.resyncKind, r.gen] + Self.be32(UInt32(bitPattern: r.mineT)), s)
    }

    /// The frame loop's barrier (GameSession.linkedFrames): no frame past
    /// the stop frame, or past our own proposal until the friend's is in.
    var atBarrier: Bool {
        // Restarted: a new session the old stop frame says nothing about
        // (web rbAtBarrier).
        guard let r = session?.rb?.resync, !r.applied else { return false }
        return dingbat_rollback_head() > (r.target >= 0 ? r.target : r.mineT)
    }

    /// Every display tick of linked play, ticked or not.
    func onLinkedFrame() {
        guard let s = session, s.started else { return }
        syncPoll(s)
        resyncStep(s)
    }

    private func resyncStep(_ s: Session) {
        guard let rb = s.rb, let r = rb.resync, r.target >= 0 else { return }
        // At the stop frame with every input to it: our own game is final.
        if !r.sent && dingbat_rollback_head() == r.target + 1 && dingbat_rollback_confirmed() == r.target {
            let n = dingbat_rollback_dump_packed(Int32(rb.localPlayer))
            guard n > 0, let p = dingbat_rollback_dump_data() else {
                peerGone("Couldn't re-sync with your friend")
                return
            }
            let mine = Data(bytes: p, count: Int(n))
            r.mine = mine
            send([Self.resyncBeginKind, r.gen] + Self.be32(UInt32(n)), s)
            var off = 0
            while off < mine.count {
                let end = min(off + Self.chunk, mine.count)
                var frame = Data([Self.resyncChunkKind])
                frame.append(mine[(mine.startIndex + off) ..< (mine.startIndex + end)])
                s.peer?.send(frame)
                off = end
            }
            r.sent = true
        }
        if r.sent && !r.applied && r.inLen >= 0 && r.inBuf.count >= r.inLen { resyncApply(rb, r, s) }
        if r.applied && r.friendReady {
            rb.resyncGen = r.gen
            rb.resync = nil
            rb.resyncs += 1
            NSLog("netlink: back in sync with the friend (%ld ms)", Int((CACurrentMediaTime() - r.t0) * 1000))
            resyncWarn(rb)
        }
    }

    /// The session again from the two states, as tryInit starts it (the
    /// ROMs are still where it put them); frame counts start over at 0.
    private func resyncApply(_ rb: RB, _ r: Resync, _ s: Session) {
        dingbat_rollback_set_bios_hle(Self.biosHle(rb) ? 1 : 0)
        guard let mine = r.mine,
              dingbat_rollback_init(rb.rom0Path, rb.rom1Path, Int32(rb.localPlayer), Double(rb.epoch)) == 1 else {
            peerGone("Couldn't re-sync with your friend")
            return
        }
        func load(_ p: Int32, _ d: Data) -> Bool {
            d.withUnsafeBytes { dingbat_rollback_load_state(p, $0.baseAddress, Int32($0.count)) == 1 }
        }
        // Our own game first: if the friend's then fails, the session ends
        // with the core we keep holding it, not a fresh boot.
        let own = Int32(rb.localPlayer)
        guard load(own, mine), load(1 - own, r.inBuf) else {
            peerGone("Couldn't re-sync with your friend")
            return
        }
        rb.lastRx = -1
        rb.sentCount = 0
        rb.syncMine.removeAll()
        rb.syncTheirs.removeAll()
        r.applied = true
        r.mine = nil
        r.inBuf = Data()
        send([Self.resyncReadyKind, r.gen], s)
    }

    /// Several re-syncs close together: say why (web rbResyncWarn).
    private func resyncWarn(_ rb: RB) {
        let now = Date()
        rb.resyncAt = rb.resyncAt.filter { now.timeIntervalSince($0) < Self.resyncWarnWindow } + [now]
        guard !rb.resyncWarned, rb.resyncAt.count >= Self.resyncWarnCount else { return }
        rb.resyncWarned = true
        let own = Self.ownBuild()
        var msg = "The link keeps drifting out of sync with your friend's game. If it goes on, report a bug from Settings."
        if let peer = rb.peerCore, peer.0 != 0 || peer.1 != 0, own.hi != 0 || own.lo != 0,
           peer.0 != own.hi || peer.1 != own.lo {
            let older = rb.peerBuilt != 0 && own.built != 0
                ? (rb.peerBuilt < own.built ? "Your friend's is older: updating it keeps you in step."
                                             : "Yours is older: updating it keeps you in step.")
                : "Updating the older one keeps you in step."
            msg = "You and your friend run different versions of dingbat's emulator, so your games keep drifting apart. " + older
        }
        AppModel.shared.toast(msg, duration: 15)
    }

    private func syncMessage(_ kind: UInt8, _ data: Data, _ rb: RB, _ s: Session) {
        let b = data.startIndex
        switch kind {
        case Self.syncKind:
            guard data.count >= 14, data[b + 1] == sessionGen(rb) else { return }
            let frame = Int32(bitPattern: Self.read32(data, 2))
            rb.syncTheirs[frame] = (Self.read32(data, 6), Self.read32(data, 10))
            keep(&rb.syncTheirs)
            syncCompare(rb, frame, s)
        case Self.resyncKind:
            guard data.count >= 6, data[b + 1] == rb.resyncGen &+ 1 else { return }
            if rb.resync == nil { resyncBegin(rb, s) }
            guard let r = rb.resync else { return }
            r.target = max(r.mineT, Int32(bitPattern: Self.read32(data, 2)))
        case Self.resyncBeginKind:
            guard let r = rb.resync, data.count >= 6, data[b + 1] == r.gen else { return }
            r.inLen = Int(Self.read32(data, 2))
            guard r.inLen > 0 && r.inLen <= Self.stateMax else {
                peerGone("Couldn't re-sync with your friend")
                return
            }
            r.inBuf = Data()
            r.inBuf.reserveCapacity(r.inLen)
        case Self.resyncChunkKind:
            guard let r = rb.resync, r.inLen >= 0, r.inBuf.count + data.count - 1 <= r.inLen else { return }
            r.inBuf.append(data.dropFirst())
        case Self.resyncReadyKind:
            if let r = rb.resync, data.count >= 2, data[b + 1] == r.gen { r.friendReady = true }
        default:
            return
        }
        resyncStep(s)
    }

    // MARK: the running session

    func sendInput(frame: Int32, bits: UInt16) {
        guard let s = session, s.started, let rb = s.rb else { return }
        logSent(rb, frame, bits)
        if rb.reconnecting { return }  // resent once the friend says what it has
        sendInputWire(frame: frame, bits: bits, s)
    }

    private func sendInputWire(frame: Int32, bits: UInt16, _ s: Session) {
        send([Self.input] + Self.be32(UInt32(bitPattern: frame)) + [UInt8(bits >> 8), UInt8(bits & 0xff)], s)
    }

    /// Pause and 2x are one value shared by both sides, and either player
    /// can change it, so two presses can cross on the wire. Each press is
    /// numbered one past the highest this side has seen; both sides keep
    /// the highest press, the host's on a tie, so once neither press is in
    /// flight they hold the same one, whatever order they arrived in (web
    /// rbPress; tools/formal/WebState/LinkResume.lean `presses_agree`).
    struct Press {
        var on: Bool
        var n: UInt32 = 0
        var host = true

        func beats(_ b: Press) -> Bool { n > b.n || (n == b.n && host && !b.host) }
    }

    /// 2x and pause drive both sides (a one-sided 2x or pause just stalls
    /// the friend at the prediction window).
    func sendSpeed(_ on: Bool) {
        guard let s = session, s.started, let rb = s.rb, !rb.reconnecting else { return }
        press(Self.speed, &rb.speedReg, on, s)
    }

    func sendPause(_ on: Bool) {
        guard let s = session, s.started, let rb = s.rb, !rb.reconnecting else { return }
        press(Self.pause, &rb.pauseReg, on, s)
    }

    private func press(_ kind: UInt8, _ reg: inout Press, _ on: Bool, _ s: Session) {
        reg = Press(on: on, n: reg.n &+ 1, host: s.isHost == true)
        send([kind, on ? 1 : 0] + Self.be32(reg.n), s)
    }

    /// The friend's press: taken only if it beats the one we hold.
    private func pressIn(_ data: Data, _ reg: inout Press, _ s: Session) -> Bool {
        guard data.count >= 2 else { return false }
        let on = data[data.startIndex + 1] == 1
        // A build before the numbering: as it was, the last to arrive wins.
        guard data.count >= 6 else {
            reg.on = on
            return true
        }
        let cand = Press(on: on, n: Self.read32(data, 2), host: s.isHost != true)
        guard cand.beats(reg) else { return false }
        reg = cand
        return true
    }

    // MARK: away (web "Away" in netplay.js)

    private var peerAwayAt: Date?
    private var awayCardWork: DispatchWorkItem?
    private var wentAwayAt: Date?
    /// A session end this player missed in the background, told on return.
    private var goneWhileAway: String?
    private var awayTask: UIBackgroundTaskIdentifier = .invalid

    /// To the background: the display link stops, so this game pauses and
    /// the friend's waits at the prediction limit. Say so; a background
    /// task gives the message time to leave (and the link a little time to
    /// live) before iOS suspends the app.
    private func wentAway() {
        guard let s = session, s.started else { return }
        wentAwayAt = Date()
        if awayTask == .invalid {
            awayTask = UIApplication.shared.beginBackgroundTask(withName: "link away") { [weak self] in
                NSLog("netlink: background time ran out; iOS suspends the app (and the link)")
                self?.endAwayTask()
            }
        }
        NSLog("netlink: away")
        send([Self.away, 1], s)
        if let rb = s.rb { Self.markLive(rb) }  // the app iOS may kill
    }

    private func endAwayTask() {
        guard awayTask != .invalid else { return }
        UIApplication.shared.endBackgroundTask(awayTask)
        awayTask = .invalid
    }

    private func backFromAway() {
        endAwayTask()
        defer { wentAwayAt = nil; goneWhileAway = nil }
        if let msg = goneWhileAway {
            AppModel.shared.toast(msg, duration: 6)
            return
        }
        guard let at = wentAwayAt, let s = session, s.started else { return }
        send([Self.away, 0], s)
        let away = Date().timeIntervalSince(at)
        NSLog("netlink: back after %@", Self.fmtAway(away))
        // A suspended app learns the link died only once it wakes: say the
        // friend waited only if the session is still up a moment later.
        if away >= Self.awayToastAfter {
            DispatchQueue.main.asyncAfter(deadline: .now() + Self.backToastDelay) { [weak self] in
                guard let self, self.session === s, s.started, s.rb?.reconnecting != true else { return }
                AppModel.shared.toast("Your game was paused for \(Self.fmtAway(away)) — your friend waited")
            }
        }
    }

    private func peerAway(_ on: Bool) {
        if on {
            guard peerAwayAt == nil else { return }
            let at = Date()
            peerAwayAt = at
            NSLog("netlink: friend switched away")
            let work = DispatchWorkItem { [weak self] in self?.peerAwayShown = at }
            awayCardWork = work
            DispatchQueue.main.asyncAfter(deadline: .now() + Self.awayCardDelay, execute: work)
            return
        }
        guard let at = peerAwayAt else { return }
        let away = Date().timeIntervalSince(at)
        NSLog("netlink: friend back after %@", Self.fmtAway(away))
        clearPeerAway()
        if away >= Self.awayToastAfter { AppModel.shared.toast("Friend's back — link resumed") }
    }

    private func clearPeerAway() {
        awayCardWork?.cancel()
        awayCardWork = nil
        peerAwayAt = nil
        peerAwayShown = nil
    }

    static func fmtAway(_ t: TimeInterval) -> String {
        let s = Int(t)
        return "\(s / 60):" + String(format: "%02d", s % 60)
    }

    // MARK: resume (web "Resume" in netplay.js)
    //
    // A dropped connection needn't end the session: both games are frozen at
    // the prediction limit, so the link picks up where it stopped. The host
    // deals a retry code (long and random, never one of the short codes
    // people pick) and a session id at the start; the guest echoes them. On
    // a drop both rendezvous on the retry code, open a new connection and
    // swap RESUME: each resends the inputs the other missed, then its pause
    // and 2x state, and they play on. Not offered for a manual-code pairing
    // (no server to redial). Closures here hold the session, its RB, sockets
    // and peers weakly: they are stored on those same objects.

    /// web RB_RESUME_ANSWER_MS / RB_REWAIT_MS / RB_DISCONNECTED_MS
    private static let resumeAnswerDeadline: TimeInterval = 10
    private static let rewaitInterval: TimeInterval = 25
    private static let disconnectedGrace: TimeInterval = 10

    private var canResume: Bool {
        guard let s = session, s.started, let rb = s.rb else { return false }
        return rb.resumeOk && !rb.byeIn
    }

    private static let retryAlphabet = Array("ABCDEFGHJKLMNPQRSTUVWXYZ23456789")

    private static func resumeInfoMsg(_ sid: UInt32, _ code: String) -> [UInt8] {
        [resumeInfo] + be32(sid) + Array(code.utf8)
    }

    private func schedule(_ t: TimeInterval, _ f: @escaping () -> Void) -> DispatchWorkItem {
        let w = DispatchWorkItem(block: f)
        DispatchQueue.main.asyncAfter(deadline: .now() + t, execute: w)
        return w
    }

    private func schedulePing(_ s: Session) {
        s.ping = schedule(Self.pingInterval) { [weak self, weak s] in
            guard let self, let s, self.session === s else { return }
            if s.rb?.reconnecting != true { self.send([Self.ping], s) }
            self.schedulePing(s)
        }
    }

    private func offerResume(_ rb: RB, _ s: Session) {
        guard !s.manual else { return }
        rb.resumeSid = UInt32.random(in: 1 ... .max)
        rb.resumeCode = "RS" + String((0..<14).map { _ in Self.retryAlphabet[Int.random(in: 0..<32)] })
        send(Self.resumeInfoMsg(rb.resumeSid, rb.resumeCode), s)
        Self.markLive(rb)
    }

    private func resumeInfoIn(_ data: Data, _ rb: RB, _ s: Session) {
        guard data.count >= 8 else { return }
        let sid = Self.read32(data, 1)
        let code = String(decoding: data.dropFirst(5), as: UTF8.self)
        guard code.count >= 8, code.count <= 32, code.allSatisfy({ $0.isASCII && ($0.isUppercase || $0.isNumber) }) else { return }
        if rb.resumeCode.isEmpty {  // guest: take it and echo it
            rb.resumeSid = sid
            rb.resumeCode = code
            rb.resumeOk = true
            send(Self.resumeInfoMsg(sid, code), s)
            Self.markLive(rb)
        } else if rb.resumeSid == sid && rb.resumeCode == code {
            rb.resumeOk = true  // host: the guest has it
        }
    }

    /// The input log, a ring: every input sent, in frame order.
    private func logSent(_ rb: RB, _ frame: Int32, _ bits: UInt16) {
        let i = rb.sentCount % Self.sentLogMax
        rb.sentFrames[i] = frame
        rb.sentBits[i] = bits
        rb.sentCount += 1
    }

    /// The connection is gone: redial if both sides can, else end as before.
    private func dropped(_ why: String, _ endMsg: String) {
        // A re-sync's frame counts and states don't survive a redial.
        if session?.rb?.resync != nil {
            peerGone("Lost the link while getting back in sync with your friend")
            return
        }
        if canResume { beginResume(why) }
        else { peerGone(session?.rb?.byeIn == true ? "Your friend disconnected" : endMsg) }
    }

    /// "disconnected" may recover; past the grace it redials (an engine that
    /// never reaches "failed" mustn't strand the session).
    private func watchDisconnected(_ peer: RTCPeer, _ st: String, _ s: Session) {
        guard let rb = s.rb else { return }
        rb.discTimer?.cancel()
        rb.discTimer = nil
        guard st == "disconnected" else { return }
        rb.discTimer = schedule(Self.disconnectedGrace) { [weak self, weak s, weak peer] in
            guard let self, let s, let peer, self.session === s, s.peer === peer else { return }
            self.dropped("disconnected for \(Int(Self.disconnectedGrace)) s", "Lost the connection to your friend")
        }
    }

    private func beginResume(_ why: String) {
        guard let s = session, let rb = s.rb else { return }
        if rb.reconnecting {
            // A new channel died before the friend's RESUME: dial again.
            rsAgain(rb, s, why)
            return
        }
        // Back from a suspension longer than the friend waits: it has given up.
        if let last = rb.lastMsgAt, Date().timeIntervalSince(last) > Self.resumeGiveUp {
            NSLog("netlink: %@ after %.0f s of silence — the friend has given up", why, Date().timeIntervalSince(last))
            peerGone("Lost the connection to your friend")
            return
        }
        rb.reconnecting = true
        rb.rsAttempt = 0
        rb.reconnectAt = Date()
        reconnectAway = peerAwayAt != nil
        reconnectingSince = rb.reconnectAt
        Self.markLive(rb)
        NSLog("netlink: %@ — redialing on the retry code", why)
        if reconnectAway { NSLog("netlink: the friend was away at the drop: the card waits on them") }
        rsDetach(rb, s)
        rb.giveUp?.cancel()
        rb.giveUp = schedule(Self.resumeGiveUp) { [weak self, weak s, weak rb] in
            guard let self, let s, let rb, self.session === s, rb.reconnecting else { return }
            NSLog("netlink: no reconnect in %.0f s — giving up", Self.resumeGiveUp)
            self.peerGone("Couldn't reconnect")
        }
        rsDial(rb, s)
    }

    /// Let go of the dead or half-made connection: the server socket, the
    /// pairing in flight, an adopted channel, and their timers.
    private func rsDetach(_ rb: RB, _ s: Session) {
        rb.rsTimer?.cancel()
        rb.rsTimer = nil
        rb.rsRewait?.cancel()
        rb.rsRewait = nil
        rb.discTimer?.cancel()
        rb.discTimer = nil
        rb.rsWs?.close()
        rb.rsWs = nil
        let peers = [rb.rsPeer, s.peer].compactMap { $0 }
        rb.rsPeer = nil
        rb.rsOpen = false
        rb.rsSdpIn = false
        rb.rsEarly = []
        s.peer = nil
        s.rtcConnected = false
        for p in peers { p.close() }
    }

    /// This attempt is over: dial again, backing off within the server's
    /// rendezvous rate, until resumed or given up (also checked against the
    /// clock: the give-up timer doesn't run while the app is suspended).
    private func rsAgain(_ rb: RB, _ s: Session, _ why: String, now: Bool = false) {
        guard session === s, rb.reconnecting else { return }
        if Date().timeIntervalSince(rb.reconnectAt) > Self.resumeGiveUp {
            peerGone("Couldn't reconnect")
            return
        }
        NSLog("netlink: redial: %@", why)
        rsDetach(rb, s)
        let delay = now ? 0 : min(2.0 * pow(2.0, Double(rb.rsAttempt)), 15)
        if !now { rb.rsAttempt += 1 }
        rb.rsTimer = schedule(delay) { [weak self, weak s, weak rb] in
            guard let self, let s, let rb else { return }
            self.rsDial(rb, s)
        }
    }

    /// Stop redialing (resumed, or the session is ending). An adopted
    /// channel stays the session's.
    private func rsStop(_ rb: RB) {
        rb.reconnecting = false
        reconnectingSince = nil
        reconnectAway = false
        rb.giveUp?.cancel()
        rb.giveUp = nil
        rb.rsTimer?.cancel()
        rb.rsTimer = nil
        rb.rsRewait?.cancel()
        rb.rsRewait = nil
        rb.rsWs?.close()
        rb.rsWs = nil
        if let p = rb.rsPeer, p !== session?.peer { p.close() }
        rb.rsPeer = nil
    }

    /// Back in the foreground while redialing: dial at once (a socket left
    /// waiting through a suspension may be dead without anyone hearing).
    private func redialNowIfWaiting() {
        // Not mid-pairing: a pairing about to open would be torn down for
        // both (its 20 s deadline covers one that won't).
        guard let s = session, let rb = s.rb, rb.reconnecting, rb.rsPeer == nil else { return }
        rsAgain(rb, s, "back in the foreground", now: true)
    }

    /// One rendezvous on the retry code. The socket stays until the friend's
    /// RESUME: leaving at our own open would make the server close the
    /// friend's socket while its channel may still be opening.
    private func rsDial(_ rb: RB, _ s: Session) {
        guard session === s, rb.reconnecting else { return }
        let ws = LinkSignaling()
        rb.rsWs = ws
        ws.onOpen = { [weak self, weak s, weak rb, weak ws] in
            guard let self, let s, let rb, let ws, self.session === s, rb.rsWs === ws else { return }
            ws.send(["t": "rendezvous", "code": rb.resumeCode, "id": Self.pageID, "v": Self.signalProtocol])
        }
        ws.onClose = { [weak self, weak s, weak rb, weak ws] _ in
            guard let self, let s, let rb, let ws, rb.rsWs === ws else { return }
            // A pairing under way finishes on its own (or its deadline redials).
            if rb.rsOpen || rb.rsSdpIn { rb.rsWs = nil; return }
            self.rsAgain(rb, s, "server socket closed")
        }
        ws.onMessage = { [weak self, weak s, weak rb, weak ws] msg in
            guard let self, let s, let rb, let ws, self.session === s, rb.rsWs === ws else { return }
            switch msg["t"] as? String {
            case "waiting":
                NSLog("netlink: redial: waiting for the friend")
                rb.rsAttempt = 0  // the server answers: no backoff next time
                rb.rsRewait?.cancel()
                rb.rsRewait = self.schedule(Self.rewaitInterval) { [weak self, weak s, weak rb, weak ws] in
                    guard let self, let s, let rb, let ws, rb.rsWs === ws, rb.rsPeer == nil else { return }
                    self.rsAgain(rb, s, "still waiting — rendezvous again", now: true)
                }
            case "paired":
                NSLog("netlink: redial: paired %@", (msg["role"] as? String) ?? "?")
                rb.rsRewait?.cancel()
                self.rsStartRtc(rb, s, ws, offerer: (msg["role"] as? String) == "host")
            case "sdp":
                guard let peer = rb.rsPeer, let d = msg["d"] as? [String: Any],
                      let sdp = d["sdp"] as? String, let type = d["type"] as? String else { return }
                rb.rsSdpIn = true
                if !peer.setRemoteDescription(sdp: sdp, type: type) { self.rsAgain(rb, s, "bad description") }
            case "ice":
                guard let peer = rb.rsPeer, let c = msg["c"] as? [String: Any],
                      let cand = c["candidate"] as? String else { return }
                peer.addRemoteCandidate(cand, mid: c["sdpMid"] as? String)
            case "peer-closed":
                // With the descriptions crossed the friend has most likely
                // opened its channel: leave it to ours, or the deadline.
                if !rb.rsOpen && !rb.rsSdpIn { self.rsAgain(rb, s, "friend left the server") }
            case "bye":
                // The friend ended the session while the link was down, and
                // left a goodbye on the code (leaveNote).
                rb.byeIn = true
                let gaveUp = (msg["why"] as? String) == "gave-up"
                NSLog("netlink: redial: the friend %@", gaveUp ? "gave up" : "left")
                self.peerGone(gaveUp ? "Couldn't reconnect" : "Your friend disconnected")
            case "error" where msg["code"] as? String == "update":
                // No redial can get past this one.
                AppStatus.shared.check()
                self.peerGone((msg["msg"] as? String) ?? "Update dingbat to link online")
            case "error":
                self.rsAgain(rb, s, "server: " + ((msg["msg"] as? String) ?? "error"))
            default:
                break
            }
        }
        ws.connect()
    }

    private func rsStartRtc(_ rb: RB, _ s: Session, _ ws: LinkSignaling, offerer: Bool) {
        guard let peer = RTCPeer(iceServers: Self.iceServers, offerer: offerer) else {
            rsAgain(rb, s, "no peer connection")
            return
        }
        rb.rsPeer = peer
        rb.rsOpen = false
        rb.rsSdpIn = false
        rb.rsTimer?.cancel()
        rb.rsTimer = schedule(Self.resumePairDeadline) { [weak self, weak s, weak rb, weak peer] in
            guard let self, let s, let rb, let peer, rb.rsPeer === peer, !rb.rsOpen else { return }
            self.rsAgain(rb, s, "no channel after pairing")
        }
        peer.onLocalDescription = { [weak ws] sdp, type in ws?.send(["t": "sdp", "d": ["type": type, "sdp": sdp]]) }
        peer.onLocalCandidate = { [weak ws] cand, mid in
            ws?.send(["t": "ice", "c": ["candidate": cand, "sdpMid": mid, "sdpMLineIndex": 0]])
        }
        peer.onState = { [weak self, weak s, weak rb, weak peer] st in
            guard let self, let s, let rb, let peer, rb.rsPeer === peer, !rb.rsOpen, st == "failed" else { return }
            self.rsAgain(rb, s, "ICE failed")
        }
        peer.onOpen = { [weak self, weak s, weak rb, weak peer] in
            guard let self, let s, let rb, let peer else { return }
            self.rsAdopt(rb, s, peer)
        }
        // Wired from the start: a message can be posted before our open.
        peer.onMessage = { [weak self, weak s, weak rb, weak peer] data in
            guard let self, let s, let rb, let peer, self.session === s else { return }
            if s.peer === peer { self.rbMessage(data, s) }
            else if rb.rsPeer === peer { rb.rsEarly.append(data) }
        }
    }

    /// The new channel is open: it becomes the session's and says what this
    /// side has. Inputs, pause and 2x stay held until the friend's RESUME
    /// says what it has; no RESUME in time dials again.
    private func rsAdopt(_ rb: RB, _ s: Session, _ peer: RTCPeer) {
        // libdatachannel can report a channel open more than once, even
        // after the resume: never treat the session's own peer as stale.
        if s.peer === peer || (rb.rsPeer === peer && rb.rsOpen) { return }
        guard session === s, rb.reconnecting, rb.rsPeer === peer else { peer.close(); return }
        rb.rsOpen = true
        rb.rsTimer?.cancel()
        s.peer = peer
        s.rtcConnected = true
        peer.onState = { [weak self, weak s, weak peer] st in
            guard let self, let s, let peer, self.session === s, s.peer === peer else { return }
            self.watchDisconnected(peer, st, s)
            if st == "failed" || st == "closed" { self.dropped("connection " + st, "Lost the connection to your friend") }
            else if st == "disconnected" { NSLog("netlink: connection disconnected — waiting") }
        }
        peer.onClosed = { [weak self, weak s, weak peer] in
            guard let self, let s, let peer, self.session === s, s.peer === peer, s.started else { return }
            self.dropped("channel closed", "Your friend disconnected")
        }
        rb.rsTimer = schedule(Self.resumeAnswerDeadline) { [weak self, weak s, weak rb, weak peer] in
            guard let self, let s, let rb, let peer, s.peer === peer, rb.reconnecting else { return }
            self.rsAgain(rb, s, "no RESUME from the friend")
        }
        let gs = GameSession.shared
        let away: UInt8 = UIApplication.shared.applicationState == .background ? 1 : 0
        let flags: UInt8 = away | (gs.paused ? 2 : 0) | (gs.speed == .double ? 4 : 0)
        rb.rsFlags = flags  // the friend decides from these, and so must we
        send([Self.resumeKind] + Self.be32(rb.resumeSid) + Self.be32(UInt32(bitPattern: rb.lastRx)) + [flags], s)
        NSLog("netlink: redial: channel open, last input from the friend %d", rb.lastRx)
        let early = rb.rsEarly
        rb.rsEarly = []
        for d in early { rbMessage(d, s) }
    }

    /// The friend's RESUME: resend what it missed (from the log, in order),
    /// take its state, play on. Pause and 2x messages from during the drop
    /// were lost or held; both sides decide from the same two RESUMEs
    /// (`resumeState`), so they agree without another message (answering
    /// with each one's own state would cross and swap them).
    private func resumeIn(_ data: Data, _ rb: RB, _ s: Session) {
        guard rb.reconnecting, rb.rsOpen, data.count >= 10 else { return }
        guard Self.read32(data, 1) == rb.resumeSid else {
            peerGone("Couldn't resume the link")
            return
        }
        let theirs = Int32(bitPattern: Self.read32(data, 5))
        let flags = data[data.startIndex + 9]
        var gap: [Int] = []
        for n in max(0, rb.sentCount - Self.sentLogMax) ..< rb.sentCount {
            let i = n % Self.sentLogMax
            if rb.sentFrames[i] > theirs { gap.append(i) }
        }
        if let first = gap.first, rb.sentFrames[first] > theirs + 1 {
            NSLog("netlink: the friend's gap is older than the input log")
            peerGone("Couldn't resume the link")
            return
        }
        let since = reconnectingSince ?? Date()
        rsStop(rb)
        Self.markLive(rb)
        for i in gap { sendInputWire(frame: rb.sentFrames[i], bits: rb.sentBits[i], s) }
        NSLog("netlink: resumed after %@ (resent %d inputs from frame %d)",
              Self.fmtAway(Date().timeIntervalSince(since)), gap.count, theirs + 1)
        AppModel.shared.toast("Reconnected — link resumed")
        if flags & 1 != 0 { peerAway(true) } else { clearPeerAway() }  // back too: one toast
        let gs = GameSession.shared
        let want = Self.resumeState(rb.rsFlags, flags)
        // Presses count again from this decision, which both sides hold as
        // the host's press 0: nothing from before it can arrive on this
        // channel, and a press after it (1 on) beats it on both sides.
        rb.pauseReg = Press(on: want.paused)
        rb.speedReg = Press(on: want.double)
        if gs.paused != (rb.rsFlags & 2 != 0) {
            // Paused or unpaused (by a press, or the background) after our
            // RESUME went out: newer than that decision; it holds, and goes
            // to the friend like any other.
            if gs.paused != want.paused { sendPause(gs.paused) }
        } else if gs.paused != want.paused {
            gs.remotePause(want.paused)
        }
        if (gs.speed == .double) != want.double { gs.remoteSpeed(want.double) }
    }

    /// The pause and 2x both sides take after a resume, from the two
    /// RESUMEs' flags (1 away, 2 paused, 4 2x): running wins, except that a
    /// side paused and away (in the background, a hidden tab) keeps both
    /// paused; slow wins. Symmetric, so both get the same answer (web
    /// rbResumeState; tools/formal/WebState/LinkResume.lean finalPause).
    static func resumeState(_ mine: UInt8, _ theirs: UInt8) -> (paused: Bool, double: Bool) {
        let pausedAway = { (f: UInt8) in f & 3 == 3 }
        return (mine & theirs & 2 != 0 || pausedAway(mine) || pausedAway(theirs), mine & theirs & 4 != 0)
    }

    /// The app is quitting: a deliberate end, so the friend mustn't redial.
    /// The goodbye note too, waited on briefly: nothing runs after this.
    private func terminating() {
        guard let s = session, s.started, let rb = s.rb, !rb.byeIn else { return }
        send([Self.bye, 0], s)
        let done = DispatchSemaphore(value: 0)
        if leaveNote(rb, "left", done: done) { _ = done.wait(timeout: .now() + 1.5) }
        Self.clearLive()
    }

    /// The session is ending here and the friend may be redialing (or about
    /// to find the link down and redial): leave a goodbye on the retry code.
    /// The server tells a friend waiting on it at once and turns its next
    /// rendezvous away with it for 10 minutes, so it ends with "Your
    /// friend disconnected" ("Couldn't reconnect" for "gave-up") instead of
    /// "Reconnecting…" until its own give-up (web rbLeaveNote; server.js
    /// leaveNote; tools/formal/WebState/LinkRedial.lean). false: nothing posted.
    @discardableResult
    private func leaveNote(_ rb: RB, _ why: String, done: DispatchSemaphore? = nil) -> Bool {
        guard !rb.resumeCode.isEmpty, !rb.byeIn, !rb.noteLeft else { return false }
        NSLog("netlink: goodbye note on the retry code (%@)", why)
        guard Self.postBye(code: rb.resumeCode, id: Self.pageID, why: why, done: done) else { return false }
        rb.noteLeft = true
        return true
    }

    @discardableResult
    private static func postBye(code: String, id: String, why: String, done: DispatchSemaphore? = nil) -> Bool {
        guard var c = URLComponents(url: LinkSignaling.url, resolvingAgainstBaseURL: false) else { return false }
        c.scheme = c.scheme == "wss" ? "https" : "http"
        c.path = "/bye"
        c.query = nil
        guard let url = c.url, let body = try? JSONSerialization.data(withJSONObject:
            ["code": code, "id": id, "why": why]) else { return false }
        var req = URLRequest(url: url, timeoutInterval: 10)
        req.httpMethod = "POST"
        req.setValue("text/plain;charset=UTF-8", forHTTPHeaderField: "Content-Type")
        req.httpBody = body
        // Disconnect may be followed at once by the app going to the background.
        var bg = UIBackgroundTaskIdentifier.invalid
        let end = { if bg != .invalid { UIApplication.shared.endBackgroundTask(bg); bg = .invalid } }
        bg = UIApplication.shared.beginBackgroundTask(withName: "link goodbye") { end() }
        URLSession.shared.dataTask(with: req) { _, _, _ in
            done?.signal()
            DispatchQueue.main.async { end() }
        }.resume()
        return true
    }

    // A killed app (swiped away while suspended, or reclaimed by iOS) runs
    // nothing, so its friend redials for the full 3 minutes. While a session
    // that can resume is up, the app keeps its retry code and id in
    // UserDefaults, freshened on going to the background and around a
    // redial, and clears it when the session ends here. A launch that finds
    // one under 10 minutes old (the server keeps a goodbye that long) leaves
    // the goodbye the killed app couldn't (web rbByeOnRelaunch;
    // tools/formal/WebState/LinkResume.lean Event.relaunch,
    // regress_kill_heard_on_relaunch).
    private static let liveKey = "linkLiveSession"
    private static let liveMaxAge: TimeInterval = 600

    private static func markLive(_ rb: RB) {
        guard !rb.resumeCode.isEmpty else { return }
        UserDefaults.standard.set(["code": rb.resumeCode, "id": pageID,
                                   "at": Date().timeIntervalSince1970], forKey: liveKey)
    }

    private static func clearLive() {
        UserDefaults.standard.removeObject(forKey: liveKey)
    }

    /// At launch: the last run's session never ended here.
    static func byeOnRelaunch() {
        guard let live = UserDefaults.standard.dictionary(forKey: liveKey) else { return }
        clearLive()
        guard let code = live["code"] as? String, let id = live["id"] as? String,
              let at = live["at"] as? Double,
              Date().timeIntervalSince1970 - at < liveMaxAge else { return }
        NSLog("netlink: the last session never ended: goodbye note on its retry code")
        postBye(code: code, id: id, why: "left")
    }

    // MARK: endings

    /// Setup failed: say why on the sheet, which stays up for a retry.
    private func fail(_ msg: String) {
        if session?.started == true {
            peerGone(msg)
            return
        }
        NSLog("netlink: %@", msg)
        shutdown(keepSheet: true)
        setStatus(msg, error: true)
        if manualView && sheetUp { prepareManual(keepFriendBox: false) }
    }

    /// The friend is gone: this game keeps running with the cable pulled.
    private func peerGone(_ msg: String) {
        guard let s = session else { return }
        let started = s.started
        NSLog("netlink: %@", msg)
        shutdown(why: "gave-up")
        if started {
            AppModel.shared.toast(msg + " — your game keeps running")
            Haptic.warning()
            // Toasts last seconds; a player in the background gets it on return.
            if UIApplication.shared.applicationState == .background {
                goneWhileAway = msg + " while you were away — your game keeps running"
            }
        } else {
            setStatus(msg, error: true)
        }
    }

    /// The player's Disconnect.
    func disconnect() {
        NSLog("netlink: disconnected by you")
        shutdown()
        AppModel.shared.toast("Disconnected")
    }

    /// End everything. A session that built its cores hands this player's
    /// core back as the solo game, in whatever pause state it is in. `why`
    /// is the goodbye note's reason: "left" unless the session failed
    /// ("gave-up", from peerGone).
    func shutdown(keepSheet: Bool = false, why: String = "left") {
        guard let s = session else {
            connecting = false
            return
        }
        if let rb = s.rb {
            rsStop(rb)
            // The two hours run from the session's end, not its start.
            if let id = rb.held { DispatchQueue.global(qos: .utility).async { LinkHeldRoms.touch(id) } }
            // A deliberate end: the friend mustn't redial. It says why, so
            // a give-up reads as one on the friend's side too.
            if s.started && !rb.byeIn { send([Self.bye, why == "gave-up" ? 1 : 0], s) }
            // And in case the BYE can't get there, on the retry code too.
            if s.started { leaveNote(rb, why) }
            // Ended here: nothing for a relaunch to say.
            Self.clearLive()
        }
        session = nil
        askingMismatch = false
        clearPeerAway()
        s.timer?.cancel()
        s.ping?.cancel()
        if s.rb?.inited == true {
            if dingbat_rollback_exit_to_single() != 1 { dingbat_rollback_exit() }
            GameSession.shared.leaveLinked()
        }
        s.peer?.close()
        s.peer = nil
        s.ws?.close()
        s.ws = nil
        linked = false
        connecting = false
        if !keepSheet, case .link = AppModel.shared.sheet { AppModel.shared.sheet = nil }
    }
}
