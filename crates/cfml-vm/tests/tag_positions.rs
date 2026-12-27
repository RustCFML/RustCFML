//! Characterization of source positions through the tag pipeline (PR 1 of the
//! tag-front-end / coverage train).
//!
//! Every fixture under `fixtures/positions/` marks the statements it cares
//! about with a `probe("name")` call on a single source line. The test runs
//! the same pipeline the VM uses (tag preprocessor -> parser -> codegen), finds
//! the `LineInfo` in force when each probe call is emitted, and compares that
//! with the line the probe is written on in the file.
//!
//! Today the tag preprocessor rewrites tags into longer CFScript, so lines
//! drift (see `known_drift.txt`). That file is a RATCHET:
//!   * a probe that drifts and is NOT listed fails the test (new regression);
//!   * a probe that is listed but now reports the right line fails the test
//!     (delete it from the list — progress must be locked in).
//! `BLESS=1 cargo test -p cfml-vm --test integration tag_positions` rewrites the list.

use cfml_codegen::{compiler::CfmlCompiler, BytecodeOp};
use cfml_compiler::{parser::Parser, tag_parser};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/positions")
}

/// Same decision as `compile_file_cached_with_disk_cache` in cfml-vm.
fn to_script(source: &str, path: &str) -> String {
    let lower = path.to_lowercase();
    let template_ext = lower.ends_with(".cfm");
    if tag_parser::has_cfml_tags(source) || template_ext {
        tag_parser::tags_to_script_marked_at(source, path).expect("tag preprocess")
    } else if source.contains(tag_parser::FENCE) {
        tag_parser::script_islands_marked_at(source, path).expect("tag islands")
    } else {
        source.to_string()
    }
}

/// probe name -> line reported by the compiled program.
fn reported_lines(source: &str, path: &str) -> BTreeMap<String, usize> {
    let script = to_script(source, path);
    let ast = Parser::new(script).parse().expect("parse");
    lines_of(CfmlCompiler::new().compile(ast))
}

/// Same, through the tag front-end (falling back to the preprocessor for what
/// it does not take on).
fn reported_lines_front_end(source: &str, path: &str) -> BTreeMap<String, usize> {
    // The front-end only sees what the VM would send through the tag path.
    let tag_path = tag_parser::has_cfml_tags(source) || path.to_lowercase().ends_with(".cfm");
    match tag_path.then(|| cfml_compiler::tag_ast::parse_template(source, path)) {
        Some(Ok(ast)) => lines_of(CfmlCompiler::new().compile(ast)),
        // A fixture the front-end refuses would pass this test on the old path.
        Some(Err(e)) => panic!("{path}: the front-end did not take it on: {}", e.0),
        None => reported_lines(source, path),
    }
}

fn lines_of(program: cfml_codegen::BytecodeProgram) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for func in &program.functions {
        let mut line = 0usize;
        let mut ops = func.instructions.iter().peekable();
        while let Some(op) = ops.next() {
            if let BytecodeOp::LineInfo(l, _) = op {
                line = *l;
                continue;
            }
            if format!("{op:?}").eq_ignore_ascii_case("LoadGlobal(\"probe\")") {
                if let Some(next) = ops.peek() {
                    let dbg = format!("{next:?}");
                    if let Some(name) = dbg.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")) {
                        out.entry(name.to_string()).or_insert(line);
                    }
                }
            }
        }
    }
    out
}

/// probe name -> 1-based line it is written on (CRLF-safe).
fn source_lines(source: &str) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for (i, text) in source.lines().enumerate() {
        let mut rest = text;
        while let Some(p) = rest.find("probe(\"") {
            let tail = &rest[p + 7..];
            if let Some(end) = tail.find('"') {
                out.entry(tail[..end].to_string()).or_insert(i + 1);
                rest = &tail[end..];
            } else {
                break;
            }
        }
    }
    out
}

#[test]
fn tag_pipeline_positions_ratchet() {
    let dir = fixtures_dir();
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| matches!(p.extension().and_then(|e| e.to_str()), Some("cfm" | "cfc")))
        .collect();
    files.sort();

    let (mut total, mut drift_keys, mut report) = (0usize, Vec::new(), String::new());
    let mut missing = Vec::new();
    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let source = std::fs::read_to_string(f).unwrap();
        let expected = source_lines(&source);
        let got = reported_lines(&source, &f.to_string_lossy());
        for (probe, want) in &expected {
            total += 1;
            match got.get(probe) {
                None => missing.push(format!("{name}:{probe}")),
                Some(l) if l != want => {
                    drift_keys.push(format!("{name}:{probe}"));
                    report.push_str(&format!("  {name}:{probe}  source line {want}, reported {l} ({:+})\n", *l as i64 - *want as i64));
                }
                Some(_) => {}
            }
        }
    }
    println!("positions: {total} probes, {} drifting\n{report}", drift_keys.len());
    assert!(missing.is_empty(), "probes not found in compiled output: {missing:?}");

    let list = dir.join("known_drift.txt");
    drift_keys.sort();
    if std::env::var("BLESS").is_ok() {
        std::fs::write(&list, drift_keys.join("\n") + "\n").unwrap();
        return;
    }
    let known: Vec<String> = std::fs::read_to_string(&list)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect();
    let new: Vec<_> = drift_keys.iter().filter(|k| !known.contains(k)).collect();
    let fixed: Vec<_> = known.iter().filter(|k| !drift_keys.contains(k)).collect();
    assert!(new.is_empty(), "NEW position drift (regression): {new:?}");
    assert!(
        fixed.is_empty(),
        "these probes are now exact — remove them from known_drift.txt: {fixed:?}"
    );
}

/// The tag front-end must put every probe on its own line; there is no ratchet
/// list for it.
#[test]
fn tag_front_end_positions_are_exact() {
    let dir = fixtures_dir();
    let mut drift = Vec::new();
    for e in std::fs::read_dir(&dir).unwrap() {
        let f = e.unwrap().path();
        if !matches!(f.extension().and_then(|e| e.to_str()), Some("cfm" | "cfc")) {
            continue;
        }
        let source = std::fs::read_to_string(&f).unwrap();
        let got = reported_lines_front_end(&source, &f.to_string_lossy());
        for (probe, want) in source_lines(&source) {
            if got.get(&probe) != Some(&want) {
                drift.push(format!("{}:{probe} want {want} got {:?}", f.file_name().unwrap().to_string_lossy(), got.get(&probe)));
            }
        }
    }
    assert!(drift.is_empty(), "front-end position drift: {drift:#?}");
}
