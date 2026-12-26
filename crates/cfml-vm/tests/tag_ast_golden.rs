//! Golden test for tag templates: every `.cfm`/`.cfc` under `tests/`, `examples/`
//! and `bench/` is compiled the way the VM compiles a page, and the bytecode of
//! each (line numbers, temp counters and jump targets erased) must hash to the
//! value recorded in `fixtures/tag_ast_golden.txt`.
//!
//! WHAT IT IS FOR. The bytecode a template compiles to is the contract between
//! the tag handling and everything behind it (codegen, VM, the compiled-page
//! caches). The CFML suite proves the templates still RUN; this proves they
//! still COMPILE TO THE SAME PROGRAM, so a change to how tags are read cannot
//! silently change what is generated for a tag nobody has a runtime test for.
//! The recorded values describe the CURRENT handling; they are the baseline any
//! later change to the tag front end is measured against.
//!
//! WHAT A RED RUN MEANS. A hash that moved is either a regression or an
//! intended change of the generated code. Look at what moved, then re-record it:
//!
//! ```text
//! # 1. what changed? print the fingerprint (one line per instruction) of the
//! #    templates whose path contains the substring; run it before and after the
//! #    change and diff the two outputs
//! GOLDEN_DUMP=test_cfhttp cargo test -p cfml-vm --test tag_ast_golden -- --nocapture
//!
//! # 2. accept the change for ONE template (or a directory: any path containing
//! #    the substring); every other row of the fixture is left as recorded
//! BLESS_ONLY=tests/tags/test_cfhttp.cfm cargo test -p cfml-vm --test tag_ast_golden
//!
//! # 3. re-record the whole corpus (new templates are added, removed ones dropped);
//! #    review `git diff crates/cfml-vm/tests/fixtures/tag_ast_golden.txt`
//! BLESS=1 cargo test -p cfml-vm --test tag_ast_golden
//! ```
//!
//! A fixture row is `path<TAB>ordered hash<TAB>order-independent hash[<TAB>J]`.
//! The commit that moves a row says why.
//!
//! DETERMINISM. The hash covers the instruction sequence, so it must not depend
//! on anything but the source. The few non-source inputs are erased in
//! `fingerprint` (function ids come from a process-wide counter, temporaries are
//! numbered by source offset, jump targets shift with the number of `LineInfo`
//! ops). One input cannot be erased without changing what the engine emits: a few
//! templates order a call's arguments by `HashMap` iteration (the shared
//! attribute helpers), so two compilations of the SAME source differ. Such a
//! template is recorded with a `J` (found by compiling it repeatedly when
//! recording) and is held to its order-independent hash, the hash of the sorted
//! instruction lines; every other row is held to the ordered one.

use cfml_codegen::{compiler::CfmlCompiler, BytecodeOp, BytecodeProgram};
use cfml_compiler::{parser::Parser, tag_ast, tag_parser};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect(&p, out);
        } else if matches!(p.extension().and_then(|x| x.to_str()), Some("cfm" | "cfc")) {
            out.push(p);
        }
    }
}

/// Compile a template the way `load_or_compile` (cfml-vm) does: the same decision
/// on what is a tag template, the same front end, parser and codegen. The error is
/// the message the VM would raise (without the ` in '<path>'` suffix, which would
/// make the hash depend on where the checkout lives).
fn compile(source: &str, path: &str) -> Result<BytecodeProgram, String> {
    let lower = path.to_lowercase();
    let template_ext = lower.ends_with(".cfm");
    let ast = if tag_parser::has_cfml_tags(source) || template_ext {
        tag_ast::parse_template(source, path).map_err(|f| f.0)?
    } else if source.contains(tag_parser::FENCE) {
        // A script with tag islands: the front end reads the islands.
        tag_ast::parse_script(source, path).map_err(|f| f.0)?
    } else {
        Parser::new(source.to_string())
            .parse()
            .map_err(|e| format!("Parse error [line {}, col {}]: {}", e.line, e.column, e.message))?
    };
    Ok(CfmlCompiler::new().with_source_file(Some(path.to_string())).compile(ast))
}

/// Digits of the names the lowering numbers (`__cfloop_step_17`, `__cfloopq_i_204`)
/// and function ids are erased: a temporary is numbered by its offset in the
/// text it was generated from, which moves when an unrelated line is added.
fn erase_counters(op: &str) -> String {
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(__[A-Za-z_]*_)(\d+)|gids: \[[0-9, ]*\]").unwrap());
    re.replace_all(op, |c: &regex::Captures| match c.get(1) {
        Some(prefix) => format!("{}N", prefix.as_str()),
        None => "gids: [..]".to_string(),
    })
    .into_owned()
}

/// Jump targets are instruction indices, and two correct compilations of the same
/// source can emit a different number of `LineInfo` ops (it follows statement
/// locations), shifting every target after. The op SEQUENCE is what is compared;
/// a wrong target would still show as a different sequence or fail the runner.
fn erase_jump_targets(op: &str) -> String {
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"\d+").unwrap());
    let name = op.split('(').next().unwrap_or(op);
    if name.starts_with("Jump") || name == "TryStart" || name.contains("LoopStep") || name.contains("ForLoop") {
        re.replace_all(op, "T").into_owned()
    } else {
        op.to_string()
    }
}

fn normalize_op(op: &str) -> String {
    let op = erase_jump_targets(&erase_counters(op));
    // The key list of a static struct follows attribute order too.
    if let Some(inner) = op.strip_prefix("BuildStructStatic([\"").and_then(|r| r.strip_suffix("\"])")) {
        let mut keys: Vec<&str> = inner.split("\", \"").collect();
        keys.sort();
        return format!("BuildStructStatic([\"{}\"])", keys.join("\", \""));
    }
    op
}

/// The program as a list of strings, one per instruction, line numbers erased.
fn fingerprint(program: &BytecodeProgram) -> Vec<String> {
    let mut out = Vec::new();
    for f in &program.functions {
        out.push(format!("fn {} {:?}", f.name, f.params));
        for op in &f.instructions {
            out.push(match op {
                BytecodeOp::LineInfo(..) => "LineInfo".to_string(),
                // A function's id comes from a process-wide counter, so it
                // differs between two compilations of the same source.
                BytecodeOp::DefineFunction(_) => "DefineFunction".to_string(),
                other => normalize_op(&format!("{other:?}")),
            });
        }
    }
    out
}

fn fnv(lines: &[String]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for l in lines {
        for b in l.bytes().chain(std::iter::once(b'\n')) {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}

fn sorted(v: &[String]) -> Vec<String> {
    let mut v = v.to_vec();
    v.sort();
    v
}

fn golden_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tag_ast_golden.txt")
}

/// How many times a template is recompiled to find out that its output depends
/// on `HashMap` iteration order (each compilation re-seeds every map). A template
/// with two orderings is caught with probability 1 - 2^-(N-1); a missed one
/// would fail intermittently, so N is generous (this only runs when recording).
const JITTER_RUNS: usize = 40;

type Row = (String, String, String, bool);

/// (relative path, ordered hash, order-independent hash, jitter) for each corpus
/// template, or the error the compilation reported.
fn current(detect_jitter: bool) -> (Vec<Row>, usize) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for dir in ["tests", "examples", "bench", "crates/cfml-vm/tests/fixtures/tag_loops"] {
        collect(&repo.join(dir), &mut files);
    }
    files.sort();
    assert!(files.len() > 100, "corpus not found under {repo:?}");
    let mut rows = Vec::new();
    let mut built = 0;
    for f in &files {
        let Ok(src) = std::fs::read_to_string(f) else { continue };
        // A `.cfc` is a tag template only when it has tags (the VM's rule).
        if f.extension().is_some_and(|x| x == "cfc") && !src.to_lowercase().contains("<cf") {
            continue;
        }
        let rel = f.strip_prefix(&repo).unwrap_or(f).to_string_lossy().to_string();
        let path = f.to_string_lossy().to_string();
        match compile(&src, &path) {
            Ok(program) => {
                built += 1;
                let fp = fingerprint(&program);
                if std::env::var("GOLDEN_DUMP").is_ok_and(|d| !d.is_empty() && rel.contains(&d)) {
                    println!("=== {rel}");
                    for l in &fp {
                        println!("{l}");
                    }
                }
                let a = fnv(&fp);
                let jitter = detect_jitter
                    && (0..JITTER_RUNS).any(|_| compile(&src, &path).map(|p| fnv(&fingerprint(&p)) != a).unwrap_or(false));
                rows.push((rel, format!("{a:016x}"), format!("{:016x}", fnv(&sorted(&fp))), jitter));
            }
            Err(why) => {
                if std::env::var("GOLDEN_DUMP").is_ok_and(|d| !d.is_empty() && rel.contains(&d)) {
                    println!("=== {rel}\nERROR: {why}");
                }
                let msg: Vec<String> = vec![why];
                rows.push((rel, format!("ERR:{:016x}", fnv(&msg)), "-".to_string(), false));
            }
        }
    }
    (rows, built)
}

fn row_line(r: &Row) -> String {
    format!("{}\t{}\t{}{}\n", r.0, r.1, r.2, if r.3 { "\tJ" } else { "" })
}

const HEADER: &str = "# path<TAB>ordered hash<TAB>order-independent hash<TAB>jitter (J)\n";

#[test]
fn tag_templates_match_the_golden_bytecode() {
    let bless_all = std::env::var("BLESS").is_ok_and(|v| !v.is_empty());
    let bless_only = std::env::var("BLESS_ONLY").ok().filter(|v| !v.is_empty());
    let (rows, built) = current(bless_all || bless_only.is_some());
    println!("tag templates: {built} compiled");
    let golden = golden_path();
    if bless_all {
        let mut out = String::from(HEADER);
        for r in &rows {
            out.push_str(&row_line(r));
        }
        std::fs::write(&golden, out).unwrap();
        return;
    }
    if let Some(only) = bless_only {
        // Re-record the rows whose path contains the substring; keep every other
        // row exactly as recorded (a path not recorded yet is added).
        let known = read_golden_lines(&golden);
        let mut merged: BTreeMap<String, String> = known;
        let mut touched = 0;
        for r in rows.iter().filter(|r| r.0.contains(&only)) {
            merged.insert(r.0.clone(), row_line(r));
            touched += 1;
        }
        assert!(touched > 0, "BLESS_ONLY={only}: no corpus template has that in its path");
        let mut out = String::from(HEADER);
        for l in merged.values() {
            out.push_str(l);
        }
        std::fs::write(&golden, out).unwrap();
        println!("re-recorded {touched} row(s)");
        return;
    }
    let known = read_golden(&golden);
    let mut bad = Vec::new();
    for (p, a, b, _) in &rows {
        match known.get(p) {
            None => bad.push(format!("{p}: not in the golden file (BLESS_ONLY={p} to add it)")),
            Some((ga, gb, jitter)) => {
                let ok = if *jitter { b == gb } else { a == ga };
                if !ok {
                    bad.push(format!("{p}: bytecode changed (golden {ga}, now {a}); GOLDEN_DUMP={p} shows it, BLESS_ONLY={p} accepts it"));
                }
            }
        }
    }
    for p in known.keys() {
        if !rows.iter().any(|(q, _, _, _)| q == p) {
            bad.push(format!("{p}: in the golden file but no longer in the corpus (BLESS=1 drops it)"));
        }
    }
    assert!(
        bad.is_empty(),
        "{} templates differ from the golden file:\n{}",
        bad.len(),
        bad.iter().take(25).cloned().collect::<Vec<_>>().join("\n")
    );
    assert!(built >= 1200, "only {built} templates compiled: is the corpus incomplete?");
}

fn read_golden_lines(path: &Path) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for l in std::fs::read_to_string(path).unwrap_or_default().lines() {
        if l.starts_with('#') || l.trim().is_empty() {
            continue;
        }
        if let Some(p) = l.split('\t').next() {
            m.insert(p.to_string(), format!("{l}\n"));
        }
    }
    m
}

fn read_golden(path: &Path) -> BTreeMap<String, (String, String, bool)> {
    let mut m = BTreeMap::new();
    for l in std::fs::read_to_string(path).unwrap_or_default().lines() {
        if l.starts_with('#') || l.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() >= 3 {
            m.insert(f[0].to_string(), (f[1].to_string(), f[2].to_string(), f.get(3) == Some(&"J")));
        }
    }
    m
}
