//! Lone-surrogate markers are an internal encoding: every path that sends output
//! to a client (cfflush, the inline 500 page, the CLI) must turn them into `?`,
//! not leak the private-use bytes.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::Duration;

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/lossy_output")
}

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Held from picking a port until the server accepts on it: free ports are
/// found by binding :0 and releasing, so two tests starting at once could be
/// handed the same port (one server fails to bind and its requests go nowhere).
static START: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn start() -> (Server, u16) {
    let _serialised = START.lock().unwrap_or_else(|e| e.into_inner());
    // The port is free when picked but another test binary can take it before
    // the server binds. Then our server exits ("address in use") while the
    // readiness probe may already have reached the OTHER listener, so after the
    // probe check the child is still alive, and pick another port if not.
    for _attempt in 0..5 {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut child = Command::new(env!("CARGO_BIN_EXE_rustcfml"))
            .arg("--serve")
            .arg(fixtures_dir())
            .arg("--port")
            .arg(port.to_string())
            .spawn()
            .expect("spawn rustcfml --serve");
        let mut ready = false;
        for _ in 0..600 {
            if TcpStream::connect(("127.0.0.1", port)).is_ok_and(|s| s.local_addr().ok() != s.peer_addr().ok()) {
                ready = true;
                break;
            }
            if child.try_wait().ok().flatten().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if ready {
            std::thread::sleep(Duration::from_millis(300));
            if child.try_wait().ok().flatten().is_none() {
                return (Server(child), port);
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    panic!("could not start a server after 5 attempts");
}

fn get(port: u16, path: &str) -> Vec<u8> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    write!(s, "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").unwrap();
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    buf
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn assert_clean(body: &[u8]) {
    let text = String::from_utf8_lossy(body);
    // Markers live in plane 16 (UTF-8 lead byte 0xF4).
    assert!(!body.contains(&0xF4), "private-use marker leaked: {text:?}");
    assert!(contains(body, b"A?B"), "expected A?B in {text:?}");
}

#[test]
fn cfflush_in_serve_mode_replaces_lone_surrogates() {
    let (_s, port) = start();
    let body = get(port, "/flush.cfm");
    assert_clean(&body);
    assert!(contains(&body, b"C"));
}

#[test]
fn inline_500_page_replaces_lone_surrogates() {
    let (_s, port) = start();
    let body = get(port, "/boom.cfm");
    assert_clean(&body);
}

#[test]
fn cfflush_in_cli_mode_replaces_lone_surrogates() {
    let out = Command::new(env!("CARGO_BIN_EXE_rustcfml"))
        .arg(fixtures_dir().join("flush.cfm"))
        .output()
        .expect("run rustcfml");
    assert_clean(&out.stdout);
    assert!(contains(&out.stdout, b"C"));
}
