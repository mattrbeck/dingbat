//! Signaling server for online link play; protocol twin of
//! web/signaling/server.js, whose comments document the wire protocol, the
//! goodbye notes, the limits and the Drive token broker.
//!
//!   dingbat-signaling [port]        # default 8790 (or $PORT)
//!
//! No TLS: a reverse proxy terminates wss:// and forwards plain ws://. The
//! request path is ignored, except /bye and /oauth (http.rs). SIGNAL_BIND is
//! the address to listen on (default 127.0.0.1, the proxy's side of the
//! host; 0.0.0.0 answers every network, without TLS).
//! With the token broker on, SIGNAL_ALLOWED_ORIGINS must name the site:
//! an empty list lets every page use it (and every Origin open a socket),
//! so the server will not start that way. The Drive token broker reaches Google through the system
//! curl (oauth.rs), so the binary stays TLS-free and statically linked.
//!
//! One thread, many connections: each is a reading task that owns it and a
//! writing task fed by a bounded outbox (`conn`), around one shared `Hub` of
//! rooms that only ever runs to completion between awaits. Deploying:
//! docs/dev/signaling-deploy.md.
#![deny(unsafe_code)]

mod client_ip;
mod config;
mod conn;
mod frame;
mod http;
mod hub;
mod oauth;
mod outbox;
mod server;
mod sys;

use config::Config;
use server::Server;

fn main() {
    let config = Config::from_env();
    if config.oauth.is_some() && config.allowed_origins.is_empty() {
        eprintln!("Error: the Drive token broker is on (GOOGLE_OAUTH_*) but SIGNAL_ALLOWED_ORIGINS is empty");
        std::process::exit(1);
    }
    let arg = std::env::args().nth(1).or_else(|| std::env::var("PORT").ok());
    let port: i64 = arg.and_then(|p| p.parse().ok()).unwrap_or(8790);
    let Ok(port) = u16::try_from(port) else {
        eprintln!("Error: unhandled exception: value out of range: {port} [RangeDefect]");
        std::process::exit(1);
    };
    // Every socket is a descriptor: room for all of them, lingering ones too.
    let fds = sys::raise_fd_limit(2 * hub::MAX_CONNS as u64 + server::SPARE_FDS as u64);
    let socket_budget = fds.map_or(usize::MAX, |n| (n as usize).saturating_sub(server::SPARE_FDS).max(1));

    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
    let local = tokio::task::LocalSet::new();
    local.block_on(&rt, async {
        let addr = std::env::var("SIGNAL_BIND").unwrap_or_default();
        let listener = match server::bind(port, &addr) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("Error: unhandled exception: {e} [OSError]");
                std::process::exit(1);
            }
        };
        println!("dingbat signaling server listening on ws://localhost:{port}");
        server::run(Server::new(config, socket_budget), listener).await;
    });
}
