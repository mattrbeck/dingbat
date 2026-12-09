//! rtc.nim's C calls: rtc_shim.c (`dbn_*`) and libdatachannel (`rtc*`),
//! owner bucket D5. With feature `online` they are the C functions build.rs
//! compiles and links. PORT: without it (the Nim has no such build) each
//! is a safe stub that behaves as an
//! unreachable network does through the real shim: no peer connection
//! (create -> -1), a socket or POST that never connects (an id, then
//! EV_WS_CLOSED with `a` = 0 / EV_HTTP_DONE with status 0), channels never
//! open (is_open false, send -1), close/free nothing. So rtc.rs and
//! online_link.rs are the same code in both builds (DESKTOP_SPLIT.md), and
//! the Online tab takes the Nim's own "Couldn't reach the linking server".
//!
//! Wrappers keep the C names and argument order. `dbn_poll` returns the
//! event copied out (`DbnEvent`) and frees the C one itself
//! (`dbn_event_free`), as rtc.nim's poll_event does right after reading it.

/// One `dbn_event`, copied out of C memory. `s1`/`s2` are `None` for NULL.
#[derive(Clone, Debug, Default)]
pub struct DbnEvent {
    pub kind: i32,
    pub id: i32,
    pub a: i32,
    pub s1: Option<String>,
    pub s2: Option<String>,
    pub data: Vec<u8>,
}

#[cfg(feature = "online")]
mod real {
    use super::DbnEvent;
    use crate::sys::{cstr, from_cstr};
    use std::ffi::{c_char, c_int};

    #[repr(C)]
    struct dbn_event {
        kind: c_int,
        id: c_int,
        a: c_int,
        s1: *mut c_char,
        s2: *mut c_char,
        data: *mut u8,
        len: c_int,
        next: *mut dbn_event,
    }

    unsafe extern "C" {
        fn dbn_init(pem: *const c_char, len: c_int) -> c_int;
        fn dbn_poll() -> *mut dbn_event;
        fn dbn_event_free(e: *mut dbn_event);
        fn dbn_pc_create(ice: *const *const c_char, n: c_int) -> c_int;
        fn dbn_dc_create(pc: c_int, label: *const c_char) -> c_int;
        fn dbn_ws_open(url: *const c_char) -> c_int;
        fn dbn_ws_send(id: c_int, text: *const c_char, len: c_int);
        fn dbn_ws_close(id: c_int);
        fn dbn_https_post(url: *const c_char, body: *const c_char) -> c_int;

        fn rtcSetRemoteDescription(pc: c_int, sdp: *const c_char, typ: *const c_char) -> c_int;
        fn rtcAddRemoteCandidate(pc: c_int, cand: *const c_char, mid: *const c_char) -> c_int;
        fn rtcSendMessage(id: c_int, data: *const c_char, size: c_int) -> c_int;
        fn rtcGetBufferedAmount(id: c_int) -> c_int;
        fn rtcSetBufferedAmountLowThreshold(id: c_int, amount: c_int) -> c_int;
        fn rtcIsOpen(id: c_int) -> bool;
        fn rtcClose(id: c_int) -> c_int;
        fn rtcDelete(id: c_int) -> c_int;
        fn rtcClosePeerConnection(pc: c_int) -> c_int;
        fn rtcDeletePeerConnection(pc: c_int) -> c_int;
    }

    pub mod api {
        use super::*;

        /// `pem` must be the roots' text; the shim parses `len + 1` bytes
        /// (the text and its NUL), so `len` is at most `pem.len()`.
        pub fn dbn_init(pem: &str, len: i32) -> i32 {
            let c = cstr(pem);
            assert!(len >= 0 && len as usize <= c.as_bytes().len());
            // SAFETY: `c` is NUL-terminated and holds at least len + 1 bytes;
            // the shim copies what it parses.
            unsafe { super::dbn_init(c.as_ptr(), len) }
        }

        pub fn dbn_poll() -> Option<DbnEvent> {
            // SAFETY: the shim hands over a heap event (or NULL) that only
            // this thread now holds; it is read here and freed once.
            unsafe {
                let e = super::dbn_poll();
                if e.is_null() {
                    return None;
                }
                let r = &*e;
                let data = if !r.data.is_null() && r.len > 0 {
                    std::slice::from_raw_parts(r.data, r.len as usize).to_vec()
                } else {
                    Vec::new()
                };
                let out = DbnEvent {
                    kind: r.kind,
                    id: r.id,
                    a: r.a,
                    s1: if r.s1.is_null() { None } else { Some(from_cstr(r.s1)) },
                    s2: if r.s2.is_null() { None } else { Some(from_cstr(r.s2)) },
                    data,
                };
                super::dbn_event_free(e);
                Some(out)
            }
        }

        /// `ice`: the ICE server URLs (`n` of them); C gets NULL when empty.
        pub fn dbn_pc_create(ice: &[&str], n: i32) -> i32 {
            assert!(n >= 0 && n as usize <= ice.len());
            let owned: Vec<_> = ice[..n as usize].iter().map(|s| cstr(s)).collect();
            let ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
            let p = if ptrs.len() > 0 { ptrs.as_ptr() } else { std::ptr::null() };
            // SAFETY: `n` valid C strings, alive for the call; libdatachannel
            // copies the configuration.
            unsafe { super::dbn_pc_create(p, n) }
        }

        pub fn dbn_dc_create(pc: i32, label: &str) -> i32 {
            let c = cstr(label);
            // SAFETY: a C string alive for the call.
            unsafe { super::dbn_dc_create(pc, c.as_ptr()) }
        }

        pub fn dbn_ws_open(url: &str) -> i32 {
            let c = cstr(url);
            // SAFETY: a C string alive for the call; the shim copies it.
            unsafe { super::dbn_ws_open(c.as_ptr()) }
        }

        /// The shim copies `len` bytes of `text`.
        pub fn dbn_ws_send(id: i32, text: &str, len: i32) {
            assert!(len >= 0 && len as usize <= text.len());
            // SAFETY: `len` readable bytes, alive for the call.
            unsafe { super::dbn_ws_send(id, text.as_ptr() as *const c_char, len) }
        }

        pub fn dbn_ws_close(id: i32) {
            // SAFETY: plain value call.
            unsafe { super::dbn_ws_close(id) }
        }

        pub fn dbn_https_post(url: &str, body: &str) -> i32 {
            let u = cstr(url);
            let b = cstr(body);
            // SAFETY: C strings alive for the call; the shim copies both.
            unsafe { super::dbn_https_post(u.as_ptr(), b.as_ptr()) }
        }

        pub fn rtcSetRemoteDescription(pc: i32, sdp: &str, typ: &str) -> i32 {
            let s = cstr(sdp);
            let t = cstr(typ);
            // SAFETY: C strings alive for the call.
            unsafe { super::rtcSetRemoteDescription(pc, s.as_ptr(), t.as_ptr()) }
        }

        pub fn rtcAddRemoteCandidate(pc: i32, cand: &str, mid: &str) -> i32 {
            let c = cstr(cand);
            let m = cstr(mid);
            // SAFETY: C strings alive for the call.
            unsafe { super::rtcAddRemoteCandidate(pc, c.as_ptr(), m.as_ptr()) }
        }

        /// `size` bytes of `data` as one binary message (NULL when empty).
        pub fn rtcSendMessage(id: i32, data: &[u8], size: i32) -> i32 {
            assert!(size >= 0 && size as usize <= data.len());
            let p = if data.len() > 0 { data.as_ptr() as *const c_char } else { std::ptr::null() };
            // SAFETY: `size` readable bytes, alive for the call; copied.
            unsafe { super::rtcSendMessage(id, p, size) }
        }

        pub fn rtcGetBufferedAmount(id: i32) -> i32 {
            // SAFETY: plain value call.
            unsafe { super::rtcGetBufferedAmount(id) }
        }

        pub fn rtcSetBufferedAmountLowThreshold(id: i32, amount: i32) -> i32 {
            // SAFETY: plain value call.
            unsafe { super::rtcSetBufferedAmountLowThreshold(id, amount) }
        }

        pub fn rtcIsOpen(id: i32) -> bool {
            // SAFETY: plain value call.
            unsafe { super::rtcIsOpen(id) }
        }

        pub fn rtcClose(id: i32) -> i32 {
            // SAFETY: plain value call.
            unsafe { super::rtcClose(id) }
        }

        pub fn rtcDelete(id: i32) -> i32 {
            // SAFETY: plain value call.
            unsafe { super::rtcDelete(id) }
        }

        pub fn rtcClosePeerConnection(pc: i32) -> i32 {
            // SAFETY: plain value call (blocks until callbacks in flight end).
            unsafe { super::rtcClosePeerConnection(pc) }
        }

        pub fn rtcDeletePeerConnection(pc: i32) -> i32 {
            // SAFETY: plain value call.
            unsafe { super::rtcDeletePeerConnection(pc) }
        }
    }
}

#[cfg(feature = "online")]
pub use real::api::*;

#[cfg(not(feature = "online"))]
mod stub {
    use super::DbnEvent;
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    // rtc_shim.c's EV_* the stub posts
    const EV_WS_CLOSED: i32 = 11;
    const EV_HTTP_DONE: i32 = 13;
    // libdatachannel's RTC_ERR_INVALID
    const RTC_ERR_INVALID: i32 = -1;

    thread_local! {
        static INITED: Cell<bool> = const { Cell::new(false) };
        static NEXT_WS_ID: Cell<i32> = const { Cell::new(1) };
        static QUEUE: RefCell<VecDeque<DbnEvent>> = const { RefCell::new(VecDeque::new()) };
    }

    fn push(kind: i32, id: i32, a: i32) {
        QUEUE.with_borrow_mut(|q| q.push_back(DbnEvent { kind, id, a, ..Default::default() }));
    }

    /// rtc_shim.c's parse_url: whether conn_new would take `url`.
    fn parse_url(url: &str) -> bool {
        let (p, port) = if let Some(p) = url.strip_prefix("wss://") {
            (p, "443")
        } else if let Some(p) = url.strip_prefix("https://") {
            (p, "443")
        } else if let Some(p) = url.strip_prefix("ws://") {
            (p, "80")
        } else if let Some(p) = url.strip_prefix("http://") {
            (p, "80")
        } else {
            return false;
        };
        let _ = port;
        let p = p.as_bytes();
        let slash = p.iter().position(|&c| c == b'/');
        let end = slash.unwrap_or(p.len());
        let colon = p[..end].iter().position(|&c| c == b':');
        let hend = colon.unwrap_or(end);
        if hend == 0 || hend >= 256 {
            return false;
        }
        if let Some(c) = colon {
            let n = end - c - 1;
            if n == 0 || n >= 8 {
                return false;
            }
        }
        let path_len = match slash {
            Some(s) => p.len() - s,
            None => 1,
        };
        path_len < 512
    }

    fn conn_new(url: &str) -> i32 {
        if !parse_url(url) {
            return -1;
        }
        let id = NEXT_WS_ID.get();
        NEXT_WS_ID.set(id + 1);
        id
    }

    pub fn dbn_init(_pem: &str, _len: i32) -> i32 {
        INITED.set(true);
        0
    }

    pub fn dbn_poll() -> Option<DbnEvent> {
        if !INITED.get() {
            return None;
        }
        QUEUE.with_borrow_mut(|q| q.pop_front())
    }

    pub fn dbn_pc_create(_ice: &[&str], _n: i32) -> i32 {
        -1
    }

    pub fn dbn_dc_create(_pc: i32, _label: &str) -> i32 {
        -1
    }

    /// Dials nothing: the socket closes without having opened.
    pub fn dbn_ws_open(url: &str) -> i32 {
        if !INITED.get() {
            return -1;
        }
        let id = conn_new(url);
        if id < 0 {
            return -1;
        }
        push(EV_WS_CLOSED, id, 0);
        id
    }

    pub fn dbn_ws_send(_id: i32, _text: &str, _len: i32) {}

    /// Our own close: no more events for it.
    pub fn dbn_ws_close(id: i32) {
        QUEUE.with_borrow_mut(|q| q.retain(|e| !(e.id == id && e.kind == EV_WS_CLOSED)));
    }

    /// Posts nothing: done with status 0 (failed).
    pub fn dbn_https_post(url: &str, _body: &str) -> i32 {
        if !INITED.get() {
            return -1;
        }
        let id = conn_new(url);
        if id < 0 {
            return -1;
        }
        push(EV_HTTP_DONE, id, 0);
        id
    }

    pub fn rtcSetRemoteDescription(_pc: i32, _sdp: &str, _typ: &str) -> i32 {
        RTC_ERR_INVALID
    }

    pub fn rtcAddRemoteCandidate(_pc: i32, _cand: &str, _mid: &str) -> i32 {
        RTC_ERR_INVALID
    }

    pub fn rtcSendMessage(_id: i32, _data: &[u8], _size: i32) -> i32 {
        RTC_ERR_INVALID
    }

    pub fn rtcGetBufferedAmount(_id: i32) -> i32 {
        RTC_ERR_INVALID
    }

    pub fn rtcSetBufferedAmountLowThreshold(_id: i32, _amount: i32) -> i32 {
        RTC_ERR_INVALID
    }

    pub fn rtcIsOpen(_id: i32) -> bool {
        false
    }

    pub fn rtcClose(_id: i32) -> i32 {
        RTC_ERR_INVALID
    }

    pub fn rtcDelete(_id: i32) -> i32 {
        RTC_ERR_INVALID
    }

    pub fn rtcClosePeerConnection(_pc: i32) -> i32 {
        RTC_ERR_INVALID
    }

    pub fn rtcDeletePeerConnection(_pc: i32) -> i32 {
        RTC_ERR_INVALID
    }
}

#[cfg(not(feature = "online"))]
pub use stub::*;
