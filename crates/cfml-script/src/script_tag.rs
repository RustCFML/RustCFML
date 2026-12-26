//! Script-form tags as written, for the value layer (`astFromString`).
//!
//! A script statement such as `param name="x" default=1;`, `lock name="l" { }` or `setting
//! requesttimeout=60;` is lowered by the parser to scaffolding the compiler runs (an `if`, a
//! `try`, a `__cf*` call). Lucee reports such a statement as one `CFMLTag` node with positioned
//! `Attribute` children. The scaffolding stays what the compiler compiles; this module carries
//! what the SOURCE said (the tag name, each attribute with its location and value, the tag's
//! extent) next to it, so `ast_value` can report the tag without parsing the scaffolding back.
//!
//! Nothing here is read by codegen. The parser records a [`ScriptTag`] only while a recorder
//! is active ([`collect`]); the value layer is the only one that activates it, so compiling
//! a file costs nothing extra.

use cfml_ast::ast::SourceAttribute;
use cfml_source::position::SourceLocation;
use std::cell::RefCell;

/// How the lowered statement holds the tag's body (what `ast_value` peels to find it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lowering {
    /// A call (`__cfsetting({..})`, `__cfabort()`), a `param` default assignment: no body.
    Bodyless,
    /// `__cfthread_run(name, function() { body })`.
    ThreadRun,
    /// `Output { if (__cflock_start(..)) { try { body } finally { __cflock_end } } }`.
    Lock,
    /// `Output { __cfsavecontent_start(); body; x = __cfsavecontent_end(); }`.
    Savecontent,
    /// `Output { __cftag_start(..); [body]; __cftag_end(); }`; `has_body` is whether a `{ }` was written.
    Extension { has_body: bool },
}

/// A script-form tag, keyed by the extent of the statement it was lowered to.
#[derive(Debug, Clone)]
pub struct ScriptTag {
    /// Lower-case, without the `cf` prefix (`param`, `lock`, `setting`).
    pub name: String,
    /// The lowered statement's extent (the key `ast_value` looks it up by).
    pub statement: (u32, u32),
    /// The tag node's extent, as Lucee reports it.
    pub extent: SourceLocation,
    pub attributes: Vec<SourceAttribute>,
    pub lowering: Lowering,
}

/// A tag island (```` ```<cfset x = 1>``` ````) of the source, by code point: what
/// Lucee reports as a `TagIsland` node. The island's statements are spliced into the
/// script around it, so the lowered tree no longer says where it stood.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TagIsland {
    /// The tag source inside the fences: `inner.0` is just after the opening fence,
    /// `inner.1` at the closing one.
    pub inner: (u32, u32),
    /// Just after the closing fence.
    pub end: u32,
    /// Whether `#expr#` in the island's text is interpolated (the script stands in a `<cfoutput>`).
    pub output: bool,
}

/// What a recording saw: the script-form tags and the tag islands.
#[derive(Debug, Default)]
pub struct Recorded {
    pub tags: Vec<ScriptTag>,
    pub islands: Vec<TagIsland>,
}

thread_local! {
    static RECORDER: RefCell<Option<Recorded>> = const { RefCell::new(None) };
}

/// Whether a recorder is active on this thread (the parser skips the work otherwise).
pub fn recording() -> bool {
    RECORDER.with(|r| r.borrow().is_some())
}

pub(crate) fn record(tag: ScriptTag) {
    RECORDER.with(|r| {
        if let Some(v) = r.borrow_mut().as_mut() {
            v.tags.push(tag);
        }
    });
}

/// Records a tag island, while a recorder is active (the tag front end calls this).
pub fn record_island(island: TagIsland) {
    RECORDER.with(|r| {
        if let Some(v) = r.borrow_mut().as_mut() {
            v.islands.push(island);
        }
    });
}

/// Runs `f` with a recorder active and returns its result with every script-form tag and
/// tag island the parsers it ran recorded.
pub fn collect<T>(f: impl FnOnce() -> T) -> (T, Recorded) {
    let outer = RECORDER.with(|r| r.borrow_mut().replace(Recorded::default()));
    let out = f();
    let rec = RECORDER.with(|r| std::mem::replace(&mut *r.borrow_mut(), outer)).unwrap_or_default();
    (out, rec)
}
