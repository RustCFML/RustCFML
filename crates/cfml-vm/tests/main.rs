//! Single integration-test binary for cfml-vm.
//!
//! Every file below used to be its own `tests/<name>.rs` target: cargo compiled
//! each as a separate crate and linked the whole cfml-vm dependency tree into a
//! separate executable (one link of a debuginfo-heavy binary per file). They are modules
//! of ONE target now, so there is one compile + one link.
//!
//! Tests of different modules run as threads of one process, so a test that
//! mutates PROCESS-WIDE state cannot live here. Those stay separate targets
//! (declared in Cargo.toml, `autotests = false`):
//!   * `foreign_abi`, `foreign_cfml_calls`, `foreign_file_changes`, `foreign_old_host`,
//!     `foreign_tags` —
//!     each declares a loadable module with `module!`, which exports the
//!     unmangled C symbol `rustcfml_module_decl`; two of them in one binary is a
//!     duplicate-symbol error.
//!   * `template_case_insensitive` — `set_current_dir` (changes the cwd under
//!     every concurrently running test).
//!   * `coverage`, `coverage_property`, `coverage_tag_statements` — call
//!     `coverage::enable()`, which flips the process-wide coverage flag and so
//!     changes how every other test's templates compile.
//!   * `foreign_tags_poc` — declares a loadable module with `module!` (same
//!     duplicate-symbol reason as the `foreign_*` targets above).
//!   * `tag_ast_golden` — compiles the whole corpus of `.cfm`/`.cfc` files and is run
//!     on its own with `--test tag_ast_golden` (environment switches `BLESS*`, `GOLDEN_DUMP`).
//!   * `gc_instance_scope_not_pinned` — arms/enables the global cycle collector
//!     and asserts on its process-wide `persistent_tracked()` count.
//!
//! A new `tests/<name>.rs` is NOT picked up automatically: add `mod <name>;`
//! here (or a `[[test]]` entry in Cargo.toml if it needs its own process).

mod application_function_cache;
mod application_isdefined_lifecycle;
mod application_pc_appscope;
mod application_settings_null_support;
mod application_start_retry;
mod application_stop;
mod builtin_name_casing;
mod builtin_tables;
mod capture_unwind;
mod cfconfig_context_mappings;
mod cfcontent_binary_file;
mod cfcookie_expires;
mod cfcookie_path_samesite;
mod cfcookie_secure_httponly_expr;
mod cfdirectory_mapping;
mod cfloop_array_index;
mod class_cache_across_requests;
mod component_mapping;
mod component_metadata_freshness;
mod component_method_named_args;
mod component_method_precedence;
mod custom_tag;
mod globals_overlay;
mod host_mutation_ratchet;
mod intercept_declaration_guard;
mod lazy_session;
mod lifecycle_target_page;
mod native_chain_writeback;
mod nested_transaction_joins_outer;
mod null_support_modes;
mod numeric_semantics;
mod onabort_cflocation;
mod scalar_len;
mod session_data_only;
mod session_nested_writeback;
mod session_reaper_queue;
mod session_store_read_amplification;
mod session_writeback;
mod static_block_throws;
mod string_member_regex;
mod tag_frontend_fixes;
mod tag_frontend_review_fixes;
mod tag_positions;
mod web_scopes_golden;
mod xreq_appscope_dispatch;
mod xreq_exists_cache;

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
