//! The two multipart limits `server.maxRequestBodySize` does not cover.
//!
//! The streamed parser capped the whole body and nothing else, so a body well
//! under the size limit could still carry an unbounded number of parts — each
//! one a form key or an upload temp file — and a `filename=` of any length. A
//! body with more parts than `server.maxMultipartParts` is now refused with
//! 413, like the size cap, and a part whose filename is over 255 characters
//! with 400. A body inside both limits must still arrive whole.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;

use crate::common;

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/multipart_limits")
}

type Server = common::ServerProc;

fn start_server() -> Server {
    // `--port 0`: the port is read from the ready banner, not picked first
    // (see common/mod.rs).
    common::spawn_serve(fixtures_dir(), |cmd| {
        cmd.arg("--cfconfig").arg(fixtures_dir().join(".cfconfig.json"));
    })
}

/// POST a multipart body of `text_parts` plain fields followed by one file part
/// named `file_name`. Returns the full raw response.
fn post_parts(port: u16, text_parts: usize, file_name: &str) -> String {
    let boundary = "----------------------------rustcfmltestboundary";
    let mut body: Vec<u8> = Vec::new();
    for i in 0..text_parts {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"f{i}\"\r\n\r\nv{i}\r\n")
                .as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"upload\"; \
             filename=\"{file_name}\"\r\nContent-Type: application/octet-stream\r\n\r\nAAAA\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());

    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(120)))
        .unwrap();
    let head = format!(
        "POST /up.cfm HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n\
         Content-Type: multipart/form-data; boundary={boundary}\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(&body).unwrap();
    stream.flush().unwrap();
    let mut out = Vec::new();
    stream.read_to_end(&mut out).expect("read response");
    String::from_utf8_lossy(&out).to_string()
}

fn status_line(resp: &str) -> &str {
    resp.lines().next().unwrap_or("")
}

#[test]
fn part_count_and_filename_length_are_capped() {
    let server = start_server();

    // Inside both limits (4 text parts + 1 file = 5, the configured cap).
    let ok = post_parts(server.port, 4, "small.bin");
    assert!(
        status_line(&ok).contains("200"),
        "an in-limit body must be accepted: {ok}"
    );
    assert!(
        ok.contains("formKeyCount=5"),
        "every part must reach the form scope: {ok}"
    );

    // One part over the cap: 413, like the body-size cap.
    let too_many = post_parts(server.port, 5, "small.bin");
    assert!(
        status_line(&too_many).contains("413"),
        "a body over server.maxMultipartParts must be refused with 413: {too_many}"
    );
    assert!(
        too_many.contains("maxMultipartParts"),
        "the 413 body must name the setting: {too_many}"
    );

    // A filename a filesystem could not take: 400.
    let long_name = format!("{}.bin", "n".repeat(300));
    let long = post_parts(server.port, 0, &long_name);
    assert!(
        status_line(&long).contains("400"),
        "a 300-character filename must be refused with 400: {long}"
    );

    // Exactly 255 characters is still a legal name.
    let edge_name = format!("{}.bin", "e".repeat(251));
    let edge = post_parts(server.port, 0, &edge_name);
    assert!(
        status_line(&edge).contains("200") && edge.contains("formKeyCount=1"),
        "a 255-character filename is within the limit: {edge}"
    );
}
