//! Golden snapshot of `build_web_scopes`: the exact key order, key spelling,
//! values and read-only flag of every scope it builds (`cgi`, `url`, `form`,
//! `cookie`) and of `getHttpRequestData()`, for a spread of requests.
//!
//! The snapshot in `tests/golden/web_scopes.txt` was captured from the code
//! BEFORE `build_web_scopes` was optimised, so this test proves an optimisation
//! changed nothing a CFML page can observe (the order of `cgi` keys is visible
//! through `structKeyList` / `writeDump`; header casing is kept in the headers
//! struct). Regenerate deliberately with `UPDATE_GOLDEN=1 cargo test -p cfml-vm
//! --test integration web_scopes_golden`.

use cfml_common::dynamic::{CfmlValue, ValueMap};
use cfml_vm::web::{build_web_scopes, RequestBody};
use std::fmt::Write as _;

fn dump(v: &CfmlValue, out: &mut String, depth: usize) {
    match v {
        CfmlValue::Struct(s) => {
            let ro = if s.is_read_only() { " readonly" } else { "" };
            let _ = writeln!(out, "struct{ro} {{");
            s.with_read(|m| {
                for (k, v) in m.iter() {
                    let _ = write!(out, "{}{:?} => ", "  ".repeat(depth + 1), k.as_str());
                    dump(v, out, depth + 1);
                }
            });
            let _ = writeln!(out, "{}}}", "  ".repeat(depth));
        }
        CfmlValue::String(_) => {
            let _ = writeln!(out, "{:?}", v.as_string());
        }
        CfmlValue::Bool(b) => {
            let _ = writeln!(out, "bool {b}");
        }
        CfmlValue::Int(i) => {
            let _ = writeln!(out, "int {i}");
        }
        other => {
            let _ = writeln!(out, "other {:?}", other.as_string());
        }
    }
}

fn dump_map(m: &ValueMap, out: &mut String) {
    for (k, v) in m.iter() {
        let _ = write!(out, "{:?} => ", k.as_str());
        dump(v, out, 0);
    }
}

struct Case {
    name: &'static str,
    method: &'static str,
    headers: Vec<(&'static str, &'static str)>,
    body: &'static [u8],
    script_name: &'static str,
    path_info: &'static str,
    query: &'static str,
    port: u16,
    remote: &'static str,
}

fn cases() -> Vec<Case> {
    let c = |name, method, headers, body, script_name, path_info, query, port, remote| Case {
        name, method, headers, body, script_name, path_info, query, port, remote,
    };
    vec![
        c("bare GET, no headers", "GET", vec![], b"", "/index.cfm", "", "", 8500, "127.0.0.1"),
        c(
            "ab-style GET",
            "GET",
            vec![("Host", "127.0.0.1:8801"), ("User-Agent", "ApacheBench/2.3"), ("Accept", "*/*"), ("Connection", "keep-alive")],
            b"",
            "/hello.cfm",
            "",
            "",
            8801,
            "10.0.0.7",
        ),
        c(
            "query string with repeats, case, empties and escapes",
            "GET",
            vec![("host", "example.com")],
            b"",
            "/a/b.cfm",
            "/extra/path",
            "a=1&A=2&b=&c=x%20y&a=3&=skipped&D=%C3%A9&e",
            80,
            "::1",
        ),
        c(
            "cookies",
            "GET",
            vec![("Cookie", "a=1; B=2;c = 3 ;novalue; d=x=y"), ("cookie", "late=1"), ("Host", "h:9")],
            b"",
            "/c.cfm",
            "",
            "",
            9,
            "1.2.3.4",
        ),
        c(
            "urlencoded POST with repeated fields",
            "POST",
            vec![("Content-Type", "application/x-www-form-urlencoded"), ("Host", "site.test")],
            b"dup=1&MixedCase=2&DUP=3&empty=&dup=",
            "/post.cfm",
            "",
            "x=1",
            8500,
            "127.0.0.1",
        ),
        c(
            "JSON POST",
            "POST",
            vec![("Content-Type", "application/json; charset=utf-8"), ("Host", "site.test:8443"), ("X-Forwarded-Proto", "https")],
            br#"{"k":"v","n":1}"#,
            "/api.cfm",
            "/v1/things",
            "",
            8443,
            "192.168.1.9",
        ),
        c(
            "https proxy, standard port, mixed-case and duplicate custom headers",
            "PUT",
            vec![
                ("X-Forwarded-Proto", "HTTPS"),
                ("Host", "secure.example.org"),
                ("X-Custom-Header", "one"),
                ("x-custom-header", "two"),
                ("X-Empty", ""),
                ("Content-Type", "text/plain"),
            ],
            b"plain text body",
            "/p.cfm",
            "",
            "",
            443,
            "8.8.8.8",
        ),
        c(
            "buffered multipart",
            "POST",
            vec![
                ("Content-Type", "multipart/form-data; boundary=XyZ"),
                ("Host", "up.test"),
            ],
            b"--XyZ\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nhello\r\n--XyZ--\r\n",
            "/upload.cfm",
            "",
            "",
            8500,
            "127.0.0.1",
        ),
        c(
            "non-ASCII header and query",
            "GET",
            vec![("Host", "h.test"), ("X-Caf\u{e9}", "v"), ("X-Z", "\u{65e5}\u{672c}")],
            b"",
            "/n.cfm",
            "",
            "k=%E6%97%A5&K=2",
            8500,
            "127.0.0.1",
        ),
    ]
}

fn snapshot() -> String {
    let mut out = String::new();
    for case in cases() {
        let headers: Vec<(String, String)> =
            case.headers.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let (globals, http_data, uploads) = build_web_scopes(
            case.method,
            &headers,
            RequestBody::Buffered(case.body),
            case.script_name,
            case.path_info,
            case.query,
            case.port,
            case.remote,
        );
        let _ = writeln!(out, "=== {}", case.name);
        let _ = writeln!(out, "--- globals");
        dump_map(&globals, &mut out);
        let _ = writeln!(out, "--- getHttpRequestData");
        dump(&http_data, &mut out, 0);
        let _ = writeln!(out, "--- uploads: {} field(s)", uploads.len());
        for (k, files) in uploads.iter() {
            let _ = writeln!(out, "{k:?} => {} file(s)", files.len());
        }
        out.push('\n');
    }
    out
}

const GOLDEN: &str = include_str!("golden/web_scopes.txt");

#[test]
fn build_web_scopes_matches_the_golden_snapshot() {
    let got = snapshot();
    if std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1") {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/web_scopes.txt");
        std::fs::write(path, &got).unwrap();
        return;
    }
    if got != GOLDEN {
        // Show the first differing line so a failure is readable.
        let (g, w): (Vec<&str>, Vec<&str>) = (got.lines().collect(), GOLDEN.lines().collect());
        for i in 0..g.len().max(w.len()) {
            if g.get(i) != w.get(i) {
                panic!("snapshot differs at line {}:\n  got:  {:?}\n  want: {:?}", i + 1, g.get(i), w.get(i));
            }
        }
    }
    assert_eq!(got, GOLDEN);
}
