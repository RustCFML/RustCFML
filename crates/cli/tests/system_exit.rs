//! `System.exit(code)` ends a CLI script run at once with that status, as the JVM does in Lucee:
//! neither `catch`, `finally`, `onError` nor `onRequestEnd` runs, buffered root output is flushed,
//! and under `--serve` it is refused (a request must never stop the server).

use crate::common;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

fn exe() -> &'static str {
    env!("CARGO_BIN_EXE_rustcfml")
}

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rustcfml-exit-{}-{}-{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const EXIT: &str = r#"createObject("java", "java.lang.System").exit"#;

fn run_script(tag: &str, files: &[(&str, String)], entry: &str) -> Output {
    let dir = scratch(tag);
    for (n, body) in files {
        std::fs::write(dir.join(n), body).unwrap();
    }
    let out = Command::new(exe()).arg(dir.join(entry)).current_dir(&dir).output().expect("run script");
    let _ = std::fs::remove_dir_all(&dir);
    out
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).to_string()
}

#[test]
fn plain_script_exits_with_code_and_flushes_output() {
    let o = run_script(
        "plain",
        &[("a.cfm", format!("<cfscript>writeOutput(\"before\");\n{EXIT}(7);\nwriteOutput(\"after\");</cfscript>"))],
        "a.cfm",
    );
    assert_eq!(o.status.code(), Some(7), "{o:?}");
    assert_eq!(stdout(&o), "before");
}

#[test]
fn exit_code_keeps_low_eight_bits() {
    let o = run_script("mask", &[("a.cfm", format!("<cfscript>{EXIT}(258);</cfscript>"))], "a.cfm");
    assert_eq!(o.status.code(), Some(2));
}

#[test]
fn exit_runs_neither_catch_nor_finally() {
    let o = run_script(
        "try",
        &[(
            "a.cfm",
            format!(
                "<cfscript>writeOutput(\"b\");try {{ {EXIT}(4); }} catch (any e) {{ writeOutput(\"CAUGHT\"); }} finally {{ writeOutput(\"FINALLY\"); }} writeOutput(\"after\");</cfscript>"
            ),
        )],
        "a.cfm",
    );
    assert_eq!(o.status.code(), Some(4), "{o:?}");
    assert_eq!(stdout(&o), "b");
}

#[test]
fn exit_inside_savecontent_flushes_root_output_only() {
    let o = run_script(
        "capture",
        &[(
            "a.cfm",
            format!("<cfscript>writeOutput(\"root\");savecontent variable=\"v\" {{ writeOutput(\"captured\"); {EXIT}(3); }}</cfscript>"),
        )],
        "a.cfm",
    );
    assert_eq!(o.status.code(), Some(3), "{o:?}");
    assert_eq!(stdout(&o), "root");
}

#[test]
fn exit_inside_cfthread_ends_the_whole_process() {
    let o = run_script(
        "thread",
        &[(
            "a.cfm",
            format!(
                "<cfscript>thread name=\"t1\" {{ {EXIT}(9); }}\nthread action=\"join\" name=\"t1\";\nwriteOutput(\"main-after\");</cfscript>"
            ),
        )],
        "a.cfm",
    );
    assert_eq!(o.status.code(), Some(9), "{o:?}");
    assert!(!stdout(&o).contains("main-after"));
}

const APP_CFC: &str = r#"component {
  function onError(e) { writeOutput("ONERROR"); }
  function onRequestEnd() { writeOutput("ONEND"); }
}"#;

#[test]
fn exit_skips_on_error_and_on_request_end() {
    let o = run_script(
        "app",
        &[
            ("Application.cfc", APP_CFC.to_string()),
            ("a.cfm", format!("<cfscript>writeOutput(\"page\");{EXIT}(5);</cfscript>")),
        ],
        "a.cfm",
    );
    assert_eq!(o.status.code(), Some(5), "{o:?}");
    assert_eq!(stdout(&o), "page");
}

#[test]
fn exit_inside_on_error_ends_the_process() {
    let app = format!(
        "component {{ function onError(e) {{ writeOutput(\"handler\"); {EXIT}(6); writeOutput(\"NOT-REACHED\"); }} function onRequestEnd() {{ writeOutput(\"ONEND\"); }} }}"
    );
    let o = run_script(
        "onerror",
        &[("Application.cfc", app), ("a.cfm", "<cfscript>throw \"boom\";</cfscript>".to_string())],
        "a.cfm",
    );
    assert_eq!(o.status.code(), Some(6), "{o:?}");
    assert_eq!(stdout(&o), "handler");
}

#[test]
fn inline_code_flag_exits_too() {
    let o = Command::new(exe())
        .args(["-c", &format!("writeOutput(\"hi\"); {EXIT}(11);")])
        .output()
        .expect("run -c");
    assert_eq!(o.status.code(), Some(11), "{o:?}");
    assert_eq!(stdout(&o), "hi");
}

#[test]
fn bundled_cli_binary_exits_with_code() {
    let work = scratch("bundle");
    let app = work.join("app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("main.cfm"), format!("<cfscript>writeOutput(\"bundled\");{EXIT}(12);writeOutput(\"after\");</cfscript>")).unwrap();
    let bin = work.join("exitapp");
    let built = Command::new(exe())
        .arg("--build")
        .arg(&app)
        .arg("-o")
        .arg(&bin)
        .args(["--mode", "cli"])
        .output()
        .expect("run --build");
    assert!(built.status.success(), "--build failed: {}", String::from_utf8_lossy(&built.stderr));
    let o = Command::new(&bin).current_dir(&work).output().expect("run bundle");
    let _ = std::fs::remove_dir_all(&work);
    assert_eq!(o.status.code(), Some(12), "{o:?}");
    assert_eq!(stdout(&o), "bundled");
}

#[test]
fn serve_refuses_system_exit_and_keeps_serving() {
    let root = scratch("serve");
    std::fs::write(
        root.join("a.cfm"),
        format!("<cfscript>try {{ {EXIT}(1); writeOutput(\"EXITED\"); }} catch (any e) {{ writeOutput(\"refused:\" & e.message); }}</cfscript>"),
    )
    .unwrap();
    // Killed on drop, so a failed assertion or a hung request cannot leave the server behind.
    let mut server = common::spawn_serve(&root, |cmd| {
        cmd.stderr(Stdio::null());
    });
    let port = server.port;
    let get = || {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        s.set_write_timeout(Some(Duration::from_secs(30))).unwrap();
        s.write_all(format!("GET /a.cfm HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n\r\n").as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).expect("read the response");
        out
    };
    let first = get();
    let second = get(); // the server survived the first request
    let alive = server.child.try_wait().unwrap().is_none();
    drop(server);
    let _ = std::fs::remove_dir_all(&root);
    assert!(first.contains("refused:") && !first.contains("EXITED"), "{first}");
    assert!(!first.contains("--serve"), "the refusal must not name only --serve: {first}");
    assert!(second.contains("refused:"), "{second}");
    assert!(alive, "server stopped");
}

#[test]
fn exit_from_a_custom_tag_end_phase_keeps_the_pages_earlier_output() {
    // The end phase writes into a fresh buffer and sets the page's output aside; System.exit must
    // still find that output (both the body form and the self-closing form).
    let tag = format!("<cfscript>if (thistag.executionMode eq \"end\") {{ writeOutput(\"[end]\"); {EXIT}(9); }}</cfscript>");
    for (label, page) in [
        ("body", "<cfscript>writeOutput(\"before\");</cfscript><cf_t>inner</cf_t><cfscript>writeOutput(\"after\");</cfscript>"),
        ("selfclosing", "<cfscript>writeOutput(\"before\");</cfscript><cf_t /><cfscript>writeOutput(\"after\");</cfscript>"),
    ] {
        let o = run_script(
            &format!("tagend-{label}"),
            &[("t.cfm", tag.clone()), ("a.cfm", page.to_string())],
            "a.cfm",
        );
        assert_eq!(o.status.code(), Some(9), "{label}: {o:?}");
        // The end phase's own text is the innermost buffer and is dropped, as an open capture's is.
        assert_eq!(stdout(&o), "before", "{label}");
    }
}

#[test]
fn exit_after_an_exception_left_an_output_capture_open_still_prints_the_handlers_message() {
    // An exception unwinds out of an open capture (cfsilent / savecontent / an output=false function)
    // and reaches onError, which writes a message and exits. The message must come out.
    for (label, body) in [
        ("silent", "<cfsilent><cfthrow message=\"boom\"></cfsilent>"),
        ("savecontent", "<cfsavecontent variable=\"v\"><cfthrow message=\"boom\"></cfsavecontent>"),
        ("function", "<cfscript>function f() output=\"false\" { throw \"boom\"; } f();</cfscript>"),
    ] {
        let app = format!(
            "component {{ function onError(e) {{ writeOutput(\"handler:\" & e.message); {EXIT}(6); }} }}"
        );
        let page = format!("<cfscript>writeOutput(\"root\");</cfscript>{body}");
        let o = run_script(&format!("capture-{label}"), &[("Application.cfc", app), ("a.cfm", page)], "a.cfm");
        assert_eq!(o.status.code(), Some(6), "{label}: {o:?}");
        assert_eq!(stdout(&o), "roothandler:boom", "{label}");
    }
}

#[test]
fn what_on_abort_writes_before_exiting_comes_out_when_the_abort_left_a_capture_open() {
    // Every way a request ends early, from inside savecontent / cfsilent. Before the fix, all but
    // plain `cfabort` left the capture open: onAbort wrote into it and System.exit dropped it.
    let end = [
        ("abort", "<cfabort>"),
        ("dump", "<cfdump var=\"D\" abort=\"true\" format=\"text\">"),
        ("content", "<cfcontent type=\"text/plain\" variable=\"#charsetDecode('x','utf-8')#\">"),
        ("location", "<cflocation url=\"x.cfm\" addtoken=\"false\">"),
    ];
    for (label, tag) in end {
        for (capture, open, close) in [
            ("savecontent", "<cfsavecontent variable=\"v\">", "</cfsavecontent>"),
            ("silent", "<cfsilent>", "</cfsilent>"),
        ] {
            let body = format!("<cfscript>writeOutput(\"root|\");</cfscript>{open}{tag}{close}");
            // onRequestStart, because a redirect from there reaches onAbort too.
            let app = format!(
                "component {{ function onRequestStart(p) {{ include \"body.cfm\"; }} function onAbort(p) {{ writeOutput(\"ONABORT\"); {EXIT}(6); }} }}"
            );
            let o = run_script(
                &format!("onabort-{label}-{capture}"),
                &[("Application.cfc", app), ("body.cfm", body), ("a.cfm", "page".to_string())],
                "a.cfm",
            );
            assert_eq!(o.status.code(), Some(6), "{label} in {capture}: {o:?}");
            let out = stdout(&o);
            assert!(out.starts_with("root|") && out.ends_with("ONABORT"), "{label} in {capture}: {out:?}");
        }
    }
}

#[test]
fn exit_flushes_buffered_log_lines() {
    // logging.flushEachLine=false batches lines until the run ends; System.exit must still write them.
    let dir = scratch("log");
    std::fs::write(dir.join(".cfconfig.json"), r#"{"logging":{"flushEachLine":false,"logsDirectory":"logs"}}"#).unwrap();
    std::fs::write(
        dir.join("a.cfm"),
        format!("<cfscript>writeLog(text=\"before-exit-line\", file=\"exitlog\");{EXIT}(5);</cfscript>"),
    )
    .unwrap();
    let o = Command::new(exe()).arg(dir.join("a.cfm")).current_dir(&dir).output().expect("run");
    let logged = std::fs::read_to_string(dir.join("logs").join("exitlog.log")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(o.status.code(), Some(5), "{o:?}");
    assert!(logged.contains("before-exit-line"), "log lost on exit: {logged:?}");
}

#[test]
fn repl_allows_system_exit() {
    let mut child = Command::new(exe())
        .arg("--repl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn --repl");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(format!("writeOutput(\"hi\");\n{EXIT}(13);\nwriteOutput(\"NOT-REACHED\");\n").as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    assert_eq!(o.status.code(), Some(13), "{o:?}");
    assert!(!stdout(&o).contains("NOT-REACHED"), "{o:?}");
}

#[test]
fn the_status_is_converted_as_lucee_converts_it() {
    // Measured on Lucee 7.1.2 (Java 21): booleans are 1/0, numbers and numeric strings truncate.
    for (arg, code) in [("true", 1), ("false", 0), ("\"7\"", 7), ("\" 7 \"", 7), ("3.9", 3), ("\"3.9\"", 3), ("-1", 255)] {
        let o = run_script("status", &[("a.cfm", format!("<cfscript>{EXIT}({arg});</cfscript>"))], "a.cfm");
        assert_eq!(o.status.code(), Some(code), "exit({arg}): {o:?}");
    }
}

#[test]
fn a_status_that_is_not_a_number_is_an_error_not_exit_zero() {
    // Lucee finds no exit(...) overload for these and raises; the script can catch it and goes on.
    for arg in ["\"abc\"", "\"\"", "", "{}", "[1]", "argumentCollection={status=5}"] {
        let page = format!("<cfscript>try {{ {EXIT}({arg}); writeOutput(\"EXITED\"); }} catch (any e) {{ writeOutput(\"error:\" & e.message); }}</cfscript>");
        let o = run_script("badstatus", &[("a.cfm", page)], "a.cfm");
        assert_eq!(o.status.code(), Some(0), "exit({arg}): {o:?}");
        assert!(stdout(&o).starts_with("error:No matching method for java.lang.System.exit("), "exit({arg}): {}", stdout(&o));
    }
}
