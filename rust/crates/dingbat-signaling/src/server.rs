//! The listener: accepts sockets while there is room for them, and the
//! state every connection shares.

use crate::config::Config;
use crate::conn;
use crate::client_ip::ClientKey;
use crate::hub::{Hub, MAX_CONNS, MAX_CONNS_PER_IP, RATE_WINDOW};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io;
use std::net::{SocketAddr, ToSocketAddrs};
use std::rc::Rc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::Notify;

/// Pause after an accept that failed for another reason (a peer that reset
/// before it was accepted), so a persistent failure is not a spin.
const ACCEPT_RETRY: Duration = Duration::from_millis(100);
/// Descriptors kept for everything but sockets: stdio, the listener, the
/// event loop, curl's pipes.
pub const SPARE_FDS: usize = 32;

pub struct Server {
    pub config: Config,
    pub hub: RefCell<Hub>,
    /// Sockets open, lingering ones included (the hub counts only live ones).
    open_sockets: Cell<usize>,
    socket_closed: Notify,
    /// Sockets this process may hold before accept would fail.
    socket_budget: usize,
    /// Open sockets per direct peer that is not the proxy: the hub counts a
    /// socket against its address only once it upgrades, so one that never
    /// sends a request would otherwise be free.
    direct_peers: RefCell<HashMap<ClientKey, u32>>,
}

/// One open socket, counted until both its halves are gone.
pub struct OpenSocket(Rc<Server>, Option<ClientKey>);

impl OpenSocket {
    fn new(server: &Rc<Server>, peer: Option<ClientKey>) -> OpenSocket {
        server.open_sockets.set(server.open_sockets.get() + 1);
        if let Some(k) = &peer {
            *server.direct_peers.borrow_mut().entry(k.clone()).or_insert(0) += 1;
        }
        OpenSocket(server.clone(), peer)
    }
}

impl Drop for OpenSocket {
    fn drop(&mut self) {
        self.0.open_sockets.set(self.0.open_sockets.get() - 1);
        if let Some(k) = &self.1 {
            let mut peers = self.0.direct_peers.borrow_mut();
            if let Some(n) = peers.get_mut(k) {
                *n -= 1;
                if *n == 0 {
                    peers.remove(k);
                }
            }
        }
        self.0.socket_closed.notify_one();
    }
}

impl Server {
    pub fn new(config: Config, socket_budget: usize) -> Rc<Server> {
        let hub = Hub::new(config.min_client, config.note_ttl);
        Rc::new(Server {
            config,
            hub: RefCell::new(hub),
            open_sockets: Cell::new(0),
            socket_closed: Notify::new(),
            socket_budget,
            direct_peers: RefCell::new(HashMap::new()),
        })
    }
}

/// SO_REUSEADDR, IPv4 only ("" is loopback: the proxy's side of the host),
/// the system's backlog.
pub fn bind(port: u16, addr: &str) -> io::Result<TcpListener> {
    let host = if addr.is_empty() { "127.0.0.1" } else { addr };
    let sa: SocketAddr = (host, port)
        .to_socket_addrs()?
        .find(SocketAddr::is_ipv4)
        .ok_or_else(|| io::Error::other(format!("address: {host} port: {port}")))?;
    let s = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, Some(socket2::Protocol::TCP))?;
    s.set_reuse_address(true)?;
    s.bind(&sa.into())?;
    #[cfg(unix)]
    s.listen(libc::SOMAXCONN)?;
    #[cfg(not(unix))]
    s.listen(i32::MAX)?;
    s.set_nonblocking(true)?;
    TcpListener::from_std(s.into())
}

fn out_of_descriptors(e: &io::Error) -> bool {
    #[cfg(unix)]
    return matches!(e.raw_os_error(), Some(libc::EMFILE | libc::ENFILE));
    #[cfg(not(unix))]
    return false;
}

pub async fn run(server: Rc<Server>, listener: TcpListener) {
    tokio::task::spawn_local(sweep(server.clone()));
    loop {
        // Out of descriptors, accept fails, and on macOS a failed accept also
        // drops the waiting connection: wait for one to close instead, and
        // the clients queued meanwhile are served then.
        while server.open_sockets.get() >= server.socket_budget {
            server.socket_closed.notified().await;
        }
        let (sock, addr) = match listener.accept().await {
            Ok(x) => x,
            Err(e) if out_of_descriptors(&e) => {
                let closed = server.socket_closed.notified();
                conn::race(closed, tokio::time::sleep(Duration::from_secs(1))).await;
                continue;
            }
            Err(_) => {
                tokio::time::sleep(ACCEPT_RETRY).await;
                continue;
            }
        };
        if server.hub.borrow().conn_count() >= MAX_CONNS {
            continue; // shed load rather than grow without bound
        }
        // A peer other than the proxy (a port bound past loopback) gets the
        // hub's per-address limit from its first byte.
        let peer = (!addr.ip().is_loopback()).then(|| ClientKey::from(addr.ip()));
        if peer.as_ref().is_some_and(|k| server.direct_peers.borrow().get(k).copied().unwrap_or(0) >= MAX_CONNS_PER_IP) {
            continue;
        }
        if sock.set_nodelay(true).is_err() {
            continue; // reset already
        }
        let socket = OpenSocket::new(&server, peer);
        tokio::task::spawn_local(conn::serve(server.clone(), sock, addr.ip(), socket));
    }
}

/// Forgets lapsed rate windows and notes now and then.
async fn sweep(server: Rc<Server>) {
    loop {
        tokio::time::sleep(RATE_WINDOW / 2).await;
        server.hub.borrow_mut().sweep(Instant::now());
    }
}
