//! Common utilities for RustCFML

/// RustCFML workspace version (cfml-common inherits `version.workspace = true`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod builtin_params;
pub mod builtins_meta;
pub mod cfhttp;
pub mod charset;
pub mod clock;
pub mod component;
pub mod cycle_gc;
pub mod datetime;
pub mod dirlist;
pub mod container_size;
pub mod host_policy;
pub mod dynamic;
pub mod encodings;
pub mod equality;
pub mod key;
pub mod locale;
pub mod mem_account;
pub mod mem_guard;
pub mod logging;
pub mod name;
pub mod null_support;
pub mod numeric;
pub mod objcodec;
pub mod perf_counters;
pub mod position;
pub mod query_options;
pub mod session_cookie;
pub mod sql_colons;
pub mod stack_guard;
pub mod text;
pub mod vfs;
pub mod vm;
pub mod wildcard;
pub mod xml_dom;
