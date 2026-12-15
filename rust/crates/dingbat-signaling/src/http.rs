//! The request that opens every connection, and the plain-HTTP endpoints.
//!
//! Anything that is not a WebSocket upgrade gets the health line, except
//! POST /bye (a goodbye note) and /oauth (the Drive token broker); see
//! web/signaling/server.js's comments for both.

use crate::config::Config;
use crate::conn::Conn;
use crate::hub::{get_str, MAX_NOTES_PER_WINDOW, MAX_OAUTH_PER_WINDOW};
use crate::oauth;
use serde_json::Value;
use std::time::Instant;

/// A head longer than this (with no end in sight) is refused.
pub const MAX_HEAD: usize = 8192;
/// /bye and /oauth bodies: a code or a token, well under this.
const MAX_BODY: i64 = 16 * 1024;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Request {
    pub method: Vec<u8>,
    /// Without its query.
    pub path: Vec<u8>,
    pub ws_key: Vec<u8>,
    pub origin: Vec<u8>,
    pub forwarded_for: Vec<u8>,
    /// -1 when present but not a number.
    pub content_length: i64,
    pub upgrade: bool,
}

/// Parses the head (everything before the blank line). Repeated headers:
/// the last one counts.
pub fn parse(head: &[u8]) -> Request {
    let is_eol = |b: &u8| *b == b'\r' || *b == b'\n';
    let request_line = head.split(is_eol).next().unwrap_or_default();
    let mut words = request_line.split(u8::is_ascii_whitespace).filter(|w| !w.is_empty());
    let method = words.next().unwrap_or_default().to_vec();
    let mut path = words.next().unwrap_or(b"/").to_vec();
    if let Some(q) = path.iter().position(|&b| b == b'?') {
        path.truncate(q);
    }
    let mut r = Request { method, path, ..Default::default() };
    for line in head.split(is_eol) {
        let Some(colon) = line.iter().position(|&b| b == b':') else { continue };
        let name = line[..colon].trim_ascii().to_ascii_lowercase();
        let value = line[colon + 1..].trim_ascii();
        match &name[..] {
            b"sec-websocket-key" => r.ws_key = value.to_vec(),
            b"origin" => r.origin = value.to_vec(),
            b"x-forwarded-for" => r.forwarded_for = value.to_vec(),
            b"content-length" => {
                r.content_length = std::str::from_utf8(value).ok().and_then(|v| v.parse().ok()).unwrap_or(-1)
            }
            b"upgrade" if value.to_ascii_lowercase().windows(9).any(|w| w == b"websocket") => r.upgrade = true,
            _ => {}
        }
    }
    r
}

pub enum Route {
    OAuth,
    Bye,
    Health,
    /// An upgrade from an Origin not on the list (CSWSH; a missing Origin
    /// is allowed, so non-browser clients work).
    Forbidden,
    Upgrade,
}

pub fn route(r: &Request, cfg: &Config) -> Route {
    if !r.upgrade && (r.path == b"/oauth" || r.path.starts_with(b"/oauth/")) {
        Route::OAuth
    } else if !r.upgrade && r.path == b"/bye" {
        Route::Bye
    } else if r.ws_key.is_empty() || !r.upgrade {
        Route::Health
    } else if !r.origin.is_empty() && !cfg.origin_allowed(&r.origin) {
        Route::Forbidden
    } else {
        Route::Upgrade
    }
}

pub fn health(rooms: Option<usize>) -> Vec<u8> {
    let body = match rooms {
        Some(n) => format!("dingbat signaling server: {n} live room(s). Connect via WebSocket.\n"),
        None => "dingbat signaling server. Connect via WebSocket.\n".to_string(),
    };
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

pub const FORBIDDEN: &[u8] = b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

pub fn switching_protocols(ws_key: &[u8]) -> Vec<u8> {
    format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        crate::frame::accept_key(ws_key)
    )
    .into_bytes()
}

/// A JSON reply to /bye or /oauth, with CORS for an allowed Origin.
pub fn json_reply(cfg: &Config, status: &str, body: &str, origin: &[u8], extra: &str) -> Vec<u8> {
    let mut out =
        format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nCache-Control: no-store\r\n{extra}").into_bytes();
    if !origin.is_empty() && cfg.origin_allowed(origin) {
        out.extend_from_slice(b"Access-Control-Allow-Origin: ");
        out.extend_from_slice(origin);
        out.extend_from_slice(b"\r\nVary: Origin\r\n");
    }
    out.extend_from_slice(format!("Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
    out
}

const PREFLIGHT_TAIL: &str = "Access-Control-Allow-Headers: Content-Type\r\nAccess-Control-Max-Age: 86400\r\n";

/// The JSON object in a body, if it is one.
fn object(body: &[u8]) -> Option<Value> {
    serde_json::from_slice::<Value>(body).ok().filter(Value::is_object)
}

/// POST /bye. The body is JSON whatever its Content-Type: a beacon sends
/// text/plain, which needs no preflight. None: the client left mid-body.
pub async fn bye(conn: &mut Conn, r: &Request) -> Option<Vec<u8>> {
    let server = conn.server().clone();
    let cfg = &server.config;
    let reply = |status: &str, body: &str, origin: &[u8], extra: &str| Some(json_reply(cfg, status, body, origin, extra));
    if !r.origin.is_empty() && !cfg.origin_allowed(&r.origin) {
        return reply("403 Forbidden", r#"{"error":"origin"}"#, b"", "");
    }
    if r.method == b"OPTIONS" {
        let extra = format!("Access-Control-Allow-Methods: POST\r\n{PREFLIGHT_TAIL}");
        return reply("204 No Content", "", &r.origin, &extra);
    }
    if r.method != b"POST" {
        return reply("404 Not Found", r#"{"error":"not_found"}"#, &r.origin, "");
    }
    let key = conn.client_key(r);
    if server.hub.borrow_mut().count_note(&key, Instant::now()) > MAX_NOTES_PER_WINDOW {
        return reply("429 Too Many Requests", r#"{"error":"rate"}"#, &r.origin, "");
    }
    if !(0..=MAX_BODY).contains(&r.content_length) {
        return reply("413 Payload Too Large", r#"{"error":"size"}"#, &r.origin, "");
    }
    let body = conn.read_body(r.content_length as usize).await?;
    let kept = object(&body).is_some_and(|j| {
        let mut hub = server.hub.borrow_mut();
        hub.leave_note(get_str(&j, "code"), get_str(&j, "id"), get_str(&j, "why"), Instant::now())
    });
    Some(if kept {
        json_reply(cfg, "204 No Content", "", &r.origin, "")
    } else {
        json_reply(cfg, "400 Bad Request", r#"{"error":"bad_request"}"#, &r.origin, "")
    })
}

/// GET /oauth, POST /oauth/exchange and /oauth/refresh: the Drive token
/// broker. None: the client left mid-body.
pub async fn oauth(conn: &mut Conn, r: &Request) -> Option<Vec<u8>> {
    let server = conn.server().clone();
    let cfg = &server.config;
    let reply = |status: &str, body: &str| Some(json_reply(cfg, status, body, &r.origin, ""));
    if !r.origin.is_empty() && !cfg.origin_allowed(&r.origin) {
        return Some(json_reply(cfg, "403 Forbidden", r#"{"error":"origin"}"#, b"", ""));
    }
    let Some(google) = &cfg.oauth else { return reply("404 Not Found", r#"{"error":"oauth_disabled"}"#) };
    if r.method == b"OPTIONS" {
        let extra = format!("Access-Control-Allow-Methods: GET, POST\r\n{PREFLIGHT_TAIL}");
        return Some(json_reply(cfg, "204 No Content", "", &r.origin, &extra));
    }
    if r.method == b"GET" && r.path == b"/oauth" {
        return reply("200 OK", r#"{"oauth":true}"#);
    }
    if r.method != b"POST" || !(r.path == b"/oauth/exchange" || r.path == b"/oauth/refresh") {
        return reply("404 Not Found", r#"{"error":"not_found"}"#);
    }
    let key = conn.client_key(r);
    if server.hub.borrow_mut().count_oauth(&key, Instant::now()) > MAX_OAUTH_PER_WINDOW {
        return reply("429 Too Many Requests", r#"{"error":"rate"}"#);
    }
    if !(0..=MAX_BODY).contains(&r.content_length) {
        return reply("413 Payload Too Large", r#"{"error":"size"}"#);
    }
    let body = conn.read_body(r.content_length as usize).await?;
    let Some(j) = object(&body) else { return reply("400 Bad Request", r#"{"error":"bad_request"}"#) };
    let (status, body) = if r.path == b"/oauth/refresh" {
        let token = get_str(&j, "refresh_token");
        if token.is_empty() {
            return reply("400 Bad Request", r#"{"error":"bad_request"}"#);
        }
        oauth::refresh(google, token).await
    } else {
        let (code, redirect) = (get_str(&j, "code"), get_str(&j, "redirect_uri"));
        // Google checks the redirect URI against its own list too; this keeps
        // a foreign page from using the broker for its own redirect.
        let redirect_ok = !redirect.is_empty()
            && (cfg.allowed_origins.is_empty()
                || cfg.allowed_origins.iter().any(|o| {
                    let r = redirect.as_bytes().to_ascii_lowercase();
                    r.starts_with(o) && r.get(o.len()) == Some(&b'/')
                }));
        if code.is_empty() || !redirect_ok {
            return reply("400 Bad Request", r#"{"error":"bad_request"}"#);
        }
        oauth::exchange(google, code, get_str(&j, "code_verifier"), redirect).await
    };
    reply(status, &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_an_upgrade() {
        let r = parse(
            b"GET /room?x=1 HTTP/1.1\r\nHost: a\r\nUpgrade: WebSocket\r\nSec-WebSocket-Key:  abc== \r\n\
              Origin: https://Dingbat.gg\r\nX-Forwarded-For: 1.1.1.1\r\nX-Forwarded-For: 2.2.2.2, 3.3.3.3",
        );
        assert_eq!(r.method, b"GET");
        assert_eq!(r.path, b"/room");
        assert_eq!(r.ws_key, b"abc==");
        assert_eq!(r.origin, b"https://Dingbat.gg");
        assert_eq!(r.forwarded_for, b"2.2.2.2, 3.3.3.3");
        assert!(r.upgrade);
        assert_eq!(r.content_length, 0);
    }

    #[test]
    fn odd_heads() {
        let r = parse(b"");
        assert_eq!((r.method.as_slice(), r.path.as_slice()), (&b""[..], &b"/"[..]));
        let r = parse(b"\r\nGET / HTTP/1.1");
        assert_eq!(r.method, b"");
        let r = parse(b"POST /bye HTTP/1.1\nContent-Length: 12x\rUpgrade: h2c");
        assert_eq!((r.content_length, r.upgrade), (-1, false));
        let r = parse(b"POST /bye HTTP/1.1\r\nContent-Length: +5");
        assert_eq!(r.content_length, 5);
    }

    #[test]
    fn health_lines() {
        assert!(health(None).ends_with(b"\r\n\r\ndingbat signaling server. Connect via WebSocket.\n"));
        let h = String::from_utf8(health(Some(3))).unwrap();
        assert!(h.contains("Content-Length: 65\r\n") && h.ends_with("3 live room(s). Connect via WebSocket.\n"));
    }
}
