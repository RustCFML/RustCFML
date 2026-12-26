//! Source positions through the tag front-end.
//!
//! Every fixture under `fixtures/positions/` marks the statements it cares
//! about with a `probe("name")` call on a single source line. The test builds
//! each fixture the way the VM does (tag front-end for a template or a script
//! with tag islands), finds the `LineInfo` in force when each probe call is
//! emitted, and compares it with the line the probe is written on. There is no
//! list of tolerated drift: every probe must be exact.

use cfml_codegen::{compiler::CfmlCompiler, BytecodeOp};
use cfml_compiler::{parser::Parser, tag_parser};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/positions")
}

/// The lines the compiled program reports, built the way the VM builds `source`
/// (the same decision as `compile_file`): a tag template through the tag
/// front-end, a script with tag islands through `parse_script`, other script as is.
fn reported_lines_front_end(source: &str, path: &str) -> BTreeMap<String, usize> {
    let tag_path = tag_parser::has_cfml_tags(source) || path.to_lowercase().ends_with(".cfm");
    let ast = if tag_path {
        cfml_compiler::tag_ast::parse_template(source, path)
    } else if source.contains(tag_parser::FENCE) {
        cfml_compiler::tag_ast::parse_script(source, path)
    } else {
        Ok(Parser::new(source.to_string()).parse().expect("parse"))
    };
    lines_of(CfmlCompiler::new().compile(ast.unwrap_or_else(|e| panic!("{path}: the front-end did not take it on: {}", e.0))))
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
