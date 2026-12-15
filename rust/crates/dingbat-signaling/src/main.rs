//! Signaling server for online link play; protocol twin of server.js (keep
//! the two in sync). Port of web/signaling/server.nim: the WebSocket
//! handshake and RFC 6455 framing are inline on tokio sockets.
//!
//!   dingbat-signaling [port]        # default 8790 (or $PORT)
//!
//! The wire protocol, the goodbye notes, the limits and the Google Drive
//! token broker are server.nim's; its header comment documents them.
//!
//! PORT: asyncdispatch -> a tokio current-thread runtime and a `LocalSet`
//! (one thread, tasks interleaved at awaits): `asyncCheck` -> `spawn_local`,
//! `sleepAsync` -> `tokio::time::sleep`, the module tables -> one
//! `thread_local!` `State`. A `Conn` is an `Rc` whose fields are cells (no
//! borrow is held across an await). Its socket is read by its own task and
//! written by any, through `readable`/`try_read` and `writable`/`try_write`
//! on a shared `TcpStream`; `closeSock` shuts it down (both ways, which
//! ends the reader's wait) and the descriptor closes when the last `Rc`
//! goes. Bytes stay bytes (`Vec<u8>`) wherever the Nim string can hold any.
//! JSON is serde_json: stricter than std/json (no comments, trailing commas,
//! raw control characters or invalid UTF-8 in strings: "not JSON", as
//! server.js's JSON.parse says for most); objects the server writes are
//! built as text in the Nim's key order.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, dead_code)]

use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::net::{SocketAddr, ToSocketAddrs};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::net::{TcpListener, TcpStream};

const WsGuid: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const RoomTtl: f64 = 600.0; // seconds an unclaimed waiting room is held (10 min)
const HandshakeTimeout: f64 = 30.0; // a socket that never sends `rendezvous` is dropped
const PingInterval: f64 = 30.0; // ping quiet-but-live sockets this often
const IdleTimeout: f64 = 90.0; // no inbound frame (incl. pong) for this long -> dead
const MaxMsgBytes: usize = 64 * 1024; // SDP + ICE are a few KB; anything bigger is abuse
const MaxConns: usize = 2000; // total live sockets; reject the upgrade past this
const MaxRooms: usize = 1000; // total live rooms; reject new-room rendezvous past this
const AcceptRetryMs: u64 = 100; // pause after a failed accept
const MinCodeLen: usize = 3; // short enough to say aloud, long enough to not collide
// Per-IP quotas: codes are short and user-chosen (pairing is first-come), so
// one address must not be able to sweep the code space or eat the global caps.
const MaxConnsPerIp: isize = 8; // concurrent live sockets per client IP
const MaxWaitingPerIp: isize = 4; // unclaimed waiting rooms held per client IP
const RzWindowSec: f64 = 60.0; // rendezvous rate-limit window (fixed window)
const MaxRzPerWindow: isize = 10; // rendezvous attempts per IP per window
// Post-pair relay: envelope allowlist plus a lifetime per-room byte budget
// (both directions). A real handshake is well under 32 KB; 256 KB leaves
// headroom yet makes tunneling data through allowlisted envelopes useless.
const RelayTypes: [&str; 2] = ["sdp", "ice"];
const MaxRelayBytesPerRoom: isize = 256 * 1024;
// Token broker: a device refreshes about once an hour, so 30 a minute per
// IP only ever stops abuse. Bodies are a code or a token, well under 16 KB.
const OAuthWindowSec: f64 = 60.0;
const MaxOAuthPerWindow: isize = 30;
const MaxHttpBody: i64 = 16 * 1024;
const CurlTimeoutSec: i64 = 10;
// Goodbye notes: a friend redials for at most 180 s, starting at most 180 s
// after the last thing it heard, so 10 minutes covers every redial.
const MinNoteCodeLen: usize = 16; // retry codes only
const MaxNotes: usize = 2000;
const MaxNotesPerWindow: isize = 10; // POST /bye per IP per RzWindowSec

struct Conn {
    uid: usize, // PORT: identity for the live set (Nim hashes the ref)
    sock: TcpStream,
    buf: RefCell<Vec<u8>>,           // bytes read from the socket but not yet consumed
    frag: RefCell<Vec<u8>>,          // payload of an in-progress fragmented message
    code: RefCell<String>,           // room this socket belongs to ("" = none yet)
    id: RefCell<String>,             // the page's id from its rendezvous ("" = none)
    peer: RefCell<Option<Rc<Conn>>>, // set once paired; None while unpaired
    closed: Cell<bool>,
    createdAt: Cell<f64>,
    lastRecv: Cell<f64>,        // epochTime of the last inbound frame (liveness proof)
    directIp: RefCell<Vec<u8>>, // the TCP peer address, captured at accept
    hsXff: RefCell<Vec<u8>>,    // X-Forwarded-For header seen during the handshake
    ip: RefCell<Vec<u8>>,       // effective client IP (directIp, or trusted XFF)
    ipCounted: Cell<bool>,      // true once this conn is counted in ipConns
    // Last frame decoded by readFrame.
    frFin: Cell<bool>,
    frOp: Cell<u8>,
    frPayload: RefCell<Vec<u8>>,
    // One sender at a time (FIFO): relayed frames, pongs, pings and goodbyes
    // to a socket the client drains slowly must not interleave their bytes.
    wlock: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
struct Room {
    host: Rc<Conn>,
    guest: Option<Rc<Conn>>,
    expireAt: f64,  // Inf once paired; a TTL deadline while waiting
    relayed: isize, // lifetime bytes relayed post-pair, both directions
}

#[derive(Clone, Copy)]
struct RzWin {
    start: f64,
    count: isize,
} // per-IP rendezvous rate window

#[derive(Clone)]
struct Note {
    id: String,
    why: String,
    until: f64,
} // a goodbye on a retry code

#[derive(Default)]
struct State {
    rooms: HashMap<String, Room>,
    conns: HashMap<usize, Rc<Conn>>,
    ipConns: HashMap<Vec<u8>, isize>,      // ip -> live post-handshake sockets
    ipWaiting: HashMap<Vec<u8>, isize>,    // ip -> unclaimed waiting rooms hosted
    rzWindows: HashMap<Vec<u8>, RzWin>,    // ip -> rendezvous attempts this window
    oauthWindows: HashMap<Vec<u8>, RzWin>, // ip -> token-broker calls this window
    noteWindows: HashMap<Vec<u8>, RzWin>,  // ip -> POST /bye this window
    notes: HashMap<String, Note>,          // retry code -> the goodbye left on it
    next_uid: usize,
}

thread_local! {
    static ST: RefCell<State> = RefCell::new(State::default());
}

fn st<R>(f: impl FnOnce(&mut State) -> R) -> R {
    ST.with(|s| f(&mut s.borrow_mut()))
}

struct Cfg {
    statsEnabled: bool,
    // The oldest client protocol level served (rendezvous `v`); 0 serves every build.
    minClient: i64,
    noteTtl: f64, // seconds; SIGNAL_NOTE_TTL_MS for tests
    allowedOrigins: HashSet<Vec<u8>>,
    oauthClientId: String,
    oauthSecret: String,
    oauthTokenUrl: String,
    oauthEnabled: bool,
}

const UpdateMsg: &str = "This version of dingbat can't link online any more. Update dingbat, then try again.";

static CFG: OnceLock<Cfg> = OnceLock::new();

/// asyncnet's `listen(backlog = SOMAXCONN)`.
#[cfg(unix)]
const SOMAXCONN: i32 = libc::SOMAXCONN;
#[cfg(windows)]
const SOMAXCONN: i32 = 0x7fffffff;

fn cfg() -> &'static Cfg {
    CFG.get().unwrap()
}

fn get_env(key: &str, default: &str) -> String {
    match std::env::var_os(key) {
        Some(v) => v.to_string_lossy().into_owned(),
        None => default.to_string(),
    }
}

fn load_cfg() -> Cfg {
    let statsEnabled = get_env("SIGNAL_STATS", "") == "1";
    let minClient = nim_parse_int(&get_env("SIGNAL_MIN_CLIENT", "0")).unwrap_or(0);
    let noteTtl = match nim_parse_int(&get_env("SIGNAL_NOTE_TTL_MS", "600000")) {
        Some(v) => v as f64 / 1000.0,
        None => 600.0,
    };
    let mut allowedOrigins = HashSet::new();
    for part in get_env("SIGNAL_ALLOWED_ORIGINS", "").as_bytes().split(|&b| b == b',') {
        let p = lower(strip(part));
        if p.len() > 0 {
            allowedOrigins.insert(p);
        }
    }
    let oauthClientId = get_env("GOOGLE_OAUTH_CLIENT_ID", "");
    let oauthSecret = {
        let mut v = get_env("GOOGLE_OAUTH_CLIENT_SECRET", "");
        let f = get_env("GOOGLE_OAUTH_CLIENT_SECRET_FILE", "");
        if v.len() == 0 && f.len() > 0 {
            if let Ok(s) = std::fs::read(&f) {
                v = String::from_utf8_lossy(strip(&s)).into_owned();
            }
        }
        v
    };
    let oauthTokenUrl = get_env("GOOGLE_OAUTH_TOKEN_URL", "https://oauth2.googleapis.com/token");
    let oauthEnabled = oauthClientId.len() > 0 && oauthSecret.len() > 0;
    Cfg { statsEnabled, minClient, noteTtl, allowedOrigins, oauthClientId, oauthSecret, oauthTokenUrl, oauthEnabled }
}

// ---- std helpers (Nim's strutils/json/uri on bytes) ----

fn epochTime() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// strutils.parseInt: optional sign, digits ('_' allowed after one), all of
/// the string; None for ValueError.
fn nim_parse_int(s: &str) -> Option<i64> {
    let s = s.as_bytes();
    let mut sign: i64 = -1;
    let mut i = 0;
    if i < s.len() {
        if s[i] == b'+' {
            i += 1;
        } else if s[i] == b'-' {
            i += 1;
            sign = 1;
        }
    }
    if !(i < s.len() && s[i].is_ascii_digit()) {
        return None;
    }
    let mut b: i64 = 0;
    while i < s.len() && s[i].is_ascii_digit() {
        let c = (s[i] - b'0') as i64;
        if b >= (i64::MIN + c) / 10 {
            b = b * 10 - c;
        } else {
            return None;
        }
        i += 1;
        while i < s.len() && s[i] == b'_' {
            i += 1;
        }
    }
    if sign == -1 && b == i64::MIN {
        return None;
    }
    if i != s.len() {
        return None;
    }
    Some(b * sign)
}

fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | 0x0b | b'\r' | b'\n' | 0x0c)
}

/// strutils.strip (Whitespace).
fn strip(s: &[u8]) -> &[u8] {
    let mut a = 0;
    let mut b = s.len();
    while a < b && is_ws(s[a]) {
        a += 1;
    }
    while b > a && is_ws(s[b - 1]) {
        b -= 1;
    }
    &s[a..b]
}

fn lower(s: &[u8]) -> Vec<u8> {
    s.to_ascii_lowercase()
}

fn find_sub(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| &hay[i..i + needle.len()] == needle)
}

/// strutils.splitLines (CR, LF, CR-LF).
fn split_lines(s: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut first = 0;
    let mut i = 0;
    loop {
        while i < s.len() && s[i] != b'\r' && s[i] != b'\n' {
            i += 1;
        }
        out.push(&s[first..i]);
        if i >= s.len() {
            break;
        }
        if s[i] == b'\r' && i + 1 < s.len() && s[i + 1] == b'\n' {
            i += 2;
        } else {
            i += 1;
        }
        first = i;
    }
    out
}

/// strutils.splitWhitespace.
fn split_whitespace(s: &[u8]) -> Vec<&[u8]> {
    s.split(|&c| is_ws(c)).filter(|t| t.len() > 0).collect()
}

/// std/json escapeJson (quoted).
fn escape_json(s: &str) -> String {
    let mut result = String::from("\"");
    for c in s.chars() {
        match c {
            '\n' => result.push_str("\\n"),
            '\u{8}' => result.push_str("\\b"),
            '\u{c}' => result.push_str("\\f"),
            '\t' => result.push_str("\\t"),
            '\u{b}' => result.push_str("\\u000b"),
            '\r' => result.push_str("\\r"),
            '"' => result.push_str("\\\""),
            '\0'..='\u{7}' => result.push_str(&format!("\\u000{}", c as u32)),
            '\u{e}'..='\u{1f}' => result.push_str(&format!("\\u00{:02X}", c as u32)),
            '\\' => result.push_str("\\\\"),
            _ => result.push(c),
        }
    }
    result.push('"');
    result
}

/// parseJson; None where it raises.
fn parse_json(s: &[u8]) -> Option<Value> {
    serde_json::from_slice::<Value>(s).ok()
}

/// `j{key}.getStr(default)`.
fn get_str(j: &Value, key: &str, default: &str) -> String {
    match j.get(key) {
        Some(Value::String(s)) => s.clone(),
        _ => default.to_string(),
    }
}

/// `j{key}.getInt(default)`. std/json keeps an integer past BiggestInt as a
/// raw number, not a JInt, so it reads as the default too.
fn get_int(j: &Value, key: &str, default: i64) -> i64 {
    match j.get(key) {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(default),
        _ => default,
    }
}

/// uri.encodeUrl(s, usePlus = false).
fn encode_url(s: &str) -> String {
    let mut result = String::new();
    for &c in s.as_bytes() {
        match c {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => result.push(c as char),
            b' ' => result.push_str("%20"),
            _ => result.push_str(&format!("%{:02X}", c)),
        }
    }
    result
}

/// std/base64 encode.
fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for ch in data.chunks(3) {
        let b = [ch[0], *ch.get(1).unwrap_or(&0), *ch.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if ch.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if ch.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

// ---- the server ----

fn bumpIp(t: &mut HashMap<Vec<u8>, isize>, ip: &[u8]) {
    *t.entry(ip.to_vec()).or_insert(0) += 1;
}

fn dropIp(t: &mut HashMap<Vec<u8>, isize>, ip: &[u8]) {
    let n = t.get(ip).copied().unwrap_or(0) - 1;
    if n <= 0 {
        t.remove(ip);
    } else {
        t.insert(ip.to_vec(), n);
    }
}

fn isLocalPeer(ip: &[u8]) -> bool {
    ip == b"127.0.0.1" || ip == b"::1" || ip == b"::ffff:127.0.0.1"
}

// Behind the reverse proxy every direct peer is localhost; honor
// X-Forwarded-For only then, and only its last entry (the proxy's; earlier
// entries are client-supplied).
fn effectiveIp(c: &Conn) -> Vec<u8> {
    let direct = c.directIp.borrow();
    if direct.len() == 0 {
        return b"?".to_vec();
    }
    let xff = c.hsXff.borrow();
    if isLocalPeer(&direct) && xff.len() > 0 {
        let last = strip(xff.split(|&b| b == b',').last().unwrap());
        if last.len() > 0 {
            return last.to_vec();
        }
    }
    direct.clone()
}

fn normalizeCode(raw: &str) -> String {
    let mut result = String::new();
    for &ch in raw.as_bytes() {
        if ch.is_ascii_uppercase() || ch.is_ascii_digit() {
            result.push(ch as char);
        } else if ch.is_ascii_lowercase() {
            result.push((ch - 32) as char);
        }
    }
    result
}

// A page id is opaque and never relayed; anything else is no id.
fn normalizeId(raw: &str) -> String {
    if raw.len() < 8 || raw.len() > 64 {
        return String::new();
    }
    for &ch in raw.as_bytes() {
        if !(ch.is_ascii_alphanumeric() || ch == b'_' || ch == b'-') {
            return String::new();
        }
    }
    raw.to_string()
}

// RFC 6455 accept key.
fn wsAccept(key: &[u8]) -> String {
    let mut h = sha1_smol::Sha1::new();
    h.update(key);
    h.update(WsGuid.as_bytes());
    base64_encode(&h.digest().bytes())
}

fn is_would_block(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::WouldBlock
}

/// asyncnet `send`: the whole buffer, or an error.
async fn sock_send(c: &Conn, data: &[u8]) -> io::Result<()> {
    let _turn = c.wlock.lock().await;
    let mut pos = 0;
    while pos < data.len() {
        c.sock.writable().await?;
        match c.sock.try_write(&data[pos..]) {
            Ok(n) => pos += n,
            Err(e) if is_would_block(&e) => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// asyncnet `recv(size)`: up to `size` bytes; empty at EOF.
async fn sock_recv(c: &Conn, size: usize) -> io::Result<Vec<u8>> {
    let mut buf = vec![0u8; size];
    loop {
        c.sock.readable().await?;
        match c.sock.try_read(&mut buf) {
            Ok(n) => {
                buf.truncate(n);
                return Ok(buf);
            }
            Err(e) if is_would_block(&e) => continue,
            Err(e) => return Err(e),
        }
    }
}

/// PORT: the closed check and the framing run when the future is made, as
/// the Nim proc's body runs up to its first await when called.
fn sendFrame(c: &Rc<Conn>, opcode: u8, payload: &[u8]) -> impl std::future::Future<Output = ()> + use<> {
    let was_closed = c.closed.get();
    let mut frame = Vec::with_capacity(payload.len() + 10);
    if !was_closed {
        frame.push(0x80 | opcode); // FIN + opcode
        let n = payload.len();
        if n < 126 {
            frame.push(n as u8); // server frames are never masked
        } else if n < 65536 {
            frame.push(126);
            frame.push(((n >> 8) & 0xff) as u8);
            frame.push((n & 0xff) as u8);
        } else {
            frame.push(127);
            for i in (0..=7).rev() {
                frame.push(((n as u64 >> (i * 8)) & 0xff) as u8);
            }
        }
        frame.extend_from_slice(payload);
    }
    let c = c.clone();
    async move {
        if was_closed {
            return;
        }
        if sock_send(&c, &frame).await.is_err() {
            // A dead socket leaves through the one funnel, or it keeps its
            // per-IP slot, its place in the live set and its descriptor.
            teardown(&c);
        }
    }
}

fn sendText(c: &Rc<Conn>, s: &[u8]) -> impl std::future::Future<Output = ()> + use<> {
    sendFrame(c, 0x1, s)
}

async fn need(c: &Conn, n: usize) -> io::Result<bool> {
    while c.buf.borrow().len() < n {
        let chunk = sock_recv(c, 4096).await?;
        if chunk.len() == 0 {
            return Ok(false); // peer closed
        }
        c.buf.borrow_mut().extend_from_slice(&chunk);
        c.lastRecv.set(epochTime());
    }
    Ok(true)
}

// Decodes one frame into c.frFin/c.frOp/c.frPayload; false at EOF or on a
// protocol violation.
async fn readFrame(c: &Conn) -> io::Result<bool> {
    if !need(c, 2).await? {
        return Ok(false);
    }
    let b0 = c.buf.borrow()[0];
    let b1 = c.buf.borrow()[1];
    c.frFin.set((b0 & 0x80) != 0);
    c.frOp.set(b0 & 0x0f);
    let masked = (b1 & 0x80) != 0;
    let mut length = (b1 & 0x7f) as usize;
    let mut off = 2;
    if length == 126 {
        if !need(c, 4).await? {
            return Ok(false);
        }
        let b = c.buf.borrow();
        length = ((b[2] as usize) << 8) | b[3] as usize;
        off = 4;
    } else if length == 127 {
        if !need(c, 10).await? {
            return Ok(false);
        }
        let mut big = 0u64;
        for i in 2..=9 {
            big = (big << 8) | c.buf.borrow()[i] as u64;
        }
        if big > MaxMsgBytes as u64 {
            return Ok(false); // abuse -> disconnect
        }
        length = big as usize;
        off = 10;
    }
    if length > MaxMsgBytes {
        return Ok(false);
    }
    let mut mask = [0u8; 4];
    if masked {
        if !need(c, off + 4).await? {
            return Ok(false);
        }
        for i in 0..=3 {
            mask[i] = c.buf.borrow()[off + i];
        }
        off += 4;
    }
    if !need(c, off + length).await? {
        return Ok(false);
    }
    let mut payload = vec![0u8; length];
    {
        let b = c.buf.borrow();
        for i in 0..length {
            let mut v = b[off + i];
            if masked {
                v ^= mask[i & 3];
            }
            payload[i] = v;
        }
    }
    c.buf.borrow_mut().drain(..off + length); // consume the frame
    *c.frPayload.borrow_mut() = payload;
    Ok(true)
}

fn closeSock(c: &Rc<Conn>) {
    if c.closed.get() {
        return;
    }
    c.closed.set(true);
    st(|s| {
        s.conns.remove(&c.uid);
        // Every disconnect path funnels through here once: the single place the
        // per-IP socket count is released.
        if c.ipCounted.get() {
            c.ipCounted.set(false);
            dropIp(&mut s.ipConns, &c.ip.borrow());
        }
    });
    // A pair points at each other: each side lets go of the other as it
    // closes, or both Conns (and their SDP) stay for good.
    *c.peer.borrow_mut() = None;
    let _ = socket2::SockRef::from(&c.sock).shutdown(std::net::Shutdown::Both);
}

fn notifyClosed(o: &Rc<Conn>) -> impl std::future::Future<Output = ()> + use<> {
    let f = sendText(o, br#"{"t":"peer-closed"}"#);
    let o = o.clone();
    async move {
        f.await;
        closeSock(&o);
    }
}

fn teardown(c: &Rc<Conn>) {
    let code = c.code.borrow().clone();
    if code.len() > 0 {
        let room = st(|s| s.rooms.get(&code).cloned());
        if let Some(room) = room {
            if Rc::ptr_eq(&room.host, c) || room.guest.as_ref().map_or(false, |g| Rc::ptr_eq(g, c)) {
                st(|s| {
                    s.rooms.remove(&code);
                    // A room deleted while still guestless was counted in ipWaiting.
                    if room.guest.is_none() {
                        dropIp(&mut s.ipWaiting, &room.host.ip.borrow());
                    }
                });
                let other = if Rc::ptr_eq(&room.host, c) { room.guest.clone() } else { Some(room.host.clone()) };
                if let Some(other) = other {
                    if !other.closed.get() {
                        tokio::task::spawn_local(notifyClosed(&other));
                    }
                }
            }
        }
    }
    closeSock(c);
}

async fn fail(c: Rc<Conn>, msg: String) {
    let mut s = br#"{"t":"error","msg":""#.to_vec();
    s.extend_from_slice(msg.as_bytes());
    s.extend_from_slice(b"\"}");
    sendText(&c, &s).await;
    teardown(&c);
}

fn byeJson(why: &str) -> String {
    format!("{{\"t\":\"bye\",\"why\":{}}}", escape_json(why))
}

fn sayBye(o: &Rc<Conn>, why: &str) -> impl std::future::Future<Output = ()> + use<> {
    let f = sendText(o, byeJson(why).as_bytes());
    let o = o.clone();
    async move {
        f.await;
        closeSock(&o);
    }
}

// The why of the goodbye on `code` that turns away page `id`, or "": none,
// expired, or the leaver's own.
fn noteFor(code: &str, id: &str) -> String {
    st(|s| {
        let n = match s.notes.get(code) {
            Some(n) => n.clone(),
            None => return String::new(),
        };
        if n.until <= epochTime() {
            s.notes.remove(code);
            return String::new();
        }
        if n.id.len() > 0 && n.id == id {
            return String::new();
        }
        n.why
    })
}

// POST /bye: keep the note, and end the code's room: the leaver's own seats
// (sockets its page has given up on) go without a word, anyone else is told.
// false when the note can't be kept.
fn leaveNote(codeRaw: &str, idRaw: &str, whyRaw: &str) -> bool {
    let code = normalizeCode(codeRaw);
    if code.len() < MinNoteCodeLen {
        return false;
    }
    let id = normalizeId(idRaw);
    let why = if whyRaw == "gave-up" { "gave-up" } else { "left" };
    let full = st(|s| !s.notes.contains_key(&code) && s.notes.len() >= MaxNotes);
    if full {
        return false;
    }
    let until = epochTime() + cfg().noteTtl;
    let room = st(|s| {
        s.notes.insert(code.clone(), Note { id: id.clone(), why: why.to_string(), until });
        s.rooms.remove(&code)
    });
    if let Some(room) = room {
        if room.guest.is_none() {
            st(|s| dropIp(&mut s.ipWaiting, &room.host.ip.borrow()));
        }
        for seat in [Some(room.host.clone()), room.guest.clone()] {
            let seat = match seat {
                Some(s) if !s.closed.get() => s,
                _ => continue,
            };
            *seat.code.borrow_mut() = String::new();
            *seat.peer.borrow_mut() = None;
            if id.len() > 0 && *seat.id.borrow() == id {
                closeSock(&seat);
            } else {
                tokio::task::spawn_local(sayBye(&seat, why));
            }
        }
    }
    true
}

async fn onText(c: &Rc<Conn>, text: Vec<u8>) {
    let peer = c.peer.borrow().clone();
    if let Some(peer) = peer {
        let code = c.code.borrow().clone();
        let over = st(|s| match s.rooms.get_mut(&code) {
            None => None, // room already torn down; drop
            Some(r) => {
                r.relayed += text.len() as isize;
                Some(r.relayed > MaxRelayBytesPerRoom)
            }
        });
        match over {
            None => return,
            Some(true) => {
                fail(c.clone(), "signaling byte budget exceeded".to_string()).await;
                return;
            }
            Some(false) => {}
        }
        let relayT = match parse_json(&text) {
            Some(j) => get_str(&j, "t", ""),
            None => {
                fail(c.clone(), "not JSON".to_string()).await;
                return;
            }
        };
        if !RelayTypes.contains(&relayT.as_str()) {
            fail(c.clone(), "only sdp/ice signaling is relayed".to_string()).await;
            return;
        }
        sendText(&peer, &text).await;
        return;
    }
    let (t, codeRaw, idRaw, level) = match parse_json(&text) {
        Some(j) => (get_str(&j, "t", ""), get_str(&j, "code", ""), get_str(&j, "id", ""), get_int(&j, "v", 0)),
        None => {
            fail(c.clone(), "not JSON".to_string()).await;
            return;
        }
    };
    if t != "rendezvous" {
        fail(c.clone(), "expected rendezvous".to_string()).await;
        return;
    }
    // Per-IP rendezvous rate limit, counted before any validation.
    let rzNow = epochTime();
    let ip = c.ip.borrow().clone();
    let w = st(|s| {
        let mut w = s.rzWindows.get(&ip).copied().unwrap_or(RzWin { start: rzNow, count: 0 });
        if rzNow - w.start >= RzWindowSec {
            w = RzWin { start: rzNow, count: 0 };
        }
        w.count += 1;
        s.rzWindows.insert(ip.clone(), w);
        w
    });
    if w.count > MaxRzPerWindow {
        fail(c.clone(), "too many attempts — wait a minute and try again".to_string()).await;
        return;
    }
    if level < cfg().minClient {
        let msg = format!("{{\"t\":\"error\",\"msg\":{},\"code\":\"update\"}}", escape_json(UpdateMsg));
        sendText(c, msg.as_bytes()).await;
        teardown(c);
        return;
    }
    if c.code.borrow().len() > 0 {
        fail(c.clone(), "already in a room".to_string()).await;
        return;
    }
    let code = normalizeCode(&codeRaw);
    if code.len() < MinCodeLen {
        fail(c.clone(), "code too short".to_string()).await;
        return;
    }
    *c.id.borrow_mut() = normalizeId(&idRaw);
    // The friend said goodbye on this code: no room, the goodbye instead.
    let noteWhy = noteFor(&code, &c.id.borrow());
    if noteWhy.len() > 0 {
        sendText(c, byeJson(&noteWhy).as_bytes()).await;
        teardown(c);
        return;
    }
    let cid = c.id.borrow().clone();
    if cid.len() > 0 {
        if let Some(held) = st(|s| s.rooms.get(&code).cloned()) {
            let mut stale: Option<Rc<Conn>> = None;
            if *held.host.id.borrow() == cid {
                stale = Some(held.host.clone());
            } else if held.guest.as_ref().map_or(false, |g| *g.id.borrow() == cid) {
                stale = held.guest.clone();
            }
            if let Some(stale) = stale {
                // This page's own seat, on a socket it has given up on: drop it without
                // a word, tell a friend paired with it (who then rendezvouses again), and
                // take the code afresh below.
                let other = if Rc::ptr_eq(&stale, &held.host) { held.guest.clone() } else { Some(held.host.clone()) };
                st(|s| {
                    s.rooms.remove(&code);
                    if held.guest.is_none() {
                        dropIp(&mut s.ipWaiting, &held.host.ip.borrow());
                    }
                });
                *stale.code.borrow_mut() = String::new();
                *stale.peer.borrow_mut() = None;
                closeSock(&stale);
                if let Some(other) = other {
                    if !other.closed.get() {
                        *other.code.borrow_mut() = String::new();
                        *other.peer.borrow_mut() = None;
                        tokio::task::spawn_local(notifyClosed(&other));
                    }
                }
            }
        }
    }
    let room = st(|s| s.rooms.get(&code).cloned());
    match room {
        None => {
            let (busy, waiting) = st(|s| (s.rooms.len() >= MaxRooms, s.ipWaiting.get(&ip).copied().unwrap_or(0)));
            if busy {
                fail(c.clone(), "server busy — try again shortly".to_string()).await;
                return;
            }
            if waiting >= MaxWaitingPerIp {
                fail(c.clone(), "too many open codes from your address — try again shortly".to_string()).await;
                return;
            }
            *c.code.borrow_mut() = code.clone();
            st(|s| {
                s.rooms.insert(
                    code.clone(),
                    Room { host: c.clone(), guest: None, expireAt: epochTime() + RoomTtl, relayed: 0 },
                );
                bumpIp(&mut s.ipWaiting, &ip);
            });
            sendText(c, br#"{"t":"waiting"}"#).await;
        }
        Some(mut room) => {
            if room.guest.is_none() {
                // The host (first arrival) is the WebRTC offerer / SIO multi-mode parent.
                room.guest = Some(c.clone());
                room.expireAt = f64::INFINITY;
                st(|s| {
                    s.rooms.insert(code.clone(), room.clone());
                    dropIp(&mut s.ipWaiting, &room.host.ip.borrow()); // no longer an unclaimed waiting room
                });
                *c.code.borrow_mut() = code.clone();
                *c.peer.borrow_mut() = Some(room.host.clone());
                *room.host.peer.borrow_mut() = Some(c.clone());
                sendText(&room.host, br#"{"t":"paired","role":"host"}"#).await;
                sendText(c, br#"{"t":"paired","role":"guest"}"#).await;
            } else {
                fail(c.clone(), "that code is already in use — pick another".to_string()).await;
            }
        }
    }
}

// --- Drive token broker ----------------------------------------------------

fn originAllowed(origin: &[u8]) -> bool {
    cfg().allowedOrigins.len() == 0 || cfg().allowedOrigins.contains(&lower(origin))
}

/// (Nim default: extra = "".)
async fn httpReply(c: &Rc<Conn>, status: &str, body: &str, origin: &[u8], extra: &str) {
    // Closed while curl ran (the reaper): its descriptor may be another
    // client's by now, and a token reply must not reach it.
    if c.closed.get() {
        return;
    }
    let mut head =
        format!("HTTP/1.1 {}\r\nContent-Type: application/json\r\nCache-Control: no-store\r\n{}", status, extra)
            .into_bytes();
    if origin.len() > 0 && originAllowed(origin) {
        head.extend_from_slice(b"Access-Control-Allow-Origin: ");
        head.extend_from_slice(origin);
        head.extend_from_slice(b"\r\nVary: Origin\r\n");
    }
    head.extend_from_slice(format!("Content-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).as_bytes());
    let _ = sock_send(c, &head).await;
}

// POSTs a form to Google through curl. The secret goes in on stdin, never on
// the command line (argv is world-readable). Returns curl's output with the
// HTTP status on the last line ("000" when Google was never reached).
async fn curlPost(url: &str, form: &str) -> String {
    // poStdErrToStdOut: one pipe for both.
    let (mut reader, writer) = match io::pipe() {
        Ok(p) => p,
        Err(_) => return "\n000".to_string(),
    };
    let spawned = (|| -> io::Result<std::process::Child> {
        let writer2 = writer.try_clone()?;
        Command::new("curl")
            .args([
                "-sS",
                "--max-time",
                &CurlTimeoutSec.to_string(),
                "-H",
                "Content-Type: application/x-www-form-urlencoded",
                "--data-binary",
                "@-",
                "-w",
                "\n%{http_code}",
                url,
            ])
            .stdin(Stdio::piped())
            .stdout(writer)
            .stderr(writer2)
            .spawn()
    })();
    let mut p = match spawned {
        Ok(p) => p,
        Err(_) => return "\n000".to_string(),
    };
    let r: io::Result<String> = async {
        let mut stdin = p.stdin.take().unwrap();
        stdin.write_all(form.as_bytes())?;
        drop(stdin);
        // Polled, not waited on: the event loop keeps serving while curl runs.
        let mut waited = 0;
        while p.try_wait()?.is_none() {
            if waited > (CurlTimeoutSec + 5) * 1000 {
                let _ = p.kill();
                let _ = p.wait();
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            waited += 20;
        }
        let mut out = Vec::new();
        reader.read_to_end(&mut out)?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }
    .await;
    match r {
        Ok(s) => s,
        Err(_) => "\n000".to_string(),
    }
}

fn formEncode(fields: &[(&str, &str)]) -> String {
    let mut result = String::new();
    for (k, v) in fields {
        if result.len() > 0 {
            result.push('&');
        }
        result.push_str(&format!("{}={}", encode_url(k), encode_url(v)));
    }
    result
}

// Google's reply cut down to what the client needs, under the status the
// client acts on: 200, 400 (the grant is dead: drop the refresh token) or 502.
async fn brokerCall(c: &Rc<Conn>, form: String, origin: &[u8], keepRefresh: bool) {
    let raw = curlPost(&cfg().oauthTokenUrl, &form).await;
    let nl = raw.rfind('\n');
    let code = match nl {
        Some(i) => String::from_utf8_lossy(strip(raw[i + 1..].as_bytes())).into_owned(),
        None => "000".to_string(),
    };
    let body = match nl {
        Some(i) => &raw[..i],
        None => "",
    };
    let j = parse_json(body.as_bytes());
    let obj = j.as_ref().filter(|v| v.is_object());
    if code == "200" && obj.is_some() && get_str(obj.unwrap(), "access_token", "").len() > 0 {
        let j = obj.unwrap();
        let mut o = format!(
            "{{\"access_token\":{},\"expires_in\":{}",
            escape_json(&get_str(j, "access_token", "")),
            get_int(j, "expires_in", 3600)
        );
        if keepRefresh && get_str(j, "refresh_token", "").len() > 0 {
            o.push_str(&format!(",\"refresh_token\":{}", escape_json(&get_str(j, "refresh_token", ""))));
        }
        o.push('}');
        httpReply(c, "200 OK", &o, origin, "").await;
    } else if (code == "400" || code == "401") && obj.is_some() {
        let err = get_str(obj.unwrap(), "error", "invalid_grant");
        httpReply(c, "400 Bad Request", &format!("{{\"error\":{}}}", escape_json(&err)), origin, "").await;
    } else {
        httpReply(c, "502 Bad Gateway", r#"{"error":"upstream"}"#, origin, "").await;
    }
}

/// Count one call in `ip`'s window of `which` (oauthWindows / noteWindows).
fn count_window(which: fn(&mut State) -> &mut HashMap<Vec<u8>, RzWin>, ip: &[u8], window: f64) -> isize {
    let now = epochTime();
    st(|s| {
        let t = which(s);
        let mut w = t.get(ip).copied().unwrap_or(RzWin { start: now, count: 0 });
        if now - w.start >= window {
            w = RzWin { start: now, count: 0 };
        }
        w.count += 1;
        t.insert(ip.to_vec(), w);
        w.count
    })
}

/// `while c.buf.len < contentLength: recv`; false when the peer closed first.
async fn read_body(c: &Rc<Conn>, contentLength: i64) -> io::Result<bool> {
    while (c.buf.borrow().len() as i64) < contentLength {
        let chunk = sock_recv(c, 4096).await?;
        if chunk.len() == 0 {
            return Ok(false);
        }
        c.buf.borrow_mut().extend_from_slice(&chunk);
    }
    Ok(true)
}

async fn handleOAuth(c: &Rc<Conn>, meth: &[u8], path: &[u8], origin: &[u8], contentLength: i64) -> io::Result<()> {
    if origin.len() > 0 && !originAllowed(origin) {
        httpReply(c, "403 Forbidden", r#"{"error":"origin"}"#, b"", "").await;
        return Ok(());
    }
    if !cfg().oauthEnabled {
        httpReply(c, "404 Not Found", r#"{"error":"oauth_disabled"}"#, origin, "").await;
        return Ok(());
    }
    if meth == b"OPTIONS" {
        httpReply(c, "204 No Content", "", origin,
                  "Access-Control-Allow-Methods: GET, POST\r\nAccess-Control-Allow-Headers: Content-Type\r\nAccess-Control-Max-Age: 86400\r\n").await;
        return Ok(());
    }
    if meth == b"GET" && path == b"/oauth" {
        httpReply(c, "200 OK", r#"{"oauth":true}"#, origin, "").await;
        return Ok(());
    }
    if meth != b"POST" || !(path == b"/oauth/exchange" || path == b"/oauth/refresh") {
        httpReply(c, "404 Not Found", r#"{"error":"not_found"}"#, origin, "").await;
        return Ok(());
    }
    let ip = effectiveIp(c);
    if count_window(|s| &mut s.oauthWindows, &ip, OAuthWindowSec) > MaxOAuthPerWindow {
        httpReply(c, "429 Too Many Requests", r#"{"error":"rate"}"#, origin, "").await;
        return Ok(());
    }
    if contentLength < 0 || contentLength > MaxHttpBody {
        httpReply(c, "413 Payload Too Large", r#"{"error":"size"}"#, origin, "").await;
        return Ok(());
    }
    if !read_body(c, contentLength).await? {
        return Ok(());
    }
    let j = parse_json(&c.buf.borrow()[..contentLength as usize]).filter(|v| v.is_object());
    let j = match j {
        Some(j) => j,
        None => {
            httpReply(c, "400 Bad Request", r#"{"error":"bad_request"}"#, origin, "").await;
            return Ok(());
        }
    };
    let cf = cfg();
    if path == b"/oauth/refresh" {
        let rt = get_str(&j, "refresh_token", "");
        if rt.len() == 0 {
            httpReply(c, "400 Bad Request", r#"{"error":"bad_request"}"#, origin, "").await;
            return Ok(());
        }
        brokerCall(
            c,
            formEncode(&[
                ("grant_type", "refresh_token"),
                ("client_id", &cf.oauthClientId),
                ("client_secret", &cf.oauthSecret),
                ("refresh_token", &rt),
            ]),
            origin,
            false,
        )
        .await;
    } else {
        let code = get_str(&j, "code", "");
        let verifier = get_str(&j, "code_verifier", "");
        let redirect = get_str(&j, "redirect_uri", "");
        // Google checks the redirect URI against its own allowlist too; this
        // keeps a foreign page from using the broker for its own redirect.
        let mut redirectOk = redirect.len() > 0;
        if redirectOk && cf.allowedOrigins.len() > 0 {
            redirectOk = false;
            for o in cf.allowedOrigins.iter() {
                let mut pre = o.clone();
                pre.push(b'/');
                if lower(redirect.as_bytes()).starts_with(&pre) {
                    redirectOk = true;
                }
            }
        }
        if code.len() == 0 || !redirectOk {
            httpReply(c, "400 Bad Request", r#"{"error":"bad_request"}"#, origin, "").await;
            return Ok(());
        }
        let mut fields: Vec<(&str, &str)> = vec![
            ("grant_type", "authorization_code"),
            ("client_id", &cf.oauthClientId),
            ("client_secret", &cf.oauthSecret),
            ("code", &code),
            ("redirect_uri", &redirect),
        ];
        if verifier.len() > 0 {
            fields.push(("code_verifier", &verifier));
        }
        brokerCall(c, formEncode(&fields), origin, true).await;
    }
    Ok(())
}

// POST /bye (see the header). The body is JSON whatever its Content-Type: a
// beacon sends text/plain, which needs no preflight.
async fn handleBye(c: &Rc<Conn>, meth: &[u8], origin: &[u8], contentLength: i64) -> io::Result<()> {
    if origin.len() > 0 && !originAllowed(origin) {
        httpReply(c, "403 Forbidden", r#"{"error":"origin"}"#, b"", "").await;
        return Ok(());
    }
    if meth == b"OPTIONS" {
        httpReply(c, "204 No Content", "", origin,
                  "Access-Control-Allow-Methods: POST\r\nAccess-Control-Allow-Headers: Content-Type\r\nAccess-Control-Max-Age: 86400\r\n").await;
        return Ok(());
    }
    if meth != b"POST" {
        httpReply(c, "404 Not Found", r#"{"error":"not_found"}"#, origin, "").await;
        return Ok(());
    }
    let ip = effectiveIp(c);
    if count_window(|s| &mut s.noteWindows, &ip, RzWindowSec) > MaxNotesPerWindow {
        httpReply(c, "429 Too Many Requests", r#"{"error":"rate"}"#, origin, "").await;
        return Ok(());
    }
    if contentLength < 0 || contentLength > MaxHttpBody {
        httpReply(c, "413 Payload Too Large", r#"{"error":"size"}"#, origin, "").await;
        return Ok(());
    }
    if !read_body(c, contentLength).await? {
        return Ok(());
    }
    let mut ok = false;
    if let Some(j) = parse_json(&c.buf.borrow()[..contentLength as usize]) {
        if j.is_object() {
            ok = leaveNote(&get_str(&j, "code", ""), &get_str(&j, "id", ""), &get_str(&j, "why", ""));
        }
    }
    if ok {
        httpReply(c, "204 No Content", "", origin, "").await;
    } else {
        httpReply(c, "400 Bad Request", r#"{"error":"bad_request"}"#, origin, "").await;
    }
    Ok(())
}

async fn handshake(c: &Rc<Conn>) -> io::Result<bool> {
    loop {
        let idx = find_sub(&c.buf.borrow(), b"\r\n\r\n");
        if let Some(idx) = idx {
            let head: Vec<u8> = c.buf.borrow()[..idx].to_vec();
            c.buf.borrow_mut().drain(..idx + 4);
            let mut key: Vec<u8> = Vec::new();
            let mut origin: Vec<u8> = Vec::new();
            let mut isWs = false;
            let mut contentLength: i64 = 0;
            let lines = split_lines(&head);
            let reqLine = split_whitespace(lines[0]);
            let meth: Vec<u8> = if reqLine.len() > 0 { reqLine[0].to_vec() } else { Vec::new() };
            let mut path: Vec<u8> = if reqLine.len() > 1 { reqLine[1].to_vec() } else { b"/".to_vec() };
            if let Some(q) = path.iter().position(|&b| b == b'?') {
                path.truncate(q);
            }
            for line in lines.iter() {
                let colon = match line.iter().position(|&b| b == b':') {
                    Some(i) => i,
                    None => continue,
                };
                let name = lower(strip(&line[..colon]));
                let val = strip(&line[colon + 1..]);
                if name == b"sec-websocket-key" {
                    key = val.to_vec();
                } else if name == b"origin" {
                    origin = val.to_vec();
                } else if name == b"x-forwarded-for" {
                    *c.hsXff.borrow_mut() = val.to_vec();
                } else if name == b"content-length" {
                    contentLength = std::str::from_utf8(val).ok().and_then(nim_parse_int).unwrap_or(-1);
                } else if name == b"upgrade" && find_sub(&lower(val), b"websocket").is_some() {
                    isWs = true;
                }
            }
            if !isWs && (path == b"/oauth" || path.starts_with(b"/oauth/")) {
                handleOAuth(c, &meth, &path, &origin, contentLength).await?;
                return Ok(false);
            }
            if !isWs && path == b"/bye" {
                handleBye(c, &meth, &origin, contentLength).await?;
                return Ok(false);
            }
            if key.len() == 0 || !isWs {
                // Not a WebSocket upgrade: health probe. The room count is only
                // reported under SIGNAL_STATS=1 (a live count is a recon gift).
                let body = if cfg().statsEnabled {
                    format!(
                        "dingbat signaling server: {} live room(s). Connect via WebSocket.\n",
                        st(|s| s.rooms.len())
                    )
                } else {
                    "dingbat signaling server. Connect via WebSocket.\n".to_string()
                };
                let _ = sock_send(c, format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                             body.len(), body).as_bytes()).await;
                return Ok(false);
            }
            // CSWSH guard; a missing Origin is allowed (see the header comment).
            if cfg().allowedOrigins.len() > 0 && origin.len() > 0 && !cfg().allowedOrigins.contains(&lower(&origin)) {
                let _ = sock_send(c, b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                return Ok(false);
            }
            let accept = wsAccept(&key);
            sock_send(c, format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                                 accept).as_bytes()).await?;
            return Ok(true);
        }
        if c.buf.borrow().len() > 8192 {
            return Ok(false); // header block absurdly large
        }
        let chunk = sock_recv(c, 1024).await?;
        if chunk.len() == 0 {
            return Ok(false);
        }
        c.buf.borrow_mut().extend_from_slice(&chunk);
        c.lastRecv.set(epochTime());
    }
}

/// handleClient's try body; Ok(true) where the Nim returns before teardown.
async fn handleClientBody(c: &Rc<Conn>) -> io::Result<bool> {
    if !handshake(c).await? {
        closeSock(c);
        return Ok(true);
    }
    // Per-IP socket cap, counted after the handshake (the effective IP may
    // come from X-Forwarded-For); pre-handshake sockets are bounded by
    // MaxConns and the handshake timeout. Released once, in closeSock.
    *c.ip.borrow_mut() = effectiveIp(c);
    let ip = c.ip.borrow().clone();
    if st(|s| s.ipConns.get(&ip).copied().unwrap_or(0)) >= MaxConnsPerIp {
        fail(c.clone(), "too many connections from your address — try again shortly".to_string()).await;
        return Ok(true);
    }
    st(|s| bumpIp(&mut s.ipConns, &ip));
    c.ipCounted.set(true);
    while !c.closed.get() {
        if !readFrame(c).await? {
            break;
        }
        match c.frOp.get() {
            0x8 => break, // close
            0x9 => {
                let p = c.frPayload.borrow().clone();
                sendFrame(c, 0xA, &p).await; // ping -> pong
            }
            0xA => {} // pong: liveness already noted
            0x0 | 0x1 | 0x2 => {
                // continuation / text / binary
                if c.frOp.get() != 0x0 {
                    *c.frag.borrow_mut() = c.frPayload.borrow().clone();
                } else {
                    let p = c.frPayload.borrow().clone();
                    c.frag.borrow_mut().extend_from_slice(&p);
                }
                if c.frag.borrow().len() > MaxMsgBytes {
                    break;
                }
                if c.frFin.get() {
                    let msg = std::mem::take(&mut *c.frag.borrow_mut());
                    onText(c, msg).await;
                }
            }
            _ => break, // unknown opcode
        }
    }
    Ok(false)
}

/// PORT: joins the live set when called (the Nim body runs to its first
/// await at `asyncCheck`), then the rest runs as its task.
fn handleClient(c: Rc<Conn>) -> impl std::future::Future<Output = ()> + use<> {
    st(|s| s.conns.insert(c.uid, c.clone()));
    async move {
        if let Ok(true) = handleClientBody(&c).await {
            return;
        }
        teardown(&c);
    }
}

// Reaps silent sockets (half-open TCP), pings quiet ones, drops sockets that
// never rendezvous, expires waiting rooms.
async fn reaper() {
    loop {
        tokio::time::sleep(Duration::from_millis((PingInterval * 1000.0) as u64)).await;
        let now = epochTime();
        let snapshot: Vec<Rc<Conn>> = st(|s| s.conns.values().cloned().collect());
        for c in snapshot.iter() {
            if c.closed.get() {
                continue;
            }
            if c.code.borrow().len() == 0 && c.peer.borrow().is_none() && now - c.createdAt.get() > HandshakeTimeout {
                teardown(c);
                continue;
            }
            let idle = now - c.lastRecv.get();
            if idle > IdleTimeout {
                teardown(c);
            } else if idle > PingInterval {
                tokio::task::spawn_local(sendFrame(c, 0x9, b""));
            }
        }
        let expired: Vec<String> = st(|s| {
            s.rooms.iter().filter(|(_, r)| r.guest.is_none() && now > r.expireAt).map(|(k, _)| k.clone()).collect()
        });
        for code in expired {
            let host = st(|s| {
                let host = s.rooms.remove(&code).unwrap().host;
                dropIp(&mut s.ipWaiting, &host.ip.borrow()); // expired while guestless -> was counted
                host
            });
            tokio::task::spawn_local(fail(host, "nobody joined — try again".to_string()));
        }
        // Prune stale rate windows so the table cannot grow under an IP-hopping scan.
        st(|s| {
            s.rzWindows.retain(|_, w| !(now - w.start >= RzWindowSec));
            s.oauthWindows.retain(|_, w| !(now - w.start >= OAuthWindowSec));
            s.noteWindows.retain(|_, w| !(now - w.start >= RzWindowSec));
            s.notes.retain(|_, n| !(n.until <= now));
        });
    }
}

/// `newAsyncSocket(buffered = false)`, OptReuseAddr, `bindAddr(port, addr)`
/// (AF_INET; "" = 0.0.0.0), `listen()`.
fn bind_listener(port: u16, addr: &str) -> io::Result<TcpListener> {
    let realaddr = if addr.is_empty() { "0.0.0.0" } else { addr };
    let sa: SocketAddr = (realaddr, port)
        .to_socket_addrs()?
        .find(|a| a.is_ipv4())
        .ok_or_else(|| io::Error::other(format!("address: {} port: {}", realaddr, port)))?;
    let s = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, Some(socket2::Protocol::TCP))?;
    s.set_reuse_address(true)?;
    s.bind(&sa.into())?;
    s.listen(SOMAXCONN)?;
    s.set_nonblocking(true)?;
    TcpListener::from_std(s.into())
}

async fn serve(port: u16) {
    let server = match bind_listener(port, &get_env("SIGNAL_BIND", "")) {
        Ok(s) => s,
        Err(e) => {
            // PORT: Nim raises out of serve (a traceback, exit 1).
            eprintln!("Error: unhandled exception: {} [OSError]", e);
            std::process::exit(1);
        }
    };
    println!("dingbat signaling server listening on ws://localhost:{}", port);
    tokio::task::spawn_local(reaper());
    loop {
        // An accept that fails (out of descriptors, a peer reset before accept)
        // must not end the server: wait, so a full descriptor table is not a spin.
        let (sock, addr) = match server.accept().await {
            Ok(x) => x,
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(AcceptRetryMs)).await;
                continue;
            }
        };
        if st(|s| s.conns.len()) >= MaxConns {
            drop(sock); // shed load rather than grow unbounded
            continue;
        }
        if sock.set_nodelay(true).is_err() {
            drop(sock); // reset already
            continue;
        }
        let peerIp = match sock.peer_addr() {
            Ok(a) => a.ip().to_string().into_bytes(),
            Err(_) => Vec::new(), // peer already gone; treated as "?"
        };
        let _ = addr;
        let now = epochTime();
        let uid = st(|s| {
            s.next_uid += 1;
            s.next_uid
        });
        let c = Rc::new(Conn {
            uid,
            sock,
            buf: RefCell::new(Vec::new()),
            frag: RefCell::new(Vec::new()),
            code: RefCell::new(String::new()),
            id: RefCell::new(String::new()),
            peer: RefCell::new(None),
            closed: Cell::new(false),
            createdAt: Cell::new(now),
            lastRecv: Cell::new(now),
            directIp: RefCell::new(peerIp),
            hsXff: RefCell::new(Vec::new()),
            ip: RefCell::new(Vec::new()),
            ipCounted: Cell::new(false),
            frFin: Cell::new(false),
            frOp: Cell::new(0),
            frPayload: RefCell::new(Vec::new()),
            wlock: tokio::sync::Mutex::new(()),
        });
        tokio::task::spawn_local(handleClient(c));
    }
}

fn main() {
    let _ = CFG.set(load_cfg());
    let mut port: i64 = 8790;
    let args: Vec<String> = std::env::args().collect();
    if args.len() - 1 >= 1 {
        if let Some(p) = nim_parse_int(&args[1]) {
            port = p;
        }
    } else if std::env::var_os("PORT").is_some() {
        if let Some(p) = nim_parse_int(&get_env("PORT", "")) {
            port = p;
        }
    }
    if port < 0 || port > 65535 {
        // PORT: Nim's Port(port) range check fails (a traceback, exit 1).
        eprintln!("Error: unhandled exception: value out of range: {} [RangeDefect]", port);
        std::process::exit(1);
    }
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let local = tokio::task::LocalSet::new();
    local.block_on(&rt, serve(port as u16));
}
