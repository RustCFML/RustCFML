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
