//! CFML Code Generator - AST to bytecode

use cfml_common::position::SourceLocation;
use cfml_compiler::ast::*;

// Coverage probes. The real module needs the `coverage` feature; without it a module with the
// same methods stands in, each an empty `#[inline(always)]` function, so the call sites in this
// file are identical in both builds and compile to nothing in the one without coverage.
#[cfg(feature = "coverage")]
#[path = "coverage.rs"]
mod coverage;
#[cfg(not(feature = "coverage"))]
#[path = "coverage_off.rs"]
mod coverage;
pub use cfml_common::name::Name;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

/// Per-`loop file=` id, so the synthesised handle/line temporaries are unique
/// across nested and sibling file loops.
static NEXT_FILE_LOOP_ID: AtomicU32 = AtomicU32::new(0);

/// Process-global monotonic counter assigning every compiled `BytecodeFunction`
/// a unique, stable `global_id`. The id is stable for the lifetime of a cached
/// program (the VM's bytecode cache reuses the same `Arc`s), so a stored
/// function reference resolves through the VM's function registry identically on
/// every request and under any program swap — identity never depends on a
/// per-request program-table layout, which is what makes the stale-index bug
/// class (cross-request dispatch and the issue #70 intra-request swap) impossible
/// by construction.
static NEXT_GLOBAL_FN_ID: AtomicU32 = AtomicU32::new(0);

/// Allocate the next process-global function id.
/// How many function ids have been handed out. Diagnostic only
/// (`RUSTCFML_CACHE_CENSUS`): this counter only rises, so its per-reinit delta
/// is a direct count of functions COMPILED by that reinit.
pub fn global_fn_ids_issued() -> u32 {
    NEXT_GLOBAL_FN_ID.load(Ordering::Relaxed)
}

/// Set once any compiled function declares `abstract` / `final` (keyword form
/// or `modifier=` attribute). The class-link checks for abstract/final
/// functions consult it, so a process that never declares either pays nothing
/// per component instantiation.
static ANY_FN_MODIFIER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether any function declaring an `abstract` / `final` modifier has been
/// compiled in this process.
pub fn any_function_modifier() -> bool {
    ANY_FN_MODIFIER.load(Ordering::Relaxed)
}

/// Record that a function with an `abstract` / `final` modifier exists in this
/// process without compiling it: a function loaded from the bytecode cache
/// never passes through `finalize()`, so the disk-cache loader calls this.
pub fn note_function_modifier() {
    ANY_FN_MODIFIER.store(true, Ordering::Relaxed);
}

pub fn next_global_fn_id() -> u32 {
    NEXT_GLOBAL_FN_ID.fetch_add(1, Ordering::Relaxed)
}

/// CFML built-in scope names that resolve through the VM's scope chain
/// rather than the locals map. `<name>.foo` for any of these should NOT
/// route through the LoadLocalProperty peephole, because the VM would
/// miss the fallback lookups (globals, __variables, etc.).
fn is_reserved_scope_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "variables"
            | "local"
            | "arguments"
            | "this"
            | "super"
            | "request"
            | "application"
            | "server"
            | "session"
            | "cgi"
            | "url"
            | "form"
            | "cookie"
            | "client"
            | "thread"
            | "cfthread"
            | "attributes"
            | "caller"
            | "flash"
            | "thistag"
            | "static"
    )
}

fn int_lit(e: &Expression) -> Option<i64> {
    if let Expression::Literal(lit) = e {
        if let LiteralValue::Int(n) = lit.value {
            return Some(n);
        }
    }
    None
}

/// Helper function to capitalize the first letter of a string
fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    chars.next().map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_else(String::new)
        + &s[1..]
}

/// A struct-literal key in the nested-build tree: either a static literal
/// segment (from an identifier/quoted/dotted key) or a key that must be
/// evaluated at runtime (a computed `{ "#k#" = v }` key). Computed keys only
/// ever appear at the top level (they can't be a dotted nesting prefix).
enum StructKey {
    Static(String),
    Computed(Expression),
}

/// Node in the ordered tree used to compile a struct literal that contains
/// dotted-path keys (`{ a.b = 1, a.c = 2 }` → `{ a: { b: 1, c: 2 } }`). A leaf
/// carries the value expression; a branch carries ordered child segments.
enum StructKeyNode {
    Leaf(Expression),
    Branch(Vec<(StructKey, StructKeyNode)>),
}

/// One open body in [`CfmlCompiler::tag_pair_stack`].
#[derive(Debug, Clone, Copy)]
enum TagPair {
    /// A custom tag with a body; the instruction index its `TagLoopBack` rewinds to.
    Custom(usize),
    /// An output capture. `finally_depth` is `finally_stack.len()` when it
    /// opened: a `finally` above that depth runs INSIDE the capture, so a jump
    /// out of both runs it before the capture is abandoned.
    ///
    /// `keep` is set (to the start call's location) for a capture whose text is
    /// page output held back only to be rewritten, not captured for a variable:
    /// `<cfprocessingdirective suppresswhitespace>`, opened by
    /// `__cfsavecontent_start("cfprocessingdirective", true)`. A jump out of it writes what the body has
    /// produced so far (collapsed), where a plain capture drops it.
    Capture { finally_depth: usize, try_depth: usize, keep: Option<SourceLocation> },
}

pub struct CfmlCompiler {
    pub program: BytecodeProgram,
    /// Stack of (break_placeholder_indices, continue_placeholder_indices,
    /// is_loop, open_tag_pairs_at_entry) for loops and `switch` blocks.
    /// `is_loop` is true for real loops and false for `switch`: `break` targets
    /// the nearest frame (loop OR switch, C-style), but `continue` must skip
    /// `switch` frames and target the enclosing loop.
    ///
    /// `open_tag_pairs_at_entry` is `tag_pair_stack.len()` when the frame was
    /// entered. A `break`/`continue` must abandon exactly the custom-tag pairs
    /// opened INSIDE the frame and still open at the jump site — the difference
    /// between that depth and the current one.
    /// The 5th element is `finally_stack.len()` when the frame was entered:
    /// a `break`/`continue` runs the finallys opened INSIDE the frame (a
    /// `transaction { }` / `lock { }` / `try/finally` the jump escapes) before
    /// jumping, exactly as a `return` does. Skipping them left a transaction
    /// neither committed nor rolled back (GH #308).
    loop_stack: Vec<(Vec<usize>, Vec<usize>, bool, usize, usize, usize, Option<String>)>,
    /// Bodies currently open in the statement stream, innermost last: custom
    /// tags (the instruction index of the pair's body, pushed by a lowered
    /// `__cfcustomtag_start(...)` statement and popped by its matching
    /// `__cfcustomtag_end()`) and output captures (`<cfsavecontent>`, `<cfsilent>`,
    /// a query or mail body: pushed when the `__cfsavecontent_start(...)` call is
    /// compiled, popped with its `__cfsavecontent_end()`). A `break`/`continue`
    /// abandons the ones it jumps out of. Saved/restored across nested function
    /// bodies so a UDF declared inside a body never sees the enclosing pair.
    tag_pair_stack: Vec<TagPair>,
    /// Stack of enclosing `finally` bodies (one entry per enclosing
    /// try-with-finally / `lock {}`, innermost last). A `return` must run ALL of
    /// them (innermost first) before the Return op exits the function, since the
    /// runtime Return op does not run finallys; a `rethrow` in a catch runs the
    /// innermost (its own try's) finally before propagating.
    finally_stack: Vec<Vec<Statement>>,
    /// One entry per `try` whose BODY is currently being compiled (innermost
    /// last): `finally_stack.len()` just before that try's own finally was
    /// pushed, and whether it has a finally (which then sits at that index). Each such try has a live runtime handler (`TryStart`) that only
    /// the fall-through path's `TryEnd` removes, so a `break`/`continue` that
    /// leaves the body must emit the `TryEnd` itself or the handler leaks and
    /// catches an unrelated later exception. A catch body is not tracked: its
    /// handler is already consumed. Isolated per function body like
    /// `finally_stack`. The 6th `loop_stack` element is this stack's length
    /// when the frame was entered.
    open_tries: Vec<(usize, bool)>,
    /// `finally_stack` index of the finally whose try currently has its CATCH
    /// bodies wrapped in a handler (see compile_try). A `rethrow` of that try
    /// must not run the finally inline: re-raising reaches the handler, which does.
    catch_region_finally: Vec<usize>,
    /// Counter for the function locals that hold an in-flight error while a
    /// finally body runs.
    finally_exc_counter: usize,
    /// Coverage probe state (a zero-sized type, never read, without the `coverage` feature).
    #[cfg_attr(not(feature = "coverage"), allow(dead_code))]
    cov: coverage::CovState,
    /// Names of the catch variables for the enclosing catch clauses currently
    /// being compiled (innermost last). GH #244: `rethrow` re-raises the
    /// exception caught by its enclosing catch clause; the runtime
    /// `last_exception` register can have been clobbered by a nested try/catch
    /// in the same catch body, so before emitting `Rethrow` we reset
    /// `last_exception` from this variable (which holds the full cfcatch struct).
    catch_var_stack: Vec<String>,
    /// Nesting depth of function-body compilation. 0 means page-scope; inside any
    /// UDF or CFC method this is > 0. Used to gate the `variables.x` peephole:
    /// at page scope `variables.x` is a read of globals (LoadGlobal semantics),
    /// but inside a function body `variables` refers to the local-scope merge or
    /// a CFC's `__variables` struct — different semantics entirely.
    function_depth: usize,
    /// Nesting depth of code that owns a function `local` scope (GH #351).
    ///
    /// Bumped by declared functions AND by closure / arrow bodies, which
    /// `function_depth` deliberately does not track. `local` is a reserved SCOPE
    /// name only where this is > 0; at page level and in a CFC
    /// pseudo-constructor it is an ordinary variable, exactly as on Lucee.
    local_scope_depth: usize,
    /// Declared `localMode` of the function currently being compiled. Used so
    /// that closures defined inside that function inherit its declared mode
    /// when the closure itself doesn't carry an explicit attribute. `None` =
    /// at page scope or inside a function that didn't declare its mode (the
    /// closure also inherits `None` and falls back to the application
    /// default at runtime).
    current_fn_local_mode: Option<bool>,
    /// Set while compiling the bodies of a component's methods (the `for func
    /// in &component.functions` loop in [`compile_component`]). Stamped onto
    /// the resulting `BytecodeFunction.is_component_method` so the VM's
    /// DefineFunction op skips the builtin-collision guard for methods. Lucee
    /// allows `obj.canonicalize()` etc.
    in_component_method: bool,
    /// Compiling a component's pseudo-constructor body (where `this` always exists).
    in_component_body: bool,
    /// Reused instruction buffers for function bodies (a stack: closures and
    /// nested functions compile while their parent's buffer is in use). A body
    /// is built in a warm buffer and copied out once at its exact size, instead
    /// of growing a fresh Vec by doubling and then `shrink_to_fit`-copying it —
    /// the largest code-generation allocation for a big component.
    instr_scratch: Vec<Vec<BytecodeOp>>,
    /// Set by a caller that compiles an assignment as a statement of its own,
    /// so the assignment leaves nothing on the stack. Anywhere else an
    /// assignment is an expression and leaves its value.
    discard_assign_value: bool,
    /// Source file path this program is being compiled from, stamped onto every
    /// `BytecodeFunction` so app-scope functions carry a stable, serializable
    /// identity. `None` for in-memory/CLI direct compiles.
    source_file: Option<String>,
}

impl BytecodeFunction {
    /// The parameter names as interned [`Key`](cfml_common::key::Key)s, built
    /// on first call and cached for the life of the function. Use this — not
    /// `params` — anywhere a parameter name is used to probe or seed a scope.
    #[inline]
    pub fn param_keys(&self) -> &[cfml_common::key::Key] {
        self.param_keys_arc()
    }

    /// Is `k` one of this function's declared parameters? Compares through the
    /// interned keys — a u64 hash test per parameter, no case folding of the
    /// probe — where `params.iter().any(eq_ignore_ascii_case)` folded the name
    /// against every parameter on every call.
    #[inline]
    pub fn has_param_key(&self, k: &cfml_common::key::Key) -> bool {
        self.param_keys().iter().any(|p| p == k)
    }

    /// The function's name as a shared string (see `name_shared`).
    #[inline]
    pub fn name_arc(&self) -> std::sync::Arc<str> {
        self.name_shared
            .get_or_init(|| std::sync::Arc::from(self.name.as_str()))
            .clone()
    }

    /// The defining source file as a shared string (see `source_file_shared`).
    #[inline]
    /// Borrow of the shared defining-file handle (no refcount traffic).
    pub fn source_file_arc_ref(&self) -> Option<&std::sync::Arc<str>> {
        self.source_file_shared
            .get_or_init(|| self.source_file.as_deref().map(std::sync::Arc::from))
            .as_ref()
    }

    pub fn source_file_arc(&self) -> Option<std::sync::Arc<str>> {
        self.source_file_shared
            .get_or_init(|| self.source_file.as_deref().map(std::sync::Arc::from))
            .clone()
    }

    /// The same keys as a shared handle, for a per-frame structure that must
    /// outlive the borrow of `self` (the frame's inherited-key tracker).
    #[inline]
    pub fn param_keys_arc(&self) -> &std::sync::Arc<[cfml_common::key::Key]> {
        self.param_keys.get_or_init(|| {
            self.params
                .iter()
                .map(cfml_common::key::Key::new)
                .collect::<Vec<_>>()
                .into()
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct BytecodeProgram {
    pub functions: Vec<Arc<BytecodeFunction>>,
    /// The template classes this file declares (`class Dog { … }` among other
    /// code, BoxLang-style). Each is compiled as a CFC program of its own, under
    /// the synthetic path `<file>$<Name>`, and the VM builds instances from it
    /// exactly as it does from a `.cfc` — so statics, inheritance, accessors,
    /// metadata and the abstract/final checks behave the same.
    pub template_classes: Arc<[TemplateClass]>,
}

/// One template class: see `BytecodeProgram::template_classes`.
#[derive(Debug, Clone)]
pub struct TemplateClass {
    /// The declared name, as written.
    pub name: String,
    /// `<declaring file>$<name>` — the class's identity (its `__source_file`,
    /// cache key and the base for resolving its own `extends`).
    pub path: Arc<str>,
    pub program: Arc<BytecodeProgram>,
}

#[derive(Debug, Clone)]
pub struct BytecodeFunction {
    pub name: String,
    pub params: Vec<String>,
    /// v0.599 — the parameter names as interned map keys, built once on first
    /// use and shared for the life of the function. Parameter binding and the
    /// return-time write-back scan both probe `locals` once per parameter per
    /// call; going through these means neither hashes, and binding inserts by
    /// cloning a key instead of allocating a `String`.
    pub param_keys: std::sync::OnceLock<std::sync::Arc<[cfml_common::key::Key]>>,
    /// `name` / `source_file` as shared strings, built once: every call frame
    /// records both for stack traces, and cloning them as `String`s was three
    /// allocations per call.
    pub name_shared: std::sync::OnceLock<std::sync::Arc<str>>,
    pub source_file_shared: std::sync::OnceLock<Option<std::sync::Arc<str>>>,
    /// Whether the body can observe the `arguments` scope (bare load, string
    /// form, include, custom tag) — decides the eager-vs-lazy arguments build.
    /// Computed ONCE per process from the bytecode (the analysis lives in the
    /// VM, which is why this is a lazy cell rather than a `finalize()` field);
    /// previously a per-VM `HashMap<global_id, bool>` re-scanned and re-probed
    /// (SipHash) every request — ~0.9 probes per frame on a warm Preside
    /// render, plus a full instruction re-scan per function per request.
    pub args_needed: std::sync::OnceLock<bool>,
    /// Lever C: whether the eager `arguments` struct provably cannot escape
    /// the frame (⇒ allocated untracked, skipping cycle-GC logging). Same
    /// once-per-process pattern as `args_needed`, for the same reason.
    pub args_never_escapes: std::sync::OnceLock<bool>,
    /// Whether the body REBINDS one of its own declared parameters by bare name
    /// (`a = …`, `a += 1`, `a++`, a bare loop variable …). Only consulted in
    /// `localmode="modern"`, where Lucee 7.1 makes such a write a LOCAL-scope
    /// write that leaves the argument untouched: `function f(a) localmode=
    /// "modern" { a = "MOD"; return arguments.a; }` returns the PASSED value.
    /// Our parameter binding puts the value in the frame's `locals` under the
    /// parameter name, so the two views are only separable while the eager
    /// `arguments` struct exists — hence such a frame opts out of the lazy path.
    /// Same once-per-process pattern as `args_needed`.
    pub rebinds_param: std::sync::OnceLock<bool>,
    /// Whether the body can read `local` AS A VALUE (`var s = local`, `local`
    /// passed to a call, or a reflective `getVariable`/`evaluate`/`structGet`/
    /// `setVariable` whose path is computed at runtime). Only such a frame
    /// keeps the escaped-`local` handle in sync at every op boundary (GH #465);
    /// every other frame skips the check entirely. Same once-per-process
    /// pattern as `args_needed`.
    pub local_may_escape: std::sync::OnceLock<bool>,
    /// The `__arguments_params` positional-marker array (declared param names
    /// as a CfmlArray), built once per process on first eager call. Previously
    /// a per-VM `HashMap<global_id, CfmlValue>` — one more SipHash probe per
    /// eager call, rebuilt every request. Shared exactly as widely as the
    /// per-request cache shared it within a request: the marker is filtered
    /// from user-visible introspection, so nothing can mutate it.
    pub params_marker: std::sync::OnceLock<cfml_common::dynamic::CfmlValue>,
    /// The `__cfc_body__` variant of this function: a CFC's `__main__` renamed
    /// and flagged as a template frame, which is what the pseudo-constructor
    /// actually executes. Built ONCE per process, same rationale as the
    /// `OnceLock`s above. Previously every single component construction did
    /// `(*cfc_func).clone()` — a full deep copy of the instruction `Vec` (and
    /// every other field) purely to change a name and set one `bool`, then
    /// dropped it again on return. `new Expectation()` in TestBox's `expect()`
    /// paid that per assertion.
    pub cfc_body: std::sync::OnceLock<std::sync::Arc<BytecodeFunction>>,
    /// For a CFC's `__main__`: the `__source_file` marker VALUE, built once per
    /// compile and refcount-shared by every instance (the resolver used to
    /// copy the path into a fresh `Arc<String>` per construction, GH #425).
    pub source_file_value: std::sync::OnceLock<cfml_common::dynamic::CfmlValue>,
    /// Which params are required (parallel to `params`; true = required)
    pub required_params: Vec<bool>,
    /// Which params declare a default value (parallel to `params`; true = has
    /// default). An omitted param with no default must stay absent from the
    /// `arguments` scope; one with a default is materialized by the bytecode
    /// preamble, so the VM only needs to pre-seed it as Null.
    pub has_default: Vec<bool>,
    pub instructions: Vec<BytecodeOp>,
    pub source_file: Option<String>,
    /// Process-global, stable identity (see [`next_global_fn_id`]). Stored
    /// function references and `DefineFunction` ops carry this id; the VM
    /// resolves it through a dense per-request function registry, so dispatch
    /// never depends on the volatile per-request `program.functions` layout.
    pub global_id: u32,
    /// Lucee `localMode` for this function. `Some(true)` = modern (unscoped
    /// writes stay in `local`), `Some(false)` = classic (unscoped writes go
    /// to `variables`/`__variables`). `None` = inherit at runtime from the
    /// application default (`this.localMode` in Application.cfc), falling
    /// back to classic if no app default is set.
    pub declared_local_mode: Option<bool>,
    /// Declared parameter types (parallel to `params`; `None` when untyped).
    /// Surfaced in getMetadata()/getComponentMetadata().
    pub param_types: Vec<Option<String>>,
    /// Declared return type (`function string foo()` → `Some("string")`,
    /// `None` when undeclared/`any`). Surfaced as `returnType` in
    /// getMetadata() on a function reference.
    pub return_type: Option<String>,
    /// Javadoc/inline annotations per parameter (parallel to `params`), e.g.
    /// WireBox `@arg.inject coldbox:setting:features`. Surfaced as `param.inject`
    /// etc. in getMetadata()/getComponentMetadata() for DI frameworks.
    pub param_annotations: Vec<Vec<(String, String)>>,
    /// Declared parameter DEFAULTS as reflection sees them (parallel to
    /// `params`; `None` when the parameter has no default). A literal default
    /// carries its value; anything evaluated at call time carries the marker
    /// string `[runtime expression]`. The default is otherwise compiled into
    /// the frame prologue, which reflection has no way to read back — so
    /// `getMetaData(cfc).functions[n].parameters[m].default` was simply absent
    /// (GH #399). See [`cfml_compiler::param_metadata_default`].
    pub param_defaults: Vec<Option<cfml_common::dynamic::CfmlValue>>,
    /// True when this function is a component method (declared inside a CFC
    /// body). Lucee/ACF allow component methods to shadow built-in function
    /// names — `obj.canonicalize()` dispatches to the method, not the BIF —
    /// so the VM's DefineFunction guard against builtin-name collisions must
    /// skip these. Top-level UDFs keep the guard.
    pub is_component_method: bool,
    /// Declared access modifier (`public`/`private`/`package`/`remote`).
    /// Surfaced so for-in over a component instance can yield only PUBLIC
    /// methods (matching Lucee's `this`-scope iteration, which WireBox virtual
    /// inheritance relies on). Defaults to `Public`.
    pub access: cfml_common::dynamic::CfmlAccess,
    /// Function-level doc-comment / inline annotations (`@expectedException`,
    /// `@skip`, `@labels`, `@hint`, ...). These are also emitted onto the owning
    /// component as `__funcmeta_<name>` for getComponentMetadata(), but a bare
    /// function/method *reference* (`getMetadata(o.foo)`) has no path back to
    /// the component scope, so we carry them on the function itself too. Surfaced
    /// as flat top-level keys in getMetadata() on a function reference, matching
    /// Lucee/ACF.
    pub metadata: Vec<(String, String)>,
    /// True for an engine-SYNTHESIZED property accessor (`accessors="true"` /
    /// `property name="x" type="numeric"` → `getX`/`setX`).
    ///
    /// Such a function carries a declared return type for metadata purposes but
    /// must NOT have it enforced (the v0.557.0 type rules): Lucee reports
    /// `numeric` on a generated `getNum()` and still returns `""` from it
    /// happily, and reports `void` on a generated `setX()` that in fact returns
    /// `this` for chaining. Enforcing either would break CFCs that are
    /// perfectly legal on the reference engine.
    pub is_generated_accessor: bool,
    /// True when this function is declared `output="false"`/`"no"`/`"0"`,
    /// meaning its body must produce NO page output (Lucee/ACF `<cfsilent>`
    /// semantics). Derived from `metadata` once at compile finalize
    /// ([`Self::finalize`]) so the VM's per-call prologue doesn't re-scan and
    /// re-lowercase the metadata on every dispatch.
    pub output_suppressed: bool,
    /// True for the synthetic template-shaped frames — `__main__`,
    /// `__cfc_body__`, `__cfc_static_init__` — whose locals ARE the page /
    /// component `variables` scope and must never leak out as a closure
    /// parent-scope writeback. Derived from `name` at compile finalize
    /// ([`Self::finalize`]).
    pub is_template_frame: bool,
    /// Chained-parent eligibility (perf plan 3.2 stage 2), derived from a
    /// one-pass opcode scan at compile finalize ([`Self::finalize`]):
    ///
    /// - `2` (tier A, strict): the body provably never observes the parent
    ///   scope except through bare-name reads/writes — no scope-as-value
    ///   loads, no dynamic names, no closures defined, no includes. The
    ///   frame can skip the eager parent-key copy entirely and fall back
    ///   through a (env, caller, filter) chain on lookup miss.
    /// - `1` (tier B): additionally uses shapes that resolve through a
    ///   handful of chokepoints (`is_variable_defined`, `scope_aware_load`/
    ///   `_store`, the property-op locals probes, `apply_numeric_delta`) —
    ///   chainable once those chokepoints take a chain fallback parameter.
    /// - `0`: ineligible — the body materializes or mutates the scope map
    ///   wholesale (bare `variables`/`static`/`thread`/`attributes` as a
    ///   value, `DefineFunction` closure capture, includes, dynamic
    ///   set/unset, `ArrayAppendLocal`, explicit `variables.x`).
    ///
    /// Template frames are always `0`: their locals ARE the page/component
    /// variables scope (`captured_locals`), so they must keep eager seeding.
    pub chain_tier: u8,
    /// Slot-resolved locals (perf plan T3.1 stage 1): the frame-private
    /// `var`-declared names this function's `*Slot*` ops index into, in slot
    /// order. Empty = no slots assigned (ineligible function, or the pass is
    /// disabled) — the frame allocates no slot vector. Derived at compile
    /// finalize by [`Self::assign_local_slots`]; construction sites leave it
    /// empty.
    pub slot_names: Vec<Name>,
}

impl BytecodeFunction {
    /// Stamp the name/metadata-derived dispatch flags and trim allocation
    /// slack. Every function reaches this exactly once, at registration
    /// ([`BytecodeCompiler::push_function`]) or, for the `__main__` template
    /// body, at the end of [`BytecodeCompiler::compile`] — construction sites
    /// leave the derived fields `false` and rely on this stamp.
    pub fn finalize(&mut self) {
        if self.declared_modifier().is_some() {
            ANY_FN_MODIFIER.store(true, Ordering::Relaxed);
        }
        self.output_suppressed = self.metadata.iter().any(|(k, v)| {
            k.eq_ignore_ascii_case("output") && {
                let v = v.trim();
                v.eq_ignore_ascii_case("false") || v.eq_ignore_ascii_case("no") || v == "0"
            }
        });
        self.is_template_frame = self.name == "__main__"
            || self.name == "__cfc_body__"
            || self.name == "__cfc_static_init__";
        self.chain_tier = if self.is_template_frame {
            0
        } else {
            Self::scan_chain_tier(&self.instructions)
        };
        if !self.is_template_frame && slot_locals_enabled() {
            self.assign_local_slots();
        }
        self.shrink_to_fit();
    }

    /// The function's declared `abstract` / `final` modifier, from the keyword
    /// form (`abstract function f();`, which the parser records as a `modifier`
    /// attribute) or an explicit `modifier="abstract|final"` attribute.
    pub fn declared_modifier(&self) -> Option<&'static str> {
        for (k, v) in &self.metadata {
            if k.eq_ignore_ascii_case("modifier") {
                let v = v.trim();
                if v.eq_ignore_ascii_case("abstract") {
                    return Some("abstract");
                }
                if v.eq_ignore_ascii_case("final") {
                    return Some("final");
                }
            }
        }
        None
    }

    /// One-pass opcode scan classifying chained-parent eligibility (see
    /// [`Self::chain_tier`]). Starts at tier A (2) and only ever downgrades.
    fn scan_chain_tier(ops: &[BytecodeOp]) -> u8 {
        let mut tier = 2u8;
        for op in ops {
            match op {
                // Hard disqualifiers: the body materializes/mutates the scope
                // map wholesale, or captures it into a closure env.
                BytecodeOp::Include(_)
                | BytecodeOp::IncludeDynamic
                | BytecodeOp::DefineFunction(_)
                | BytecodeOp::DefineComponentMethods(_)
                | BytecodeOp::SetDynamicVar
                | BytecodeOp::SetScopePath(_)
                | BytecodeOp::UnsetPath(_)
                | BytecodeOp::DeleteScopeKey(_)
                | BytecodeOp::ArrayAppendLocal(_)
                | BytecodeOp::LoadVariablesKey(_)
                | BytecodeOp::StoreVariablesKey(_) => return 0,
                BytecodeOp::LoadLocal(n) | BytecodeOp::TryLoadLocal(n) | BytecodeOp::TakeLocal(n) => {
                    if matches!(
                        n.lower(),
                        "variables" | "static" | "thread" | "attributes" | "caller"
                    ) {
                        return 0;
                    }
                }
                // Tier-B shapes: resolvable through chain-aware chokepoints.
                BytecodeOp::IsDefined(_)
                | BytecodeOp::LoadLocalProperty(..)
                | BytecodeOp::TryLoadLocalProperty(..)
                | BytecodeOp::StoreLocalProperty(..)
                | BytecodeOp::LoadLocalKey(_)
                | BytecodeOp::TryLoadLocalKey(_)
                | BytecodeOp::Increment(_)
                | BytecodeOp::Decrement(_)
                | BytecodeOp::AddLocalConst(..)
                | BytecodeOp::MulLocalConst(..) => tier = tier.min(1),
                BytecodeOp::CallMethod(_, _, wb) => {
                    if wb.is_some() {
                        tier = tier.min(1);
                    }
                }
                BytecodeOp::CallMethodNamed(_, nc, _) => {
                    if nc.write_back.is_some() {
                        tier = tier.min(1);
                    }
                }
                _ => {}
            }
        }
        tier
    }

    /// Slot-resolved locals pass (perf plan T3.1 stage 1). Runs once at
    /// finalize for non-template functions. Assigns a `u16` slot to every
    /// `var`-declared name that is provably frame-private and only touched by
    /// ops that have slot twins, then rewrites those ops in place. The
    /// conservative rules (each is a correctness requirement, see
    /// SLOT_LOCALS_PLAN.md):
    ///
    /// * Whole-function disqualifiers — bodies where the frame's locals map
    ///   escapes or is reflected on dynamically: `DefineFunction` (closure env
    ///   captures the whole frame), `Include`/`IncludeDynamic` (function-scoped
    ///   include shares genuine `local` keys by name), `SetDynamicVar`,
    ///   `DeleteScopeKey("local")` (dynamic-key delete against the live local
    ///   scope), and call-position loads of the reflective builtins
    ///   (`evaluate` family) that read/write the calling frame's locals by
    ///   runtime-computed name.
    /// * Per-name exclusions — names referenced by ops we do NOT rewrite in
    ///   stage 1, whose handlers resolve the name against the locals map and
    ///   would silently miss a slotted value: call-position `LoadGlobal`,
    ///   `StoreGlobal`, `IsDefined` (first path segment, and the second when
    ///   the first is `local`), `SetLastExceptionFromLocal`,
    ///   `JumpIfArgPresent`, method write-back paths (`CallMethod`/
    ///   `CallMethodNamed` `wb[0]`, and `wb[1]` when `wb[0]` is `local`), and
    ///   `LoadVariablesKey`. `UnsetPath` is NOT an exclusion — the VM handler
    ///   clears the slot by name before running the generic delete.
    /// * Reserved scope names and declared params are never slotted (GH#312
    ///   scope reservation; params belong to the `arguments` bidi-sync
    ///   machinery, untouched in stage 1).
    fn assign_local_slots(&mut self) {
        use std::collections::{HashMap, HashSet};

        const SCOPE_NAMES: &[&str] = &[
            "local", "arguments", "variables", "this", "super", "request",
            "session", "application", "server", "url", "form", "cgi", "cookie",
            "client", "static", "attributes", "caller", "thread",
        ];
        const REFLECTIVE_BUILTINS: &[&str] = &[
            "evaluate", "precisionevaluate", "getvariable", "setvariable",
            "structget", "iif", "de", "structdelete", "structclear",
        ];

        // Pass 1: collect candidates + exclusions in one scan.
        let mut declared: Vec<Name> = Vec::new(); // first-declaration order
        let mut declared_seen: HashSet<String> = HashSet::new();
        let mut excluded: HashSet<String> = HashSet::new();
        for (i, op) in self.instructions.iter().enumerate() {
            match op {
                // Closure-defining bodies are counted apart from the other
                // wholesale disqualifiers: P2 sizing needs to know how much of
                // the ineligible code is ONLY ineligible because of a closure,
                // and how much of such a body precedes its first closure (all a
                // spill-on-DefineFunction design could recover).
                BytecodeOp::DefineFunction(_) | BytecodeOp::DefineComponentMethods(_) => {
                    self.count_slot_class(SlotClass::DisqClosure, Some(i));
                    return;
                }
                BytecodeOp::Include(_) | BytecodeOp::IncludeDynamic => {
                    self.count_slot_class(SlotClass::DisqOther(DisqReason::Include), Some(i));
                    return;
                }
                // A runtime-path store only ever touches the path's FIRST
                // segment in this frame (`store_runtime_path`: one
                // `scope_aware_load`/`scope_aware_store` on `parts[0]`, then an
                // in-place walk through reference-typed intermediates). So when
                // the path is a COMPILE-TIME LITERAL — which every
                // auto-vivifying nested-write site emits as
                // `String(path); Swap; SetDynamicVar` — the by-name channel is
                // known and a single per-name exclusion covers it; the whole
                // function need not lose its slots. A reserved scope root
                // (`variables.a.b`, `application.x.y`) touches that scope's own
                // container, never a slottable frame name, so it needs no
                // exclusion at all. This is the widest slot-coverage gap
                // measured: 32% of Wheels' and 5% of Preside's non-template op
                // weight sat behind this one disqualifier.
                //
                // `local.…` stays wholesale: `scope_aware_store("local", …)`
                // merges a materialized whole-scope view back into the frame,
                // which is exactly the by-name channel slots cannot survive.
                // A genuinely runtime-computed path (`"#scope#.#prop#" = v`)
                // also stays wholesale — the name isn't knowable here.
                // Pre-split literal path (the common nested-write shape). The
                // root is right here, so the narrowing below needs no peephole
                // over the two preceding ops.
                BytecodeOp::SetScopePath(sp) => {
                    let root = sp
                        .parts
                        .first()
                        .map(|r| r.to_lowercase())
                        .unwrap_or_default();
                    if !slot_dynvar_narrowing_enabled() || root.is_empty() || root == "local" {
                        self.count_slot_class(SlotClass::DisqOther(DisqReason::DynVar), Some(i));
                        return;
                    }
                    if !SCOPE_NAMES.contains(&root.as_str()) {
                        excluded.insert(root);
                    }
                }
                BytecodeOp::SetDynamicVar => {
                    let literal_root = (i >= 2)
                        .then(|| (&self.instructions[i - 2], &self.instructions[i - 1]))
                        .and_then(|(two_back, one_back)| match (two_back, one_back) {
                            (BytecodeOp::String(p), BytecodeOp::Swap) => {
                                Some(p.split('.').next().unwrap_or("").to_lowercase())
                            }
                            _ => None,
                        });
                    match literal_root.filter(|_| slot_dynvar_narrowing_enabled()) {
                        Some(root) if root != "local" && !root.is_empty() => {
                            if !SCOPE_NAMES.contains(&root.as_str()) {
                                excluded.insert(root);
                            }
                        }
                        _ => {
                            self.count_slot_class(SlotClass::DisqOther(DisqReason::DynVar), Some(i));
                            return;
                        }
                    }
                }
                BytecodeOp::DeleteScopeKey(n) if n.lower() == "local" => {
                    self.count_slot_class(SlotClass::DisqOther(DisqReason::DelScope), Some(i));
                    return;
                }
                BytecodeOp::DeclareLocal(n) => {
                    if declared_seen.insert(n.lower().to_string()) {
                        declared.push(n.clone());
                    }
                }
                BytecodeOp::LoadGlobal(n) => {
                    if REFLECTIVE_BUILTINS.contains(&n.lower()) {
                        self.count_slot_class(SlotClass::DisqOther(DisqReason::Reflective), Some(i));
                        return;
                    }
                    excluded.insert(n.lower().to_string());
                }
                // A reflective builtin passed as a VALUE (`arr.map(structGet)`,
                // `arrayMap(a, getVariable)`) reads the name as a plain variable,
                // not a `LoadGlobal` call. The higher-order function then calls
                // it against this frame by name, which slot storage cannot
                // serve (GH #449).
                BytecodeOp::LoadLocal(n) | BytecodeOp::TryLoadLocal(n) | BytecodeOp::TakeLocal(n)
                    if REFLECTIVE_BUILTINS.contains(&n.lower()) =>
                {
                    self.count_slot_class(SlotClass::DisqOther(DisqReason::Reflective), Some(i));
                    return;
                }
                BytecodeOp::StoreGlobal(n)
                | BytecodeOp::SetLastExceptionFromLocal(n)
                | BytecodeOp::JumpIfArgPresent(n, _, _)
                | BytecodeOp::SeedArgumentKey(n)
                | BytecodeOp::ApplyParamDefault(n, _)
                | BytecodeOp::LoadVariablesKey(n)
                | BytecodeOp::StoreVariablesKey(n) => {
                    excluded.insert(n.lower().to_string());
                }
                BytecodeOp::IsDefined(n) => {
                    let mut segs = n.lower().split('.');
                    if let Some(first) = segs.next() {
                        excluded.insert(first.to_string());
                        if first == "local" {
                            if let Some(second) = segs.next() {
                                excluded.insert(second.to_string());
                            }
                        }
                    }
                }
                BytecodeOp::CallMethod(_, _, Some(wb)) => {
                    if let Some(first) = wb.first() {
                        let first_lower = first.to_lowercase();
                        if first_lower == "local" {
                            if let Some(second) = wb.get(1) {
                                excluded.insert(second.to_lowercase());
                            }
                        }
                        excluded.insert(first_lower);
                    }
                }
                BytecodeOp::CallMethodNamed(_, nc, _) if nc.write_back.is_some() => {
                    let wb = nc.write_back.as_ref().unwrap();
                    if let Some(first) = wb.first() {
                        let first_lower = first.to_lowercase();
                        if first_lower == "local" {
                            if let Some(second) = wb.get(1) {
                                excluded.insert(second.to_lowercase());
                            }
                        }
                        excluded.insert(first_lower);
                    }
                }
                _ => {}
            }
        }

        // Filter: drop scope names, params, excluded names; cap at u16.
        let mut slot_of: HashMap<String, u16> = HashMap::new();
        let mut slot_names: Vec<Name> = Vec::new();
        for n in declared {
            let lower = n.lower();
            if SCOPE_NAMES.contains(&lower)
                || excluded.contains(lower)
                || self.params.iter().any(|p| p.eq_ignore_ascii_case(lower))
            {
                continue;
            }
            // Hard cap 64, not `u16::MAX`: the VM's per-frame "this slot
            // refused activation" flags are a single `u64` bitmask rather than a
            // second heap-allocated `Vec<bool>` per frame. Bodies with >64
            // `var`s exist but are not hot loops; the surplus names simply keep
            // the by-name path.
            if slot_names.len() >= 64 {
                break;
            }
            slot_of.insert(lower.to_string(), slot_names.len() as u16);
            slot_names.push(n);
        }
        if slot_names.is_empty() {
            self.count_slot_class(
                SlotClass::NoCandidates { any_declared: !declared_seen.is_empty() },
                None,
            );
            return;
        }
        self.count_slot_class(SlotClass::Slotted, None);

        // Pass 2: rewrite ops whose name resolves to a slot.
        let slot = |n: &Name| slot_of.get(n.lower()).copied();
        for op in &mut self.instructions {
            let new = match &*op {
                BytecodeOp::DeclareLocal(n) => {
                    slot(n).map(|i| BytecodeOp::DeclareSlot(i, n.clone()))
                }
                BytecodeOp::LoadLocal(n) => {
                    slot(n).map(|i| BytecodeOp::LoadSlot(i, n.clone()))
                }
                BytecodeOp::TryLoadLocal(n) => {
                    slot(n).map(|i| BytecodeOp::TryLoadSlot(i, n.clone()))
                }
                BytecodeOp::StoreLocal(n) => {
                    slot(n).map(|i| BytecodeOp::StoreSlot(i, n.clone()))
                }
                BytecodeOp::Increment(n) => {
                    slot(n).map(|i| BytecodeOp::IncrementSlot(i, n.clone()))
                }
                BytecodeOp::Decrement(n) => {
                    slot(n).map(|i| BytecodeOp::DecrementSlot(i, n.clone()))
                }
                BytecodeOp::AddLocalConst(n, k) => {
                    slot(n).map(|i| BytecodeOp::AddSlotConst(i, n.clone(), *k))
                }
                BytecodeOp::MulLocalConst(n, k) => {
                    slot(n).map(|i| BytecodeOp::MulSlotConst(i, n.clone(), *k))
                }
                BytecodeOp::JumpIfLocalCmpConstFalse(n, k, c, t) => slot(n)
                    .map(|i| BytecodeOp::JumpIfSlotCmpConstFalse(i, n.clone(), *k, *c, *t)),
                BytecodeOp::ForLoopStep(n, step, c, k, t) => slot(n)
                    .map(|i| BytecodeOp::ForSlotStep(i, n.clone(), *step, *c, *k, *t)),
                BytecodeOp::LoadLocalKey(n) => {
                    slot(n).map(|i| BytecodeOp::LoadSlotKey(i, n.clone()))
                }
                BytecodeOp::TryLoadLocalKey(n) => {
                    slot(n).map(|i| BytecodeOp::TryLoadSlotKey(i, n.clone()))
                }
                BytecodeOp::LoadLocalProperty(n, p) => {
                    slot(n).map(|i| BytecodeOp::LoadSlotProperty(i, n.clone(), p.clone()))
                }
                BytecodeOp::TryLoadLocalProperty(n, p) => {
                    slot(n).map(|i| BytecodeOp::TryLoadSlotProperty(i, n.clone(), p.clone()))
                }
                BytecodeOp::StoreLocalProperty(n, p) => {
                    slot(n).map(|i| BytecodeOp::StoreSlotProperty(i, n.clone(), p.clone()))
                }
                BytecodeOp::ArrayAppendLocal(n) => {
                    slot(n).map(|i| BytecodeOp::ArrayAppendSlot(i, n.clone()))
                }
                BytecodeOp::TakeLocal(n) => {
                    slot(n).map(|i| BytecodeOp::TakeSlot(i, n.clone()))
                }
                _ => None,
            };
            if let Some(new) = new {
                *op = new;
            }
        }
        self.slot_names = slot_names;
    }

    /// Record one function's slot-locals classification into the process
    /// counters (`RUSTCFML_COUNTERS=1`; diagnostics only, no behavior). Skipped
    /// entirely when counters are off, so the common path pays one bool load.
    /// `first_closure_at` is the instruction index of the body's first
    /// `DefineFunction`, used to attribute the recoverable prefix.
    fn count_slot_class(&self, class: SlotClass, first_closure_at: Option<usize>) {
        use cfml_common::perf_counters as pc;
        if !pc::enabled() {
            return;
        }
        let ops = self.instructions.len() as u64;
        match class {
            SlotClass::Slotted => {
                pc::bump(&pc::SLOT_FN_SLOTTED);
                pc::add(&pc::SLOT_OPS_SLOTTED, ops);
            }
            SlotClass::DisqClosure => {
                pc::bump(&pc::SLOT_FN_DISQ_CLOSURE);
                pc::add(&pc::SLOT_OPS_DISQ_CLOSURE, ops);
                pc::add(
                    &pc::SLOT_OPS_CLOSURE_PREFIX,
                    first_closure_at.unwrap_or(0) as u64,
                );
            }
            SlotClass::DisqOther(reason) => {
                pc::bump(&pc::SLOT_FN_DISQ_OTHER);
                pc::add(&pc::SLOT_OPS_DISQ_OTHER, ops);
                match reason {
                    DisqReason::Include => {
                        pc::bump(&pc::SLOT_FN_DISQ_INCLUDE);
                        pc::add(&pc::SLOT_OPS_DISQ_INCLUDE, ops);
                        pc::add(
                            &pc::SLOT_OPS_INCLUDE_PREFIX,
                            first_closure_at.unwrap_or(0) as u64,
                        );
                    }
                    DisqReason::DynVar => {
                        pc::bump(&pc::SLOT_FN_DISQ_DYNVAR);
                        pc::add(&pc::SLOT_OPS_DISQ_DYNVAR, ops);
                    }
                    DisqReason::Reflective => {
                        pc::bump(&pc::SLOT_FN_DISQ_REFLECTIVE);
                        pc::add(&pc::SLOT_OPS_DISQ_REFLECTIVE, ops);
                    }
                    DisqReason::DelScope => pc::bump(&pc::SLOT_FN_DISQ_DELSCOPE),
                }
            }
            SlotClass::NoCandidates { any_declared } => {
                pc::bump(&pc::SLOT_FN_NO_CANDIDATES);
                pc::bump(if any_declared {
                    &pc::SLOT_FN_ALL_EXCLUDED
                } else {
                    &pc::SLOT_FN_NO_DECLARES
                });
            }
        }
        if !matches!(class, SlotClass::Slotted) {
            pc::add(&pc::SLOT_PARAMS_UNSLOTTED_FNS, self.params.len() as u64);
        }
    }

    /// Release the spare capacity every `Vec` here accumulated while being built.
    ///
    /// Bytecode is produced by repeated `push`, so each vector grows by amortized
    /// doubling and ends up holding up to 2x the capacity it needs — and, unlike a
    /// transient buffer, a compiled function is then retained in the bytecode cache
    /// for the life of the process, so that slack is permanent. On a live Preside
    /// install this was measurable: ~126 MiB of the live heap had arrived via
    /// `RawVec::grow_amortized`, most of it under `compile_file_cached`.
    ///
    /// Safe to do unconditionally because a compiled function is immutable once
    /// built: nothing pushes to these vectors after the compiler hands them over.
    pub fn shrink_to_fit(&mut self) {
        self.instructions.shrink_to_fit();
        self.params.shrink_to_fit();
        self.required_params.shrink_to_fit();
        self.has_default.shrink_to_fit();
        self.param_types.shrink_to_fit();
        self.param_annotations.shrink_to_fit();
        for a in &mut self.param_annotations {
            a.shrink_to_fit();
        }
        self.metadata.shrink_to_fit();
        self.slot_names.shrink_to_fit();
    }
}

/// Is a declared parameter type worth emitting a runtime check for? Only the
/// trivially-unconstrained forms are skipped (undeclared and `any`); every
/// other name — including ones Lucee has no cast target for and therefore
/// always rejects — reaches the VM, which owns the actual rules
/// (`cfml-vm/src/type_check.rs`; enforcement added v0.557.0).
pub fn declared_type_is_checkable(param_type: Option<&str>) -> bool {
    match param_type {
        None => false,
        Some(t) => {
            let t = t.trim();
            !t.is_empty() && !t.eq_ignore_ascii_case("any")
        }
    }
}

/// Inspect a function/closure metadata attribute list for `localMode`.
/// Returns `Some(true)` for modern aliases (`modern`/`always`/`true`),
/// `Some(false)` for classic aliases (`classic`/`update`/`false`),
/// `None` if no `localMode` attribute is present, or its value is not a
/// recognised alias. `None` means "inherit at runtime" — the VM resolves it
/// against the application default (`this.localMode` in Application.cfc),
/// falling back to classic. Case-insensitive. The VM extractor in
/// `extract_app_config` uses the same alias set and `None`-on-unknown rule.
pub fn metadata_declared_local_mode(metadata: &[(String, String)]) -> Option<bool> {
    for (k, v) in metadata {
        if k.eq_ignore_ascii_case("localmode") {
            return match v.trim().to_ascii_lowercase().as_str() {
                "modern" | "always" | "true" => Some(true),
                "classic" | "update" | "false" => Some(false),
                _ => None,
            };
        }
    }
    None
}

/// Runtime kill switch for the slot-locals pass (perf plan T3.1 stage 1):
/// `RUSTCFML_SLOT_LOCALS=0|false|off|no` disables it, anything else (including
/// unset) leaves it on. Read once per process — flipping mid-process would
/// only affect not-yet-compiled files anyway (cached bytecode keeps whatever
/// shape it was compiled with; both shapes execute correctly side by side).
fn slot_locals_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        !matches!(
            std::env::var("RUSTCFML_SLOT_LOCALS")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "0" | "false" | "off" | "no"
        )
    })
}

/// Runtime kill switch for the literal-path `SetDynamicVar` narrowing (T3.1
/// P2): `RUSTCFML_SLOT_DYNVAR=0` restores the wholesale disqualification — also
/// the exact A/B arm the win was measured against. Read-once, like
/// [`slot_locals_enabled`].
fn slot_dynvar_narrowing_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        !matches!(
            std::env::var("RUSTCFML_SLOT_DYNVAR")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "0" | "false" | "off" | "no"
        )
    })
}

/// How `assign_local_slots` classified one function (diagnostics only, see
/// [`BytecodeFunction::count_slot_class`]).
#[derive(Debug, Clone, Copy)]
enum SlotClass {
    Slotted,
    DisqClosure,
    /// Wholesale disqualification other than a closure, with the reason so P2
    /// can be sized per reason rather than as one opaque bucket.
    DisqOther(DisqReason),
    NoCandidates { any_declared: bool },
}

/// Which wholesale disqualifier a function tripped (diagnostics only).
#[derive(Debug, Clone, Copy)]
enum DisqReason {
    /// Function-scoped `<cfinclude>`/`include` — the included template shares
    /// genuine `local` keys BY NAME, so slots must at least spill there.
    Include,
    /// `SetDynamicVar` — a runtime-computed assignment target.
    DynVar,
    /// A call-position load of the reflective `evaluate` family.
    Reflective,
    /// `structDelete(local, …)` against the live local scope.
    DelScope,
}

/// Comparison operator tag for fused-compare super-instructions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum CmpOp {
    Lt,
    Lte,
    Gt,
    Gte,
    Eq,
    Neq,
}

/// Out-of-line payload of [`BytecodeOp::CallMethodNamed`]: the call-site
/// argument names plus the receiver write-back path. Boxed as ONE allocation so
/// the op stays within the 32-byte / 24-byte size budget (see the size probe);
/// both fields are read only on a named-argument method call.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct NamedMethodCall {
    pub names: Vec<String>,
    pub write_back: Option<Vec<String>>,
}

/// Out-of-line payload of [`BytecodeOp::DefineComponentMethods`]: the local
/// holding the component template under construction, and the `global_id` of
/// every method declared in the class body, in declaration order. Boxed so the
/// op stays inside the 24-byte budget.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ComponentMethods {
    pub holder: Name,
    pub gids: Vec<usize>,
}

/// A compile-time-known scope/variable assignment path, pre-split into its
/// segments. Carried by [`BytecodeOp::SetScopePath`].
///
/// `store_runtime_path` walks a path segment by segment; the compiler already
/// has those segments when it builds the target, so joining them into a dotted
/// string for the runtime to split again was pure waste — a `Vec` allocation and
/// a scan on every execution of the statement. `path` is kept because the
/// null-assignment branch still routes through the string-based
/// `check_scope_path_writable` / `delete_scope_path`.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ScopePath {
    /// The full dotted path, exactly as the old `String` operand spelled it.
    pub path: String,
    /// `path` split on `.`, in source casing. Never empty; always >= 2 segments
    /// (a single-segment target never reaches this op).
    pub parts: Vec<String>,
}

impl ScopePath {
    /// Split `path` on `.` and keep both forms.
    pub fn new(path: String) -> Self {
        let parts = path.split('.').map(|s| s.to_string()).collect();
        ScopePath { path, parts }
    }
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum BytecodeOp {
    // Literals
    Null,
    True,
    False,
    Integer(i64),
    Double(f64),
    /// A string literal. Carries a [`CfmStr`] whose encoding class is
    /// computed once at compile time, so every execution that pushes the
    /// shared literal already knows it is ASCII (or BMP, or wide).
    String(cfml_common::cfmstr::CfmString),

    // Variables
    LoadLocal(Name),
    StoreLocal(Name),
    /// Fused arrayAppend(<ident>, value): pops the value off the stack and
    /// appends it to the array held in the named variable, in place. Avoids the
    /// LoadLocal/clone + builtin call + StoreLocal round-trip whose Arc aliasing
    /// makes a loop of appends O(n²) (every `make_mut` deep-clones the backing
    /// Vec). Emitted only for a 2-arg call with a simple, non-scope identifier.
    ArrayAppendLocal(Name),
    LoadGlobal(Name),
    /// Page-scope `variables.foo` read peephole. Same locals-then-globals
    /// resolution chain as LoadGlobal, but READ position: a plain data value
    /// is always returned as-is. LoadGlobal is otherwise emitted only in
    /// call position, where data inherited from an ancestor frame (and data
    /// under a builtin name) must stay invisible to function-name
    /// resolution (PR #97) — semantics that would corrupt reads of
    /// variables named like builtins (`variables.log`, `variables.len`).
    LoadVariablesKey(Name),
    /// `variables.<key> = value` at any depth: one pre-hashed insert into the
    /// frame's `__variables` handle (a component's scope, a page's scope). This
    /// used to compile to LoadLocal("variables") + SetProperty + StoreLocal(
    /// "variables"): a handle clone with a `this`-alias stamp, a writability
    /// check, and a round-trip store that allocated a fresh `__variables` key
    /// string on every write — ~550 ns per `variables.x += variables.y` in a
    /// method body against Lucee's ~60.
    StoreVariablesKey(Name),
    /// A struct literal whose keys are all static (`{ id: i, name: n }`): the
    /// values are on the stack, the keys are pre-interned here. `BuildStruct`
    /// popped each key as a runtime String and allocated a `Key` from it on
    /// every evaluation — two allocations per key per literal.
    BuildStructStatic(std::sync::Arc<[Name]>),
    StoreGlobal(Name),

    // Stack
    Pop,
    Dup,
    Swap,

    // Arithmetic
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    IntDiv,
    Negate,

    // String
    Concat,

    // Comparison
    Eq,
    Neq,
    /// `===` / `!==` strict (same-type) equality — no cross-type coercion.
    StrictEq,
    StrictNeq,
    Lt,
    Lte,
    Gt,
    Gte,
    Contains,
    DoesNotContain,

    // Logical (`and` compiles to short-circuit jumps, not an op)
    Or,
    Not,
    Xor,
    Eqv,
    Imp,

    // Control flow
    Jump(usize),
    JumpIfFalse(usize),
    JumpIfTrue(usize),
    /// Loop-condition super-instruction: `if !(locals[name] CMP const) { jump offset }`.
    /// Fuses LoadLocal + Integer + Cmp + JumpIfFalse into one dispatch.
    /// Emitted by compile_for for conditions of the shape `<identifier> <cmp> <int-const>`.
    JumpIfLocalCmpConstFalse(Name, i32, CmpOp, u32),
    /// For-loop step super-instruction: `locals[name] += step; if (locals[name] CMP const) jump target`.
    /// Fuses Increment + LoadLocal + Integer + Cmp + JumpIfFalse-style test into one
    /// dispatch. `step` is +1 (for `i++`) or -1 (for `i--`). The jump fires on the
    /// TRUE arm (back to body); falling through means the loop has finished.
    ForLoopStep(Name, i32, CmpOp, i32, u32),
    Call(usize),
    Return,

    // Collections
    BuildArray(usize),   // Build array from top N stack items
    BuildStruct(usize),  // Build struct from top N key-value pairs
    GetIndex,            // Get array[index] or struct[key]
    /// Null-tolerant twin of `GetIndex` (§107): a missing key / out-of-range index
    /// reads as Null instead of throwing. Emitted for the elvis/isNull operand
    /// path, compound-assign reads and nested write-back loads.
    TryGetIndex,
    /// Live length of a for-in iterable (same rules as `len()`): Array/Struct
    /// entry count, String character count, 0 otherwise. Re-read every
    /// iteration so a body that deletes from or appends to the array is seen
    /// (Lucee: delete skips the next element and ends early; append is
    /// iterated). Replaces the hoisted `len()` call (§107).
    IterLen,
    /// For-in entry, in place of `GetKeys`. A query stays a query — its rows
    /// are read live by `ForInStep` — and its current row is pushed on the
    /// VM's cursor stack for `ForInExit`. Anything else becomes what `GetKeys`
    /// gives.
    ForInPrepare,
    /// For-in normal exit (the end, or a `break`): pops the iterable. Over a
    /// query, pops the loop's saved row off the VM's cursor stack and puts it
    /// back. A `return`/throw out of the body is unwound by the frame exit /
    /// catch instead. Pushes nothing.
    ForInExit,
    /// `a &= expr` on a PARAMETER under `localmode="modern"` (§109). Emitted
    /// right before the StoreLocal, with the result duplicated on the stack: if
    /// the frame is modern, `a` is a declared param not yet rebound as a local
    /// and not `var`-declared, the value is also written into the `arguments`
    /// scope and the param keeps its non-local status (Lucee 7.1: `a &= "X"`
    /// updates `arguments.a` and creates no `local.a`, while `a += 1` and
    /// `a = …` are local writes). A no-op everywhere else.
    ArgConcatWriteThrough(Name),
    SetIndex,            // Set array[index] = value or struct[key] = value
    GetProperty(Name), // Get object.property — THROWS "Variable '<name>' is undefined" on a genuine miss (Lucee/ACF parity)
    /// Null-tolerant twin of GetProperty: a missing struct/component member reads
    /// as Null instead of throwing. Emitted only in contexts that must tolerate a
    /// missing member — the `?:` (Elvis) left operand, `isNull()`, null-safe `?.`,
    /// and nested-write auto-vivification bases (`q["a"]["b"] = v` with `q` unset).
    TryGetProperty(Name),
    /// Push the `super` receiver for the CURRENTLY EXECUTING method, resolved
    /// relative to that method's defining class (not the leaf instance). Reads
    /// `this.__super_map[<defining source>]` keyed by the active `source_file`,
    /// falling back to `this.__super`. Fixes multi-level `super.method()` so an
    /// intermediate class's method reaches ITS parent rather than recursing.
    LoadSuper,
    /// Push the static "holder" (a cached, lazily-built template instance whose
    /// `__variables.__static` is the shared static scope) for a named component.
    /// Used by the `::` operator to reach static members without instantiating.
    LoadStaticHolder(Name),
    /// Pop a static holder (or any component value) and push the named member of
    /// its static scope (`Component::member`). Pushes Null if absent.
    GetStaticProperty(Name),
    /// Fused LoadLocal(name) + GetProperty(member) — reads a struct field from a
    /// named local in one dispatch. Only emitted for non-null-safe accesses
    /// where the receiver is a plain identifier (the common `s.foo` pattern).
    LoadLocalProperty(Name, Name),
    /// Fused LoadLocal(name) + SetProperty(member) — stores a value into a struct
    /// field of a named local in one dispatch. Only emitted for non-null-safe
    /// accesses where the receiver is a plain identifier (the common `s.foo = x` pattern).
    StoreLocalProperty(Name, Name),
    /// Fused LoadLocal("local") + GetProperty(member) for an explicit `local.foo`
    /// read. The generic path materializes the ENTIRE per-call `local` scope view
    /// (cloning every visible key+value into a fresh struct) just to extract one
    /// key — profiling stock Wheels showed `build_local_scope_view` was ~35% of
    /// request allocations. This op reads the single member directly from the
    /// frame's `locals`, applying the same per-call visibility filter
    /// (`build_local_scope_view`): inherited/param keys, `this`/`super`, and
    /// `__`-prefixed bridge keys are invisible; a miss yields Null (matching
    /// GetProperty on the materialized view).
    LoadLocalKey(Name),
    /// Null-tolerant twins of the fused read ops (see TryGetProperty). A missing
    /// receiver variable OR a missing member reads as Null instead of throwing.
    TryLoadLocalProperty(Name, Name),
    TryLoadLocalKey(Name),
    /// Fused read of `arguments.<member>` that does NOT name the `arguments`
    /// scope. The generic lowering is `LoadLocal("arguments")` + `GetProperty`,
    /// and that load is what `function_needs_arguments_scope` keys on — so the
    /// single most common idiom in framework code (`arguments.foo`) forced every
    /// call of the function onto the eager `arguments` path, paying a `CfmlStruct`
    /// (`Arc<RwLock<..>>` + cycle-GC log) plus a second copy of every bound
    /// argument. Measured at +103 ns on a 1-param frame and +174 ns on a 3-param
    /// one, on 35% of all frames in our own suite.
    ///
    /// Reading one parameter never needs the struct: a bound parameter's value
    /// already lives in the frame's `locals` under its own name. This op reads it
    /// there when the frame took the lazy path, and from the real `arguments`
    /// struct when the frame is eager anyway (a template frame, overflow args, or
    /// a body that genuinely observes the whole scope). Lucee resolves a bare name
    /// as `local` then `argument.getFunctionArgument(key)` — one storage per
    /// parameter, no copy — so this moves the two engines closer, not apart.
    ///
    /// Semantics, verified against Lucee 7.1 on both paths: a declared parameter
    /// the caller omitted reads as Null (NOT as a same-named enclosing variable —
    /// hence the supplied-bit gate, GH #240's hazard); a defaulted parameter reads
    /// its applied default; a bare store to the parameter is visible here (one
    /// storage); a name that is not a declared parameter throws exactly as the
    /// struct read did.
    LoadArgKey(Name),
    /// Null-tolerant twin of [`Self::LoadArgKey`] (`arguments.x?.y`, and every
    /// site that reads through `compile_member_read_tolerant`).
    TryLoadArgKey(Name),
    /// `local.X = v` compiled at TEMPLATE level (GH #351).
    ///
    /// Whether the frame owns a function `local` scope cannot be decided at
    /// compile time: a template `include`d from INSIDE a function compiles as
    /// `__main__` yet shares the caller's `local` scope at run time, while a
    /// top-level page and a CFC pseudo-constructor have none at all. So this op
    /// carries the decision to the VM:
    ///
    /// - frame HAS a local scope → identical to `DeclareLocal` + `StoreLocal`,
    ///   the fast frame-key write a function body compiles directly.
    /// - frame has NONE → `local` is an ordinary variable, so auto-vivify it as a
    ///   struct and set the member (Lucee creates `variables.local`).
    ///
    /// Deliberately NOT lowered to the generic `LoadLocal("local")` /
    /// `SetProperty` / `StoreLocal("local")` trio, which was the first attempt:
    /// that round-trips the WHOLE scope view through a struct on every write,
    /// spilling the frame's slots and re-syncing the closure env — the pattern
    /// behind several historic Wheels stale-value bugs, and Wheels has hundreds
    /// of `local.` sites in `.cfm` templates. It cost 75 spec errors there.
    StoreLocalScopeKey(Name),
    SetProperty(Name), // Set object.property = value
    /// Dynamic/quoted-string LHS assignment: `"#scope#.#prop#" = v` or
    /// `"variables.x" = v`. Stack: [pathString, value]. The path is resolved at
    /// runtime and the value stored scope-aware into the current frame (so
    /// `variables.x` lands in a CFC's __variables, not the page scope). Leaves
    /// the assigned value on the stack. Lucee/ACF semantics; WireBox's
    /// MixerUtil.injectPropertyMixin relies on this.
    SetDynamicVar,
    /// Fused `String(path); Swap; SetDynamicVar; Pop` for the case the compiler
    /// can see statically: a nested assignment two or more levels below a scope
    /// or a bare root (`variables.a.b = v`, `request.a.b = v`, `o.a.b = v`),
    /// whose path is a compile-time literal. Stack: [value] -> [] (the value is
    /// consumed; the old sequence pushed it back only for the `Pop` that
    /// followed).
    ///
    /// The segments are split HERE, once, instead of being joined into a dotted
    /// string that `store_runtime_path` re-split on every execution — which also
    /// cost a `Vec`, an `as_string()` deep copy of the literal's `Arc<String>`,
    /// and a clone of the stored value for the push-back. `SetDynamicVar` stays
    /// for genuinely runtime-computed paths (`"##scope##.##prop##" = v`).
    ///
    /// Carries the joined path too: the Null branch (CFML null-assignment
    /// deletes rather than stores) still reaches the string-based
    /// `check_scope_path_writable` / `delete_scope_path`.
    SetScopePath(std::sync::Arc<ScopePath>),
    /// Delete a variable / scope path (CFML null-assignment semantics). Assigning
    /// the result of a function that returns null/void (`x = voidFn()`) must NOT
    /// create the target key, and must DELETE a pre-existing one — the assigned
    /// name stays undefined (StructKeyExists / isDefined both false) in every
    /// scope. Emitted by `=` assignments, guarded by `JumpIfNotNull` so it only
    /// fires when the RHS evaluated to Null. The string is the dotted target path
    /// ("rv", "local.rv", "variables.x", "obj.member", "a.b.c"). Pops/pushes
    /// nothing — the guard's `Pop` already cleared the Null. Lucee semantics.
    UnsetPath(std::sync::Arc<String>),

    /// Delete a dynamically-named key from a named scope: pops a key value off
    /// the stack and removes `<scope>.<key>` from the real scope container.
    /// Emitted for `StructDelete(<scope>, keyExpr)` (e.g. `StructDelete(request,
    /// "$flag")`) — scopes are snapshotted when passed as a builtin argument, so
    /// the in-place struct mutation that handles `StructDelete(localStruct, k)`
    /// can't reach the live scope; this op deletes straight from it. Pushes
    /// nothing.
    DeleteScopeKey(Name),

    // Object
    NewObject(usize),  // arg_count for constructor
    // arg_count for constructor + call-site argument names (empty string = positional).
    // Used when `new X(...)` supplies named arguments so init() binds by name, not position.
    NewObjectNamed(Box<Vec<String>>, usize),

    // Function definition
    DefineFunction(usize), // BytecodeFunction.global_id (resolved via the VM's fn_registry)
    /// Attach every method of a component class to the template struct held in
    /// the named local AND to the constructing frame's variables scope, in one
    /// op. Replaces the per-method six-op sequence (`DefineFunction` +
    /// `StoreLocal(name)` from the declaration, then `LoadLocal(holder)`,
    /// `DefineFunction`, `SetProperty(name)`, `StoreLocal(holder)`) that made
    /// the pseudo-constructor's cost linear in the method count on EVERY
    /// instantiation — ~500 dispatched ops and two map inserts per method for an
    /// 86-method class. The method values themselves are the class-invariant
    /// `Arc<CfmlFunction>`s from the VM's `method_arc_cache`.
    DefineComponentMethods(Box<ComponentMethods>),

    // Postfix ops
    Increment(Name),  // Increment variable (+1)
    Decrement(Name),  // Decrement variable (-1)
    AddLocalConst(Name, i64),  // Add constant to local: i += K or i = i + K
    MulLocalConst(Name, i64),  // Multiply local by constant: i *= K

    // Exception handling
    TryStart(usize),    // Jump target for catch
    TryEnd,
    Throw,
    Rethrow,            // Re-throw current exception
    // Save/restore the engine's "last exception" register onto an internal
    // stack. A `finally` body emitted inline before a `rethrow`/`return` may
    // itself contain a `try {} catch {}` that throws-and-swallows — which would
    // clobber `last_exception` and make the following `rethrow` re-raise the
    // WRONG (inner, already-handled) exception. Wrapping the inline finally in
    // SaveException/RestoreException preserves the exception the enclosing catch
    // actually caught.
    SaveException,
    RestoreException,
    // GH #244: reset the engine's "last exception" register from a local
    // variable (the enclosing catch clause's caught-exception variable). Emitted
    // just before a `rethrow` inside a catch body so it re-raises the exception
    // THAT clause caught, even when a nested try/catch in the same body has since
    // overwritten `last_exception` with an already-handled inner error. A no-op
    // if the named local is undefined.
    SetLastExceptionFromLocal(Name),
    // Peek the exception value on top of the stack (does NOT consume it) and
    // push a boolean: does its `type` match this catch clause's declared type?
    // "any"/empty matches everything; otherwise case-insensitive exact match or
    // dotted-hierarchy prefix (catch "Foo" also catches "Foo.Bar").
    CatchMatch(Name),

    // Method call: object is on stack, then args, method name + arg count
    // Optional write-back: (object_var, Option<property_name>)
    //   - Some(vec!["dog"]) for dog.method() — write modified this back to dog
    //   - Some(vec!["this", "items"]) for this.items.method() — write result back to this.items
    //   - Some(vec!["local", "_taffy", "factory"]) for local._taffy.factory.method()
    //   - None — no write-back needed
    CallMethod(Name, u32, Option<Box<Vec<String>>>),
    // Method call with named arguments: like CallMethod but carries the
    // call-site argument names (empty string for positional args), so the VM
    // can rebind them to the resolved method's parameters by name. Mirrors
    // CallNamed for free-function calls. The names are boxed so this variant
    // does not grow BytecodeOp past its size ceiling (it is the rare path).
    CallMethodNamed(Name, Box<NamedMethodCall>, u32),

    // Computed-name method call: `obj[ nameExpr ]( args )`. Stack layout (bottom
    // to top): object, method-name value, then `arg_count` positional args. The
    // VM stringifies the method name at runtime and dispatches via the same
    // member-call path as CallMethod, so the receiver's component scope
    // (`this`/`__variables`/`super`) is bound correctly. Without this, the
    // dynamic call collapsed to indexing out a bare Function and invoking it
    // with the *caller's* scope (Preside DelayedInjector.onMissingMethod ->
    // `instance[ missingMethodName ]( argumentCollection=... )` ran the target's
    // method against the proxy's variables).
    CallComputedMethod(usize),
    // Named-argument variant of CallComputedMethod. Names box matches CallNamed.
    CallComputedMethodNamed(Box<Vec<String>>, usize),

    // Include
    Include(std::sync::Arc<String>),  // Include and execute a file (static path)
    IncludeDynamic,   // Include: pop path from stack (dynamic expression)

    /// Compile-time-bound builtin call: args are already on the stack, the
    /// (already-lowercased) builtin name is baked in. Replaces the
    /// `LoadGlobal(name)` + `Call(n)` pair for pure, non-VM-intercepted
    /// builtins.
    ///
    /// This is the shape Lucee emits: it resolves a BIF's implementing class and
    /// arg types at COMPILE time and emits a typed direct call — "no name
    /// lookup, no Object[], no map probe at runtime"
    /// (`VariableImpl._writeOutFirstBIF`). Ours still probes one lowercase index,
    /// but skips the `LoadGlobal` op, the locals/__variables/globals chain walk,
    /// the per-call `to_lowercase` HEAP ALLOCATION, and the ~825-line intercept
    /// chain in `call_function`.
    ///
    /// Only names that `cfml_common::builtins_meta::is_pure_builtin` accepts are
    /// lowered — registered builtins the VM never intercepts. Named/spread args never lower.
    CallBuiltin(Name, u8),

    // Null handling
    IsNull,                // Pop value, push bool (true if Null)
    JumpIfNotNull(usize),  // Pop value, jump if not null (pushes value back)

    // Default-argument preamble: jump to `target` (skip the default) when the
    // named param WAS supplied by the caller — i.e. the current frame's
    // `arguments` scope already contains that key. Unlike `LoadLocal + IsNull`,
    // this never consults the enclosing scope, so an omitted param whose default
    // expression reads a same-named outer variable (`function f(x = x)`) is not
    // shadowed by its own not-yet-initialized slot (GitHub #240). No stack traffic.
    /// `(param name, jump target, param index)` — the index lets the VM test
    /// the lazy frame's supplied bit directly instead of searching the
    /// parameter list for the name on every default.
    JumpIfArgPresent(Name, usize, u32),
    /// Seed the frame's own `arguments` scope with an applied default parameter
    /// value (popped from the stack). Replaces the four-op round-trip
    /// `LoadLocal("arguments"); Swap; SetProperty(n); StoreLocal("arguments")`
    /// that the default-parameter preamble used to emit.
    ///
    /// The round-trip was not just slower — that `LoadLocal("arguments")` is
    /// what `function_needs_arguments_scope` keys on, so ONE defaulted parameter
    /// forced every call of the function onto the eager `arguments` path,
    /// opting it out of Lever A's lazy `arguments` whether the default ever
    /// fired or not. With the load gone the function stays lazy, and this op
    /// becomes a no-op on frames that never build an arguments struct (nothing
    /// can observe it there — any reference to `arguments` puts the function
    /// back on the eager path by construction).
    SeedArgumentKey(Name),

    /// Enforce the declared type of param `N` (index into the function's
    /// `params`/`param_types`) against its CURRENT local value — emitted only
    /// inside the default-argument preamble, where the value came from the
    /// declared default rather than from the caller (a caller-supplied argument
    /// is checked by the VM at bind time; enforcement added v0.557.0). No stack
    /// traffic.
    ValidateParamType(usize),

    Halt,

    // Variable existence check
    IsDefined(Name),

    // Spread operator support
    ConcatArrays,
    MergeStructs,
    CallSpread,

    // Source location tracking
    LineInfo(usize, usize),  // (line, column) — emitted before statements for stack traces

    /// Emitted in place of the trailing `Pop` of a lowered `__cfcustomtag_end()`
    /// statement. Pops the end call's result and, when the end phase asked for
    /// another iteration (`<cfexit method="loop">`), rewinds `ip` to the operand
    /// — the index of the tag body's first instruction.
    ///
    /// The target is resolved LEXICALLY at codegen time, where the
    /// `__cfcustomtag_start(...); <body> __cfcustomtag_end();` triple emitted by
    /// the tag preprocessor is still visibly a pair. It is deliberately not
    /// inferred at runtime from the `Call; Pop` instruction shape: every
    /// statement is already prefixed with a `LineInfo`, and several peepholes in
    /// `compile_statement` reshape that arm, so a layout assumption baked into
    /// the VM dispatch loop would be silently invalidated by unrelated codegen
    /// changes.
    ///
    /// Note that the body is NOT registered on `loop_stack`. It is not a loop:
    /// a `<cfbreak>` written in a custom tag body binds to the CALLER's
    /// enclosing loop (Lucee-verified), and keeping the body as inline bytecode
    /// with a rewind preserves that exactly.
    TagLoopBack(usize),

    /// Abandon the innermost `n` open custom-tag pairs: discard each captured
    /// body buffer (restoring the enclosing one) and drop its `CustomTagState`.
    ///
    /// Emitted before a `break`/`continue` that jumps out of a custom tag body,
    /// where the matching `__cfcustomtag_end()` will never execute. Without it
    /// the buffer `__cfcustomtag_start` pushed is never popped, so every
    /// subsequent write on the page lands in the orphaned buffer and is silently
    /// discarded — the page is truncated at the tag with no error. Lucee
    /// discards the body content, skips the end phase, and carries on.
    AbandonTagPairs(usize),

    // Safe variable load: returns Null for undefined vars (used by Elvis, null-safe, isNull)
    TryLoadLocal(Name),

    // Declare a variable as function-local (var keyword) — prevents writeback to parent scope
    DeclareLocal(Name),

    // ── Slot-resolved locals (perf plan T3.1 stage 1) ────────────────────────
    // Each is the slot twin of the correspondingly-named `*Local*` op, produced
    // by the `assign_local_slots` finalize pass for `var`-declared names in
    // eligible functions. `u16` indexes the frame's slot vector
    // (`BytecodeFunction::slot_names` names each slot); the carried `Name` is
    // BOTH the diagnostic spelling AND the runtime fallback identity: a slot
    // that is `None` (the `var` statement hasn't executed yet on this control
    // path, or the name was `UnsetPath`-deleted) makes the op behave exactly
    // like its named twin, preserving CFML's order-sensitive `var` semantics
    // with no dominance analysis. Semantics notes:
    // * `LoadSlotKey`/`TryLoadSlotKey` are the `local.x` fused reads — their
    //   `None` fallback is the LoadLocalKey path (local-scope-only, Null on
    //   miss), NOT the scope chain.
    // * A declared slot always wins the scope chain (a `var` name shadows
    //   everything except reserved scope names, which are never slotted).
    DeclareSlot(u16, Name),
    LoadSlot(u16, Name),
    TryLoadSlot(u16, Name),
    StoreSlot(u16, Name),
    IncrementSlot(u16, Name),
    DecrementSlot(u16, Name),
    AddSlotConst(u16, Name, i64),
    MulSlotConst(u16, Name, i64),
    JumpIfSlotCmpConstFalse(u16, Name, i32, CmpOp, u32),
    ForSlotStep(u16, Name, i32, CmpOp, i32, u32),
    LoadSlotKey(u16, Name),
    TryLoadSlotKey(u16, Name),
    LoadSlotProperty(u16, Name, Name),
    TryLoadSlotProperty(u16, Name, Name),
    StoreSlotProperty(u16, Name, Name),
    ArrayAppendSlot(u16, Name),

    // `x &= <rhs>` on a plain variable: a LoadLocal/LoadSlot that MOVES a String
    // out of the frame's own local/slot when the right operand is simple, so the
    // Concat that follows appends to a uniquely-owned buffer instead of copying
    // the whole string (the variable still held a reference, so `try_unwrap`
    // always failed: an 11-step `&=` loop ran 2.5x slower than Lucee). The
    // StoreLocal/StoreSlot that follows writes the result back. Anywhere the
    // fast path does not apply (name not in the frame, non-String value, complex
    // right operand that could make Concat throw) it is exactly LoadLocal.
    TakeLocal(Name),
    TakeSlot(u16, Name),
    // `s.x &= <rhs>` with `s` a plain identifier: TryGetProperty that MOVES a
    // String out of the struct when the right operand is simple, for the same
    // reason as TakeLocal. Without it `variables.s &= "x"` copied the whole
    // string per append (quadratic: 3.2 µs/op at 400k appends against 79 ns
    // for a local). Anywhere the fast path does not apply it is exactly
    // TryGetProperty.
    TakeProperty(Name),

    // A template's literal text: `__writeText("<literal>")` as a statement, which
    // is what the tag preprocessor emits for every run of text (and whitespace)
    // between tags. Appends to the current output buffer with exactly the
    // `__writeText` rules (suppressed while enableCFOutputOnly > 0, auto-flush
    // checked). It used to be LoadGlobal + Call through the generic
    // `call_function` path — name lowercasing and the intercept guard chain per
    // blank line — which was the largest single item in ColdBox's tag-based
    // `Util.getInheritedMetaData` loop (4.4x slower than Lucee).
    WriteText(std::sync::Arc<str>),

    // One step of a for-in loop: stack [iterable, idx] -> [element] when
    // idx <= the iterable's LIVE length (as `IterLen` measures it), else pops
    // both and jumps to the target. Replaces `IterLen; Lte; JumpIfFalse;
    // LoadLocal iter; LoadLocal idx; <element fetch>` — six dispatches and a
    // second clone of the iterator handle per item (for-in ran 2.5x Lucee).
    ForInStep(u32),

    // Apply the default of declared parameter `idx` (named `Name`): pop the
    // evaluated default and bind it exactly as a supplied argument is bound —
    // the frame's local under the param's key, plus the `arguments` scope
    // (the eager struct, or the lazy frame's supplied bit). Replaces
    // `Dup; StoreLocal(name); SeedArgumentKey(name)`: the general store routed
    // every default through the full variable-store path, which re-scans the
    // parameter list per store (~200 ns per default; Lucee ~24), and in modern
    // localmode it made the default a LOCAL (Lucee keeps it in `arguments`).
    ApplyParamDefault(Name, u32),

    // Named function call: like Call but carries argument names for name-to-param mapping
    // (names, arg_count) — names[i] corresponds to the i-th arg on the stack
    CallNamed(Box<Vec<String>>, usize),

    // Explicit super(args) constructor call for a CFC whose parent is a Rust class.
    // Pops arg_count values, looks up the constructor registered under
    // this.__rust_extends, calls it, and stores the new NativeObject on
    // this.__super (replacing any default-constructed one). Pushes Null.
    CallRustSuperCtor(usize),

    /// Abandon the innermost `n` open output captures (`<cfsavecontent>`,
    /// `<cfsilent>`, a query or mail body): discard each captured buffer and
    /// restore the enclosing one. Emitted before a `break`/`continue` that jumps
    /// out of a capture body, where the matching `__cfsavecontent_end()` will
    /// never run, so the buffer would stay open and swallow the rest of the
    /// page. The capture's `variable=` is left unassigned, as in Lucee.
    /// Appended to the enum so the variants before it keep their serialized index.
    AbandonCapture(usize),
    /// Coverage (`cfml_coverage`): count one execution of a registered
    /// statement or decision arm — (file, site). Only emitted when coverage is on.
    CoverageHit(u32, u32),
    /// Coverage: the top of the stack (left there) is the value of an operand of `&&` / `||`:
    /// count (file, site if true, site if false). A value that cannot be coerced counts nothing;
    /// the jump that follows raises the error. Only emitted when coverage is on.
    CoverageCond(u32, u32, u32),
    /// Coverage: the top of the stack (left there) is the left side of `?:` / `??`: count
    /// (file, site) when it is not null. Only emitted when coverage is on.
    CoverageNotNull(u32, u32),
}

impl BytecodeOp {
    /// A string-literal op, its encoding class scanned once here.
    #[inline]
    pub fn str(s: impl Into<String>) -> Self {
        BytecodeOp::String(cfml_common::cfmstr::CfmString::scanned(s.into()))
    }

    /// Heap carried by this op's OPERANDS, for memory reporting only.
    ///
    /// `size_of::<BytecodeOp>() * capacity` counts the instruction vector but
    /// not what the operands point at, so a template full of string literals
    /// and named-argument lists reported a fraction of its real size — the
    /// debug footer's "Compiled code" pot read ~76 MB on a Preside server the
    /// heap profiler put nearer 121 MB.
    ///
    /// Shared operands are counted ONCE per distinct backing store: the
    /// compiler interns literals heavily, so charging every referencing site
    /// would multiply one string by the number of places it is used. Variants
    /// not listed carry no heap of their own.
    pub fn operand_heap_bytes(&self, seen: &mut std::collections::HashSet<usize>) -> u64 {
        #[inline]
        fn once(seen: &mut std::collections::HashSet<usize>, ptr: usize, bytes: u64) -> u64 {
            if seen.insert(ptr) { bytes } else { 0 }
        }
        fn names(v: &[String]) -> u64 {
            24 + v.iter().map(|x| 24 + x.len() as u64).sum::<u64>()
        }
        match self {
            BytecodeOp::String(a) => once(
                seen,
                a.identity_ptr() as *const () as usize,
                40 + a.len() as u64,
            ),
            BytecodeOp::UnsetPath(a) | BytecodeOp::Include(a) => once(
                seen,
                std::sync::Arc::as_ptr(a) as *const () as usize,
                32 + a.len() as u64,
            ),
            BytecodeOp::WriteText(a) => once(
                seen,
                a.as_ptr() as *const () as usize,
                16 + a.len() as u64,
            ),
            BytecodeOp::BuildStructStatic(a) => once(
                seen,
                a.as_ptr() as *const () as usize,
                16 + (a.len() * std::mem::size_of::<Name>()) as u64,
            ),
            BytecodeOp::SetScopePath(a) => once(
                seen,
                std::sync::Arc::as_ptr(a) as *const () as usize,
                16 + std::mem::size_of::<ScopePath>() as u64,
            ),
            BytecodeOp::NewObjectNamed(v, _)
            | BytecodeOp::CallComputedMethodNamed(v, _)
            | BytecodeOp::CallNamed(v, _) => names(v),
            BytecodeOp::CallMethod(_, _, Some(v)) => names(v),
            _ => 0,
        }
    }

    /// Dense opcode index for the dynamic op census (`op-census` builds).
    /// Generated from the variant order of this enum; kept in lockstep with
    /// [`Self::CENSUS_NAMES`].
    #[inline]
    pub fn census_index(&self) -> usize {
        match self {
            Self::Null => 0,
            Self::True => 1,
            Self::False => 2,
            Self::Integer(..) => 3,
            Self::Double(..) => 4,
            Self::String(..) => 5,
            Self::LoadLocal(..) => 6,
            Self::StoreLocal(..) => 7,
            Self::ArrayAppendLocal(..) => 8,
            Self::LoadGlobal(..) => 9,
            Self::LoadVariablesKey(..) => 10,
            Self::StoreGlobal(..) => 11,
            Self::Pop => 12,
            Self::Dup => 13,
            Self::Swap => 14,
            Self::Add => 15,
            Self::Sub => 16,
            Self::Mul => 17,
            Self::Div => 18,
            Self::Mod => 19,
            Self::Pow => 20,
            Self::IntDiv => 21,
            Self::Negate => 22,
            Self::Concat => 23,
            Self::Eq => 24,
            Self::Neq => 25,
            Self::StrictEq => 26,
            Self::StrictNeq => 27,
            Self::Lt => 28,
            Self::Lte => 29,
            Self::Gt => 30,
            Self::Gte => 31,
            Self::Contains => 32,
            Self::DoesNotContain => 33,
            Self::Or => 34,
            Self::Not => 35,
            Self::Xor => 36,
            Self::Eqv => 37,
            Self::Imp => 38,
            Self::Jump(..) => 39,
            Self::JumpIfFalse(..) => 40,
            Self::JumpIfTrue(..) => 41,
            Self::JumpIfLocalCmpConstFalse(..) => 42,
            Self::ForLoopStep(..) => 43,
            Self::Call(..) => 44,
            Self::Return => 45,
            Self::BuildArray(..) => 46,
            Self::BuildStruct(..) => 47,
            Self::GetIndex => 48,
            Self::SetIndex => 49,
            Self::GetProperty(..) => 50,
            Self::TryGetProperty(..) => 51,
            Self::LoadSuper => 52,
            Self::LoadStaticHolder(..) => 53,
            Self::GetStaticProperty(..) => 54,
            Self::LoadLocalProperty(..) => 55,
            Self::StoreLocalProperty(..) => 56,
            Self::LoadLocalKey(..) => 57,
            Self::TryLoadLocalProperty(..) => 58,
            Self::TryLoadLocalKey(..) => 59,
            Self::SetProperty(..) => 60,
            Self::SetDynamicVar => 61,
            Self::UnsetPath(..) => 62,
            Self::DeleteScopeKey(..) => 63,
            Self::NewObject(..) => 64,
            Self::NewObjectNamed(..) => 65,
            Self::DefineFunction(..) => 66,
            Self::Increment(..) => 67,
            Self::Decrement(..) => 68,
            Self::AddLocalConst(..) => 69,
            Self::MulLocalConst(..) => 70,
            Self::TryStart(..) => 71,
            Self::TryEnd => 72,
            Self::Throw => 73,
            Self::Rethrow => 74,
            Self::SaveException => 75,
            Self::RestoreException => 76,
            Self::SetLastExceptionFromLocal(..) => 77,
            Self::CatchMatch(..) => 78,
            Self::CallMethod(..) => 79,
            Self::CallMethodNamed(..) => 80,
            Self::CallComputedMethod(..) => 81,
            Self::CallComputedMethodNamed(..) => 82,
            Self::Include(..) => 83,
            Self::IncludeDynamic => 84,
            Self::IsNull => 85,
            Self::JumpIfNotNull(..) => 86,
            Self::JumpIfArgPresent(..) => 87,
            Self::ValidateParamType(..) => 88,
            Self::Halt => 89,
            Self::IsDefined(..) => 90,
            Self::ConcatArrays => 91,
            Self::MergeStructs => 92,
            Self::CallSpread => 93,
            Self::LineInfo(..) => 94,
            Self::TagLoopBack(..) => 95,
            Self::AbandonTagPairs(..) => 96,
            Self::TryLoadLocal(..) => 97,
            Self::DeclareLocal(..) => 98,
            Self::DeclareSlot(..) => 99,
            Self::LoadSlot(..) => 100,
            Self::TryLoadSlot(..) => 101,
            Self::StoreSlot(..) => 102,
            Self::IncrementSlot(..) => 103,
            Self::DecrementSlot(..) => 104,
            Self::AddSlotConst(..) => 105,
            Self::MulSlotConst(..) => 106,
            Self::JumpIfSlotCmpConstFalse(..) => 107,
            Self::ForSlotStep(..) => 108,
            Self::LoadSlotKey(..) => 109,
            Self::TryLoadSlotKey(..) => 110,
            Self::LoadSlotProperty(..) => 111,
            Self::TryLoadSlotProperty(..) => 112,
            Self::StoreSlotProperty(..) => 113,
            Self::ArrayAppendSlot(..) => 114,
            Self::CallNamed(..) => 115,
            Self::CallRustSuperCtor(..) => 116,
            Self::CallBuiltin(..) => 117,
            Self::SeedArgumentKey(..) => 118,
            Self::StoreLocalScopeKey(..) => 119,
            Self::DefineComponentMethods(..) => 120,
            Self::StoreVariablesKey(..) => 121,
            Self::BuildStructStatic(..) => 122,
            Self::LoadArgKey(..) => 123,
            Self::TryLoadArgKey(..) => 124,
            Self::SetScopePath(..) => 125,
            Self::TryGetIndex => 126,
            Self::IterLen => 127,
            Self::ArgConcatWriteThrough(..) => 128,
            Self::ForInPrepare => 129,
            Self::ForInExit => 130,
            Self::TakeLocal(..) => 131,
            Self::TakeSlot(..) => 132,
            Self::WriteText(..) => 133,
            Self::ForInStep(..) => 134,
            Self::ApplyParamDefault(..) => 135,
            Self::TakeProperty(..) => 136,
            Self::AbandonCapture(..) => 137,
            Self::CoverageHit(..) => 138,
            Self::CoverageCond(..) => 139,
            Self::CoverageNotNull(..) => 140,
        }
    }

    /// Variant names, indexed by [`Self::census_index`].
    pub const CENSUS_NAMES: [&'static str; 141] = [
        "Null",
        "True",
        "False",
        "Integer",
        "Double",
        "String",
        "LoadLocal",
        "StoreLocal",
        "ArrayAppendLocal",
        "LoadGlobal",
        "LoadVariablesKey",
        "StoreGlobal",
        "Pop",
        "Dup",
        "Swap",
        "Add",
        "Sub",
        "Mul",
        "Div",
        "Mod",
        "Pow",
        "IntDiv",
        "Negate",
        "Concat",
        "Eq",
        "Neq",
        "StrictEq",
        "StrictNeq",
        "Lt",
        "Lte",
        "Gt",
        "Gte",
        "Contains",
        "DoesNotContain",
        "Or",
        "Not",
        "Xor",
        "Eqv",
        "Imp",
        "Jump",
        "JumpIfFalse",
        "JumpIfTrue",
        "JumpIfLocalCmpConstFalse",
        "ForLoopStep",
        "Call",
        "Return",
        "BuildArray",
        "BuildStruct",
        "GetIndex",
        "SetIndex",
        "GetProperty",
        "TryGetProperty",
        "LoadSuper",
        "LoadStaticHolder",
        "GetStaticProperty",
        "LoadLocalProperty",
        "StoreLocalProperty",
        "LoadLocalKey",
        "TryLoadLocalProperty",
        "TryLoadLocalKey",
        "SetProperty",
        "SetDynamicVar",
        "UnsetPath",
        "DeleteScopeKey",
        "NewObject",
        "NewObjectNamed",
        "DefineFunction",
        "Increment",
        "Decrement",
        "AddLocalConst",
        "MulLocalConst",
        "TryStart",
        "TryEnd",
        "Throw",
        "Rethrow",
        "SaveException",
        "RestoreException",
        "SetLastExceptionFromLocal",
        "CatchMatch",
        "CallMethod",
        "CallMethodNamed",
        "CallComputedMethod",
        "CallComputedMethodNamed",
        "Include",
        "IncludeDynamic",
        "IsNull",
        "JumpIfNotNull",
        "JumpIfArgPresent",
        "ValidateParamType",
        "Halt",
        "IsDefined",
        "ConcatArrays",
        "MergeStructs",
        "CallSpread",
        "LineInfo",
        "TagLoopBack",
        "AbandonTagPairs",
        "TryLoadLocal",
        "DeclareLocal",
        "DeclareSlot",
        "LoadSlot",
        "TryLoadSlot",
        "StoreSlot",
        "IncrementSlot",
        "DecrementSlot",
        "AddSlotConst",
        "MulSlotConst",
        "JumpIfSlotCmpConstFalse",
        "ForSlotStep",
        "LoadSlotKey",
        "TryLoadSlotKey",
        "LoadSlotProperty",
        "TryLoadSlotProperty",
        "StoreSlotProperty",
        "ArrayAppendSlot",
        "CallNamed",
        "CallRustSuperCtor",
        "CallBuiltin",
        "SeedArgumentKey",
        "StoreLocalScopeKey",
        "DefineComponentMethods",
        "StoreVariablesKey",
        "BuildStructStatic",
        "LoadArgKey",
        "TryLoadArgKey",
        "SetScopePath",
        "TryGetIndex",
        "IterLen",
        "ArgConcatWriteThrough",
        "ForInPrepare",
        "ForInExit",
        "TakeLocal",
        "TakeSlot",
        "WriteText",
        "ForInStep",
        "ApplyParamDefault",
        "TakeProperty",
        "AbandonCapture",
        "CoverageHit",
        "CoverageCond",
        "CoverageNotNull",
    ];
}

/// True if `name` is a registered builtin the VM does not intercept, i.e. safe to bind at
/// compile time via [`BytecodeOp::CallBuiltin`].
///
/// This replaced a hand-curated 19-name allowlist. The curated list could only ever cover
/// names someone had personally verified against `call_function`'s 7,496-line intercept
/// chain — and that chain contains traps: `arrayFindNoCase` looks exactly like a pure list
/// helper and IS intercepted. Deriving the answer from
/// [`cfml_common::builtins_meta`] covers all ~541 non-intercepted builtins instead of 19,
/// and both of its lists are guarded by tests against the real registration table and the
/// real chain, so they cannot silently rot.
#[inline]
fn is_direct_builtin(name: &str) -> bool {
    // `name` arrives in source casing; the declared lists are lowercase.
    let lower = name.to_ascii_lowercase();
    // An extension's BIF is bound at compile time on the same terms as a
    // compiled-in one. It cannot be VM-intercepted by construction (the
    // intercept chain knows nothing about it), and extensions load before
    // anything is compiled and are never unloaded — so the answer cannot change
    // under a compiled template. Worth ~195 ns per call: the ABI crossing is a
    // small part of an extension call, and the generic dispatch path is most
    // of it.
    cfml_common::builtins_meta::is_pure_builtin(&lower)
        || cfml_common::builtins_meta::is_foreign_builtin(&lower)
}


impl CfmlCompiler {
    /// GH #351 — is `local` a SCOPE in the code currently being compiled?
    ///
    /// Only inside a function body. At page level, and in a CFC
    /// pseudo-constructor, Lucee has no `local` scope at all: `local` is an
    /// ordinary variable name, so `local.foo = 1` creates a `variables.local`
    /// struct and reading `local` before that throws "variable [local] doesn't
    /// exist". The `local.X` fast paths below all compile the member to a
    /// *frame* key (`StoreLocal`/`LoadLocalKey`), which at page level wrote
    /// straight into page `variables` — code written that way worked here and
    /// broke on the reference engine.
    ///
    /// When this is false the callers fall through to the generic
    /// `LoadLocal("local")` path, which the VM resolves against the frame's
    /// real local-scope status (`current_frame_has_local_scope`). That runtime
    /// check is what keeps a template `include`d from INSIDE a function working:
    /// it compiles as `__main__` (depth 0) but does own a shared `local` scope
    /// at run time.
    fn take_instr_scratch(&mut self) -> Vec<BytecodeOp> {
        self.instr_scratch.pop().unwrap_or_default()
    }

    /// Copy a finished body out at its exact size and keep the buffer.
    fn finish_instr_scratch(&mut self, mut buf: Vec<BytecodeOp>) -> Vec<BytecodeOp> {
        let out: Vec<BytecodeOp> = buf.drain(..).collect();
        // Keep a handful of warm buffers; a pathological body must not pin a
        // huge one for the rest of the compile.
        if self.instr_scratch.len() < 8 && buf.capacity() <= 1 << 16 {
            self.instr_scratch.push(buf);
        }
        out
    }

    fn local_is_scope(&self) -> bool {
        self.local_scope_depth > 0
    }
}

impl CfmlCompiler {
    pub fn new() -> Self {
        Self {
            program: BytecodeProgram {
                functions: vec![Arc::new(BytecodeFunction {
                    name: "__main__".to_string(),
                    params: Vec::new(),
                    param_keys: Default::default(),
                    name_shared: Default::default(),
                    source_file_shared: Default::default(),
                    args_needed: Default::default(),
                    rebinds_param: Default::default(),
                    args_never_escapes: Default::default(),
                    local_may_escape: Default::default(),
                    params_marker: Default::default(),
                    cfc_body: Default::default(),
                    source_file_value: Default::default(),
                    required_params: Vec::new(),
                    has_default: Vec::new(),
                    instructions: Vec::new(),
                    source_file: None,
                    global_id: next_global_fn_id(),
                    declared_local_mode: None,
                    param_types: Vec::new(),
                    return_type: None,
                    param_annotations: Vec::new(),
                    param_defaults: Vec::new(),
                    is_component_method: false,
                    access: cfml_common::dynamic::CfmlAccess::Public,
                    metadata: Vec::new(),
                    is_generated_accessor: false,
                    output_suppressed: false,
                    is_template_frame: false,
            chain_tier: 0,
            slot_names: Vec::new(),
                })],
                template_classes: Default::default(),
            },
            loop_stack: Vec::new(),
            tag_pair_stack: Vec::new(),
            finally_stack: Vec::new(),
            open_tries: Vec::new(),
            catch_region_finally: Vec::new(),
            finally_exc_counter: 0,
            cov: Default::default(),
            catch_var_stack: Vec::new(),
            function_depth: 0,
            local_scope_depth: 0,
            current_fn_local_mode: None,
            in_component_method: false,
            in_component_body: false,
            instr_scratch: Vec::new(),
            discard_assign_value: false,
            source_file: None,
        }
    }

    /// Builder: stamp the source file path onto this program's functions so
    /// they carry a stable `(source_file, name, ordinal)` identity. Used by
    /// `compile_file_cached`; the CLI direct-compile path leaves it `None`.
    pub fn with_source_file(mut self, source_file: Option<String>) -> Self {
        self.source_file = source_file;
        self
    }

    /// Flatten a member-access chain like a.b.c into "a.b.c" for dotted new expressions.
    fn flatten_member_access(expr: &Expression) -> Option<String> {
        match expr {
            Expression::Identifier(ident) => Some(ident.name.clone()),
            Expression::MemberAccess(access) => {
                if let Some(base) = Self::flatten_member_access(&access.object) {
                    Some(format!("{}.{}", base, access.member))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Determine write-back target for a method call from the AST.
    /// Returns Some((var_name, Some(prop_name))) for obj.prop.method()
    /// or Some((var_name, None)) for var.method()
    fn method_call_write_back(object: &Expression) -> Option<Box<Vec<String>>> {
        // Recursively collect the member access chain: a.b.c.method()
        // returns vec!["a", "b", "c"]
        fn collect_path(expr: &Expression, path: &mut Vec<String>) -> bool {
            match expr {
                Expression::Identifier(ident) => {
                    path.push(ident.name.clone());
                    true
                }
                Expression::This(_) => {
                    path.push("this".to_string());
                    true
                }
                Expression::Super(_) => {
                    path.push("this".to_string());
                    true
                }
                Expression::MemberAccess(access) => {
                    if collect_path(&access.object, path) {
                        path.push(access.member.clone());
                        true
                    } else {
                        false
                    }
                }
                Expression::MethodCall(call) => {
                    // For chained calls like a.b().c(), extract the root path
                    // so all calls in the chain write back to the same variable.
                    // BUT: if the inner method returns a new value distinct from
                    // its receiver (filter/map/slice/etc.), the outer call is
                    // operating on that new value, not on `a` — so propagating
                    // the path would cause the outer call's result to clobber
                    // `a`. Break the chain for known transformative methods.
                    let inner_lower = call.method.to_lowercase();
                    let is_transformative = matches!(
                        inner_lower.as_str(),
                        "filter" | "map" | "slice" | "reduce" | "tolist"
                        | "toarray" | "tojson" | "serializejson" | "merge"
                        | "splice" | "indexexists" | "keyarray" | "keylist"
                        | "valuearray" | "copy"
                        // Element/key lookups return a looked-up value (struct
                        // entry, array index), NOT the receiver — so the outer
                        // call in `states.find( k ).process()` operates on that
                        // element and must NOT inherit the receiver's write-back
                        // path. Without this break, a chained non-mutating method
                        // (e.g. `.process()`) propagates its `this` snapshot back
                        // onto `states.find`'s receiver, clobbering it (ColdBox
                        // InterceptorService.processState: `interceptionStates`
                        // got replaced by an InterceptorState on the 2nd call).
                        | "find" | "findnocase"
                    );
                    if is_transformative {
                        return false;
                    }
                    collect_path(&call.object, path)
                }
                _ => false,
            }
        }

        let mut path = Vec::new();
        if collect_path(object, &mut path) {
            Some(Box::new(path))
        } else {
            None
        }
    }

    /// Register a finished function on the program, trimming its allocation
    /// slack first. Every site that adds a compiled function goes through here
    /// so a new one can't silently reintroduce the untrimmed path.
    fn push_function(&mut self, mut func: BytecodeFunction) -> usize {
        func.finalize();
        self.program.functions.push(Arc::new(func));
        self.program.functions.len() - 1
    }

    /// Compile a template class as the CFC it would be in a file of its own.
    fn compile_template_class(&self, component: &Component, location: &cfml_common::position::SourceLocation) -> TemplateClass {
        let path = format!("{}${}", self.source_file.as_deref().unwrap_or(""), component.name);
        let mut own = component.clone();
        own.is_template_class = false;
        let mut sub = CfmlCompiler::new().with_source_file(Some(path.clone()));
        sub.inherit_coverage(self);
        let program = sub.compile(Program {
            statements: vec![CfmlNode::Statement(Statement::ComponentDecl(Box::new(ComponentDecl {
                component: own,
            })))],
            location: location.clone(),
        });
        TemplateClass { name: component.name.clone(), path: Arc::from(path), program: Arc::new(program) }
    }

    pub fn compile(mut self, ast: Program) -> BytecodeProgram {
        let mut instructions = Vec::new();

        // Hoist top-level function declarations: standard CFML behaviour is
        // that <cffunction> / `function f(){}` declarations at template scope
        // are callable from anywhere in the template, regardless of textual
        // order. Compile each top-level FunctionDecl up front so its name is
        // bound before the body runs, then re-emit DefineFunction+StoreLocal
        // at the original textual position. The re-emit re-runs the
        // closure-env sync (DefineFunction folds current locals into the
        // shared closure env), preserving the snapshot semantics that
        // existing scope-capture tests rely on.
        let mut hoisted_indices: Vec<usize> = Vec::new();
        for node in &ast.statements {
            if let CfmlNode::Statement(Statement::FunctionDecl(fd)) = node {
                self.compile_function_decl(&fd.func, &mut instructions);
                // compile_function_decl ends with DefineFunction(idx) +
                // StoreLocal(name); the function's idx is the one in that
                // penultimate op (it is NOT len()-1 of program.functions
                // because nested anon-fn decls inside the body push their
                // own entries first).
                let idx = match instructions.get(instructions.len().saturating_sub(2)) {
                    Some(BytecodeOp::DefineFunction(i)) => *i,
                    _ => panic!("compile_function_decl did not end with DefineFunction"),
                };
                hoisted_indices.push(idx);
            }
        }
        // Template classes (`class Dog { … }` among other code) are not code that
        // runs where it is written: each compiles to a CFC program of its own
        // (see `BytecodeProgram::template_classes`), which the VM consults when
        // `new Dog()` names no file. That also hoists them, as on BoxLang —
        // `new Dog()` works above the declaration.
        // Never in a `.cfc`: its component IS the file's class and must build
        // the file's own program, even if something else sits at top level
        // beside it (the parser cannot see the file type).
        let in_cfc = self
            .source_file
            .as_deref()
            .is_some_and(|f| f.len() >= 4 && f[f.len() - 4..].eq_ignore_ascii_case(".cfc"));
        let is_template_class = |node: &CfmlNode| {
            matches!(node, CfmlNode::Statement(Statement::ComponentDecl(cd)) if is_template_class_decl(in_cfc, cd))
        };
        // The program also carries the inner classes of the component this file
        // defines (`class Outer { class Inner { … } }`), under
        // `<this file>$<Inner>` — for a template class's own program that is
        // `<page>$<Outer>$<Inner>`. Same lookup, one level further in.
        let template_classes: Vec<TemplateClass> = ast
            .statements
            .iter()
            .filter_map(|node| match node {
                CfmlNode::Statement(Statement::ComponentDecl(cd)) => Some(cd),
                _ => None,
            })
            .flat_map(|cd| {
                if is_template_class_decl(in_cfc, cd) {
                    vec![self.compile_template_class(&cd.component, &ast.location)]
                } else {
                    cd.component
                        .inner_classes
                        .iter()
                        .map(|inner| self.compile_template_class(inner, &ast.location))
                        .collect()
                }
            })
            .collect();
        self.program.template_classes = template_classes.into();
        let mut hoist_iter = hoisted_indices.into_iter();
        for node in &ast.statements {
            if is_template_class(node) {
                continue;
            }
            if let CfmlNode::Statement(Statement::FunctionDecl(fd)) = node {
                let idx = hoist_iter.next().expect("hoist index");
                instructions.push(BytecodeOp::DefineFunction(idx));
                instructions.push(BytecodeOp::StoreLocal(Name::from(&fd.func.name)));
            } else {
                self.compile_node(node, &mut instructions);
            }
        }

        instructions.push(BytecodeOp::Halt);

        // functions[0] is the template body itself; its instruction vector is
        // assigned here rather than via `push_function`, so trim it explicitly.
        instructions.shrink_to_fit();
        let main = Arc::get_mut(&mut self.program.functions[0]).unwrap();
        main.instructions = instructions;
        // A component's PSEUDO-CONSTRUCTOR is this `__main__` body (the VM clones
        // it as `__cfc_body__`), so `<cfcomponent output="false">` has to reach it
        // the same way `<cffunction output="false">` reaches a method: as an
        // `output` entry in the frame's metadata, which `finalize()` turns into
        // `output_suppressed`. Without this the component attribute was parsed,
        // stored in `__metadata`, and then ignored at execution — every
        // instantiation of a TAG-BASED CFC emitted its own inter-tag whitespace
        // into the response. Lucee emits nothing for `output="false"` and leaks
        // the whitespace for `output="true"`/no attribute (verified against
        // 7.1.0+204), which is exactly what this reproduces. Component metadata
        // keys are lower-cased by the tag preprocessor and the script parser, but
        // compare loosely anyway — the same shape a method's `finalize()` accepts.
        if let Some(CfmlNode::Statement(Statement::ComponentDecl(cd))) = ast
            .statements
            .iter()
            .find(|n| matches!(n, CfmlNode::Statement(Statement::ComponentDecl(_))))
        {
            if let Some((k, v)) = cd
                .component
                .metadata
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("output"))
            {
                main.metadata.push((k.clone(), v.clone()));
            }
        }
        main.finalize();
        self.program.functions.shrink_to_fit();
        pool_operand_strings(&mut self.program);

        self.program
    }

    fn is_assignment(expr: &Expression) -> bool {
        matches!(expr, Expression::BinaryOp(b) if b.operator == BinaryOpType::Assign)
    }

    fn compile_node(&mut self, node: &CfmlNode, instructions: &mut Vec<BytecodeOp>) {
        match node {
            CfmlNode::Statement(stmt) => self.compile_statement(stmt, instructions),
            CfmlNode::Expression(expr) => {
                self.discard_assign_value = Self::is_assignment(expr);
                self.compile_expression(expr, instructions);
                instructions.push(BytecodeOp::Pop);
            }
        }
    }

    /// Check if an expression is a call to a known mutating function with a simple
    /// variable as the first argument. Returns the variable name for write-back.
    /// e.g. structAppend(myStruct, other) → Some("myStruct")
    /// Unwind for a `break`/`continue` leaving the frame entered at `pair_depth`
    /// / `finally_depth`: abandon every custom-tag pair and output capture opened
    /// since and still open here, and run the `finally` blocks it escapes.
    ///
    /// Innermost first. A `finally` that opened inside a capture runs while the
    /// capture is still open (its output belongs to the discarded body, as in
    /// Lucee); one that opened outside it runs after. Custom-tag pairs keep their
    /// older order (abandoned first, every finally after). No-op when nothing is
    /// open, the overwhelmingly common case, so ordinary `break`/`continue`
    /// codegen is unchanged.
    fn emit_unwind(
        &mut self,
        pair_depth: usize,
        finally_depth: usize,
        try_depth: usize,
        instructions: &mut Vec<BytecodeOp>,
    ) {
        let pairs: Vec<TagPair> = self.tag_pair_stack.get(pair_depth..).map(|p| p.to_vec()).unwrap_or_default();
        let mut finally_cur = self.finally_stack.len();
        // The `TryEnd`s the ranges emit pop `open_tries`; restore it afterwards.
        let saved_tries = self.open_tries.clone();
        // Pending run of abandons of one kind: (is_capture, count).
        let mut run: Option<(bool, usize)> = None;
        let flush = |run: &mut Option<(bool, usize)>, instructions: &mut Vec<BytecodeOp>| {
            if let Some((is_capture, n)) = run.take() {
                instructions.push(if is_capture { BytecodeOp::AbandonCapture(n) } else { BytecodeOp::AbandonTagPairs(n) });
            }
        };
        for pair in pairs.iter().rev() {
            let is_capture = matches!(pair, TagPair::Capture { .. });
            if let TagPair::Capture { finally_depth: opened_at, try_depth: tries_at, keep } = pair {
                if finally_cur > *opened_at {
                    flush(&mut run, instructions);
                    self.emit_finally_range(*opened_at, finally_cur, *tries_at, instructions);
                    finally_cur = *opened_at;
                }
                if let Some(loc) = keep {
                    // Not abandoned: end it as its own end statement would, so
                    // the text written before the jump reaches the page.
                    flush(&mut run, instructions);
                    self.emit_kept_capture_end(*loc, instructions);
                    continue;
                }
            }
            run = match run {
                Some((k, n)) if k == is_capture => Some((k, n + 1)),
                other => {
                    let mut other = other;
                    flush(&mut other, instructions);
                    Some((is_capture, 1))
                }
            };
        }
        flush(&mut run, instructions);
        self.emit_finally_range(finally_depth, finally_cur, try_depth, instructions);
        self.open_tries = saved_tries;
    }

    /// Emit, innermost first, the `finally` bodies `finally_stack[from..to]`, and
    /// a `TryEnd` for each open `try` handler above `try_depth` that the jump
    /// leaves. The runtime jump runs neither, so without this a `break` out of a
    /// `transaction { }` / `lock { }` / `try {} finally {}` skipped the cleanup
    /// entirely (GH #308) and a handler leaked to catch an unrelated later
    /// exception. Pops `open_tries` as it emits; the caller restores it.
    fn emit_finally_range(&mut self, from: usize, to: usize, try_depth: usize, instructions: &mut Vec<BytecodeOp>) {
        // Detach the finallys so a `return`/`rethrow` inside one does not re-emit
        // the very finally that contains it (as the `return` path does).
        let saved = std::mem::take(&mut self.finally_stack);
        let to = to.min(saved.len());
        // Interleave innermost first: a try's `TryEnd` precedes its own finally
        // (the finally runs outside the handler) but follows every inner one.
        for i in (from..to).rev() {
            while self.open_tries.len() > try_depth
                && self
                    .open_tries
                    .last()
                    .is_some_and(|&(m, has_fin)| m > i || (m == i && has_fin))
            {
                self.open_tries.pop();
                instructions.push(BytecodeOp::TryEnd);
            }
            for st in &saved[i] {
                self.compile_statement(st, instructions);
            }
        }
        while self.open_tries.len() > try_depth {
            self.open_tries.pop();
            instructions.push(BytecodeOp::TryEnd);
        }
        self.finally_stack = saved;
    }

    /// Emit `writeOutput(__cfprocessingdirective_collapse(__cfsavecontent_end()))`,
    /// the statement that ends a `keep` capture (see [`TagPair::Capture`]), for a
    /// `break`/`continue` that jumps past the one in the source.
    fn emit_kept_capture_end(&mut self, loc: SourceLocation, instructions: &mut Vec<BytecodeOp>) {
        let call = |name: &str, arguments: Vec<Expression>| {
            Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(Expression::Identifier(Identifier { name: name.to_string(), location: loc })),
                arguments,
                location: loc,
            }))
        };
        let end = Statement::Expression(ExpressionStatement {
            expr: call(
                "writeOutput",
                vec![call("__cfprocessingdirective_collapse", vec![call("__cfsavecontent_end", vec![])])],
            ),
            location: loc,
        });
        // Compiling the end call pops the innermost capture; the jump leaves the
        // statement stream's own bookkeeping as it was.
        let saved = self.tag_pair_stack.clone();
        self.compile_statement(&end, instructions);
        self.tag_pair_stack = saved;
    }

    /// `Some(true)` for a call to `__cfsavecontent_start`, `Some(false)` for
    /// `__cfsavecontent_end`: the engine's output-capture pair.
    fn capture_call(call: &FunctionCall) -> Option<bool> {
        if let Expression::Identifier(ident) = &*call.name {
            if ident.name.eq_ignore_ascii_case("__cfsavecontent_start") {
                return Some(true);
            }
            if ident.name.eq_ignore_ascii_case("__cfsavecontent_end") {
                return Some(false);
            }
        }
        None
    }

    /// `Some(true)` for a lowered `__cfcustomtag_start(...)` statement,
    /// `Some(false)` for its matching `__cfcustomtag_end()`, `None` otherwise.
    /// These names are emitted by the tag preprocessor for a custom tag written
    /// with a body; they are not spellable as ordinary CFML identifiers.
    fn custom_tag_pair_call(expr: &Expression) -> Option<bool> {
        if let Expression::FunctionCall(call) = expr {
            if let Expression::Identifier(ident) = &*call.name {
                // `__cftag_start`/`__cftag_end` bracket an extension-provided
                // tag (GH #560). It shares the VM's custom-tag stack, so a
                // `break` out of its body must abandon it the same way.
                if ident.name.eq_ignore_ascii_case("__cfcustomtag_start")
                    || ident.name.eq_ignore_ascii_case("__cftag_start")
                {
                    return Some(true);
                }
                if ident.name.eq_ignore_ascii_case("__cfcustomtag_end")
                    || ident.name.eq_ignore_ascii_case("__cftag_end")
                {
                    return Some(false);
                }
            }
        }
        None
    }

    fn is_mutating_standalone_call(expr: &Expression) -> bool {
        if let Expression::FunctionCall(call) = expr {
            if let Expression::Identifier(ident) = &*call.name {
                let name_lower = ident.name.to_lowercase();
                // NB: structDelete is intentionally absent — it mutates the
                // shared struct handle in place AND returns a BOOLEAN (Lucee/ACF
                // semantics), so storing its return value back over the first
                // arg would clobber the struct variable with `true`/`false`.
                // querySort is absent for exactly the same reason (GH #345): it
                // sorts the shared query handle in place and returns a boolean.
                // So is every other query mutator: they all change the shared
                // query in place and return a status value (queryDeleteRow
                // `true`, queryDeleteColumn the removed values, queryAddColumn
                // the column number) that must not land over the query.
                // GH #430: the whole ARRAY family left for the same reason. Those
                // BIFs now return Lucee's status value (`true`, or the new length
                // for arrayPush/arrayUnshift) rather than the mutated array, and
                // storing THAT back over the first argument replaces the array
                // with a boolean. They never needed the write-back: CfmlArray is
                // an Arc-shared handle, so the in-place mutation already reaches
                // every alias. (`arrayAppend(<ident>, v)` keeps its fused
                // ArrayAppendLocal fast path — see `is_inplace_array_append`,
                // which is now checked independently of this list.)
                return matches!(name_lower.as_str(),
                    "structappend" | "structinsert" | "structupdate" |
                    "structclear"
                ) && !call.arguments.is_empty();
            }
        }
        false
    }

    /// When `expr` is `StructDelete(<reservedScope>, keyExpr [, …])`, returns the
    /// scope name and the key expression. Used to delete straight from the live
    /// scope (scopes don't share their backing when passed as a builtin arg).
    fn structdelete_scope_target(expr: &Expression) -> Option<(String, &Expression)> {
        if let Expression::FunctionCall(call) = expr {
            if let Expression::Identifier(ident) = &*call.name {
                if ident.name.eq_ignore_ascii_case("structdelete") && call.arguments.len() >= 2 {
                    if let Expression::Identifier(scope) = &call.arguments[0] {
                        if Self::is_reserved_scope_name(&scope.name)
                            && !matches!(&call.arguments[1], Expression::NamedArgument(_))
                        {
                            return Some((scope.name.to_lowercase(), &call.arguments[1]));
                        }
                    }
                }
            }
        }
        None
    }

    /// True when `expr` is exactly `structClear(arguments)`.
    fn is_structclear_arguments(expr: &Expression) -> bool {
        if let Expression::FunctionCall(call) = expr {
            if let Expression::Identifier(ident) = &*call.name {
                if ident.name.eq_ignore_ascii_case("structclear") && call.arguments.len() == 1 {
                    if let Expression::Identifier(scope) = &call.arguments[0] {
                        return scope.name.eq_ignore_ascii_case("arguments");
                    }
                }
            }
        }
        false
    }

    /// True when `expr` is exactly `arrayAppend(<ident>, value)` — a two-arg
    /// append whose first argument is the given simple identifier and which is
    /// not a reserved scope name. These compile to the fused `ArrayAppendLocal`
    /// op for an O(1) in-place append. The merge form (`arrayAppend(a, b, true)`)
    /// and member-access targets keep the generic clone+store path.
    fn is_inplace_array_append(expr: &Expression, ident: &Identifier) -> bool {
        if let Expression::FunctionCall(call) = expr {
            if let Expression::Identifier(name) = &*call.name {
                if name.name.eq_ignore_ascii_case("arrayappend")
                    && call.arguments.len() == 2
                    && !call.arguments.iter().any(|a| matches!(a, Expression::NamedArgument(_)))
                    && !Self::is_reserved_scope_name(&ident.name)
                {
                    return true;
                }
            }
        }
        false
    }

    /// Extract a static component name from the left side of a `::` operator.
    /// Handles a bare identifier (`A`) and a dotted identifier chain (`pkg.A`,
    /// parsed as nested MemberAccess). Returns None for anything else (the
    /// caller then evaluates the expression and uses its value as the holder).
    fn static_class_name(expr: &Expression) -> Option<String> {
        match expr {
            Expression::Identifier(id) => Some(id.name.clone()),
            Expression::MemberAccess(ma) if !ma.null_safe => {
                Self::static_class_name(&ma.object).map(|base| format!("{}.{}", base, ma.member))
            }
            _ => None,
        }
    }

    /// Scope keywords that must never be treated as plain mutable variables.
    ///
    /// ⚠️ This is the NARROWER of two lists with the same name. The free
    /// [`is_reserved_scope_name`] at the top of this file additionally covers
    /// `attributes`, `caller`, `cfthread`, `flash` and `thistag`. They are NOT
    /// interchangeable: routing an `attributes.x` read through this one lowers it
    /// to `TryLoadLocalProperty("attributes", "x")`, which reads a *local named
    /// `attributes`* — inside a cfthread body nested in a custom tag that silently
    /// picks up the custom tag's attributes instead of the thread's. Check which
    /// one a call site uses before touching it.
    fn is_reserved_scope_name(name: &str) -> bool {
        matches!(name.to_lowercase().as_str(),
            "local" | "variables" | "arguments" | "this" | "super" | "request" |
            "application" | "session" | "server" | "cgi" | "url" | "form" |
            "cookie" | "client" | "thread" | "static"
        )
    }

    /// Flatten a struct-literal KEY expression into its dotted path segments.
    /// A bare identifier (`id`) or a quoted string literal (`"a.b"`) is a single
    /// literal segment; a plain (non null-safe) member-access chain of
    /// identifiers (`obj_a.meta`) becomes the multi-segment path
    /// `["obj_a", "meta"]`. Returns `None` for anything that must be evaluated at
    /// runtime (bracketed/parenthesized/computed keys, calls, indices) — those
    /// keep the existing flat `BuildStruct` path.
    fn flatten_struct_key_path(expr: &Expression) -> Option<Vec<String>> {
        match expr {
            Expression::Identifier(id) => Some(vec![id.name.clone()]),
            Expression::MemberAccess(access) if !access.null_safe => {
                let mut base = Self::flatten_struct_key_path(&access.object)?;
                base.push(access.member.clone());
                Some(base)
            }
            Expression::Literal(Literal { value: LiteralValue::String(s), .. }) => {
                // Quoted keys are LITERAL single keys — `{ "a.b" = 1 }` makes a
                // key named "a.b", it does NOT nest. So never split on dots here.
                Some(vec![s.clone()])
            }
            _ => None,
        }
    }

    /// Insert a dotted-path value into the ordered struct-literal tree, creating
    /// branch nodes for intermediate segments and merging into existing branches
    /// that share a prefix (so `{ a.b = 1, a.c = 2 }` collapses to a single
    /// `a` branch holding both). Key matching is case-insensitive (CFML struct
    /// keys), first-occurrence original case wins. A later leaf at an existing
    /// path overwrites; a deeper path under an existing leaf promotes it to a
    /// branch (last write wins, matching Lucee's left-to-right vivification).
    fn insert_struct_path(
        children: &mut Vec<(StructKey, StructKeyNode)>,
        segs: &[String],
        value: Expression,
    ) {
        let (head, rest) = segs.split_first().expect("non-empty path");
        let existing = children.iter().position(|(k, _)| {
            matches!(k, StructKey::Static(s) if s.eq_ignore_ascii_case(head))
        });
        if rest.is_empty() {
            match existing {
                Some(pos) => children[pos].1 = StructKeyNode::Leaf(value),
                None => children.push((StructKey::Static(head.clone()), StructKeyNode::Leaf(value))),
            }
            return;
        }
        match existing {
            Some(pos) => {
                if let StructKeyNode::Branch(c) = &mut children[pos].1 {
                    Self::insert_struct_path(c, rest, value);
                } else {
                    let mut c = Vec::new();
                    Self::insert_struct_path(&mut c, rest, value);
                    children[pos].1 = StructKeyNode::Branch(c);
                }
            }
            None => {
                let mut c = Vec::new();
                Self::insert_struct_path(&mut c, rest, value);
                children.push((StructKey::Static(head.clone()), StructKeyNode::Branch(c)));
            }
        }
    }

    /// Emit bytecode that builds a (possibly nested) struct from a struct-literal
    /// tree: for each child push its key string then its value (a leaf compiles
    /// the value expression; a branch recurses to build the nested struct), then
    /// a single `BuildStruct` over all the children.
    fn emit_struct_tree(
        &mut self,
        children: &[(StructKey, StructKeyNode)],
        instructions: &mut Vec<BytecodeOp>,
    ) {
        let all_static = children.iter().all(|(k, _)| matches!(k, StructKey::Static(_)));
        for (key, node) in children {
            if !all_static {
                match key {
                    StructKey::Static(s) => instructions.push(BytecodeOp::str(s.clone())),
                    StructKey::Computed(expr) => self.compile_expression(expr, instructions),
                }
            }
            match node {
                StructKeyNode::Leaf(value) => self.compile_expression(value, instructions),
                StructKeyNode::Branch(c) => self.emit_struct_tree(c, instructions),
            }
        }
        if all_static {
            // Keys interned once at compile time (see BuildStructStatic).
            let keys: Vec<Name> = children
                .iter()
                .map(|(k, _)| match k {
                    StructKey::Static(s) => Name::from(s),
                    StructKey::Computed(_) => unreachable!(),
                })
                .collect();
            instructions.push(BytecodeOp::BuildStructStatic(std::sync::Arc::from(keys)));
        } else {
            instructions.push(BytecodeOp::BuildStruct(children.len()));
        }
    }

    /// Scope roots whose nested member writes are routed through the runtime
    /// scope-path store (`SetDynamicVar` → `store_runtime_path`), which
    /// auto-vivifies missing intermediate structs scope-aware. The `this`
    /// scope is handled separately in `flatten_scope_path` (it parses to
    /// `Expression::This`, not an `Identifier`). Excludes
    /// `super`/`arguments`/`thread`, whose member chains keep their
    /// established struct-receiver writeback semantics (cfthread's thread.x
    /// capture relies on this; the page-level `thread` soft-scope is committed
    /// in the StoreLocal `thread` writeback arm instead).
    fn is_autoviv_scope_root(name: &str) -> bool {
        matches!(name.to_lowercase().as_str(),
            "local" | "variables" | "request" | "application" | "session" |
            "server" | "cgi" | "url" | "form" | "cookie" | "client" | "static"
        )
    }

    /// Flatten a pure member-access chain rooted at an auto-viv scope name into
    /// a dotted path string (e.g. `variables.zzc.name` → `"variables.zzc.name"`).
    /// Returns `None` unless the root is an auto-viv scope identifier and every
    /// level is a plain (non null-safe) member access — array indices, calls or
    /// dynamic members fall back to the generic assignment path.
    fn flatten_scope_path(expr: &Expression) -> Option<String> {
        match expr {
            Expression::Identifier(id) if Self::is_autoviv_scope_root(&id.name) => {
                Some(id.name.clone())
            }
            // `this` is its own AST node (Expression::This), not an Identifier.
            // A nested write rooted at it (`this.paths.migrate = v`) auto-vivifies
            // the same way: store_runtime_path resolves "this" via locals["this"].
            Expression::This(_) => Some("this".to_string()),
            Expression::MemberAccess(access) if !access.null_safe => {
                let base = Self::flatten_scope_path(&access.object)?;
                Some(format!("{}.{}", base, access.member))
            }
            _ => None,
        }
    }

    /// For a `<scope>.a.b…leaf = v` assignment target, return the full dotted
    /// path string IF the base is a multi-level member chain rooted at an
    /// auto-viv scope (i.e. ≥2 levels below the scope). Single-level writes
    /// like `variables.x = v` return `None` so they keep their existing,
    /// well-exercised compilation. This is the case that otherwise throws
    /// "Variable 'X' is undefined" or silently drops the write because the
    /// intermediate container was never declared.
    fn scope_rooted_nested_path(obj: &Expression, member: &str) -> Option<String> {
        if matches!(obj, Expression::MemberAccess(_)) {
            let base = Self::flatten_scope_path(obj)?;
            return Some(format!("{}.{}", base, member));
        }
        None
    }

    /// Like [`scope_rooted_nested_path`] but rooted at *any* plain identifier,
    /// not just an auto-viv scope name — e.g. `copies.request.cgi`, where
    /// `copies` is an undeclared bare variable. Returns the dotted path only
    /// when the target is ≥2 levels below a plain-`Identifier` root and every
    /// level is a plain (non null-safe) member access (no array index, call,
    /// or dynamic member). Used as a fallback after `scope_rooted_nested_path`
    /// so an unscoped, undeclared nested container auto-vivifies through
    /// `store_runtime_path` instead of throwing "Variable 'X' is undefined"
    /// when the generic store path reads the missing base. Lucee silently
    /// creates the intermediate structs (verified vs Lucee 7).
    fn bare_rooted_nested_path(obj: &Expression, member: &str) -> Option<String> {
        fn flatten_any(expr: &Expression) -> Option<String> {
            match expr {
                Expression::Identifier(id) => Some(id.name.clone()),
                Expression::MemberAccess(access) if !access.null_safe => {
                    let base = flatten_any(&access.object)?;
                    Some(format!("{}.{}", base, access.member))
                }
                _ => None,
            }
        }
        // Only ≥2-level chains (obj itself is a member access). A single-level
        // `x.y = v` keeps its StoreLocalProperty fast path (which already
        // auto-vivifies the bare local as a struct).
        if matches!(obj, Expression::MemberAccess(_)) {
            let base = flatten_any(obj)?;
            return Some(format!("{}.{}", base, member));
        }
        None
    }

    /// For a plain `=` assignment, return the dotted path string that names the
    /// target, so a Null RHS can DELETE it (CFML null-assignment semantics —
    /// `x = voidFn()` must leave the name undefined, not materialize a null key).
    /// Mirrors the store-side target dispatch in `compile_statement`. Returns
    /// `None` for targets we don't guard (array-element writes, exotic bases) —
    /// those keep their plain store behaviour.
    fn assign_unset_path(target: &AssignTarget) -> Option<String> {
        match target {
            AssignTarget::Variable(name) => Some(name.clone()),
            AssignTarget::StructAccess(obj, member) => {
                if Self::scope_rooted_nested_path(obj, member).is_some() {
                    // `variables.s.x.k = null`: the container is a STRUCT, so
                    // the key stays as an enumerable null (same as the
                    // single-level `s.k = null` below and Lucee). No unset
                    // guard: the value goes through `SetScopePath`, whose
                    // store keeps a null leaf when the path is nested.
                    None
                } else if let Expression::Identifier(ref ident) = **obj {
                    // Single-level `base.member = null`. A reserved SCOPE root
                    // (variables/local/request/this/…) keeps scope
                    // null-assignment semantics (delete the key). A plain STRUCT
                    // variable does NOT: a null value stays an enumerable null
                    // key, matching the bracket form `s["x"]=null`, struct
                    // literals, and Lucee (GH #268).
                    if Self::is_reserved_scope_name(&ident.name) {
                        Some(format!("{}.{}", ident.name, member))
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            AssignTarget::ArrayAccess(_, _) => None,
        }
    }

    /// Same as [`assign_unset_path`] but for a script `=` assignment, whose LHS
    /// is an `Expression` (assignment-as-expression: `x = voidFn()` parses to a
    /// `BinaryOp{Assign}`). Returns the dotted target path for the
    /// value-CONSUMING store paths (`StoreLocal` / `StoreLocalProperty` /
    /// `SetProperty`). Returns `None` for scope-rooted-nested targets — those
    /// store via `SetDynamicVar`, whose `store_runtime_path` already deletes on
    /// a Null value — and for exotic bases (array element, computed object).
    fn expr_assign_unset_path(left: &Expression) -> Option<String> {
        match left {
            Expression::Identifier(id) => Some(id.name.clone()),
            Expression::MemberAccess(access) => {
                if Self::scope_rooted_nested_path(&access.object, &access.member).is_some() {
                    None
                } else if let Expression::Identifier(ref ident) = *access.object {
                    // See assign_unset_path: only a reserved SCOPE root keeps
                    // null-delete; a plain struct member keeps the enumerable
                    // null key (GH #268).
                    if Self::is_reserved_scope_name(&ident.name) {
                        Some(format!("{}.{}", ident.name, access.member))
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Whether an expression could evaluate to Null at runtime. Used to decide
    /// if a plain `=` assignment needs the null-delete guard (a non-null RHS —
    /// literals, struct/array/closure/`new`, arithmetic/logical ops, and bare
    /// identifier reads — can skip it, keeping the hot path of `x = 5` /
    /// `x = a + b` / `var t = s` exactly as before). Only a function/method
    /// CALL return (void/null) or an explicit `null` is guarded.
    ///
    /// A bare `Identifier` read is non-null by CFML semantics: a defined
    /// variable holds a non-null value, and reading an *undefined* one THROWS
    /// rather than yielding Null — so `x = someVar` never assigns Null. Keeping
    /// identifier RHS unguarded keeps the extra `JumpIfNotNull`/`UnsetPath`
    /// ops off the hot path — guarding `var t = s` emits them for nothing.
    fn expr_may_be_null(expr: &Expression) -> bool {
        match expr {
            Expression::Literal(lit) => matches!(lit.value, LiteralValue::Null),
            Expression::Array(_)
            | Expression::Struct(_)
            | Expression::Closure(_)
            | Expression::ArrowFunction(_)
            | Expression::New(_)
            | Expression::StringInterpolation(_)
            | Expression::UnaryOp(_)
            | Expression::BinaryOp(_)
            | Expression::PostfixOp(_)
            | Expression::Identifier(_) => false,
            _ => true,
        }
    }

    /// Compile the base collection of an index-assignment target (`base[idx] = v`).
    /// A bare, non-scope identifier is loaded with TryLoadLocal so an undefined
    /// variable yields Null — which SetIndex then auto-vivifies into a struct or
    /// array (Lucee/ACF/BoxLang) — instead of throwing "Variable is undefined".
    /// Member/index bases (`a.b[k]`, `a[i][k]`) already read missing links as
    /// Null via GetProperty/GetIndex, so they use the normal compile path.
    fn compile_index_assign_base(&mut self, base: &Expression, instructions: &mut Vec<BytecodeOp>) {
        match base {
            Expression::Identifier(ident) if !Self::is_reserved_scope_name(&ident.name) => {
                instructions.push(BytecodeOp::TryLoadLocal(Name::from(&ident.name)));
            }
            // A nested base (`q["lineData"][0] = v`, `q.lineData[0] = v`): recurse
            // so the *root* identifier is the Null-tolerant TryLoadLocal above,
            // then walk back down with GetIndex/GetProperty — both of which yield
            // Null for a Null receiver or a missing key, so the whole base reads
            // as Null when nothing exists yet. The leaf SetIndex then
            // auto-vivifies the entire chain (Lucee/ACF/BoxLang), instead of the
            // generic compile path throwing "Variable '<root>' is undefined".
            // `this.x = v` on a plain page: there is no component, and Lucee
            // creates `variables.this` as a struct on the first write (reading
            // `this` before that is undefined there too). Read it Null-tolerant
            // so the store builds it. Never in a function or a component body,
            // where `this` is the component.
            Expression::This(_)
                if !self.local_is_scope() && !self.in_component_body && !self.in_component_method =>
            {
                instructions.push(BytecodeOp::TryLoadLocal(Name::intern("this")));
            }
            Expression::ArrayAccess(access) => {
                self.compile_index_assign_base(&access.array, instructions);
                self.compile_expression(&access.index, instructions);
                instructions.push(BytecodeOp::TryGetIndex);
            }
            Expression::MemberAccess(access) => {
                self.compile_index_assign_base(&access.object, instructions);
                // Auto-viv base: a not-yet-existing link must read as Null so the
                // leaf SetIndex can build the chain — Try* twin, not throwing.
                instructions.push(BytecodeOp::TryGetProperty(Name::from(&access.member)));
            }
            _ => self.compile_expression(base, instructions),
        }
    }

    /// Push the current value of a compound-assignment target onto the stack.
    /// Used by `+=`, `-=`, `*=`, `/=`, `%=`, `&=` so the existing value can be
    /// combined with the RHS regardless of whether the target is a plain
    /// variable, a struct member, or an array element.
    /// For an assignment whose target holds code that has to run before the
    /// value, or only once: emit that code into temporaries and return the
    /// assignment over them. `None` when the usual order does no harm.
    fn compound_target_once(&mut self, assign: &Assignment, instructions: &mut Vec<BytecodeOp>) -> Option<Assignment> {
        // With `=` and a literal value there is nothing to order.
        if matches!(assign.operator, AssignOp::Equal) && matches!(assign.value, Expression::Literal(_)) {
            return None;
        }
        // Lucee evaluates the target before the value. A plain name as an index
        // needs a temporary when the value can change it (`a[i] = i++`).
        let value_runs_code = Self::may_run_code(&assign.value);
        let mut target = assign.target.clone();
        let mut temps = Vec::new();
        let prefix = format!("__compound_s_{}_{}", assign.location.start.line, assign.location.start.column);
        match &mut target {
            AssignTarget::Variable(_) => {}
            AssignTarget::StructAccess(obj, _) => {
                Self::hoist_target(obj, None, value_runs_code, &prefix, &mut temps);
            }
            AssignTarget::ArrayAccess(arr, idx) => {
                Self::hoist_target(arr, Some(idx), value_runs_code, &prefix, &mut temps);
            }
        }
        if temps.is_empty() {
            return None;
        }
        self.store_temps(temps, instructions);
        Some(Assignment { target, ..assign.clone() })
    }

    /// The same for `++` / `--` on an element or member: `a[i++]++` reads and
    /// writes one element. `None` when the operand is safe to evaluate twice.
    fn inc_dec_target_once(&mut self, operand: &Expression, at: &SourceLocation, instructions: &mut Vec<BytecodeOp>) -> Option<Expression> {
        let mut target = operand.clone();
        let mut temps = Vec::new();
        let prefix = format!("__compound_u_{}_{}", at.start.line, at.start.column);
        Self::hoist_base(&mut target, false, &prefix, &mut temps);
        if temps.is_empty() {
            return None;
        }
        self.store_temps(temps, instructions);
        Some(target)
    }

    /// `compound_target_once` for an `=` that is an expression.
    fn assign_target_once(&mut self, assign: &BinaryOp, instructions: &mut Vec<BytecodeOp>) -> Option<Box<BinaryOp>> {
        if matches!(*assign.right, Expression::Literal(_)) {
            return None;
        }
        let value_runs_code = Self::may_run_code(&assign.right);
        let mut target = (*assign.left).clone();
        let mut temps = Vec::new();
        let prefix = format!("__target_{}_{}", assign.location.start.line, assign.location.start.column);
        match &mut target {
            Expression::MemberAccess(a) => {
                Self::hoist_target(&mut a.object, None, value_runs_code, &prefix, &mut temps);
            }
            Expression::ArrayAccess(a) => {
                Self::hoist_target(&mut a.array, Some(&mut a.index), value_runs_code, &prefix, &mut temps);
            }
            _ => {}
        }
        if temps.is_empty() {
            return None;
        }
        self.store_temps(temps, instructions);
        Some(Box::new(BinaryOp { left: Box::new(target), ..assign.clone() }))
    }

    /// The parts of an assignment target that run first: the container, then
    /// the index when there is one.
    fn hoist_target(
        base: &mut Expression,
        index: Option<&mut Expression>,
        value_runs_code: bool,
        prefix: &str,
        temps: &mut Vec<(String, Expression)>,
    ) {
        Self::hoist_base(base, value_runs_code, prefix, temps);
        if let Some(index) = index {
            Self::hoist_index(index, value_runs_code, prefix, temps);
        }
    }

    fn store_temps(&mut self, temps: Vec<(String, Expression)>, instructions: &mut Vec<BytecodeOp>) {
        for (name, expr) in temps {
            self.compile_expression(&expr, instructions);
            instructions.push(BytecodeOp::DeclareLocal(Name::from(&name)));
            instructions.push(BytecodeOp::StoreLocal(Name::from(&name)));
        }
    }

    fn may_run_code(expr: &Expression) -> bool {
        match expr {
            Expression::Literal(_) | Expression::Identifier(_) | Expression::This(_) => false,
            // `"total#suffix#"` only reads, unless a part does more.
            Expression::StringInterpolation(s) => s.parts.iter().any(Self::may_run_code),
            Expression::Array(a) => a.elements.iter().any(Self::may_run_code),
            Expression::Struct(s) => s.pairs.iter().any(|(k, v)| Self::may_run_code(k) || Self::may_run_code(v)),
            Expression::Closure(_) | Expression::ArrowFunction(_) => false,
            Expression::MemberAccess(a) => Self::may_run_code(&a.object),
            Expression::ArrayAccess(a) => Self::may_run_code(&a.array) || Self::may_run_code(&a.index),
            Expression::BinaryOp(b) => {
                b.operator == BinaryOpType::Assign || Self::may_run_code(&b.left) || Self::may_run_code(&b.right)
            }
            Expression::UnaryOp(u) => {
                matches!(u.operator, UnaryOpType::PrefixIncrement | UnaryOpType::PrefixDecrement)
                    || Self::may_run_code(&u.operand)
            }
            _ => true,
        }
    }

    /// Walk the container part of a compound target, outermost first.
    fn hoist_base(expr: &mut Expression, value_runs_code: bool, prefix: &str, temps: &mut Vec<(String, Expression)>) {
        match expr {
            Expression::Identifier(_) | Expression::This(_) => {}
            Expression::MemberAccess(a) => Self::hoist_base(&mut a.object, value_runs_code, prefix, temps),
            Expression::ArrayAccess(a) => {
                Self::hoist_base(&mut a.array, value_runs_code, prefix, temps);
                Self::hoist_index(&mut a.index, value_runs_code, prefix, temps);
            }
            other => {
                if Self::may_run_code(other) {
                    Self::hoist(other, prefix, temps);
                }
            }
        }
    }

    fn hoist_index(index: &mut Expression, value_runs_code: bool, prefix: &str, temps: &mut Vec<(String, Expression)>) {
        // A `__compound_` temporary is assigned by the value itself; reading it
        // first would read nothing.
        if matches!(index, Expression::Identifier(id) if id.name.starts_with("__compound_")) {
            return;
        }
        if Self::may_run_code(index) || (value_runs_code && !matches!(index, Expression::Literal(_))) {
            Self::hoist(index, prefix, temps);
        }
    }

    fn hoist(expr: &mut Expression, prefix: &str, temps: &mut Vec<(String, Expression)>) {
        let name = format!("{prefix}_{}", temps.len());
        let load = Expression::Identifier(Identifier { name: name.clone(), location: SourceLocation::default() });
        temps.push((name, std::mem::replace(expr, load)));
    }

    fn emit_load_current_target(&mut self, target: &AssignTarget, instructions: &mut Vec<BytecodeOp>) {
        match target {
            AssignTarget::Variable(name) => {
                instructions.push(BytecodeOp::LoadLocal(Name::from(&name)));
            }
            AssignTarget::StructAccess(obj, member) => {
                // `local.x += 1`: read the single frame key (same Null-on-miss
                // filter as the materialized-view read below, minus the clone —
                // and slot-resolvable, see `emit_load_for_writeback`).
                if let Expression::Identifier(ref ident) = **obj {
                    // GH #351: emitted at EVERY depth. The op itself resolves
                    // `local` against the frame's real local-scope status, so a
                    // template included from inside a function keeps the caller's
                    // scope while a true page reads the ordinary `local` variable.
                    if ident.name.eq_ignore_ascii_case("local") {
                        instructions.push(BytecodeOp::TryLoadLocalKey(Name::from(&member)));
                        return;
                    }
                }
                // Compound assign (`s.x += 1`) reads the current value; preserve the
                // pre-existing Null-on-miss behaviour (treated as 0/"") rather than
                // throwing when the target member doesn't exist yet.
                self.compile_expression(obj, instructions);
                instructions.push(BytecodeOp::TryGetProperty(Name::from(&member)));
            }
            AssignTarget::ArrayAccess(arr, idx) => {
                self.compile_expression(arr, instructions);
                self.compile_expression(idx, instructions);
                instructions.push(BytecodeOp::TryGetIndex);
            }
        }
    }

    /// True when an Elvis left operand cannot raise an exception once compiled
    /// through `compile_member_read_tolerant` — i.e. a pure variable/member/index
    /// chain over identifiers and literals, where every genuine miss already reads
    /// as Null via the Try* ops. Such operands need no try/catch guard, which keeps
    /// the overwhelmingly common `s.a.b ?: d` shape at its previous op count
    /// (Elvis is hot in framework code). Anything else — a function call, an
    /// arithmetic/comparison expression, a call nested in an index — can throw and
    /// must be guarded so `?:` absorbs it the way Lucee does (GH #329).
    fn elvis_left_is_infallible(expr: &Expression) -> bool {
        match expr {
            Expression::Identifier(_) | Expression::Literal(_) => true,
            Expression::MemberAccess(m) => Self::elvis_left_is_infallible(&m.object),
            Expression::ArrayAccess(a) => {
                Self::elvis_left_is_infallible(&a.array) && Self::elvis_left_is_infallible(&a.index)
            }
            _ => false,
        }
    }

    /// Compile a member/array-access chain in a NULL-TOLERANT way: a missing
    /// receiver variable, a missing struct member, or a missing key reads as Null
    /// instead of throwing. This mirrors the normal read path (`compile_expression`
    /// for MemberAccess) but swaps every throwing member op for its Try* twin, so
    /// it can be used for the `?:` left operand, `isNull(...)`, and null-safe reads
    /// without a genuine miss aborting the whole expression. Non-access leaves fall
    /// back to the normal compiler.
    fn compile_member_read_tolerant(&mut self, expr: &Expression, instructions: &mut Vec<BytecodeOp>) {
        match expr {
            Expression::Identifier(ident) if !Self::is_reserved_scope_name(&ident.name) => {
                // A bare variable root that may be undefined → Null, not a throw.
                instructions.push(BytecodeOp::TryLoadLocal(Name::from(&ident.name)));
            }
            Expression::MemberAccess(access) if !access.null_safe => {
                // Mirror the normal read path's fusion peepholes so codegen emits
                // the same op shapes it already specialises — just the Null-
                // tolerant twins (`local.foo` → TryLoadLocalKey, `<ident>.foo` →
                // TryLoadLocalProperty). Reserved-scope and nested roots recurse
                // then TryGetProperty.
                if let Expression::Identifier(ref ident) = *access.object {
                    // GH #351: emitted at EVERY depth. The op itself resolves
                    // `local` against the frame's real local-scope status, so a
                    // template included from inside a function keeps the caller's
                    // scope while a true page reads the ordinary `local` variable.
                    if ident.name.eq_ignore_ascii_case("local") {
                        instructions.push(BytecodeOp::TryLoadLocalKey(Name::from(&access.member)));
                        return;
                    }
                    if ident.name.eq_ignore_ascii_case("arguments") {
                        instructions.push(BytecodeOp::TryLoadArgKey(Name::from(&access.member)));
                        return;
                    }
                    if !is_reserved_scope_name(&ident.name) {
                        instructions.push(BytecodeOp::TryLoadLocalProperty(Name::from(&ident.name),Name::from(&access.member),
                        ));
                        return;
                    }
                }
                self.compile_member_read_tolerant(&access.object, instructions);
                instructions.push(BytecodeOp::TryGetProperty(Name::from(&access.member)));
            }
            Expression::ArrayAccess(access) => {
                // §107: the strict GetIndex throws on a missing key / out-of-range
                // index (Lucee); the operand of `?:` / isNull needs the twin.
                self.compile_member_read_tolerant(&access.array, instructions);
                self.compile_expression(&access.index, instructions);
                instructions.push(BytecodeOp::TryGetIndex);
            }
            // Reserved scopes (variables/local/this/…) always resolve to a live
            // scope struct; null-safe accesses and everything else keep their
            // normal (already Null-tolerant) compilation.
            _ => self.compile_expression(expr, instructions),
        }
    }

    /// Get the first argument expression of a function call (for mutating write-back).
    fn mutating_call_first_arg(expr: &Expression) -> Option<&Expression> {
        if let Expression::FunctionCall(call) = expr {
            call.arguments.first()
        } else {
            None
        }
    }

    /// Emit write-back instructions for nested property assignment.
    /// After SetProperty("leaf"), the modified intermediate object is on the stack.
    /// This walks up the MemberAccess chain, writing back to each parent level.
    /// e.g. for `s.a.b = val`: after SetProperty("b"), stack has modified s.a
    ///   → Load s, Swap, SetProperty("a") → stack has modified s → StoreLocal("s")
    /// Emit bytecode to write back a modified nested value through the property chain.
    /// Stack state on entry: [modified_value]
    /// For `s.a.b = val`, after SetProperty("b"), stack has [modified_a_struct].
    /// We need to: load s, swap, SetProperty("a"), StoreLocal("s").
    /// For deeper chains like `s.a.b.c = val`, we recurse up the chain.
    fn emit_nested_writeback(&mut self, obj: &Expression, instructions: &mut Vec<BytecodeOp>) {
        match obj {
            Expression::Identifier(ident) => {
                instructions.push(BytecodeOp::StoreLocal(Name::from(&ident.name)));
            }
            Expression::This(_) => {
                instructions.push(BytecodeOp::StoreLocal(Name::intern("this")));
            }
            Expression::MemberAccess(access) => {
                // `local.X` is the function frame itself, not a struct living in
                // it: write the single key with the SAME ops a plain
                // `local.X = v` assignment emits (DeclareLocal + StoreLocal, see
                // the Statement::Assignment StructAccess arm). The generic path
                // below would instead materialize the ENTIRE per-call `local`
                // scope view (`LoadLocal("local")`), SetProperty into that copy,
                // and merge the whole copy back (`StoreLocal("local")`) — three
                // costs for a one-key write: the view clone, the whole-map merge,
                // and (since v0.584.0) permanent deactivation of the frame's
                // slots, so every `local.i++`-idiom function lost the slot win.
                // Only single-segment `local.X` is special-cased; `local.a.b`
                // recurses here with `access.object == local.a` and reaches this
                // arm one level up, which is exactly the right write for it.
                if let Expression::Identifier(ref ident) = *access.object {
                    if ident.name.eq_ignore_ascii_case("local") {
                        if self.local_is_scope() {
                            instructions.push(BytecodeOp::DeclareLocal(Name::from(&access.member)));
                            instructions.push(BytecodeOp::StoreLocal(Name::from(&access.member)));
                        } else {
                            // GH #351: template level — the VM decides.
                            instructions.push(BytecodeOp::StoreLocalScopeKey(Name::from(&access.member)));
                        }
                        return;
                    }
                }
                // Stack has modified child value. Load the parent, swap, set property.
                // Then recurse to write back the parent.
                if let Expression::Identifier(ref ident) = *access.object {
                    if ident.name.eq_ignore_ascii_case("variables") && !access.null_safe {
                        // `variables.x++` / `variables.x += v`: the read half
                        // is LoadVariablesKey, the write half is this.
                        instructions.push(BytecodeOp::StoreVariablesKey(Name::from(&access.member)));
                        return;
                    }
                }
                self.emit_load_for_writeback(&access.object, instructions);
                instructions.push(BytecodeOp::Swap);
                instructions.push(BytecodeOp::SetProperty(Name::from(&access.member)));
                self.emit_nested_writeback(&access.object, instructions);
            }
            Expression::ArrayAccess(access) => {
                // Stack has [modified_value]. We need to write it back into the parent collection.
                // Load the parent collection, then the index, then SetIndex, then recurse.
                // e.g. for `a.b[0][1] = val`: after inner SetIndex, stack has modified inner array.
                // We need to: load a.b[0], swap, push 0-index, SetIndex → modified a.b, then write back a.b.
                // Index uses the full compiler (complex/interpolated keys), matching the read path.
                self.emit_load_for_writeback(&access.array, instructions);
                self.compile_expression(&access.index, instructions);
                // Stack: [modified_value, parent_collection, index]
                // We need: [value_to_set, collection, index] for SetIndex
                // Rearrange: rotate so modified_value goes under collection
                // Actually SetIndex wants [value, collection, index] bottom-to-top
                // Current: [modified_value, parent_collection, index]
                // That's already correct for SetIndex
                instructions.push(BytecodeOp::SetIndex);
                self.emit_nested_writeback(&access.array, instructions);
            }
            _ => {
                instructions.push(BytecodeOp::Pop);
            }
        }
    }

    /// Emit a load instruction for the given expression (used during write-back chain).
    fn emit_load_for_writeback(&mut self, expr: &Expression, instructions: &mut Vec<BytecodeOp>) {
        match expr {
            Expression::Identifier(ident) => {
                // A non-scope root may not exist yet when a nested index/member
                // write auto-vivifies it (`q["a"]["b"] = v` with q undefined);
                // TryLoadLocal yields Null instead of throwing, and the parent
                // SetIndex/SetProperty + StoreLocal then build & store the chain.
                if Self::is_reserved_scope_name(&ident.name) {
                    instructions.push(BytecodeOp::LoadLocal(Name::from(&ident.name)));
                } else {
                    instructions.push(BytecodeOp::TryLoadLocal(Name::from(&ident.name)));
                }
            }
            Expression::This(_) => {
                instructions.push(BytecodeOp::LoadLocal(Name::intern("this")));
            }
            Expression::MemberAccess(access) => {
                // `local.X` reads one key out of the frame, not a member of a
                // materialized scope copy: the fused TryLoadLocalKey is the same
                // read the normal expression path already emits for `local.X`
                // (`compile_member_read_tolerant`), minus the whole-view clone —
                // and it has a slot twin, so a `local.a.b = v` write-back keeps
                // the frame's slots alive.
                if let Expression::Identifier(ref ident) = *access.object {
                    // GH #351: emitted at EVERY depth. The op itself resolves
                    // `local` against the frame's real local-scope status, so a
                    // template included from inside a function keeps the caller's
                    // scope while a true page reads the ordinary `local` variable.
                    if ident.name.eq_ignore_ascii_case("local") {
                        instructions.push(BytecodeOp::TryLoadLocalKey(Name::from(&access.member)));
                        return;
                    }
                }
                // For nested access like loading "s.a", we load s then get property a.
                // Write-back reads a not-yet-existing link as Null (auto-viv), so the
                // Try* twin — a throwing GetProperty would abort `s.a.b = v` when
                // `s.a` doesn't exist yet.
                self.emit_load_for_writeback(&access.object, instructions);
                instructions.push(BytecodeOp::TryGetProperty(Name::from(&access.member)));
            }
            Expression::ArrayAccess(access) => {
                // For nested access like loading "s.a[0]", we load s.a then get index 0.
                // The index must use the FULL expression compiler — a complex index
                // (interpolation `"total#t#"`, concat, a call) would otherwise fall
                // back to a Null and read the wrong cell.
                self.emit_load_for_writeback(&access.array, instructions);
                self.compile_expression(&access.index, instructions);
                instructions.push(BytecodeOp::TryGetIndex);
            }
            _ => {
                // Can't load this expression for writeback
                instructions.push(BytecodeOp::Null);
            }
        }
    }

    fn stmt_line(stmt: &Statement) -> Option<usize> {
        // Line 0 is `SourceLocation::SYNTHETIC`: generated code has no line.
        Self::stmt_line_u32(stmt).filter(|&l| l != 0).map(|l| l as usize)
    }

    fn stmt_line_u32(stmt: &Statement) -> Option<u32> {
        match stmt {
            Statement::Expression(e) => Some(e.location.start.line),
            Statement::Var(v) => Some(v.location.start.line),
            Statement::Assignment(a) => Some(a.location.start.line),
            Statement::If(i) => Some(i.location.start.line),
            Statement::For(f) => Some(f.location.start.line),
            Statement::ForIn(f) => Some(f.location.start.line),
            Statement::While(w) => Some(w.location.start.line),
            Statement::Do(d) => Some(d.location.start.line),
            Statement::Switch(s) => Some(s.location.start.line),
            Statement::Return(r) => Some(r.location.start.line),
            Statement::FunctionDecl(f) => Some(f.func.location.start.line),
            Statement::Try(t) => Some(t.location.start.line),
            Statement::Throw(t) => Some(t.location.start.line),
            Statement::Rethrow(loc) => Some(loc.start.line),
            Statement::ComponentDecl(c) => Some(c.component.location.start.line),
            Statement::InterfaceDecl(i) => Some(i.interface.location.start.line),
            Statement::Include(i) => Some(i.location.start.line),
            Statement::Break(b) => Some(b.location.start.line),
            Statement::Continue(c) => Some(c.location.start.line),
            Statement::Import(i) => Some(i.location.start.line),
            Statement::Output(o) => Some(o.location.start.line),
        }
    }

    /// Emit the code for a `break`/`continue` that has no enclosing loop in the
    /// current function/closure. Lucee treats this as ending the current
    /// invocation (an `.each`/`map`/`filter` callback keeps iterating with the
    /// next element), so it compiles to a null `return` — running any enclosing
    /// finallys first, exactly like a bare `return;`. Emitting an unpatched
    /// `Jump(0)` instead (the old behavior) looped back to the closure's first
    /// instruction and spun the CPU forever.
    fn emit_break_out_of_closure(&mut self, instructions: &mut Vec<BytecodeOp>) {
        if !self.finally_stack.is_empty() {
            let saved = std::mem::take(&mut self.finally_stack);
            for fb in saved.iter().rev() {
                for s in fb {
                    self.compile_statement(s, instructions);
                }
            }
            self.finally_stack = saved;
        }
        instructions.push(BytecodeOp::Null);
        instructions.push(BytecodeOp::Return);
    }

    /// `__writeText("<literal>")` — the tag preprocessor's text statement — with
    /// its literal, for the `WriteText` op. `None` for any other shape (an
    /// interpolated or computed argument keeps the generic call).
    fn literal_write_text(expr: &Expression) -> Option<std::sync::Arc<str>> {
        let Expression::FunctionCall(call) = expr else { return None };
        let Expression::Identifier(ref id) = *call.name else { return None };
        if !id.name.eq_ignore_ascii_case("__writetext") || call.arguments.len() != 1 {
            return None;
        }
        match &call.arguments[0] {
            Expression::Literal(Literal { value: LiteralValue::String(s), .. }) => {
                Some(std::sync::Arc::from(s.as_str()))
            }
            _ => None,
        }
    }

    fn compile_statement_inner(&mut self, stmt: &Statement, instructions: &mut Vec<BytecodeOp>) {
        self.cov_before_statement(stmt, instructions);
        if let Some(line) = Self::stmt_line(stmt) {
            instructions.push(BytecodeOp::LineInfo(line, 0));
        }

        match stmt {
            Statement::Expression(expr_stmt) => {
                if let Some(text) = Self::literal_write_text(&expr_stmt.expr) {
                    instructions.push(BytecodeOp::WriteText(text));
                    return;
                }
                // A bare identifier used as a statement (`j;`) is dead code:
                // reading a variable has no side effects and the result is
                // discarded, so emit nothing. Lucee/ACF evaluate such a
                // statement leniently — notably they do NOT throw when the
                // variable is undefined (Preside's PresideObjectReader
                // ._setUseDrafts ships a stray `{j` typo that boots fine on
                // Lucee). A bare word is never an implicit call in CFML — that
                // needs `()` — so this can't drop a side-effecting call.
                // A lowered custom-tag pair. By the time codegen runs, the tag
                // preprocessor has flattened `<cf_foo>body</cf_foo>` into three
                // ordinary statements — but the pair is still lexically visible
                // HERE, which is the only place the body's start index can be
                // known reliably. Record it on the start call and hand it to the
                // end call's `TagLoopBack`, which is what `<cfexit method="loop">`
                // rewinds to. See the `TagLoopBack` doc comment for why this is
                // resolved here rather than inferred from instruction layout at
                // runtime.
                if let Some(is_start) = Self::custom_tag_pair_call(&expr_stmt.expr) {
                    self.compile_expression(&expr_stmt.expr, instructions);
                    if is_start {
                        instructions.push(BytecodeOp::Pop);
                        self.tag_pair_stack.push(TagPair::Custom(instructions.len()));
                    } else {
                        match self.tag_pair_stack.pop() {
                            Some(TagPair::Custom(body_start)) => {
                                instructions.push(BytecodeOp::TagLoopBack(body_start))
                            }
                            Some(other) => {
                                self.tag_pair_stack.push(other);
                                instructions.push(BytecodeOp::Pop);
                            }
                            // Unbalanced (an `__cfcustomtag_end()` with no start
                            // in this statement stream) — emit the plain Pop and
                            // let the VM raise its "without matching start"
                            // error, as it does today.
                            None => instructions.push(BytecodeOp::Pop),
                        }
                    }
                } else if matches!(&expr_stmt.expr, Expression::Identifier(_)) {
                    // no-op
                }
                // Peephole: `i++;` / `i--;` / `++i;` / `--i;` as a bare statement.
                // The normal 5-op expand (Load/Dup/Int1/Add/Store) plus a trailing
                // Pop collapses to a single Increment/Decrement.
                else if self.try_emit_inc_dec_statement(&expr_stmt.expr, instructions) {
                    // emitted; no Pop needed — the op has no stack effect
                }
                // `StructDelete(<scope>, keyExpr)` — a scope (request/variables/
                // session/…) is snapshotted when passed as a builtin arg, so the
                // in-place struct mutation can't reach the live scope. Delete the
                // key straight from the scope container instead. (Plain-struct
                // StructDelete falls through to the generic path below, where the
                // shared-Arc in-place mutation handles it; the boolean return is
                // discarded by the trailing Pop.)
                else if let Some((scope, key_expr)) =
                    Self::structdelete_scope_target(&expr_stmt.expr)
                {
                    self.compile_expression(key_expr, instructions);
                    instructions.push(BytecodeOp::DeleteScopeKey(Name::from(scope)));
                }
                // `structClear(arguments)` — the scope IS a parameter's storage
                // on Lucee, so clearing it also clears every bare parameter name.
                // The generic in-place clear runs first (the struct is a shared
                // handle); the empty-key DeleteScopeKey then drops the frame's
                // parameter mirrors (see `op_delete_scope_key`).
                else if Self::is_structclear_arguments(&expr_stmt.expr) {
                    self.compile_expression(&expr_stmt.expr, instructions);
                    instructions.push(BytecodeOp::Pop);
                    instructions.push(BytecodeOp::str(String::new()));
                    instructions.push(BytecodeOp::DeleteScopeKey(Name::from("arguments")));
                }
                // Check for mutating function calls: structAppend(a, b), structInsert(a, k, v), etc.
                // These return the modified struct; store it back to the first arg's location.
                // Hot path: `arrayAppend(<ident>, value);` as a STATEMENT, with
                // exactly two args. Push the value, then append in place via the
                // fused op — no builtin dispatch, no array clone. This turns a
                // quadratic append loop linear. (GH #430: checked here rather than
                // inside the write-back branch below, which arrayAppend left when
                // it started returning `true` instead of the array.)
                else if matches!(&expr_stmt.expr, Expression::FunctionCall(_))
                    && matches!(
                        Self::mutating_call_first_arg(&expr_stmt.expr),
                        Some(Expression::Identifier(ident))
                            if Self::is_inplace_array_append(&expr_stmt.expr, ident)
                    )
                {
                    if let (Expression::FunctionCall(call), Some(Expression::Identifier(ident))) = (
                        &expr_stmt.expr,
                        Self::mutating_call_first_arg(&expr_stmt.expr),
                    ) {
                        self.compile_expression(&call.arguments[1], instructions);
                        instructions.push(BytecodeOp::ArrayAppendLocal(Name::from(&ident.name)));
                    }
                }
                else if Self::is_mutating_standalone_call(&expr_stmt.expr) {
                    if let Some(first_arg) = Self::mutating_call_first_arg(&expr_stmt.expr) {
                        match first_arg {
                            Expression::Identifier(ident) => {
                                // Simple: structAppend(a, b) → compile call → StoreLocal(a)
                                self.compile_expression(&expr_stmt.expr, instructions);
                                instructions.push(BytecodeOp::StoreLocal(Name::from(&ident.name)));
                            }
                            Expression::MemberAccess(_) => {
                                // Nested: structAppend(local._taffy.settings, defaultConfig)
                                // → compile call → emit_nested_writeback(local._taffy.settings)
                                self.compile_expression(&expr_stmt.expr, instructions);
                                self.emit_nested_writeback(first_arg, instructions);
                            }
                            _ => {
                                // Can't write back — just pop
                                self.compile_expression(&expr_stmt.expr, instructions);
                                instructions.push(BytecodeOp::Pop);
                            }
                        }
                    } else {
                        self.compile_expression(&expr_stmt.expr, instructions);
                        instructions.push(BytecodeOp::Pop);
                    }
                } else {
                    self.discard_assign_value = Self::is_assignment(&expr_stmt.expr);
                    self.compile_expression(&expr_stmt.expr, instructions);
                    instructions.push(BytecodeOp::Pop);
                }
            }
            Statement::Var(var) => {
                // `var local.X` is identical to `var X` — X already lives in the
                // local scope, so the `local.` prefix is redundant. Strip it so the
                // declare/store target the local key `X`. Without this, the name
                // reached `StoreLocal("local.X")`, which matches no scope branch and
                // lands under a flat `"local.X"` key that reads of `local.X` never
                // see — the initializer was silently dropped and a
                // `for (var local.i = 1; …)` counter started empty, lagged, and
                // over-ran (Lucee runs it fine). Only a single-segment key is
                // normalized; deeper paths (`var local.a.b`, `var foo.bar`) are left
                // untouched.
                // GH #351: the `local.` strip is a FUNCTION-scope normalisation.
                // At template level `local` is an ordinary variable and `var` is
                // not legal there on Lucee anyway, so the strip only applies
                // inside a function body.
                let name = match var.name.to_lowercase().strip_prefix("local.") {
                    Some(rest) if !rest.contains('.') && self.local_is_scope() => {
                        var.name[6..].to_string()
                    }
                    _ => var.name.clone(),
                };
                instructions.push(BytecodeOp::DeclareLocal(Name::from(&name)));
                if let Some(value) = &var.value {
                    self.compile_expression(value, instructions);
                    // `var x = voidFn()` — a Null initialiser must NOT create the
                    // key (CFML null-assignment semantics), same as `local.x =`.
                    if Self::expr_may_be_null(value) {
                        instructions.push(BytecodeOp::JumpIfNotNull(0)); // -> store (patched)
                        let guard_idx = instructions.len() - 1;
                        instructions.push(BytecodeOp::Pop); // drop the Null
                        instructions.push(BytecodeOp::UnsetPath(std::sync::Arc::new(name.clone())));
                        instructions.push(BytecodeOp::Jump(0)); // -> end (patched)
                        let end_idx = instructions.len() - 1;
                        instructions[guard_idx] = BytecodeOp::JumpIfNotNull(instructions.len());
                        instructions.push(BytecodeOp::StoreLocal(Name::from(&name)));
                        instructions[end_idx] = BytecodeOp::Jump(instructions.len());
                    } else {
                        instructions.push(BytecodeOp::StoreLocal(Name::from(&name)));
                    }
                } else {
                    instructions.push(BytecodeOp::Null);
                    instructions.push(BytecodeOp::StoreLocal(Name::from(&name)));
                }
            }
            Statement::Assignment(assign) => {
                // The target is evaluated before the value, as on Lucee, and
                // once: `a[f()] += v` reads and writes the same element.
                let once = self.compound_target_once(assign, instructions);
                let assign = once.as_ref().unwrap_or(assign);
                // Hot-path: x += <int>, x -= <int>, x *= <int> compile to a single
                // load-compute-store op inside locals. No stack traffic, no trailing
                // StoreLocal.
                if let AssignTarget::Variable(name) = &assign.target {
                    if let Some(k) = int_lit(&assign.value) {
                        let op = match &assign.operator {
                            AssignOp::PlusEqual  => Some(BytecodeOp::AddLocalConst(Name::from(&name),  k)),
                            AssignOp::MinusEqual => Some(BytecodeOp::AddLocalConst(Name::from(&name), -k)),
                            AssignOp::StarEqual  => Some(BytecodeOp::MulLocalConst(Name::from(&name),  k)),
                            _ => None,
                        };
                        if let Some(op) = op {
                            instructions.push(op);
                            return;
                        }
                    }
                }

                self.compile_expression(&assign.value, instructions);

                // Stack on entry to each arithmetic/concat arm: [rhs]. We push the
                // target's current value, then a RUNTIME Swap to get [current, rhs]
                // (the correct order for the non-commutative ops), then the op.
                // A compile-time instruction swap would only be correct when the
                // RHS is a single push; for multi-op RHS like `x += arr[i]` or
                // `x -= obj.p` it corrupts the bytecode. The current-value load
                // must cover all three target kinds, not just plain variables.
                match &assign.operator {
                    AssignOp::PlusEqual => {
                        self.emit_load_current_target(&assign.target, instructions);
                        instructions.push(BytecodeOp::Swap);
                        instructions.push(BytecodeOp::Add);
                    }
                    AssignOp::MinusEqual => {
                        self.emit_load_current_target(&assign.target, instructions);
                        instructions.push(BytecodeOp::Swap);
                        instructions.push(BytecodeOp::Sub);
                    }
                    AssignOp::StarEqual => {
                        self.emit_load_current_target(&assign.target, instructions);
                        instructions.push(BytecodeOp::Swap);
                        instructions.push(BytecodeOp::Mul);
                    }
                    AssignOp::SlashEqual => {
                        self.emit_load_current_target(&assign.target, instructions);
                        instructions.push(BytecodeOp::Swap);
                        instructions.push(BytecodeOp::Div);
                    }
                    AssignOp::PercentEqual => {
                        self.emit_load_current_target(&assign.target, instructions);
                        instructions.push(BytecodeOp::Swap);
                        instructions.push(BytecodeOp::Mod);
                    }
                    AssignOp::ConcatEqual => {
                        // A plain variable target takes the move-out load so the
                        // Concat below appends in place (see `TakeLocal`).
                        match &assign.target {
                            AssignTarget::Variable(name) if !Self::is_reserved_scope_name(name) => {
                                instructions.push(BytecodeOp::TakeLocal(Name::from(&name)));
                            }
                            // `s.x &= v` on a plain identifier base. Not a
                            // call or other expression (the store evaluates the
                            // base again, so the value must come back to the
                            // same struct), not `local` (its own op), and not a
                            // scope other requests read concurrently, where
                            // the placeholder left between take and store
                            // would be visible.
                            AssignTarget::StructAccess(obj, member)
                                if matches!(&**obj, Expression::Identifier(id)
                                    if !matches!(
                                        id.name.to_ascii_lowercase().as_str(),
                                        "local" | "application" | "session" | "server" | "client"
                                    )) =>
                            {
                                self.compile_expression(obj, instructions);
                                instructions.push(BytecodeOp::TakeProperty(Name::from(&member)));
                            }
                            _ => self.emit_load_current_target(&assign.target, instructions),
                        }
                        instructions.push(BytecodeOp::Swap);
                        instructions.push(BytecodeOp::Concat);
                    }
                    AssignOp::Equal => {} // Value already on stack
                }

                // CFML null-assignment semantics: `x = voidFn()` (a function
                // returning null/void, or an explicit `x = null`) must NOT create
                // the target key and must DELETE a pre-existing one — the name
                // stays undefined in every scope. Guard the store with the
                // existing JumpIfNotNull (peeks, doesn't pop): on a non-null RHS
                // it jumps straight to the normal store; on Null it falls through
                // to Pop + UnsetPath. Only plain `=` with a derivable target path
                // AND a possibly-null RHS pays for the guard — literal/arithmetic
                // assignments keep their original single-store bytecode.
                let mut unset_end_jump = None;
                if matches!(assign.operator, AssignOp::Equal)
                    && Self::expr_may_be_null(&assign.value)
                {
                    if let Some(path) = Self::assign_unset_path(&assign.target) {
                        instructions.push(BytecodeOp::JumpIfNotNull(0)); // -> store (patched)
                        let guard_idx = instructions.len() - 1;
                        instructions.push(BytecodeOp::Pop); // drop the Null
                        instructions.push(BytecodeOp::UnsetPath(std::sync::Arc::new(path)));
                        instructions.push(BytecodeOp::Jump(0)); // -> end (patched)
                        unset_end_jump = Some(instructions.len() - 1);
                        // The store ops emitted next are the JumpIfNotNull target.
                        instructions[guard_idx] = BytecodeOp::JumpIfNotNull(instructions.len());
                    }
                }

                match &assign.target {
                    AssignTarget::Variable(name) => {
                        // §109: `&=` is the one compound op Lucee writes through
                        // to a modern-localmode parameter.
                        if matches!(assign.operator, AssignOp::ConcatEqual)
                            && !Self::is_reserved_scope_name(name)
                        {
                            instructions.push(BytecodeOp::Dup);
                            instructions.push(BytecodeOp::ArgConcatWriteThrough(Name::from(&name)));
                        }
                        instructions.push(BytecodeOp::StoreLocal(Name::from(&name)));
                    }
                    AssignTarget::ArrayAccess(arr, idx) => {
                        self.compile_index_assign_base(arr, instructions);
                        self.compile_expression(idx, instructions);
                        instructions.push(BytecodeOp::SetIndex);
                        // SetIndex leaves modified collection on stack; write it back
                        self.emit_nested_writeback(arr, instructions);
                    }
                    AssignTarget::StructAccess(obj, member) => {
                        // Nested write to an undeclared scope-qualified container
                        // (`variables.zzc.name = v`): route through the runtime
                        // scope-path store, which auto-vivifies every missing
                        // intermediate struct scope-aware. Reading the base first
                        // (the generic path below) would throw "Variable 'zzc' is
                        // undefined" at page scope or silently drop the write
                        // elsewhere. Stack on entry is [value]; SetDynamicVar wants
                        // [path, value], so push the path and Swap.
                        if let Some(path) = Self::scope_rooted_nested_path(obj, member) {
                            // The path is a compile-time literal, so split it
                            // here rather than emitting a string for
                            // `store_runtime_path` to split on every execution —
                            // see `SetScopePath`, which also consumes the value
                            // instead of pushing it back for a `Pop`.
                            instructions.push(BytecodeOp::SetScopePath(
                                std::sync::Arc::new(ScopePath::new(path)),
                            ));
                        } else if let Some(path) = Self::bare_rooted_nested_path(obj, member) {
                            // Undeclared bare root ≥2 levels deep
                            // (`copies.request.cgi = v`): same auto-vivifying
                            // runtime store as the scope-rooted case, so the
                            // missing `copies` container is created instead of
                            // throwing "Variable 'copies' is undefined".
                            instructions.push(BytecodeOp::SetScopePath(
                                std::sync::Arc::new(ScopePath::new(path)),
                            ));
                        } else if let Expression::Identifier(ref ident) = **obj {
                            if !is_reserved_scope_name(&ident.name) {
                                instructions.push(BytecodeOp::StoreLocalProperty(Name::from(&ident.name),Name::from(&member),
                                ));
                            } else if ident.name.eq_ignore_ascii_case("local") && self.local_is_scope() {
                                // GH #351: only inside a function body — see the
                                // depth-0 branch below for why.
                                // `local.X = v` is identical to `var X = v` in CFML —
                                // function-frame scope, must NOT propagate to caller at
                                // return. Compile to DeclareLocal + StoreLocal so the
                                // classic-localmode writeback loop skips it (same as `var`).
                                instructions.push(BytecodeOp::DeclareLocal(Name::from(&member)));
                                instructions.push(BytecodeOp::StoreLocal(Name::from(&member)));
                            } else if ident.name.eq_ignore_ascii_case("local") {
                                // GH #351: template level — whether this frame
                                // owns a `local` scope is a RUNTIME question, so
                                // hand the decision to StoreLocalScopeKey rather
                                // than guessing here.
                                instructions.push(BytecodeOp::StoreLocalScopeKey(Name::from(&member)));
                            } else if ident.name.eq_ignore_ascii_case("variables") {
                                // `variables.x = v`: a direct insert into the
                                // frame's scope handle (see StoreVariablesKey).
                                instructions.push(BytecodeOp::StoreVariablesKey(Name::from(&member)));
                            } else {
                                self.compile_expression(obj, instructions);
                                instructions.push(BytecodeOp::Swap);
                                instructions.push(BytecodeOp::SetProperty(Name::from(&member)));
                                self.emit_nested_writeback(obj, instructions);
                            }
                        } else {
                            // obj is itself an index/member chain (`q["a"].foo = v`).
                            // Use the auto-vivifying base compile so an undefined
                            // root reads as Null (and SetProperty/the write-back
                            // build the chain) rather than throwing.
                            self.compile_index_assign_base(obj, instructions);
                            instructions.push(BytecodeOp::Swap);
                            instructions.push(BytecodeOp::SetProperty(Name::from(&member)));
                            self.emit_nested_writeback(obj, instructions);
                        }
                    }
                }

                // Close the null-delete guard: the store branch jumps here, past
                // the Pop+UnsetPath sequence emitted before it.
                if let Some(idx) = unset_end_jump {
                    instructions[idx] = BytecodeOp::Jump(instructions.len());
                }
            }
            Statement::Return(ret) => {
                if let Some(value) = &ret.value {
                    self.compile_expression(value, instructions);
                } else {
                    instructions.push(BytecodeOp::Null);
                }
                // Run every enclosing finally (innermost first) before exiting:
                // the runtime Return op does not run finallys, so a `return`
                // inside a `lock {}` / `try {} finally {}` would otherwise skip
                // the unlock/cleanup (e.g. leak the lock → next acquire deadlocks).
                // Stash the return value in a temp local first so the finally
                // bodies run on a clean operand stack (they are not guaranteed
                // net-zero relative to an extra value sitting beneath them); the
                // `__`-prefix keeps the temp out of the variables-scope writeback.
                //
                // A `return` out of a `<cfprocessingdirective suppresswhitespace>`
                // body also has to end that capture, or the frame exit drops the
                // text the body wrote (Lucee writes it). The same unwind a
                // `break` uses does both, in the right order; it is taken only
                // when such a capture is open, so every other `return` compiles
                // as before.
                let leaves_kept_capture = self
                    .tag_pair_stack
                    .iter()
                    .any(|p| matches!(p, TagPair::Capture { keep: Some(_), .. }));
                if leaves_kept_capture {
                    instructions.push(BytecodeOp::DeclareLocal(Name::intern("__cf_finally_retval")));
                    instructions.push(BytecodeOp::StoreLocal(Name::intern("__cf_finally_retval")));
                    self.emit_unwind(0, 0, 0, instructions);
                    instructions.push(BytecodeOp::LoadLocal(Name::intern("__cf_finally_retval")));
                } else if !self.finally_stack.is_empty() {
                    // Declare the temp as a function local first. Undeclared, the
                    // store landed in the component's shared `variables` scope, so
                    // concurrent calls on one instance (a singleton service) could
                    // return each other's values.
                    instructions.push(BytecodeOp::DeclareLocal(Name::intern("__cf_finally_retval")));
                    instructions.push(BytecodeOp::StoreLocal(Name::intern("__cf_finally_retval")));
                    // Take the whole stack while emitting the finallys inline, so a
                    // `return`/`rethrow` that appears INSIDE a finally body does not
                    // re-emit the very finallys being emitted (which contain it) —
                    // that self-reference recurses until the native stack overflows
                    // at compile time. The finallys currently unwinding are no longer
                    // "enclosing" for statements within them. Restored afterwards so
                    // sibling statements still see the correct enclosing finallys.
                    let saved = std::mem::take(&mut self.finally_stack);
                    for fb in saved.iter().rev() {
                        for s in fb {
                            self.compile_statement(s, instructions);
                        }
                    }
                    self.finally_stack = saved;
                    instructions.push(BytecodeOp::LoadLocal(Name::intern("__cf_finally_retval")));
                }
                instructions.push(BytecodeOp::Return);
            }
            Statement::If(if_stmt) => {
                self.compile_if(if_stmt, instructions);
            }
            Statement::For(for_stmt) => {
                match self.loop_body_with_hit(&for_stmt.location, for_stmt.condition.as_ref(), &for_stmt.body) {
                    Some(body) => self.compile_for(&For { body, ..(**for_stmt).clone() }, instructions),
                    None => self.compile_for(for_stmt, instructions),
                }
            }
            Statement::ForIn(for_in) => {
                match self.loop_body_with_hit(&for_in.location, None, &for_in.body) {
                    Some(body) => self.compile_for_in(&ForIn { body, ..(**for_in).clone() }, instructions),
                    None => self.compile_for_in(for_in, instructions),
                }
            }
            Statement::While(while_stmt) => {
                match self.loop_body_with_hit(&while_stmt.location, Some(&while_stmt.condition), &while_stmt.body) {
                    Some(body) => self.compile_while(&While { body, ..while_stmt.clone() }, instructions),
                    None => self.compile_while(while_stmt, instructions),
                }
            }
            // A do/while body always runs once: not a decision.
            Statement::Do(do_stmt) => {
                self.compile_do(do_stmt, instructions);
            }
            Statement::Switch(switch_stmt) => {
                self.compile_switch(switch_stmt, instructions);
            }
            Statement::Break(brk) => {
                let target = match &brk.label {
                    Some(label) => self.labelled_loop(label),
                    None => self.loop_stack.len().checked_sub(1),
                };
                if brk.label.is_some() && target.is_none() {
                    self.emit_unknown_label(brk.label.as_deref().unwrap_or_default(), instructions);
                    return;
                }
                if let Some((entry_depth, finally_depth, try_depth)) = target.map(|i| &self.loop_stack[i]).map(|c| (c.3, c.4, c.5)) {
                    // Jumping out of any custom-tag or capture bodies opened
                    // inside this loop: their end call will never run, so
                    // abandon them here or their captured output buffers leak
                    // and swallow the rest of the page; and run the finallys
                    // the jump escapes (GH #308).
                    self.emit_unwind(entry_depth, finally_depth, try_depth, instructions);
                }
                if let Some(loop_ctx) = target.map(|i| &mut self.loop_stack[i]) {
                    // Push a placeholder jump that will be patched to the loop exit.
                    let idx = instructions.len();
                    instructions.push(BytecodeOp::Jump(0)); // placeholder
                    loop_ctx.0.push(idx); // break indices
                } else {
                    // `break` with NO enclosing loop — e.g. inside an `.each()` /
                    // closure callback. Lucee ends the current closure invocation
                    // (iteration continues), so this is a null return, NOT an
                    // unpatched `Jump(0)` that loops back to the closure start and
                    // spins forever (Preside admin Layout.localePicker did exactly
                    // this: `locales.each(function(l){ if(...) { ...; break; } })`).
                    self.emit_break_out_of_closure(instructions);
                }
            }
            Statement::Continue(cont) => {
                // `continue` targets the enclosing LOOP, not a `switch` it sits
                // inside (a switch has no loop semantics). Skip switch frames.
                let target = match &cont.label {
                    Some(label) => self.labelled_loop(label),
                    None => self.loop_stack.iter().rposition(|c| c.2),
                };
                if cont.label.is_some() && target.is_none() {
                    self.emit_unknown_label(cont.label.as_deref().unwrap_or_default(), instructions);
                    return;
                }
                if let Some((entry_depth, finally_depth, try_depth)) = target.map(|i| &self.loop_stack[i]).map(|c| (c.3, c.4, c.5)) {
                    self.emit_unwind(entry_depth, finally_depth, try_depth, instructions);
                }
                if let Some(loop_ctx) = target.map(|i| &mut self.loop_stack[i]) {
                    let idx = instructions.len();
                    instructions.push(BytecodeOp::Jump(0)); // placeholder
                    loop_ctx.1.push(idx); // continue indices
                } else {
                    // `continue` with no enclosing loop behaves like `break` here:
                    // end the current closure invocation rather than jump-to-0.
                    self.emit_break_out_of_closure(instructions);
                }
            }
            Statement::Try(try_stmt) => {
                self.compile_try(try_stmt, instructions);
            }
            Statement::Throw(throw_stmt) => {
                if let Some(msg) = &throw_stmt.message {
                    self.compile_expression(msg, instructions);
                } else {
                    instructions.push(BytecodeOp::str("An error occurred".to_string()));
                }
                instructions.push(BytecodeOp::Throw);
            }
            Statement::Rethrow(_loc) => {
                // Emit the innermost enclosing finally before rethrow (a catch's
                // rethrow must run its own try's finally before the exception
                // propagates; outer finallys run when the exception reaches their
                // runtime handlers).
                let handled_by_catch_region = !self.finally_stack.is_empty()
                    && self.catch_region_finally.last() == Some(&(self.finally_stack.len() - 1));
                if let (false, Some(finally_body)) = (handled_by_catch_region, self.finally_stack.last().cloned()) {
                    // Pop the finally being emitted inline so a `rethrow` (or
                    // `return`) INSIDE this finally body does not re-emit the same
                    // finally that contains it. A `try {} catch { rethrow }` nested
                    // in a finally block (Preside TaskManagerService) would otherwise
                    // recurse here until the native stack overflows at compile time:
                    // the inner try pushes no finally of its own, so the inner
                    // rethrow re-reads THIS finally off the stack and re-emits it.
                    let popped = self.finally_stack.pop();
                    // Preserve the caught exception across the finally body: a
                    // try/catch inside it that throws-and-swallows must not change
                    // which exception the following Rethrow re-raises.
                    instructions.push(BytecodeOp::SaveException);
                    self.compile_stmts(&finally_body, instructions);
                    instructions.push(BytecodeOp::RestoreException);
                    if let Some(p) = popped {
                        self.finally_stack.push(p);
                    }
                }
                // GH #244: re-raise the exception caught by the enclosing catch
                // clause, not whatever `last_exception` currently holds — a nested
                // try/catch in the same catch body (or an inline finally above)
                // may have overwritten it. The catch variable still holds the full
                // cfcatch struct (type/message/detail/tagcontext). Emitted AFTER
                // any inline finally so it wins.
                if let Some(catch_var) = self.catch_var_stack.last() {
                    instructions.push(BytecodeOp::SetLastExceptionFromLocal(Name::from(&catch_var)));
                }
                instructions.push(BytecodeOp::Rethrow);
            }
            Statement::FunctionDecl(func_decl) => {
                self.compile_function_decl(&func_decl.func, instructions);
            }
            Statement::ComponentDecl(comp_decl) => {
                // Compile component as a struct with methods
                self.compile_component(&comp_decl.component, instructions);
            }
            Statement::InterfaceDecl(iface_decl) => {
                self.compile_interface(&iface_decl.interface, instructions);
            }
            Statement::Include(inc) => {
                // Static path: emit Include(path) directly
                if let Expression::Literal(lit) = &inc.path {
                    if let LiteralValue::String(path) = &lit.value {
                        instructions.push(BytecodeOp::Include(std::sync::Arc::new(path.clone())));
                        return;
                    }
                }
                // Dynamic path: compile expression, pop from stack at runtime
                self.compile_expression(&inc.path, instructions);
                instructions.push(BytecodeOp::IncludeDynamic);
            }
            Statement::Import(_) => {
                // Import not yet supported at bytecode level
            }
            Statement::Output(output) => {
                // Compile each statement in the output block body
                self.compile_stmts(&output.body, instructions);
            }
        }
    }

    fn compile_if(&mut self, if_stmt: &If, instructions: &mut Vec<BytecodeOp>) {
        let jump_false_idx = self.emit_cond_jump_false(&if_stmt.condition, instructions);

        // Then branch
        self.cov_arm(if_stmt.generated, if_stmt.then_branch.is_empty(), "if", &if_stmt.location, "then", 0, &if_stmt.location, Some(&if_stmt.condition), instructions);
        self.compile_stmts(&if_stmt.then_branch, instructions);

        if !if_stmt.else_if.is_empty() || if_stmt.else_branch.is_some() || self.cov_on() {
            let jump_end_idx = instructions.len();
            instructions.push(BytecodeOp::Jump(0)); // placeholder

            // Patch the jump-to-else
            let end_of_then = instructions.len();
            Self::patch_cond_jump_target(instructions, jump_false_idx, end_of_then);

            // Else-if chains
            let mut end_jumps = vec![jump_end_idx];

            for (_i, else_if) in if_stmt.else_if.iter().enumerate() {
                // An `else if` condition runs on a line of its own; without this
                // an error in it, or a sample taken there, reports the last
                // statement of the arm before it.
                if !else_if.location.is_synthetic() {
                    instructions.push(BytecodeOp::LineInfo(else_if.location.start.line as usize, 0));
                }
                // An `else if` is a statement of its own: its expressions hang from its line.
                let saved_cov_line = self.cov_line_enter(&else_if.if_location);
                let jf_idx = self.emit_cond_jump_false(&else_if.condition, instructions);
                self.cov_line_leave(saved_cov_line);
                self.cov_arm(if_stmt.generated, else_if.body.is_empty(), "if", &if_stmt.location, "elseif", (_i + 1) as u16, &else_if.if_location, Some(&else_if.condition), instructions);

                self.compile_stmts(&else_if.body, instructions);

                let je_idx = instructions.len();
                instructions.push(BytecodeOp::Jump(0));
                end_jumps.push(je_idx);

                let after_arm = instructions.len();
                Self::patch_cond_jump_target(instructions, jf_idx, after_arm);
            }

            // Else branch. With coverage on, an `if` without an `else` still has the
            // arm "the condition was false", counted where the last test lands.
            let else_arm = (if_stmt.else_if.len() + 1) as u16;
            if let Some(else_branch) = &if_stmt.else_branch {
                let loc = if_stmt.else_location.unwrap_or(cfml_common::position::SourceLocation::SYNTHETIC);
                self.cov_arm(if_stmt.generated, else_branch.is_empty(), "if", &if_stmt.location, "else", else_arm, &loc, None, instructions);
                self.compile_stmts(else_branch, instructions);
            } else {
                self.cov_arm(if_stmt.generated, false, "if", &if_stmt.location, "else", else_arm, &cfml_common::position::SourceLocation::SYNTHETIC, None, instructions);
            }

            // Patch all end jumps
            let end_pos = instructions.len();
            for idx in end_jumps {
                instructions[idx] = BytecodeOp::Jump(end_pos);
            }
        } else {
            let end_of_then = instructions.len();
            Self::patch_cond_jump_target(instructions, jump_false_idx, end_of_then);
        }
    }

    /// Peephole: if `expr` is a postfix/prefix inc/dec of a plain identifier and
    /// If `expr` is `<identifier> <cmp> <int-literal>` (either side), returns
    /// `(name, const, op)` with `op` oriented so that truthiness means
    /// "identifier CMP const" — i.e. the condition is true when the
    /// comparison evaluates that way. Used by `compile_for` to fuse the loop
    /// condition into `JumpIfLocalCmpConstFalse`.
    fn match_local_cmp_const(expr: &Expression) -> Option<(String, i64, CmpOp)> {
        let bin = match expr {
            Expression::BinaryOp(b) => b,
            _ => return None,
        };
        let cmp = match bin.operator {
            BinaryOpType::Less => CmpOp::Lt,
            BinaryOpType::LessEqual => CmpOp::Lte,
            BinaryOpType::Greater => CmpOp::Gt,
            BinaryOpType::GreaterEqual => CmpOp::Gte,
            BinaryOpType::Equal => CmpOp::Eq,
            BinaryOpType::NotEqual => CmpOp::Neq,
            _ => return None,
        };
        let int_lit = |e: &Expression| -> Option<i64> {
            if let Expression::Literal(lit) = e {
                if let LiteralValue::Int(n) = &lit.value {
                    return Some(*n);
                }
            }
            None
        };
        let ident_name = |e: &Expression| -> Option<String> {
            if let Expression::Identifier(id) = e {
                Some(id.name.clone())
            } else {
                None
            }
        };
        if let (Some(name), Some(c)) = (ident_name(&bin.left), int_lit(&bin.right)) {
            // The fused ops carry the constant as an i32 (see the BytecodeOp size
            // probe); a literal that does not fit takes the generic shape.
            if i32::try_from(c).is_err() {
                return None;
            }
            Some((name, c, cmp))
        } else if let (Some(c), Some(name)) = (int_lit(&bin.left), ident_name(&bin.right)) {
            // `CONST <cmp> ident` — flip the op so the semantics stay right.
            let flipped = match cmp {
                CmpOp::Lt => CmpOp::Gt,
                CmpOp::Lte => CmpOp::Gte,
                CmpOp::Gt => CmpOp::Lt,
                CmpOp::Gte => CmpOp::Lte,
                CmpOp::Eq => CmpOp::Eq,
                CmpOp::Neq => CmpOp::Neq,
            };
            Some((name, c, flipped))
        } else {
            None
        }
    }

    /// Emit a condition followed by a "jump-if-false" exit. If the condition
    /// matches `<ident> <cmp> <int-const>`, emits a single fused
    /// JumpIfLocalCmpConstFalse. Otherwise compile_expression + JumpIfFalse.
    /// Returns the index of the jump op (so the caller can patch the target).
    fn emit_cond_jump_false(
        &mut self,
        condition: &Expression,
        instructions: &mut Vec<BytecodeOp>,
    ) -> usize {
        if let Some((name, c, cmp)) = Self::match_local_cmp_const(condition) {
            let idx = instructions.len();
            instructions.push(BytecodeOp::JumpIfLocalCmpConstFalse(Name::from(name), c as i32, cmp, 0));
            idx
        } else {
            self.compile_expression(condition, instructions);
            let idx = instructions.len();
            instructions.push(BytecodeOp::JumpIfFalse(0));
            idx
        }
    }

    /// Patch the jump target of either BytecodeOp::JumpIfFalse or the fused
    /// BytecodeOp::JumpIfLocalCmpConstFalse at `idx`.
    fn patch_cond_jump_target(instructions: &mut [BytecodeOp], idx: usize, target: usize) {
        match &mut instructions[idx] {
            BytecodeOp::JumpIfFalse(off) => *off = target,
            BytecodeOp::JumpIfLocalCmpConstFalse(_, _, _, off) => *off = target as u32,
            _ => unreachable!("patch_cond_jump_target on unexpected op"),
        }
    }

    /// If `expr` advances a plain identifier by a constant integer step,
    /// returns `(name, step)`. Recognises all of:
    ///   - `i++` / `i--` / `++i` / `--i`       → step = ±1
    ///   - `i += K` / `i -= K` (int literal K)   → step = ±K
    ///   - `i = i + K` / `i = K + i` / `i = i - K` (int literal K)
    /// Used by compile_for to detect counted-loop shapes for ForLoopStep
    /// fusion; ForLoopStep encodes the step as an i64 so non-±1 strides
    /// like `i += 7` fuse too.
    fn match_inc_dec_identifier(expr: &Expression) -> Option<(String, i64)> {
        let int_lit = |e: &Expression| -> Option<i64> {
            if let Expression::Literal(lit) = e {
                if let LiteralValue::Int(n) = &lit.value {
                    return Some(*n);
                }
            }
            None
        };
        let ident_name = |e: &Expression| -> Option<String> {
            if let Expression::Identifier(id) = e {
                Some(id.name.clone())
            } else {
                None
            }
        };
        match expr {
            Expression::PostfixOp(postfix) => {
                if let Expression::Identifier(ident) = &*postfix.operand {
                    let step = match postfix.operator {
                        PostfixOpType::Increment => 1,
                        PostfixOpType::Decrement => -1,
                    };
                    return Some((ident.name.clone(), step));
                }
                None
            }
            Expression::UnaryOp(unary) => {
                if let Expression::Identifier(ident) = &*unary.operand {
                    let step = match unary.operator {
                        UnaryOpType::PrefixIncrement => 1,
                        UnaryOpType::PrefixDecrement => -1,
                        _ => return None,
                    };
                    return Some((ident.name.clone(), step));
                }
                None
            }
            // `i = i + K`, `i = K + i`, `i = i - K` — parser represents this
            // as a top-level BinaryOp with operator Assign, LHS the target
            // identifier and RHS the value expression.
            Expression::BinaryOp(outer) if matches!(outer.operator, BinaryOpType::Assign) => {
                let name = ident_name(&outer.left)?;
                let inner = match &*outer.right {
                    Expression::BinaryOp(b) => b,
                    _ => return None,
                };
                match inner.operator {
                    BinaryOpType::Add => {
                        if let (Some(l), Some(k)) =
                            (ident_name(&inner.left), int_lit(&inner.right))
                        {
                            if l == name {
                                return Some((name, k));
                            }
                        }
                        if let (Some(k), Some(r)) =
                            (int_lit(&inner.left), ident_name(&inner.right))
                        {
                            if r == name {
                                return Some((name, k));
                            }
                        }
                        None
                    }
                    BinaryOpType::Sub => {
                        if let (Some(l), Some(k)) =
                            (ident_name(&inner.left), int_lit(&inner.right))
                        {
                            if l == name {
                                return Some((name, -k));
                            }
                        }
                        None
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Statement-level counterpart to `match_inc_dec_identifier`. In a for
    /// loop the stride lives in the `increment` slot as an Expression, but
    /// in a while/do-while body it's a Statement — either an expression
    /// statement (`i++;`) or an Assignment (`i = i + 1;`, `i += K;`).
    /// Returns (name, step) on a match.
    fn match_stride_statement(stmt: &Statement) -> Option<(String, i64)> {
        let int_lit = |e: &Expression| -> Option<i64> {
            if let Expression::Literal(lit) = e {
                if let LiteralValue::Int(n) = &lit.value {
                    return Some(*n);
                }
            }
            None
        };
        let ident_name = |e: &Expression| -> Option<String> {
            if let Expression::Identifier(id) = e {
                Some(id.name.clone())
            } else {
                None
            }
        };
        match stmt {
            Statement::Expression(es) => Self::match_inc_dec_identifier(&es.expr)
                .filter(|(_, step)| i32::try_from(*step).is_ok()),
            Statement::Assignment(a) => {
                let name = match &a.target {
                    AssignTarget::Variable(n) => n.clone(),
                    _ => return None,
                };
                match a.operator {
                    AssignOp::PlusEqual => int_lit(&a.value).map(|k| (name, k)),
                    AssignOp::MinusEqual => int_lit(&a.value).map(|k| (name, -k)),
                    AssignOp::Equal => {
                        // `i = i + K` / `i = K + i` / `i = i - K`
                        let inner = match &a.value {
                            Expression::BinaryOp(b) => b,
                            _ => return None,
                        };
                        match inner.operator {
                            BinaryOpType::Add => {
                                if let (Some(l), Some(k)) =
                                    (ident_name(&inner.left), int_lit(&inner.right))
                                {
                                    if l.eq_ignore_ascii_case(&name) {
                                        return Some((name, k));
                                    }
                                }
                                if let (Some(k), Some(r)) =
                                    (int_lit(&inner.left), ident_name(&inner.right))
                                {
                                    if r.eq_ignore_ascii_case(&name) {
                                        return Some((name, k));
                                    }
                                }
                                None
                            }
                            BinaryOpType::Sub => {
                                if let (Some(l), Some(k)) =
                                    (ident_name(&inner.left), int_lit(&inner.right))
                                {
                                    if l.eq_ignore_ascii_case(&name) {
                                        return Some((name, -k));
                                    }
                                }
                                None
                            }
                            _ => None,
                        }
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Returns true if the body contains a `continue` statement that would
    /// target THIS loop (i.e. not inside a nested loop or function body).
    /// Used to decide whether stride-hoisting is safe: hoisting the stride
    /// out changes what `continue` skips vs. runs, so we bail when a
    /// top-level continue is present.
    fn body_has_top_level_continue(body: &[Statement]) -> bool {
        for stmt in body {
            if Self::stmt_has_top_level_continue(stmt) {
                return true;
            }
        }
        false
    }

    fn stmt_has_top_level_continue(stmt: &Statement) -> bool {
        match stmt {
            Statement::Continue(_) => true,
            Statement::If(i) => {
                Self::body_has_top_level_continue(&i.then_branch)
                    || i.else_if
                        .iter()
                        .any(|ei| Self::body_has_top_level_continue(&ei.body))
                    || i.else_branch
                        .as_ref()
                        .map(|b| Self::body_has_top_level_continue(b))
                        .unwrap_or(false)
            }
            Statement::Switch(s) => {
                s.cases
                    .iter()
                    .any(|c| Self::body_has_top_level_continue(&c.body))
                    || s.default_case
                        .as_ref()
                        .map(|b| Self::body_has_top_level_continue(b))
                        .unwrap_or(false)
            }
            Statement::Try(t) => {
                Self::body_has_top_level_continue(&t.body)
                    || t.catches
                        .iter()
                        .any(|c| Self::body_has_top_level_continue(&c.body))
                    || t.finally_body
                        .as_ref()
                        .map(|b| Self::body_has_top_level_continue(b))
                        .unwrap_or(false)
            }
            Statement::Output(o) => Self::body_has_top_level_continue(&o.body),
            // Nested loops and function decls define their own continue target —
            // continues inside them don't target the outer loop.
            Statement::For(_)
            | Statement::ForIn(_)
            | Statement::While(_)
            | Statement::Do(_)
            | Statement::FunctionDecl(_)
            | Statement::ComponentDecl(_)
            | Statement::InterfaceDecl(_) => false,
            _ => false,
        }
    }

    /// its result is about to be discarded, emit a single `Increment` /
    /// `Decrement` op (pure side-effect, no stack push) and return true.
    /// Saves 5 ops → 1 op per iteration on tight `i++`-style loops, which is
    /// the dominant bytecode in `for (i=...;...;i++)` — the hottest loop shape
    /// in CFML.
    fn try_emit_inc_dec_statement(
        &mut self,
        expr: &Expression,
        instructions: &mut Vec<BytecodeOp>,
    ) -> bool {
        // Helper: emit `target = target + delta` as a statement (no stack
        // leftover) for any assignable member/index target. Reads via the normal
        // expression path and writes via emit_nested_writeback, both of which
        // already support MemberAccess (`obj.m`) AND ArrayAccess (`obj[k]`) —
        // including nested chains like `variables.lookup[id]["totalPass"]`.
        fn emit_assignable_step(
            this: &mut CfmlCompiler,
            operand: &Expression,
            delta: i64,
            instructions: &mut Vec<BytecodeOp>,
        ) {
            this.compile_expression(operand, instructions); // read current value
            instructions.push(BytecodeOp::Integer(delta));
            instructions.push(BytecodeOp::Add);
            this.emit_nested_writeback(operand, instructions); // write back
        }

        // True when an inc/dec target is an assignable member/index path that the
        // step helper + writeback can handle (vs a bare identifier, handled above).
        fn is_assignable_path(e: &Expression) -> bool {
            matches!(e, Expression::MemberAccess(_) | Expression::ArrayAccess(_))
        }

        match expr {
            Expression::PostfixOp(postfix) => {
                if let Expression::Identifier(ident) = &*postfix.operand {
                    match postfix.operator {
                        PostfixOpType::Increment => {
                            instructions.push(BytecodeOp::Increment(Name::from(&ident.name)));
                            return true;
                        }
                        PostfixOpType::Decrement => {
                            instructions.push(BytecodeOp::Decrement(Name::from(&ident.name)));
                            return true;
                        }
                    }
                }
                if is_assignable_path(&postfix.operand) {
                    let once = self.inc_dec_target_once(&postfix.operand, &postfix.location, instructions);
                    let operand = once.as_ref().unwrap_or(&postfix.operand);
                    let delta = match postfix.operator {
                        PostfixOpType::Increment => 1,
                        PostfixOpType::Decrement => -1,
                    };
                    emit_assignable_step(self, operand, delta, instructions);
                    return true;
                }
            }
            Expression::UnaryOp(unary) => {
                if let Expression::Identifier(ident) = &*unary.operand {
                    match unary.operator {
                        UnaryOpType::PrefixIncrement => {
                            instructions.push(BytecodeOp::Increment(Name::from(&ident.name)));
                            return true;
                        }
                        UnaryOpType::PrefixDecrement => {
                            instructions.push(BytecodeOp::Decrement(Name::from(&ident.name)));
                            return true;
                        }
                        _ => {}
                    }
                }
                if is_assignable_path(&unary.operand) {
                    let delta = match unary.operator {
                        UnaryOpType::PrefixIncrement => 1,
                        UnaryOpType::PrefixDecrement => -1,
                        _ => return false,
                    };
                    let once = self.inc_dec_target_once(&unary.operand, &unary.location, instructions);
                    let operand = once.as_ref().unwrap_or(&unary.operand);
                    emit_assignable_step(self, operand, delta, instructions);
                    return true;
                }
            }
            _ => {}
        }
        false
    }

    fn labelled_loop(&self, label: &str) -> Option<usize> {
        self.loop_stack.iter().rposition(|c| c.6.as_deref().is_some_and(|l| l.eq_ignore_ascii_case(label)))
    }

    fn emit_unknown_label(&mut self, label: &str, instructions: &mut Vec<BytecodeOp>) {
        instructions.push(BytecodeOp::str(format!("there is no loop with the label [{label}] here")));
        instructions.push(BytecodeOp::Throw);
    }

    fn compile_for(&mut self, for_stmt: &For, instructions: &mut Vec<BytecodeOp>) {
        // Init
        if let Some(init) = &for_stmt.init {
            self.cov_for_init_enter();
            self.compile_statement(init, instructions);
            self.cov_for_init_leave();
        }

        // Counted-loop fusion: if both
        //   - condition is  <ident> <cmp> <int-const>
        //   - increment is  i++ / i-- / ++i / --i on the same identifier
        // then emit the specialized do-while-ish shape with ForLoopStep at
        // the bottom, dropping per-iter overhead from 3 ops (Increment,
        // JumpIfLocalCmpConstFalse, Jump) to 1 op (ForLoopStep).
        if let Some(condition) = &for_stmt.condition {
            if let (Some((cond_name, c, cmp)), Some(increment)) =
                (Self::match_local_cmp_const(condition), for_stmt.increment.as_deref())
            {
                if let Some((inc_name, step)) = Self::match_inc_dec_identifier(increment) {
                    if cond_name == inc_name {
                        self.compile_for_counted(
                            &cond_name, c, cmp, step, &for_stmt.body, &for_stmt.label, instructions,
                        );
                        return;
                    }
                }
            }
        }

        // Fallback: the generic peephole'd shape.
        let loop_start = instructions.len();

        if let Some(condition) = &for_stmt.condition {
            let jump_false_idx = if let Some((name, c, cmp)) =
                Self::match_local_cmp_const(condition)
            {
                let idx = instructions.len();
                instructions.push(BytecodeOp::JumpIfLocalCmpConstFalse(Name::from(name), c as i32, cmp, 0));
                idx
            } else {
                self.cov_header_enter();
                self.compile_expression(condition, instructions);
                self.cov_header_leave();
                let idx = instructions.len();
                instructions.push(BytecodeOp::JumpIfFalse(0));
                idx
            };

            self.loop_stack.push((
            Vec::new(),
            Vec::new(),
            true,
            self.tag_pair_stack.len(),
            self.finally_stack.len(),
            self.open_tries.len(),
            for_stmt.label.clone(),
        ));

            self.compile_stmts(&for_stmt.body, instructions);

            let continue_target = instructions.len();

            if let Some(increment) = &for_stmt.increment {
                if !self.try_emit_inc_dec_statement(increment, instructions) {
                    self.discard_assign_value = Self::is_assignment(increment);
                    self.cov_header_enter();
                    self.compile_expression(increment, instructions);
                    self.cov_header_leave();
                    instructions.push(BytecodeOp::Pop);
                }
            }

            instructions.push(BytecodeOp::Jump(loop_start));

            let loop_end = instructions.len();
            match &mut instructions[jump_false_idx] {
                BytecodeOp::JumpIfFalse(off) => *off = loop_end,
                BytecodeOp::JumpIfLocalCmpConstFalse(_, _, _, off) => *off = loop_end as u32,
                _ => unreachable!("compile_for exit jump slot has unexpected op"),
            }

            let (break_indices, continue_indices, _, _, _, _, _) = self.loop_stack.pop().unwrap();
            for idx in break_indices {
                instructions[idx] = BytecodeOp::Jump(loop_end);
            }
            for idx in continue_indices {
                instructions[idx] = BytecodeOp::Jump(continue_target);
            }
        }
    }

    /// Emit the counted-for-loop shape using ForLoopStep.
    /// The variable `name` must match between condition and increment.
    fn compile_for_counted(
        &mut self,
        name: &str,
        limit: i64,
        cmp: CmpOp,
        step: i64,
        body: &[Statement],
        label: &Option<String>,
        instructions: &mut Vec<BytecodeOp>,
    ) {
        // Initial check: if the condition is already false at entry, skip
        // the loop entirely. Emits one op; the target is patched to loop_end.
        let entry_check_idx = instructions.len();
        instructions.push(BytecodeOp::JumpIfLocalCmpConstFalse(Name::intern(name), limit as i32, cmp, 0,
        ));

        let body_start = instructions.len();

        self.loop_stack.push((
            Vec::new(),
            Vec::new(),
            true,
            self.tag_pair_stack.len(),
            self.finally_stack.len(),
            self.open_tries.len(),
            label.clone(),
        ));

        self.compile_stmts(body, instructions);

        // continue target = the step — continue runs the step, then re-tests.
        let continue_target = instructions.len();
        instructions.push(BytecodeOp::ForLoopStep(Name::intern(name), limit as i32, cmp, step as i32, body_start as u32,
        ));

        let loop_end = instructions.len();

        // Patch the entry-check to exit to loop_end if condition initially false.
        if let BytecodeOp::JumpIfLocalCmpConstFalse(_, _, _, off) =
            &mut instructions[entry_check_idx]
        {
            *off = loop_end as u32;
        }

        let (break_indices, continue_indices, _, _, _, _, _) = self.loop_stack.pop().unwrap();
        for idx in break_indices {
            instructions[idx] = BytecodeOp::Jump(loop_end);
        }
        for idx in continue_indices {
            instructions[idx] = BytecodeOp::Jump(continue_target);
        }
    }

    /// `loop file="…" item="line"` — pump a VFS line cursor instead of
    /// iterating a materialised array (GH #367).
    ///
    /// Synthesises this and compiles it through the ordinary statement path:
    ///
    /// ```text
    ///   __filehandle_N = __cfloop_file_open(path, <read options>);
    ///   try {
    ///       while (true) {
    ///           __fileline_N = __cfloop_file_next(__filehandle_N);
    ///           if (isNull(__fileline_N)) { break; }
    ///           <loop variable> = __fileline_N;
    ///           <body>
    ///       }
    ///   } finally {
    ///       __cfloop_file_close(__filehandle_N);
    ///   }
    /// ```
    ///
    /// The `try`/`finally` is the whole reason this builds AST rather than
    /// emitting the loop directly: a cursor holds an OS file descriptor, and
    /// the body can leave through `return`, `break`, or a thrown exception as
    /// well as by running out. Hand-emitted bytecode covered the first two and
    /// leaked the descriptor on the third; `finally` covers all of them through
    /// the same machinery that already stops `break` skipping a
    /// `transaction {}` rollback (GH #308). The leak was not academic — a
    /// function that returns from inside the loop leaks one descriptor per
    /// call, so a few thousand calls in one request exhaust a default 1024-fd
    /// limit and fail with EMFILE far from the cause.
    ///
    /// Null is the EOF sentinel. A line is always a string and a blank line is
    /// `""`, so an interior empty line cannot end the loop early.
    fn compile_for_in_file(
        &mut self,
        for_in: &ForIn,
        path: &Expression,
        // `startLine`, `endLine`, `characters`, `charset` — in that order,
        // any trailing ones absent.
        read_opts: &[Expression],
        instructions: &mut Vec<BytecodeOp>,
    ) {
        let loc = for_in.location;
        // `__`-prefixed and suffixed with a per-loop id so nested file loops
        // get distinct handles and neither name reaches the variables-scope
        // writeback.
        let uniq = NEXT_FILE_LOOP_ID.fetch_add(1, Ordering::Relaxed);
        let handle = format!("__filehandle_{}", uniq);
        let line = format!("__fileline_{}", uniq);

        // A dotted loop variable (`item="ctx.item"`, `item="local.v"` — the
        // lucee-spreadsheet lib does the latter) must become a MemberAccess
        // chain, not an `Identifier` whose name literally contains a dot:
        // codegen cannot resolve `ctx.item` as one opaque name and throws
        // "Variable 'item' is undefined". Same construction the tag lowering
        // uses for the other loop forms.
        let ident = |n: &str| -> Expression {
            match n.find('.') {
                None => Expression::Identifier(Identifier {
                    name: n.to_string(),
                    location: loc,
                }),
                Some(pos) => {
                    let mut expr = Expression::Identifier(Identifier {
                        name: n[..pos].to_string(),
                        location: loc,
                    });
                    for part in n[pos + 1..].split('.') {
                        expr = Expression::MemberAccess(Box::new(MemberAccess {
                            object: Box::new(expr),
                            member: part.to_string(),
                            null_safe: false,
                            location: loc,
                        }));
                    }
                    expr
                }
            }
        };
        let call = |n: &str, args: Vec<Expression>| {
            Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(Expression::Identifier(Identifier {
                    name: n.to_string(),
                    location: loc,
                })),
                arguments: args,
                location: loc,
            }))
        };
        let assign = |target: Expression, value: Expression| {
            Statement::Expression(ExpressionStatement {
                expr: Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(target),
                    operator: BinaryOpType::Assign,
                    right: Box::new(value),
                    location: loc,
                })),
                location: loc,
            })
        };

        // __filehandle_N = __cfloop_file_open(path, startLine, endLine,
        //                                      characters, charset)
        //
        // Options are always passed positionally, with an absent one sent as a
        // Null literal: 0 could not stand for "unset", because `to=0` is a
        // real value there and means "no lines" (Lucee runs the body no times,
        // it does not read the whole file).
        let null_lit = || Expression::Literal(Literal { value: LiteralValue::Null, location: loc });
        let mut open_args = vec![path.clone()];
        for i in 0..4 {
            open_args.push(read_opts.get(i).cloned().unwrap_or_else(null_lit));
        }
        // Frame-local, not `variables` (GH #493): concurrent loops on a shared
        // component instance would otherwise share one handle.
        instructions.push(BytecodeOp::DeclareLocal(Name::from(&handle)));
        instructions.push(BytecodeOp::DeclareLocal(Name::from(&line)));
        self.compile_statement(
            &assign(ident(&handle), call("__cfloop_file_open", open_args)),
            instructions,
        );

        // while (true) { ... }
        let mut while_body = vec![
            assign(ident(&line), call("__cfloop_file_next", vec![ident(&handle)])),
            Statement::If(Box::new(If {
                condition: call("isNull", vec![ident(&line)]),
                then_branch: vec![Statement::Break(Break { label: None, location: loc })],
                else_if: Vec::new(),
                else_branch: None,
                else_location: None,
                location: loc, generated: true,
            })),
            // The loop variable is assigned exactly as the source spells it, so
            // `item="local.x"` / `item="ctx.item"` route through the ordinary
            // assignment path rather than a second implementation of it.
            assign(ident(&for_in.variable), ident(&line)),
        ];
        while_body.extend(for_in.body.iter().cloned());

        let loop_stmt = Statement::While(While { label: for_in.label.clone(),
            condition: Expression::Literal(Literal {
                value: LiteralValue::Bool(true),
                location: loc,
            }),
            body: while_body,
            // Not a loop of the source: the `for-in` it stands for has the body probe.
            location: loc.generated(),
        });

        // try { <loop> } finally { __cfloop_file_close(__filehandle_N) }
        self.compile_statement(
            &Statement::Try(Try {
                body: vec![loop_stmt],
                catches: Vec::new(),
                finally_body: Some(vec![Statement::Expression(ExpressionStatement {
                    expr: call("__cfloop_file_close", vec![ident(&handle)]),
                    location: loc,
                })]),
                finally_location: Some(cfml_common::position::SourceLocation::SYNTHETIC),
                location: loc, generated: true,
            }),
            instructions,
        );
    }

    fn compile_for_in(&mut self, for_in: &ForIn, instructions: &mut Vec<BytecodeOp>) {
        // `loop file=` / `<cfloop file=>` lower to `for (x in
        // __cfloop_file_lines(path))` — a name no user source can produce.
        // Iterating that array is what forced the whole file to be resident
        // (GH #367), so re-shape it into a streaming pump instead. Detected
        // here, at the single point both lowerings converge on, so the tag and
        // script spellings cannot drift apart.
        if let Expression::FunctionCall(call) = &for_in.iterable {
            if let Expression::Identifier(name) = &*call.name {
                // Args 2..=5, when present, are the loop's read options: the
                // iteration window (`startLine`/`endLine`, a.k.a. `from`/`to`),
                // `characters=` and `charset=` (GH #367). A Null argument means
                // that option was not given.
                if name.name.eq_ignore_ascii_case("__cfloop_file_lines")
                    && (1..=5).contains(&call.arguments.len())
                {
                    self.compile_for_in_file(
                        for_in,
                        &call.arguments[0],
                        &call.arguments[1..],
                        instructions,
                    );
                    return;
                }
            }
        }

        // `<cfloop array=>` / `cfloop( array= )` arrive as
        // `for (x in __cfloop_array_iter(arr))` (both lowerings). Lucee bounds
        // that loop by min(length at entry, live length): a delete ends it early
        // exactly like script for-in, but an element appended during the loop
        // is NOT iterated — script for-in DOES iterate it. `capped` adds the
        // entry-length test in front of the live one.
        let mut capped = false;
        let iterable: &Expression = match &for_in.iterable {
            Expression::FunctionCall(call)
                if call.arguments.len() == 1
                    && matches!(&*call.name, Expression::Identifier(n)
                        if n.name.eq_ignore_ascii_case("__cfloop_array_iter")) =>
            {
                capped = true;
                &call.arguments[0]
            }
            other => other,
        };

        // Compile iterable
        self.compile_expression(iterable, instructions);

        // A struct becomes its key array and arrays pass through unchanged, as
        // `GetKeys`; a query stays a query, and its current row is saved for
        // `ForInExit` (see there).
        instructions.push(BytecodeOp::ForInPrepare);

        // Unique per-loop temp names (so nested for-in don't collide).
        let iter_var = format!("__iter_{}", instructions.len());
        let idx_var = format!("__idx_{}", instructions.len());
        let cap_var = format!("__cap_{}", instructions.len());
        // Declare as function-locals so StoreLocal writes to locals (not __variables
        // in a CFC method context) — otherwise the loop counter never increments.
        instructions.push(BytecodeOp::DeclareLocal(Name::from(&iter_var)));
        instructions.push(BytecodeOp::DeclareLocal(Name::from(&idx_var)));
        instructions.push(BytecodeOp::StoreLocal(Name::from(&iter_var)));
        if capped {
            instructions.push(BytecodeOp::DeclareLocal(Name::from(&cap_var)));
            instructions.push(BytecodeOp::LoadLocal(Name::from(&iter_var)));
            instructions.push(BytecodeOp::IterLen);
            instructions.push(BytecodeOp::StoreLocal(Name::from(&cap_var)));
        }

        // CFML arrays are 1-based, so start index at 1.
        instructions.push(BytecodeOp::Integer(1));
        instructions.push(BytecodeOp::StoreLocal(Name::from(&idx_var)));

        // `for (var x in …)` declares x once, before the loop: the declaration
        // is idempotent, and inside the loop it re-ran the declare-local
        // bookkeeping on every item.
        let hoisted_decl = !for_in.variable.contains('.')
            || (for_in.variable.starts_with("local.")
                && !for_in.variable["local.".len()..].contains('.')
                && self.local_is_scope());
        if hoisted_decl && (for_in.var_declared || for_in.variable.starts_with("local.")) {
            let n = for_in.variable.strip_prefix("local.").unwrap_or(&for_in.variable);
            instructions.push(BytecodeOp::DeclareLocal(Name::from(n)));
        }

        let loop_start = instructions.len();

        // cfloop-array only: idx <= length-at-entry, patched to loop_end below.
        let cap_jump_idx = if capped {
            instructions.push(BytecodeOp::LoadLocal(Name::from(&idx_var)));
            instructions.push(BytecodeOp::LoadLocal(Name::from(&cap_var)));
            instructions.push(BytecodeOp::Lte);
            let j = instructions.len();
            instructions.push(BytecodeOp::JumpIfFalse(0));
            Some(j)
        } else {
            None
        };

        // Condition: idx <= len(iterable), with the length read LIVE each
        // iteration (`IterLen`, one op — no builtin call). A hoisted length let
        // a body that deleted from the array walk past its end (Preside
        // FormsService deletes fieldset entries inside `for (mField in
        // fields)`), which read Null while GetIndex was lenient and throws now
        // that it matches Lucee (§107). Lucee re-checks the size each step.
        // ...and fetch iterable[idx] (over a query, also moving its current
        // row to idx) — both in the one `ForInStep`.
        instructions.push(BytecodeOp::LoadLocal(Name::from(&iter_var)));
        instructions.push(BytecodeOp::LoadLocal(Name::from(&idx_var)));
        let jump_false_idx = instructions.len();
        instructions.push(BytecodeOp::ForInStep(0));
        // GH #351: `for ( local.X in … )` at TEMPLATE level. `local` is an
        // ordinary variable there, so the loop variable is `variables.local.X`
        // and stripping the prefix would write a bare `X` that the body's
        // `local.X` read never finds. That is exactly what broke Wheels'
        // `WheelsTest.cfc` pseudo-constructor — `for (local.method in
        // local.methods)` silently iterated with an unset `local.method`, so it
        // injected NO methods into the spec and 75 specs failed with missing
        // methods far from here. Hand the decision to the VM, as the assignment
        // form does.
        let template_local_key: Option<String> = for_in
            .variable
            .strip_prefix("local.")
            .filter(|rest| !rest.contains('.') && !self.local_is_scope())
            .map(|rest| rest.to_string());
        // Strip a leading `local.` prefix from the loop variable so it stores
        // as a simple local rather than a literal key containing a dot. A
        // subsequent `local.X` read resolves to that local via the normal
        // locals lookup.
        let loop_var_name = if let Some(rest) = for_in.variable.strip_prefix("local.") {
            rest.to_string()
        } else {
            for_in.variable.clone()
        };
        if let Some(key) = template_local_key {
            instructions.push(BytecodeOp::StoreLocalScopeKey(Name::from(&key)));
        } else if loop_var_name.contains('.') {
            // Member-path loop variable (e.g. `ctx.item`, `this.wheels.folder`).
            // Lucee/ACF/BoxLang assign the iterated value through the path each
            // iteration. Emit a struct write-back chain: load the deepest
            // parent, set the leaf property, then propagate the modified
            // struct back up to the root local.
            let segments: Vec<String> =
                loop_var_name.split('.').map(|s| s.to_string()).collect();
            // Single-level member path rooted at a bare (non-reserved)
            // identifier (`loc.route`): emit the auto-vivifying
            // StoreLocalProperty, mirroring the assignment side
            // (`loc.route = v`). The manual LoadLocal-based chain below loads
            // the root first, which throws "Variable 'loc' is undefined" when
            // the loop variable's root doesn't exist yet — but Lucee/ACF/
            // BoxLang auto-create it. (Wheels mapperSpec
            // `for (loc.route in application.wheels.routes)`.)
            if segments.len() == 2 && !is_reserved_scope_name(&segments[0]) {
                // Stack on entry: [element_value]. StoreLocalProperty pops the
                // value, auto-vivifies the root local as a struct if absent,
                // and sets the leaf.
                instructions.push(BytecodeOp::StoreLocalProperty(Name::from(&segments[0]),Name::from(&segments[1]),
                ));
            } else {
                let root = segments[0].clone();
                let leaf = segments[segments.len() - 1].clone();
                let intermediate = &segments[1..segments.len() - 1];
                // Stack on entry: [element_value]
                // Load deepest parent: root[.intermediate[0]...intermediate[n]]
                instructions.push(BytecodeOp::LoadLocal(Name::from(&root)));
                for seg in intermediate {
                    instructions.push(BytecodeOp::TryGetProperty(Name::from(&seg)));
                }
                // Stack: [element_value, deepest_parent]
                instructions.push(BytecodeOp::Swap);
                instructions.push(BytecodeOp::SetProperty(Name::from(leaf)));
                // Stack: [modified_deepest_parent]
                // Unwind: for each intermediate level (deepest -> shallowest),
                // reload its parent and SetProperty back in.
                for i in (0..intermediate.len()).rev() {
                    instructions.push(BytecodeOp::LoadLocal(Name::from(&root)));
                    for seg in &intermediate[..i] {
                        instructions.push(BytecodeOp::TryGetProperty(Name::from(&seg)));
                    }
                    instructions.push(BytecodeOp::Swap);
                    instructions.push(BytecodeOp::SetProperty(Name::from(&intermediate[i])));
                }
                // Stack: [modified_root]
                instructions.push(BytecodeOp::StoreLocal(Name::from(root)));
            }
        } else {
            // The loop variable is an ordinary unscoped assignment, routed by
            // `StoreLocal` like `x = …` would be: the component's `variables`
            // scope in a classic-localmode method, the page `variables` scope at
            // page level, `local` under localmode="modern". It used to be
            // `DeclareLocal`ed here, which parked it in the frame's locals in
            // every shape — so `structKeyExists(variables, "i")` after a page
            // loop was false, and a UDF called from a method's include could not
            // see the loop variable Lucee 7.1 stores in `variables`
            // (tests/core/test_forin_loop_variable_scope.cfm). The compiler's own
            // `__iter_`/`__idx_`/`__cap_` temporaries stay declared-local above.
            // `for (var x in …)` and `for (local.x in …)` ARE local (Lucee 7.1).
            // (Declared once before the loop — see `hoisted_decl`.)
            instructions.push(BytecodeOp::StoreLocal(Name::from(loop_var_name)));
        }
        self.loop_stack.push((
            Vec::new(),
            Vec::new(),
            true,
            self.tag_pair_stack.len(),
            self.finally_stack.len(),
            self.open_tries.len(),
            for_in.label.clone(),
        ));

        self.compile_stmts(&for_in.body, instructions);

        let continue_target = instructions.len();

        // idx++  (single Increment op, not Load+Int+Add+Store).
        instructions.push(BytecodeOp::Increment(Name::from(&idx_var)));

        instructions.push(BytecodeOp::Jump(loop_start));

        let loop_end = instructions.len();
        instructions[jump_false_idx] = BytecodeOp::ForInStep(loop_end as u32);
        if let Some(j) = cap_jump_idx {
            instructions[j] = BytecodeOp::JumpIfFalse(loop_end);
        }

        let (break_indices, continue_indices, _, _, _, _, _) = self.loop_stack.pop().unwrap();
        for idx in break_indices {
            instructions[idx] = BytecodeOp::Jump(loop_end);
        }
        for idx in continue_indices {
            instructions[idx] = BytecodeOp::Jump(continue_target);
        }

        // The end or a `break` (both land here): over a query, put its current
        // row back as it was before the loop (Lucee). A `return` or a throw out
        // of the body skips this; the frame exit / catch unwinds it instead.
        instructions.push(BytecodeOp::LoadLocal(Name::from(&iter_var)));
        instructions.push(BytecodeOp::ForInExit);
    }

    fn compile_while(&mut self, while_stmt: &While, instructions: &mut Vec<BytecodeOp>) {
        // Counted-loop fusion: if the condition is `<ident> <cmp> <int-const>`
        // and the last body statement advances the same identifier by a
        // constant step (i++, i+=K, i = i+K, etc.), hoist the stride out and
        // emit the same ForLoopStep-based shape used by compile_for_counted.
        // Skip when a top-level `continue` is present — the hoist would
        // change whether `continue` runs the stride.
        // Not when measuring coverage: the hoisted stride would never be compiled as a
        // statement, so its line would drop out of the executable lines.
        if !self.cov_on() {
        if let Some((cond_name, c, cmp)) = Self::match_local_cmp_const(&while_stmt.condition) {
            if let Some(last) = while_stmt.body.last() {
                if let Some((stride_name, step)) = Self::match_stride_statement(last) {
                    if cond_name.eq_ignore_ascii_case(&stride_name)
                        && !Self::body_has_top_level_continue(&while_stmt.body)
                    {
                        let body_without_stride =
                            &while_stmt.body[..while_stmt.body.len() - 1];
                        self.compile_for_counted(
                            &cond_name, c, cmp, step, body_without_stride, &while_stmt.label, instructions,
                        );
                        return;
                    }
                }
            }
        }
        }

        let loop_start = instructions.len();

        let jump_false_idx = self.emit_cond_jump_false(&while_stmt.condition, instructions);

        self.loop_stack.push((
            Vec::new(),
            Vec::new(),
            true,
            self.tag_pair_stack.len(),
            self.finally_stack.len(),
            self.open_tries.len(),
            while_stmt.label.clone(),
        ));

        self.compile_stmts(&while_stmt.body, instructions);

        instructions.push(BytecodeOp::Jump(loop_start));

        let loop_end = instructions.len();
        Self::patch_cond_jump_target(instructions, jump_false_idx, loop_end);

        let (break_indices, continue_indices, _, _, _, _, _) = self.loop_stack.pop().unwrap();
        for idx in break_indices {
            instructions[idx] = BytecodeOp::Jump(loop_end);
        }
        for idx in continue_indices {
            instructions[idx] = BytecodeOp::Jump(loop_start);
        }
    }

    fn compile_do(&mut self, do_stmt: &Do, instructions: &mut Vec<BytecodeOp>) {
        // Counted-do-while fusion: same shape as compile_while but no entry
        // check — do-while always runs the body at least once.
        // (Not when measuring coverage, as in compile_while.)
        if !self.cov_on() {
        if let Some((cond_name, c, cmp)) = Self::match_local_cmp_const(&do_stmt.condition) {
            if let Some(last) = do_stmt.body.last() {
                if let Some((stride_name, step)) = Self::match_stride_statement(last) {
                    if cond_name.eq_ignore_ascii_case(&stride_name)
                        && !Self::body_has_top_level_continue(&do_stmt.body)
                    {
                        let body_without_stride = &do_stmt.body[..do_stmt.body.len() - 1];
                        self.compile_do_counted(
                            &cond_name, c, cmp, step, body_without_stride, &do_stmt.label, instructions,
                        );
                        return;
                    }
                }
            }
        }
        }

        let loop_start = instructions.len();

        self.loop_stack.push((
            Vec::new(),
            Vec::new(),
            true,
            self.tag_pair_stack.len(),
            self.finally_stack.len(),
            self.open_tries.len(),
            do_stmt.label.clone(),
        ));

        self.compile_stmts(&do_stmt.body, instructions);

        let continue_target = instructions.len();

        // The condition of a `do { } while ( )` is a statement of its own as far as lines go.
        let saved_cov_line = self.cov_line_enter(&do_stmt.condition.location());
        self.compile_expression(&do_stmt.condition, instructions);
        self.cov_line_leave(saved_cov_line);
        instructions.push(BytecodeOp::JumpIfTrue(loop_start));

        let loop_end = instructions.len();

        let (break_indices, continue_indices, _, _, _, _, _) = self.loop_stack.pop().unwrap();
        for idx in break_indices {
            instructions[idx] = BytecodeOp::Jump(loop_end);
        }
        for idx in continue_indices {
            instructions[idx] = BytecodeOp::Jump(continue_target);
        }
    }

    /// Counted-do-while fused shape: no entry check (body always runs once),
    /// stride folded into the bottom ForLoopStep.
    fn compile_do_counted(
        &mut self,
        name: &str,
        limit: i64,
        cmp: CmpOp,
        step: i64,
        body: &[Statement],
        label: &Option<String>,
        instructions: &mut Vec<BytecodeOp>,
    ) {
        let body_start = instructions.len();

        self.loop_stack.push((
            Vec::new(),
            Vec::new(),
            true,
            self.tag_pair_stack.len(),
            self.finally_stack.len(),
            self.open_tries.len(),
            label.clone(),
        ));

        self.compile_stmts(body, instructions);

        let continue_target = instructions.len();
        instructions.push(BytecodeOp::ForLoopStep(Name::intern(name), limit as i32, cmp, step as i32, body_start as u32,
        ));

        let loop_end = instructions.len();

        let (break_indices, continue_indices, _, _, _, _, _) = self.loop_stack.pop().unwrap();
        for idx in break_indices {
            instructions[idx] = BytecodeOp::Jump(loop_end);
        }
        for idx in continue_indices {
            instructions[idx] = BytecodeOp::Jump(continue_target);
        }
    }

    fn compile_switch(&mut self, switch_stmt: &Switch, instructions: &mut Vec<BytecodeOp>) {
        // Evaluate switch expression and store
        self.compile_expression(&switch_stmt.expression, instructions);
        let switch_var = format!("__switch_{}", instructions.len());
        // DeclareLocal first, as the for-in temporaries do (GH #493): an
        // undeclared unscoped store in a method cascades to the component's
        // `variables` scope, so every concurrent call on a shared instance
        // read and wrote ONE `__switch_N` and dispatched on another call's
        // value.
        instructions.push(BytecodeOp::DeclareLocal(Name::from(&switch_var)));
        instructions.push(BytecodeOp::StoreLocal(Name::from(&switch_var)));

        self.loop_stack.push((
            Vec::new(),
            Vec::new(),
            false,
            self.tag_pair_stack.len(),
            self.finally_stack.len(),
            self.open_tries.len(),
            None,
        )); // break support (not a loop)

        // CFML/Lucee `switch` is C-style: matching a case transfers control to
        // its body, and execution then FALLS THROUGH into subsequent case bodies
        // until an explicit `break`. This is why stacked empty labels
        // (`case "model": case "id": { … }`) share the following body, and why a
        // non-empty case without a `break` continues into the next case.
        //
        // To model that we split the switch into two sections: a dispatch table
        // that compares the switch value against each case and jumps to the
        // matching body, followed by the case bodies emitted sequentially so
        // they fall through naturally.

        // --- Dispatch section ---
        let mut dispatch_jumps: Vec<usize> = Vec::with_capacity(switch_stmt.cases.len());
        for case in &switch_stmt.cases {
            // Compare switch value to case value(s); OR multiple values together.
            for (i, val) in case.values.iter().enumerate() {
                instructions.push(BytecodeOp::LoadLocal(Name::from(&switch_var)));
                self.compile_expression(val, instructions);
                instructions.push(BytecodeOp::Eq);

                if i > 0 {
                    instructions.push(BytecodeOp::Or);
                }
            }

            // On match, jump to this case's body (patched below).
            dispatch_jumps.push(instructions.len());
            instructions.push(BytecodeOp::JumpIfTrue(0));
        }

        // No case matched -> jump to the default body (or end if none). Patched
        // once the default position is known.
        let no_match_jump = instructions.len();
        instructions.push(BytecodeOp::Jump(0));

        // --- Case bodies (sequential, fall-through) ---
        for (ci, case) in switch_stmt.cases.iter().enumerate() {
            let body_start = instructions.len();
            instructions[dispatch_jumps[ci]] = BytecodeOp::JumpIfTrue(body_start);
            // A stacked `case 1: case 2: body` label has no body of its own to count.
            self.cov_arm(false, case.body.is_empty(), "switch", &switch_stmt.location, "case", ci as u16, &case.location, Some(&switch_stmt.expression), instructions);
            self.compile_stmts(&case.body, instructions);
            // No implicit jump-to-end: fall through into the next case body.
        }

        // Default body is emitted last; the textually-last case falls through
        // into it when it lacks a `break`, matching Lucee.
        // With no `default`, the implicit "nothing matched" arm is only reached by
        // the no-match jump: the last case falling out of its body must skip it.
        let skip_implicit = switch_stmt.default_case.is_none() && self.cov_on();
        let skip_jump = if skip_implicit {
            instructions.push(BytecodeOp::Jump(0));
            Some(instructions.len() - 1)
        } else {
            None
        };
        let default_start = instructions.len();
        instructions[no_match_jump] = BytecodeOp::Jump(default_start);
        let default_arm = switch_stmt.cases.len() as u16;
        if let Some(default) = &switch_stmt.default_case {
            let loc = switch_stmt.default_location.unwrap_or(cfml_common::position::SourceLocation::SYNTHETIC);
            self.cov_arm(false, default.is_empty(), "switch", &switch_stmt.location, "default", default_arm, &loc, Some(&switch_stmt.expression), instructions);
            self.compile_stmts(default, instructions);
        } else {
            // No `default`: the arm "nothing matched" still exists.
            self.cov_arm(false, false, "switch", &switch_stmt.location, "default", default_arm, &cfml_common::position::SourceLocation::SYNTHETIC, Some(&switch_stmt.expression), instructions);
        }

        let end_pos = instructions.len();
        if let Some(j) = skip_jump {
            instructions[j] = BytecodeOp::Jump(end_pos);
        }

        // Patch break statements
        let (break_indices, _, _, _, _, _, _) = self.loop_stack.pop().unwrap();
        for idx in break_indices {
            instructions[idx] = BytecodeOp::Jump(end_pos);
        }
    }

    /// Run a finally body for an in-flight error, then re-raise it. Entered with
    /// the error on top of the operand stack. The error is parked in a function
    /// local rather than left on the stack or saved on the engine's save-stack:
    /// the finally body may `return` / `break` / `continue` out of the handler
    /// (which swallows the error on Lucee), and neither the extra operand-stack
    /// value (debug panic: "operand-stack discipline broken") nor a save-stack
    /// entry could be cleaned up on that path. A local goes away with the frame.
    fn emit_finally_then_rethrow(&mut self, try_stmt: &Try, finally_body: &[Statement], instructions: &mut Vec<BytecodeOp>) {
        self.finally_exc_counter += 1;
        let tmp = Name::from(format!("__cf_finally_exc_{}", self.finally_exc_counter));
        instructions.push(BytecodeOp::DeclareLocal(tmp.clone()));
        instructions.push(BytecodeOp::StoreLocal(tmp.clone()));
        self.cov_arm(try_stmt.generated, false, "try", &try_stmt.location, "finally", (try_stmt.catches.len() + 1) as u16, &try_stmt.finally_location.unwrap_or(cfml_common::position::SourceLocation::SYNTHETIC), None, instructions);
        self.compile_stmts(finally_body, instructions);
        // The finally body may have thrown-and-swallowed an error of its own and
        // so clobbered the engine's last exception; re-arm the in-flight one.
        instructions.push(BytecodeOp::SetLastExceptionFromLocal(tmp));
        instructions.push(BytecodeOp::Rethrow);
    }

    fn compile_try(&mut self, try_stmt: &Try, instructions: &mut Vec<BytecodeOp>) {
        // Special case: `try { body } finally { ... }` with NO catch clauses.
        // CFML (and the `lock {}` desugaring — `try { body } finally { unlock }`)
        // require the finally to run AND the exception to re-propagate. The
        // generic catch-handler shape below routes every exception to
        // catch_start, runs the finally, and then continues — which *swallows*
        // the exception (and leaves the thrown error on the operand stack).
        // Emit the finally on both the normal and exception paths, and re-raise
        // on the exception path.
        if try_stmt.catches.is_empty() {
            if let Some(ref finally_body) = try_stmt.finally_body {
                let try_start_idx = instructions.len();
                instructions.push(BytecodeOp::TryStart(0)); // placeholder -> exception handler

                // While compiling the body, a `return` must run this finally
                // inline before exiting (the runtime Return op won't).
                self.open_tries.push((self.finally_stack.len(), true));
                self.finally_stack.push(finally_body.clone());
                self.cov_arm(try_stmt.generated, false, "try", &try_stmt.location, "try", 0, &try_stmt.location, None, instructions);
                self.compile_stmts(&try_stmt.body, instructions);
                self.finally_stack.pop();
                self.open_tries.pop();
                instructions.push(BytecodeOp::TryEnd);

                // Normal-path finally, then jump over the exception handler.
                self.cov_arm(try_stmt.generated, false, "try", &try_stmt.location, "finally", (try_stmt.catches.len() + 1) as u16, &try_stmt.finally_location.unwrap_or(cfml_common::position::SourceLocation::SYNTHETIC), None, instructions);
                self.compile_stmts(finally_body, instructions);
                let jump_over_handler = instructions.len();
                instructions.push(BytecodeOp::Jump(0)); // -> end

                // Exception handler: the in-flight error is on the operand stack
                // (pushed by Throw/Rethrow). Run the finally, then re-raise.
                let handler_start = instructions.len();
                instructions[try_start_idx] = BytecodeOp::TryStart(handler_start);
                self.emit_finally_then_rethrow(try_stmt, finally_body, instructions);

                let end_pos = instructions.len();
                instructions[jump_over_handler] = BytecodeOp::Jump(end_pos);
                return;
            }
        }

        // TryStart points to catch handler
        let try_start_idx = instructions.len();
        instructions.push(BytecodeOp::TryStart(0)); // placeholder

        // Push the finally (if any) for the duration of the body AND catches, so
        // a `return` in either runs it inline (Return op won't) and a `rethrow`
        // in a catch runs it before propagating.
        let has_finally = try_stmt.finally_body.is_some();
        self.open_tries.push((self.finally_stack.len(), has_finally));
        if let Some(ref finally_body) = try_stmt.finally_body {
            self.finally_stack.push(finally_body.clone());
        }

        // Try body
        self.cov_arm(try_stmt.generated, false, "try", &try_stmt.location, "try", 0, &try_stmt.location, None, instructions);
        self.compile_stmts(&try_stmt.body, instructions);
        // The handler is consumed past this point: a catch body is not "inside" it.
        self.open_tries.pop();
        instructions.push(BytecodeOp::TryEnd);

        // Jump over catch blocks
        let jump_over_catch = instructions.len();
        instructions.push(BytecodeOp::Jump(0));

        // Catch handler. On entry the thrown exception value is on top of the
        // operand stack. Walk the catch clauses in source order, runtime-testing
        // each clause's declared type against the exception's `type`; the FIRST
        // matching clause runs and then jumps clear of the remaining clauses.
        // (Previously every clause body ran unconditionally and the declared
        // type was ignored entirely — both `catch (X)` and `catch (any)` fired.)
        let catch_start = instructions.len();
        instructions[try_start_idx] = BytecodeOp::TryStart(catch_start);

        let mut jumps_to_end = Vec::new();
        // `TryStart` placeholders of the handlers wrapped around the catch
        // bodies (only when there is a finally), patched to the handler below.
        let mut catch_body_handlers = Vec::new();
        for (catch_index, catch) in try_stmt.catches.iter().enumerate() {
            // `catch (e)` with no declared type behaves like `catch (any e)`.
            let catch_type = catch.var_type.clone().unwrap_or_else(|| "any".to_string());
            // Peek the exception (leaves it on the stack), push the match bool.
            instructions.push(BytecodeOp::CatchMatch(Name::from(catch_type)));
            let jump_if_no_match = instructions.len();
            instructions.push(BytecodeOp::JumpIfFalse(0)); // -> next clause's test
            // Matched: bind the exception to the catch variable (consumes it).
            // DeclareLocal first: the catch variable is FRAME-LOCAL on Lucee —
            // it must never fall into the classic-localmode unscoped-store
            // cascade and land in the component/tag `variables` scope (measured
            // on Lucee 7: `catch (any e)` inside a function leaves a same-named
            // `variables.e` untouched; RustCFML clobbered it — surfaced when
            // custom-tag frames gained a live `__variables` scope and a
            // harness `catch (any e)` started overwriting a test's `e`).
            instructions.push(BytecodeOp::DeclareLocal(Name::from(&catch.var_name)));
            instructions.push(BytecodeOp::StoreLocal(Name::from(&catch.var_name)));
            // An error thrown from a catch body still has to run the finally
            // (and, as for any error, the finally may swallow it with a
            // `return`). The TryEnd of the body's own try already ran, so
            // without a handler of its own the error would skip the finally.
            // The region is tracked in `open_tries` like a try body, so a
            // break/continue out of the catch body closes it.
            if has_finally {
                catch_body_handlers.push(instructions.len());
                instructions.push(BytecodeOp::TryStart(0)); // placeholder -> catch-body handler
                self.open_tries.push((self.finally_stack.len() - 1, true));
                self.catch_region_finally.push(self.finally_stack.len() - 1);
            }
            // GH #244: track the caught-exception variable so a `rethrow` in this
            // body re-raises THIS clause's exception even if a nested try/catch
            // clobbered `last_exception`.
            self.catch_var_stack.push(catch.var_name.clone());
            self.cov_arm(try_stmt.generated, false, "try", &try_stmt.location, "catch", (catch_index + 1) as u16, &catch.location, None, instructions);
            self.compile_stmts(&catch.body, instructions);
            self.catch_var_stack.pop();
            if has_finally {
                self.catch_region_finally.pop();
                self.open_tries.pop();
                instructions.push(BytecodeOp::TryEnd);
            }
            // Skip the remaining clauses and land on the shared finally/end.
            let j = instructions.len();
            instructions.push(BytecodeOp::Jump(0));
            jumps_to_end.push(j);
            // A non-match falls through to the next clause's test.
            let next = instructions.len();
            instructions[jump_if_no_match] = BytecodeOp::JumpIfFalse(next);
        }

        // A `return`/`rethrow` inside a catch BODY must run this try's finally
        // inline, so the pop happens only after the clause bodies are compiled.
        if has_finally {
            self.finally_stack.pop();
        }

        // No clause matched the thrown type: run this try's finally inline
        // (finally_stack already popped, so a return/rethrow in the finally
        // targets the ENCLOSING handler), then re-raise so an outer try sees it.
        if let Some(finally_body) = &try_stmt.finally_body {
            self.emit_finally_then_rethrow(try_stmt, finally_body, instructions);
            // The same, for an error thrown by a catch body.
            if !catch_body_handlers.is_empty() {
                let handler = instructions.len();
                for idx in catch_body_handlers {
                    instructions[idx] = BytecodeOp::TryStart(handler);
                }
                self.emit_finally_then_rethrow(try_stmt, finally_body, instructions);
            }
        } else {
            instructions.push(BytecodeOp::Pop);
            instructions.push(BytecodeOp::Rethrow);
        }

        let end_pos = instructions.len();
        instructions[jump_over_catch] = BytecodeOp::Jump(end_pos);
        for j in jumps_to_end {
            instructions[j] = BytecodeOp::Jump(end_pos);
        }

        // Finally (normal completion + caught path)
        if let Some(finally_body) = &try_stmt.finally_body {
            self.cov_arm(try_stmt.generated, false, "try", &try_stmt.location, "finally", (try_stmt.catches.len() + 1) as u16, &try_stmt.finally_location.unwrap_or(cfml_common::position::SourceLocation::SYNTHETIC), None, instructions);
            self.compile_stmts(finally_body, instructions);
        }
    }

    /// Compile a function declaration, emitting `DefineFunction` + `StoreLocal`
    /// so the function is bound in the current scope. Returns the function's
    /// process-stable `global_id` so a caller (e.g. compile_component) can
    /// re-emit `DefineFunction` to obtain a fresh reference WITHOUT a
    /// `LoadLocal(name)` round-trip — essential when the method name is a
    /// reserved scope word (`local`, `arguments`, …) where `LoadLocal` would
    /// load the scope itself rather than the just-defined function.
    fn compile_function_decl(&mut self, func: &Function, instructions: &mut Vec<BytecodeOp>) -> usize {
        // Compile the function body into a separate BytecodeFunction
        let mut func_instructions = self.take_instr_scratch();

        self.function_depth += 1;
        // GH #351: a declared function body owns a `local` scope.
        self.local_scope_depth += 1;

        // Save/restore the surrounding function's declared localMode so nested
        // closures inherit *this* function's mode rather than something further
        // up the stack.
        let declared_mode = metadata_declared_local_mode(&func.metadata);
        let prev_fn_local_mode = self.current_fn_local_mode;
        self.current_fn_local_mode = declared_mode.or(prev_fn_local_mode);

        // A nested function/closure is its own control-flow boundary: a `return`
        // in its body must run only ITS finallys (none yet), never the enclosing
        // function's, and a `break`/`continue` must not target an enclosing loop.
        // Save/clear both stacks for the body, then restore. Without this, a
        // closure defined inside `lock {}` / `try{}finally{}` would emit the
        // enclosing finally inline into the closure body (the WireBox
        // `produceMetadataUDF` regression).
        let saved_finally = std::mem::take(&mut self.finally_stack);
        let saved_open_tries = std::mem::take(&mut self.open_tries);
        let saved_catch_region_finally = std::mem::take(&mut self.catch_region_finally);
        let saved_loops = std::mem::take(&mut self.loop_stack);
        let saved_tag_pairs = std::mem::take(&mut self.tag_pair_stack);
        let saved_catch_vars = std::mem::take(&mut self.catch_var_stack);

        // Emit default parameter value preamble:
        // For each param the caller did NOT supply, evaluate its default and seed
        // both the local and the `arguments` key. Presence is tested against the
        // `arguments` scope (JumpIfArgPresent) rather than `LoadLocal + IsNull`:
        // the VM no longer pre-seeds an omitted param as Null, so a default that
        // references a same-named outer variable (`function f(x = x)`) resolves to
        // that outer variable instead of the param's own empty slot (GitHub #240).
        for (idx, param) in func.params.iter().enumerate() {
            if let Some(ref default_expr) = param.default {
                let jump_idx = func_instructions.len();
                func_instructions.push(BytecodeOp::JumpIfArgPresent(Name::from(&param.name), 0, idx as u32)); // placeholder
                // Evaluate the default
                self.compile_expression(default_expr, &mut func_instructions);
                // Bind the default as a supplied argument would be (`ApplyParamDefault`):
                // the param's local plus its `arguments` entry, WITHOUT reading the param
                // back by bare name (a param named after a scope, `function f( cookie =
                // "D" )`, would read the live scope — GH #312) and without naming
                // `arguments` (which would force the function onto the eager path).
                func_instructions.push(BytecodeOp::ApplyParamDefault(Name::from(&param.name), idx as u32));
                // A DEFAULT is type-checked exactly like a supplied argument
                // (Lucee: `function f( numeric n = "abc" )` throws on `f()`).
                // A supplied argument is checked by the VM at bind time, which
                // is why this only guards the default-applied branch — the op
                // sits INSIDE the JumpIfArgPresent-skipped region.
                if declared_type_is_checkable(param.param_type.as_deref()) {
                    func_instructions.push(BytecodeOp::ValidateParamType(idx));
                }
                func_instructions[jump_idx] =
                    BytecodeOp::JumpIfArgPresent(Name::from(&param.name), func_instructions.len(), idx as u32);
            }
        }

        self.compile_stmts(&func.body, &mut func_instructions);

        // Ensure function returns null if no explicit return
        func_instructions.push(BytecodeOp::Null);
        func_instructions.push(BytecodeOp::Return);

        self.function_depth -= 1;
        self.local_scope_depth -= 1;
        self.current_fn_local_mode = prev_fn_local_mode;
        self.finally_stack = saved_finally;
        self.open_tries = saved_open_tries;
        self.catch_region_finally = saved_catch_region_finally;
        self.loop_stack = saved_loops;
        self.tag_pair_stack = saved_tag_pairs;
        self.catch_var_stack = saved_catch_vars;

        let bc_func = BytecodeFunction {
            name: func.name.clone(),
            params: func.params.iter().map(|p| p.name.clone()).collect(),
            param_keys: Default::default(),
            name_shared: Default::default(),
            source_file_shared: Default::default(),
                    args_needed: Default::default(),
                    rebinds_param: Default::default(),
                    args_never_escapes: Default::default(),
                    local_may_escape: Default::default(),
                    params_marker: Default::default(),
                    cfc_body: Default::default(),
                    source_file_value: Default::default(),
            required_params: func.params.iter().map(|p| p.required).collect(),
            has_default: func.params.iter().map(|p| p.default.is_some()).collect(),
            instructions: self.finish_instr_scratch(func_instructions),
            source_file: self.source_file.clone(),
            global_id: next_global_fn_id(),
            declared_local_mode: declared_mode,
            param_types: func.params.iter().map(|p| p.param_type.clone()).collect(),
            // A return type reaches us two ways: as the prefix form
            // (`numeric function f()`, which the parser puts in `return_type`,
            // and which `<cffunction returntype=…>` also lowers to) or as a
            // post-paren attribute (`function f() returntype="numeric" {}`,
            // which lands in `metadata`). Only the first was carried, so the
            // attribute form was invisible to both getMetadata() and the §29
            // return-type check.
            return_type: func.return_type.clone().or_else(|| {
                func.metadata
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("returntype"))
                    .map(|(_, v)| v.clone())
            }),
            param_annotations: func.params.iter().map(|p| p.annotations.clone()).collect(),
            param_defaults: func.params.iter().map(cfml_compiler::param_metadata_default).collect(),
            is_component_method: self.in_component_method,
            access: match func.access {
                AccessModifier::Private => cfml_common::dynamic::CfmlAccess::Private,
                AccessModifier::Package => cfml_common::dynamic::CfmlAccess::Package,
                AccessModifier::Remote => cfml_common::dynamic::CfmlAccess::Remote,
                AccessModifier::Public => cfml_common::dynamic::CfmlAccess::Public,
            },
            // `returntype` is dropped from the free-form attribute list because it
            // is now carried in `return_type` above, and the flat attribute keys
            // land in getMetadata() alongside the canonical `returnType` — one
            // declaration must not surface as two keys.
            metadata: func
                .metadata
                .iter()
                .filter(|(k, _)| !k.eq_ignore_ascii_case("returntype"))
                .cloned()
                .collect(),
            is_generated_accessor: false,
            output_suppressed: false,
            is_template_frame: false,
            chain_tier: 0,
            slot_names: Vec::new(),
        };

        let global_id = bc_func.global_id as usize;
        self.push_function(bc_func);

        // Define the function in current scope. The op carries the function's
        // process-stable global_id, resolved by the VM through its registry.
        instructions.push(BytecodeOp::DefineFunction(global_id));
        instructions.push(BytecodeOp::StoreLocal(Name::from(&func.name)));
        global_id
    }

    fn compile_interface(&mut self, interface: &Interface, instructions: &mut Vec<BytecodeOp>) {
        let mut prop_count = 0;

        // __is_interface marker
        instructions.push(BytecodeOp::str("__is_interface".to_string()));
        instructions.push(BytecodeOp::True);
        prop_count += 1;

        // __name
        instructions.push(BytecodeOp::str("__name".to_string()));
        instructions.push(BytecodeOp::str(interface.name.clone()));
        prop_count += 1;

        // __extends array (interfaces can extend multiple parents)
        if !interface.extends.is_empty() {
            instructions.push(BytecodeOp::str("__extends".to_string()));
            for parent in &interface.extends {
                instructions.push(BytecodeOp::str(parent.clone()));
            }
            instructions.push(BytecodeOp::BuildArray(interface.extends.len()));
            prop_count += 1;
        }

        // __methods struct: each entry mirrors the component `functions`
        // metadata shape ({ name, access, returntype, parameters:[{name, type,
        // required, ...annotations}] }) so getComponentMetadata(iface).functions
        // can surface an interface's declared signatures (issue #205 — MockBox
        // createStub(implements=) reads these to generate stub methods).
        // `parameters` is ALWAYS emitted (MockBox iterates it unconditionally).
        // resolve_interface_methods only reads the keys of this struct, so the
        // richer values are safe.
        if !interface.functions.is_empty() {
            instructions.push(BytecodeOp::str("__methods".to_string()));
            for func in &interface.functions {
                let method_key = func.name.to_lowercase();
                instructions.push(BytecodeOp::str(method_key));

                let mut method_prop_count = 0;

                // name
                instructions.push(BytecodeOp::str("name".to_string()));
                instructions.push(BytecodeOp::str(func.name.clone()));
                method_prop_count += 1;

                // access
                let access_str = match func.access {
                    AccessModifier::Public => "public",
                    AccessModifier::Private => "private",
                    AccessModifier::Package => "package",
                    AccessModifier::Remote => "remote",
                };
                instructions.push(BytecodeOp::str("access".to_string()));
                instructions.push(BytecodeOp::str(access_str.to_string()));
                method_prop_count += 1;

                // returntype (default "any", matching Lucee/ACF)
                instructions.push(BytecodeOp::str("returntype".to_string()));
                instructions.push(BytecodeOp::str(
                    // The attribute form (`function f() returntype="string";`)
                    // lands in `metadata`, not `return_type`; reading only the
                    // prefix form made the interface demand `any` and reject a
                    // correct `string function f()` implementation.
                    func.return_type
                        .clone()
                        .or_else(|| {
                            func.metadata
                                .iter()
                                .find(|(k, _)| k.eq_ignore_ascii_case("returntype"))
                                .map(|(_, v)| v.clone())
                        })
                        .unwrap_or_else(|| "any".to_string()),
                ));
                method_prop_count += 1;

                // parameters: full param structs, always present
                instructions.push(BytecodeOp::str("parameters".to_string()));
                for param in &func.params {
                    let mut param_prop_count = 0;

                    instructions.push(BytecodeOp::str("name".to_string()));
                    instructions.push(BytecodeOp::str(param.name.clone()));
                    param_prop_count += 1;

                    if let Some(ref t) = param.param_type {
                        instructions.push(BytecodeOp::str("type".to_string()));
                        instructions.push(BytecodeOp::str(t.clone()));
                        param_prop_count += 1;
                    }

                    instructions.push(BytecodeOp::str("required".to_string()));
                    instructions.push(if param.required {
                        BytecodeOp::True
                    } else {
                        BytecodeOp::False
                    });
                    param_prop_count += 1;

                    // Javadoc-style param annotations (e.g. WireBox @x.inject)
                    for (k, v) in &param.annotations {
                        instructions.push(BytecodeOp::str(k.clone()));
                        instructions.push(BytecodeOp::str(v.clone()));
                        param_prop_count += 1;
                    }

                    instructions.push(BytecodeOp::BuildStruct(param_prop_count));
                }
                instructions.push(BytecodeOp::BuildArray(func.params.len()));
                method_prop_count += 1;

                instructions.push(BytecodeOp::BuildStruct(method_prop_count));
            }
            instructions.push(BytecodeOp::BuildStruct(interface.functions.len()));
            prop_count += 1;
        }

        // __metadata
        if !interface.metadata.is_empty() {
            instructions.push(BytecodeOp::str("__metadata".to_string()));
            for (k, v) in &interface.metadata {
                instructions.push(BytecodeOp::str(k.clone()));
                instructions.push(BytecodeOp::str(v.clone()));
            }
            instructions.push(BytecodeOp::BuildStruct(interface.metadata.len()));
            prop_count += 1;
        }

        // Build the interface struct
        instructions.push(BytecodeOp::BuildStruct(prop_count));

        // Store in local and global scope (same as component)
        instructions.push(BytecodeOp::StoreLocal(Name::from(&interface.name)));
        instructions.push(BytecodeOp::LoadLocal(Name::from(&interface.name)));
        instructions.push(BytecodeOp::StoreGlobal(Name::from(&interface.name)));
    }

    fn compile_component(&mut self, component: &Component, instructions: &mut Vec<BytecodeOp>) {
        // Tag-syntax components turn the whitespace between their tags into
        // `__writeText("…")` statements in the pseudo-constructor. Under
        // `output="false"` that text is discarded at runtime anyway, but the
        // statements still ran on every construction and — worse — made the
        // body look non-declarative, so the class never took the prototype path
        // (ColdBox's tag-based Mapping: 33 KB / 35 µs per instance instead of
        // ~0.6 KB / 1 µs). Drop them here.
        let silent = component_output_disabled(component);
        let body: Vec<&Statement> = component
            .body
            .iter()
            .filter(|st| !(silent && is_literal_text_output(st)))
            .collect();
        // Build the component as a struct containing:
        // 1. Metadata keys (__name, __extends, __implements, __metadata)
        // 2. __variables scope with property defaults
        // 3. Compiled methods as function references
        let mut prop_count = 0;

        // Add __name metadata
        instructions.push(BytecodeOp::str("__name".to_string()));
        instructions.push(BytecodeOp::str(component.name.clone()));
        prop_count += 1;

        // Add __extends if component extends another
        if let Some(ref ext) = component.extends {
            instructions.push(BytecodeOp::str("__extends".to_string()));
            instructions.push(BytecodeOp::str(ext.clone()));
            prop_count += 1;
        }

        // Add __implements if component implements interfaces
        if !component.implements.is_empty() {
            instructions.push(BytecodeOp::str("__implements".to_string()));
            for iface_name in &component.implements {
                instructions.push(BytecodeOp::str(iface_name.clone()));
            }
            instructions.push(BytecodeOp::BuildArray(component.implements.len()));
            prop_count += 1;
        }

        // Add __metadata sub-struct if component has metadata attributes
        if !component.metadata.is_empty() {
            instructions.push(BytecodeOp::str("__metadata".to_string()));
            for (k, v) in &component.metadata {
                instructions.push(BytecodeOp::str(k.clone()));
                instructions.push(BytecodeOp::str(v.clone()));
            }
            instructions.push(BytecodeOp::BuildStruct(component.metadata.len()));
            prop_count += 1;
        }

        // Add __variables scope for component properties (needed for accessors)
        // Include property defaults here
        if component.accessors || !component.properties.is_empty() {
            instructions.push(BytecodeOp::str("__variables".to_string()));
            // Build __variables struct with property defaults. Only properties
            // that declare a `default` are seeded here — an unset property is
            // NOT a key in the variables scope until assigned (Lucee/ACF: a
            // declared-but-unset `property name="x"` makes `structKeyExists(
            // variables,"x")` false, and getters return null via the
            // missing-key fallback). Seeding them as Null instead put a
            // null-valued key into the scope, which then leaked through
            // `variables.filter(...)`/structEach as an undefined closure arg —
            // ColdBox RequestContext.getMemento crashed on it.
            let mut vars_count = 0;
            for prop in &component.properties {
                if let Some(default) = &prop.default {
                    instructions.push(BytecodeOp::str(prop.name.clone()));
                    self.compile_expression(default, instructions);
                    vars_count += 1;
                }
            }
            instructions.push(BytecodeOp::BuildStruct(vars_count));
            prop_count += 1;
        }

        // Runtime marker for the implicit accessor constructor: a component with
        // `accessors=true` and no explicit init() maps NAMED constructor args (and
        // an argumentCollection spread) onto its declared properties (Lucee/ACF
        // parity). `__`-prefixed keys are filtered out of all struct iteration /
        // serialization, so this never leaks into user-visible output.
        if component.accessors {
            instructions.push(BytecodeOp::str("__accessors".to_string()));
            instructions.push(BytecodeOp::True);
            prop_count += 1;
        }

        // A pseudo-constructor `include` whose path is not a literal can resolve
        // to a DIFFERENT template per instance, and one under control flow can
        // run for one instance and not another — either way the methods it
        // declares are not class-invariant. Mark the class: the VM then keeps
        // each instance's methods inline instead of sharing one per-class
        // method table built by the first construction, which gave every later
        // instance the first construction's functions (GH #481).
        if include_set_varies(body.iter().copied()) {
            instructions.push(BytecodeOp::str(
                "__dyn_include".to_string(),
            ));
            instructions.push(BytecodeOp::True);
            prop_count += 1;
        }

        // Declaration-only body: every pseudo-constructor statement is a plain
        // literal assignment to `variables.x` / `this.x` / a bare name, and every
        // property default is a literal. Executing such a body yields the same
        // per-instance data every time, so the VM may build later instances by
        // copying the first one instead of running the body again (see
        // `ctor_prototype_lookup`). Anything else — a statement, a default that
        // calls or reads something — keeps the marker off.
        // (Under coverage a counted `property` hit runs in the body on every
        // construction, so such a body is not declaration-only.)
        let declarative = !self.cov_counts_properties(component)
            && body.iter().all(|st| is_literal_scope_assignment(st))
            && component
                .properties
                .iter()
                .all(|p| p.default.as_ref().is_none_or(is_literal_expression));
        if declarative {
            instructions.push(BytecodeOp::str("__declarative".to_string()));
            instructions.push(BytecodeOp::True);
            prop_count += 1;
        }

        // Build the base struct
        instructions.push(BytecodeOp::BuildStruct(prop_count));

        // Store as a component template in local scope first
        instructions.push(BytecodeOp::StoreLocal(Name::from(&component.name)));

        // Generate accessor methods if accessors="true". They are attached with
        // the declared methods by the class's single `DefineComponentMethods`
        // op (ahead of them, which keeps the old key order), so they live in
        // the per-class method table like any method. They used to be built
        // with a `DefineFunction` + `SetProperty` pair EACH, re-run by the
        // pseudo-constructor on every instance (+~1.3 us per `new` for three
        // properties; Lucee +0.6). A method the class declares itself wins, as
        // on Lucee, so its generated twin is not emitted at all.
        let user_defines = |n: &str| component.functions.iter().any(|f| f.name.eq_ignore_ascii_case(n));
        let mut accessor_gids: Vec<usize> = Vec::new();
        if component.accessors {
            for prop in &component.properties {
                // Generate getter: getPropertyName()
                let getter_name = format!("get{}", capitalize_first(&prop.name));
                // Read the property backing field from the VARIABLES scope, not
                // `this`. The property value lives in __variables (defaults +
                // setter writes + `variables.prop = ...` assignments all land
                // there). Reading `this.prop` works only by GetProperty's
                // fallback-to-__variables, which BREAKS when a same-named public
                // method occupies the top-level `this.prop` key (e.g. a CFC with
                // both `property name="foo"` and a method `foo()`): the function
                // shadows the property and getFoo() reads back the method instead
                // of the value. Lucee/ACF getters read the variables backing, so
                // this both fixes the collision and matches the reference engines.
                let getter_func = BytecodeFunction {
                    name: getter_name.clone(),
                    params: Vec::new(),
                    param_keys: Default::default(),
                    name_shared: Default::default(),
                    source_file_shared: Default::default(),
                    args_needed: Default::default(),
                    rebinds_param: Default::default(),
                    args_never_escapes: Default::default(),
                    local_may_escape: Default::default(),
                    params_marker: Default::default(),
                    cfc_body: Default::default(),
                    source_file_value: Default::default(),
                    required_params: Vec::new(),
                    has_default: Vec::new(),
                    instructions: vec![
                        BytecodeOp::LoadLocal(Name::intern("variables")),
                        BytecodeOp::TryGetProperty(Name::from(&prop.name)),
                        BytecodeOp::Return,
                    ],
                    source_file: self.source_file.clone(),
                    global_id: next_global_fn_id(),
                    declared_local_mode: None,
                    param_types: Vec::new(),
                    return_type: prop.prop_type.clone(),
                    param_annotations: Vec::new(),
                    param_defaults: Vec::new(),
                    is_component_method: true,
                    access: cfml_common::dynamic::CfmlAccess::Public,
                    metadata: Vec::new(),
                    // Declared for metadata, NOT enforced — see the field docs.
                    is_generated_accessor: true,
                    output_suppressed: false,
                    is_template_frame: false,
            chain_tier: 0,
            slot_names: Vec::new(),
                };
                if !user_defines(&getter_name) {
                    self.push_function(getter_func);
                    accessor_gids.push(self.program.functions.last().unwrap().global_id as usize);
                }

                // Generate setter: setPropertyName(value)
                //
                // It writes ONLY the `variables` backing the generated getter reads:
                // Lucee keeps an accessor property private, so `o.color` throws even
                // after `o.setColor("red")` (GH #452). The setter used to copy the
                // value onto `this` as well and mark the copy private, which hid it
                // from introspection but left the external read answering it.
                // This is also what keeps a same-named method `x()` callable when a
                // CFC declares `property name="x"` too.
                let setter_name = format!("set{}", capitalize_first(&prop.name));
                let setter_instructions = vec![
                    // this.__variables.name = value
                    BytecodeOp::LoadLocal(Name::intern("this")),
                    BytecodeOp::TryGetProperty(Name::intern("__variables")),
                    BytecodeOp::LoadLocal(Name::from(&prop.name)),
                    BytecodeOp::SetProperty(Name::from(&prop.name)),
                    BytecodeOp::StoreLocal(Name::intern("__variables")),
                    // Return this
                    BytecodeOp::LoadLocal(Name::intern("this")),
                    BytecodeOp::Return,
                ];
                let setter_func = BytecodeFunction {
                    name: setter_name.clone(),
                    params: vec![prop.name.clone()],
                    param_keys: Default::default(),
                    name_shared: Default::default(),
                    source_file_shared: Default::default(),
                    args_needed: Default::default(),
                    rebinds_param: Default::default(),
                    args_never_escapes: Default::default(),
                    local_may_escape: Default::default(),
                    params_marker: Default::default(),
                    cfc_body: Default::default(),
                    source_file_value: Default::default(),
                    required_params: vec![true],
                    has_default: vec![false],
                    instructions: setter_instructions,
                    source_file: self.source_file.clone(),
                    global_id: next_global_fn_id(),
                    declared_local_mode: None,
                    param_types: vec![None],
                    // Lucee declares a generated setter `void`, which is what lets
                    // one satisfy `abstract void function setX(required any x)`.
                    // (It still returns `this` at runtime for chaining.)
                    return_type: Some("void".to_string()),
                    param_annotations: vec![Vec::new()],
                    param_defaults: vec![None],
                    is_component_method: true,
                    access: cfml_common::dynamic::CfmlAccess::Public,
                    metadata: Vec::new(),
                    // Declared for metadata, NOT enforced. Doubly so here: at
                    // codegen time an unnamed `component {}` is still called
                    // "Anonymous" (the real class name is stamped at runtime),
                    // so this declaration names a type the returned `this` could
                    // never satisfy.
                    is_generated_accessor: true,
                    output_suppressed: false,
                    is_template_frame: false,
            chain_tier: 0,
            slot_names: Vec::new(),
                };
                if !user_defines(&setter_name) {
                    self.push_function(setter_func);
                    accessor_gids.push(self.program.functions.last().unwrap().global_id as usize);
                }
            }
        }

        // Now store as a component template in global scope (with accessors included)
        instructions.push(BytecodeOp::LoadLocal(Name::from(&component.name)));
        instructions.push(BytecodeOp::StoreGlobal(Name::from(&component.name)));

        // Compile component methods and add them to the component struct.
        // Set in_component_method so the resulting BytecodeFunction is flagged
        // as a method — the VM's DefineFunction guard against builtin-name
        // collisions skips methods (Lucee allows `obj.canonicalize()` etc.).
        let prev_in_method = self.in_component_method;
        self.in_component_method = true;
        // Compile each method body (registering it in the program), but discard
        // the `DefineFunction` + `StoreLocal(name)` pair `compile_function_decl`
        // emits for a page-level declaration: one `DefineComponentMethods` op
        // below attaches the whole class in a single dispatch (see the variant's
        // doc). Going through the holder LOCAL — never `LoadLocal(func.name)` —
        // also keeps a method named after a scope word (`function local(){}`)
        // from loading the scope instead.
        let mut gids: Vec<usize> = accessor_gids;
        gids.reserve(component.functions.len());
        for func in &component.functions {
            let mut scratch: Vec<BytecodeOp> = Vec::new();
            gids.push(self.compile_function_decl(func, &mut scratch));
        }
        self.in_component_method = prev_in_method;
        if !gids.is_empty() {
            instructions.push(BytecodeOp::DefineComponentMethods(Box::new(ComponentMethods {
                holder: Name::from(&component.name),
                gids,
            })));
        }

        // Emit per-function metadata as __funcmeta_<name> keys
        for func in &component.functions {
            if !func.metadata.is_empty() {
                let meta_key = format!("__funcmeta_{}", func.name);
                for (k, v) in &func.metadata {
                    instructions.push(BytecodeOp::str(k.clone()));
                    instructions.push(BytecodeOp::str(v.clone()));
                }
                instructions.push(BytecodeOp::BuildStruct(func.metadata.len()));
                instructions.push(BytecodeOp::LoadLocal(Name::from(&component.name)));
                instructions.push(BytecodeOp::Swap);
                instructions.push(BytecodeOp::SetProperty(Name::from(meta_key)));
                instructions.push(BytecodeOp::StoreLocal(Name::from(&component.name)));
            }
        }

        // Emit __properties array listing property metadata structs
        if !component.properties.is_empty() {
            let prop_count = component.properties.len();
            for prop in &component.properties {
                // Each property is a struct with name, type, required, and any custom attributes
                let mut attr_count = 1; // always have "name"
                instructions.push(BytecodeOp::str("name".to_string()));
                instructions.push(BytecodeOp::str(prop.name.clone()));
                // `type` ALWAYS appears in property metadata — Lucee/ACF default an
                // undeclared property's type to "any" (verified: getMetaData shows
                // `type=any`). Preside's PresideObjectReader reads `prop.type`
                // directly (`if ( prop.type == "any" )`), which threw
                // "Variable 'type' is undefined" (post-v0.408) when the key was
                // absent. Skip only if a custom `type` attribute already provides it.
                let has_type_attr = prop
                    .attributes
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("type"));
                if let Some(ref pt) = prop.prop_type {
                    instructions.push(BytecodeOp::str("type".to_string()));
                    instructions.push(BytecodeOp::str(pt.clone()));
                    attr_count += 1;
                } else if !has_type_attr {
                    instructions.push(BytecodeOp::str("type".to_string()));
                    instructions.push(BytecodeOp::str("any".to_string()));
                    attr_count += 1;
                }
                if prop.required {
                    instructions.push(BytecodeOp::str("required".to_string()));
                    instructions.push(BytecodeOp::True);
                    attr_count += 1;
                }
                // `default="…"` must surface in getMetadata().properties (Lucee
                // keeps it) — frameworks read it to auto-populate unprovided fields
                // (e.g. Preside insertData defaults). The default is parsed as an
                // expression; for the literal forms used in practice
                // (`default="property_a default"`, `"cfml:Now()"`,
                // `"method:CalculatePropC"`) compiling it yields exactly the source
                // string Lucee stores. This mirrors the accessor-default emission
                // above, so it is no riskier to evaluate here.
                if let Some(ref default_expr) = prop.default {
                    instructions.push(BytecodeOp::str("default".to_string()));
                    self.compile_expression(default_expr, instructions);
                    attr_count += 1;
                }
                // Custom attributes (inject, hint, etc.)
                for (key, val) in &prop.attributes {
                    instructions.push(BytecodeOp::str(key.clone()));
                    instructions.push(BytecodeOp::str(val.clone()));
                    attr_count += 1;
                }
                instructions.push(BytecodeOp::BuildStruct(attr_count));
            }
            instructions.push(BytecodeOp::BuildArray(prop_count));
            instructions.push(BytecodeOp::LoadLocal(Name::from(&component.name)));
            instructions.push(BytecodeOp::Swap);
            instructions.push(BytecodeOp::SetProperty(Name::intern("__properties")));
            instructions.push(BytecodeOp::StoreLocal(Name::from(&component.name)));
        }

        // Update global copy after methods and metadata are added
        if !component.functions.is_empty() || !component.metadata.is_empty() || !component.properties.is_empty() {
            instructions.push(BytecodeOp::LoadLocal(Name::from(&component.name)));
            instructions.push(BytecodeOp::StoreGlobal(Name::from(&component.name)));
        }

        // Compile component body statements (e.g., this.name = "xxx", this.mappings = {...})
        // These execute as init code that modifies the component struct via `this`
        // Coverage: a `property` declaration is a statement of the pseudo-constructor
        // (Lucee logs it there, once per instance, in source order with the
        // statements around it), though here it is metadata read when the class
        // loads. Its hit is emitted in that pseudo-constructor, at its place among
        // the body statements. Nothing when coverage is off.
        let mut cov_props = self.cov_property_queue(component);
        if !body.is_empty() || !cov_props.is_empty() {
            // Bind `this` to the component struct so `this.xxx = val` works
            instructions.push(BytecodeOp::LoadLocal(Name::from(&component.name)));
            instructions.push(BytecodeOp::StoreLocal(Name::intern("this")));

            let prev_in_body = std::mem::replace(&mut self.in_component_body, true);
            for stmt in &body {
                self.cov_properties_before(&mut cov_props, stmt, instructions);
                self.compile_statement(stmt, instructions);
            }
            self.cov_properties_rest(cov_props, instructions);
            self.in_component_body = prev_in_body;

            // Copy modified `this` back to component name and global
            instructions.push(BytecodeOp::LoadLocal(Name::intern("this")));
            instructions.push(BytecodeOp::StoreLocal(Name::from(&component.name)));
            instructions.push(BytecodeOp::LoadLocal(Name::from(&component.name)));
            instructions.push(BytecodeOp::StoreGlobal(Name::from(&component.name)));
        }

        // Compile the `static { ... }` initialization block into a standalone
        // `__cfc_static_init__` function. The VM runs it once per component type
        // (resolve_component_template), captures its locals, and freezes them into
        // the shared `static` scope. Compiling at function depth so unscoped
        // assignments inside the block (e.g. `GREETING = "x"`) lower to StoreLocal
        // (a static-scope member, captured on return) rather than page globals,
        // and `static.X` routes through the reserved-scope chain.
        if !component.static_body.is_empty() {
            let mut static_instrs = Vec::new();
            let prev_depth = self.function_depth;
            self.function_depth += 1;
            // Counted like any other statements (Lucee's agent logs a `static { }` block: one hit
            // per class initialisation, which is when the VM runs this function).
            // The block runs inside a catch-all that parks a thrown error in the
            // reserved local `__static_error` and then returns NORMALLY. The VM
            // needs the frame's locals even when the block throws — Lucee keeps
            // what the block assigned before the throw (measured: a later
            // `static` read still sees them) — and an error exit hands nothing
            // back. The VM re-raises the parked error once the partial scope is
            // registered (`resolve_component_template`). Raw ops, not a `Try`
            // node, so no statement-level hook (coverage line counting) sees it.
            let try_start = static_instrs.len();
            static_instrs.push(BytecodeOp::TryStart(0));
            self.compile_stmts(&component.static_body, &mut static_instrs);
            static_instrs.push(BytecodeOp::TryEnd);
            let jump_over = static_instrs.len();
            static_instrs.push(BytecodeOp::Jump(0));
            static_instrs[try_start] = BytecodeOp::TryStart(static_instrs.len());
            static_instrs.push(BytecodeOp::StoreLocal(Name::intern(cfml_common::component::STATIC_INIT_ERROR_KEY)));
            static_instrs[jump_over] = BytecodeOp::Jump(static_instrs.len());
            self.function_depth = prev_depth;
            static_instrs.push(BytecodeOp::Null);
            static_instrs.push(BytecodeOp::Return);
            let static_func = BytecodeFunction {
                name: "__cfc_static_init__".to_string(),
                params: Vec::new(),
                param_keys: Default::default(),
                name_shared: Default::default(),
                source_file_shared: Default::default(),
                    args_needed: Default::default(),
                    rebinds_param: Default::default(),
                    args_never_escapes: Default::default(),
                    local_may_escape: Default::default(),
                    params_marker: Default::default(),
                    cfc_body: Default::default(),
                    source_file_value: Default::default(),
                required_params: Vec::new(),
                has_default: Vec::new(),
                instructions: static_instrs,
                source_file: self.source_file.clone(),
                global_id: next_global_fn_id(),
                declared_local_mode: None,
                param_types: Vec::new(),
                return_type: None,
                param_annotations: Vec::new(),
                param_defaults: Vec::new(),
                is_component_method: true,
                access: cfml_common::dynamic::CfmlAccess::Public,
                metadata: Vec::new(),
                is_generated_accessor: false,
                output_suppressed: false,
                is_template_frame: false,
            chain_tier: 0,
            slot_names: Vec::new(),
            };
            self.push_function(static_func);
        }
    }

    /// Compile constructor arguments for a `new X(...)` expression (the class
    /// name has already been pushed). Emits `NewObjectNamed` when any argument
    /// is named so init() binds by name; otherwise the positional `NewObject`.
    fn compile_new_args(&mut self, args: &[Expression], instructions: &mut Vec<BytecodeOp>) {
        let has_named = args
            .iter()
            .any(|a| matches!(a, Expression::NamedArgument(_)));
        if has_named {
            let mut names = Vec::with_capacity(args.len());
            for arg in args {
                if let Expression::NamedArgument(named) = arg {
                    names.push(named.name.clone());
                    self.compile_expression(&named.value, instructions);
                } else {
                    // Positional arg mixed with named — empty name (mirrors CallNamed).
                    names.push(String::new());
                    self.compile_expression(arg, instructions);
                }
            }
            instructions.push(BytecodeOp::NewObjectNamed(Box::new(names), args.len()));
        } else {
            for arg in args {
                self.compile_expression(arg, instructions);
            }
            instructions.push(BytecodeOp::NewObject(args.len()));
        }
    }

    /// The opcode for a plain (non-assignment, non-short-circuit) binary
    /// operator.
    fn binary_opcode(operator: BinaryOpType) -> BytecodeOp {
        match operator {
            BinaryOpType::Add => BytecodeOp::Add,
            BinaryOpType::Sub => BytecodeOp::Sub,
            BinaryOpType::Mul => BytecodeOp::Mul,
            BinaryOpType::Div => BytecodeOp::Div,
            BinaryOpType::Mod => BytecodeOp::Mod,
            BinaryOpType::Pow => BytecodeOp::Pow,
            BinaryOpType::IntDiv => BytecodeOp::IntDiv,
            BinaryOpType::Concat => BytecodeOp::Concat,
            BinaryOpType::Equal => BytecodeOp::Eq,
            BinaryOpType::NotEqual => BytecodeOp::Neq,
            BinaryOpType::StrictEqual => BytecodeOp::StrictEq,
            BinaryOpType::StrictNotEqual => BytecodeOp::StrictNeq,
            BinaryOpType::Less => BytecodeOp::Lt,
            BinaryOpType::LessEqual => BytecodeOp::Lte,
            BinaryOpType::Greater => BytecodeOp::Gt,
            BinaryOpType::GreaterEqual => BytecodeOp::Gte,
            BinaryOpType::And | BinaryOpType::Or => unreachable!(), // short-circuit path
            BinaryOpType::Xor => BytecodeOp::Xor,
            BinaryOpType::Contains => BytecodeOp::Contains,
            BinaryOpType::DoesNotContain => BytecodeOp::DoesNotContain,
            BinaryOpType::Eqv => BytecodeOp::Eqv,
            BinaryOpType::Imp => BytecodeOp::Imp,
            BinaryOpType::Assign => BytecodeOp::Null, // Should not reach here
        }
    }

    fn compile_expression(&mut self, expr: &Expression, instructions: &mut Vec<BytecodeOp>) {
        self.compile_expression_inner(expr, instructions);
        // An output capture is open from its start call to its end call: track it
        // so a `break`/`continue` out of the body can abandon it.
        if let Expression::FunctionCall(call) = expr {
            match Self::capture_call(call) {
                Some(true) => self.tag_pair_stack.push(TagPair::Capture {
                    finally_depth: self.finally_stack.len(),
                    try_depth: self.open_tries.len(),
                    // A literal `true` argument (the second, after the tag key that
                    // getBaseTagList reads) marks a kept capture: see
                    // `TagPair::Capture::keep`.
                    keep: call
                        .arguments
                        .iter()
                        .any(|a| {
                            matches!(a, Expression::Literal(Literal { value: LiteralValue::Bool(true), .. }))
                        })
                        .then_some(call.location),
                }),
                Some(false) => {
                    if matches!(self.tag_pair_stack.last(), Some(TagPair::Capture { .. })) {
                        self.tag_pair_stack.pop();
                    }
                }
                None => {}
            }
        }
    }

    fn compile_expression_inner(&mut self, expr: &Expression, instructions: &mut Vec<BytecodeOp>) {
        match expr {
            Expression::Literal(lit) => match &lit.value {
                LiteralValue::Null => instructions.push(BytecodeOp::Null),
                LiteralValue::Bool(true) => instructions.push(BytecodeOp::True),
                LiteralValue::Bool(false) => instructions.push(BytecodeOp::False),
                LiteralValue::Int(i) => instructions.push(BytecodeOp::Integer(*i)),
                LiteralValue::Double(d) => instructions.push(BytecodeOp::Double(*d)),
                LiteralValue::String(s) => instructions.push(BytecodeOp::str(s.clone())),
            },
            Expression::Identifier(id) => {
                instructions.push(BytecodeOp::LoadLocal(Name::from(&id.name)));
            }
            Expression::BinaryOp(binop) => {
                if binop.operator == BinaryOpType::Assign {
                    // Does THIS assignment need to leave its value on the stack?
                    // True only when it is in value position (the RHS of an
                    // enclosing assignment). Captured-and-reset here so the
                    // recursive RHS compile below starts from a clean slate.
                    let want_value = !std::mem::take(&mut self.discard_assign_value);

                    // The target runs before the value, as on Lucee (this is
                    // the form a script `a[i] = v` takes).
                    let once = self.assign_target_once(binop, instructions);
                    let binop = once.as_ref().unwrap_or(binop);

                    // Dynamic/quoted-string LHS: `"variables.x" = v` (literal) or
                    // `"#scope#.#prop#" = v` (interpolated). CFML treats a
                    // string-valued lvalue as a runtime scope path. Push
                    // [pathString, value] and resolve the target at runtime.
                    // SetDynamicVar already pushes the value back, so this path
                    // satisfies `want_value` either way.
                    if matches!(
                        &*binop.left,
                        Expression::Literal(Literal { value: LiteralValue::String(_), .. })
                            | Expression::StringInterpolation(_)
                    ) {
                        self.compile_expression(&binop.left, instructions);
                        self.compile_expression(&binop.right, instructions);
                        instructions.push(BytecodeOp::SetDynamicVar);
                        return;
                    }

                    self.compile_expression(&binop.right, instructions);

                    // CFML null-assignment semantics: `x = voidFn()` (a Null RHS)
                    // must DELETE the target, not materialize a null-valued key.
                    // Guard the value-CONSUMING store paths with JumpIfNotNull
                    // (peeks, doesn't pop): a non-null RHS jumps straight to the
                    // store; a Null falls through to Pop + UnsetPath, leaving the
                    // stack empty like the store branch. Scope-rooted-nested
                    // targets aren't guarded here — they store via SetDynamicVar,
                    // whose store_runtime_path already deletes on Null. Only a
                    // possibly-null RHS pays for the guard.
                    let mut unset_end_jump = None;
                    if Self::expr_may_be_null(&binop.right) {
                        if let Some(path) = Self::expr_assign_unset_path(&binop.left) {
                            instructions.push(BytecodeOp::JumpIfNotNull(0)); // -> store (patched)
                            let guard_idx = instructions.len() - 1;
                            instructions.push(BytecodeOp::Pop); // drop the Null
                            instructions.push(BytecodeOp::UnsetPath(std::sync::Arc::new(path)));
                            if want_value {
                                instructions.push(BytecodeOp::Null);
                            }
                            instructions.push(BytecodeOp::Jump(0)); // -> end (patched)
                            unset_end_jump = Some(instructions.len() - 1);
                            instructions[guard_idx] = BytecodeOp::JumpIfNotNull(instructions.len());
                        }
                    }

                    // This is assignment in EXPRESSION position (e.g. the RHS of
                    // a chained assignment `a = b = expr`, or an assignment used
                    // as a value). Such an expression must LEAVE its assigned
                    // value on the stack for the enclosing context. The
                    // value-consuming store ops below (StoreLocal/
                    // StoreLocalProperty) would otherwise leave nothing, so the
                    // outer assignment got no value (Preside Config.cfc:
                    // `settings.x = application.x = expr` left `settings.x`
                    // unset). A `Dup` before each consuming store keeps one copy.
                    // (The SetDynamicVar paths above already push the value back,
                    // so they are intentionally left untouched.)
                    match &*binop.left {
                        Expression::Identifier(ident) => {
                            // `Dup` only when the value is needed (chained
                            // assignment); a statement-level store leaves no
                            // stray `Dup` on the stack.
                            if want_value {
                                instructions.push(BytecodeOp::Dup);
                            }
                            // The temporary of a compound assignment used as a
                            // value belongs to this call, never to `variables`,
                            // which concurrent requests may share.
                            if ident.name.starts_with("__compound_") {
                                instructions.push(BytecodeOp::DeclareLocal(Name::from(&ident.name)));
                            }
                            instructions.push(BytecodeOp::StoreLocal(Name::from(&ident.name)));
                        }
                        Expression::MemberAccess(access) => {
                            // Nested write to an undeclared scope-qualified
                            // container used as an expression value
                            // (`x = (variables.a.b = v)`): route through the
                            // runtime scope-path store so missing intermediates
                            // auto-vivify. Stack on entry is [value]; SetDynamicVar
                            // wants [path, value] and pushes the value back (the
                            // expression's result), so no trailing Pop here.
                            // `Dup; SetScopePath` has exactly the stack effect of
                            // the `String; Swap; SetDynamicVar` it replaces (the
                            // value stays for the caller's Pop or outer store),
                            // but the path is split once here rather than on
                            // every execution — and this arm, not the
                            // statement one, is what a plain `a.b.c = v;`
                            // statement compiles through.
                            if let Some(path) =
                                Self::scope_rooted_nested_path(&access.object, &access.member)
                            {
                                instructions.push(BytecodeOp::Dup);
                                instructions.push(BytecodeOp::SetScopePath(
                                    std::sync::Arc::new(ScopePath::new(path)),
                                ));
                            } else if let Some(path) =
                                Self::bare_rooted_nested_path(&access.object, &access.member)
                            {
                                // Undeclared bare root ≥2 levels deep in value
                                // position (`x = (copies.request.cgi = v)`):
                                // auto-vivify through the runtime store.
                                instructions.push(BytecodeOp::Dup);
                                instructions.push(BytecodeOp::SetScopePath(
                                    std::sync::Arc::new(ScopePath::new(path)),
                                ));
                            } else if want_value
                                && matches!(&*access.object, Expression::Identifier(id) if is_reserved_scope_name(&id.name))
                            {
                                // Single-level reserved-scope member in VALUE
                                // position (`x = application.y = v`): the normal
                                // SetProperty+writeback path consumes the value
                                // without leaving it. Route through SetDynamicVar
                                // (`scope.member` path), which writes the scope
                                // AND pushes the value back for the outer store.
                                let id = match &*access.object {
                                    Expression::Identifier(id) => id.name.clone(),
                                    _ => unreachable!(),
                                };
                                instructions.push(BytecodeOp::str(format!("{}.{}", id, access.member)));
                                instructions.push(BytecodeOp::Swap);
                                instructions.push(BytecodeOp::SetDynamicVar);
                            } else if let Expression::Identifier(ref ident) = *access.object {
                                // Stack has [value]. When the object is a bare,
                                // non-scope identifier, use the fused
                                // StoreLocalProperty op, which auto-vivifies the
                                // local as a struct if it does not yet exist
                                // (Lucee/ACF/BoxLang semantics). Loading the object
                                // directly would throw "Variable 'x' is undefined"
                                // for an undeclared base.
                                if !is_reserved_scope_name(&ident.name) {
                                    if want_value {
                                        instructions.push(BytecodeOp::Dup);
                                    }
                                    instructions.push(BytecodeOp::StoreLocalProperty(Name::from(&ident.name),Name::from(&access.member),
                                    ));
                                } else if ident.name.eq_ignore_ascii_case("local") && self.local_is_scope() {
                                    // GH #351: only inside a function body.
                                    // `local.X = v` is identical to `var X = v` —
                                    // function-frame scope, must NOT propagate to
                                    // caller at return. Same fix as the
                                    // Statement::Assignment path above.
                                    if want_value {
                                        instructions.push(BytecodeOp::Dup);
                                    }
                                    instructions.push(BytecodeOp::DeclareLocal(Name::from(&access.member)));
                                    instructions.push(BytecodeOp::StoreLocal(Name::from(&access.member)));
                                } else if ident.name.eq_ignore_ascii_case("local") {
                                    // GH #351: see the Statement::Assignment twin.
                                    if want_value {
                                        instructions.push(BytecodeOp::Dup);
                                    }
                                    instructions.push(BytecodeOp::StoreLocalScopeKey(Name::from(&access.member)));
                                } else if ident.name.eq_ignore_ascii_case("variables") && self.local_is_scope() {
                                    // `variables.x = v` inside a function: one op
                                    // that writes into the frame's live `variables`
                                    // struct, instead of loading the scope by name,
                                    // `SetProperty`, and storing the scope back
                                    // (149 ns vs Lucee's 59 in a component method).
                                    // Not in value position here (that case took the
                                    // branch above), so the value is consumed.
                                    instructions.push(BytecodeOp::SetScopePath(std::sync::Arc::new(
                                        ScopePath::new(format!("{}.{}", ident.name, access.member)),
                                    )));
                                } else if ident.name.eq_ignore_ascii_case("variables") && !access.null_safe {
                                    // `variables.x = v` at template level (a page, a
                                    // component body): the same direct insert the
                                    // `Statement::Assignment` twin emits, instead of
                                    // loading the scope by name, `SetProperty` and
                                    // storing the scope back (~94 ns per store on a
                                    // page, ~200 in a component body; Lucee ~16).
                                    // Not in value position (handled above).
                                    instructions.push(BytecodeOp::StoreVariablesKey(Name::from(&access.member)));
                                } else {
                                    // SetProperty needs [obj, value].
                                    self.compile_expression(&access.object, instructions);
                                    instructions.push(BytecodeOp::Swap);
                                    instructions.push(BytecodeOp::SetProperty(Name::from(&access.member)));
                                    self.emit_nested_writeback(&access.object, instructions);
                                }
                            } else {
                                // Object is `this` (Expression::This) or another
                                // non-identifier base. In VALUE position
                                // (`variables.x = this.y = v`) the result of this
                                // inner assignment must remain for the outer store;
                                // SetProperty + the This/nested writeback consume
                                // [obj,value] and leave nothing, so Dup the value
                                // first. The Dup'd copy sits beneath [obj,value] and
                                // survives the writeback as this expression's result.
                                if want_value {
                                    instructions.push(BytecodeOp::Dup);
                                }
                                // SetProperty needs [obj, value]. GH #426: read the
                                // base with the AUTO-VIV base compiler, not the
                                // strict expression path — the twin in
                                // `Statement::Assignment` already does. A base that
                                // traverses a not-yet-existing array index or struct
                                // key (`a[2].x = 1` on a size-1 array, `a[1].y.z =
                                // 1`) must read as Null so SetProperty and the
                                // write-back BUILD the chain; §107 made the strict
                                // read throw, which turned the whole assignment into
                                // the read error. Lucee 5.4/7.1 auto-create here.
                                self.compile_index_assign_base(&access.object, instructions);
                                instructions.push(BytecodeOp::Swap);
                                instructions.push(BytecodeOp::SetProperty(Name::from(&access.member)));
                                // Write back through nested chain
                                self.emit_nested_writeback(&access.object, instructions);
                            }
                        }
                        Expression::ArrayAccess(access) => {
                            // In VALUE position (`a = b[k] = v`), the inner
                            // assignment must leave the assigned value for the
                            // outer store. SetIndex consumes [value, collection,
                            // index] and leaves only the modified collection (then
                            // the writeback consumes that), so Dup the value first;
                            // the spare copy sits at the bottom and is what remains
                            // after the writeback. (Was: `column = sql.columns[k] =
                            // StructNew()` left `column` undefined — Preside
                            // SqlSchemaSynchronizer.)
                            if want_value {
                                instructions.push(BytecodeOp::Dup);
                            }
                            self.compile_index_assign_base(&access.array, instructions);
                            self.compile_expression(&access.index, instructions);
                            instructions.push(BytecodeOp::SetIndex);
                            // SetIndex leaves modified collection on stack; write it back
                            self.emit_nested_writeback(&access.array, instructions);
                        }
                        _ => {}
                    }

                    // Close the null-delete guard: the store branch jumps here,
                    // past the Pop+UnsetPath sequence emitted before it.
                    if let Some(idx) = unset_end_jump {
                        instructions[idx] = BytecodeOp::Jump(instructions.len());
                    }
                    return;
                }

                // Logical AND/OR short-circuit: emit jump sequence so the
                // right-hand side is only evaluated when it can change the
                // result. Matches Lucee/ACF semantics; any side-effect or
                // throwing call on the RHS must NOT fire when the LHS already
                // decides the result (e.g. `false AND throws()`).
                if matches!(binop.operator, BinaryOpType::And | BinaryOpType::Or) {
                    let jump_on_short_circuit = matches!(binop.operator, BinaryOpType::Or);
                    // `a or b or c or …` parses LEFT-deep; compiling each
                    // nested node recursively cost a native frame of this
                    // function per operand (an abort past a few thousand).
                    // Flatten the same-operator spine: every operand, in source
                    // order, is followed by one conditional jump to a shared
                    // landing pad, so evaluation order and short-circuiting are
                    // exactly those of the nested emission. A node of the OTHER
                    // operator ends the spine and compiles as an operand.
                    let mut spine: Vec<&BinaryOp> = vec![binop];
                    let mut leftmost: &Expression = &binop.left;
                    // With coverage on, each `&&` / `||` is compiled on its own (one probe per
                    // operand outcome): `a && b && c` is the decisions of `(a && b) && c`.
                    while let Expression::BinaryOp(inner) = leftmost {
                        if inner.operator != binop.operator {
                            break;
                        }
                        spine.push(inner);
                        leftmost = &inner.left;
                    }
                    let kind: &'static str = if jump_on_short_circuit { "or" } else { "and" };
                    if self.cov_on() {
                        // Coverage: each `&&` / `||` is its own decision (`a && b && c` is
                        // `(a && b) && c`), so every node materialises its boolean and
                        // carries its own probes and landing pad. Emit them bottom-up over
                        // the spine — the bytecode of the nested emission, without a native
                        // frame per operand. The left operand of the innermost node is
                        // compiled here; each outer node's left operand is the code
                        // already emitted for the node below it.
                        //
                        // Sites are registered outermost-first, as the nested emission does,
                        // so the report's site numbering does not change.
                        let all_probes: Vec<_> = spine.iter().map(|n| self.cov_and_or_probes(kind, n)).collect();
                        self.compile_expression(leftmost, instructions);
                        for (node, (left_sites, right_sites)) in spine.iter().zip(all_probes).rev() {
                            let mut short_jumps: Vec<usize> = Vec::with_capacity(2);
                            let jump = |instructions: &mut Vec<BytecodeOp>, short_jumps: &mut Vec<usize>| {
                                short_jumps.push(instructions.len());
                                instructions.push(if jump_on_short_circuit {
                                    BytecodeOp::JumpIfTrue(0)
                                } else {
                                    BytecodeOp::JumpIfFalse(0)
                                });
                            };
                            if let Some((file, t, f)) = left_sites {
                                instructions.push(BytecodeOp::CoverageCond(file, t, f));
                            }
                            jump(instructions, &mut short_jumps);
                            self.compile_expression(&node.right, instructions);
                            if let Some((file, t, f)) = right_sites {
                                instructions.push(BytecodeOp::CoverageCond(file, t, f));
                            }
                            jump(instructions, &mut short_jumps);
                            instructions.push(if jump_on_short_circuit { BytecodeOp::False } else { BytecodeOp::True });
                            let done_jump_idx = instructions.len();
                            instructions.push(BytecodeOp::Jump(0));
                            let short_target = instructions.len();
                            instructions.push(if jump_on_short_circuit { BytecodeOp::True } else { BytecodeOp::False });
                            let end_target = instructions.len();
                            for idx in short_jumps {
                                match &mut instructions[idx] {
                                    BytecodeOp::JumpIfTrue(off) | BytecodeOp::JumpIfFalse(off) => *off = short_target,
                                    _ => unreachable!(),
                                }
                            }
                            if let BytecodeOp::Jump(off) = &mut instructions[done_jump_idx] {
                                *off = end_target;
                            }
                        }
                        return;
                    }
                    let (left_sites, right_sites) = self.cov_and_or_probes(kind, binop);
                    let mut short_jumps: Vec<usize> = Vec::with_capacity(spine.len() + 1);
                    let mut emit_operand = |this: &mut Self, operand: &Expression, instructions: &mut Vec<BytecodeOp>, probe: Option<(u32, u32, u32)>| {
                        this.compile_expression(operand, instructions);
                        if let Some((file, t, f)) = probe {
                            instructions.push(BytecodeOp::CoverageCond(file, t, f));
                        }
                        short_jumps.push(instructions.len());
                        instructions.push(if jump_on_short_circuit {
                            BytecodeOp::JumpIfTrue(0)
                        } else {
                            BytecodeOp::JumpIfFalse(0)
                        });
                    };
                    emit_operand(self, leftmost, instructions, left_sites);
                    for node in spine.iter().rev() {
                        emit_operand(self, &node.right, instructions, right_sites);
                    }
                    // Fall-through path: no operand short-circuited — result is
                    // !jump_on_short_circuit for AND (true), and FALSE for OR
                    // (we got here because none was true).
                    if jump_on_short_circuit {
                        instructions.push(BytecodeOp::False);
                    } else {
                        instructions.push(BytecodeOp::True);
                    }
                    let done_jump_idx = instructions.len();
                    instructions.push(BytecodeOp::Jump(0));
                    // Short-circuit landing pad.
                    let short_target = instructions.len();
                    if jump_on_short_circuit {
                        instructions.push(BytecodeOp::True);
                    } else {
                        instructions.push(BytecodeOp::False);
                    }
                    let end_target = instructions.len();
                    // Patch the forward jumps.
                    for idx in short_jumps {
                        match &mut instructions[idx] {
                            BytecodeOp::JumpIfTrue(off) | BytecodeOp::JumpIfFalse(off) => {
                                *off = short_target;
                            }
                            _ => unreachable!(),
                        }
                    }
                    if let BytecodeOp::Jump(off) = &mut instructions[done_jump_idx] {
                        *off = end_target;
                    }
                    return;
                }

                // A chain of plain binary operators (`a & b & c & …`,
                // `1 + 1 + …`) parses to a LEFT-deep tree: the first operand
                // sits N levels down the `left` spine. Compiling that spine by
                // recursion cost one native frame of this (large) function per
                // operand, so a long generated expression overflowed the stack —
                // an abort. Walk the spine iteratively instead: collect the
                // nodes down to the leftmost operand, emit that operand, then
                // each node's right operand and opcode from the bottom up. The
                // bytecode is identical to the recursive emission's. Assignment
                // and short-circuit nodes end the spine (handled above).
                let mut spine: Vec<&BinaryOp> = vec![binop];
                let mut leftmost: &Expression = &binop.left;
                while let Expression::BinaryOp(inner) = leftmost {
                    if matches!(
                        inner.operator,
                        BinaryOpType::Assign | BinaryOpType::And | BinaryOpType::Or
                    ) {
                        break;
                    }
                    spine.push(inner);
                    leftmost = &inner.left;
                }
                self.compile_expression(leftmost, instructions);
                for node in spine.iter().rev() {
                    self.compile_expression(&node.right, instructions);
                    instructions.push(Self::binary_opcode(node.operator));
                }
            }
            Expression::UnaryOp(unary) => {
                match unary.operator {
                    UnaryOpType::PrefixIncrement | UnaryOpType::PrefixDecrement => {
                        // ++i / --i: increment/decrement and leave NEW value on stack
                        let delta = if matches!(unary.operator, UnaryOpType::PrefixIncrement) {
                            1
                        } else {
                            -1
                        };
                        if let Expression::Identifier(ident) = &*unary.operand {
                            instructions.push(BytecodeOp::LoadLocal(Name::from(&ident.name)));
                            instructions.push(BytecodeOp::Integer(delta));
                            instructions.push(BytecodeOp::Add);
                            instructions.push(BytecodeOp::Dup);
                            instructions.push(BytecodeOp::StoreLocal(Name::from(&ident.name)));
                        } else if matches!(
                            &*unary.operand,
                            Expression::MemberAccess(_) | Expression::ArrayAccess(_)
                        ) {
                            // `++obj.member` / `++obj[key]` (and `--`): write back AND
                            // leave the NEW value (the old fallback computed the value
                            // but never persisted the increment, and never handled
                            // index targets at all).
                            let once = self.inc_dec_target_once(&unary.operand, &unary.location, instructions);
                            let operand = once.as_ref().unwrap_or(&unary.operand);
                            self.compile_expression(operand, instructions); // [old]
                            instructions.push(BytecodeOp::Integer(delta));
                            instructions.push(BytecodeOp::Add); // [new]
                            instructions.push(BytecodeOp::Dup); // new value is the result
                            self.emit_nested_writeback(operand, instructions);
                            // New value remains on the stack as the expression result.
                        } else {
                            // Fallback: evaluate operand, add/subtract 1
                            self.compile_expression(&unary.operand, instructions);
                            instructions.push(BytecodeOp::Integer(delta));
                            instructions.push(BytecodeOp::Add);
                        }
                    }
                    // `+x` is the identity: the operand and nothing else (as before the
                    // parser kept the node), so the bytecode is that of `x`.
                    UnaryOpType::Plus => self.compile_expression(&unary.operand, instructions),
                    _ => {
                        self.compile_expression(&unary.operand, instructions);
                        let op = match unary.operator {
                            UnaryOpType::Minus => BytecodeOp::Negate,
                            UnaryOpType::Not => BytecodeOp::Not,
                            _ => unreachable!(),
                        };
                        instructions.push(op);
                    }
                }
            }
            Expression::PostfixOp(postfix) => {
                if let Expression::Identifier(ident) = &*postfix.operand {
                    match postfix.operator {
                        PostfixOpType::Increment => {
                            instructions.push(BytecodeOp::LoadLocal(Name::from(&ident.name)));
                            instructions.push(BytecodeOp::Dup);
                            instructions.push(BytecodeOp::Integer(1));
                            instructions.push(BytecodeOp::Add);
                            instructions.push(BytecodeOp::StoreLocal(Name::from(&ident.name)));
                            // The original value stays on the stack
                        }
                        PostfixOpType::Decrement => {
                            instructions.push(BytecodeOp::LoadLocal(Name::from(&ident.name)));
                            instructions.push(BytecodeOp::Dup);
                            instructions.push(BytecodeOp::Integer(1));
                            instructions.push(BytecodeOp::Sub);
                            instructions.push(BytecodeOp::StoreLocal(Name::from(&ident.name)));
                        }
                    }
                } else if matches!(
                    &*postfix.operand,
                    Expression::MemberAccess(_) | Expression::ArrayAccess(_)
                ) {
                    // `obj.member++` / `obj[key]++` (and `--`) as an rvalue. The
                    // identifier arm above never matched, so this previously emitted
                    // NOTHING — leaving no value on the stack and silently shifting
                    // any surrounding struct literal / arg list by one slot (TestBox's
                    // `"order": this.$specOrderIndex++` spec literal), and making
                    // `variables.lookup[id]["totalPass"]++` a no-op (stats stuck at 0).
                    // Read the OLD value as the result, then write back old±1.
                    let delta = match postfix.operator {
                        PostfixOpType::Increment => 1,
                        PostfixOpType::Decrement => -1,
                    };
                    let once = self.inc_dec_target_once(&postfix.operand, &postfix.location, instructions);
                    let operand = once.as_ref().unwrap_or(&postfix.operand);
                    self.compile_expression(operand, instructions); // [old]
                    instructions.push(BytecodeOp::Dup); // keep old value as result
                    instructions.push(BytecodeOp::Integer(delta));
                    instructions.push(BytecodeOp::Add); // [old, new]
                    self.emit_nested_writeback(operand, instructions);
                    // The original value remains on the stack as the expression result.
                }
            }
            Expression::StaticMember(sm) => {
                // `Component::member` — read a static member without an instance.
                if let Some(name) = Self::static_class_name(&sm.class) {
                    instructions.push(BytecodeOp::LoadStaticHolder(Name::from(name)));
                } else {
                    self.compile_expression(&sm.class, instructions);
                }
                instructions.push(BytecodeOp::GetStaticProperty(Name::from(&sm.member)));
            }
            Expression::StaticCall(sc) => {
                // `Component::method(args)` — call a static method without an
                // instance. The holder carries `__variables.__static`, so
                // `static.X` inside the method resolves through the normal chain.
                if let Some(name) = Self::static_class_name(&sc.class) {
                    instructions.push(BytecodeOp::LoadStaticHolder(Name::from(name)));
                } else {
                    self.compile_expression(&sc.class, instructions);
                }
                let has_named = sc
                    .arguments
                    .iter()
                    .any(|a| matches!(a, Expression::NamedArgument(_)));
                let mut names = Vec::with_capacity(sc.arguments.len());
                for arg in &sc.arguments {
                    if let Expression::NamedArgument(named) = arg {
                        names.push(named.name.clone());
                        self.compile_expression(&named.value, instructions);
                    } else {
                        names.push(String::new());
                        self.compile_expression(arg, instructions);
                    }
                }
                if has_named {
                    instructions.push(BytecodeOp::CallMethodNamed(Name::from(&sc.method),
                        Box::new(NamedMethodCall { names, write_back: None }),
                        sc.arguments.len() as u32,
                    ));
                } else {
                    instructions.push(BytecodeOp::CallMethod(Name::from(&sc.method),
                        sc.arguments.len() as u32,
                        None,
                    ));
                }
            }
            Expression::MemberAccess(access) => {
                // Phase H peephole: at page scope, `variables.foo` clones the entire
                // globals map before reading one key. LoadGlobal semantics match
                // page-scope `variables.x` reads exactly (locals-then-globals).
                // Unsafe inside function bodies: `variables` there means the locals
                // merge or a CFC's `__variables` struct — LoadGlobal would hit page
                // globals instead. Also unsafe for null-safe `variables?.foo`.
                // Emitted at EVERY depth now: the VM arm resolves the key off the
                // frame's `__variables` handle first (a component's scope, or a
                // page's — pages carry one too), so a function body's
                // `variables.foo` is one pre-hashed probe instead of a handle
                // clone + `this`-alias stamp + GetProperty. Frames without a
                // handle keep the page-globals resolution the peephole always had.
                if !access.null_safe {
                    if let Expression::Identifier(ref ident) = *access.object {
                        if ident.name.eq_ignore_ascii_case("variables") {
                            instructions
                                .push(BytecodeOp::LoadVariablesKey(Name::from(&access.member)));
                            return;
                        }
                    }
                }
                // Peephole: `<ident>.<member>` with no null-safe → fuse into
                // LoadLocalProperty. Skips the intermediate stack push of the
                // receiver plus the separate GetProperty dispatch.
                //
                // Skip when the identifier is a CFML-reserved scope name —
                // those resolve through the scope chain (globals, request,
                // __variables fallback, etc.) not just the locals map, and the
                // simple `locals.get(name)` lookup would return the wrong
                // value (typically null).
                if !access.null_safe {
                    if let Expression::Identifier(ref ident) = *access.object {
                        // `local.foo` read: fuse into LoadLocalKey so we read one
                        // key directly instead of materializing the whole per-call
                        // `local` scope view (see LoadLocalKey docs). Reads only —
                        // `local.foo = x` writes go through the assignment path.
                        // GH #351: emitted at EVERY depth. The op itself resolves
                        // `local` against the frame's real local-scope status, so a
                        // template included from inside a function keeps the caller's
                        // scope while a true page reads the ordinary `local` variable.
                        if ident.name.eq_ignore_ascii_case("local") {
                            instructions
                                .push(BytecodeOp::LoadLocalKey(Name::from(&access.member)));
                            return;
                        }
                        // `arguments.foo` read: fuse into LoadArgKey so the op
                        // never names the `arguments` scope. Naming it is what
                        // puts the whole function on the eager path (see
                        // LoadArgKey's docs); reading one parameter does not
                        // need the struct at all.
                        if ident.name.eq_ignore_ascii_case("arguments") {
                            instructions
                                .push(BytecodeOp::LoadArgKey(Name::from(&access.member)));
                            return;
                        }
                        if !is_reserved_scope_name(&ident.name) {
                            instructions.push(BytecodeOp::LoadLocalProperty(Name::from(&ident.name),Name::from(&access.member),
                            ));
                            return;
                        }
                    }
                }
                // For null-safe access, the prefix must also read tolerantly — the
                // whole point of `?.` is that a missing/undefined link yields Null
                // rather than throwing (`s.deep?.x` with `deep` absent → Null).
                if access.null_safe {
                    if let Expression::Identifier(ref ident) = *access.object {
                        instructions.push(BytecodeOp::TryLoadLocal(Name::from(&ident.name)));
                    } else if matches!(
                        *access.object,
                        Expression::MemberAccess(_) | Expression::ArrayAccess(_)
                    ) {
                        self.compile_member_read_tolerant(&access.object, instructions);
                    } else {
                        self.compile_expression(&access.object, instructions);
                    }
                } else {
                    self.compile_expression(&access.object, instructions);
                }
                if access.null_safe {
                    // Null-safe: if object is null, skip property access (null stays on stack)
                    // JumpIfNotNull peeks without popping, so no Dup needed
                    let jump_idx = instructions.len();
                    instructions.push(BytecodeOp::JumpIfNotNull(0)); // placeholder
                    // Object is null - it's on the stack, skip the GetProperty
                    let jump_end = instructions.len();
                    instructions.push(BytecodeOp::Jump(0)); // placeholder
                    // Object is not null - do the property access. Null-safe reads
                    // stay Null-tolerant on a missing member (the `?.` contract),
                    // so use the Try* twin rather than the throwing GetProperty.
                    instructions[jump_idx] = BytecodeOp::JumpIfNotNull(instructions.len());
                    instructions.push(BytecodeOp::TryGetProperty(Name::from(&access.member)));
                    instructions[jump_end] = BytecodeOp::Jump(instructions.len());
                } else {
                    instructions.push(BytecodeOp::GetProperty(Name::from(&access.member)));
                }
            }
            Expression::ArrayAccess(access) => {
                self.compile_expression(&access.array, instructions);
                self.compile_expression(&access.index, instructions);
                instructions.push(BytecodeOp::GetIndex);
            }
            Expression::FunctionCall(call) => {
                // `throw(message=…, type=…)`: the VM's throw intercept takes its attributes in a
                // fixed positional order; the AST keeps them as written.
                if let Some(positional) = throw_named_to_positional(call) {
                    self.compile_expression_inner(&Expression::FunctionCall(Box::new(positional)), instructions);
                    return;
                }
                // Special-case: super(args) — explicit Rust-parent ctor call from
                // inside a CFC init() method. Compile args then emit a dedicated
                // op that re-runs the registered constructor and replaces
                // this.__super with the freshly-built NativeObject.
                if matches!(&*call.name, Expression::Super(_)) {
                    let n = call.arguments.len();
                    for arg in &call.arguments {
                        self.compile_expression(arg, instructions);
                    }
                    instructions.push(BytecodeOp::CallRustSuperCtor(n));
                    return;
                }
                // Special-case: evaluate("<plain variable path>") with a literal
                // string is that path, read in THIS frame — exactly what Lucee
                // returns. Running it through the runtime evaluator instead put
                // it in a fresh frame, where `local` was that frame's own empty
                // scope (`evaluate("local")` threw, GH #370) and `arguments`
                // came back as a copy, so writes through it were lost (GH #371).
                if let Expression::Identifier(ident) = &*call.name {
                    if ident.name.eq_ignore_ascii_case("evaluate") && call.arguments.len() == 1 {
                        if let Expression::Literal(Literal { value: LiteralValue::String(ref text), ref location }) = call.arguments[0] {
                            if let Some(expr) = plain_variable_path_expr(text, location) {
                                self.compile_expression(&expr, instructions);
                                return;
                            }
                        }
                    }
                }
                // Special-case: isDefined("varName") -> IsDefined bytecode
                if let Expression::Identifier(ident) = &*call.name {
                    if ident.name.to_lowercase() == "isdefined" && call.arguments.len() == 1 {
                        if let Expression::Literal(Literal { value: LiteralValue::String(ref var_name), .. }) = call.arguments[0] {
                            instructions.push(BytecodeOp::IsDefined(Name::from(&var_name)));
                            return;
                        }
                    }
                    // Special-case: isNull(varName) -> TryLoadLocal + IsNull
                    // Uses TryLoadLocal so undefined vars return Null (true) rather than erroring
                    if ident.name.to_lowercase() == "isnull" && call.arguments.len() == 1 {
                        if let Expression::Identifier(ref arg_ident) = call.arguments[0] {
                            instructions.push(BytecodeOp::TryLoadLocal(Name::from(&arg_ident.name)));
                            instructions.push(BytecodeOp::IsNull);
                            return;
                        }
                        // `isNull(a.b.c)` must not throw on a missing member. Keep
                        // isNull on the builtin-call path but read the member
                        // argument null-tolerantly, so a missing link is `true`
                        // rather than a throw.
                        if matches!(
                            call.arguments[0],
                            Expression::MemberAccess(_) | Expression::ArrayAccess(_)
                        ) {
                            instructions.push(BytecodeOp::LoadGlobal(Name::from(&ident.name)));
                            self.compile_member_read_tolerant(&call.arguments[0], instructions);
                            instructions.push(BytecodeOp::Call(1));
                            return;
                        }
                    }
                }

                let has_spread = call.arguments.iter().any(|a| matches!(a, Expression::Spread(_)));
                let has_named = call.arguments.iter().any(|a| matches!(a, Expression::NamedArgument(_)));
                // Computed-name method call: `obj[ nameExpr ]( args )`. Dispatch
                // as a method on `obj` (binds the receiver's component scope)
                // rather than indexing out a bare Function and calling it with the
                // caller's scope. Spread args keep the legacy path (rare; the
                // dynamic-receiver + spread combination isn't exercised).
                if !has_spread {
                    if let Expression::ArrayAccess(aa) = &*call.name {
                        // object
                        self.compile_expression(&aa.array, instructions);
                        // method name
                        self.compile_expression(&aa.index, instructions);
                        if has_named {
                            let mut names = Vec::new();
                            for arg in &call.arguments {
                                if let Expression::NamedArgument(named) = arg {
                                    names.push(named.name.clone());
                                    self.compile_expression(&named.value, instructions);
                                } else {
                                    names.push(String::new());
                                    self.compile_expression(arg, instructions);
                                }
                            }
                            instructions.push(BytecodeOp::CallComputedMethodNamed(
                                Box::new(names),
                                call.arguments.len(),
                            ));
                        } else {
                            for arg in &call.arguments {
                                self.compile_expression(arg, instructions);
                            }
                            instructions.push(BytecodeOp::CallComputedMethod(call.arguments.len()));
                        }
                        return;
                    }
                }
                if has_spread {
                    // Push function reference first
                    if let Expression::Identifier(ident) = &*call.name {
                        instructions.push(BytecodeOp::LoadGlobal(Name::from(&ident.name)));
                    } else {
                        self.compile_expression(&call.name, instructions);
                    }
                    // Build args array using concat pattern
                    instructions.push(BytecodeOp::BuildArray(0));
                    for arg in &call.arguments {
                        if let Expression::Spread(inner) = arg {
                            self.compile_expression(inner, instructions);
                            instructions.push(BytecodeOp::ConcatArrays);
                        } else {
                            self.compile_expression(arg, instructions);
                            instructions.push(BytecodeOp::BuildArray(1));
                            instructions.push(BytecodeOp::ConcatArrays);
                        }
                    }
                    instructions.push(BytecodeOp::CallSpread);
                } else if has_named {
                    // Named arguments: push function ref, then compile values, emit CallNamed
                    if let Expression::Identifier(ident) = &*call.name {
                        instructions.push(BytecodeOp::LoadGlobal(Name::from(&ident.name)));
                    } else {
                        self.compile_expression(&call.name, instructions);
                    }
                    let mut names = Vec::new();
                    for arg in &call.arguments {
                        if let Expression::NamedArgument(named) = arg {
                            names.push(named.name.clone());
                            self.compile_expression(&named.value, instructions);
                        } else {
                            // Positional arg mixed with named — use empty name
                            names.push(String::new());
                            self.compile_expression(arg, instructions);
                        }
                    }
                    instructions.push(BytecodeOp::CallNamed(Box::new(names), call.arguments.len()));
                } else {
                    // Compile-time-bound builtin: skip the LoadGlobal + generic
                    // Call dispatch entirely. Preside's warm admin render makes
                    // 33,484 builtin calls, 62% of them type/existence
                    // predicates (structKeyExists alone is 28%), and Part 1
                    // measured the cost as the CALL BOUNDARY (~105-150 ns) not
                    // the body — the worst Lucee ratios are on body-free
                    // predicates. Same shape Lucee emits (see
                    // `VariableImpl._writeOutFirstBIF`).
                    let direct = match &*call.name {
                        Expression::Identifier(ident)
                            if call.arguments.len() <= u8::MAX as usize
                                && is_direct_builtin(&ident.name) =>
                        {
                            Some(ident.name.to_lowercase())
                        }
                        _ => None,
                    };
                    if let Some(lower) = direct {
                        for arg in &call.arguments {
                            self.compile_expression(arg, instructions);
                        }
                        instructions.push(BytecodeOp::CallBuiltin(
                            Name::from(&lower),
                            call.arguments.len() as u8,
                        ));
                        return;
                    }
                    // Push function reference first
                    if let Expression::Identifier(ident) = &*call.name {
                        instructions.push(BytecodeOp::LoadGlobal(Name::from(&ident.name)));
                    } else {
                        self.compile_expression(&call.name, instructions);
                    }
                    // Push arguments
                    for arg in &call.arguments {
                        self.compile_expression(arg, instructions);
                    }
                    instructions.push(BytecodeOp::Call(call.arguments.len()));
                }
            }
            Expression::MethodCall(call) => {
                // Determine write-back target from the AST.
                // this.items.append(x) → write_back = Some(("this", Some("items")))
                // dog.method(x)        → write_back = Some(("dog", None))
                let write_back = Self::method_call_write_back(&call.object);
                let has_named = call
                    .arguments
                    .iter()
                    .any(|arg| matches!(arg, Expression::NamedArgument(_)));

                // Compile each argument value onto the stack, collecting the
                // call-site names (empty string for positional args). Mirrors
                // the named-arg handling for free-function calls (CallNamed).
                let compile_args =
                    |compiler: &mut Self, instructions: &mut Vec<BytecodeOp>| -> Vec<String> {
                        let mut names = Vec::with_capacity(call.arguments.len());
                        for arg in &call.arguments {
                            if let Expression::NamedArgument(named) = arg {
                                names.push(named.name.clone());
                                compiler.compile_expression(&named.value, instructions);
                            } else {
                                names.push(String::new());
                                compiler.compile_expression(arg, instructions);
                            }
                        }
                        names
                    };

                // For null-safe method calls, use TryLoadLocal for simple identifiers
                if call.null_safe {
                    if let Expression::Identifier(ref ident) = *call.object {
                        instructions.push(BytecodeOp::TryLoadLocal(Name::from(&ident.name)));
                    } else {
                        self.compile_expression(&call.object, instructions);
                    }
                } else {
                    self.compile_expression(&call.object, instructions);
                }
                if call.null_safe {
                    let jump_idx = instructions.len();
                    instructions.push(BytecodeOp::JumpIfNotNull(0));
                    let jump_end = instructions.len();
                    instructions.push(BytecodeOp::Jump(0));
                    instructions[jump_idx] = BytecodeOp::JumpIfNotNull(instructions.len());
                    let names = compile_args(self, instructions);
                    if has_named {
                        instructions.push(BytecodeOp::CallMethodNamed(Name::from(&call.method),
                            Box::new(NamedMethodCall { names, write_back: write_back.clone().map(|b| *b) }),
                            call.arguments.len() as u32,
                        ));
                    } else {
                        instructions.push(BytecodeOp::CallMethod(Name::from(&call.method),
                            call.arguments.len() as u32,
                            write_back.clone(),
                        ));
                    }
                    instructions[jump_end] = BytecodeOp::Jump(instructions.len());
                } else {
                    let names = compile_args(self, instructions);
                    if has_named {
                        instructions.push(BytecodeOp::CallMethodNamed(Name::from(&call.method),
                            Box::new(NamedMethodCall { names, write_back: write_back.map(|b| *b) }),
                            call.arguments.len() as u32,
                        ));
                    } else {
                        instructions.push(BytecodeOp::CallMethod(Name::from(&call.method),
                            call.arguments.len() as u32,
                            write_back,
                        ));
                    }
                }
            }
            Expression::Array(arr) => {
                let has_spread = arr.elements.iter().any(|e| matches!(e, Expression::Spread(_)));
                if has_spread {
                    // Start with empty array
                    instructions.push(BytecodeOp::BuildArray(0));
                    for elem in &arr.elements {
                        if let Expression::Spread(inner) = elem {
                            // Compile spread expr (should be array), concat
                            self.compile_expression(inner, instructions);
                            instructions.push(BytecodeOp::ConcatArrays);
                        } else {
                            // Compile single element, wrap in 1-element array, concat
                            self.compile_expression(elem, instructions);
                            instructions.push(BytecodeOp::BuildArray(1));
                            instructions.push(BytecodeOp::ConcatArrays);
                        }
                    }
                } else {
                    for elem in &arr.elements {
                        self.compile_expression(elem, instructions);
                    }
                    instructions.push(BytecodeOp::BuildArray(arr.elements.len()));
                }
            }
            Expression::Struct(st) => {
                let has_spread = st.pairs.iter().any(|(k, _)| matches!(k, Expression::Spread(_)));
                if has_spread {
                    // Start with empty struct
                    instructions.push(BytecodeOp::BuildStruct(0));
                    for (key, value) in &st.pairs {
                        if let Expression::Spread(_inner) = key {
                            // Spread: compile the value (which is the spread expr), merge
                            self.compile_expression(value, instructions);
                            instructions.push(BytecodeOp::MergeStructs);
                        } else {
                            // Normal pair: compile key/value, build 1-pair struct, merge
                            match key {
                                Expression::Identifier(ident) => {
                                    instructions.push(BytecodeOp::str(ident.name.clone()));
                                }
                                _ => {
                                    self.compile_expression(key, instructions);
                                }
                            }
                            self.compile_expression(value, instructions);
                            instructions.push(BytecodeOp::BuildStruct(1));
                            instructions.push(BytecodeOp::MergeStructs);
                        }
                    }
                } else {
                    // Lucee/ACF: a struct literal with dotted-path keys builds a
                    // nested struct — `{ obj_a.meta = X }` is `{ obj_a: { meta: X } }`.
                    // Detect when every key flattens to a literal path AND at least
                    // one is multi-segment; if so, build the nested tree (correct
                    // deep-merge + ordering) and emit nested BuildStruct ops. Any
                    // computed/bracketed key falls back to the flat path below,
                    // where its key expression is evaluated at runtime.
                    let key_paths: Vec<Option<Vec<String>>> = st
                        .pairs
                        .iter()
                        .map(|(k, _)| Self::flatten_struct_key_path(k))
                        .collect();
                    let use_nested = key_paths
                        .iter()
                        .any(|p| matches!(p, Some(segs) if segs.len() > 1));

                    if use_nested {
                        let mut root: Vec<(StructKey, StructKeyNode)> = Vec::new();
                        for ((key, value), segs) in st.pairs.iter().zip(key_paths.iter()) {
                            match segs {
                                // Literal (identifier/quoted/dotted) key — merge
                                // into the nested tree.
                                Some(segs) => {
                                    Self::insert_struct_path(&mut root, segs, value.clone());
                                }
                                // Computed key (`{ "#k#" = v }`) — a single
                                // runtime-evaluated top-level entry; never nests.
                                None => {
                                    root.push((
                                        StructKey::Computed(key.clone()),
                                        StructKeyNode::Leaf(value.clone()),
                                    ));
                                }
                            }
                        }
                        self.emit_struct_tree(&root, instructions);
                    } else {
                        // Every key a bare identifier or a string literal: intern
                        // the keys once here and push only the values (see
                        // BuildStructStatic). Any computed key keeps the generic
                        // key/value pair form.
                        let static_keys: Option<Vec<Name>> = st
                            .pairs
                            .iter()
                            .map(|(k, _)| match k {
                                Expression::Identifier(ident) => Some(Name::from(&ident.name)),
                                Expression::Literal(Literal { value: LiteralValue::String(sk), .. }) => {
                                    Some(Name::from(sk))
                                }
                                _ => None,
                            })
                            .collect();
                        if let Some(keys) = static_keys {
                            for (_, value) in &st.pairs {
                                self.compile_expression(value, instructions);
                            }
                            instructions.push(BytecodeOp::BuildStructStatic(std::sync::Arc::from(keys)));
                        } else {
                            for (key, value) in &st.pairs {
                                match key {
                                    Expression::Identifier(ident) => {
                                        instructions.push(BytecodeOp::str(ident.name.clone()));
                                    }
                                    _ => {
                                        self.compile_expression(key, instructions);
                                    }
                                }
                                self.compile_expression(value, instructions);
                            }
                            instructions.push(BytecodeOp::BuildStruct(st.pairs.len()));
                        }
                    }
                }
            }
            Expression::Ternary(tern) => {
                // Coverage: a probe where each result starts (the `then` and the `else` arm).
                let probes = self.cov_ternary_probes(tern);
                self.compile_expression(&tern.condition, instructions);
                let jump_false = instructions.len();
                instructions.push(BytecodeOp::JumpIfFalse(0));

                if let Some((file, then_site, _)) = probes {
                    instructions.push(BytecodeOp::CoverageHit(file, then_site));
                }
                self.compile_expression(&tern.then_expr, instructions);
                let jump_end = instructions.len();
                instructions.push(BytecodeOp::Jump(0));

                instructions[jump_false] = BytecodeOp::JumpIfFalse(instructions.len());
                if let Some((file, _, else_site)) = probes {
                    instructions.push(BytecodeOp::CoverageHit(file, else_site));
                }
                self.compile_expression(&tern.else_expr, instructions);
                instructions[jump_end] = BytecodeOp::Jump(instructions.len());
            }
            Expression::New(new_expr) => {
                // Parser may parse `new Dog(args)` as class=FunctionCall(Dog, args)
                // Extract the class name and push it for VM resolution
                match &*new_expr.class {
                    Expression::FunctionCall(call) => {
                        // Try flattening dot-path: new a.b.c(args) parses as FunctionCall(MemberAccess(a,b).c, args)
                        if let Some(path) = Self::flatten_member_access(&call.name) {
                            instructions.push(BytecodeOp::str(path));
                        } else if let Expression::Identifier(ident) = &*call.name {
                            instructions.push(BytecodeOp::str(ident.name.clone()));
                        } else {
                            self.compile_expression(&call.name, instructions);
                        }
                        self.compile_new_args(&call.arguments, instructions);
                    }
                    Expression::Identifier(ident) => {
                        // Push class name as string - VM will look up in locals, globals, or .cfc files
                        instructions.push(BytecodeOp::str(ident.name.clone()));
                        self.compile_new_args(&new_expr.arguments, instructions);
                    }
                    Expression::MemberAccess(_) => {
                        // Handle bare dotted path: new a.b.c without parens
                        if let Some(path) = Self::flatten_member_access(&new_expr.class) {
                            instructions.push(BytecodeOp::str(path));
                        } else {
                            self.compile_expression(&new_expr.class, instructions);
                        }
                        self.compile_new_args(&new_expr.arguments, instructions);
                    }
                    _ => {
                        self.compile_expression(&new_expr.class, instructions);
                        self.compile_new_args(&new_expr.arguments, instructions);
                    }
                }
            }
            Expression::Closure(closure) => {
                // Compile closure body into separate function.
                // Lucee: closure inherits its enclosing function's localMode
                // when it doesn't carry its own attribute. Track current_fn for
                // nested closures-inside-closures too.
                let closure_declared = metadata_declared_local_mode(&closure.metadata);
                let effective_declared = closure_declared.or(self.current_fn_local_mode);
                let prev_fn_local_mode = self.current_fn_local_mode;
                self.current_fn_local_mode = effective_declared;
                // A closure/arrow body owns a `local` scope, exactly like a
                // declared function's. Tracked SEPARATELY from `function_depth`
                // (which closures deliberately do not bump — it also gates the
                // `variables.foo` → LoadVariablesKey peephole, and changing that
                // for closure bodies broke `attributes` resolution inside a
                // cfthread body nested in a custom tag).
                self.local_scope_depth += 1;

                // Function boundary: isolate finally/loop stacks for the closure
                // body (see compile_function_decl for why).
                let saved_finally = std::mem::take(&mut self.finally_stack);
        let saved_open_tries = std::mem::take(&mut self.open_tries);
        let saved_catch_region_finally = std::mem::take(&mut self.catch_region_finally);
                let saved_loops = std::mem::take(&mut self.loop_stack);
                let saved_tag_pairs = std::mem::take(&mut self.tag_pair_stack);
        let saved_catch_vars = std::mem::take(&mut self.catch_var_stack);

                let mut func_instructions = self.take_instr_scratch();
                // Emit default parameter value preamble for closures.
                // Presence is tested against the `arguments` scope
                // (JumpIfArgPresent), NOT `LoadLocal + IsNull`: the VM no longer
                // pre-seeds an omitted param as a Null local, so `LoadLocal` on an
                // absent param now THROWS `Variable 'X' is undefined` (post-v0.408
                // strict undefined reads). Named functions were switched to this
                // pattern for GitHub #240; closures/arrows must match (GitHub #255).
                for (idx, param) in closure.params.iter().enumerate() {
                    if let Some(ref default_expr) = param.default {
                        let jump_idx = func_instructions.len();
                        func_instructions.push(BytecodeOp::JumpIfArgPresent(Name::from(&param.name), 0, idx as u32));
                        self.compile_expression(default_expr, &mut func_instructions);
                        // Bind the default as a supplied argument would be (`ApplyParamDefault`):
                        // the param's local plus its `arguments` entry, WITHOUT reading the param
                        // back by bare name (a param named after a scope, `function f( cookie =
                        // "D" )`, would read the live scope — GH #312) and without naming
                        // `arguments` (which would force the function onto the eager path).
                        func_instructions.push(BytecodeOp::ApplyParamDefault(Name::from(&param.name), idx as u32));
                        // Type-check the applied default (see compile_function_decl).
                        if declared_type_is_checkable(param.param_type.as_deref()) {
                            func_instructions.push(BytecodeOp::ValidateParamType(idx));
                        }
                        func_instructions[jump_idx] =
                            BytecodeOp::JumpIfArgPresent(Name::from(&param.name), func_instructions.len(), idx as u32);
                    }
                }
                self.compile_stmts(&closure.body, &mut func_instructions);
                func_instructions.push(BytecodeOp::Null);
                func_instructions.push(BytecodeOp::Return);
                self.finally_stack = saved_finally;
        self.open_tries = saved_open_tries;
        self.catch_region_finally = saved_catch_region_finally;
                self.loop_stack = saved_loops;
                self.tag_pair_stack = saved_tag_pairs;
        self.catch_var_stack = saved_catch_vars;

                // A block-bodied arrow is still a lambda: name it as one.
                let prefix = if closure.arrow { "__arrow_" } else { "__closure_" };
                let func_name = format!("{}{}", prefix, self.program.functions.len());
                let bc_func = BytecodeFunction {
                    name: func_name.clone(),
                    params: closure.params.iter().map(|p| p.name.clone()).collect(),
                    param_keys: Default::default(),
                    name_shared: Default::default(),
                    source_file_shared: Default::default(),
                    args_needed: Default::default(),
                    rebinds_param: Default::default(),
                    args_never_escapes: Default::default(),
                    local_may_escape: Default::default(),
                    params_marker: Default::default(),
                    cfc_body: Default::default(),
                    source_file_value: Default::default(),
                    required_params: closure.params.iter().map(|p| p.required).collect(),
                    has_default: closure.params.iter().map(|p| p.default.is_some()).collect(),
                    instructions: self.finish_instr_scratch(func_instructions),
                    source_file: self.source_file.clone(),
                    global_id: next_global_fn_id(),
                    declared_local_mode: effective_declared,
                    param_types: closure.params.iter().map(|p| p.param_type.clone()).collect(),
                    // `function( x ) returntype="numeric" { … }` — the attribute
                    // parses into the closure's metadata list, so a closure's
                    // declared return type is enforceable (and reportable) just
                    // like a named function's. Was hardcoded `None`.
                    return_type: closure
                        .metadata
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case("returntype"))
                        .map(|(_, v)| v.clone()),
                    param_annotations: closure.params.iter().map(|p| p.annotations.clone()).collect(),
                    param_defaults: closure.params.iter().map(cfml_compiler::param_metadata_default).collect(),
                    is_component_method: false,
                    access: cfml_common::dynamic::CfmlAccess::Public,
                    metadata: Vec::new(),
                    is_generated_accessor: false,
                    output_suppressed: false,
                    is_template_frame: false,
            chain_tier: 0,
            slot_names: Vec::new(),
                };

                let global_id = bc_func.global_id as usize;
                self.push_function(bc_func);
                instructions.push(BytecodeOp::DefineFunction(global_id));
                self.current_fn_local_mode = prev_fn_local_mode;
                self.local_scope_depth -= 1;
            }
            Expression::ArrowFunction(arrow) => {
                // Arrow functions inherit enclosing function's mode too
                // (they have no attribute syntax of their own).
                let arrow_effective = self.current_fn_local_mode;
                let prev_fn_local_mode = self.current_fn_local_mode;
                self.current_fn_local_mode = arrow_effective;
                // A closure/arrow body owns a `local` scope, exactly like a
                // declared function's. Tracked SEPARATELY from `function_depth`
                // (which closures deliberately do not bump — it also gates the
                // `variables.foo` → LoadVariablesKey peephole, and changing that
                // for closure bodies broke `attributes` resolution inside a
                // cfthread body nested in a custom tag).
                self.local_scope_depth += 1;
                // Function boundary: isolate finally/loop stacks for the body.
                let saved_finally = std::mem::take(&mut self.finally_stack);
        let saved_open_tries = std::mem::take(&mut self.open_tries);
        let saved_catch_region_finally = std::mem::take(&mut self.catch_region_finally);
                let saved_loops = std::mem::take(&mut self.loop_stack);
                let saved_tag_pairs = std::mem::take(&mut self.tag_pair_stack);
        let saved_catch_vars = std::mem::take(&mut self.catch_var_stack);
                let mut func_instructions = self.take_instr_scratch();
                // Emit default parameter value preamble for arrow functions.
                // Uses JumpIfArgPresent (arguments-scope presence) for the same
                // reason as closures/named functions — see GitHub #255 / #240.
                for (idx, param) in arrow.params.iter().enumerate() {
                    if let Some(ref default_expr) = param.default {
                        let jump_idx = func_instructions.len();
                        func_instructions.push(BytecodeOp::JumpIfArgPresent(Name::from(&param.name), 0, idx as u32));
                        self.compile_expression(default_expr, &mut func_instructions);
                        // Bind the default as a supplied argument would be (`ApplyParamDefault`):
                        // the param's local plus its `arguments` entry, WITHOUT reading the param
                        // back by bare name (a param named after a scope, `function f( cookie =
                        // "D" )`, would read the live scope — GH #312) and without naming
                        // `arguments` (which would force the function onto the eager path).
                        func_instructions.push(BytecodeOp::ApplyParamDefault(Name::from(&param.name), idx as u32));
                        // Type-check the applied default (see compile_function_decl).
                        if declared_type_is_checkable(param.param_type.as_deref()) {
                            func_instructions.push(BytecodeOp::ValidateParamType(idx));
                        }
                        func_instructions[jump_idx] =
                            BytecodeOp::JumpIfArgPresent(Name::from(&param.name), func_instructions.len(), idx as u32);
                    }
                }
                // The body expression is the function's one statement.
                let saved_cov_line = self.cov_arrow_body(&arrow.body_location, &mut func_instructions);
                self.compile_expression(&arrow.body, &mut func_instructions);
                self.cov_line_leave(saved_cov_line);
                func_instructions.push(BytecodeOp::Return);
                self.finally_stack = saved_finally;
        self.open_tries = saved_open_tries;
        self.catch_region_finally = saved_catch_region_finally;
                self.loop_stack = saved_loops;
                self.tag_pair_stack = saved_tag_pairs;
        self.catch_var_stack = saved_catch_vars;

                let func_name = format!("__arrow_{}", self.program.functions.len());
                let bc_func = BytecodeFunction {
                    name: func_name.clone(),
                    params: arrow.params.iter().map(|p| p.name.clone()).collect(),
                    param_keys: Default::default(),
                    name_shared: Default::default(),
                    source_file_shared: Default::default(),
                    args_needed: Default::default(),
                    rebinds_param: Default::default(),
                    args_never_escapes: Default::default(),
                    local_may_escape: Default::default(),
                    params_marker: Default::default(),
                    cfc_body: Default::default(),
                    source_file_value: Default::default(),
                    required_params: arrow.params.iter().map(|p| p.required).collect(),
                    has_default: arrow.params.iter().map(|p| p.default.is_some()).collect(),
                    instructions: self.finish_instr_scratch(func_instructions),
                    source_file: self.source_file.clone(),
                    global_id: next_global_fn_id(),
                    declared_local_mode: arrow_effective,
                    param_types: arrow.params.iter().map(|p| p.param_type.clone()).collect(),
                    return_type: None,
                    param_annotations: arrow.params.iter().map(|p| p.annotations.clone()).collect(),
                    param_defaults: arrow.params.iter().map(cfml_compiler::param_metadata_default).collect(),
                    is_component_method: false,
                    access: cfml_common::dynamic::CfmlAccess::Public,
                    metadata: Vec::new(),
                    is_generated_accessor: false,
                    output_suppressed: false,
                    is_template_frame: false,
            chain_tier: 0,
            slot_names: Vec::new(),
                };

                let global_id = bc_func.global_id as usize;
                self.push_function(bc_func);
                instructions.push(BytecodeOp::DefineFunction(global_id));
                self.current_fn_local_mode = prev_fn_local_mode;
                self.local_scope_depth -= 1;
            }
            Expression::This(_) => {
                instructions.push(BytecodeOp::LoadLocal(Name::intern("this")));
            }
            Expression::Super(_) => {
                instructions.push(BytecodeOp::LoadSuper);
            }
            Expression::StringInterpolation(interp) => {
                if interp.parts.is_empty() {
                    instructions.push(BytecodeOp::str(String::new()));
                } else if interp.parts.len() == 1 {
                    // Single-part interpolation: a quoted string whose ENTIRE
                    // content is one `#expr#` (or one literal). Lucee/ACF/BoxLang
                    // preserve the expression's native value/type here — e.g.
                    // `"#someStruct#"` IS the struct, not a stringified copy.
                    // Skip the empty-string Concat coercion. Multi-part
                    // interpolation below keeps the string-concat semantics.
                    self.compile_expression(&interp.parts[0], instructions);
                } else {
                    // Compile first part
                    self.compile_expression(&interp.parts[0], instructions);
                    // Convert to string via Concat with empty string if needed
                    if !matches!(&interp.parts[0], Expression::Literal(Literal { value: LiteralValue::String(_), .. })) {
                        instructions.push(BytecodeOp::str(String::new()));
                        instructions.push(BytecodeOp::Concat);
                    }
                    // Concat remaining parts
                    for part in &interp.parts[1..] {
                        self.compile_expression(part, instructions);
                        instructions.push(BytecodeOp::Concat);
                    }
                }
            }
            Expression::Elvis(elvis) => {
                // Elvis operator: left ?: right
                // Eval left, if not null use it, otherwise eval right
                // JumpIfNotNull peeks without popping, so no Dup needed
                //
                // Lucee's `?:` absorbs ANY exception raised while evaluating the
                // left operand — not merely an undefined read — so a defensive
                // one-liner like `getBaseTagData(n, i).attributes.marker ?: "d"`
                // yields the default when the CALL throws. Tolerant member reads
                // alone are not enough: the throw can come from a function call
                // anywhere inside the operand, including nested in an argument
                // (`len(boom()) ?: "d"`). Guard the whole operand with the
                // try/catch pair and route the exception path to the default.
                // GH #329. (The `?:`-less form still propagates — the guard
                // covers the left operand only.)
                let fallible = !Self::elvis_left_is_infallible(&elvis.left);
                // Coverage: `left` counts a value that was there, `right` the default running
                // (left null, or left raised).
                let probes = self.cov_elvis_probes(elvis);
                let try_start_idx = instructions.len();
                if fallible {
                    instructions.push(BytecodeOp::TryStart(0)); // placeholder -> handler
                }

                // Use TryLoadLocal for simple identifiers (undefined vars → Null, not error)
                if let Expression::Identifier(ref ident) = *elvis.left {
                    instructions.push(BytecodeOp::TryLoadLocal(Name::from(&ident.name)));
                } else if matches!(
                    *elvis.left,
                    Expression::MemberAccess(_) | Expression::ArrayAccess(_)
                ) {
                    // `a.b.c ?: d` must read a missing member/link as Null (so the
                    // default applies) rather than throwing on the genuine miss.
                    self.compile_member_read_tolerant(&elvis.left, instructions);
                } else {
                    self.compile_expression(&elvis.left, instructions);
                }
                if fallible {
                    instructions.push(BytecodeOp::TryEnd);
                }

                if let Some((file, left_site, _)) = probes {
                    instructions.push(BytecodeOp::CoverageNotNull(file, left_site));
                }
                let jump_idx = instructions.len();
                instructions.push(BytecodeOp::JumpIfNotNull(0)); // placeholder -> end
                // Left is null: pop the null and fall through to the default.
                instructions.push(BytecodeOp::Pop);
                let jump_to_default = if fallible {
                    // Skip the exception handler on the null path.
                    let idx = instructions.len();
                    instructions.push(BytecodeOp::Jump(0)); // placeholder -> default
                    // Exception handler. The unwind truncated the operand stack to
                    // the TryStart depth and pushed the exception value; drop it and
                    // evaluate the default in its place.
                    instructions[try_start_idx] = BytecodeOp::TryStart(instructions.len());
                    instructions.push(BytecodeOp::Pop);
                    Some(idx)
                } else {
                    None
                };
                if let Some(idx) = jump_to_default {
                    instructions[idx] = BytecodeOp::Jump(instructions.len());
                }
                if let Some((file, _, right_site)) = probes {
                    instructions.push(BytecodeOp::CoverageHit(file, right_site));
                }
                self.compile_expression(&elvis.right, instructions);
                instructions[jump_idx] = BytecodeOp::JumpIfNotNull(instructions.len());
            }
            Expression::NamedArgument(named) => {
                // Named arguments are handled at the call site; if we get here
                // in a non-call context, just compile the value
                self.compile_expression(&named.value, instructions);
            }
            Expression::Spread(inner) => {
                // Spread in a general context just compiles the inner expression
                self.compile_expression(inner, instructions);
            }
            Expression::Empty => {
                instructions.push(BytecodeOp::Null);
            }
        }
    }
}

impl Default for CfmlCompiler {
    fn default() -> Self {
        Self::new()
    }
}

/// `a`, `local.x`, `arguments.rc.y`: a dotted path of plain identifiers, as the
/// AST a direct read of it would produce. `None` for anything else (an
/// expression, a bracket subscript, a literal word such as `true`).
fn plain_variable_path_expr(text: &str, location: &cfml_common::position::SourceLocation) -> Option<Expression> {
    let text = text.trim();
    let mut parts = text.split('.');
    let is_ident = |p: &str| {
        let mut cs = p.chars();
        matches!(cs.next(), Some(c) if c.is_ascii_alphabetic() || c == '_' || c == '$')
            && cs.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
    };
    let first = parts.next()?;
    if !is_ident(first)
        || ["true", "false", "null", "yes", "no"].iter().any(|w| first.eq_ignore_ascii_case(w))
    {
        return None;
    }
    let mut expr = Expression::Identifier(Identifier {
        name: first.to_string(),
        location: location.clone(),
    });
    for part in parts {
        if !is_ident(part) {
            return None;
        }
        expr = Expression::MemberAccess(Box::new(MemberAccess {
            object: Box::new(expr),
            member: part.to_string(),
            null_safe: false,
            location: location.clone(),
        }));
    }
    Some(expr)
}

/// Dedupe the string operands of a finished program against a process-wide,
/// bounded pool, so every compiled file shares ONE `Arc<String>` per spelling
/// instead of allocating its own. Scope keys, member names and small literals
/// repeat across a real application's thousands of templates ("variables",
/// "__name", column names, CSS class strings); before this pass each file's
/// compile re-allocated all of them, and on a warm Preside server the compiled
/// bytecode held ~97 MB with string operands a sizeable share.
///
/// Runs at the end of `compile()`, while the program still uniquely owns its
/// functions (`Arc::get_mut`); a function something else already shares is
/// left alone — sharing is an optimisation, never a requirement. The pool is
/// capped (`RUSTCFML_OPERAND_POOL_CAP`, default 65,536 spellings; `0`
/// disables) and only strings <= 96 bytes are pooled: long literals are
/// one-off template text, and the cap bounds the table on pathological
/// codebases. First-come wins, like the key interner.
fn pool_operand_strings(program: &mut BytecodeProgram) {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    type LitPool = HashMap<String, cfml_common::cfmstr::CfmString>;
    static POOL: OnceLock<Option<Mutex<(HashMap<String, std::sync::Arc<String>>, LitPool)>>> =
        OnceLock::new();
    static CAP: OnceLock<usize> = OnceLock::new();
    let cap = *CAP.get_or_init(|| {
        std::env::var("RUSTCFML_OPERAND_POOL_CAP")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(65_536)
    });
    let Some(pool) = POOL.get_or_init(|| (cap > 0).then(|| Mutex::new((HashMap::new(), HashMap::new())))) else {
        return;
    };
    let Ok(mut guard) = pool.lock() else { return };
    let (pool, lit_pool) = &mut *guard;
    let mut dedupe = |a: &mut std::sync::Arc<String>| {
        if a.len() > 96 {
            return;
        }
        if let Some(shared) = pool.get(a.as_str()) {
            *a = shared.clone();
        } else if pool.len() < cap {
            pool.insert((**a).clone(), a.clone());
        }
    };
    let mut dedupe_lit = |a: &mut cfml_common::cfmstr::CfmString| {
        if a.len() > 96 {
            return;
        }
        if let Some(shared) = lit_pool.get(a.as_str()) {
            *a = shared.clone();
        } else if lit_pool.len() < cap {
            lit_pool.insert((**a).clone(), a.clone());
        }
    };
    for func in &mut program.functions {
        let Some(f) = std::sync::Arc::get_mut(func) else { continue };
        for op in &mut f.instructions {
            match op {
                BytecodeOp::String(a) => dedupe_lit(a),
                BytecodeOp::UnsetPath(a) | BytecodeOp::Include(a) => dedupe(a),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod size_probe {
    //! PR-0 size probe (RustCFML performance plan). `BytecodeOp` is the icache
    //! cost: a 500-instruction function body at 64 B is 32 KB; shrinking the op
    //! (interned `u32` identifier ids instead of `String` payloads) targets L1.
    //!
    //! Run with: `cargo test -p cfml-codegen size_probe -- --nocapture`
    use super::*;
    use std::mem::size_of;

    #[test]
    fn report_sizes() {
        let op = size_of::<BytecodeOp>();
        eprintln!("size_of::<BytecodeOp>() = {op} B");
        assert!(
            op <= 24,
            "BytecodeOp grew to {op} B (ceiling 24 B: 64 B at the May 2026 probe, 48 B \
             after Phase 3.1 name interning, 32 B once the method write-back path \
             was boxed, 24 B with Arc<String> literals, i32 loop constants and a \
             single boxed NamedMethodCall — see known-issues §82). Every op pays \
             the widest variant's size, so this is a memory AND icache regression. \
             If intentional, justify and raise it."
        );
    }
}

#[cfg(test)]
mod slot_tests {
    use super::*;

    fn compile_named(src: &str, name: &str) -> BytecodeFunction {
        let ast = cfml_compiler::parser::Parser::new(src.to_string())
            .parse()
            .expect("parse");
        let program = CfmlCompiler::new().compile(ast);
        program
            .functions
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case(name))
            .expect("function present")
            .as_ref()
            .clone()
    }

    #[test]
    fn var_locals_get_slots() {
        let f = compile_named(
            "function sumTo(n) { var t = 0; for (var i = 1; i <= n; i++) { t = t + i; } return t; }",
            "sumTo",
        );
        assert_eq!(f.slot_names.len(), 2, "t and i should be slotted");
        assert!(f
            .instructions
            .iter()
            .any(|op| matches!(op, BytecodeOp::StoreSlot(..))));
        assert!(f
            .instructions
            .iter()
            .any(|op| matches!(op, BytecodeOp::IncrementSlot(..))));
        // Const-bound loops take the fused super-instruction — slot twin form.
        let g = compile_named(
            "function sumK() { var t = 0; for (var i = 1; i <= 100; i++) { t = t + i; } return t; }",
            "sumK",
        );
        assert!(g
            .instructions
            .iter()
            .any(|op| matches!(op, BytecodeOp::ForSlotStep(..))));
        // No leftover named twins for the slotted names.
        assert!(!f.instructions.iter().any(|op| matches!(
            op,
            BytecodeOp::DeclareLocal(_) | BytecodeOp::ForLoopStep(..)
        )));
    }

    #[test]
    fn closure_defining_fn_is_ineligible() {
        let f = compile_named(
            "function outer() { var t = 1; var cl = function() { return 2; }; return t; }",
            "outer",
        );
        assert!(f.slot_names.is_empty(), "DefineFunction disqualifies");
    }

    /// Stage 1.5: writes through the explicit `local.` prefix must not
    /// materialize/merge the whole `local` scope view. `local.i++` used to emit
    /// LoadLocal("local") + SetProperty + StoreLocal("local"), whose whole-scope
    /// merge also permanently deactivated the frame's slots.
    #[test]
    fn local_prefixed_member_writes_use_slots() {
        let f = compile_named(
            "function f() { local.i = 1; local.i++; local.t = 0; local.t += 2; return local.i; }",
            "f",
        );
        assert!(
            f.slot_names.iter().any(|n| n.lower() == "i")
                && f.slot_names.iter().any(|n| n.lower() == "t"),
            "local.i / local.t should be slotted, got {:?}",
            f.slot_names
        );
        // No whole-scope view load or merge left behind.
        assert!(
            !f.instructions.iter().any(|op| matches!(
                op,
                BytecodeOp::LoadLocal(n) | BytecodeOp::StoreLocal(n) if n.lower() == "local"
            )),
            "`local` scope view still materialized: {:?}",
            f.instructions
        );
        assert!(f
            .instructions
            .iter()
            .any(|op| matches!(op, BytecodeOp::StoreSlot(..))));
        assert!(f
            .instructions
            .iter()
            .any(|op| matches!(op, BytecodeOp::LoadSlotKey(..) | BytecodeOp::TryLoadSlotKey(..))));
    }

    /// A nested `local.a.b` write still needs the parent read + set, but the
    /// `local.a` link itself resolves through the frame (slot twin), never
    /// through a materialized scope copy.
    #[test]
    fn nested_local_prefixed_write_reads_frame_key() {
        let f = compile_named(
            "function f() { local.a = { b = 1 }; local.a.b++; return local.a.b; }",
            "f",
        );
        assert!(f.slot_names.iter().any(|n| n.lower() == "a"));
        assert!(!f.instructions.iter().any(|op| matches!(
            op,
            BytecodeOp::LoadLocal(n) | BytecodeOp::StoreLocal(n) if n.lower() == "local"
        )));
        assert!(f
            .instructions
            .iter()
            .any(|op| matches!(op, BytecodeOp::TryLoadSlotKey(..))));
    }

    #[test]
    fn scope_names_and_params_never_slotted() {
        let f = compile_named(
            "function f(p) { var request = 1; var p2 = p; return p2; }",
            "f",
        );
        assert!(f.slot_names.iter().all(|n| n.lower() != "request"));
        assert!(f.slot_names.iter().all(|n| n.lower() != "p"));
    }
}

/// A constant expression whose every evaluation yields an equal, fresh value:
/// a scalar literal, or an array / struct literal built only from such.
fn is_literal_expression(e: &Expression) -> bool {
    match e {
        Expression::Literal(_) => true,
        Expression::Array(a) => a.elements.iter().all(is_literal_expression),
        Expression::Struct(st) => st
            .pairs
            .iter()
            .all(|(k, v)| {
                // A bare key (`{a: 1}`) parses as an identifier but names the key;
                // it is not evaluated.
                (is_literal_expression(k) || matches!(k, Expression::Identifier(_)))
                    && is_literal_expression(v)
            }),
        _ => false,
    }
}

/// A pseudo-constructor statement that only stores a constant: `variables.x =
/// <literal>`, `this.x = <literal>` or a bare `x = <literal>` (a component-body
/// bare name is a `variables` key). Running it again on a fresh instance stores
/// an equal, fresh value — so it does not stop the body being declaration-only.
/// The component declares `output="false"` (or `no`/`0`): its pseudo-constructor
/// emits nothing, so literal text output there is a no-op.
fn component_output_disabled(component: &Component) -> bool {
    component.metadata.iter().any(|(k, v)| {
        k.eq_ignore_ascii_case("output")
            && ["false", "no", "0"].iter().any(|f| v.trim().eq_ignore_ascii_case(f))
    })
}

/// A `__writeText("literal")` statement — what the tag preprocessor emits for
/// template text between tags.
/// Is this top-level declaration a template class (compiled to a program of
/// its own) rather than the component the file defines? Never in a `.cfc`.
/// A `throw(...)` call whose arguments are all named, as the VM's throw intercept takes it:
/// message, type, detail, errorcode, extendedinfo, object, attributeCollection. An attribute
/// the source did not write is the empty string (it has no text to point at); the first of a
/// repeated name wins; a name that is not a throw attribute is dropped, as it always was.
fn throw_named_to_positional(call: &FunctionCall) -> Option<FunctionCall> {
    let Expression::Identifier(id) = &*call.name else { return None };
    if !id.name.eq_ignore_ascii_case("throw") || call.arguments.is_empty() {
        return None;
    }
    let mut named = Vec::new();
    for a in &call.arguments {
        let Expression::NamedArgument(n) = a else { return None };
        named.push(n);
    }
    let arguments = ["message", "type", "detail", "errorcode", "extendedinfo", "object", "attributecollection"]
        .iter()
        .map(|attr| {
            named.iter().find(|n| n.name.eq_ignore_ascii_case(attr)).map(|n| (*n.value).clone()).unwrap_or(Expression::Literal(Literal {
                value: LiteralValue::String(String::new()),
                location: cfml_common::position::SourceLocation::SYNTHETIC,
            }))
        })
        .collect();
    Some(FunctionCall { name: call.name.clone(), arguments, location: call.location })
}

fn is_template_class_decl(in_cfc: bool, cd: &ComponentDecl) -> bool {
    !in_cfc && cd.component.is_template_class
}

fn is_literal_text_output(st: &Statement) -> bool {
    let Statement::Expression(es) = st else { return false };
    let Expression::FunctionCall(fc) = &es.expr else { return false };
    matches!(fc.name.as_ref(), Expression::Identifier(id) if id.name.eq_ignore_ascii_case("__writeText"))
        && fc.arguments.len() == 1
        && matches!(&fc.arguments[0], Expression::Literal(Literal { value: LiteralValue::String(_), .. }))
}

/// Does this statement contain a `Statement::Include` anywhere below it?
/// Function/component declarations are skipped: an include inside a method body
/// runs at call time, not in the pseudo-constructor, so it never declares class
/// methods. Expressions are not descended into (a closure body's include is
/// likewise not a pseudo-constructor include when it runs).
fn stmt_contains_include(st: &Statement) -> bool {
    let any = |b: &[Statement]| b.iter().any(stmt_contains_include);
    match st {
        Statement::Include(_) => true,
        Statement::If(i) => {
            any(&i.then_branch)
                || i.else_if.iter().any(|e| any(&e.body))
                || i.else_branch.as_deref().is_some_and(any)
        }
        Statement::Switch(s) => {
            s.cases.iter().any(|c| any(&c.body)) || s.default_case.as_deref().is_some_and(any)
        }
        Statement::For(f) => {
            f.init.as_deref().is_some_and(stmt_contains_include) || any(&f.body)
        }
        Statement::ForIn(f) => any(&f.body),
        Statement::While(w) => any(&w.body),
        Statement::Do(d) => any(&d.body),
        Statement::Try(t) => {
            any(&t.body)
                || t.catches.iter().any(|c| any(&c.body))
                || t.finally_body.as_deref().is_some_and(any)
        }
        Statement::Output(o) => any(&o.body),
        _ => false,
    }
}

/// Can the set of methods a pseudo-constructor's `include`s declare differ
/// between instances of the class? True when any include's path is not a
/// literal (it can resolve to a different template per instance), or when any
/// include sits under control flow (`if`/loop/`switch`/`try` — it may run for
/// one instance and not another, GH #481). A literal include at the top level
/// of the body always runs and always pulls the same template, so it keeps the
/// shared per-class method table. `<cfoutput>` blocks are transparent: their
/// statements run unconditionally.
fn include_set_varies<'a>(body: impl Iterator<Item = &'a Statement>) -> bool {
    body.into_iter().any(|st| match st {
        Statement::Include(i) => !matches!(i.path, Expression::Literal(_)),
        Statement::Output(o) => include_set_varies(o.body.iter()),
        _ => stmt_contains_include(st),
    })
}

fn is_literal_scope_assignment(st: &Statement) -> bool {
    // A script-body `variables.a = 1;` parses as an expression statement holding
    // an assignment `BinaryOp`; the `Statement::Assignment` form comes from tags.
    if let Statement::Expression(es) = st {
        let Expression::BinaryOp(b) = &es.expr else { return false };
        if b.operator != BinaryOpType::Assign || !is_literal_expression(&b.right) {
            return false;
        }
        return match b.left.as_ref() {
            Expression::Identifier(id) => is_plain_bare_name(&id.name),
            Expression::MemberAccess(m) => !m.null_safe && is_scope_root(&m.object),
            _ => false,
        };
    }
    let Statement::Assignment(a) = st else { return false };
    if !matches!(a.operator, AssignOp::Equal) || !is_literal_expression(&a.value) {
        return false;
    }
    match &a.target {
        AssignTarget::Variable(name) => is_plain_bare_name(name),
        AssignTarget::StructAccess(obj, _) => is_scope_root(obj),
        AssignTarget::ArrayAccess(..) => false,
    }
}

/// A bare variable name that stores a key: not dotted, and not a scope name
/// (`variables = …`, `this = …` replace the scope rather than store into it).
fn is_plain_bare_name(name: &str) -> bool {
    !name.contains('.')
        && !["variables", "this", "local", "arguments", "super", "static"]
            .iter()
            .any(|r| name.eq_ignore_ascii_case(r))
}

/// `variables` or `this` as the root of a one-level member store.
fn is_scope_root(obj: &Expression) -> bool {
    match obj {
        Expression::This(_) => true,
        Expression::Identifier(id) => {
            id.name.eq_ignore_ascii_case("variables") || id.name.eq_ignore_ascii_case("this")
        }
        _ => false,
    }
}
