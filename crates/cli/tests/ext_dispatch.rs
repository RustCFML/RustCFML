//! A native extension running CFML from its own threads, end to end.
//!
//! `fixtures/ext_dispatch/module` is a miniature protocol gateway. It is built
//! here as a real shared library and loaded by a real server, so this covers
//! what the in-process ABI tests cannot: `dlopen`, the lifecycle hooks, and the
//! application each dispatch enters.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::common;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ext_dispatch").join(name)
}

/// The directory holding the built extension, for `--extensions`.
fn extensions_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
        let target = tmp.join("ext_dispatch_target");
        let out = Command::new(env!("CARGO"))
            .args(["build", "--offline", "--manifest-path"])
            .arg(fixture("module/Cargo.toml"))
            .arg("--target-dir")
            .arg(&target)
            .output()
            .expect("run cargo");
        assert!(out.status.success(), "fixture build:\n{}", String::from_utf8_lossy(&out.stderr));
        let lib = format!(
            "{}dispatch_fixture{}",
            std::env::consts::DLL_PREFIX,
            std::env::consts::DLL_SUFFIX
        );
        let dir = tmp.join("ext_dispatch_lib");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(target.join("debug").join(&lib), dir.join(&lib)).expect("copy the library");
        dir
    })
}

struct Gateway {
    server: common::ServerProc,
    port: u16,
    dir: PathBuf,
    stderr: Arc<Mutex<String>>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Gateway {
    fn drop(&mut self) {
        self.server.shutdown();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn start_with(app: &Path, name: &str, env: &[(&str, &str)]) -> Gateway {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("ext_dispatch_{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut server = common::spawn_serve(app, |cmd| {
        cmd.arg("--extensions").arg(extensions_dir());
        cmd.env("EXT_PORT_FILE", dir.join("port"));
        cmd.env("EXT_EARLY_FILE", dir.join("early"));
        cmd.env("EXT_STOP_FILE", dir.join("stopped"));
        cmd.envs(env.iter().copied());
        cmd.stderr(Stdio::piped());
    });
    let stderr = Arc::new(Mutex::new(String::new()));
    let (sink, pipe) = (stderr.clone(), server.child.stderr.take().expect("stderr"));
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(pipe).lines().map_while(|l| l.ok()) {
            sink.lock().unwrap().push_str(&(line + "\n"));
        }
    });
    // Written by on_start, which the server runs before its banner.
    let port = std::fs::read_to_string(dir.join("port")).ok().and_then(|p| p.parse().ok()).unwrap_or(0);
    Gateway { server, port, dir, stderr, reader: Some(reader) }
}

fn start(name: &str) -> Gateway {
    start_with(&fixture("app"), name, &[])
}

fn send(port: u16, line: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect to the gateway");
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    writeln!(s, "{line}").unwrap();
    let mut reply = String::new();
    BufReader::new(s).read_line(&mut reply).expect("reply");
    reply.trim_end().to_string()
}

fn page(port: u16) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    write!(s, "GET / HTTP/1.0\r\nHost: localhost\r\n\r\n").unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).expect("page");
    out
}

/// No page has loaded, so the first message boots the application; concurrent
/// messages boot it once, lose no update, and share it with pages.
#[test]
fn a_listener_thread_shares_the_application_with_pages() {
    let g = start("shared");
    let senders: Vec<_> = (0..24)
        .map(|_| {
            let port = g.port;
            std::thread::spawn(move || send(port, "call hit"))
        })
        .collect();
    let mut hits: Vec<u32> = senders
        .into_iter()
        .map(|t| {
            let reply = t.join().unwrap();
            reply.strip_prefix("OK ").and_then(|n| n.parse().ok()).unwrap_or_else(|| panic!("{reply}"))
        })
        .collect();
    hits.sort_unstable();
    assert_eq!(hits, (1..=24).collect::<Vec<u32>>());
    assert_eq!(send(g.port, "call boots"), "OK 1");
    assert_eq!(send(g.port, "from_root"), "OK 1", "an empty source runs from the web root");

    // Written by the extension itself, through a scope lock.
    assert_eq!(send(g.port, "native_scope hello"), "OK hello");
    let body = page(g.server.port);
    assert!(body.contains("hits=24;native=hello"), "{body}");

    let root = std::fs::canonicalize(fixture("app")).unwrap();
    assert_eq!(send(g.port, "webroot"), format!("OK {}", root.display()));
    assert_eq!(std::fs::read_to_string(g.dir.join("early")).unwrap(), "Err(Unavailable)");
}

#[test]
fn failures_reach_the_listener_thread_as_data() {
    let g = start("failures");
    assert_eq!(
        send(g.port, "call fail"),
        "ERR Failed|gateway.refused|no such mailbox|check the address"
    );
    assert_eq!(send(g.port, "caught"), "OK handled no such mailbox");
    let abort = send(g.port, "call abortNow");
    assert!(abort.starts_with("ERR Failed|abort|"), "{abort}");
    let panic = send(g.port, "panic");
    assert!(panic.starts_with("ERR Failed|") && panic.contains("gateway bug"), "{panic}");

    // A handler that failed after writing leaves what it wrote, as a page does.
    assert!(send(g.port, "call writeThenFail").starts_with("ERR Failed|"));
    assert!(page(g.server.port).contains("hits=500"));

    // The CFML runs on an engine thread, whose stack is far larger than the
    // 2 MB of the thread that asked. (A debug build spends about 100 KB a frame,
    // so 400 is beyond that thread and well within the engine's 64 MB.)
    assert_eq!(send(g.port, "call deep 400"), "OK 400");
}

#[test]
fn an_application_that_cannot_start_is_not_a_handler_that_threw() {
    let g = start_with(&fixture("broken_app"), "broken", &[]);
    let reply = send(g.port, "call echo hi");
    assert!(reply.starts_with("ERR AppStart|") && reply.contains("the database is down"), "{reply}");
}

/// The gate HTTP requests pass through applies here too, so a flood of messages
/// cannot run an unbounded number of VMs.
#[test]
fn dispatches_count_against_max_concurrent_requests() {
    let app = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ext_dispatch_gated_app");
    let _ = std::fs::remove_dir_all(&app);
    std::fs::create_dir_all(app.join("gateway")).unwrap();
    for f in ["Application.cfc", "index.cfm", "gateway/Inbound.cfc"] {
        std::fs::copy(fixture("app").join(f), app.join(f)).unwrap();
    }
    std::fs::write(app.join(".cfconfig.json"), r#"{"server":{"maxConcurrentRequests":1}}"#).unwrap();
    let g = start_with(&app, "gated", &[]);
    assert_eq!(send(g.port, "call boots"), "OK 1");
    let port = g.port;
    let slow = std::thread::spawn(move || send(port, "call slow 5000"));
    std::thread::sleep(Duration::from_millis(700));
    let refused = send(g.port, "call hit");
    assert!(refused.starts_with("ERR Busy|busy|"), "{refused}");
    assert_eq!(slow.join().unwrap(), "OK slept");
    assert_eq!(send(g.port, "call hit"), "OK 1", "the slot is given back");
}

#[test]
fn a_failed_start_hook_leaves_the_server_running() {
    let g = start_with(&fixture("app"), "failstart", &[("EXT_FAIL_START", "1")]);
    assert!(page(g.server.port).contains("hits=0"));
    let seen = g.stderr.lock().unwrap().clone();
    assert!(seen.contains("dispatch-fixture failed to start: port 25 is taken"), "{seen}");
}

/// The engine used to say only that `on_load` "refused to initialise".
#[test]
fn a_refused_load_says_why_and_leaves_the_server_running() {
    let g = start_with(&fixture("app"), "failload", &[("EXT_FAIL_LOAD", "1")]);
    assert!(page(g.server.port).contains("hits=0"));
    let seen = g.stderr.lock().unwrap().clone();
    assert!(seen.contains("on_load failed: no licence file"), "{seen}");
}

#[cfg(unix)]
fn terminate_and_wait(g: &mut Gateway) -> Duration {
    let t0 = Instant::now();
    let pid = g.server.child.id().to_string();
    assert!(Command::new("kill").arg("-TERM").arg(pid).status().unwrap().success());
    while t0.elapsed() < Duration::from_secs(30) {
        if g.server.child.try_wait().unwrap().is_some() {
            let took = t0.elapsed();
            // The last lines may still be on their way out of the pipe.
            if let Some(reader) = g.reader.take() {
                reader.join().expect("stderr reader");
            }
            return took;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("the server was still running 30 s after SIGTERM");
}

/// Shutdown runs `on_stop` while CFML can still run, and a message already being
/// handled gets its answer.
#[cfg(unix)]
#[test]
fn stopping_drains_the_gateway() {
    let mut g = start("drain");
    assert_eq!(send(g.port, "call hit"), "OK 1");
    let port = g.port;
    let slow = std::thread::spawn(move || send(port, "call slow 1500"));
    std::thread::sleep(Duration::from_millis(500));
    terminate_and_wait(&mut g);
    assert_eq!(slow.join().unwrap(), "OK slept");
    assert_eq!(std::fs::read_to_string(g.dir.join("stopped")).unwrap(), "2 8");
}

/// An extension that never finishes stopping cannot keep the process alive.
#[cfg(unix)]
#[test]
fn a_hung_stop_hook_does_not_block_exit() {
    let mut g = start_with(&fixture("app"), "hang", &[("EXT_HANG_STOP", "1")]);
    let took = terminate_and_wait(&mut g);
    assert!(took < Duration::from_secs(12), "took {took:?}");
    assert!(g.stderr.lock().unwrap().contains("did not stop within 8 s"));
}
