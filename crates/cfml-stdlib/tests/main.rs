//! Single integration-test binary for cfml-stdlib.
//!
//! Each file below used to be its own `tests/<name>.rs` target: a separate
//! crate compile and a separate link of the whole cfml-stdlib dependency tree.
//! They are modules of ONE target now (`autotests = false` in Cargo.toml).
//!
//! Tests of different modules run as threads of one process. Audited for
//! process-wide state: `dynamic_driver` uses the process-global datasource
//! registry but gives every test its own datasource name; the mysql_* files
//! only read `RUSTCFML_MYSQL_TEST_URL` and use per-pid temp names; nobody
//! mutates env vars, the cwd, or binds fixed ports. So every file can share a
//! process and none needs its own `[[test]]` entry.
//!
//! A new `tests/<name>.rs` is NOT picked up automatically: add `mod <name>;`
//! here (or a `[[test]]` entry in Cargo.toml if it needs its own process).

mod dynamic_driver;
// `tests/markdown_spec/` (fixture directory) shares its name with the module
// file, which makes a plain `mod markdown_spec;` ambiguous.
#[path = "markdown_spec.rs"]
mod markdown_spec;
mod mysql_column_types;
mod mysql_dead_connection_recovery;
mod mysql_load_data_infile;
mod mysql_query_timeout;
mod mysql_session_var_persistence;
mod mysql_tls;

/// A file under `tests/` runs only if it is a module above or its own
/// `[[test]]` target in Cargo.toml (`autotests = false`). This fails when one
/// is neither, so a new test file cannot be silently left out.
#[test]
fn every_test_file_is_listed() {
    let main = include_str!("main.rs");
    let manifest = include_str!("../Cargo.toml");
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut unlisted = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("tests directory").flatten() {
        let path = entry.path();
        if path.extension().and_then(|x| x.to_str()) != Some("rs") {
            continue;
        }
        let stem = path.file_stem().unwrap_or_default().to_string_lossy().to_string();
        if stem == "main" {
            continue;
        }
        let is_module = main.lines().any(|l| l.trim() == format!("mod {stem};"));
        let is_target = manifest.contains(&format!("\"tests/{stem}.rs\""));
        if !is_module && !is_target {
            unlisted.push(stem);
        }
    }
    unlisted.sort();
    assert!(
        unlisted.is_empty(),
        "tests/*.rs not run by any target: {unlisted:?}. Add `mod <name>;` to tests/main.rs, \
         or a [[test]] entry in Cargo.toml if the file needs its own process."
    );
}
