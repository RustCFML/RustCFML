//! Shared support for the integration tests that spawn `rustcfml --serve`.
//!
//! Include it from a test file with `mod common;` (each file in `tests/` is its
//! own binary, so a helper a given file does not call is dead code there).
//!
//! # Why the port comes from the server, not from the test
//!
//! The old pattern was `free_port()` (bind `:0`, read the port, drop the
//! listener) followed by `--port N`. Between the drop and the server's own bind
//! the port is free for anyone: two tests starting in parallel could be handed
//! the same port, one server then failed to bind, its test's readiness probe
//! succeeded against the OTHER test's server, and the test later saw
//! `ConnectionRefused`/`ConnectionReset` (or a wrong-config answer) as soon as
//! that other test killed its server. Per-file `Mutex`es and bind-retry loops
//! papered over it in a few files and not in others.
//!
//! [`spawn_serve`] starts the server on `--port 0`, so the kernel picks the port
//! at the moment of the bind, and reads the real port back from the
//! `running on http://HOST:PORT` banner the server prints on stdout only after
//! its listener exists. There is no window in which the port is unowned.
//!
//! # When it cannot be used
//!
//! Only when the test needs a port number *before* the server exists: a port
//! that goes into a config file read at startup, a peer's address handed to a
//! second process, or an assertion about a specific port that nothing is
//! listening on. Use [`reserve_port`] there. It is a mitigation, not a fix:
//! the reservation holds the listener until [`PortReservation::release`], which
//! the caller should call immediately before spawning, but the port is still
//! unowned between that release and the child's bind. The window is
//! microseconds rather than the test's whole setup, and is the same one the
//! old `free_port()` had.
//!
//! The banner is printed by the TCP bind site only; a `--socket` (Unix domain
//! socket) server prints a different line and has no port, so it is not for
//! this helper.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long to wait for the ready banner. A debug build under a fully parallel
/// `cargo test --workspace` can take well over 5 s to reach its bind.
const BANNER_TIMEOUT: Duration = Duration::from_secs(120);

/// A running `rustcfml --serve`, killed and reaped when dropped.
pub struct ServerProc {
    /// The child. `stdout` has been taken and is drained by a background thread;
    /// `stderr` is whatever the `configure` closure asked for (inherited unless
    /// it said otherwise) and, if piped, is the caller's to take and read.
    pub child: Child,
    /// The port the server actually bound.
    pub port: u16,
}

impl ServerProc {
    /// Kill and reap the child. Idempotent; also what `Drop` does.
    pub fn shutdown(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Block until the server answers a full HTTP request (not merely accepts a
    /// connection), which forces the application through its first boot. Panics
    /// with the exit status if the server dies first, or after 30 s.
    pub fn wait_serving(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                panic!("rustcfml --serve exited ({status}) before answering HTTP on port {}", self.port);
            }
            if serves_http(self.port) {
                return;
            }
            if Instant::now() >= deadline {
                panic!("rustcfml --serve never answered HTTP on port {} within 30s", self.port);
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

impl Drop for ServerProc {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Why [`try_spawn_serve`] did not produce a server.
#[derive(Debug)]
pub enum StartFailure {
    /// The process exited (or closed stdout) before printing the banner.
    Exited { status: Option<ExitStatus>, output: String },
    /// No banner within the timeout; the child has been killed.
    TimedOut { output: String },
}

impl std::fmt::Display for StartFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartFailure::Exited { status, output } => write!(
                f,
                "rustcfml --serve exited before printing its ready banner (status: {status:?}); stdout so far:\n{output}"
            ),
            StartFailure::TimedOut { output } => write!(
                f,
                "rustcfml --serve printed no ready banner within {BANNER_TIMEOUT:?}; stdout so far:\n{output}"
            ),
        }
    }
}

/// `rustcfml --serve <root> --port 0 ...`, returning once the server has bound
/// its listener. `configure` adds the test's own arguments, environment, cwd,
/// stdin and stderr disposition; stdout is always piped (the helper owns it).
/// Do not pass `--port`. Panics, naming the exit status, if the server dies
/// before the banner.
pub fn spawn_serve(root: impl AsRef<Path>, configure: impl FnOnce(&mut Command)) -> ServerProc {
    try_spawn_serve(root, configure).unwrap_or_else(|e| panic!("{e}"))
}

/// As [`spawn_serve`], but reports a server that never came up instead of
/// panicking, for tests that expect a start failure.
pub fn try_spawn_serve(
    root: impl AsRef<Path>,
    configure: impl FnOnce(&mut Command),
) -> Result<ServerProc, StartFailure> {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustcfml"));
    cmd.arg("--serve").arg(root.as_ref()).arg("--port").arg("0");
    configure(&mut cmd);
    cmd.stdout(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn rustcfml --serve");
    let stdout = child.stdout.take().expect("stdout piped");

    // One thread owns stdout for the child's whole life: it reports the port
    // when the banner goes by, then keeps draining so the server can never block
    // on a full pipe. Lines seen before the banner are kept for the failure message.
    let (tx, rx) = mpsc::channel::<Result<u16, String>>();
    std::thread::spawn(move || {
        let mut seen = String::new();
        let mut lines = BufReader::new(stdout).lines();
        for line in lines.by_ref().map_while(Result::ok) {
            if let Some(port) = banner_port(&line) {
                let _ = tx.send(Ok(port));
                lines.for_each(drop);
                return;
            }
            seen.push_str(&line);
            seen.push('\n');
        }
        let _ = tx.send(Err(seen));
    });

    match rx.recv_timeout(BANNER_TIMEOUT) {
        Ok(Ok(port)) => Ok(ServerProc { child, port }),
        Ok(Err(output)) => {
            let status = child.wait().ok();
            Err(StartFailure::Exited { status, output })
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(StartFailure::TimedOut { output: String::new() })
        }
    }
}

/// The port in `RustCFML server vX running on http://HOST:PORT (mode)`.
fn banner_port(line: &str) -> Option<u16> {
    let addr = line.split("running on http://").nth(1)?;
    addr.split_whitespace().next()?.rsplit(':').next()?.parse::<u16>().ok()
}

/// A port held open until [`release`](PortReservation::release).
/// See the module docs for what this does and does not protect against.
pub struct PortReservation {
    listener: TcpListener,
    port: u16,
}

impl PortReservation {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Give the port up and return it. Call immediately before spawning the
    /// process that will bind it.
    pub fn release(self) -> u16 {
        drop(self.listener);
        self.port
    }
}

/// Reserve a loopback port the test must know before the server exists.
/// Prefer [`spawn_serve`]; see the module docs for the residual race.
pub fn reserve_port() -> PortReservation {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
    let port = listener.local_addr().expect("local_addr").port();
    PortReservation { listener, port }
}

/// Is the server actually SERVING, not merely bound? One full HTTP round trip
/// forces the application through boot.
pub fn serves_http(port: u16) -> bool {
    let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
    if s.write_all(b"GET / HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n").is_err() {
        return false;
    }
    let mut buf = [0u8; 12];
    let mut got = 0;
    while got < buf.len() {
        match s.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(_) => return false,
        }
    }
    buf[..got].starts_with(b"HTTP/")
}
