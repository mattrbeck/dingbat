//! One accepted socket: its reading task (`serve`, which owns the
//! connection) and its writing task (`write_loop`, the only code that writes
//! to it).
//!
//! However either task ends (end of stream, a failed write, a deadline, a
//! panic), its drop guard tells the hub, which releases everything the
//! connection held and closes its outbox; that ends the other task.

use crate::client_ip::{client_key, ClientKey};
use crate::frame::{self, Decoder, TooBig};
use crate::http::{self, Request, Route, MAX_HEAD};
use crate::hub::ConnId;
use crate::outbox::{OutFrame, Outbox};
use crate::server::{OpenSocket, Server};
use std::future::{poll_fn, Future};
use std::io::{self, IoSlice};
use std::net::{IpAddr, Shutdown};
use std::pin::pin;
use std::rc::Rc;
use std::task::Poll;
use std::time::{Duration, Instant};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;

/// A socket that has not taken a seat in a room by then is dropped.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
/// A socket quiet this long is pinged, and again as long as it stays quiet.
const PING_INTERVAL: Duration = Duration::from_secs(30);
/// Nothing received (pongs count) for this long: the socket is dead.
const IDLE_TIMEOUT: Duration = Duration::from_secs(90);
/// Once a connection is closed, its last frames have this long to go out.
const LINGER: Duration = Duration::from_secs(10);
/// Read sizes: small while the request head arrives, as server.nim reads it.
const HEAD_READ: usize = 1024;
const READ: usize = 4096;

pub enum Either<A, B> {
    Left(A),
    Right(B),
}

/// Whichever of `a` and `b` finishes first (`a` when both are ready).
pub async fn race<A: Future, B: Future>(a: A, b: B) -> Either<A::Output, B::Output> {
    let (mut a, mut b) = (pin!(a), pin!(b));
    poll_fn(|cx| {
        if let Poll::Ready(x) = a.as_mut().poll(cx) {
            return Poll::Ready(Either::Left(x));
        }
        if let Poll::Ready(y) = b.as_mut().poll(cx) {
            return Poll::Ready(Either::Right(y));
        }
        Poll::Pending
    })
    .await
}

enum Wake {
    Readable,
    Deadline,
    /// Closed by the hub, or the socket failed.
    Gone,
}

pub struct Conn {
    server: Rc<Server>,
    id: ConnId,
    outbox: Rc<Outbox>,
    rd: OwnedReadHalf,
    direct: IpAddr,
    created: Instant,
    last_recv: Instant,
    /// Bytes read but not yet taken, before the WebSocket begins.
    input: Vec<u8>,
    _socket: Rc<OpenSocket>,
}

impl Drop for Conn {
    fn drop(&mut self) {
        end(&self.server, self.id);
    }
}

/// The hub's end of `id`; nothing if it has gone already.
fn end(server: &Server, id: ConnId) {
    // Never borrowed here otherwise: a borrow taken where a panic began
    // was released as it unwound.
    if let Ok(mut hub) = server.hub.try_borrow_mut() {
        hub.end(id, Instant::now());
    }
}

pub async fn serve(server: Rc<Server>, stream: TcpStream, direct: IpAddr, socket: OpenSocket) {
    let now = Instant::now();
    let outbox = Rc::new(Outbox::default());
    let id = server.hub.borrow_mut().register(outbox.clone());
    let socket = Rc::new(socket);
    let (rd, wr) = stream.into_split();
    tokio::task::spawn_local(write_loop(server.clone(), id, outbox.clone(), wr, socket.clone()));
    let mut conn =
        Conn { server, id, outbox, rd, direct, created: now, last_recv: now, input: Vec::new(), _socket: socket };
    conn.run().await;
}

impl Conn {
    pub fn server(&self) -> &Rc<Server> {
        &self.server
    }

    pub fn client_key(&self, r: &Request) -> ClientKey {
        client_key(self.direct, &r.forwarded_for)
    }

    async fn run(&mut self) {
        let deadline = self.created + HANDSHAKE_TIMEOUT;
        let Some(req) = self.read_head(deadline).await else { return };
        let reply = match http::route(&req, &self.server.config) {
            Route::Upgrade => return self.upgrade(req).await,
            Route::Forbidden => Some(http::FORBIDDEN.to_vec()),
            Route::Health => Some(http::health(self.server.config.stats.then(|| self.server.hub.borrow().room_count()))),
            // The whole exchange, Google's part included, is held to the deadline.
            Route::Bye => match race(http::bye(self, &req), sleep_until(deadline)).await {
                Either::Left(r) => r,
                Either::Right(()) => None,
            },
            Route::OAuth => match race(http::oauth(self, &req), sleep_until(deadline)).await {
                Either::Left(r) => r,
                Either::Right(()) => None,
            },
        };
        if let Some(r) = reply {
            self.outbox.push(OutFrame::raw(r));
        }
    }

    async fn upgrade(&mut self, req: Request) {
        self.outbox.push(OutFrame::raw(http::switching_protocols(&req.ws_key)));
        let key = self.client_key(&req);
        if self.server.hub.borrow_mut().admit(self.id, key, Instant::now()) {
            self.websocket().await;
        }
    }

    async fn wait(&self, deadline: Instant) -> Wake {
        match race(self.outbox.closed(), race(self.rd.readable(), sleep_until(deadline))).await {
            Either::Right(Either::Left(Ok(()))) => Wake::Readable,
            Either::Right(Either::Right(())) => Wake::Deadline,
            _ => Wake::Gone,
        }
    }

    /// Reads up to `max` more bytes into `input`. False at the end of the
    /// stream, on an error, at the deadline, or once closed.
    async fn fill(&mut self, max: usize, deadline: Instant) -> bool {
        loop {
            if !matches!(self.wait(deadline).await, Wake::Readable) {
                return false;
            }
            let mut chunk = [0u8; READ];
            match self.rd.try_read(&mut chunk[..max.min(READ)]) {
                Ok(0) => return false,
                Ok(n) => {
                    self.input.extend_from_slice(&chunk[..n]);
                    self.last_recv = Instant::now();
                    return true;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                Err(_) => return false,
            }
        }
    }

    async fn read_head(&mut self, deadline: Instant) -> Option<Request> {
        loop {
            if let Some(end) = self.input.windows(4).position(|w| w == b"\r\n\r\n") {
                let req = http::parse(&self.input[..end]);
                self.input.drain(..end + 4);
                return Some(req);
            }
            if self.input.len() > MAX_HEAD || !self.fill(HEAD_READ, deadline).await {
                return None;
            }
        }
    }

    /// The body that follows the head; None when the client left first.
    pub async fn read_body(&mut self, len: usize) -> Option<Vec<u8>> {
        while self.input.len() < len {
            if !self.fill(READ, Instant::now() + HANDSHAKE_TIMEOUT).await {
                return None;
            }
        }
        Some(self.input[..len].to_vec())
    }

    async fn websocket(&mut self) {
        let mut ws = WebSocket {
            decoder: Decoder::default(),
            message: Vec::new(),
            seated: false,
            next_ping: self.last_recv + PING_INTERVAL,
        };
        // Frames that came in with the request.
        let early = std::mem::take(&mut self.input);
        if !self.on_bytes(&mut ws, &early) {
            return;
        }
        drop(early);
        loop {
            let deadline = self.next_deadline(&ws);
            match self.wait(deadline).await {
                Wake::Gone => return,
                Wake::Deadline => {
                    if !self.on_deadline(&mut ws, Instant::now()) {
                        return;
                    }
                }
                Wake::Readable => {
                    let got = {
                        let mut chunk = [0u8; READ];
                        match self.rd.try_read(&mut chunk) {
                            Ok(0) => return,
                            Ok(n) => {
                                self.last_recv = Instant::now();
                                ws.next_ping = self.last_recv + PING_INTERVAL;
                                if !self.on_bytes(&mut ws, &chunk[..n]) {
                                    return;
                                }
                                true
                            }
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => false,
                            Err(_) => return,
                        }
                    };
                    if got {
                        // Let the writers just fed run before reading more:
                        // a peer's burst then drains into the kernel instead
                        // of piling up in an outbox.
                        tokio::task::yield_now().await;
                    }
                }
            }
        }
    }

    /// Handles every frame in `data`; false when the connection is over.
    fn on_bytes(&self, ws: &mut WebSocket, mut data: &[u8]) -> bool {
        loop {
            let f = match ws.decoder.read_frame(&mut data) {
                Ok(Some(f)) => f,
                Ok(None) => break,
                Err(TooBig) => return false,
            };
            let now = Instant::now();
            match f.opcode {
                frame::CLOSE => return false,
                frame::PING => self.server.hub.borrow_mut().send(self.id, OutFrame::ws(frame::PONG, f.payload), now),
                frame::PONG => {}
                frame::CONTINUATION => {
                    ws.message.reserve_exact(f.payload.len());
                    ws.message.extend_from_slice(&f.payload);
                }
                frame::TEXT | frame::BINARY => ws.message = f.payload,
                _ => return false,
            }
            if frame::is_data(f.opcode) && f.fin {
                let msg = std::mem::take(&mut ws.message);
                self.server.hub.borrow_mut().on_message(self.id, msg, now);
            }
            if self.outbox.is_closed() {
                return false;
            }
        }
        ws.seated = ws.seated || self.server.hub.borrow().has_seat(self.id);
        true
    }

    fn next_deadline(&self, ws: &WebSocket) -> Instant {
        let mut at = ws.next_ping;
        if !ws.seated {
            at = at.min(self.created + HANDSHAKE_TIMEOUT);
        }
        if let Some(t) = self.server.hub.borrow().waiting_until(self.id) {
            at = at.min(t);
        }
        at
    }

    /// The timers: false when the connection is over.
    fn on_deadline(&self, ws: &mut WebSocket, now: Instant) -> bool {
        let mut hub = self.server.hub.borrow_mut();
        if !ws.seated {
            ws.seated = hub.has_seat(self.id);
            if !ws.seated && now >= self.created + HANDSHAKE_TIMEOUT {
                return false;
            }
        }
        hub.expire_waiting(self.id, now);
        if now >= ws.next_ping {
            if now.duration_since(self.last_recv) >= IDLE_TIMEOUT {
                return false;
            }
            hub.send(self.id, OutFrame::ws(frame::PING, Vec::new()), now);
            ws.next_ping = (now + PING_INTERVAL).min(self.last_recv + IDLE_TIMEOUT);
        }
        !self.outbox.is_closed()
    }
}

struct WebSocket {
    decoder: Decoder,
    /// The message being assembled from fragments.
    message: Vec<u8>,
    /// Holds (or held) a seat in a room: the handshake deadline is met.
    seated: bool,
    next_ping: Instant,
}

fn sleep_until(t: Instant) -> tokio::time::Sleep {
    tokio::time::sleep_until(t.into())
}

/// Ends the connection in the hub when the writer stops, however it stops.
struct EndOnDrop(Rc<Server>, ConnId);

impl Drop for EndOnDrop {
    fn drop(&mut self) {
        end(&self.0, self.1);
    }
}

async fn write_loop(server: Rc<Server>, id: ConnId, outbox: Rc<Outbox>, wr: OwnedWriteHalf, socket: Rc<OpenSocket>) {
    let _end = EndOnDrop(server, id);
    while let Some(f) = outbox.next().await {
        let linger = async {
            outbox.closed().await;
            sleep_until(outbox.closed_at().expect("closed") + LINGER).await;
        };
        match race(write_frame(&wr, &f), linger).await {
            Either::Left(Ok(())) => outbox.written(),
            _ => break,
        }
    }
    let _ = socket2::SockRef::from(wr.as_ref()).shutdown(Shutdown::Both);
    drop(wr);
    drop(socket);
}

async fn write_frame(wr: &OwnedWriteHalf, f: &OutFrame) -> io::Result<()> {
    let (mut head, mut body) = (f.head(), &f.body[..]);
    while !head.is_empty() || !body.is_empty() {
        wr.writable().await?;
        match wr.try_write_vectored(&[IoSlice::new(head), IoSlice::new(body)]) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                let k = n.min(head.len());
                head = &head[k..];
                body = &body[n - k..];
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
