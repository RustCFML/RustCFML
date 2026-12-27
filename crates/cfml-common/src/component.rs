//! Component-instance facade (Phase C.1).
//!
//! A CFML component instance is currently represented as a marker
//! [`CfmlValue::Struct`] carrying the private `__variables` scope plus a
//! public-scope handle (`this`) or a class name (`__name`). Historically the
//! marker predicate was open-coded in several places
//! (`is_component_struct`/`is_component_backing`/inline `contains_key_ci`
//! checks). This module is the single source of truth for "is this value a
//! component?" and the entry point ([`CfmlValue::as_component`]) that later
//! phases grow into a full read/write facade over — eventually — a dedicated
//! `Instance` backing (Phase C.2+). During C.1 it is implemented purely over
//! the existing marker struct, so it is behaviour-preserving by construction.
//!
//! NOTE: the marker predicate here (`__variables` + (`this` | `__name`)) is the
//! *component* predicate only. Deliberately NOT folded in are the *different*
//! predicates that share the `__*` idiom but mean something else — a bare
//! `__variables`-only check, the `+ __is_super` super-marker, the `+ __java_shim`
//! / `+ __java_class` Java-shim family, and the `+ __properties` class-template
//! checks. Folding those would change behaviour; they are left to their own
//! (later, separate) treatment.

use crate::dynamic::{CfmlStruct, CfmlValue};

// ---------------------------------------------------------------------------
// Flyweight backing (`component-instance` feature — default-ON for native
// builds since v0.519.0; off for wasm targets).
//
// `ClassBlueprint` is built once per CFC and shared (Arc) across ALL instances;
// `Instance` is the thin per-instance value. The current marker-struct
// representation duplicates, per instance, two full scope maps each carrying an
// entry for every method plus the class metadata — those move onto the shared
// blueprint here. NOT yet wired to a `CfmlValue::Instance` variant or a producer
// (see COMPONENT_MODEL_PHASE_C2_PROTOTYPE.md, steps C.2.1/C.2.2); these types
// exist so the scaffolding compiles under the flag before that surgery.
// Minimal on purpose: parent chain / properties / static scope / rust_extends
// are deferred to the full C.2.
// ---------------------------------------------------------------------------

/// Shared handle to a flyweight instance. `CfmlValue::Instance` wraps one of
/// these; cloning it is an `Arc` refcount bump, and identity comparisons use
/// `Arc::ptr_eq` (revives the old `CfmlValue::Component` identity semantics).
#[cfg(feature = "component-instance")]
pub type InstanceRef = std::sync::Arc<parking_lot::RwLock<Instance>>;

/// 3B stage 1 — the per-class member **shape**: declared member name -> slot index.
///
/// This is the piece 3B was missing, and its absence is why the interpreter
/// inline-cache work (Fable §3.3) was measured dead at v0.577. `StructInner::shape_id`
/// looks like a hidden class but is drawn from a GLOBAL counter per struct instance at
/// construction, so it is an object *identity*: two instances of one class have
/// different ids, and a `(shape, index)` cache could therefore only hit when a call
/// site revisited the very same object — 38% of Preside reads, and 1.6% of writes.
///
/// A shape hung off [`ClassBlueprint`] fixes that by construction rather than by
/// convention: every instance of a class holds the same `Arc<ClassBlueprint>`, so they
/// necessarily agree on the shape and an index resolved against one instance is valid
/// for all of them. No transition table and no per-insert rehash — the shape is built
/// once, from the class's DECLARED members, and never mutates.
///
/// Coverage is why the static (transition-free) form is enough. Census of the
/// readyintelligence webroot, Preside core + site + extensions, 2026-08-22: 1,861 CFCs,
/// 1,137 `property … inject=` declarations over the 501 CFCs that use them = **2.27
/// declared members per class**. The runtime counter at `make_instance_value`
/// independently measured **2.3 data members per instance** (0.6 public + 1.7 private).
/// Those agree to two decimal places, so the declared set essentially IS the instance
/// state and the overflow map stays near-empty. Dynamic keys (WireBox mixins inject
/// both data and UDFs at runtime) still MUST fall back to it — that is not optional.
#[cfg(feature = "component-instance")]
#[derive(Debug, Default)]
pub struct Shape {
    /// Declared member name -> slot index, in declaration order. The `Key` is the
    /// interned case-insensitive key, so a probe is a hash compare with no folding.
    slots: indexmap::IndexMap<crate::key::Key, u32>,
}

#[cfg(feature = "component-instance")]
impl Shape {
    /// Build from the blueprint's `__properties` array (the declared
    /// `property name=…` list, already merged with inherited properties at
    /// inheritance-merge time — see `ClassBlueprint::properties`).
    pub fn from_properties(properties: Option<&CfmlValue>) -> Self {
        let mut slots = indexmap::IndexMap::new();
        if let Some(CfmlValue::Array(props)) = properties {
            for prop in props.iter() {
                if let Some(name) = prop
                    .as_cfml_struct()
                    .and_then(|ps| ps.get_ci("name"))
                    .map(|n| n.as_string())
                {
                    if name.is_empty() {
                        continue;
                    }
                    let next = slots.len() as u32;
                    // `entry` not `insert`: a child redeclaring an inherited property
                    // must keep the parent's index, or an index resolved against the
                    // parent's shape would point at the wrong slot.
                    slots.entry(crate::key::Key::new(&name)).or_insert(next);
                }
            }
        }
        Shape { slots }
    }

    /// Slot index for `name`, if it is a declared member. Case-insensitive.
    #[inline]
    pub fn slot_of(&self, name: &str) -> Option<u32> {
        self.slots.get(&crate::key::Key::new(name)).copied()
    }

    /// Number of declared member slots.
    #[inline]
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Declared member names in slot order.
    pub fn names(&self) -> impl Iterator<Item = &crate::key::Key> {
        self.slots.keys()
    }
}

/// One per CFC file. Immutable after build; `Arc`-shared across every instance
/// and request. Holds the class-invariant bulk (methods + metadata) that the
/// marker-struct representation currently copies into each instance.
#[cfg(feature = "component-instance")]
#[derive(Debug)]
pub struct ClassBlueprint {
    /// Dotted component name (`__name`).
    pub name: String,
    /// Source file the class was loaded from (super keying / heal rehoming).
    pub source_file: String,
    /// Shared method table (public + private), stored ONCE per class rather than
    /// duplicated into each instance's `this`/`variables` maps.
    pub methods: indexmap::IndexMap<String, std::sync::Arc<crate::dynamic::CfmlFunction>>,
    /// Per-method access modifier, for gating EXTERNAL calls (the Lucee rule:
    /// all methods visible in both scopes, but only public/remote callable from
    /// outside `this`/`super`).
    pub method_access: rustc_hash::FxHashMap<String, crate::dynamic::CfmlAccess>,
    /// The class-invariant metadata blob (reuses the existing per-class shape).
    pub metadata: CfmlValue,
    /// The method table as a shared `Arc<ValueMap>` of `name -> Function`, ready to
    /// hang off the instance data maps via [`CfmlStruct::set_method_table`]. This is
    /// the mechanism that lets unscoped sibling-method resolution and `this.method`
    /// dispatch find methods without copying them per instance: `get_ci` on a data
    /// map falls through to this table on a miss. Built once per class.
    pub method_values: std::sync::Arc<crate::dynamic::ValueMap>,
    /// Lazily-built full `getMetadata()` result (name/extends/functions/properties/
    /// implements), cached once per class (Phase C.3 Slice 5). Filled on the first
    /// `getMetadata(instance)` via the same builder the marker path uses, so the
    /// output matches exactly. `None` until first requested.
    pub metadata_cache: parking_lot::RwLock<Option<CfmlValue>>,
    /// The dotted type identifiers this class satisfies for `isInstanceOf` / typed
    /// argument validation: own name + resolved superclass chain + interface lists
    /// (Phase C.3 Slice 5). Precomputed once from the finished marker via the free
    /// [`type_identifiers`] so `Instance::type_identifiers` no longer under-reports.
    pub type_ids: Vec<String>,
    /// The shared per-class `static` scope (`__variables.__static`), if the class
    /// declares one (Phase C.3 Slice 5). Held as the original (Arc-backed) struct so
    /// every instance's methods see the SAME static store and mutations persist
    /// across instances. Injected into the method frame as `__static` at dispatch.
    pub static_scope: Option<CfmlValue>,
    /// The immediate parent's super-dispatch struct (marker `__super`: a
    /// `__is_super`-tagged struct carrying the parent's methods), captured once per
    /// class (Phase C.3 Slice 5). `super.method()` inside an instance method pushes
    /// this (or the level-specific entry from [`super_map`](Self::super_map)) and
    /// reuses the existing `__is_super` dispatch, which binds `this` to the live
    /// child instance from the frame.
    pub super_handle: Option<CfmlValue>,
    /// Per-defining-source parent structs (marker `__super_map`: source_file ->
    /// parent super struct) for multi-level `super` resolution — `super` resolves
    /// relative to the DEFINING class of the executing method (Phase C.3 Slice 5).
    pub super_map: Option<CfmlValue>,
    /// The marker `__source_names` map (source_file -> logical dotted name recorded
    /// at inheritance-merge time). Needed so an unqualified `new X()` executed
    /// inside an instance method resolves relative to the DEFINING class's
    /// mapping-qualified package (GH #229/#237 + the mapping-prefix specs). Absent
    /// for a class with no inheritance.
    pub source_names: Option<CfmlValue>,
    /// The marker `__properties` array (declared `property name=…` list, including
    /// inherited). Used by `serializeJSON` to include accessor-property values that
    /// live only in the private `variables` scope — default-only and inherited
    /// properties (GH #267). Absent for a component with no declared properties.
    pub properties: Option<CfmlValue>,
    /// The Rust-class parent name (marker `__rust_extends`) for a CFC declaring
    /// `extends="rust:Name"`. Class-invariant (the parent CLASS is the same for
    /// every instance), so it lives on the blueprint; the per-instance parent
    /// OBJECT lives on [`Instance::native_parent`]. Needed so an in-`init()`
    /// `super(args)` (`CallRustSuperCtor`) can reconstruct the parent with args.
    /// `None` for a pure-CFC class.
    pub rust_extends: Option<String>,
    /// 3B stage 1 — the per-class member shape (see [`Shape`]). Shared by every
    /// instance of this class because the blueprint itself is, which is exactly the
    /// property `StructInner::shape_id` could never provide.
    pub shape: std::sync::Arc<Shape>,
}

/// Thin, per-instance value. Revives `CfmlValue::Component` conceptually as an
/// `Arc<RwLock<Instance>>` with real `Arc::ptr_eq` identity.
#[cfg(feature = "component-instance")]
pub struct Instance {
    /// Shared blueprint — zero per-instance copy.
    pub class: std::sync::Arc<ClassBlueprint>,
    /// Public DATA members only (Lucee `_data`); no methods, no `__*` metadata.
    /// 3B-S0: `pub(crate)`, NOT `pub`. The accessor layer below is the only way in
    /// from outside this crate, so the compiler — not a convention — is what keeps the
    /// by-name channels enumerable for 3B-S2. Widening this back to `pub` silently
    /// reopens the hazard that cost slot-locals two infinite-loop hunts.
    pub(crate) this_members: CfmlStruct,
    /// Private DATA members only (Lucee `shadow`); independent map (see §core).
    pub(crate) variables_members: CfmlStruct,
    /// Logical identity for `duplicate()` disambiguation / fluent-chain guards.
    pub instance_id: u64,
    /// Per-instance native (Rust-class) parent for a CFC `extends="rust:Name"` —
    /// the live `NativeObject` holding THIS instance's parent state (marker
    /// `__super`). Per-instance (NOT on the shared blueprint) so each instance has
    /// independent parent state; `super.method()`, unresolved-method fall-through,
    /// and `this.X` property get/set all route through it. `None` for a pure-CFC
    /// class. Interior mutability via the outer `RwLock<Instance>` lets an
    /// in-`init()` `super(args)` (`CallRustSuperCtor`) replace it.
    pub native_parent: Option<CfmlValue>,
    /// The component name AS WRITTEN where this instance was created (`new X()`
    /// / `createObject("component", "X")`), when it differs from the class's
    /// full name. Lucee reports it in "Component [X] has no accessible Member"
    /// and `isInstanceOf(obj, "X")` accepts it (GH #452). `None` ⇒ the class name.
    pub call_name: Option<std::sync::Arc<str>>,
}

// `CfmlStruct` has no `Debug` impl (the outer `CfmlValue` Debug is hand-rolled),
// so `Instance` can't derive it. Hand-roll a shallow form — class name + id,
// without recursing into the data maps — mirroring the concise style used for
// `NativeObject`.
#[cfg(feature = "component-instance")]
impl std::fmt::Debug for Instance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Instance")
            .field("class", &self.class.name)
            .field("instance_id", &self.instance_id)
            .finish_non_exhaustive()
    }
}

#[cfg(feature = "component-instance")]
impl Instance {
    /// The dotted type identifiers this instance satisfies (own name + superclass
    /// chain + interface lists), precomputed on the blueprint at produce time (see
    /// the free [`type_identifiers`]). Used by `isInstanceOf` / typed-argument
    /// validation.
    pub fn type_identifiers(&self) -> Vec<String> {
        self.class.type_ids.clone()
    }
}

// ---------------------------------------------------------------------------
// Phase C.3 — Slice 2: the `Instance` producer.
//
// Partition a *finished* marker instance (post-init, post-inheritance) into the
// flyweight form: the class-invariant bulk (methods + metadata) onto a shared
// `ClassBlueprint`, the per-instance user DATA into two data-only maps.
//
// The producer is the §5.1 "data-loss landmine" and the §5.2/C.2.3 self-reference
// audit in `C2planDoc.md`, so the routing rules are load-bearing:
//   * DATA vs bookkeeping is decided by the EXACT reserved set
//     (`is_reserved_component_key`), NEVER by a `starts_with("__")` prefix. `__`/
//     `___` are legal identifiers frameworks use for real data (FW/1 AOP's
//     `___doReverse`); a prefix test would DISCARD them — strictly worse than the
//     marker path's hiding.
//   * Methods move to the shared blueprint (not copied per instance).
//   * A data member that is the marker itself (the classic `variables[classname]
//     = this` self-reference) is retargeted to the live instance handle rather
//     than retained as a stale marker clone.
//
// Feature-gated OFF by default; wired at instantiation finalize in `cfml-vm`.
// The VM owns the per-`__source_file` blueprint cache and calls
// [`make_instance_value`].
// ---------------------------------------------------------------------------

#[cfg(feature = "component-instance")]
impl ClassBlueprint {
    /// Build the class-invariant blueprint from a finished marker instance.
    ///
    /// Collects the shared method table (public + private, deduped by name) plus
    /// the class name / source file / metadata blob. Everything read here is
    /// invariant across instances of the class, so the producer `Arc`-shares the
    /// result via its per-`__source_file` cache. Per-instance DATA is deliberately
    /// NOT read here — it belongs to [`Instance::from_marker`].
    pub fn from_marker(marker: &CfmlStruct) -> ClassBlueprint {
        use crate::dynamic::{CfmlFunction, CfmlAccess};
        let mut methods: indexmap::IndexMap<String, std::sync::Arc<CfmlFunction>> =
            indexmap::IndexMap::new();
        let mut method_access: rustc_hash::FxHashMap<String, CfmlAccess> =
            rustc_hash::FxHashMap::default();
        let mut name = String::new();
        let mut source_file = String::new();
        let mut metadata = CfmlValue::Null;

        // Helper: harvest Function values from a scope's DATA map AND its shared
        // method table (the marker-path per-class flyweight, v0.506/507, keeps the
        // methods in the table rather than the map — a map-only read would find
        // ZERO methods on a finished instance).
        let mut harvest = |scope: &CfmlStruct| {
            scope.with_read(|m| {
                for (k, v) in m.iter() {
                    if let CfmlValue::Function(f) = v {
                        method_access
                            .entry(k.to_ascii_lowercase())
                            .or_insert_with(|| f.access.clone());
                        methods.entry(k.as_str().to_string()).or_insert_with(|| f.clone());
                    }
                }
            });
            if let Some(table) = scope.method_table() {
                for (k, v) in table.iter() {
                    if let CfmlValue::Function(f) = v {
                        method_access
                            .entry(k.to_ascii_lowercase())
                            .or_insert_with(|| f.access.clone());
                        methods.entry(k.as_str().to_string()).or_insert_with(|| f.clone());
                    }
                }
            }
        };
        // Public (top-level) scope, then the private `__variables` scope. §core
        // surfaces the full method set in both scopes, so the public view is
        // normally complete; the private sweep is defensive (a private-only method).
        harvest(marker);
        if let Some(CfmlValue::Struct(vars)) = marker.get_ci("__variables") {
            harvest(&vars);
        }
        marker.with_read(|m| {
            if let Some(CfmlValue::String(n)) = m.get("__name") {
                name = n.to_string();
            }
            if let Some(CfmlValue::String(sf)) = m.get("__source_file") {
                source_file = sf.to_string();
            }
            if let Some(md) = m.get("__metadata") {
                metadata = md.clone();
            }
        });

        // Materialize the method table once as an Arc<ValueMap> of Function values,
        // ready to share onto every instance's data maps (set_method_table).
        let mut mv = crate::dynamic::ValueMap::default();
        for (k, f) in &methods {
            mv.insert(k.clone(), CfmlValue::Function(f.clone()));
        }

        let type_ids = type_identifiers(marker);

        // The shared per-class static scope lives at `__variables.__static`; capture
        // the original Arc-backed struct so every instance shares it.
        let static_scope = match marker.get_ci("__variables") {
            Some(CfmlValue::Struct(vars)) => vars.get_ci("__static"),
            _ => None,
        };

        // Super-dispatch handles (reserved keys, captured before they are dropped
        // from the data maps) — reused by the marker `__is_super` dispatch path.
        // A NativeObject `__super` (a `rust:` parent) is DELIBERATELY excluded here:
        // it holds PER-INSTANCE parent state and must not be shared across all
        // instances via the blueprint. It is captured per-instance on
        // `Instance::native_parent` instead; the blueprint records only the parent
        // CLASS name (`rust_extends`) so `super(args)` can reconstruct it.
        let super_handle = match marker.get_ci("__super") {
            Some(CfmlValue::NativeObject(_)) => None,
            other => other,
        };
        let super_map = marker.get_ci("__super_map");
        let source_names = marker.get_ci("__source_names");
        let properties = marker.get_ci("__properties");
        let rust_extends = match marker.get_ci("__rust_extends") {
            Some(CfmlValue::String(n)) => Some(n.to_string()),
            _ => None,
        };

        blueprint_census::note_built(&source_file);
        ClassBlueprint {
            name,
            source_file,
            methods,
            method_access,
            metadata,
            method_values: std::sync::Arc::new(mv),
            metadata_cache: parking_lot::RwLock::new(None),
            type_ids,
            static_scope,
            super_handle,
            super_map,
            source_names,
            shape: std::sync::Arc::new(Shape::from_properties(properties.as_ref())),
            properties,
            rust_extends,
        }
    }
}

#[cfg(feature = "component-instance")]
impl Drop for ClassBlueprint {
    fn drop(&mut self) {
        blueprint_census::note_dropped(&self.source_file);
    }
}

/// Diagnostics: how many `ClassBlueprint`s are alive, and how many per class.
/// Off unless `RUSTCFML_CACHE_CENSUS` is set (one env read per process); the
/// counters answer "one blueprint per class, or one per class per generation?"
/// which the heap profiler cannot (it sees the bytes, not the duplication).
#[cfg(feature = "component-instance")]
pub mod blueprint_census {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Mutex, OnceLock};

    static BUILT: AtomicUsize = AtomicUsize::new(0);
    static LIVE: AtomicUsize = AtomicUsize::new(0);
    static PER_CLASS: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);
    static REGISTRY: Mutex<Vec<std::sync::Weak<super::ClassBlueprint>>> = Mutex::new(Vec::new());

    /// Remember a blueprint (weakly) so the census can size what the live ones
    /// hold. Dead entries are pruned on each registration past 4,096.
    pub fn register(bp: &std::sync::Arc<super::ClassBlueprint>) {
        if !enabled() {
            return;
        }
        let mut g = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        if g.len() > 4096 {
            g.retain(|w| w.strong_count() > 0);
        }
        g.push(std::sync::Arc::downgrade(bp));
    }

    /// Every blueprint still alive.
    pub fn live_blueprints() -> Vec<std::sync::Arc<super::ClassBlueprint>> {
        let g = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        g.iter().filter_map(|w| w.upgrade()).collect()
    }

    fn enabled() -> bool {
        static E: OnceLock<bool> = OnceLock::new();
        *E.get_or_init(|| std::env::var("RUSTCFML_CACHE_CENSUS").is_ok())
    }

    pub(super) fn note_built(source_file: &str) {
        if !enabled() {
            return;
        }
        BUILT.fetch_add(1, Ordering::Relaxed);
        LIVE.fetch_add(1, Ordering::Relaxed);
        let mut g = PER_CLASS.lock().unwrap_or_else(|e| e.into_inner());
        *g.get_or_insert_with(HashMap::new)
            .entry(source_file.to_string())
            .or_insert(0) += 1;
    }

    pub(super) fn note_dropped(source_file: &str) {
        if !enabled() {
            return;
        }
        LIVE.fetch_sub(1, Ordering::Relaxed);
        let mut g = PER_CLASS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = g.as_mut() {
            if let Some(n) = m.get_mut(source_file) {
                *n = n.saturating_sub(1);
            }
        }
    }

    /// `(built_total, live, distinct_classes_live, max_live_for_one_class)`.
    pub fn snapshot() -> (usize, usize, usize, usize) {
        let g = PER_CLASS.lock().unwrap_or_else(|e| e.into_inner());
        let (distinct, max) = g
            .as_ref()
            .map(|m| {
                let live: Vec<usize> = m.values().copied().filter(|&n| n > 0).collect();
                (live.len(), live.iter().copied().max().unwrap_or(0))
            })
            .unwrap_or((0, 0));
        (
            BUILT.load(Ordering::Relaxed),
            LIVE.load(Ordering::Relaxed),
            distinct,
            max,
        )
    }
}

#[cfg(feature = "component-instance")]
impl Instance {
    /// Partition a finished marker instance into the flyweight two-map form.
    ///
    /// **§5.1 data-loss landmine:** the DATA/bookkeeping split is by the EXACT
    /// reserved set ([`is_reserved_component_key`]), NEVER by a `starts_with("__")`
    /// prefix. A user/framework `__`/`___` member is ordinary DATA and MUST land in
    /// the data maps. Methods (shared on the blueprint) and the `this`/`super`
    /// scope handles (re-derived, not data) are also excluded from the data maps.
    pub fn from_marker(
        marker: &CfmlStruct,
        class: std::sync::Arc<ClassBlueprint>,
        instance_id: u64,
    ) -> Instance {
        // ONE pass over the marker under one read lock: the data partition,
        // the `__variables` handle and a native
        // parent are all read from the same map, and separate probes for each
        // took four extra locks per construction (GH #425).
        let mut native_parent: Option<CfmlValue> = None;
        let mut vars_struct: Option<CfmlStruct> = None;
        let this_data = marker.with_read(|m| {
            let mut data = crate::dynamic::ValueMap::default();
            for (k, v) in m.iter() {
                if matches!(v, CfmlValue::Function(_)) {
                    continue; // method → shared blueprint
                }
                if is_reserved_component_key(k) {
                    // Engine bookkeeping → blueprint / typed Instance fields.
                    // Keys are stored case-folded, so exact compares suffice.
                    let ks = k.as_str();
                    if ks == "__variables" {
                        if let CfmlValue::Struct(vs) = v {
                            vars_struct = Some(vs.clone());
                        }
                    } else if ks == "__super" {
                        // A `rust:` extends yields a NativeObject under `__super`
                        // (per-instance parent state). A CFML super struct is
                        // class-invariant and lives on the blueprint instead.
                        if matches!(v, CfmlValue::NativeObject(_)) {
                            native_parent = Some(v.clone());
                        }
                    }
                    continue;
                }
                if k.eq_ignore_ascii_case("this") || k.eq_ignore_ascii_case("super") {
                    continue; // scope handle, re-derived on dispatch (not data)
                }
                data.insert(k.clone(), v.clone());
            }
            data
        });
        // UNTRACKED: owned by the Instance's Arc (see `partition_data_map`).
        let this_members = CfmlStruct::new_untracked(this_data);
        let variables_members = match vars_struct {
            Some(vars) => partition_data_map(&vars),
            // Untracked, like `partition_data_map`'s output — owned by the Instance
            // Arc, never an independent cycle-GC candidate.
            None => CfmlStruct::empty_untracked(),
        };
        // Hang the shared blueprint method table off BOTH data maps so `get_ci`
        // falls through to methods on a data miss — this is what makes `this.foo()`,
        // unscoped `foo()`, and `variables.foo()` dispatch resolve without copying
        // the method wrappers per instance. Data members still shadow (map wins in
        // `get_ci`). Enumeration (`iter()`) is map-only, so introspection stays
        // data-clean (Slice 4).
        this_members.set_method_table(class.method_values.clone());
        variables_members.set_method_table(class.method_values.clone());
        // Re-attach the shared per-class `static` scope under the private scope so
        // `find_static_scope` (`variables.__static`) resolves `static.X` reads/writes
        // inside methods. Shared Arc → mutations persist across instances. It is a
        // reserved key, so it never surfaces in public enumeration (which reads
        // `this_members`).
        if let Some(ref stat) = class.static_scope {
            variables_members.insert("__static".to_string(), stat.clone());
        }
        // Live `variables.this` alias (Lucee/ACF parity): the private scope carries
        // a WEAK back-edge to the public `this` scope, so `variables.this.x = v` and
        // `StructAppend(variables.this, fns)` reach the public members and
        // `StructKeyExists(variables, "this")` is true (Wheels Plugins mixin
        // injection). Weak ⇒ no Arc cycle ⇒ no per-request leak — the same mechanism
        // the marker path used, reused here rather than a strong self-reference.
        variables_members.set_this_alias_if_changed(&this_members);
        Instance {
            class,
            this_members,
            variables_members,
            instance_id,
            native_parent,
            call_name: None,
        }
    }

    /// The name this instance was created under (see [`Instance::call_name`]).
    pub fn call_name(&self) -> &str {
        self.call_name.as_deref().unwrap_or(&self.class.name)
    }

    // ================= 3B stage 0 — member-access encapsulation =================
    //
    // `this_members` / `variables_members` used to be poked as public fields from 30
    // sites outside this module. Stage 3B replaces them with a per-class shape plus a
    // `Vec<CfmlValue>` of slots (see PERFORMANCE_ROADMAP.md Part 3B), and the hazard
    // that work inherits from slot-locals (v0.584/585) is stated there as an invariant:
    //
    //   ANY code that reads or writes members BY NAME cannot see slot storage.
    //
    // Slot-locals paid for that lesson with two infinite-loop hunts. So the point of
    // this layer is NOT tidiness — it is to make every by-name channel into the
    // instance a named, greppable method instead of an anonymous field borrow, so that
    // S2 has an enumerable list of sites to convert rather than a whole-tree audit.
    //
    // Accessors come in two grades, and the distinction is the whole point:
    //   * NARROW  (`set_public_member`, `public_entries`, …) — the operation is fully
    //     described, so S2 can reimplement it against slots with no caller change.
    //   * ESCAPING (`*_map_handle`) — hands the raw backing map to a caller that then
    //     does anything it likes with it. These CANNOT be transparently reimplemented
    //     and every one must be revisited in S2. They are named `_map_handle` so
    //     `rg 'map_handle'` is exactly the S2 worklist.

    /// Public (`this`) DATA members, by value.
    #[inline]
    pub fn public_entries(&self) -> crate::dynamic::ValueMap {
        self.this_members.snapshot()
    }

    /// Private (`variables`) DATA members, by value.
    #[inline]
    pub fn private_entries(&self) -> crate::dynamic::ValueMap {
        self.variables_members.snapshot()
    }

    /// Write a public (`this`) data member. Returns the previous value, if any.
    #[inline]
    pub fn set_public_member(
        &self,
        name: impl crate::dynamic::IntoKey,
        value: CfmlValue,
    ) -> Option<CfmlValue> {
        self.this_members.insert(name, value)
    }

    /// Is `name` present as a public (`this`) member? Case-insensitive.
    #[inline]
    pub fn has_public_member(&self, name: &str) -> bool {
        self.this_members.contains_key_ci(name)
    }

    /// Delete `name` from the public (`this`) members. Case-insensitive.
    #[inline]
    pub fn remove_public_member(&self, name: &str) -> Option<CfmlValue> {
        self.this_members.remove_ci(name)
    }

    /// Delete `name` from the private (`variables`) members. Case-insensitive.
    #[inline]
    pub fn remove_private_member(&self, name: &str) -> Option<CfmlValue> {
        self.variables_members.remove_ci(name)
    }

    /// Drop every data member in both scopes. Used by cycle-GC when it breaks a
    /// detected cycle: the instance stays alive but stops retaining its members.
    #[inline]
    pub fn clear_all_members(&self) {
        self.this_members.with_write(|m| m.clear());
        self.variables_members.with_write(|m| m.clear());
    }

    /// 🚨 **ESCAPING ACCESSOR — S2 worklist.** Hands out the raw public-member map, so
    /// the caller can subsequently read and write it BY NAME, outside anything this
    /// type can intercept. Kept because several callers legitimately need the map as a
    /// *scope* (it is pushed as `this` into a call frame). When 3B-S2 lands slots this
    /// must either materialise a view or keep the instance permanently de-slotted —
    /// decide per call site. Do not add new callers.
    #[inline]
    pub fn public_map_handle(&self) -> CfmlStruct {
        self.this_members.clone()
    }

    /// 🚨 **ESCAPING ACCESSOR — S2 worklist.** Private-member equivalent of
    /// [`Self::public_map_handle`]; this one is pushed as the `__variables` scope of a
    /// method frame, which is why instance state mutations persist across calls.
    #[inline]
    pub fn private_map_handle(&self) -> CfmlStruct {
        self.variables_members.clone()
    }

    /// Read a member for property access (`obj.name` / `obj["name"]`): public data
    /// first, then private data, each `get_ci`-resolved so a method found via the
    /// shared table is returned as its `Function` value. `None` on a genuine miss
    /// (the caller decides Null vs throw). Mirrors the marker path's lenient
    /// public→variables fallthrough (RustCFML does not gate data-member access).
    /// The PUBLIC member view: `this` scope only.
    ///
    /// GH #417. A component's public surface is `this.*` plus its public
    /// methods — the private `variables` scope is not part of it. Verified
    /// against Lucee 7, which answers `c.p` with "has no accessible Member with
    /// name [P]" even for a declared `property` under `accessors=true`,
    /// exposing the value only through the generated `getP()`.
    ///
    /// Deliberately a separate method from [`Self::get_member`] rather than a
    /// change to it: several engine-internal paths resolve through the full
    /// view on purpose (unscoped resolution inside a method, `super`
    /// dispatch, serialization). Only reads through a component RECEIVER —
    /// the external view — belong here, so the two cannot be confused at a
    /// call site.
    pub fn get_public_member(&self, name: &str) -> Option<CfmlValue> {
        let found = self.this_members.get_ci(name)?;
        // `this_members` is method-table aware, so a DECLARED PRIVATE method
        // resolves through it. Gate on the same `method_access` map that gates
        // an external call, so `isDefined("c.privMethod")` agrees with
        // `c.privMethod()` throwing — and matches Lucee, which answers `false`.
        // An injected public stub (`this.x = fn`, the FW/1 beanProxy shape)
        // stays visible: Lucee widens an assigned UDF to public.
        if matches!(found, CfmlValue::Function(_)) && !self.has_injected_public_method(name) {
            let is_public = matches!(
                self.class.method_access.get(&name.to_ascii_lowercase()),
                Some(crate::dynamic::CfmlAccess::Public)
                    | Some(crate::dynamic::CfmlAccess::Remote)
                    | None
            );
            if !is_public {
                return None;
            }
        }
        Some(found)
    }

    /// What code INSIDE the receiver's class sees through the instance
    /// (`this.x`, `this[ "x" ]`, `sibling[ "x" ]`): the `this` scope including
    /// private methods, but NOT the private `variables` data. Lucee 7.0/7.1
    /// answer null for `this[ "secret" ]` / `sibling[ "secret" ]` when `secret`
    /// lives only in `variables`, while a private method resolves.
    pub fn get_insider_member(&self, name: &str) -> Option<CfmlValue> {
        if name.eq_ignore_ascii_case("__variables") {
            return Some(CfmlValue::Struct(self.variables_members.clone()));
        }
        self.this_members.get_ci(name)
    }

    pub fn get_member(&self, name: &str) -> Option<CfmlValue> {
        // Compat shim: `instance.__variables` exposes the private scope as a struct,
        // the way the marker representation did (a few RustCFML tests / helpers poke
        // it directly). Not a Lucee-visible member, but harmless and marker-parity.
        if name.eq_ignore_ascii_case("__variables") {
            return Some(CfmlValue::Struct(self.variables_members.clone()));
        }
        self.this_members
            .get_ci(name)
            .or_else(|| self.variables_members.get_ci(name))
    }

    /// Is `name` a runtime-INJECTED method on the PUBLIC (`this`) scope — a
    /// mixin/proxy stub installed as `this.x = fn` — rather than a method declared
    /// by the class?
    ///
    /// Lucee widens the access of a UDF assigned into a component scope to
    /// `public` (`ComponentImpl._set`: "if (udf.getAccess() > ACCESS_PUBLIC) …
    /// setAccess(ACCESS_PUBLIC)"), so the GH #330 access gate must let such a
    /// member through even when the function VALUE that was assigned came from a
    /// private method — the FW/1 beanProxy shape, where one private stub is
    /// installed over every public method slot.
    ///
    /// Data-only on purpose: it must NOT see through to the shared class method
    /// table, or every declared private method would look injected.
    pub fn has_injected_public_method(&self, name: &str) -> bool {
        self.this_members.with_map(|m| {
            m.iter().any(|(k, v)| {
                k.as_str().eq_ignore_ascii_case(name) && matches!(v, CfmlValue::Function(_))
            })
        })
    }

    /// Resolve a callable method: an injected/mixin data-member function (public
    /// then private) shadows the shared blueprint table, exactly as `get_ci`'s
    /// map-before-table order gives us for free.
    ///
    /// Takes any probe key: the hot dispatch site passes the bytecode's interned
    /// `Name`, so neither probe hashes; a `&str` caller folds the name ONCE for
    /// both probes (it used to fold per probe).
    pub fn lookup_method(&self, name: impl crate::dynamic::ProbeKey) -> Option<CfmlValue> {
        let k = name.probe();
        self.this_members
            .get_ci(k)
            .filter(|v| matches!(v, CfmlValue::Function(_)))
            .or_else(|| {
                self.variables_members
                    .get_ci(k)
                    .filter(|v| matches!(v, CfmlValue::Function(_)))
            })
    }

    /// [`lookup_method`](Self::lookup_method) for a call made THROUGH the
    /// instance (`obj.name()`), which also says whether a non-function `this`
    /// member hides the method: `this.name = [...]` replaces the public member,
    /// so the same-named function left in `variables` is not callable that way
    /// (Lucee: "Member [name] of component [...] is not a function"). One probe
    /// of `this`, the same one `lookup_method` makes, answers both.
    pub fn lookup_member_method(&self, name: impl crate::dynamic::ProbeKey) -> (Option<CfmlValue>, bool) {
        let k = name.probe();
        let hidden = match self.this_members.get_ci(k) {
            Some(v) if matches!(v, CfmlValue::Function(_)) => return (Some(v), false),
            Some(_) => true,
            None => false,
        };
        let func = self
            .variables_members
            .get_ci(k)
            .filter(|v| matches!(v, CfmlValue::Function(_)));
        (func, hidden)
    }
}

/// Extract the pure user-DATA subset of a component scope map: drop methods
/// (shared on the blueprint), reserved bookkeeping keys (§3), and the `this`/
/// `super` scope handles. Everything surviving — INCLUDING `__`/`___` user keys —
/// is copied verbatim. See §5.1: partition by the reserved SET, never by prefix.
#[cfg(feature = "component-instance")]
fn partition_data_map(scope: &CfmlStruct) -> CfmlStruct {
    let mut data = crate::dynamic::ValueMap::default();
    scope.with_read(|m| {
        for (k, v) in m.iter() {
            if matches!(v, CfmlValue::Function(_)) {
                continue; // method → shared blueprint
            }
            if is_reserved_component_key(k) {
                continue; // engine bookkeeping → blueprint / typed Instance fields
            }
            if k.eq_ignore_ascii_case("this") || k.eq_ignore_ascii_case("super") {
                continue; // scope handle, re-derived on dispatch (not data)
            }
            data.insert(k.clone(), v.clone());
        }
    });
    // UNTRACKED: this map is owned by the Instance's Arc (the tracked cycle-GC
    // node). It must never be an independent collection candidate — an earlier
    // tracked-map attempt let the collector free a live component's data map out
    // from under it (Preside `EventHandlerBean`/`viewDispatch` 500, bisected
    // 2026-07-22). The collector reaches these values by walking the Instance
    // node's data maps instead. See `cycle_gc::classify`/`NodeHandle::Instance`.
    CfmlStruct::new_untracked(data)
}

/// Build a [`CfmlValue::Instance`] from a finished marker instance and its
/// (VM-cached) blueprint.
///
/// Performs the §5.2/C.2.3 self-reference fixup: a top-level data member that IS
/// the marker itself (the classic `variables[classname] = this`) is retargeted to
/// the live instance handle. Left as a plain clone it would both retain a whole
/// stale marker AND read back as a marker struct instead of this instance.
#[cfg(feature = "component-instance")]
pub fn make_instance_value(
    marker: &CfmlStruct,
    class: std::sync::Arc<ClassBlueprint>,
    instance_id: u64,
) -> CfmlValue {
    let mut _mi = crate::perf_counters::ctor_phases::Stopwatch::start();
    let inst = Instance::from_marker(marker, class, instance_id);
    _mi.lap(17);
    // Step 0.5 footprint sizing: instances produced and how wide they are.
    // Read BEFORE the handle is wrapped so no lock is held (`len()` on the two
    // data maps takes their own short read guards).
    crate::perf_counters::bump(&crate::perf_counters::INSTANCES_CREATED);
    crate::perf_counters::add(
        &crate::perf_counters::INSTANCE_THIS_KEYS,
        inst.this_members.len() as u64,
    );
    crate::perf_counters::add(
        &crate::perf_counters::INSTANCE_VARS_KEYS,
        inst.variables_members.len() as u64,
    );
    let handle: InstanceRef = std::sync::Arc::new(parking_lot::RwLock::new(inst));
    // Register the Instance Arc as a cycle-GC node so `Instance↔Instance` (and
    // Instance↔struct) reference cycles are reclaimable at request end. Its data
    // maps are untracked (owned by this Arc); the collector walks them via the
    // Instance node. No-op unless the collector is armed (serve mode).
    crate::cycle_gc::log_instance(&handle);
    let marker_ptr = marker.backing_ptr();
    let self_val = CfmlValue::Instance(handle.clone());
    {
        let g = handle.read();
        fixup_self_ref(&g.this_members, marker_ptr, &self_val);
        fixup_self_ref(&g.variables_members, marker_ptr, &self_val);
        // Live `variables.this` → whole-Instance alias (Lucee/ACF parity): a `this`-key
        // read on the private scope resolves to `CfmlValue::Instance`, so
        // `getMetadata(variables.this).fullname`/`isObject(variables.this)` recognize the
        // component (Wheels `Plugins.$initializeMixins`). Set here — where the handle
        // first exists — as well as at `variables`-materialization (see lib.rs), so the
        // alias is present even if `variables` is never explicitly referenced before
        // `variables.this` is read. Weak ⇒ no Arc cycle. Supersedes the struct alias
        // stamped by `from_marker` on a read (writes still reach the public scope).
        g.variables_members.set_this_instance_alias(&handle);
    }
    _mi.lap(18);
    CfmlValue::Instance(handle)
}

/// The per-instance data of a finished instance of a DECLARATION-ONLY class (no
/// pseudo-constructor statements, literal property defaults — the compiler marks
/// such a template `__declarative`). Every construction of such a class yields
/// equal data, so later instances are built from a copy of this instead of
/// running the class body again. See [`instance_from_prototype`].
#[cfg(feature = "component-instance")]
pub struct InstancePrototype {
    pub class: std::sync::Arc<ClassBlueprint>,
    this_data: crate::dynamic::ValueMap,
    vars_data: crate::dynamic::ValueMap,
}

#[cfg(feature = "component-instance")]
fn prototype_data(scope: &CfmlStruct) -> crate::dynamic::ValueMap {
    scope.with_read(|m| {
        let mut out = crate::dynamic::ValueMap::with_capacity_and_hasher(m.len(), Default::default());
        for (k, v) in m.iter() {
            // Same partition as `partition_data_map`: data only — the shared
            // `static` scope and the method table are re-attached per instance.
            if matches!(v, CfmlValue::Function(_)) || is_reserved_component_key(k) {
                continue;
            }
            out.insert(k.clone(), v.deep_copy());
        }
        out
    })
}

#[cfg(feature = "component-instance")]
impl Instance {
    /// Snapshot this (freshly constructed, pre-`init`) instance as a prototype.
    /// `None` for an instance with per-instance native parent state.
    pub fn prototype(&self) -> Option<InstancePrototype> {
        if self.native_parent.is_some() {
            return None;
        }
        Some(InstancePrototype {
            class: self.class.clone(),
            this_data: prototype_data(&self.this_members),
            vars_data: prototype_data(&self.variables_members),
        })
    }
}

/// A new instance whose data is a deep copy of `proto`'s — what executing the
/// class body would have produced — with the same bookkeeping as
/// [`make_instance_value`]: method tables, the shared `static` scope, the
/// `variables.this` aliases and cycle-GC registration. The copy is deep so
/// struct/array defaults are fresh per instance, as re-evaluating the literal is.
#[cfg(feature = "component-instance")]
pub fn instance_from_prototype(proto: &InstancePrototype, instance_id: u64) -> CfmlValue {
    let copy = |m: &crate::dynamic::ValueMap| {
        let mut out = crate::dynamic::ValueMap::with_capacity_and_hasher(m.len(), Default::default());
        for (k, v) in m.iter() {
            out.insert(k.clone(), v.deep_copy());
        }
        out
    };
    let class = proto.class.clone();
    let this_members = CfmlStruct::new_untracked(copy(&proto.this_data));
    let variables_members = CfmlStruct::new_untracked(copy(&proto.vars_data));
    this_members.set_method_table(class.method_values.clone());
    variables_members.set_method_table(class.method_values.clone());
    if let Some(ref stat) = class.static_scope {
        variables_members.insert("__static".to_string(), stat.clone());
    }
    variables_members.set_this_alias_if_changed(&this_members);
    let inst = Instance {
        class,
        this_members,
        variables_members,
        instance_id,
        native_parent: None,
        call_name: None,
    };
    crate::perf_counters::bump(&crate::perf_counters::INSTANCES_CREATED);
    let handle: InstanceRef = std::sync::Arc::new(parking_lot::RwLock::new(inst));
    crate::cycle_gc::log_instance(&handle);
    handle.read().variables_members.set_this_instance_alias(&handle);
    CfmlValue::Instance(handle)
}

/// Retarget any top-level data member whose struct backing IS `marker_ptr` to the
/// live instance handle (§5.2 self-reference audit). Shallow by design: the
/// documented C.2.3 case is the direct `variables[classname] = this`; deeper
/// cycles are the cycle collector's concern, not the producer's.
#[cfg(feature = "component-instance")]
fn fixup_self_ref(scope: &CfmlStruct, marker_ptr: usize, self_val: &CfmlValue) {
    scope.with_write(|m| {
        for (_, v) in m.iter_mut() {
            if let CfmlValue::Struct(s) = v {
                if s.backing_ptr() == marker_ptr {
                    *v = self_val.clone();
                }
            }
        }
    });
}

/// The canonical component-instance marker predicate: a struct is a component
/// instance iff it carries the private `__variables` scope **and** either a
/// public-scope handle (`this`) or a class name (`__name`). Mid-construction
/// instances always carry `__variables`.
#[inline]
pub fn is_component_backing(s: &CfmlStruct) -> bool {
    use crate::key::well_known as wk;
    s.contains_key_ci(&*wk::VARIABLES)
        && (s.contains_key_ci(&*wk::THIS) || s.contains_key_ci(&*wk::NAME_MARKER))
}

/// True iff `a` and `b` are the SAME flyweight component instance (Arc identity).
/// Lucee/ACF compare CFC instances by reference, so this is the flyweight analog of
/// the marker path's `CfmlStruct::backing_ptr()` identity check — used by `===`,
/// `arrayContains`/`arrayFind`, and any component identity test. A feature-flag-free
/// facade so `cfml-stdlib` (which has no `component-instance` feature and cannot match
/// `CfmlValue::Instance`) can call it; always `false` in a default (marker-only) build.
#[inline]
pub fn same_component_instance(a: &CfmlValue, b: &CfmlValue) -> bool {
    #[cfg(feature = "component-instance")]
    {
        matches!((a, b), (CfmlValue::Instance(x), CfmlValue::Instance(y)) if std::sync::Arc::ptr_eq(x, y))
    }
    #[cfg(not(feature = "component-instance"))]
    {
        let _ = (a, b);
        false
    }
}

/// The keys a CFC's `variables` scope enumerates, from its `all_keys()`: the
/// user's variables and methods, then `this` — never the engine bookkeeping kept
/// beside them (`__static`). Lucee 7.1 lists `THIS` last in `structKeyList`,
/// `structKeyArray`, `structCount` and for-in alike. Other structs pass through.
pub fn variables_scope_keys(s: &CfmlStruct, mut keys: Vec<String>) -> Vec<String> {
    if !s.is_component_variables_scope() {
        return keys;
    }
    keys.retain(|k| !is_reserved_component_key(k) && !k.eq_ignore_ascii_case("this"));
    if s.this_alias_value().is_some() {
        keys.push("this".to_string());
    }
    keys
}

/// Whether `k` is engine bookkeeping in `s` that iteration must skip: a reserved
/// key in a CFC's `variables` scope (`__static`). The `__` test comes first so
/// ordinary keys pay one comparison.
#[inline]
pub fn is_hidden_variables_scope_key(s: &CfmlStruct, k: &str) -> bool {
    is_reserved_component_key(k) && s.is_component_variables_scope()
}

/// True iff `k` is an engine-reserved component-instance bookkeeping key that
/// must stay OUT of user-visible introspection (`structKeyExists`/`structKeyList`/
/// `structKeyArray`/`structCount`/`structEach`, `for … in`, `serializeJSON`,
/// `writeDump`, `getMetadata`).
///
/// This is the single source of truth for the reserved set (Phase C.3/C.4). It is
/// deliberately an EXACT set plus a few structured prefixes — **NOT** a blanket
/// `starts_with("__")` test. `__`/`___` are legal CFML identifiers and real
/// frameworks store data members under them (FW/1 DI/1 & AOP/1 use e.g.
/// `this["___doReverse"]`); a prefix test wrongly hides — or, in the C.3 producer
/// partition, wrongly DISCARDS — such user data. Lucee never had this problem
/// because its engine internals are Java object fields, never struct members.
///
/// Authoritative list: `C2planDoc.md` §3 / `COMPONENT_MODEL_PHASE_C0_CENSUS.md`.
/// Uses:
///  - C.3 producer partition (route ONLY these keys to the blueprint / typed
///    `Instance` fields; everything else is user data → `this_members`/
///    `variables_members`),
///  - C.4 deletion of the blanket `starts_with("__")` filters.
///
/// SCOPE: component-instance members only. The `__java_shim`-gated Java-facade
/// filters and the call-frame `__arguments__` scope key are SEPARATE concerns with
/// their own (unchanged) handling — see `C2planDoc.md` §5.4/§6. `this` and `super`
/// are separate scope handles, filtered by name elsewhere, not part of this set.
///
/// Case-insensitive on the exact set (CFML identifiers are case-insensitive; the
/// engine stores these lowercase). A fast reject on the `__` prefix keeps the
/// common case (every non-`__` key, including all single-`_` identifiers) at one
/// comparison.
#[inline]
pub fn is_reserved_component_key(k: &str) -> bool {
    // Fast path: only `__`-prefixed keys can be reserved. A single leading
    // underscore is NEVER reserved (Lucee shows `_foo`; so do we).
    if !k.as_bytes().starts_with(b"__") {
        return false;
    }
    // Structured prefix families: per-method annotation blobs and the synthetic
    // closure/arrow function-name prefixes.
    if k.starts_with("__funcmeta_") || k.starts_with("__closure_") || k.starts_with("__arrow_") {
        return true;
    }
    // Exact reserved set (C2planDoc.md §3). NOTE: reconcile against the C.0 census
    // when wiring the C.3 producer partition — a MISSING entry leaks an engine key
    // into user view; a SPURIOUS entry discards a user member. Keep this list and
    // the census in lockstep.
    const RESERVED: &[&str] = &[
        "__variables",
        "__name",
        "__source_file",
        "__source_names",
        "__metadata",
        "__properties",
        "__super",
        "__super_map",
        "__rust_extends",
        "__extends",
        "__extends_chain",
        "__implements",
        "__implements_chain",
        "__implements_fqns",
        "__implements_src",
        "__accessors",
        "__declarative",
        "__dyn_include",
        "__is_interface",
        "__is_super",
        "__class_name",
        "__instance_id",
        "__static",
        "__cfc_body__",
        "__cfc_static_init__",
        "__java_shim",
        "__java_class",
        "__dynamic_proxy",
        "__proxy_method",
        "__proxy_target",
        // Abstract/final bookkeeping (cfml-vm `class_rules_keys`). Both hold
        // absolute source paths, so they must never reach user view.
        "__abstract_pending",
        "__final_fns",
    ];
    RESERVED.iter().any(|r| k.eq_ignore_ascii_case(r))
}

/// Local of the synthetic `__cfc_static_init__` frame in which codegen parks an
/// error thrown by a `static { }` block (see `compile_component`). The VM reads
/// it back from the frame's captured locals and re-raises it once the partial
/// static scope is registered.
pub const STATIC_INIT_ERROR_KEY: &str = "__static_error";

/// Lightweight, borrowed read view over a component instance.
///
/// It abstracts over the two possible backings: the legacy marker struct
/// ([`CompRef::Marker`]) and — when the `component-instance` feature is on — the
/// flyweight [`Instance`] ([`CompRef::Instance`]). Consumers go through the
/// accessor methods so the representation can move underneath them (C.3/C.4)
/// without touching call sites. Kept `Copy` (both arms are shared references) so
/// call sites can pass it around freely without lifetime friction.
#[derive(Clone, Copy)]
pub enum CompRef<'a> {
    /// The current representation: a marker [`CfmlValue::Struct`].
    Marker(&'a CfmlStruct),
    /// The flyweight representation: a shared [`Instance`].
    #[cfg(feature = "component-instance")]
    Instance(&'a InstanceRef),
}

impl<'a> CompRef<'a> {
    /// Wrap a struct as a component view iff it is a component instance.
    #[inline]
    pub fn for_struct(s: &'a CfmlStruct) -> Option<CompRef<'a>> {
        if is_component_backing(s) {
            Some(CompRef::Marker(s))
        } else {
            None
        }
    }

    /// Wrap a flyweight instance handle as a component view.
    #[cfg(feature = "component-instance")]
    #[inline]
    pub fn for_instance(inst: &'a InstanceRef) -> CompRef<'a> {
        CompRef::Instance(inst)
    }

    /// The raw marker-struct backing, if this view is marker-backed. This is the
    /// C.1 escape hatch: as later slices add typed accessors (`get_public`,
    /// `get_var`, `lookup_method`, …) the direct-backing uses shrink until C.4
    /// can drop it entirely. Returns `None` for a flyweight-backed view — a
    /// boundary that still needs the old shape must bridge explicitly rather
    /// than assume a marker struct is always present.
    #[inline]
    pub fn backing(&self) -> Option<&'a CfmlStruct> {
        match self {
            CompRef::Marker(s) => Some(s),
            #[cfg(feature = "component-instance")]
            CompRef::Instance(_) => None,
        }
    }

    /// See the free function [`type_identifiers`].
    #[inline]
    pub fn type_identifiers(&self) -> Vec<String> {
        match self {
            CompRef::Marker(s) => type_identifiers(s),
            #[cfg(feature = "component-instance")]
            CompRef::Instance(inst) => inst.read().type_identifiers(),
        }
    }

    /// The name an instance was created under, when it differs from its class
    /// name (see [`Instance::call_name`]). `None` for a marker.
    pub fn call_name(&self) -> Option<String> {
        match self {
            CompRef::Marker(_) => None,
            #[cfg(feature = "component-instance")]
            CompRef::Instance(inst) => inst.read().call_name.as_deref().map(str::to_string),
        }
    }

    /// True iff this view is backed by the flyweight [`Instance`] (vs the legacy
    /// marker struct). Always callable: in a default build the `Instance` arm does
    /// not exist so this is a const `false`, which lets an introspection caller
    /// (`structKeyList`/`for`-in/`serializeJSON`/…) branch to the new data-direct
    /// path ONLY for flyweight instances and leave the marker path byte-for-byte
    /// unchanged — no `component-instance` feature flag needed at the call site.
    #[inline]
    pub fn is_instance_backed(&self) -> bool {
        match self {
            CompRef::Marker(_) => false,
            #[cfg(feature = "component-instance")]
            CompRef::Instance(_) => true,
        }
    }

    /// Stable identity pointer for a flyweight [`Instance`] view — its backing
    /// `Arc` address, the flyweight analog of [`crate::dynamic::CfmlStruct::backing_ptr`].
    /// Returns `None` for a marker view (const `None` in a default build).
    ///
    /// The serializers' cycle-guard needs this: a flyweight instance serializes a
    /// FRESHLY materialised data struct on every call (`instance_serialize_data`),
    /// so the downstream struct `backing_ptr` guard can never fire (a new `Arc`
    /// each time) — the guard must key on the instance's own identity instead, or
    /// a self-/mutually-referential instance graph recurses until the native stack
    /// overflows. That is the flyweight re-opening of the GH #178 circular-reference
    /// abort, which the marker path already guards via `CfmlStruct::backing_ptr`.
    #[inline]
    pub fn instance_identity_ptr(&self) -> Option<usize> {
        #[cfg(feature = "component-instance")]
        if let CompRef::Instance(inst) = *self {
            return Some(std::sync::Arc::as_ptr(inst) as *const () as usize);
        }
        None
    }

    // ---- Phase C.3 — Slice 4: introspection bridges (flyweight instances) ----
    //
    // These read `this_members` / `variables_members` DIRECTLY, with **NO
    // `starts_with("__")` filter**: the flyweight data maps are already free of
    // engine reserved keys (the producer partitioned them onto the blueprint /
    // typed fields), and any `__`/`___` key that remains is genuine user data that
    // MUST enumerate — FW/1 AOP's `___doReverse` is the whole reason C.3 exists
    // (§5.2). Returns empty for a marker view; callers gate on `is_instance_backed`.

    /// `structKeyExists(instance, key)`: whether `key` is a public member — a
    /// non-null public DATA entry, or a public/remote class method while the
    /// shared method table is still attached. Two case-insensitive probes;
    /// never enumerates. `instance_public_keys` built every key as a `String`
    /// and scanned the list, so one check on a 600-method CFC cost ~17 µs
    /// against ~0.15 µs to read the same key (GH #464).
    pub fn instance_has_public_key(&self, key: &str) -> bool {
        #[cfg(feature = "component-instance")]
        if let CompRef::Instance(inst) = self {
            let g = inst.read();
            // Lucee parity: a null-valued key "is the same as not existing".
            if let Some(present) = g
                .this_members
                .with_map(|m| m.get(key).map(|v| !matches!(v, CfmlValue::Null) || crate::null_support::enabled()))
            {
                return present;
            }
            if g.this_members.method_table().is_none() {
                return false;
            }
            return matches!(
                g.class.method_access.get(&key.to_ascii_lowercase()),
                Some(crate::dynamic::CfmlAccess::Public) | Some(crate::dynamic::CfmlAccess::Remote)
            );
        }
        #[cfg(not(feature = "component-instance"))]
        let _ = key;
        false
    }

    /// Public-scope keys for user-facing enumeration (`structKeyList`/`structCount`/
    /// `structKeyArray`/`structKeyExists`, `for … in`): public DATA keys first,
    /// then public/remote method names not shadowed by a data key.
    pub fn instance_public_keys(&self) -> Vec<String> {
        #[cfg(feature = "component-instance")]
        if let CompRef::Instance(inst) = self {
            let g = inst.read();
            // Own public entries: read under the struct lock, no map copy.
            let mut keys: Vec<String> = g.this_members.with_map(|m| {
                m.keys().map(|k| k.as_str().to_string()).collect()
            });
            // Methods enumerate only while the shared table is still attached —
            // `structClear(instance)` drops it (MockBox `clearMethods`), after which
            // the object is method-less until re-mixed.
            if g.this_members.method_table().is_none() {
                return keys;
            }
            for name in g.class.methods.keys() {
                let is_public = matches!(
                    g.class.method_access.get(&name.to_ascii_lowercase()),
                    Some(crate::dynamic::CfmlAccess::Public)
                        | Some(crate::dynamic::CfmlAccess::Remote)
                );
                // A class method is shadowed only by an own entry of the same
                // name; probe the map (case-insensitive `Key`) instead of
                // re-scanning the collected list per method — that scan made
                // `structKeyList(cfc)` quadratic in the method count (4x Lucee
                // on an 86-method class; `structAppend` had the same, GH #402).
                // Probe the OWN map only — `CfmlStruct::contains_key` falls
                // through to the class method table, which would report every
                // class method as "shadowed".
                let shadowed = g.this_members.with_map(|m| m.contains_key(name.as_str()));
                if is_public && !shadowed {
                    keys.push(name.clone());
                }
            }
            return keys;
        }
        Vec::new()
    }

    /// Public members as `name -> value` (public DATA + public/remote methods) for
    /// `for … in` value binding and member-BIF fallbacks.
    pub fn instance_public_members(&self) -> crate::dynamic::ValueMap {
        // `mut` is used only in the feature-on arm below; a default build never
        // mutates it (the marker view returns the empty map).
        #[allow(unused_mut)]
        let mut out = crate::dynamic::ValueMap::default();
        #[cfg(feature = "component-instance")]
        if let CompRef::Instance(inst) = self {
            let g = inst.read();
            for (k, v) in g.this_members.snapshot() {
                out.insert(k, v);
            }
            if g.this_members.method_table().is_none() {
                return out;
            }
            for (name, f) in g.class.methods.iter() {
                let is_public = matches!(
                    g.class.method_access.get(&name.to_ascii_lowercase()),
                    Some(crate::dynamic::CfmlAccess::Public)
                        | Some(crate::dynamic::CfmlAccess::Remote)
                );
                // `Key` probes case-insensitively; a linear re-scan of `out` per
                // method made this quadratic in the method count (an 86-method
                // CFC's `structAppend`/`structKeyList` ran 4x Lucee, a 173-method
                // subclass 5x — GH #402).
                if is_public && !out.contains_key(name.as_str()) {
                    out.insert(name.clone(), CfmlValue::Function(f.clone()));
                }
            }
        }
        out
    }

    /// Public DATA only (`name -> value`, no methods) — for `serializeJSON` and
    /// any data-projection that must exclude callables.
    pub fn instance_public_data(&self) -> crate::dynamic::ValueMap {
        #[cfg(feature = "component-instance")]
        if let CompRef::Instance(inst) = self {
            return inst.read().this_members.snapshot();
        }
        crate::dynamic::ValueMap::default()
    }

    /// Full `serializeJSON` DATA for a flyweight instance: public data members
    /// PLUS each declared `property` value that lives only in the private
    /// `variables` scope (default-only / inherited accessor properties — GH #267).
    /// Lucee serializes those too; reading `this_members` alone would drop them.
    /// Methods/closures are never included. Returns empty for a marker view.
    pub fn instance_serialize_data(&self) -> crate::dynamic::ValueMap {
        #[allow(unused_mut)]
        let mut out = self.instance_public_data();
        #[cfg(feature = "component-instance")]
        if let CompRef::Instance(inst) = self {
            let g = inst.read();
            if let Some(CfmlValue::Array(props)) = &g.class.properties {
                let vars = g.variables_members.snapshot();
                for prop in props.iter() {
                    let pname = match prop
                        .as_cfml_struct()
                        .and_then(|ps| ps.get_ci("name"))
                        .map(|n| n.as_string())
                    {
                        Some(n) => n,
                        None => continue,
                    };
                    if out.keys().any(|k| k.eq_ignore_ascii_case(&pname)) {
                        continue; // already emitted from the public scope
                    }
                    if let Some(v) = vars
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(&pname))
                        .map(|(_, v)| v.clone())
                    {
                        if !matches!(v, CfmlValue::Function(_) | CfmlValue::Closure(_)) {
                            out.insert(pname, v);
                        }
                    }
                }
            }
        }
        out
    }

    /// Write a public DATA member (or inject a method as data) in place — the
    /// `structAppend(instance, …)` / mixin-injection path. No-op on a marker view.
    pub fn instance_set_public(&self, name: String, value: CfmlValue) {
        #[cfg(feature = "component-instance")]
        if let CompRef::Instance(inst) = self {
            inst.read().this_members.insert(name, value);
        }
        #[cfg(not(feature = "component-instance"))]
        let _ = (name, value);
    }

    /// Empty the public scope in place — `structClear(instance)`. Clears the public
    /// data map AND drops the shared method table from both maps, so the object is
    /// method-less until re-mixed (MockBox `clearMethods=true`), matching the marker
    /// path. Identity + private data survive. No-op on a marker view.
    pub fn instance_clear_public(&self) {
        #[cfg(feature = "component-instance")]
        if let CompRef::Instance(inst) = self {
            let g = inst.read();
            g.this_members.with_write(|m| m.clear());
            g.this_members.clear_method_table();
            g.variables_members.clear_method_table();
        }
    }

    /// True iff `name` is already a public member (data or public method) — for
    /// `structAppend`'s non-overwrite mode.
    pub fn instance_has_public(&self, name: &str) -> bool {
        #[cfg(feature = "component-instance")]
        if let CompRef::Instance(inst) = self {
            let g = inst.read();
            return g.this_members.iter().any(|(k, _)| k.eq_ignore_ascii_case(name))
                || (g.this_members.method_table().is_some()
                    && g.class.methods.keys().any(|k| k.eq_ignore_ascii_case(name)));
        }
        #[cfg(not(feature = "component-instance"))]
        let _ = name;
        false
    }

    /// Remove a public DATA member in place — `structDelete(instance, key)` /
    /// `comp.key = null`. Removes from the public map and (covering a private-only
    /// member) the private map; returns true iff a key was removed. Methods live on
    /// the shared blueprint and are NOT deletable per-instance (a marker `structDelete`
    /// of a method is likewise a data-map no-op). No-op on a marker view.
    pub fn instance_delete_public(&self, name: &str) -> bool {
        #[cfg(feature = "component-instance")]
        if let CompRef::Instance(inst) = self {
            let g = inst.read();
            let removed_pub = g.this_members.remove_ci(name).is_some();
            let removed_priv = g.variables_members.remove_ci(name).is_some();
            return removed_pub || removed_priv;
        }
        #[cfg(not(feature = "component-instance"))]
        let _ = name;
        false
    }
}

/// The dotted type identifiers a component instance satisfies for `isInstanceOf`
/// / type checks: its own class name (`__name`), its resolved superclass chain
/// (`__extends_chain`), and its interface lists (`__implements`,
/// `__implements_chain`, `__implements_fqns`). Names are returned as stored
/// (original case); callers compare case-insensitively.
///
/// This is the canonical read of the introspection keys — the single place that
/// knows their names, so the representation can move under it (C.3/C.4) without
/// touching consumers.
///
/// CAUTION: this deliberately flattens every key with NO per-key distinction, so
/// it is only correct for callers that apply *uniform* matching. A caller that
/// needs different matching per key — notably `isInstanceOf`
/// (`crate`-external `fn_is_instance_of`), which requires path-EXACT matching for
/// `__implements_fqns` (issue #206) while allowing last-segment matches for the
/// others, and also special-cases the base `"component"` type and `__java_class`
/// — must NOT use this and keeps its own walk.
pub fn type_identifiers(s: &CfmlStruct) -> Vec<String> {
    let mut ids = Vec::new();
    if let Some(CfmlValue::String(name)) = s.get_ci("__name") {
        ids.push(name.to_string());
    }
    for key in [
        "__extends_chain",
        "__implements",
        "__implements_chain",
        "__implements_fqns",
    ] {
        if let Some(CfmlValue::Array(arr)) = s.get_ci(key) {
            for item in arr.iter() {
                ids.push(item.as_string());
            }
        }
    }
    ids
}

/// Lucee's name for the implicit base of every component.
pub const BASE_COMPONENT_NAME: &str = "org.lucee.cfml.Component";

/// The metadata Lucee reports for the implicit base component at the top of
/// every `extends` chain (GH #452). It has no `extends` of its own, so a
/// `while (structKeyExists(md, "extends"))` walk still terminates, and its
/// `functions`/`properties` are empty arrays so inherited-member collectors
/// add nothing. Lucee also reports `path`/`hashCode`/`remoteAddress`, which
/// point into its own archive; they are left out because no file backs them
/// here.
pub fn base_component_metadata() -> crate::dynamic::ValueMap {
    let mut m = crate::dynamic::ValueMap::default();
    let s = |v: &str| CfmlValue::string(v.to_string());
    m.insert("name".to_string(), s(BASE_COMPONENT_NAME));
    m.insert("fullname".to_string(), s(BASE_COMPONENT_NAME));
    m.insert("type".to_string(), s("component"));
    m.insert("displayname".to_string(), s("Component"));
    m.insert("hint".to_string(), s("This is the Base Component"));
    m.insert("subname".to_string(), s(""));
    for k in ["accessors", "persistent", "synchronized", "sub", "inline"] {
        m.insert(k.to_string(), CfmlValue::Bool(false));
    }
    m.insert("functions".to_string(), CfmlValue::array(Vec::new()));
    m.insert("properties".to_string(), CfmlValue::array(Vec::new()));
    m
}

impl CfmlValue {
    /// Component-instance facade entry point. Returns `Some` iff this value is a
    /// component instance. All new code should detect components via this method
    /// rather than open-coding the marker keys.
    #[inline]
    pub fn as_component(&self) -> Option<CompRef<'_>> {
        match self {
            CfmlValue::Struct(s) => CompRef::for_struct(s),
            #[cfg(feature = "component-instance")]
            CfmlValue::Instance(inst) => Some(CompRef::for_instance(inst)),
            _ => None,
        }
    }

    /// Convenience boolean form of [`CfmlValue::as_component`].
    #[inline]
    pub fn is_component(&self) -> bool {
        self.as_component().is_some()
    }
}

#[cfg(test)]
mod reserved_key_tests {
    use super::is_reserved_component_key;

    #[test]
    fn user_double_and_triple_underscore_keys_are_not_reserved() {
        // The regression this whole phase exists for: FW/1 AOP stashes the
        // original method under a `___`-prefixed key. These MUST be treated as
        // ordinary user data, never hidden/discarded.
        for k in [
            "___doReverse",
            "___orig",
            "__doReverse",
            "__myVar",
            "__foo",
            "___",
            "__",
            "__init", // user method-ish name, not a reserved bookkeeping key
        ] {
            assert!(!is_reserved_component_key(k), "{k} must NOT be reserved");
        }
    }

    #[test]
    fn single_underscore_and_plain_keys_are_not_reserved() {
        for k in ["_single", "_variables", "name", "foo", "this", "super", "static"] {
            assert!(!is_reserved_component_key(k), "{k} must NOT be reserved");
        }
    }

    #[test]
    fn engine_bookkeeping_keys_are_reserved() {
        for k in [
            "__variables",
            "__name",
            "__metadata",
            "__properties",
            "__super",
            "__super_map",
            "__extends_chain",
            "__implements_fqns",
            "__instance_id",
            "__static",
            "__source_file",
            "__accessors",
            "__declarative",
            "__dyn_include",
            "__is_super",
            "__cfc_body__",
            "__java_shim",
        ] {
            assert!(is_reserved_component_key(k), "{k} MUST be reserved");
        }
    }

    #[test]
    fn reserved_set_is_case_insensitive() {
        // CFML identifiers are case-insensitive; the engine stores these lowercase
        // but a member read/enumeration may present another casing.
        assert!(is_reserved_component_key("__VARIABLES"));
        assert!(is_reserved_component_key("__Name"));
        assert!(is_reserved_component_key("__Metadata"));
    }

    #[test]
    fn structured_prefix_families_are_reserved() {
        assert!(is_reserved_component_key("__funcmeta_doReverse"));
        assert!(is_reserved_component_key("__closure_1"));
        assert!(is_reserved_component_key("__arrow_42"));
        // ...but a user key that merely *starts like* a family prefix without the
        // underscore boundary is still evaluated by the exact rules above.
        assert!(!is_reserved_component_key("__funcmetadata")); // not `__funcmeta_`
    }
}

#[cfg(all(test, feature = "component-instance"))]
mod producer_tests {
    use super::*;
    use crate::dynamic::{
        CfmlAccess, CfmlClosureBody, CfmlFunction, CfmlStruct, CfmlValue, ValueMap,
    };
    use std::sync::Arc;

    fn method(name: &str, access: CfmlAccess) -> CfmlValue {
        CfmlValue::Function(Arc::new(CfmlFunction {
            name: name.to_string(),
            params: Vec::new(),
            body: CfmlClosureBody::Statements(Vec::new()),
            return_type: None,
            access,
            captured_scope: None,
        }))
    }

    /// Build a finished-shape marker: public (top-level) `this` scope carries data
    /// members, methods, and the reserved bookkeeping keys; `__variables` carries
    /// private data + a mirrored method.
    fn build_marker() -> CfmlStruct {
        let mut vars = ValueMap::default();
        vars.insert("privvar".to_string(), CfmlValue::string("PV"));
        vars.insert("___privstash".to_string(), CfmlValue::string("PS")); // user triple-underscore
        vars.insert("greet".to_string(), method("greet", CfmlAccess::Public));
        vars.insert("secret".to_string(), method("secret", CfmlAccess::Private));

        let mut top = ValueMap::default();
        top.insert("plain".to_string(), CfmlValue::string("P"));
        top.insert("___doreverse".to_string(), CfmlValue::string("STASHED")); // FW/1 AOP case
        top.insert("_single".to_string(), CfmlValue::string("S1")); // single underscore
        top.insert("greet".to_string(), method("greet", CfmlAccess::Public));
        top.insert("__name".to_string(), CfmlValue::string("oop.Foo"));
        top.insert("__source_file".to_string(), CfmlValue::string("/app/Foo.cfc"));
        top.insert("__instance_id".to_string(), CfmlValue::Int(7));
        top.insert(
            "__metadata".to_string(),
            CfmlValue::Struct(CfmlStruct::new(ValueMap::default())),
        );
        top.insert("__variables".to_string(), CfmlValue::Struct(CfmlStruct::new(vars)));

        CfmlStruct::new(top)
    }

    #[test]
    fn blueprint_captures_methods_and_metadata_only() {
        let marker = build_marker();
        let bp = ClassBlueprint::from_marker(&marker);
        assert_eq!(bp.name, "oop.Foo");
        assert_eq!(bp.source_file, "/app/Foo.cfc");
        // Public + private (mirrored/private-only) methods, deduped.
        assert!(bp.methods.contains_key("greet"));
        assert!(bp.methods.contains_key("secret"));
        assert_eq!(bp.method_access.get("greet"), Some(&CfmlAccess::Public));
        assert_eq!(bp.method_access.get("secret"), Some(&CfmlAccess::Private));
        // Data must NEVER be captured as a method.
        assert!(!bp.methods.contains_key("plain"));
        assert!(!bp.methods.contains_key("___doreverse"));
        assert!(matches!(bp.metadata, CfmlValue::Struct(_)));
    }

    #[test]
    fn data_maps_carry_user_data_including_double_underscore_keys() {
        let marker = build_marker();
        let bp = Arc::new(ClassBlueprint::from_marker(&marker));
        let inst = Instance::from_marker(&marker, bp, 7);

        // The raw data MAP (iter is map-only; methods live in the shared table).
        let map_has = |s: &CfmlStruct, k: &str| s.data_contains_key(k);

        // Public DATA: plain + the `__`/`___`/`_` user keys survive; methods and
        // reserved bookkeeping keys are NOT in the data map.
        let this = &inst.this_members;
        let sval = |s: &CfmlStruct, k: &str| s.get_ci(k).map(|v| v.as_string());
        assert_eq!(sval(this, "plain").as_deref(), Some("P"));
        // THE regression this whole phase exists for — must be present as DATA.
        assert_eq!(sval(this, "___doreverse").as_deref(), Some("STASHED"));
        assert_eq!(sval(this, "_single").as_deref(), Some("S1"));
        assert!(!map_has(this, "greet"), "method leaked into this_members map");
        assert!(!map_has(this, "__name"), "reserved key leaked into data map");
        assert!(!map_has(this, "__source_file"));
        assert!(!map_has(this, "__instance_id"));
        assert!(!map_has(this, "__metadata"));
        assert!(!map_has(this, "__variables"));
        // But the method IS resolvable through the shared table (dispatch path).
        assert!(matches!(this.get_ci("greet"), Some(CfmlValue::Function(_))));

        // Private DATA: user keys survive; the private method is not in the map.
        let vars = &inst.variables_members;
        assert_eq!(sval(vars, "privvar").as_deref(), Some("PV"));
        assert_eq!(sval(vars, "___privstash").as_deref(), Some("PS"));
        assert!(!map_has(vars, "greet"));
        assert!(!map_has(vars, "secret"));
    }

    #[test]
    fn duplicate_deep_copies_data_but_shares_blueprint() {
        let marker = build_marker();
        let value = make_instance_value(
            &marker,
            Arc::new(ClassBlueprint::from_marker(&marker)),
            7,
        );
        let dup = value.deep_copy();
        let (orig, copy) = match (&value, &dup) {
            (CfmlValue::Instance(a), CfmlValue::Instance(b)) => (a.clone(), b.clone()),
            _ => panic!("duplicate did not yield an Instance"),
        };
        // Distinct instance handles (value semantics) but the SAME shared blueprint.
        assert!(!Arc::ptr_eq(&orig, &copy), "duplicate shared the instance handle");
        assert!(
            Arc::ptr_eq(&orig.read().class, &copy.read().class),
            "duplicate should share the class blueprint"
        );
        // Mutating the copy's public data does not affect the original.
        copy.read().this_members.insert("plain".to_string(), CfmlValue::string("CHANGED"));
        assert_eq!(
            orig.read().this_members.get_ci("plain").map(|v| v.as_string()).as_deref(),
            Some("P")
        );
        assert_eq!(
            copy.read().this_members.get_ci("plain").map(|v| v.as_string()).as_deref(),
            Some("CHANGED")
        );
        // The copy still dispatches its methods (shared table survived).
        assert!(matches!(copy.read().this_members.get_ci("greet"), Some(CfmlValue::Function(_))));
    }

    #[test]
    fn self_reference_is_retargeted_to_the_instance_handle() {
        // The classic C.2.3 self-reference: `variables[classname] = this`.
        let marker = build_marker();
        if let Some(CfmlValue::Struct(vars)) = marker.get_ci("__variables") {
            vars.with_write(|m| {
                m.insert("foo".to_string(), CfmlValue::Struct(marker.clone()));
            });
        } else {
            panic!("no __variables");
        }

        let bp = Arc::new(ClassBlueprint::from_marker(&marker));
        let value = make_instance_value(&marker, bp, 7);
        let handle = match &value {
            CfmlValue::Instance(h) => h.clone(),
            _ => panic!("producer did not yield an Instance"),
        };
        let g = handle.read();
        match g.variables_members.get_ci("foo") {
            // Retargeted to the live instance, NOT a retained marker clone.
            Some(CfmlValue::Instance(inner)) => {
                assert!(Arc::ptr_eq(&inner, &handle), "self-ref points at a different instance");
            }
            other => panic!("self-reference not retargeted: {other:?}"),
        }
    }

    // ---------------------------------------------------------------------
    // Cycle-GC integration: the flyweight `Instance` is a collectible node.
    // These lock in the fix for the `Instance↔Instance` Arc-cycle leak — an
    // OPAQUE Instance under-collected (leaked every cyclic pair), while a naive
    // descend-through-the-holder walk OVER-collected shared children. They drive
    // the request-scoped collector directly (`arm`/`enable`/`collect`).
    // ---------------------------------------------------------------------

    fn as_inst(v: &CfmlValue) -> crate::component::InstanceRef {
        match v {
            CfmlValue::Instance(h) => h.clone(),
            _ => panic!("expected an Instance value"),
        }
    }

    #[test]
    fn cycle_gc_reclaims_instance_to_instance_cycle() {
        use crate::cycle_gc;
        // Build the marker/blueprint BEFORE arming so only the Instances (not the
        // marker struct) land in the allocation log.
        let marker = build_marker();
        let bp = Arc::new(ClassBlueprint::from_marker(&marker));

        cycle_gc::arm();
        cycle_gc::enable();

        // A<->B mutual strong cycle. Keep Weak handles so, once the local roots
        // drop, the pair is reachable ONLY through the cycle.
        let a = make_instance_value(&marker, bp.clone(), 1);
        let b = make_instance_value(&marker, bp.clone(), 2);
        let (ia, ib) = (as_inst(&a), as_inst(&b));
        let (wa, wb) = (Arc::downgrade(&ia), Arc::downgrade(&ib));
        ia.read()
            .variables_members
            .insert("other".to_string(), b.clone());
        ib.read()
            .variables_members
            .insert("other".to_string(), a.clone());

        // Drop every external root: the CfmlValue locals AND the strong handles.
        drop(ia);
        drop(ib);
        drop(a);
        drop(b);
        assert!(
            wa.upgrade().is_some() && wb.upgrade().is_some(),
            "precondition: the cycle keeps both instances alive before collection"
        );

        let collected = cycle_gc::collect();
        assert!(
            collected >= 2,
            "expected both cycle instances reclaimed, collected={collected}"
        );
        assert!(
            wa.upgrade().is_none(),
            "A leaked: Instance<->Instance cycle was not reclaimed"
        );
        assert!(
            wb.upgrade().is_none(),
            "B leaked: Instance<->Instance cycle was not reclaimed"
        );
    }

    #[test]
    fn cycle_gc_keeps_externally_held_instance_with_internal_cycle() {
        use crate::cycle_gc;
        // Over-collection guard: an instance with an internal self-cycle that is
        // STILL externally held (a live root) must survive with its data intact.
        // This is the shape (a cached bean referencing itself) that the earlier
        // buggy walk over-collected — Preside's `viewDispatch` 500.
        let marker = build_marker();
        let bp = Arc::new(ClassBlueprint::from_marker(&marker));

        cycle_gc::arm();
        cycle_gc::enable();

        let a = make_instance_value(&marker, bp, 1);
        let ia = as_inst(&a);
        ia.read()
            .variables_members
            .insert("selfref".to_string(), a.clone());
        ia.read()
            .this_members
            .insert("keepme".to_string(), CfmlValue::string("LIVE"));

        // `a` and `ia` stay in scope → external owners. Collection must treat the
        // instance as a live root and leave it (and everything it holds) untouched.
        let _ = cycle_gc::collect();

        assert!(
            ia.read().variables_members.get_ci("selfref").is_some(),
            "over-collected: a live instance lost its internal self-reference"
        );
        assert_eq!(
            ia.read()
                .this_members
                .get_ci("keepme")
                .map(|v| v.as_string())
                .as_deref(),
            Some("LIVE"),
            "over-collected: a live instance lost a data member"
        );

        // Break the intentional self-cycle so it doesn't leak past this test.
        ia.read().variables_members.with_write(|m| m.clear());
    }

    #[test]
    fn cycle_gc_does_not_over_collect_shared_child_of_a_dying_instance_cycle() {
        use crate::cycle_gc;
        // The double-walk trap this fix is designed to avoid: a GARBAGE Instance
        // cycle (A<->B) whose member data also references a struct C that is ALSO
        // held by an external, surviving owner. With a correct TERMINAL
        // `classify(Instance)`, C's incoming internal edge is counted exactly ONCE
        // (from A's node walk), so its external owner keeps it alive while A/B are
        // reclaimed. A buggy walk that descended through every HOLDER of A would
        // count C's edge repeatedly, zero its external count, and clear a live
        // struct out from under its real owner — the over-collection class the
        // opaque-vs-naive tension warned about.
        let marker = build_marker();
        let bp = Arc::new(ClassBlueprint::from_marker(&marker));

        cycle_gc::arm();
        cycle_gc::enable();

        // C: a tracked struct with a sentinel member, held by an owner that
        // OUTLIVES collection (mimics application scope).
        let c = CfmlValue::Struct(CfmlStruct::new({
            let mut m = ValueMap::default();
            m.insert("sentinel".to_string(), CfmlValue::string("ALIVE"));
            m
        }));
        let external_owner = c.clone();

        let a = make_instance_value(&marker, bp.clone(), 1);
        let b = make_instance_value(&marker, bp.clone(), 2);
        let (ia, ib) = (as_inst(&a), as_inst(&b));
        let (wa, wb) = (Arc::downgrade(&ia), Arc::downgrade(&ib));
        ia.read()
            .variables_members
            .insert("other".to_string(), b.clone());
        ib.read()
            .variables_members
            .insert("other".to_string(), a.clone());
        ia.read()
            .variables_members
            .insert("child".to_string(), c.clone());

        // Drop the instance roots + our own handle to C. The A<->B cycle is now
        // pure garbage; C stays referenced by `external_owner` (and transiently by
        // A's private scope until A is reclaimed).
        drop(ia);
        drop(ib);
        drop(a);
        drop(b);
        drop(c);

        let _ = cycle_gc::collect();

        assert!(
            wa.upgrade().is_none() && wb.upgrade().is_none(),
            "the garbage instance cycle should have been reclaimed"
        );
        match &external_owner {
            CfmlValue::Struct(s) => assert_eq!(
                s.get_ci("sentinel").map(|v| v.as_string()).as_deref(),
                Some("ALIVE"),
                "over-collected: a struct still held by an external owner was cleared"
            ),
            _ => unreachable!(),
        }
    }
}

#[cfg(all(test, feature = "component-instance"))]
mod shape_tests {
    use super::Shape;
    use crate::dynamic::{CfmlValue, ValueMap};

    fn props(names: &[&str]) -> CfmlValue {
        CfmlValue::array(
            names
                .iter()
                .map(|n| {
                    let mut m = ValueMap::default();
                    m.insert("name".to_string(), CfmlValue::string(n.to_string()));
                    CfmlValue::strukt(m)
                })
                .collect(),
        )
    }

    #[test]
    fn slots_are_assigned_in_declaration_order() {
        let s = Shape::from_properties(Some(&props(&["alpha", "beta", "gamma"])));
        assert_eq!(s.len(), 3);
        assert_eq!(s.slot_of("alpha"), Some(0));
        assert_eq!(s.slot_of("beta"), Some(1));
        assert_eq!(s.slot_of("gamma"), Some(2));
    }

    #[test]
    fn lookup_is_case_insensitive() {
        // CFML identifiers are case-insensitive, and `variables.MyProp` must land on
        // the same slot as a `property name="myprop"` declaration.
        let s = Shape::from_properties(Some(&props(&["myProp"])));
        assert_eq!(s.slot_of("MYPROP"), Some(0));
        assert_eq!(s.slot_of("myprop"), Some(0));
    }

    #[test]
    fn a_redeclared_inherited_property_keeps_the_parents_slot() {
        // `properties` arrives already merged with the parent's declarations, so a
        // child that redeclares one appears TWICE. If the second occurrence took a
        // fresh index, a slot index resolved against the parent's shape would read
        // the wrong member. This is the rule `entry().or_insert()` encodes.
        let s = Shape::from_properties(Some(&props(&["id", "label", "ID", "extra"])));
        assert_eq!(s.len(), 3, "redeclaration must not create a second slot");
        assert_eq!(s.slot_of("id"), Some(0));
        assert_eq!(s.slot_of("label"), Some(1));
        assert_eq!(s.slot_of("extra"), Some(2));
    }

    #[test]
    fn a_class_with_no_declared_properties_has_an_empty_shape() {
        // Every member of such a class lands in the stage-2 overflow map. That is a
        // supported shape, not a bug: 73% of the CFCs censused declare none.
        assert!(Shape::from_properties(None).is_empty());
        assert!(Shape::from_properties(Some(&props(&[]))).is_empty());
    }

    #[test]
    fn unknown_names_have_no_slot() {
        let s = Shape::from_properties(Some(&props(&["known"])));
        assert_eq!(s.slot_of("unknown"), None);
    }
}
