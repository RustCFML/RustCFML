//! Per-request coverage under `--serve`: the automatic mode (every request is a request of its
//! own), parallel requests that do not mix, a `beginRequest` left open that ends with its request,
//! and the global report as the sum of what ended.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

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

const WORK: &str = r#"<cfscript>
n = url.n;
for ( i = 1; i <= n; i++ ) {
    x = i;
}
</cfscript>"#;

const DRIVER: &str = r#"<cfscript>
rec = createObject( "component", "luceecoverage.Coverage" ).init();
f = expandPath( "./work.cfm" );
switch ( url.action ) {
    case "auto":
        rec.perRequestAuto( true );
        writeOutput( "ok" );
        break;
    case "work":
        savecontent variable="local.ignored" { include "work.cfm"; }
        writeOutput( rec.currentRequest() );
        break;
    case "left-open":
        rec.beginRequest( "left-open-" & url.n );
        savecontent variable="local.ignored" { include "work.cfm"; }
        writeOutput( rec.currentRequest() );
        break;
    case "lines":
        l = rec.lines( f, url.id );
        writeOutput( serializeJSON( l ) );
        break;
    case "global":
        writeOutput( serializeJSON( rec.lines( f ) ) & " running=" & rec.requestsRunning() & " ids=" & arrayToList( rec.requestIds() ) );
        break;
    case "state":
        writeOutput( rec.requestsRunning() & ":" & rec.requestRunning( url.id ) );
        break;
}
</cfscript>"#;

fn lines_of(json: &str, line: &str) -> u64 {
    let key = format!("\"{line}\":");
    let at = json.find(&key).unwrap_or_else(|| panic!("no line {line} in {json}"));
    json[at + key.len()..].split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap()
}

#[test]
fn every_request_is_a_request_in_the_automatic_mode() {
    let root = std::env::temp_dir().join(format!("rustcfml-requests-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join(".cfconfig.json"), r#"{ "coverage": { "enabled": true } }"#).unwrap();
    std::fs::write(root.join("driver.cfm"), DRIVER).unwrap();
    std::fs::write(root.join("work.cfm"), WORK).unwrap();
    let server = start_server(&root, false);
    let get = |q: &str| http_get(server.port, &format!("/driver.cfm?{q}"));

    // Off: a request is not a request of its own.
    assert_eq!(get("action=work&n=1").trim(), "");
    // A beginRequest left open (an abort, an error) ends with its request: nothing is left running.
    assert_eq!(get("action=left-open&n=3").trim(), "left-open-3");
    assert_eq!(get("action=state&id=left-open-3").trim(), "0:false");
    assert_eq!(lines_of(&get("action=lines&id=left-open-3"), "4"), 3);
    assert_eq!(get("action=auto").trim(), "ok");

    // On: sequential requests get ids of their own, and what each ran is its own.
    let a = get("action=work&n=2").trim().to_string();
    let b = get("action=work&n=5").trim().to_string();
    assert!(a.starts_with("auto-") && b.starts_with("auto-") && a != b, "{a} {b}");
    // `for (i = 1; i <= n; i++) { x = i; }`: the body statement is on line 4
    assert_eq!(lines_of(&get(&format!("action=lines&id={a}")), "4"), 2);
    assert_eq!(lines_of(&get(&format!("action=lines&id={b}")), "4"), 5);
    // unknown id: a request that ran nothing
    assert_eq!(lines_of(&get("action=lines&id=auto-99999"), "4"), 0);

    // Parallel requests do not mix.
    let handles: Vec<_> = (1..=6u16)
        .map(|n| {
            let port = server.port;
            std::thread::spawn(move || (n, http_get(port, &format!("/driver.cfm?action=work&n={}", n * 10)).trim().to_string()))
        })
        .collect();
    let mut total = 2 + 5;
    for h in handles {
        let (n, id) = h.join().unwrap();
        assert!(id.starts_with("auto-"), "{id}");
        assert_eq!(lines_of(&get(&format!("action=lines&id={id}")), "4"), u64::from(n) * 10, "request {id}");
        total += u64::from(n) * 10;
    }

    // The global report is the sum of the requests that ended (the work of the first, untracked, run too).
    let global = get("action=global");
    // (the request that reads it is running itself)
    assert!(global.contains("running=1"), "{global}");
    assert_eq!(lines_of(&global, "4"), 1 + total + 3, "{global}");
    let _ = std::fs::remove_dir_all(&root);
}
