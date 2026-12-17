//! Rooms and the connections in them: everything one connection does that
//! another sees. Synchronous throughout: a message to a connection is a
//! push onto its outbox, so no caller holds the hub across an await.
//!
//! A connection leaves the hub exactly once, through `close`: its per-address
//! count is released there and its outbox closed, which ends its tasks.

use crate::client_ip::ClientKey;
use crate::outbox::{OutFrame, Outbox, Push};
use serde_json::Value;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// An unclaimed waiting room is held this long.
pub const ROOM_TTL: Duration = Duration::from_secs(600);
/// A paired room is held this long: the clients leave the server once their
/// WebRTC channel opens (and give up on one after 20 s), so a pair still
/// here is one holding a room and two sockets for nothing.
pub const PAIRED_TTL: Duration = Duration::from_secs(120);
/// Total live sockets; past this a new one is closed at once.
pub const MAX_CONNS: usize = 2000;
/// Total live rooms; past this a new-room rendezvous is turned away.
pub const MAX_ROOMS: usize = 1000;
/// Short enough to say aloud, long enough not to collide.
const MIN_CODE_LEN: usize = 3;
// Per-address quotas: codes are short and user-chosen (pairing is
// first-come), so one address must not sweep the code space or eat the caps.
pub const MAX_CONNS_PER_IP: u32 = 8;
const MAX_WAITING_PER_IP: u32 = 4;
// The same for an IPv6 /48 (`ClientKey::wide`): a free tunnel hands one person
// 65,536 /64s, enough to fill the caps above at 8 sockets apiece.
const MAX_CONNS_PER_NET48: u32 = 64;
const MAX_WAITING_PER_NET48: u32 = 32;
const MAX_NOTES_PER_NET48_WINDOW: u32 = 40;
pub const RATE_WINDOW: Duration = Duration::from_secs(60);
const MAX_RENDEZVOUS_PER_WINDOW: u32 = 10;
pub const MAX_NOTES_PER_WINDOW: u32 = 10;
pub const MAX_OAUTH_PER_WINDOW: u32 = 30;
// After pairing only these envelopes are relayed, within a lifetime budget per
// room (both directions): a real handshake is well under 32 KB, and 256 KB
// makes tunnelling data through them useless.
const RELAY_TYPES: [&str; 2] = ["sdp", "ice"];
const MAX_RELAY_BYTES_PER_ROOM: usize = 256 * 1024;
/// Goodbye notes are kept on retry codes only.
const MIN_NOTE_CODE_LEN: usize = 16;
const MAX_NOTES: usize = 2000;

const UPDATE_MSG: &str = "This version of dingbat can't link online any more. Update dingbat, then try again.";
const PEER_CLOSED: &str = r#"{"t":"peer-closed"}"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConnId(u64);

struct Conn {
    outbox: Rc<Outbox>,
    /// Set once upgraded and counted against its address.
    key: Option<ClientKey>,
    /// The page's id from its rendezvous ("" = none).
    page_id: String,
    /// The room it holds a seat in.
    code: Option<String>,
    peer: Option<ConnId>,
}

struct Room {
    host: ConnId,
    host_key: ClientKey,
    guest: Option<ConnId>,
    /// While nobody has joined.
    expires: Option<Instant>,
    relayed: usize,
}

#[derive(Clone, Copy)]
struct Window {
    start: Instant,
    count: u32,
}

/// Counts one more event in `key`'s fixed window.
fn count(windows: &mut HashMap<ClientKey, Window>, key: &ClientKey, now: Instant) -> u32 {
    let w = windows.entry(key.clone()).or_insert(Window { start: now, count: 0 });
    if now.duration_since(w.start) >= RATE_WINDOW {
        *w = Window { start: now, count: 0 };
    }
    w.count += 1;
    w.count
}

fn bump(t: &mut HashMap<ClientKey, u32>, k: &ClientKey) {
    *t.entry(k.clone()).or_insert(0) += 1;
}

fn release(t: &mut HashMap<ClientKey, u32>, k: &ClientKey) {
    if let Some(n) = t.get_mut(k) {
        *n -= 1;
        if *n == 0 {
            t.remove(k);
        }
    }
}

/// `k` and its /48, if it has one, counted together.
fn bump_both(t: &mut HashMap<ClientKey, u32>, k: &ClientKey) {
    bump(t, k);
    if let Some(w) = k.wide() {
        bump(t, &w);
    }
}

fn release_both(t: &mut HashMap<ClientKey, u32>, k: &ClientKey) {
    release(t, k);
    if let Some(w) = k.wide() {
        release(t, &w);
    }
}

/// `k` is at its own limit, or its /48 at the wider one.
fn over(t: &HashMap<ClientKey, u32>, k: &ClientKey, own: u32, wide: u32) -> bool {
    let at = |k: &ClientKey| t.get(k).copied().unwrap_or(0);
    at(k) >= own || k.wide().is_some_and(|w| at(&w) >= wide)
}

struct Note {
    page_id: String,
    why: &'static str,
    until: Instant,
}

/// Code as both peers must match it: letters upper-cased, digits, nothing else.
pub fn normalize_code(raw: &str) -> String {
    raw.bytes().filter(|b| b.is_ascii_alphanumeric()).map(|b| b.to_ascii_uppercase() as char).collect()
}

/// A page id is opaque and never relayed; anything else is no id.
fn normalize_id(raw: &str) -> String {
    let ok = (8..=64).contains(&raw.len()) && raw.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if ok { raw.to_string() } else { String::new() }
}

pub fn get_str<'a>(j: &'a Value, key: &str) -> &'a str {
    j.get(key).and_then(Value::as_str).unwrap_or("")
}

/// An integer field; a float or one past i64 reads as `default`.
pub fn get_int(j: &Value, key: &str, default: i64) -> i64 {
    j.get(key).and_then(Value::as_i64).unwrap_or(default)
}

pub fn json_string(s: &str) -> String {
    serde_json::to_string(s).expect("a str serializes")
}

fn error_json(msg: &str) -> String {
    // The messages are fixed text with nothing to escape.
    format!(r#"{{"t":"error","msg":"{msg}"}}"#)
}

fn bye_json(why: &str) -> String {
    format!(r#"{{"t":"bye","why":{}}}"#, json_string(why))
}

pub struct Hub {
    min_client: i64,
    note_ttl: Duration,
    conns: HashMap<ConnId, Conn>,
    rooms: HashMap<String, Room>,
    ip_conns: HashMap<ClientKey, u32>,
    ip_waiting: HashMap<ClientKey, u32>,
    rendezvous_windows: HashMap<ClientKey, Window>,
    oauth_windows: HashMap<ClientKey, Window>,
    note_windows: HashMap<ClientKey, Window>,
    notes: HashMap<String, Note>,
    next_id: u64,
}

impl Hub {
    pub fn new(min_client: i64, note_ttl: Duration) -> Hub {
        Hub {
            min_client,
            note_ttl,
            conns: HashMap::new(),
            rooms: HashMap::new(),
            ip_conns: HashMap::new(),
            ip_waiting: HashMap::new(),
            rendezvous_windows: HashMap::new(),
            oauth_windows: HashMap::new(),
            note_windows: HashMap::new(),
            notes: HashMap::new(),
            next_id: 0,
        }
    }

    pub fn conn_count(&self) -> usize {
        self.conns.len()
    }

    pub fn room_count(&self) -> usize {
        self.rooms.len()
    }

    pub fn register(&mut self, outbox: Rc<Outbox>) -> ConnId {
        self.next_id += 1;
        let id = ConnId(self.next_id);
        self.conns.insert(id, Conn { outbox, key: None, page_id: String::new(), code: None, peer: None });
        id
    }

    /// After the WebSocket upgrade: counts the connection against its
    /// address, or turns it away. False when it was turned away.
    pub fn admit(&mut self, id: ConnId, key: ClientKey, now: Instant) -> bool {
        if over(&self.ip_conns, &key, MAX_CONNS_PER_IP, MAX_CONNS_PER_NET48) {
            self.fail(id, "too many connections from your address — try again shortly", now);
            return false;
        }
        let Some(c) = self.conns.get_mut(&id) else { return false };
        bump_both(&mut self.ip_conns, &key);
        c.key = Some(key);
        true
    }

    /// Queues `f` for `id`; a client too far behind is ended.
    pub fn send(&mut self, id: ConnId, f: OutFrame, now: Instant) {
        let Some(c) = self.conns.get(&id) else { return };
        if c.outbox.push(f) == Push::Full {
            self.end(id, now);
        }
    }

    fn send_text(&mut self, id: ConnId, s: impl Into<Vec<u8>>, now: Instant) {
        self.send(id, OutFrame::text(s), now);
    }

    /// The connection leaves without a word, after anything already queued.
    /// Its room, if it still holds one, is the caller's to have dealt with.
    pub fn close(&mut self, id: ConnId, now: Instant) {
        let Some(c) = self.conns.remove(&id) else { return };
        if let Some(k) = &c.key {
            release_both(&mut self.ip_conns, k);
        }
        c.outbox.close(now);
    }

    fn close_with(&mut self, id: ConnId, last: String, now: Instant) {
        self.send_text(id, last, now);
        self.close(id, now);
    }

    /// The connection is gone: its room goes with it and whoever shared the
    /// room is told.
    pub fn end(&mut self, id: ConnId, now: Instant) {
        let Some(code) = self.conns.get(&id).and_then(|c| c.code.clone()) else {
            return self.close(id, now);
        };
        let member = self.rooms.get(&code).is_some_and(|r| r.host == id || r.guest == Some(id));
        if member {
            let room = self.rooms.remove(&code).expect("checked above");
            if room.guest.is_none() {
                release_both(&mut self.ip_waiting, &room.host_key);
            }
            let other = if room.host == id { room.guest } else { Some(room.host) };
            if let Some(other) = other {
                self.close_with(other, PEER_CLOSED.into(), now);
            }
        }
        self.close(id, now);
    }

    /// Says why, then ends the connection.
    fn fail(&mut self, id: ConnId, msg: &str, now: Instant) {
        self.send_text(id, error_json(msg), now);
        self.end(id, now);
    }

    /// One whole text (or binary) message from `id`.
    pub fn on_message(&mut self, id: ConnId, text: Vec<u8>, now: Instant) {
        let Some(c) = self.conns.get(&id) else { return };
        if let Some(peer) = c.peer {
            return self.relay(id, peer, text, now);
        }
        let Some(j) = serde_json::from_slice::<Value>(&text).ok() else {
            return self.fail(id, "not JSON", now);
        };
        if get_str(&j, "t") != "rendezvous" {
            return self.fail(id, "expected rendezvous", now);
        }
        self.rendezvous(id, get_str(&j, "code"), get_str(&j, "id"), get_int(&j, "v", 0), now);
    }

    fn relay(&mut self, id: ConnId, peer: ConnId, text: Vec<u8>, now: Instant) {
        let code = self.conns[&id].code.clone().unwrap_or_default();
        let Some(room) = self.rooms.get_mut(&code) else { return }; // torn down already
        // Counted before anything else, invalid messages too.
        room.relayed += text.len();
        if room.relayed > MAX_RELAY_BYTES_PER_ROOM {
            return self.fail(id, "signaling byte budget exceeded", now);
        }
        let t = match serde_json::from_slice::<Value>(&text) {
            Ok(j) => get_str(&j, "t").to_string(),
            Err(_) => return self.fail(id, "not JSON", now),
        };
        if !RELAY_TYPES.contains(&t.as_str()) {
            return self.fail(id, "only sdp/ice signaling is relayed", now);
        }
        self.send_text(peer, text, now);
    }

    fn rendezvous(&mut self, id: ConnId, code_raw: &str, id_raw: &str, level: i64, now: Instant) {
        // Rate-limited per address before any other check.
        let key = self.conns[&id].key.clone().expect("admitted before any message");
        if count(&mut self.rendezvous_windows, &key, now) > MAX_RENDEZVOUS_PER_WINDOW {
            return self.fail(id, "too many attempts — wait a minute and try again", now);
        }
        if level < self.min_client {
            let msg = format!(r#"{{"t":"error","msg":{},"code":"update"}}"#, json_string(UPDATE_MSG));
            self.send_text(id, msg, now);
            return self.end(id, now);
        }
        if self.conns[&id].code.is_some() {
            return self.fail(id, "already in a room", now);
        }
        let code = normalize_code(code_raw);
        if code.len() < MIN_CODE_LEN {
            return self.fail(id, "code too short", now);
        }
        let page_id = normalize_id(id_raw);
        self.conns.get_mut(&id).expect("live").page_id = page_id.clone();
        // The friend said goodbye on this code: the goodbye, not a room.
        if let Some(why) = self.note_for(&code, &page_id, now) {
            self.send_text(id, bye_json(why), now);
            return self.end(id, now);
        }
        if !page_id.is_empty() {
            self.evict_stale_seat(&code, &page_id, now);
        }
        let Some(room) = self.rooms.get_mut(&code) else {
            if self.rooms.len() >= MAX_ROOMS {
                return self.fail(id, "server busy — try again shortly", now);
            }
            if over(&self.ip_waiting, &key, MAX_WAITING_PER_IP, MAX_WAITING_PER_NET48) {
                return self.fail(id, "too many open codes from your address — try again shortly", now);
            }
            self.conns.get_mut(&id).expect("live").code = Some(code.clone());
            bump_both(&mut self.ip_waiting, &key);
            let room = Room { host: id, host_key: key, guest: None, expires: Some(now + ROOM_TTL), relayed: 0 };
            self.rooms.insert(code, room);
            return self.send_text(id, r#"{"t":"waiting"}"#, now);
        };
        if room.guest.is_some() {
            return self.fail(id, "that code is already in use — pick another", now);
        }
        // The host (first arrival) is the WebRTC offerer and the multi-mode parent.
        room.guest = Some(id);
        room.expires = Some(now + PAIRED_TTL);
        let host = room.host;
        release_both(&mut self.ip_waiting, &room.host_key.clone());
        let c = self.conns.get_mut(&id).expect("live");
        c.code = Some(code);
        c.peer = Some(host);
        if let Some(h) = self.conns.get_mut(&host) {
            h.peer = Some(id);
        }
        self.send_text(host, r#"{"t":"paired","role":"host"}"#, now);
        self.send_text(id, r#"{"t":"paired","role":"guest"}"#, now);
    }

    /// A page redialing takes back its own seat on `code` (a socket it gave
    /// up on, such as one a suspended phone lost): the old socket goes
    /// without a word and a friend paired with it is told, then rendezvouses
    /// again.
    fn evict_stale_seat(&mut self, code: &str, page_id: &str, now: Instant) {
        let Some(room) = self.rooms.get(code) else { return };
        let seat_of = |c: ConnId| self.conns.get(&c).is_some_and(|c| c.page_id == page_id);
        let (stale, other) = if seat_of(room.host) {
            (room.host, room.guest)
        } else if let Some(g) = room.guest.filter(|&g| seat_of(g)) {
            (g, Some(room.host))
        } else {
            return;
        };
        let room = self.rooms.remove(code).expect("looked up above");
        if room.guest.is_none() {
            release_both(&mut self.ip_waiting, &room.host_key);
        }
        self.leave_room(stale);
        self.close(stale, now);
        if let Some(other) = other {
            self.leave_room(other);
            self.close_with(other, PEER_CLOSED.into(), now);
        }
    }

    fn leave_room(&mut self, id: ConnId) {
        if let Some(c) = self.conns.get_mut(&id) {
            c.code = None;
            c.peer = None;
        }
    }

    /// The goodbye on `code` that turns `page_id` away: none when there is
    /// none, it expired, or it is the leaver's own.
    fn note_for(&mut self, code: &str, page_id: &str, now: Instant) -> Option<&'static str> {
        let n = self.notes.get(code)?;
        if n.until <= now {
            self.notes.remove(code);
            return None;
        }
        if !n.page_id.is_empty() && n.page_id == page_id {
            return None;
        }
        Some(n.why)
    }

    /// POST /bye: keeps the note and ends the code's room. The leaver's own
    /// seats go without a word, anyone else is told. False when the note
    /// cannot be kept.
    pub fn leave_note(&mut self, code_raw: &str, id_raw: &str, why_raw: &str, now: Instant) -> bool {
        let code = normalize_code(code_raw);
        if code.len() < MIN_NOTE_CODE_LEN {
            return false;
        }
        if !self.notes.contains_key(&code) && self.notes.len() >= MAX_NOTES {
            return false;
        }
        let page_id = normalize_id(id_raw);
        let why = if why_raw == "gave-up" { "gave-up" } else { "left" };
        self.notes.insert(code.clone(), Note { page_id: page_id.clone(), why, until: now + self.note_ttl });
        let Some(room) = self.rooms.remove(&code) else { return true };
        if room.guest.is_none() {
            release_both(&mut self.ip_waiting, &room.host_key);
        }
        for seat in [Some(room.host), room.guest].into_iter().flatten() {
            let Some(c) = self.conns.get(&seat) else { continue };
            let own = !page_id.is_empty() && c.page_id == page_id;
            self.leave_room(seat);
            if own {
                self.close(seat, now);
            } else {
                self.close_with(seat, bye_json(why), now);
            }
        }
        true
    }

    /// Whether `id` holds a seat (so the handshake deadline no longer applies).
    pub fn has_seat(&self, id: ConnId) -> bool {
        self.conns.get(&id).is_some_and(|c| c.code.is_some())
    }

    /// When the room `id` holds a seat in expires (waiting or paired).
    pub fn room_until(&self, id: ConnId) -> Option<Instant> {
        let code = self.conns.get(&id)?.code.as_ref()?;
        self.rooms.get(code).filter(|r| r.host == id || r.guest == Some(id)).and_then(|r| r.expires)
    }

    /// Ends `id`'s room if its time is up: a waiting one with "nobody
    /// joined", a paired one with its friend told the peer closed.
    pub fn expire_room(&mut self, id: ConnId, now: Instant) {
        if !self.room_until(id).is_some_and(|t| t <= now) {
            return;
        }
        let code = self.conns[&id].code.clone().expect("has a room");
        if self.rooms[&code].guest.is_some() {
            // Both told the friend left, as at any end: each goes back to
            // waiting on the code (an error would be final).
            self.send_text(id, PEER_CLOSED, now);
            return self.end(id, now);
        }
        let room = self.rooms.remove(&code).expect("has a room");
        release_both(&mut self.ip_waiting, &room.host_key);
        self.fail(id, "nobody joined — try again", now);
    }

    pub fn count_oauth(&mut self, key: &ClientKey, now: Instant) -> u32 {
        count(&mut self.oauth_windows, key, now)
    }

    /// One more goodbye note from `key`: false when it or its /48 is over
    /// the window's limit.
    pub fn note_allowed(&mut self, key: &ClientKey, now: Instant) -> bool {
        let own = count(&mut self.note_windows, key, now) <= MAX_NOTES_PER_WINDOW;
        let wide = key.wide().is_none_or(|w| count(&mut self.note_windows, &w, now) <= MAX_NOTES_PER_NET48_WINDOW);
        own && wide
    }

    /// Forgets lapsed rate windows and notes, so an address-hopping scan
    /// cannot grow the tables.
    pub fn sweep(&mut self, now: Instant) {
        for t in [&mut self.rendezvous_windows, &mut self.oauth_windows, &mut self.note_windows] {
            t.retain(|_, w| now.duration_since(w.start) < RATE_WINDOW);
        }
        self.notes.retain(|_, n| n.until > now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    struct T {
        hub: Hub,
        now: Instant,
        boxes: HashMap<ConnId, Rc<Outbox>>,
    }

    fn key(n: u8) -> ClientKey {
        ClientKey::V4(Ipv4Addr::new(10, 0, 0, n))
    }

    impl T {
        fn new() -> T {
            T { hub: Hub::new(0, Duration::from_secs(600)), now: Instant::now(), boxes: HashMap::new() }
        }
        fn conn(&mut self, ip: u8) -> ConnId {
            let id = self.try_conn(key(ip));
            assert!(self.hub.conns[&id].key.is_some());
            id
        }
        /// A socket from `k`, admitted or turned away.
        fn try_conn(&mut self, k: ClientKey) -> ConnId {
            let o = Rc::new(Outbox::default());
            let id = self.hub.register(o.clone());
            self.boxes.insert(id, o);
            self.hub.admit(id, k, self.now);
            id
        }
        fn say(&mut self, id: ConnId, s: &str) {
            self.hub.on_message(id, s.as_bytes().to_vec(), self.now);
        }
        fn rz(&mut self, id: ConnId, code: &str, page: &str) {
            self.say(id, &format!(r#"{{"t":"rendezvous","code":"{code}","id":"{page}"}}"#));
        }
        /// Texts sent to `id` since the last look, and whether it is closed.
        fn heard(&self, id: ConnId) -> (Vec<String>, bool) {
            let o = &self.boxes[&id];
            let texts = o.take_all().into_iter().map(|f| String::from_utf8(f.body).unwrap()).collect();
            (texts, o.is_closed())
        }
        fn waiting(&self, ip: u8) -> u32 {
            self.hub.ip_waiting.get(&key(ip)).copied().unwrap_or(0)
        }
        fn conns(&self, ip: u8) -> u32 {
            self.hub.ip_conns.get(&key(ip)).copied().unwrap_or(0)
        }
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn pair_relay_and_leave() {
        let mut t = T::new();
        let (a, b) = (t.conn(1), t.conn(2));
        t.rz(a, "pika", "");
        assert_eq!(t.heard(a), (s(&[r#"{"t":"waiting"}"#]), false));
        assert_eq!(t.waiting(1), 1);
        t.rz(b, "PI-KA", "");
        assert_eq!(t.heard(a), (s(&[r#"{"t":"paired","role":"host"}"#]), false));
        assert_eq!(t.heard(b), (s(&[r#"{"t":"paired","role":"guest"}"#]), false));
        assert_eq!(t.waiting(1), 0);
        t.say(a, r#"{"t":"sdp","d":1}"#);
        t.say(b, r#"{"t":"ice","c":2}"#);
        assert_eq!(t.heard(b).0, s(&[r#"{"t":"sdp","d":1}"#]));
        assert_eq!(t.heard(a).0, s(&[r#"{"t":"ice","c":2}"#]));
        t.hub.end(a, t.now);
        assert_eq!(t.heard(b), (s(&[PEER_CLOSED]), true));
        assert_eq!((t.hub.room_count(), t.hub.conn_count(), t.conns(1), t.conns(2)), (0, 0, 0, 0));
        // The code is free at once.
        let c = t.conn(3);
        t.rz(c, "PIKA", "");
        assert_eq!(t.heard(c).0, s(&[r#"{"t":"waiting"}"#]));
    }

    #[test]
    fn refusals() {
        let mut t = T::new();
        let a = t.conn(1);
        t.say(a, "nope");
        assert_eq!(t.heard(a), (s(&[r#"{"t":"error","msg":"not JSON"}"#]), true));
        let a = t.conn(1);
        t.say(a, r#"{"t":"hello"}"#);
        assert_eq!(t.heard(a).0, s(&[r#"{"t":"error","msg":"expected rendezvous"}"#]));
        let a = t.conn(1);
        t.rz(a, "a-b", "");
        assert_eq!(t.heard(a).0, s(&[r#"{"t":"error","msg":"code too short"}"#]));
        let a = t.conn(1);
        t.rz(a, "ROOM", "");
        t.rz(a, "ROOM2", "");
        let (h, closed) = t.heard(a);
        assert_eq!(h[1], r#"{"t":"error","msg":"already in a room"}"#);
        assert!(closed);
        // Its room went with it.
        assert_eq!((t.hub.room_count(), t.waiting(1)), (0, 0));
        let (a, b, c) = (t.conn(2), t.conn(3), t.conn(4));
        t.rz(a, "FULL", "");
        t.rz(b, "FULL", "");
        t.rz(c, "FULL", "");
        assert_eq!(t.heard(c), (s(&[r#"{"t":"error","msg":"that code is already in use — pick another"}"#]), true));
        assert_eq!(t.heard(a), (s(&[r#"{"t":"waiting"}"#, r#"{"t":"paired","role":"host"}"#]), false));
    }

    #[test]
    fn relay_allowlist_and_budget() {
        let mut t = T::new();
        let (a, b) = (t.conn(1), t.conn(2));
        t.rz(a, "RELAY", "");
        t.rz(b, "RELAY", "");
        t.heard(a);
        t.heard(b);
        t.say(a, r#"{"t":"game","x":1}"#);
        assert_eq!(t.heard(a), (s(&[r#"{"t":"error","msg":"only sdp/ice signaling is relayed"}"#]), true));
        assert_eq!(t.heard(b), (s(&[PEER_CLOSED]), true));

        let (a, b) = (t.conn(1), t.conn(2));
        t.rz(a, "BUDGET", "");
        t.rz(b, "BUDGET", "");
        t.heard(b);
        let msg = format!(r#"{{"t":"sdp","d":"{}"}}"#, "x".repeat(60_000));
        for _ in 0..4 {
            t.say(a, &msg);
            assert_eq!(t.heard(b).0.len(), 1); // read, so the outbox drains
        }
        t.say(a, &msg);
        assert_eq!(t.heard(a).0.last().unwrap(), r#"{"t":"error","msg":"signaling byte budget exceeded"}"#);
        assert_eq!(t.heard(b), (s(&[PEER_CLOSED]), true));
    }

    #[test]
    fn per_address_limits() {
        let mut t = T::new();
        let ids: Vec<_> = (0..8).map(|_| t.conn(1)).collect();
        let o = Rc::new(Outbox::default());
        let ninth = t.hub.register(o.clone());
        assert!(!t.hub.admit(ninth, key(1), t.now));
        assert!(o.is_closed());
        assert_eq!(t.conns(1), 8);
        // Four waiting rooms per address.
        for (i, &id) in ids.iter().enumerate().take(5) {
            t.rz(id, &format!("ROOM{i}"), "");
        }
        assert_eq!(t.heard(ids[4]).0, s(&[r#"{"t":"error","msg":"too many open codes from your address — try again shortly"}"#]));
        assert_eq!(t.waiting(1), 4);
        for id in ids {
            t.hub.end(id, t.now);
        }
        assert_eq!((t.conns(1), t.waiting(1), t.hub.room_count()), (0, 0, 0));
    }

    #[test]
    fn rendezvous_rate_window() {
        let mut t = T::new();
        for i in 0..10 {
            let a = t.conn(1);
            t.rz(a, &format!("R{i}X"), "");
            t.hub.end(a, t.now);
        }
        let a = t.conn(1);
        t.rz(a, "LAST", "");
        assert_eq!(t.heard(a).0, s(&[r#"{"t":"error","msg":"too many attempts — wait a minute and try again"}"#]));
        t.now += RATE_WINDOW;
        let a = t.conn(1);
        t.rz(a, "LAST", "");
        assert_eq!(t.heard(a).0, s(&[r#"{"t":"waiting"}"#]));
    }

    #[test]
    fn min_client() {
        let mut t = T::new();
        t.hub.min_client = 1;
        let a = t.conn(1);
        t.rz(a, "OLD", "");
        let (h, closed) = t.heard(a);
        assert!(closed && h[0].contains(r#""code":"update"}"#) && h[0].starts_with(r#"{"t":"error","msg":"This version"#));
        let a = t.conn(1);
        t.say(a, r#"{"t":"rendezvous","code":"NEW","v":1}"#);
        assert_eq!(t.heard(a).0, s(&[r#"{"t":"waiting"}"#]));
    }

    #[test]
    fn redial_takes_back_its_own_seat() {
        let mut t = T::new();
        let (a, b) = (t.conn(1), t.conn(2));
        t.rz(a, "GHOST", "page-aaaa");
        t.rz(b, "GHOST", "page-bbbb");
        t.heard(a);
        t.heard(b);
        // A's socket died unseen; A redials with its id.
        let a2 = t.conn(1);
        t.rz(a2, "GHOST", "page-aaaa");
        assert_eq!(t.heard(a), (vec![], true));
        assert_eq!(t.heard(b), (s(&[PEER_CLOSED]), true));
        assert_eq!(t.heard(a2), (s(&[r#"{"t":"waiting"}"#]), false));
        assert_eq!(t.waiting(1), 1);
        // A waiting host redialing does the same.
        let a3 = t.conn(1);
        t.rz(a3, "GHOST", "page-aaaa");
        assert_eq!(t.heard(a2), (vec![], true));
        assert_eq!(t.heard(a3).0, s(&[r#"{"t":"waiting"}"#]));
        assert_eq!((t.waiting(1), t.hub.room_count()), (1, 1));
    }

    #[test]
    fn goodbye_notes() {
        let mut t = T::new();
        let code = "RS0123456789ABCD";
        let (a, b) = (t.conn(1), t.conn(2));
        t.rz(a, code, "page-aaaa");
        t.rz(b, code, "page-bbbb");
        t.heard(a);
        t.heard(b);
        assert!(!t.hub.leave_note("SHORT", "page-aaaa", "left", t.now));
        assert!(t.hub.leave_note(code, "page-aaaa", "gave-up", t.now));
        assert_eq!(t.heard(a), (vec![], true));
        assert_eq!(t.heard(b), (s(&[r#"{"t":"bye","why":"gave-up"}"#]), true));
        // A later rendezvous on the code gets the goodbye, except the leaver's own.
        let c = t.conn(2);
        t.rz(c, code, "page-bbbb");
        assert_eq!(t.heard(c), (s(&[r#"{"t":"bye","why":"gave-up"}"#]), true));
        let d = t.conn(1);
        t.rz(d, code, "page-aaaa");
        assert_eq!(t.heard(d).0, s(&[r#"{"t":"waiting"}"#]));
        // Notes lapse.
        t.hub.end(d, t.now);
        t.now += Duration::from_secs(600);
        let e = t.conn(2);
        t.rz(e, code, "page-bbbb");
        assert_eq!(t.heard(e).0, s(&[r#"{"t":"waiting"}"#]));
    }

    #[test]
    fn waiting_room_expires() {
        let mut t = T::new();
        let a = t.conn(1);
        t.rz(a, "LONELY", "");
        t.heard(a);
        let due = t.hub.room_until(a).unwrap();
        assert_eq!(due, t.now + ROOM_TTL);
        t.hub.expire_room(a, due - Duration::from_millis(1));
        assert_eq!(t.heard(a), (vec![], false));
        t.hub.expire_room(a, due);
        assert_eq!(t.heard(a), (s(&[r#"{"t":"error","msg":"nobody joined — try again"}"#]), true));
        assert_eq!((t.waiting(1), t.conns(1), t.hub.room_count()), (0, 0, 0));
    }

    #[test]
    fn a_client_that_does_not_read_is_ended() {
        let mut t = T::new();
        let (a, b) = (t.conn(1), t.conn(2));
        t.rz(a, "SLOW", "");
        t.rz(b, "SLOW", "");
        t.heard(a);
        // B never reads: its outbox fills and the next frame ends it.
        let msg = format!(r#"{{"t":"sdp","d":"{}"}}"#, "x".repeat(40_000));
        t.say(a, &msg);
        assert!(!t.boxes[&b].is_closed());
        t.say(a, &msg);
        assert!(t.boxes[&b].is_closed());
        assert_eq!(t.heard(a), (s(&[PEER_CLOSED]), true));
        assert_eq!((t.conns(1), t.conns(2), t.hub.room_count()), (0, 0, 0));
    }

    #[test]
    fn a_paired_room_that_never_links_is_ended() {
        let mut t = T::new();
        let (a, b) = (t.conn(1), t.conn(2));
        t.rz(a, "SLOW", "");
        t.rz(b, "SLOW", "");
        t.heard(a);
        t.heard(b);
        let due = t.hub.room_until(b).unwrap();
        assert_eq!((due, t.hub.room_until(a)), (t.now + PAIRED_TTL, Some(due)));
        t.hub.expire_room(b, due - Duration::from_millis(1));
        assert_eq!(t.hub.room_count(), 1);
        t.hub.expire_room(b, due);
        assert_eq!(t.heard(b), (s(&[PEER_CLOSED]), true));
        assert_eq!(t.heard(a), (s(&[PEER_CLOSED]), true));
        assert_eq!((t.hub.room_count(), t.hub.conn_count(), t.waiting(1)), (0, 0, 0));
    }

    #[test]
    fn an_ipv6_48_counts_beside_its_64s() {
        let mut t = T::new();
        // /64 number n inside 2001:db8:7::/48, or another /48.
        let net = |n: u16, other: bool| {
            let mut b = [0x20, 0x01, 0x0d, 0xb8, 0, if other { 8 } else { 7 }, 0, 0];
            b[6..8].copy_from_slice(&n.to_be_bytes());
            ClientKey::V6Net(b)
        };
        let mut ok = 0;
        for n in 0..9u16 {
            for _ in 0..8 {
                let id = t.try_conn(net(n, false));
                if t.hub.conns.get(&id).is_some_and(|c| c.key.is_some()) {
                    ok += 1;
                }
            }
        }
        assert_eq!(ok, MAX_CONNS_PER_NET48 as usize);
        let other = t.try_conn(net(0, true));
        assert!(t.hub.conns[&other].key.is_some(), "another /48 is not held back");
        // Open codes: four a /64, 32 a /48.
        let mut t = T::new();
        let mut waiting = 0;
        for n in 0..9u16 {
            for i in 0..4 {
                let id = t.try_conn(net(n, false));
                t.rz(id, &format!("C{n}X{i}"), "");
                if t.heard(id).0 == s(&[r#"{"t":"waiting"}"#]) {
                    waiting += 1;
                }
            }
        }
        assert_eq!(waiting, MAX_WAITING_PER_NET48);
        // Goodbye notes, 40 a minute a /48.
        let sent = (0..60u16).filter(|&n| t.hub.note_allowed(&net(n, false), t.now)).count();
        assert_eq!(sent, MAX_NOTES_PER_NET48_WINDOW as usize);
        assert!(t.hub.note_allowed(&net(0, true), t.now));
    }

    #[test]
    fn end_and_close_are_idempotent() {
        let mut t = T::new();
        let a = t.conn(1);
        t.rz(a, "TWICE", "");
        t.hub.end(a, t.now);
        t.hub.end(a, t.now);
        t.hub.close(a, t.now);
        assert_eq!((t.conns(1), t.waiting(1), t.hub.conn_count()), (0, 0, 0));
    }

    #[test]
    fn json_fields() {
        let j: Value = serde_json::from_str(r#"{"a":"x","n":5,"f":1.0,"big":18446744073709551615}"#).unwrap();
        assert_eq!((get_str(&j, "a"), get_str(&j, "n")), ("x", ""));
        assert_eq!((get_int(&j, "n", 0), get_int(&j, "f", 7), get_int(&j, "big", 7)), (5, 7, 7));
        assert_eq!(get_str(&Value::Null, "a"), "");
        assert_eq!(normalize_code("pi-ka 9é"), "PIKA9");
        assert_eq!(normalize_id("short"), "");
        assert_eq!(normalize_id("abc_DEF-12"), "abc_DEF-12");
    }
}
