//! `pagePoolClear()` under `--serve --production`.
//!
//! In production mode the engine keeps answers about the file system across
//! requests: that a path does not exist, and where a path resolves to. A file
//! that is created from OUTSIDE the engine (a deploy, `git checkout`, another
//! process) while one of those answers is cached stays "missing" until
//! something retires it, and `pagePoolClear()` is the call a deploy script
//! makes to say "forget what you compiled and looked up". It must retire them.
//!
//! The file is created by this test, not by CFML: the engine's own writers
//! already invalidate the answer for the path they write.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;

use crate::common;

fn http_get(port: u16, path: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    write!(stream, "GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").unwrap();
    let mut out = String::new();
    stream.read_to_string(&mut out).expect("read response");
    out
}

fn body(resp: &str) -> &str {
    resp.split("\r\n\r\n").nth(1).unwrap_or("").trim()
}

#[test]
fn page_pool_clear_forgets_cached_absent_paths_in_production() {
    let root: PathBuf = std::env::temp_dir().join(format!("rustcfml-ppclear-prod-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    // Probes a file and a custom-tag template that do not exist yet.
    std::fs::write(
        root.join("probe.cfm"),
        r#"<cfscript>
writeOutput( "file=" & fileExists( expandPath( "late.txt" ) ) );
try { cfmodule( template="late_tag.cfm" ); writeOutput( " tag=found" ); } catch ( any e ) { writeOutput( " tag=missing" ); }
</cfscript>"#,
    )
    .unwrap();
    std::fs::write(
        root.join("clear.cfm"),
        r#"<cfscript>
pagePoolClear();
writeOutput( "file=" & fileExists( expandPath( "late.txt" ) ) );
try { cfmodule( template="late_tag.cfm" ); writeOutput( " tag=found" ); } catch ( any e ) { writeOutput( " tag=missing" ); }
</cfscript>"#,
    )
    .unwrap();

    let server = common::spawn_serve(&root, |cmd| {
        cmd.env("RUSTCFML_PRODUCTION", "1");
    });

    // Both are missing; the answers are now cached.
    for _ in 0..2 {
        assert_eq!(body(&http_get(server.port, "/probe.cfm")), "file=false tag=missing");
    }

    // Created behind the engine's back.
    std::fs::write(root.join("late.txt"), "x").unwrap();
    std::fs::write(root.join("late_tag.cfm"), "<cfoutput>tag-output</cfoutput>").unwrap();

    let r = http_get(server.port, "/clear.cfm");
    let b = body(&r);
    assert!(b.starts_with("file=true"), "pagePoolClear() must retire the cached 'does not exist' answer; got: {r}");
    assert!(b.contains("tag=found") || b.contains("tag-output"), "the custom tag created after a miss must be found after pagePoolClear(); got: {r}");

    drop(server);
    let _ = std::fs::remove_dir_all(&root);
}
