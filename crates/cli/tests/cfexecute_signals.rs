//! A signal sent to the engine's process group reaches what `cfexecute` started.
//!
//! Ctrl-C at a terminal goes to the foreground process GROUP. The command a
//! page runs through `cfexecute` has to be in that group (unless the call asks
//! for a timeout, which needs a group of its own to take a whole tree down),
//! otherwise stopping the engine leaves the command running with nobody
//! waiting for it.

#![cfg(unix)]

use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn alive(pid: i32) -> bool {
    Command::new("kill").args(["-0", &pid.to_string()]).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

fn wait_for(deadline: Duration, mut f: impl FnMut() -> bool) -> bool {
    let t0 = Instant::now();
    while t0.elapsed() < deadline {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    f()
}

#[test]
fn sigint_to_the_engine_group_reaches_a_cfexecute_child() {
    let dir: PathBuf = std::env::temp_dir().join(format!("rustcfml-cfexec-sig-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pidfile = dir.join("child.pid");
    let script = dir.join("run.cfm");
    std::fs::write(
        &script,
        format!(
            r#"<cfscript>cfexecute( name="sh", arguments=[ "-c", "echo $$ > '{}'; exec sleep 60" ] );</cfscript>"#,
            pidfile.display()
        ),
    )
    .unwrap();

    let mut engine = Command::new(env!("CARGO_BIN_EXE_rustcfml"));
    engine.arg(&script).stdout(Stdio::null()).stderr(Stdio::null());
    // Its own group, as a terminal job has: the test is not part of it.
    engine.process_group(0);
    let mut engine = engine.spawn().expect("spawn rustcfml");
    let group = engine.id() as i32;

    let started = wait_for(Duration::from_secs(60), || {
        std::fs::read_to_string(&pidfile).map(|s| s.trim().parse::<i32>().is_ok()).unwrap_or(false)
    });
    assert!(started, "the child never reported its pid");
    let child: i32 = std::fs::read_to_string(&pidfile).unwrap().trim().parse().unwrap();
    assert!(alive(child));

    // Ctrl-C: SIGINT to the whole group.
    Command::new("kill").args(["-INT", "--", &format!("-{group}")]).status().expect("kill");

    let engine_gone = wait_for(Duration::from_secs(20), || engine.try_wait().map(|s| s.is_some()).unwrap_or(false));
    let child_gone = wait_for(Duration::from_secs(10), || !alive(child));
    // Leave nothing behind whatever happened.
    if alive(child) {
        let _ = Command::new("kill").args(["-KILL", &child.to_string()]).status();
    }
    let _ = engine.kill();
    let _ = engine.wait();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(engine_gone, "the engine did not stop on SIGINT");
    assert!(child_gone, "the cfexecute child (pid {child}) outlived a SIGINT sent to the engine's group");
}
