//! Common utilities for RustCFML

/// RustCFML workspace version (cfml-common inherits `version.workspace = true`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

// Defined in `cfml-source` (the front ends need them without all of this
// crate); re-exported so every path through `cfml_common` is unchanged.
pub use cfml_source::{position, query_options};

pub mod builtin_params;
pub mod builtins_meta;
pub mod cfmstr;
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
pub mod typed_array;
pub mod encodings;
pub mod equality;
pub mod key;
pub mod locale;
pub mod mem_account;
pub mod mem_guard;
pub mod nocase;
pub mod logging;
pub mod name;
pub mod null_support;
pub mod numeric;
pub mod objcodec;
pub mod perf_counters;
pub mod session_cookie;
pub mod sql_colons;
pub mod stack_guard;
pub mod text;
pub mod utf16;
pub mod vfs;
pub mod vm;
pub mod wildcard;
pub mod xml_dom;

/// At or below this many items, `removeDuplicates`/`listRemoveDuplicates` scan
/// the seen keys linearly instead of building a `HashSet` (measured: a hash set
/// costs ~20% more at 10 items and wins above ~30). Shared by the stdlib and
/// the VM, which both implement a de-duplication.
pub const DEDUP_LINEAR_MAX: usize = 16;
