//! The active `nullSupport` mode for the request running on this thread.
//!
//! `nullSupport` is per application (`this.nullSupport`, falling back to the
//! server's `runtime.nullSupport`), so it cannot be a process global: a serve-mode
//! process hosts several applications. The VM owns the authoritative flag
//! (`CfmlVirtualMachine::null_support`, a plain `bool` read by the hot paths) and
//! mirrors it here whenever it changes, so that the pure builtins — which have no
//! VM handle (`structKeyExists`, `isDefined`, …) — can ask the same question.
//! Only the cold, null-specific branches of those builtins read it.

use std::cell::Cell;

thread_local! {
    static NULL_SUPPORT: Cell<bool> = const { Cell::new(false) };
}

/// Publish the active mode for this thread.
pub fn set(enabled: bool) {
    NULL_SUPPORT.with(|c| c.set(enabled));
}

/// Is `nullSupport` on for the request running on this thread?
#[inline]
pub fn enabled() -> bool {
    NULL_SUPPORT.with(|c| c.get())
}
