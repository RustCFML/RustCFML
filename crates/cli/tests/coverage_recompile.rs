//! `recompile( path )` of the coverage provider under `--serve`, dev and `--production`: when it
//! returns, the very next request that loads the file reads the new content, even when the file was
//! rewritten with the same length and the same modification time (what the engine's mtime-based
//! bytecode cache cannot see, and what a production server never re-checks at all).

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, SystemTime};

use crate::common;

type Server = common::ServerProc;

fn start_server(root: &std::path::Path, production: bool) -> Server {
    // `--port 0`: the port is read from the ready banner, not picked first
    // (see common/mod.rs), so no start-up mutex is needed either.
    common::spawn_serve(root, |cmd| {
        cmd.env_remove("RUSTCFML_COVERAGE").current_dir(root);
        if production {
            cmd.env("RUSTCFML_PRODUCTION", "1");
        }
    })
}

fn http_get(port: u16, path: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    write!(stream, "GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").unwrap();
    let mut out = String::new();
    stream.read_to_string(&mut out).expect("read response");
    out.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or(out)
}

fn rewrite(path: &std::path::Path, text: &str, mtime: SystemTime) {
    std::fs::write(path, text).unwrap();
    std::fs::File::options().write(true).open(path).unwrap().set_modified(mtime).unwrap();
}

const DRIVER: &str = r#"<cfscript>
rec = createObject( "component", "luceecoverage.Coverage" ).init();
f = expandPath( "./target.cfm" );
if ( url.action == "recompile" ) {
    writeOutput( rec.recompile( f ) );
} else {
    savecontent variable="local.ignored" { include "target.cfm"; }
    try {
        writeOutput( "lines=" & serializeJSON( rec.lines( f ) ) );
    } catch ( "lucee.coverage.page" e ) {
        writeOutput( "lines=stale" );
    }
    h = rec.fileHits( f );
    writeOutput( " hits=" & serializeJSON( h.offsets ) & " crc=" & h.crc32 );
}
</cfscript>"#;

fn check(production: bool) {
    let root = std::env::temp_dir().join(format!("rustcfml-recompile-{}-{production}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join(".cfconfig.json"), r#"{ "coverage": { "enabled": true } }"#).unwrap();
    std::fs::write(root.join("driver.cfm"), DRIVER).unwrap();
    let target = root.join("target.cfm");
    let mtime = SystemTime::now() - Duration::from_secs(100);
    // Two sources of one length, one modification time: only the layout differs.
    let (a, b) = ("<cfset a=1> <cfset b=2>", "<cfset a=1>\n<cfset b=2>");
    assert_eq!(a.len(), b.len());
    rewrite(&target, a, mtime);
    let server = start_server(&root, production);
    let run = || http_get(server.port, "/driver.cfm?action=run");

    let first = run();
    assert!(first.contains(r#"lines={"1":2}"#) && first.contains(r#"hits={"0":1,"12":1}"#), "{first}");
    assert_eq!(run().matches(r#"lines={"1":4}"#).count(), 1, "the file is counted across requests");

    // Rewritten behind the server's back: same length, same mtime. A cached program cannot tell.
    rewrite(&target, b, mtime);
    let before = run();
    assert!(before.contains("lines=stale"), "the cached program still runs the old source: {before}");
    // fileHits answers for the file as it is now (its crc32 is the new one).
    assert!(!before.contains(&first[first.find("crc=").unwrap()..].trim().to_string()), "{before}");

    // recompile: one file flushed, and the very next request reads the new content.
    assert_eq!(http_get(server.port, "/driver.cfm?action=recompile").trim(), "1");
    let after = run();
    assert!(after.contains(r#"lines={"1":1,"2":1}"#), "the new source was read: {after}");
    assert!(after.contains(r#"hits={"0":1,"12":1}"#), "{after}");

    // And back, again within the same second and the same mtime.
    rewrite(&target, a, mtime);
    assert_eq!(http_get(server.port, "/driver.cfm?action=recompile").trim(), "1");
    let again = run();
    assert!(again.contains(r#"lines={"1":2}"#), "{again}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn recompile_in_dev_mode_reads_a_same_second_same_length_rewrite() {
    check(false);
}

#[test]
fn recompile_in_production_mode_reads_a_same_second_same_length_rewrite() {
    check(true);
}
