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
