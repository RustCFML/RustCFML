//! A `java.util` collection that contains itself must not hang `--serve`
//! (PR #597).
//!
//! The cycle collector walks a tracked struct at request end and descends into
//! the native collections it holds. `JavaColl::visit_values` held the
//! collection's `Mutex` while the visitor walked back into the same collection,
//! so a list containing itself, reachable from a struct kept in server scope,
//! deadlocked the request thread — and then SIGTERM shutdown, which runs the
//! same collection. A pure native cycle also has no tracked node to stop the
//! descent, so the walk needs its own visited set.
//!
//! A Rust test (not a CFML suite) because the failure mode is a hang: every
//! read here carries a timeout, so a regression is a red test, not a stuck CI.
#![cfg(unix)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn start(port: u16) -> Child {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/java_collection_cycle_app");
    let child = Command::new(env!("CARGO_BIN_EXE_rustcfml"))
        .arg("--serve")
        .arg(root)
        .arg("--port")
        .arg(port.to_string())
        .stderr(Stdio::inherit())
        .stdout(Stdio::null())
        .spawn()
        .expect("spawn rustcfml --serve");
    for _ in 0..600 {
        if TcpStream::connect(("127.0.0.1", port))
            .is_ok_and(|s| s.local_addr().ok() != s.peer_addr().ok())
        {
            return child;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("server did not start on {port}");
}

fn get(port: u16, path: &str, timeout: Duration) -> std::io::Result<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(timeout))?;
    write!(stream, "GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n")?;
    let mut out = String::new();
    stream.read_to_string(&mut out)?;
    Ok(out)
}

#[test]
fn self_containing_list_in_server_scope_neither_hangs_a_request_nor_shutdown() {
    let port = free_port();
    let mut child = start(port);

    // Twice: the second request walks the survivor the first one carried over.
    for round in 1..=2 {
        let r = get(port, "/build.cfm", Duration::from_secs(20));
        match r {
            Ok(body) => assert!(body.contains("BUILT"), "round {round}: unexpected response:\n{body}"),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("round {round}: the request hung or failed ({e}) — the cycle collector looped on a self-containing java list");
            }
        }
    }

    let t0 = Instant::now();
    let ok = Command::new("kill").arg("-TERM").arg(child.id().to_string()).status().expect("kill").success();
    assert!(ok, "failed to send SIGTERM");
    let mut exited = false;
    for _ in 0..100 {
        if matches!(child.try_wait(), Ok(Some(_))) {
            exited = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if !exited {
        let _ = child.kill();
        let _ = child.wait();
        panic!("server still running 10s after SIGTERM — shutdown hung on a self-containing java list");
    }
    assert!(t0.elapsed() < Duration::from_secs(5), "SIGTERM shutdown took {:?}", t0.elapsed());
}

/// A list in the server scope, also referenced from dead cycles, lost the
/// contents of every element: the collector charged the elements to the dead
/// holder and never saw that the scope still held the list (PR #597).
#[test]
fn garbage_that_points_at_a_live_list_does_not_empty_it() {
    let port = free_port();
    let mut child = start(port);
    let mut bodies = Vec::new();
    for path in ["/seed.cfm", "/seed.cfm", "/read.cfm", "/read.cfm"] {
        bodies.push(get(port, path, Duration::from_secs(60)));
    }
    let _ = child.kill();
    let _ = child.wait();
    for b in &bodies[..2] {
        assert!(b.as_ref().unwrap().contains("SEEDED"), "{b:?}");
    }
    for b in &bodies[2..] {
        assert!(b.as_ref().unwrap().contains("BAD=0,0,0;"), "live list elements were emptied: {b:?}");
    }
}
