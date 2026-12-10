//! link_cable.nim's socket calls std and socket2 have no safe form for:
//! std/nativesockets' `selectRead`/`selectWrite` on one socket (poll on
//! Unix, select on Windows), and on Windows the exception-set select and
//! SO_EXCLUSIVEADDRUSE. Owner: bucket D4.
#![allow(dead_code)]

use std::io;

/// std/net's `listen(backlog = SOMAXCONN)`.
#[cfg(unix)]
pub const SOMAXCONN: i32 = libc::SOMAXCONN;
#[cfg(windows)]
pub const SOMAXCONN: i32 = 0x7fffffff;

#[cfg(unix)]
pub use std::os::fd::AsRawFd as AsNetFd;
#[cfg(windows)]
pub use std::os::windows::io::AsRawSocket as AsNetFd;

#[cfg(unix)]
fn poll_one<S: AsNetFd>(s: &S, events: i16, timeout_ms: i32) -> i32 {
    let mut pfd = libc::pollfd { fd: s.as_raw_fd(), events, revents: 0 };
    // SAFETY: one pollfd on the stack, valid for the call; the fd belongs to
    // a socket the caller holds open.
    let r = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
    if r < 0 {
        return -1;
    }
    // select() counts a socket with an error or hang-up as ready too.
    if pfd.revents != 0 { 1 } else { 0 }
}

/// `selectRead(@[fd], timeout_ms)`: 1 when readable (or an accept is
/// pending), 0 when not within the timeout, -1 on error.
#[cfg(unix)]
pub fn select_read<S: AsNetFd>(s: &S, timeout_ms: i32) -> i32 {
    poll_one(s, libc::POLLIN, timeout_ms)
}

/// `selectWrite(@[fd], timeout_ms)`: 1 when writable (a non-blocking
/// connect has finished, either way), 0 when not, -1 on error.
#[cfg(unix)]
pub fn select_write<S: AsNetFd>(s: &S, timeout_ms: i32) -> i32 {
    poll_one(s, libc::POLLOUT, timeout_ms)
}

/// std/net's `timeoutWrite` (connect with a timeout): poll for
/// POLLOUT|POLLWRBAND; 1 when ready.
#[cfg(unix)]
pub fn timeout_write<S: AsNetFd>(s: &S, timeout_ms: i32) -> i32 {
    poll_one(s, libc::POLLOUT | libc::POLLWRBAND, timeout_ms)
}

/// A non-blocking connect's "started" result: EINPROGRESS or EINTR
/// (Windows: WSAEWOULDBLOCK), which std/net's connectAsync counts as success.
pub fn connect_in_progress(e: &io::Error) -> bool {
    #[cfg(unix)]
    {
        matches!(e.raw_os_error(), Some(c) if c == libc::EINPROGRESS || c == libc::EINTR)
    }
    #[cfg(windows)]
    {
        e.raw_os_error() == Some(WSAEWOULDBLOCK)
    }
}

#[cfg(windows)]
const WSAEWOULDBLOCK: i32 = 10035;

#[cfg(windows)]
mod win {
    #[repr(C)]
    pub struct FdSet {
        pub fd_count: u32,
        pub fd_array: [usize; 64],
    }
    #[repr(C)]
    pub struct Timeval {
        pub tv_sec: i32,
        pub tv_usec: i32,
    }
    pub const SOL_SOCKET: i32 = 0xffff;
    pub const SO_REUSEADDR: i32 = 4;
    pub const SO_EXCLUSIVEADDRUSE: i32 = !SO_REUSEADDR;
    #[link(name = "ws2_32")]
    unsafe extern "system" {
        pub fn select(
            nfds: i32,
            readfds: *mut FdSet,
            writefds: *mut FdSet,
            exceptfds: *mut FdSet,
            timeout: *const Timeval,
        ) -> i32;
        pub fn setsockopt(s: usize, level: i32, optname: i32, optval: *const i8, optlen: i32) -> i32;
    }
}

#[cfg(windows)]
fn select_one<S: AsNetFd>(s: &S, which: usize, timeout_ms: i32) -> i32 {
    let mut set = win::FdSet { fd_count: 1, fd_array: [0; 64] };
    set.fd_array[0] = s.as_raw_socket() as usize;
    let tv = win::Timeval { tv_sec: timeout_ms / 1000, tv_usec: (timeout_ms % 1000) * 1000 };
    let p: *mut win::FdSet = &mut set;
    let n = std::ptr::null_mut();
    let tvp = if timeout_ms < 0 { std::ptr::null() } else { &tv as *const win::Timeval };
    // SAFETY: one fd_set and one timeval on the stack, valid for the call.
    unsafe {
        match which {
            0 => win::select(0, p, n, n, tvp),
            1 => win::select(0, n, p, n, tvp),
            _ => win::select(0, n, n, p, tvp),
        }
    }
}

#[cfg(windows)]
pub fn select_read<S: AsNetFd>(s: &S, timeout_ms: i32) -> i32 {
    select_one(s, 0, timeout_ms)
}

#[cfg(windows)]
pub fn select_write<S: AsNetFd>(s: &S, timeout_ms: i32) -> i32 {
    select_one(s, 1, timeout_ms)
}

#[cfg(windows)]
pub fn timeout_write<S: AsNetFd>(s: &S, timeout_ms: i32) -> i32 {
    select_one(s, 1, timeout_ms)
}

/// Windows reports a failed connect in the exception set (link_cable's
/// connect_state): 1 when the socket is in it.
#[cfg(windows)]
pub fn select_except<S: AsNetFd>(s: &S, timeout_ms: i32) -> i32 {
    select_one(s, 2, timeout_ms)
}

/// `setSockOptInt(fd, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, 1)`.
#[cfg(windows)]
pub fn set_exclusive_addr_use<S: AsNetFd>(s: &S) -> io::Result<()> {
    let one: i32 = 1;
    // SAFETY: a 4-byte option value on the stack, valid for the call.
    let r = unsafe {
        win::setsockopt(
            s.as_raw_socket() as usize,
            win::SOL_SOCKET,
            win::SO_EXCLUSIVEADDRUSE,
            &one as *const i32 as *const i8,
            4,
        )
    };
    if r != 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}
