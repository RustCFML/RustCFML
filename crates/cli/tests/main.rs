//! Single integration-test binary for rustcfml-cli.
//!
//! Every file below used to be its own `tests/<name>.rs` target: a separate
//! crate compile and a separate link of the whole CLI dependency tree. They are
//! modules of ONE target now (`autotests = false` in Cargo.toml), so there is one
//! compile + one link. Files stay in place; the shared helper is `mod common`
//! here and each file reaches it with `use crate::common;`.
//!
//! Tests of different modules run as threads of one process, so nothing in a
//! module may touch PROCESS-WIDE state (env vars, cwd, exported symbols). The
//! audit found none: every test drives a `rustcfml` child process, takes its
//! port from the ready banner (`--port 0`) and uses temp paths keyed by a
//! per-file prefix. A new `tests/<name>.rs` is NOT picked up automatically: add
//! `mod <name>;` here.

mod common;

mod abstract_final_warm_cache;
mod admin_endpoint_gating;
mod app_scope_abort_persist;
mod cfexecute_signals;
mod cold_app_create;
mod concurrent_fn_registry;
#[cfg(feature = "coverage")]
mod coverage_fixtures;
#[cfg(feature = "coverage")]
mod coverage_provider;
#[cfg(feature = "coverage")]
mod coverage_recompile;
#[cfg(feature = "coverage")]
mod coverage_requests;
#[cfg(feature = "coverage")]
mod coverage_review;
// Without the `coverage` feature the same binary must refuse a request for coverage.
#[cfg(not(feature = "coverage"))]
mod coverage_absent;
mod datasource_default_bare_query;
mod datasource_pool_idle_sweep;
mod debug_memory_panel;
mod expandpath_symlink;
mod ext_dispatch;
mod graceful_shutdown;
mod java_collection_self_cycle;
mod licenses_flag;
mod lossy_output;
mod max_memory;
mod mcp_auth;
mod mcp_auth_hook;
mod mcp_bundled;
mod mcp_client;
mod mcp_http;
mod mcp_stdio;
mod multipart_limits;
mod pagepool_clear_production;
mod production_super_mapping;
mod request_body_limit;
mod request_timeout;
mod sandbox_confinement;
mod security_policy;
mod server_hardening;
mod server_host_bind;
mod system_exit;
mod thread_alloc_gc;
mod thread_ceiling;
mod upload_streaming;
mod websocket_raw;
mod websocket_sio_compat;
mod websocket_sio_wrapper;
mod websocket_socketio;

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
