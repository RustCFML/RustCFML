//! Regression test: concurrent FIRST requests to an application must share one
//! application scope.
//!
//! Creating the application was `contains` then `insert`, so two cold requests
//! could each create it, and the second insert orphaned the scope the first was
//! already writing to. A guard-once boot (Preside's reload lock plus re-check
//! inside it) then ran twice: the second boot cleared the application while
//! requests were using the first, which left ColdBox handlers cached without
//! their framework methods, so a Kubernetes /alive/ probe 500'd forever.
//!
//! Fixture: `tests/fixtures/cold_app_create_app`.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;

use crate::common;

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cold_app_create_app")
}

type Server = common::ServerProc;

fn start_server() -> Server {
    // `--port 0`: the port is read from the ready banner, not picked first
    // (see common/mod.rs).
    common::spawn_serve(fixtures_dir(), |_| {})
}

/// Minimal HTTP/1.0 GET returning the full response (headers + body).
fn http_get(port: u16, path: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut out = String::new();
    stream.read_to_string(&mut out).expect("read response");
    out
}

#[test]
fn concurrent_cold_requests_boot_the_application_once() {
    // The race needs requests to arrive together on a cold server, so try a few.
    for trial in 1..=4 {
        let server = start_server();
        let port = server.port;
        let handles: Vec<_> = (0..12)
            .map(|_| std::thread::spawn(move || http_get(port, "/index.cfm")))
            .collect();
        for h in handles {
            h.join().expect("request thread");
        }
        let r = http_get(port, "/index.cfm");
        assert!(
            r.contains("boots=1"),
            "trial {trial}: the application should boot once; got:\n{r}"
        );
    }
}
