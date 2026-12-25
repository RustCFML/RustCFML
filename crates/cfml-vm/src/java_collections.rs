//! `java.util` collection shims: `ArrayList`, `LinkedList`, `HashSet`,
//! `LinkedHashSet` and `TreeSet`, as seen from CFML on Lucee 7.1.
//!
//! A collection is a [`CfmlValue::NativeObject`] wrapping a [`JavaColl`] — a
//! reference object (aliases see each other's mutations), distinct from a CFML
//! array/struct. `isArray` is true for a `List` and false for a `Set`, exactly as
//! on Lucee; the array BIFs (`arrayLen`, `arrayMap`, `for (x in coll)`, …) accept
//! both, because Lucee does (see [`bif_seam`]).
//!
//! * The state lives behind an interior `Mutex`, so the shared `NativeObject`
//!   lock is only ever read-locked here and a callback (`forEach`, a TreeSet
//!   comparator) can call back into the same collection without deadlocking.
//! * `HashSet` iteration order emulates `java.util.HashMap` bucket order
//!   (see [`State::ordered`]); `LinkedHashSet` is insertion order, `TreeSet`
//!   is sorted (natural order, or a CFML closure comparator).
//! * Elements follow the JVM: [`crate::java_shims::java_equals`] /
//!   [`crate::java_shims::java_hash_code`] decide membership and order, so
//!   `1`, `1.0` and `"1"` are three distinct elements, as `Long`/`Double`/`String`.
//!
//! Rust API for other shims (the `java.util.stream` module): build with
//! [`new_array_list`], [`new_linked_list`], [`new_hash_set`],
//! [`new_linked_hash_set`], [`new_tree_set`]; read with [`collection_items`]
//! (Java iteration order) and [`collection_kind`]. No threads, no filesystem:
//! wasm32-safe.

use std::any::Any;
use std::cmp::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

use cfml_common::dynamic::{CfmlNative, CfmlValue, ValueMap};
use cfml_common::vm::{CfmlError, CfmlErrorType, CfmlResult};

use crate::java_shims::{java_equals, java_hash_code, java_hash_code_checked};
use crate::CfmlVirtualMachine;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    ArrayList,
    LinkedList,
    HashSet,
    LinkedHashSet,
    TreeSet,
}

impl Kind {
    pub fn class(self) -> &'static str {
        match self {
            Kind::ArrayList => "java.util.ArrayList",
            Kind::LinkedList => "java.util.LinkedList",
            Kind::HashSet => "java.util.HashSet",
            Kind::LinkedHashSet => "java.util.LinkedHashSet",
            Kind::TreeSet => "java.util.TreeSet",
        }
    }
    pub fn is_list(self) -> bool {
        matches!(self, Kind::ArrayList | Kind::LinkedList)
    }
    fn from_class_lower(c: &str) -> Option<Kind> {
        Some(match c {
            "java.util.arraylist" => Kind::ArrayList,
            "java.util.linkedlist" => Kind::LinkedList,
            "java.util.hashset" => Kind::HashSet,
            "java.util.linkedhashset" => Kind::LinkedHashSet,
            "java.util.treeset" => Kind::TreeSet,
            _ => return None,
        })
    }
}

/// Lowercase `createObject("java", …)` class names this module constructs.
pub fn constructs(class_lower: &str) -> bool {
    Kind::from_class_lower(class_lower).is_some()
}

#[derive(Debug, Clone)]
struct State {
    /// Lists: positional. LinkedHashSet / HashSet: insertion order (HashSet's
    /// iteration order is derived, see `ordered`). TreeSet: sorted.
    items: Vec<CfmlValue>,
    /// Parallel `hashCode()`s (hash sets only) — a prefilter for membership.
    hashes: Vec<i32>,
    /// HashSet table capacity (power of two) and load factor.
    cap: usize,
    load: f32,
    comparator: Option<CfmlValue>,
    /// TreeSet from `descendingSet()`: comparisons are reversed.
    reversed: bool,
    mods: u64,
    /// Hash sets: hash → the newest position holding it, and for each position
    /// the previous one with the same hash. Membership is then a walk down one
    /// short chain instead of a scan of every element. Valid only while
    /// `index_stamp` is `(mods, items.len())`: anything that changes the
    /// elements bumps `mods`, so a stale index is detected and rebuilt (one
    /// pass) rather than trusted. Appends keep it current.
    head: rustc_hash::FxHashMap<i32, usize>,
    chain: Vec<usize>,
    index_stamp: (u64, usize),
}

const NO_POS: usize = usize::MAX;

impl State {
    fn new(kind: Kind) -> State {
        State {
            items: Vec::new(),
            hashes: Vec::new(),
            cap: if kind == Kind::HashSet { 16 } else { 0 },
            load: 0.75,
            comparator: None,
            reversed: false,
            mods: 0,
            head: Default::default(),
            chain: Vec::new(),
            index_stamp: (u64::MAX, 0),
        }
    }

    /// Make the hash index describe the current elements.
    fn ensure_index(&mut self) {
        if self.index_stamp == (self.mods, self.items.len()) && self.chain.len() == self.items.len() {
            return;
        }
        self.head.clear();
        self.chain.clear();
        self.chain.reserve(self.items.len());
        for (i, h) in self.hashes.iter().enumerate().take(self.items.len()) {
            let prev = self.head.insert(*h, i).unwrap_or(NO_POS);
            self.chain.push(prev);
        }
        self.index_stamp = (self.mods, self.items.len());
    }

    fn find(&mut self, v: &CfmlValue, h: i32) -> Option<usize> {
        self.ensure_index();
        let mut at = self.head.get(&h).copied().unwrap_or(NO_POS);
        while at != NO_POS {
            if java_equals(&self.items[at], v).unwrap_or(false) {
                return Some(at);
            }
            at = self.chain[at];
        }
        None
    }

    /// `Set.add` for the hash sets.
    fn hash_add(&mut self, v: CfmlValue, kind: Kind) -> bool {
        let h = java_hash_code(&v);
        self.hash_add_with(v, h, kind)
    }

    /// [`hash_add`](Self::hash_add) with the element's hash already computed (so
    /// it is computed outside the state lock, and a cyclic element can be
    /// reported by the caller).
    fn hash_add_with(&mut self, v: CfmlValue, h: i32, kind: Kind) -> bool {
        if self.find(&v, h).is_some() {
            return false;
        }
        // `find` left the index current for the old contents: extend it.
        let at = self.items.len();
        self.items.push(v);
        self.hashes.push(h);
        self.mods += 1;
        let prev = self.head.insert(h, at).unwrap_or(NO_POS);
        self.chain.push(prev);
        self.index_stamp = (self.mods, self.items.len());
        if kind == Kind::HashSet {
            let thr = (self.cap as f32 * self.load) as usize;
            if self.items.len() > thr {
                self.cap = (self.cap * 2).min(HASH_MAX_CAPACITY);
            }
        }
        true
    }

    fn remove_at(&mut self, i: usize) {
        self.items.remove(i);
        if i < self.hashes.len() {
            self.hashes.remove(i);
        }
        self.mods += 1;
    }

    /// Iteration order. A `HashSet` is walked bucket by bucket (`(h ^ h>>>16) &
    /// (cap-1)`), insertion order inside a bucket — which is what a JVM
    /// `HashMap` yields for lists shorter than the treeify threshold, because a
    /// resize split preserves relative order.
    fn ordered(&self, kind: Kind) -> Vec<CfmlValue> {
        if kind != Kind::HashSet || self.cap == 0 {
            return self.items.clone();
        }
        let mask = self.cap - 1;
        let mut idx: Vec<usize> = (0..self.items.len()).collect();
        idx.sort_by_key(|&i| {
            let u = self.hashes[i] as u32;
            ((u ^ (u >> 16)) as usize) & mask
        });
        idx.into_iter().map(|i| self.items[i].clone()).collect()
    }
}

#[derive(Debug)]
pub struct JavaColl {
    kind: Kind,
    /// Shared: an unmodifiable view reads and writes the same elements as the
    /// collection it wraps (`Collections.unmodifiableList` is a view, not a copy).
    st: Arc<Mutex<State>>,
    /// `Some(class)` for an unmodifiable collection — a view from
    /// `Collections.unmodifiableList/Set`, or an immutable `List.of`/`toList()`
    /// result — carrying the JVM class it reports. Every path that would change
    /// the elements refuses ([`readonly_refusal`]).
    readonly: Option<&'static str>,
}

impl JavaColl {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl CfmlNative for JavaColl {
    fn class_name(&self) -> &str {
        self.readonly.unwrap_or_else(|| self.kind.class())
    }
    fn call_method(&mut self, name: &str, _args: Vec<CfmlValue>) -> CfmlResult {
        Err(CfmlError::runtime(format!(
            "{}.{}() is not supported by RustCFML's shim",
            self.class_name(),
            name
        )))
    }
    fn needs_exclusive(&self) -> bool {
        false
    }
    fn visit_values(&self, f: &mut dyn FnMut(&CfmlValue)) {
        // Copy out and release the lock BEFORE visiting: the visitor may walk
        // back into this very collection (one that contains itself), and a
        // `std` Mutex is not re-entrant.
        let items = self.lock().items.clone();
        for v in items.iter() {
            f(v);
        }
    }
    fn shared_storage(&self) -> Option<(usize, usize)> {
        Some((Arc::as_ptr(&self.st) as *const () as usize, Arc::strong_count(&self.st)))
    }
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
    fn is_sequence(&self) -> bool {
        true
    }
    fn sequence_is_array(&self) -> bool {
        self.kind.is_list()
    }
    fn sequence_items(&self) -> Option<Vec<CfmlValue>> {
        Some(self.lock().ordered(self.kind))
    }
    fn duplicate_shell(&self) -> Option<CfmlValue> {
        let mut st = self.lock().clone();
        st.items = Vec::new();
        st.hashes = Vec::new();
        Some(wrap(JavaColl { kind: self.kind, st: Arc::new(Mutex::new(st)), readonly: self.readonly }))
    }
    fn duplicate_fill(&self, shell: &CfmlValue, copy: &mut dyn FnMut(&CfmlValue) -> CfmlValue) {
        let (items, hashes) = {
            let st = self.lock();
            (st.items.clone(), st.hashes.clone())
        };
        let copied: Vec<CfmlValue> = items.iter().map(|v| copy(v)).collect();
        with_coll(shell, |c| {
            let mut st = c.lock();
            st.items = copied;
            st.hashes = hashes;
            st.index_stamp = (u64::MAX, 0);
        });
    }
}

fn wrap<T: CfmlNative + 'static>(t: T) -> CfmlValue {
    CfmlValue::NativeObject(Arc::new(RwLock::new(t)))
}

// ---------------------------------------------------------------- public API

/// An empty collection of `kind`.
fn empty(kind: Kind) -> CfmlValue {
    wrap(JavaColl { kind, st: Arc::new(Mutex::new(State::new(kind))), readonly: None })
}

fn with_coll<R>(v: &CfmlValue, f: impl FnOnce(&JavaColl) -> R) -> Option<R> {
    let CfmlValue::NativeObject(o) = v else { return None };
    let g = o.read().ok()?;
    let c = g.as_any()?.downcast_ref::<JavaColl>()?;
    Some(f(c))
}

fn with_iter<R>(v: &CfmlValue, f: impl FnOnce(&JavaIter) -> R) -> Option<R> {
    let CfmlValue::NativeObject(o) = v else { return None };
    let g = o.read().ok()?;
    let c = g.as_any()?.downcast_ref::<JavaIter>()?;
    Some(f(c))
}

/// `java.util.ArrayList` holding `items`.
pub fn new_array_list(items: Vec<CfmlValue>) -> CfmlValue {
    let v = empty(Kind::ArrayList);
    with_coll(&v, |c| c.lock().items = items);
    v
}

/// `java.util.LinkedList` holding `items`.
pub fn new_linked_list(items: Vec<CfmlValue>) -> CfmlValue {
    let v = empty(Kind::LinkedList);
    with_coll(&v, |c| c.lock().items = items);
    v
}

/// `java.util.HashSet` built as `new HashSet<>(Arrays.asList(items))` would be
/// (capacity `max(n/.75+1, 16)`), so iteration order matches the JVM.
pub fn new_hash_set(items: Vec<CfmlValue>) -> CfmlValue {
    let v = empty(Kind::HashSet);
    with_coll(&v, |c| {
        let mut st = c.lock();
        st.cap = table_size_for(((items.len() as f32 / 0.75) as usize + 1).max(16));
        for it in items {
            st.hash_add(it, Kind::HashSet);
        }
    });
    v
}

/// `java.util.LinkedHashSet` (insertion order, duplicates dropped).
pub fn new_linked_hash_set(items: Vec<CfmlValue>) -> CfmlValue {
    let v = empty(Kind::LinkedHashSet);
    with_coll(&v, |c| {
        let mut st = c.lock();
        for it in items {
            st.hash_add(it, Kind::LinkedHashSet);
        }
    });
    v
}

/// `java.util.TreeSet` in natural order. Fails like the JVM does
/// (`ClassCastException`) for mixed or non-comparable elements.
pub fn new_tree_set(items: Vec<CfmlValue>) -> CfmlResult {
    let v = empty(Kind::TreeSet);
    with_coll(&v, |c| -> Result<(), CfmlError> {
        let mut st = c.lock();
        for it in items {
            tree_add(&mut st, it, &mut |a, b| natural_cmp(a, b))?;
        }
        Ok(())
    })
    .unwrap_or(Ok(()))?;
    Ok(v)
}

/// The elements of a Java collection built here, in Java iteration order.
/// `None` when `v` is not one of these collections.
pub fn collection_items(v: &CfmlValue) -> Option<Vec<CfmlValue>> {
    with_coll(v, |c| c.lock().ordered(c.kind))
}

/// [`collection_items`] plus the kind, for a walk that may already hold this
/// collection's lock further up the stack (equality or hashing reached through
/// the collection's own `find`): `None` if `v` is not one of these or its lock is
/// held right now, so the caller falls back to identity instead of deadlocking.
pub fn collection_items_try(v: &CfmlValue) -> Option<(Kind, Vec<CfmlValue>)> {
    with_coll(v, |c| {
        let st = match c.st.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
        };
        Some((c.kind, st.ordered(c.kind)))
    })
    .flatten()
}

/// `Collections.unmodifiableList/Set(v)`: a read-only VIEW of `v`, which sees
/// every later change to `v` and refuses its own. `None` when `v` is not one of
/// these collections (the caller keeps whatever it did before).
pub fn unmodifiable_view(v: &CfmlValue, want_set: bool) -> Option<CfmlValue> {
    let (kind, st) = with_coll(v, |c| (c.kind, c.st.clone()))?;
    if is_readonly(v) {
        return Some(v.clone());
    }
    // The JDK picks the wrapper from the interface it is asked for and the
    // `RandomAccess` marker, not from the concrete class.
    let class = match (want_set, kind) {
        (true, _) => "java.util.Collections$UnmodifiableSet",
        (false, Kind::ArrayList) => "java.util.Collections$UnmodifiableRandomAccessList",
        (false, _) => "java.util.Collections$UnmodifiableList",
    };
    Some(wrap(JavaColl { kind, st, readonly: Some(class) }))
}

/// An immutable list holding `items`, reporting `class` (for the stream and
/// `List.of` shims: `java.util.ImmutableCollections$ListN`).
pub fn new_immutable_list(items: Vec<CfmlValue>, class: &'static str) -> CfmlValue {
    let mut st = State::new(Kind::ArrayList);
    st.items = items;
    wrap(JavaColl { kind: Kind::ArrayList, st: Arc::new(Mutex::new(st)), readonly: Some(class) })
}

/// Which collection `v` is, if it is one.
pub fn collection_kind(v: &CfmlValue) -> Option<Kind> {
    with_coll(v, |c| c.kind)
}

/// `createObject("java", cls)` — an empty, default-constructed collection;
/// `.init(...)` re-initialises it in place.
pub fn construct(class_lower: &str) -> Option<CfmlValue> {
    Kind::from_class_lower(class_lower).map(empty)
}

const HASH_MAX_CAPACITY: usize = 1 << 30;

fn table_size_for(n: usize) -> usize {
    // Java's HashMap.MAXIMUM_CAPACITY: `new HashSet(1L << 62)` is a 2^30 table there
    // too, and a larger cap overflows the `cap *= 2` growth step.
    n.clamp(1, HASH_MAX_CAPACITY).next_power_of_two()
}

// -------------------------------------------------------------------- errors

fn jerr(class: &str, msg: &str) -> CfmlError {
    CfmlError::new(msg.to_string(), CfmlErrorType::Custom(class.to_string()))
}

/// A Java exception with no message: Lucee reports its class name as the message.
fn jerr_bare(class: &str) -> CfmlError {
    jerr(class, class)
}

/// `UnsupportedOperationException`, as the JDK's unmodifiable collections throw it.
fn uoe() -> CfmlError {
    jerr_bare("java.lang.UnsupportedOperationException")
}

/// The class an unmodifiable collection reports, `None` for a modifiable one.
fn readonly_class(v: &CfmlValue) -> Option<&'static str> {
    with_coll(v, |c| c.readonly).flatten()
}

/// Is `v` an unmodifiable collection?
pub(crate) fn is_readonly(v: &CfmlValue) -> bool {
    readonly_class(v).is_some()
}

/// What an unmodifiable collection answers to a call that would change it, or
/// `None` when `m` does not change a collection.
///
/// `m` is the method (or the array member a BIF stands for), `args` the
/// arguments after the receiver, `len` the current size. The JDK wrappers throw
/// `UnsupportedOperationException` from their own methods; Lucee's array
/// functions have their own checks in front of some of them, whose messages are
/// reproduced here (Lucee 7.1.2, per path).
pub(crate) fn readonly_refusal(
    kind: Kind,
    m: &str,
    args: &[CfmlValue],
    len: usize,
    items: &dyn Fn() -> Vec<CfmlValue>,
) -> Option<CfmlError> {
    let at = |i: usize| args.get(i).map(|v| v.as_string()).unwrap_or_default();
    // The array-function family only applies to a List.
    if kind.is_list() {
        match m {
            "pop" | "shift" => {
                return Some(CfmlError::expression("can not pop Element from array".to_string()))
            }
            "swap" => {
                return Some(CfmlError::expression("can't swap values of array".to_string()))
            }
            "set" if args.len() >= 3 => {
                return Some(CfmlError::expression(format!(
                    "can not set Element at position [{}]",
                    at(0)
                )))
            }
            "deleteat" | "splice" => {
                return Some(CfmlError::expression(format!(
                    "can not remove Element at position [{}]",
                    at(0)
                )))
            }
            "delete" | "deletenocase" => {
                // Removing a value that is not there changes nothing, and
                // answers false, as it does for an array.
                let want = at(0);
                let nocase = m == "deletenocase";
                let pos = items().iter().position(|e| {
                    let t = e.as_string();
                    if nocase { t.eq_ignore_ascii_case(&want) } else { t == want }
                });
                return pos.map(|p| {
                    CfmlError::expression(format!("can not remove Element at position [{}]", p + 1))
                });
            }
            "insertat" => {
                return Some(CfmlError::expression(format!(
                    "can't insert value to array at position {}, array goes from 1 to {}",
                    at(0),
                    len
                )))
            }
            "append" | "prepend" | "push" | "unshift" | "resize" | "sort" => return Some(uoe()),
            _ => {}
        }
    }
    match m {
        "add" | "addall" | "addfirst" | "addlast" | "offer" | "offerfirst" | "offerlast"
        | "remove" | "removeall" | "retainall" | "removeif" | "removefirst" | "removelast"
        | "replaceall" | "clear" | "poll" | "pollfirst" | "polllast" | "sort" => Some(uoe()),
        _ => None,
    }
}

fn oob_len(i: i64, len: usize) -> CfmlError {
    jerr(
        "java.lang.IndexOutOfBoundsException",
        &format!("Index {} out of bounds for length {}", i, len),
    )
}

fn oob_size(i: i64, len: usize) -> CfmlError {
    jerr(
        "java.lang.IndexOutOfBoundsException",
        &format!("Index: {}, Size: {}", i, len),
    )
}

fn no_such_method(kind_class: &str, m: &str, args: &[CfmlValue]) -> CfmlError {
    let tys: Vec<&str> = args
        .iter()
        .map(|a| match a {
            CfmlValue::Int(_) | CfmlValue::Double(_) => "numeric",
            CfmlValue::String(_) => "string",
            CfmlValue::Bool(_) => "boolean",
            CfmlValue::Function(_) | CfmlValue::Closure(_) => "lucee.runtime.type.Closure",
            _ => "object",
        })
        .collect();
    jerr(
        "java.lang.NoSuchMethodException",
        &format!("No matching method for {}.{}({}) found.", kind_class, m, tys.join(",")),
    )
}

fn not_supported(kind_class: &str, m: &str) -> CfmlError {
    CfmlError::runtime(format!(
        "{}.{}() is not supported by RustCFML's shim",
        kind_class, m
    ))
}

fn java_type(v: &CfmlValue) -> &'static str {
    match v {
        CfmlValue::String(_) => "java.lang.String",
        CfmlValue::Int(_) => "java.lang.Long",
        CfmlValue::Double(_) => "java.lang.Double",
        CfmlValue::Bool(_) => "java.lang.Boolean",
        CfmlValue::Struct(_) => "lucee.runtime.type.StructImpl",
        CfmlValue::Array(_) => "lucee.runtime.type.ArrayImpl",
        CfmlValue::DateTime(_) => "lucee.runtime.type.dt.DateTimeImpl",
        CfmlValue::TimeSpan(_) => "lucee.runtime.type.dt.TimeSpanImpl",
        CfmlValue::Query(_) => "lucee.runtime.type.QueryImpl",
        #[cfg(feature = "component-instance")]
        CfmlValue::Instance(_) => "lucee.runtime.ComponentImpl",
        _ => "java.lang.Object",
    }
}

fn comparable(v: &CfmlValue) -> bool {
    matches!(
        v,
        CfmlValue::String(_)
            | CfmlValue::Int(_)
            | CfmlValue::Double(_)
            | CfmlValue::Bool(_)
            | CfmlValue::DateTime(_)
    )
}

/// `a.compareTo(b)` on the JVM, where `a` is the key being inserted and `b` an
/// element already present. Same-type only: a `Long` never compares with a
/// `Double` or a `String`, and the failure is the JVM's `ClassCastException`.
fn natural_cmp(a: &CfmlValue, b: &CfmlValue) -> Result<Ordering, CfmlError> {
    if matches!(a, CfmlValue::Null) {
        return Err(jerr(
            "java.lang.NullPointerException",
            "Cannot invoke \"java.lang.Comparable.compareTo(Object)\" because \"k1\" is null",
        ));
    }
    if !comparable(a) {
        let t = java_type(a);
        return Err(jerr(
            "java.lang.ClassCastException",
            &format!(
                "class {t} cannot be cast to class java.lang.Comparable ({t} is in unnamed module of loader org.apache.felix.framework.BundleWiringImpl$BundleClassLoader; java.lang.Comparable is in module java.base of loader 'bootstrap')"
            ),
        ));
    }
    Ok(match (a, b) {
        (CfmlValue::String(x), CfmlValue::String(y)) => x.encode_utf16().cmp(y.encode_utf16()),
        (CfmlValue::Int(x), CfmlValue::Int(y)) => x.cmp(y),
        (CfmlValue::Double(x), CfmlValue::Double(y)) => x.total_cmp(y),
        (CfmlValue::Bool(x), CfmlValue::Bool(y)) => x.cmp(y),
        (CfmlValue::DateTime(x), CfmlValue::DateTime(y)) => x.epoch_millis().cmp(&y.epoch_millis()),
        _ => {
            let (ta, tb) = (java_type(a), java_type(b));
            return Err(jerr(
                "java.lang.ClassCastException",
                &format!(
                    "class {tb} cannot be cast to class {ta} ({tb} and {ta} are in module java.base of loader 'bootstrap')"
                ),
            ));
        }
    })
}

type Cmp<'a> = dyn FnMut(&CfmlValue, &CfmlValue) -> Result<Ordering, CfmlError> + 'a;

/// Binary search of a sorted `items` for `key`: `Ok(i)` if present, `Err(pos)`
/// for the insertion point.
fn tree_search(
    items: &[CfmlValue],
    key: &CfmlValue,
    cmp: &mut Cmp<'_>,
) -> Result<Result<usize, usize>, CfmlError> {
    if items.is_empty() {
        cmp(key, key)?; // TreeMap.put's type/null check on an empty map
        return Ok(Err(0));
    }
    let (mut lo, mut hi) = (0usize, items.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        match cmp(key, &items[mid])? {
            Ordering::Equal => return Ok(Ok(mid)),
            Ordering::Less => hi = mid,
            Ordering::Greater => lo = mid + 1,
        }
    }
    Ok(Err(lo))
}

/// [`tree_search`] over the live elements of a TreeSet, one element read at a
/// time: the search costs `log n` element clones, not a clone of the whole set.
/// The state lock is not held across a comparison, because a comparator closure
/// may call back into the collection.
fn tree_search_live(
    object: &CfmlValue,
    key: &CfmlValue,
    cmp: &mut Cmp<'_>,
) -> Result<Result<usize, usize>, CfmlError> {
    let len = st_of(object, |s| s.items.len());
    if len == 0 {
        cmp(key, key)?; // TreeMap.put's type/null check on an empty map
        return Ok(Err(0));
    }
    let (mut lo, mut hi) = (0usize, len);
    while lo < hi {
        let mid = (lo + hi) / 2;
        // A comparator that shrank the set under us: stop at what is there.
        let Some(at) = st_of(object, |s| s.items.get(mid).cloned()) else { break };
        match cmp(key, &at)? {
            Ordering::Equal => return Ok(Ok(mid)),
            Ordering::Less => hi = mid,
            Ordering::Greater => lo = mid + 1,
        }
    }
    Ok(Err(lo))
}

fn tree_add(st: &mut State, v: CfmlValue, cmp: &mut Cmp<'_>) -> Result<bool, CfmlError> {
    match tree_search(&st.items, &v, cmp)? {
        Ok(_) => Ok(false),
        Err(p) => {
            st.items.insert(p, v);
            st.mods += 1;
            Ok(true)
        }
    }
}

// ---------------------------------------------------------------- formatting

/// `StackOverflowError`: what the JVM throws when `toString()` walks a graph that
/// reaches itself through another container (catchable, like on Lucee).
fn so_error() -> CfmlError {
    jerr_bare("java.lang.StackOverflowError")
}

/// Containers entered by the `toString` walk in progress; meeting one again is
/// a cycle.
type Path = Vec<usize>;

fn enter(path: &mut Path, ptr: usize) -> Result<(), CfmlError> {
    if path.contains(&ptr) || !cfml_common::stack_guard::has_headroom(cfml_common::stack_guard::WALK_RED_ZONE) {
        return Err(so_error());
    }
    path.push(ptr);
    Ok(())
}

/// `String.valueOf(element)` as `AbstractCollection.toString` prints it.
fn jstr(v: &CfmlValue, outer: Option<*const ()>, path: &mut Path) -> Result<String, CfmlError> {
    Ok(match v {
        CfmlValue::Null => "null".into(),
        CfmlValue::String(s) => s.to_string(),
        CfmlValue::Int(i) => i.to_string(),
        CfmlValue::Double(d) => {
            if d.is_finite() && d.fract() == 0.0 && d.abs() < 1e7 {
                format!("{:.1}", d)
            } else {
                v.as_string()
            }
        }
        CfmlValue::Bool(b) => b.to_string(),
        CfmlValue::Array(a) => {
            enter(path, a.backing_ptr())?;
            let parts = a
                .snapshot()
                .iter()
                .map(|e| jstr(e, outer, path))
                .collect::<Result<Vec<String>, CfmlError>>()?;
            path.pop();
            format!("[{}]", parts.join(", "))
        }
        CfmlValue::Struct(s) => {
            enter(path, s.backing_ptr())?;
            let parts = s
                .snapshot()
                .iter()
                .map(|(k, val)| Ok(format!("{}={{{}}}", k.to_uppercase(), jstr(val, outer, path)?)))
                .collect::<Result<Vec<String>, CfmlError>>()?;
            path.pop();
            format!("{{{}}}", parts.join(", "))
        }
        CfmlValue::NativeObject(o) => {
            if outer == Some(Arc::as_ptr(o) as *const ()) {
                return Ok("(this Collection)".into());
            }
            if with_coll(v, |_| ()).is_some() {
                coll_to_string_in(v, path)?
            } else {
                v.as_string()
            }
        }
        other => other.as_string(),
    })
}

fn coll_to_string_in(v: &CfmlValue, path: &mut Path) -> Result<String, CfmlError> {
    let me = match v {
        CfmlValue::NativeObject(o) => Some(Arc::as_ptr(o) as *const ()),
        _ => None,
    };
    if let Some(p) = me {
        enter(path, p as usize)?;
    }
    let items = collection_items(v).unwrap_or_default();
    let parts = items
        .iter()
        .map(|e| jstr(e, me, path))
        .collect::<Result<Vec<String>, CfmlError>>()?;
    if me.is_some() {
        path.pop();
    }
    Ok(format!("[{}]", parts.join(", ")))
}

fn coll_to_string(v: &CfmlValue) -> Result<String, CfmlError> {
    coll_to_string_in(v, &mut Vec::new())
}

/// Case-insensitive CFML truthiness of a callback result (`removeIf`).
fn truthy(v: &CfmlValue) -> bool {
    v.is_true()
}

// ------------------------------------------------------------- argument help

fn to_index(v: &CfmlValue) -> Result<i64, CfmlError> {
    match v {
        CfmlValue::Int(i) => Ok(*i),
        CfmlValue::Double(d) => Ok(*d as i64),
        CfmlValue::String(s) => s
            .trim()
            .parse::<f64>()
            .map(|d| d as i64)
            .map_err(|_| CfmlError::runtime(format!("can't cast [{}] string to a number value", s))),
        other => Err(CfmlError::runtime(format!(
            "can't cast [{}] to a number value",
            other.as_string()
        ))),
    }
}

/// A `Collection` argument: one of these collections, or a CFML array (which
/// Lucee passes as a `java.util.List`).
fn arg_items(v: Option<&CfmlValue>) -> Result<Vec<CfmlValue>, CfmlError> {
    match v {
        Some(CfmlValue::Array(a)) => Ok(a.snapshot()),
        Some(x) => collection_items(x).ok_or_else(|| {
            if matches!(x, CfmlValue::Null) {
                jerr(
                    "java.lang.NullPointerException",
                    "Cannot invoke \"java.util.Collection.iterator()\" because \"c\" is null",
                )
            } else {
                CfmlError::runtime(format!(
                    "Can't cast {} to a java.util.Collection",
                    x.type_name()
                ))
            }
        }),
        None => Err(CfmlError::runtime("missing Collection argument".to_string())),
    }
}

fn is_callable(v: &CfmlValue) -> bool {
    matches!(v, CfmlValue::Function(_) | CfmlValue::Closure(_))
}

fn int(n: usize) -> CfmlValue {
    CfmlValue::Int(n as i64)
}

fn boolean(b: bool) -> CfmlResult {
    Ok(CfmlValue::Bool(b))
}

// ----------------------------------------------------------------- iterators

#[derive(Debug)]
struct IterState {
    snap: Option<Vec<CfmlValue>>,
    cursor: usize,
    last: Option<usize>,
    expected: u64,
}

#[derive(Debug)]
pub struct JavaIter {
    src: CfmlValue,
    kind: Kind,
    class: &'static str,
    list_iter: bool,
    st: Mutex<IterState>,
}

impl CfmlNative for JavaIter {
    fn class_name(&self) -> &str {
        self.class
    }
    fn call_method(&mut self, name: &str, _a: Vec<CfmlValue>) -> CfmlResult {
        Err(not_supported(self.class, name))
    }
    fn needs_exclusive(&self) -> bool {
        false
    }
    fn visit_values(&self, f: &mut dyn FnMut(&CfmlValue)) {
        f(&self.src);
    }
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

fn make_iter(
    src: &CfmlValue,
    kind: Kind,
    snap: Option<Vec<CfmlValue>>,
    cursor: usize,
    list_iter: bool,
    class: &'static str,
) -> CfmlValue {
    let expected = with_coll(src, |c| c.lock().mods).unwrap_or(0);
    wrap(JavaIter {
        src: src.clone(),
        kind,
        class,
        list_iter,
        st: Mutex::new(IterState { snap, cursor, last: None, expected }),
    })
}

fn iterator_class(kind: Kind, list_iter: bool) -> &'static str {
    match (kind, list_iter) {
        (Kind::ArrayList, false) => "java.util.ArrayList$Itr",
        (Kind::ArrayList, true) => "java.util.ArrayList$ListItr",
        (Kind::LinkedList, _) => "java.util.LinkedList$ListItr",
        (Kind::HashSet, _) => "java.util.HashMap$KeyIterator",
        (Kind::LinkedHashSet, _) => "java.util.LinkedHashMap$LinkedKeyIterator",
        (Kind::TreeSet, _) => "java.util.TreeMap$KeyIterator",
    }
}

/// Dispatch a method on an iterator value. `None` when `object` is not one.
pub(crate) fn dispatch_iter(
    vm: &mut CfmlVirtualMachine,
    object: &CfmlValue,
    m: &str,
    args: Vec<CfmlValue>,
    locals: &ValueMap,
) -> Option<CfmlResult> {
    with_iter(object, |_| ())?;
    if m == "foreachremaining" {
        let Some(cb) = args.first().cloned() else {
            return Some(Err(not_supported("java.util.Iterator", m)));
        };
        let mut rest = Vec::new();
        loop {
            match with_iter(object, |it| iter_has_next(it)).unwrap_or(false) {
                false => break,
                true => match with_iter(object, |it| iter_next(it)).unwrap() {
                    Ok(v) => rest.push(v),
                    Err(e) => return Some(Err(e)),
                },
            }
        }
        let arr = CfmlValue::array(rest);
        let f = CfmlVirtualMachine::builtin_fn_value("arrayEach");
        return Some(vm.call_function(&f, vec![arr, cb], locals).map(|_| CfmlValue::Null));
    }
    Some(
        with_iter(object, |it| iter_method(it, m, &args))
            .unwrap_or_else(|| Ok(CfmlValue::Null)),
    )
}

fn iter_len(it: &JavaIter, st: &IterState) -> usize {
    match &st.snap {
        Some(s) => s.len(),
        None => with_coll(&it.src, |c| c.lock().items.len()).unwrap_or(0),
    }
}

fn iter_has_next(it: &JavaIter) -> bool {
    let st = it.st.lock().unwrap_or_else(|e| e.into_inner());
    st.cursor != iter_len(it, &st)
}

fn check_mods(it: &JavaIter, st: &IterState) -> Result<(), CfmlError> {
    let now = with_coll(&it.src, |c| c.lock().mods).unwrap_or(0);
    if now != st.expected {
        return Err(jerr_bare("java.util.ConcurrentModificationException"));
    }
    Ok(())
}

fn iter_elem(it: &JavaIter, st: &IterState, i: usize) -> Option<CfmlValue> {
    match &st.snap {
        Some(s) => s.get(i).cloned(),
        None => with_coll(&it.src, |c| c.lock().items.get(i).cloned()).flatten(),
    }
}

fn iter_next(it: &JavaIter) -> CfmlResult {
    let mut st = it.st.lock().unwrap_or_else(|e| e.into_inner());
    check_mods(it, &st)?;
    let i = st.cursor;
    match iter_elem(it, &st, i) {
        Some(v) => {
            st.cursor = i + 1;
            st.last = Some(i);
            Ok(v)
        }
        None => Err(jerr_bare("java.util.NoSuchElementException")),
    }
}

fn iter_method(it: &JavaIter, m: &str, args: &[CfmlValue]) -> CfmlResult {
    match m {
        "hasnext" => boolean(iter_has_next(it)),
        "next" => iter_next(it),
        "remove" => {
            let mut st = it.st.lock().unwrap_or_else(|e| e.into_inner());
            let Some(last) = st.last else {
                return Err(jerr_bare("java.lang.IllegalStateException"));
            };
            check_mods(it, &st)?;
            if is_readonly(&it.src) {
                return Err(uoe());
            }
            if it.kind.is_list() {
                with_coll(&it.src, |c| {
                    let mut s = c.lock();
                    if last < s.items.len() {
                        s.items.remove(last);
                        s.mods += 1;
                    }
                    st.expected = s.mods;
                });
                st.cursor = last;
            } else {
                let el = st.snap.as_ref().and_then(|s| s.get(last).cloned());
                if let Some(el) = el {
                    with_coll(&it.src, |c| {
                        let mut s = c.lock();
                        let found = if it.kind == Kind::TreeSet {
                            s.items.iter().position(|e| java_equals(e, &el).unwrap_or(false))
                        } else {
                            let h = java_hash_code(&el);
                            s.find(&el, h)
                        };
                        if let Some(i) = found {
                            s.remove_at(i);
                        }
                        st.expected = s.mods;
                    });
                }
            }
            st.last = None;
            Ok(CfmlValue::Null)
        }
        "hasprevious" if it.list_iter => {
            let st = it.st.lock().unwrap_or_else(|e| e.into_inner());
            boolean(st.cursor != 0)
        }
        "previous" if it.list_iter => {
            let mut st = it.st.lock().unwrap_or_else(|e| e.into_inner());
            check_mods(it, &st)?;
            if st.cursor == 0 {
                return Err(jerr_bare("java.util.NoSuchElementException"));
            }
            let i = st.cursor - 1;
            match iter_elem(it, &st, i) {
                Some(v) => {
                    st.cursor = i;
                    st.last = Some(i);
                    Ok(v)
                }
                None => Err(jerr_bare("java.util.ConcurrentModificationException")),
            }
        }
        "nextindex" if it.list_iter => {
            let st = it.st.lock().unwrap_or_else(|e| e.into_inner());
            Ok(int(st.cursor))
        }
        "previousindex" if it.list_iter => {
            let st = it.st.lock().unwrap_or_else(|e| e.into_inner());
            Ok(CfmlValue::Int(st.cursor as i64 - 1))
        }
        "set" if it.list_iter => {
            let st = it.st.lock().unwrap_or_else(|e| e.into_inner());
            let Some(last) = st.last else {
                return Err(jerr_bare("java.lang.IllegalStateException"));
            };
            check_mods(it, &st)?;
            let v = args.first().cloned().unwrap_or(CfmlValue::Null);
            with_coll(&it.src, |c| {
                if let Some(slot) = c.lock().items.get_mut(last) {
                    *slot = v;
                }
            });
            Ok(CfmlValue::Null)
        }
        "add" if it.list_iter => {
            let mut st = it.st.lock().unwrap_or_else(|e| e.into_inner());
            check_mods(it, &st)?;
            let v = args.first().cloned().unwrap_or(CfmlValue::Null);
            let at = st.cursor;
            with_coll(&it.src, |c| {
                let mut s = c.lock();
                let pos = at.min(s.items.len());
                s.items.insert(pos, v);
                s.mods += 1;
                st.expected = s.mods;
            });
            st.cursor = at + 1;
            st.last = None;
            Ok(CfmlValue::Null)
        }
        "getclass" => Ok(crate::java_shims::make_class_shim(it.class)),
        other => Err(not_supported(it.class, other)),
    }
}

// ------------------------------------------------------------ method dispatch

/// Lucee resolves these names on a `List` as CFML array member functions before
/// it looks for a Java method (so `list.contains(x)` answers the 1-based index
/// and `list.map(fn)` returns a CFML array). Reproduced by delegating to the
/// array BIF on a snapshot and copying the result back.
const ARRAY_MEMBERS: &[&str] = &[
    "append", "avg", "clear", "contains", "containsnocase", "delete", "deleteat",
    "deletenocase", "each", "every", "filter", "find", "findall", "findallnocase",
    "findnocase", "first", "indexexists", "insertat", "isdefined", "last", "len", "map",
    "max", "median", "merge", "mid", "min", "pop", "prepend", "push", "reduce",
    "removeduplicates", "resize", "reverse", "set", "shift", "slice", "some", "sort",
    "splice", "sum", "swap", "tolist", "unshift",
];

const MUTATING_MEMBERS: &[&str] = &[
    "append", "clear", "delete", "deleteat", "deletenocase", "insertat", "pop", "prepend",
    "push", "resize", "set", "shift", "sort", "splice", "swap", "unshift",
];

fn kind_of(object: &CfmlValue) -> Option<Kind> {
    collection_kind(object)
}

/// Dispatch a method call on a collection. `None` when `object` is not one.
pub(crate) fn dispatch(
    vm: &mut CfmlVirtualMachine,
    object: &CfmlValue,
    m: &str,
    args: Vec<CfmlValue>,
    locals: &ValueMap,
) -> Option<CfmlResult> {
    if with_iter(object, |_| ()).is_some() {
        return dispatch_iter(vm, object, m, args, locals);
    }
    let kind = kind_of(object)?;
    // A query column proxy reaches Java as its current-row value.
    let args = args.into_iter().map(unproxy).collect();
    Some(call(vm, object, kind, m, args, locals))
}

fn unproxy(v: CfmlValue) -> CfmlValue {
    match v {
        CfmlValue::QueryColumn(col, row) => col.get(row).cloned().unwrap_or(CfmlValue::Null),
        other => other,
    }
}

fn st_of<R>(object: &CfmlValue, f: impl FnOnce(&mut State) -> R) -> R {
    with_coll(object, |c| f(&mut c.lock())).expect("collection")
}

fn items_of(object: &CfmlValue) -> Vec<CfmlValue> {
    st_of(object, |s| s.items.clone())
}

fn ordered_of(object: &CfmlValue, kind: Kind) -> Vec<CfmlValue> {
    st_of(object, |s| s.ordered(kind))
}

fn call_bif(
    vm: &mut CfmlVirtualMachine,
    name: &str,
    args: Vec<CfmlValue>,
    locals: &ValueMap,
) -> CfmlResult {
    let f = CfmlVirtualMachine::builtin_fn_value(name);
    vm.call_function(&f, args, locals)
}

/// `Collections.sort` and `Collections.reverse` on a `java.util` List, and
/// `sort(list, comparator)` on a CFML array as well. `None` leaves the call to
/// the CFML-array handler.
pub(crate) fn collections_static(
    vm: &mut CfmlVirtualMachine,
    m: &str,
    args: &[CfmlValue],
    locals: &ValueMap,
) -> Option<CfmlResult> {
    if !matches!(m, "sort" | "reverse") {
        return None;
    }
    let target = args.first()?;
    let comparator = args.get(1).filter(|f| m == "sort" && !matches!(f, CfmlValue::Null));
    if let (CfmlValue::Array(_), Some(f)) = (target, comparator) {
        return Some(call_bif(vm, "arraySort", vec![target.clone(), f.clone()], locals).map(|_| CfmlValue::Null));
    }
    if matches!(target, CfmlValue::Array(_)) {
        return None;
    }
    if !matches!(collection_kind(target), Some(Kind::ArrayList | Kind::LinkedList)) {
        return Some(Err(no_such_method("java.util.Collections", m, args)));
    }
    if is_readonly(target) {
        return Some(Err(uoe()));
    }
    if m == "reverse" {
        st_of(target, |s| s.items.reverse());
        return Some(Ok(CfmlValue::Null));
    }
    if let Some(f) = comparator {
        return dispatch(vm, target, "sort", vec![f.clone()], locals);
    }
    let mut items = items_of(target);
    // Every pair is comparable once each element is comparable with the first,
    // so the sort itself cannot fail half way.
    if items.len() > 1 {
        for v in &items {
            if let Err(e) = natural_cmp(&items[0], v).and(natural_cmp(v, &items[0])) {
                return Some(Err(e));
            }
        }
    }
    items.sort_by(|a, b| natural_cmp(a, b).unwrap_or(Ordering::Equal));
    st_of(target, |s| {
        s.items = items;
        s.mods += 1;
    });
    Some(Ok(CfmlValue::Null))
}

/// Run the comparator closure on two elements → sign.
fn closure_cmp(
    vm: &mut CfmlVirtualMachine,
    f: &CfmlValue,
    a: &CfmlValue,
    b: &CfmlValue,
    locals: &ValueMap,
) -> Result<Ordering, CfmlError> {
    let r = vm.call_function(f, vec![a.clone(), b.clone()], locals)?;
    let n = match &r {
        CfmlValue::Int(i) => *i as f64,
        CfmlValue::Double(d) => *d,
        other => other.as_string().trim().parse::<f64>().unwrap_or(0.0),
    };
    Ok(if n < 0.0 {
        Ordering::Less
    } else if n > 0.0 {
        Ordering::Greater
    } else {
        Ordering::Equal
    })
}

/// A TreeSet comparison function over the set's comparator (or natural order),
/// honouring `descendingSet()`.
fn tree_cmp_fn<'a>(
    vm: &'a mut CfmlVirtualMachine,
    comparator: Option<CfmlValue>,
    reversed: bool,
    locals: &'a ValueMap,
) -> impl FnMut(&CfmlValue, &CfmlValue) -> Result<Ordering, CfmlError> + 'a {
    move |a, b| {
        let (x, y) = if reversed { (b, a) } else { (a, b) };
        match &comparator {
            Some(f) => closure_cmp(vm, f, x, y, locals),
            None => natural_cmp(x, y),
        }
    }
}

fn new_like_tree(items: Vec<CfmlValue>, comparator: Option<CfmlValue>, reversed: bool) -> CfmlValue {
    let v = empty(Kind::TreeSet);
    with_coll(&v, |c| {
        let mut s = c.lock();
        s.items = items;
        s.comparator = comparator;
        s.reversed = reversed;
    });
    v
}

fn clone_coll(object: &CfmlValue, kind: Kind) -> CfmlValue {
    let st = with_coll(object, |c| c.lock().clone()).expect("collection");
    let mut st = st;
    if kind == Kind::HashSet {
        // HashMap.clone() re-sizes from the element count.
        st.cap = table_size_for((st.items.len() as f32 / st.load) as usize + 1);
    }
    wrap(JavaColl { kind, st: Arc::new(Mutex::new(st)), readonly: None })
}

#[allow(clippy::too_many_lines)]
fn call(
    vm: &mut CfmlVirtualMachine,
    object: &CfmlValue,
    kind: Kind,
    m: &str,
    args: Vec<CfmlValue>,
    locals: &ValueMap,
) -> CfmlResult {
    let class = readonly_class(object).unwrap_or(kind.class());
    let is_list = kind.is_list();
    let a0 = args.first();

    // ---- unmodifiable ----
    if is_readonly(object) {
        let len = st_of(object, |s| s.items.len());
        if let Some(e) = readonly_refusal(kind, m, &args, len, &|| items_of(object)) {
            return Err(e);
        }
    }

    // ---- universal ----
    match m {
        "getclass" => return Ok(crate::java_shims::make_class_shim(class)),
        "init" => return init(vm, object, kind, &args, locals),
        "size" => return Ok(int(st_of(object, |s| s.items.len()))),
        "isempty" => return boolean(st_of(object, |s| s.items.is_empty())),
        "tostring" if args.is_empty() => return Ok(CfmlValue::string(coll_to_string(object)?)),
        "hashcode" if args.is_empty() => {
            let items = items_of(object);
            let h = if is_list {
                items.iter().fold(1i32, |h, e| h.wrapping_mul(31).wrapping_add(java_hash_code(e)))
            } else {
                items.iter().fold(0i32, |h, e| h.wrapping_add(java_hash_code(e)))
            };
            return Ok(CfmlValue::Int(h as i64));
        }
        "equals" => {
            let Some(other) = a0 else { return boolean(false) };
            let mine = ordered_of(object, kind);
            let theirs: Option<Vec<CfmlValue>> = match (other, collection_kind(other)) {
                (_, Some(k)) if k.is_list() == is_list => collection_items(other),
                (CfmlValue::Array(a), None) if is_list => Some(a.snapshot()),
                _ => None,
            };
            let Some(theirs) = theirs else { return boolean(false) };
            if mine.len() != theirs.len() {
                return boolean(false);
            }
            let eq = if is_list {
                mine.iter().zip(theirs.iter()).all(|(x, y)| java_equals(x, y).unwrap_or(false))
            } else {
                mine.iter().all(|x| theirs.iter().any(|y| java_equals(x, y).unwrap_or(false)))
            };
            return boolean(eq);
        }
        "clone" => return Ok(clone_coll(object, kind)),
        "iterator" => {
            return Ok(if is_list {
                make_iter(object, kind, None, 0, false, iterator_class(kind, false))
            } else {
                make_iter(object, kind, Some(ordered_of(object, kind)), 0, false, iterator_class(kind, false))
            })
        }
        "toarray" => {
            let items = ordered_of(object, kind);
            return Ok(CfmlValue::array(items));
        }
        "foreach" if a0.map(is_callable).unwrap_or(false) => {
            let arr = CfmlValue::array(ordered_of(object, kind));
            call_bif(vm, "arrayEach", vec![arr, args[0].clone()], locals)?;
            return Ok(CfmlValue::Null);
        }
        "removeif" if a0.map(is_callable).unwrap_or(false) => {
            let items = ordered_of(object, kind);
            let arr = CfmlValue::array(items.clone());
            let flags = call_bif(vm, "arrayMap", vec![arr, args[0].clone()], locals)?;
            let flags = match flags {
                CfmlValue::Array(a) => a.snapshot(),
                _ => Vec::new(),
            };
            let mut removed = false;
            st_of(object, |s| {
                for (el, f) in items.iter().zip(flags.iter()) {
                    if truthy(f) {
                        let found = if is_list {
                            // first identical-by-equals position (duplicates are
                            // each tested by their own flag, in order)
                            s.items.iter().position(|e| java_equals(e, el).unwrap_or(false))
                        } else if kind == Kind::TreeSet {
                            s.items.iter().position(|e| java_equals(e, el).unwrap_or(false))
                        } else {
                            s.find(el, java_hash_code(el))
                        };
                        if let Some(i) = found {
                            s.remove_at(i);
                            removed = true;
                        }
                    }
                }
            });
            return boolean(removed);
        }
        "containsall" => {
            let want = arg_items(a0)?;
            return boolean(want.iter().all(|w| contains_el(object, kind, w, vm, locals)));
        }
        "stream" | "parallelstream" | "spliterator" => return Err(not_supported(class, m)),
        _ => {}
    }

    if is_list {
        return list_call(vm, object, kind, m, args, locals);
    }
    set_call(vm, object, kind, m, args, locals)
}

/// Membership without a mutable borrow of the state (TreeSet may run a closure).
/// Reads the elements in place; nothing is copied out of the collection.
fn contains_el(
    object: &CfmlValue,
    kind: Kind,
    w: &CfmlValue,
    vm: &mut CfmlVirtualMachine,
    locals: &ValueMap,
) -> bool {
    match kind {
        Kind::ArrayList | Kind::LinkedList => {
            st_of(object, |s| s.items.iter().any(|e| java_equals(e, w).unwrap_or(false)))
        }
        Kind::HashSet | Kind::LinkedHashSet => {
            let h = java_hash_code(w);
            st_of(object, |s| s.find(w, h).is_some())
        }
        Kind::TreeSet => {
            let (cmpf, rev) = st_of(object, |s| (s.comparator.clone(), s.reversed));
            let mut f = tree_cmp_fn(vm, cmpf, rev, locals);
            matches!(tree_search_live(object, w, &mut f), Ok(Ok(_)))
        }
    }
}

fn init(
    vm: &mut CfmlVirtualMachine,
    object: &CfmlValue,
    kind: Kind,
    args: &[CfmlValue],
    locals: &ValueMap,
) -> CfmlResult {
    let mut fresh = State::new(kind);
    match args.first() {
        None => {}
        Some(a) if is_callable(a) && kind == Kind::TreeSet => {
            fresh.comparator = Some(a.clone());
        }
        Some(CfmlValue::Int(_)) | Some(CfmlValue::Double(_)) if kind != Kind::TreeSet => {
            let n = to_index(args.first().unwrap())?;
            if n < 0 {
                return Err(jerr(
                    "java.lang.IllegalArgumentException",
                    &format!("Illegal Capacity: {}", n),
                ));
            }
            if kind == Kind::HashSet {
                fresh.cap = table_size_for(n as usize);
                if let Some(lf) = args.get(1) {
                    fresh.load = match lf {
                        CfmlValue::Int(i) => *i as f32,
                        CfmlValue::Double(d) => *d as f32,
                        _ => 0.75,
                    };
                }
            }
        }
        Some(src) => {
            let items = arg_items(Some(src))?;
            match kind {
                Kind::ArrayList | Kind::LinkedList => fresh.items = items,
                Kind::LinkedHashSet => {
                    for it in items {
                        fresh.hash_add(it, kind);
                    }
                }
                Kind::HashSet => {
                    fresh.cap = table_size_for(((items.len() as f32 / 0.75) as usize + 1).max(16));
                    for it in items {
                        fresh.hash_add(it, kind);
                    }
                }
                Kind::TreeSet => {
                    let mut f = tree_cmp_fn(vm, None, false, locals);
                    for it in items {
                        tree_add(&mut fresh, it, &mut f)?;
                    }
                }
            }
        }
    }
    st_of(object, |s| *s = fresh);
    Ok(object.clone())
}

// ---- lists ---------------------------------------------------------------

fn check_get(i: i64, len: usize) -> Result<usize, CfmlError> {
    if i < 0 || i as usize >= len {
        Err(oob_len(i, len))
    } else {
        Ok(i as usize)
    }
}

#[allow(clippy::too_many_lines)]
fn list_call(
    vm: &mut CfmlVirtualMachine,
    object: &CfmlValue,
    kind: Kind,
    m: &str,
    args: Vec<CfmlValue>,
    locals: &ValueMap,
) -> CfmlResult {
    let class = readonly_class(object).unwrap_or(kind.class());
    let a0 = args.first();
    let linked = kind == Kind::LinkedList;
    let nse = || jerr_bare("java.util.NoSuchElementException");

    // sort(comparator) is Java's; any other sort(...) is the CFML member.
    let native_sort = m == "sort" && a0.map(is_callable).unwrap_or(false);
    if ARRAY_MEMBERS.contains(&m) && m != "clear" && m != "isempty" && !native_sort {
        return shadow_call(vm, object, kind, m, args, locals);
    }

    match m {
        "get" => {
            let i = to_index(a0.ok_or_else(|| no_such_method(class, m, &args))?)?;
            if linked {
                let len = st_of(object, |s| s.items.len());
                if i < 0 || i as usize >= len {
                    return Err(oob_size(i, len));
                }
            }
            st_of(object, |s| {
                let i = check_get(i, s.items.len())?;
                Ok(s.items[i].clone())
            })
        }
        "add" | "addlast" | "offer" | "offerlast" if args.len() == 1 && (m == "add" || linked) => {
            st_of(object, |s| {
                s.items.push(args[0].clone());
                s.mods += 1;
            });
            if m == "addlast" {
                Ok(CfmlValue::Null)
            } else {
                boolean(true)
            }
        }
        "add" if args.len() == 2 => {
            let i = to_index(&args[0])?;
            st_of(object, |s| {
                if i < 0 || i as usize > s.items.len() {
                    return Err(oob_size(i, s.items.len()));
                }
                s.items.insert(i as usize, args[1].clone());
                s.mods += 1;
                Ok(CfmlValue::Null)
            })
        }
        "addfirst" | "offerfirst" if linked && args.len() == 1 => {
            st_of(object, |s| {
                s.items.insert(0, args[0].clone());
                s.mods += 1;
            });
            if m == "offerfirst" { boolean(true) } else { Ok(CfmlValue::Null) }
        }
        "addall" => {
            let (at, src) = if args.len() == 2 {
                (Some(to_index(&args[0])?), arg_items(args.get(1))?)
            } else {
                (None, arg_items(a0)?)
            };
            st_of(object, |s| {
                if let Some(i) = at {
                    if i < 0 || i as usize > s.items.len() {
                        return Err(oob_size(i, s.items.len()));
                    }
                }
                if src.is_empty() {
                    return Ok(CfmlValue::Bool(false));
                }
                let pos = at.map(|i| i as usize).unwrap_or(s.items.len());
                s.items.splice(pos..pos, src);
                s.mods += 1;
                Ok(CfmlValue::Bool(true))
            })
        }
        // remove(Object): a CFML number is a boxed Double/Long, never an `int`,
        // so Lucee's overload resolution picks remove(Object) — the VALUE.
        "remove" if args.len() == 1 => st_of(object, |s| {
            match s.items.iter().position(|e| java_equals(e, &args[0]).unwrap_or(false)) {
                Some(i) => {
                    s.remove_at(i);
                    Ok(CfmlValue::Bool(true))
                }
                None => Ok(CfmlValue::Bool(false)),
            }
        }),
        "remove" | "removefirst" if linked && args.is_empty() => st_of(object, |s| {
            if s.items.is_empty() {
                return Err(nse());
            }
            let v = s.items.remove(0);
            s.mods += 1;
            Ok(v)
        }),
        "removelast" if linked => st_of(object, |s| {
            let v = s.items.pop().ok_or_else(nse)?;
            s.mods += 1;
            Ok(v)
        }),
        "getfirst" | "element" if linked => st_of(object, |s| s.items.first().cloned().ok_or_else(nse)),
        "getlast" if linked => st_of(object, |s| s.items.last().cloned().ok_or_else(nse)),
        "peek" | "peekfirst" if linked => {
            Ok(st_of(object, |s| s.items.first().cloned().unwrap_or(CfmlValue::Null)))
        }
        "peeklast" if linked => {
            Ok(st_of(object, |s| s.items.last().cloned().unwrap_or(CfmlValue::Null)))
        }
        "poll" | "pollfirst" if linked => Ok(st_of(object, |s| {
            if s.items.is_empty() {
                CfmlValue::Null
            } else {
                s.mods += 1;
                s.items.remove(0)
            }
        })),
        "polllast" if linked => Ok(st_of(object, |s| {
            s.mods += 1;
            s.items.pop().unwrap_or(CfmlValue::Null)
        })),
        "removefirstoccurrence" if linked && args.len() == 1 => list_call(vm, object, kind, "remove", args, locals),
        "removelastoccurrence" if linked && args.len() == 1 => st_of(object, |s| {
            match s.items.iter().rposition(|e| java_equals(e, &args[0]).unwrap_or(false)) {
                Some(i) => {
                    s.remove_at(i);
                    Ok(CfmlValue::Bool(true))
                }
                None => Ok(CfmlValue::Bool(false)),
            }
        }),
        "descendingiterator" if linked => {
            let mut items = items_of(object);
            items.reverse();
            Ok(make_iter(
                object,
                kind,
                Some(items),
                0,
                false,
                "java.util.LinkedList$DescendingIterator",
            ))
        }
        "indexof" | "lastindexof" => {
            let target = a0.ok_or_else(|| no_such_method(class, m, &args))?;
            let items = items_of(object);
            let pos = if m == "indexof" {
                items.iter().position(|e| java_equals(e, target).unwrap_or(false))
            } else {
                items.iter().rposition(|e| java_equals(e, target).unwrap_or(false))
            };
            Ok(CfmlValue::Int(pos.map(|p| p as i64).unwrap_or(-1)))
        }
        "removeall" | "retainall" => {
            let other = arg_items(a0)?;
            let retain = m == "retainall";
            st_of(object, |s| {
                let before = s.items.len();
                s.items.retain(|e| {
                    let inn = other.iter().any(|o| java_equals(e, o).unwrap_or(false));
                    inn == retain
                });
                let changed = s.items.len() != before;
                if changed {
                    s.mods += 1;
                }
                Ok(CfmlValue::Bool(changed))
            })
        }
        "replaceall" if a0.map(is_callable).unwrap_or(false) => {
            let arr = CfmlValue::array(items_of(object));
            let out = call_bif(vm, "arrayMap", vec![arr, args[0].clone()], locals)?;
            if let CfmlValue::Array(a) = out {
                st_of(object, |s| s.items = a.snapshot());
            }
            Ok(CfmlValue::Null)
        }
        "sort" if args.len() == 1 => {
            // sort(Comparator): a CFML closure with (a, b) → number.
            let arr = CfmlValue::array(items_of(object));
            call_bif(vm, "arraySort", vec![arr.clone(), args[0].clone()], locals)?;
            if let CfmlValue::Array(a) = &arr {
                st_of(object, |s| {
                    s.items = a.snapshot();
                    s.mods += 1;
                });
            }
            Ok(CfmlValue::Null)
        }
        "clear" => {
            st_of(object, |s| {
                s.items.clear();
                s.mods += 1;
            });
            Ok(object.clone())
        }
        "sublist" if args.len() == 2 => {
            let (from, to) = (to_index(&args[0])?, to_index(&args[1])?);
            let items = items_of(object);
            if from < 0 {
                return Err(jerr("java.lang.IndexOutOfBoundsException", &format!("fromIndex = {}", from)));
            }
            if to as usize > items.len() {
                return Err(jerr("java.lang.IndexOutOfBoundsException", &format!("toIndex = {}", to)));
            }
            if from > to {
                return Err(jerr(
                    "java.lang.IllegalArgumentException",
                    &format!("fromIndex({}) > toIndex({})", from, to),
                ));
            }
            // A detached copy, not a write-through view (docs/known-issues.md).
            Ok(if linked {
                new_linked_list(items[from as usize..to as usize].to_vec())
            } else {
                new_array_list(items[from as usize..to as usize].to_vec())
            })
        }
        "listiterator" => {
            let at = match a0 {
                Some(v) => to_index(v)?,
                None => 0,
            };
            let len = st_of(object, |s| s.items.len());
            if at < 0 || at as usize > len {
                return Err(oob_size(at, len));
            }
            Ok(make_iter(object, kind, None, at as usize, true, iterator_class(kind, true)))
        }
        "ensurecapacity" | "trimtosize" if kind == Kind::ArrayList => Ok(CfmlValue::Null),
        _ => Err(if m == "toarray" {
            not_supported(class, m)
        } else {
            // Lucee: the Array member table answers for an unknown name.
            CfmlError::runtime(format!(
                "The function [{}] does not exist in the Array. Available functions are [{}].",
                m,
                ARRAY_MEMBERS.join(", ")
            ))
        }),
    }
}

/// An array member function (`list.map(fn)`, `list.contains(x)`, …) run as the
/// same member on a CFML array holding the list's elements, with a mutation
/// copied back.
///
/// Running the MEMBER (not the standalone BIF) is what makes the result the one
/// a plain array gives, which is the one Lucee gives a List: `append`, `sort`,
/// `deleteAt`, … answer the receiver (so `l = l.append(x)` keeps a list),
/// `push`/`unshift` the new length, `pop`/`shift` the element, `splice` the
/// removed elements, `each` the receiver, and `removeDuplicates` a new array
/// without touching the list.
fn shadow_call(
    vm: &mut CfmlVirtualMachine,
    object: &CfmlValue,
    kind: Kind,
    m: &str,
    mut args: Vec<CfmlValue>,
    locals: &ValueMap,
) -> CfmlResult {
    let arr = CfmlValue::array(ordered_of(object, kind));
    let out = vm.call_member_function(&arr, m, &mut args, None, locals)?;
    if MUTATING_MEMBERS.contains(&m) && !is_readonly(object) {
        if let CfmlValue::Array(a) = &arr {
            st_of(object, |s| {
                s.items = a.snapshot();
                s.mods += 1;
            });
        }
    }
    // A member that answers the array it ran on answers the list instead.
    if let (CfmlValue::Array(got), CfmlValue::Array(mine)) = (&out, &arr) {
        if got.ptr_eq(mine) {
            return Ok(object.clone());
        }
    }
    Ok(out)
}

// ---- sets ----------------------------------------------------------------

#[allow(clippy::too_many_lines)]
fn set_call(
    vm: &mut CfmlVirtualMachine,
    object: &CfmlValue,
    kind: Kind,
    m: &str,
    args: Vec<CfmlValue>,
    locals: &ValueMap,
) -> CfmlResult {
    let class = readonly_class(object).unwrap_or(kind.class());
    let a0 = args.first();
    let tree = kind == Kind::TreeSet;
    let nse = || jerr_bare("java.util.NoSuchElementException");
    let (cmpf, rev) = st_of(object, |s| (s.comparator.clone(), s.reversed));

    match m {
        "add" if args.len() == 1 => {
            if tree {
                let mut f = tree_cmp_fn(vm, cmpf, rev, locals);
                let key = args[0].clone();
                match tree_search_live(object, &key, &mut f)? {
                    Ok(_) => boolean(false),
                    Err(p) => {
                        st_of(object, |s| {
                            let at = p.min(s.items.len());
                            s.items.insert(at, key);
                            s.mods += 1;
                        });
                        boolean(true)
                    }
                }
            } else {
                let h = java_hash_code_checked(&args[0])?;
                boolean(st_of(object, |s| s.hash_add_with(args[0].clone(), h, kind)))
            }
        }
        "contains" if args.len() == 1 => boolean(contains_el(object, kind, &args[0], vm, locals)),
        "remove" if args.len() == 1 => {
            if tree {
                let mut f = tree_cmp_fn(vm, cmpf, rev, locals);
                match tree_search_live(object, &args[0], &mut f)? {
                    Ok(i) => {
                        st_of(object, |s| {
                            if i < s.items.len() {
                                s.remove_at(i)
                            }
                        });
                        boolean(true)
                    }
                    Err(_) => boolean(false),
                }
            } else {
                let h = java_hash_code(&args[0]);
                boolean(st_of(object, |s| match s.find(&args[0], h) {
                    Some(i) => {
                        s.remove_at(i);
                        true
                    }
                    None => false,
                }))
            }
        }
        "addall" => {
            let src = arg_items(a0)?;
            let mut changed = false;
            for el in src {
                if let CfmlValue::Bool(true) = set_call(vm, object, kind, "add", vec![el], locals)? {
                    changed = true;
                }
            }
            boolean(changed)
        }
        "removeall" | "retainall" => {
            let other = arg_items(a0)?;
            let retain = m == "retainall";
            let mine = ordered_of(object, kind);
            let mut changed = false;
            for el in mine {
                let inn = other.iter().any(|o| java_equals(&el, o).unwrap_or(false));
                if inn != retain {
                    set_call(vm, object, kind, "remove", vec![el], locals)?;
                    changed = true;
                }
            }
            boolean(changed)
        }
        "clear" => {
            st_of(object, |s| {
                s.items.clear();
                s.hashes.clear();
                s.mods += 1;
            });
            Ok(CfmlValue::Null)
        }
        // ---- TreeSet (NavigableSet) ----
        "first" | "last" if tree => st_of(object, |s| {
            let r = if m == "first" { s.items.first() } else { s.items.last() };
            r.cloned().ok_or_else(nse)
        }),
        "pollfirst" | "polllast" if tree => Ok(st_of(object, |s| {
            if s.items.is_empty() {
                return CfmlValue::Null;
            }
            let i = if m == "pollfirst" { 0 } else { s.items.len() - 1 };
            let v = s.items[i].clone();
            s.remove_at(i);
            v
        })),
        "floor" | "ceiling" | "higher" | "lower" if tree => {
            let key = a0.ok_or_else(|| no_such_method(class, m, &args))?;
            let items = items_of(object);
            let mut f = tree_cmp_fn(vm, cmpf, rev, locals);
            let found = tree_search(&items, key, &mut f)?;
            let idx: Option<usize> = match (m, found) {
                ("floor", Ok(i)) | ("ceiling", Ok(i)) => Some(i),
                ("floor", Err(p)) | ("lower", Err(p)) => p.checked_sub(1),
                ("lower", Ok(i)) => i.checked_sub(1),
                ("ceiling", Err(p)) | ("higher", Err(p)) => Some(p),
                ("higher", Ok(i)) => Some(i + 1),
                _ => None,
            };
            Ok(idx.and_then(|i| items.get(i).cloned()).unwrap_or(CfmlValue::Null))
        }
        "headset" | "tailset" | "subset" if tree => {
            let items = items_of(object);
            let mut f = tree_cmp_fn(vm, cmpf.clone(), rev, locals);
            // (from, from_inclusive, to, to_inclusive); None = unbounded
            let (from, fi, to, ti): (Option<&CfmlValue>, bool, Option<&CfmlValue>, bool) =
                match (m, args.len()) {
                    ("headset", 1) => (None, true, a0, false),
                    ("headset", 2) => (None, true, a0, args[1].is_true()),
                    ("tailset", 1) => (a0, true, None, true),
                    ("tailset", 2) => (a0, args[1].is_true(), None, true),
                    ("subset", 2) => (a0, true, args.get(1), false),
                    ("subset", 4) => (a0, args[1].is_true(), args.get(2), args[3].is_true()),
                    _ => return Err(no_such_method(class, m, &args)),
                };
            let mut out = Vec::new();
            for it in items.iter() {
                if let Some(fk) = from {
                    let c = f(it, fk)?;
                    if c == Ordering::Less || (c == Ordering::Equal && !fi) {
                        continue;
                    }
                }
                if let Some(tk) = to {
                    let c = f(it, tk)?;
                    if c == Ordering::Greater || (c == Ordering::Equal && !ti) {
                        continue;
                    }
                }
                out.push(it.clone());
            }
            // A detached copy, not a write-through view (docs/known-issues.md).
            Ok(new_like_tree(out, cmpf, rev))
        }
        "descendingset" if tree => {
            let mut items = items_of(object);
            items.reverse();
            Ok(new_like_tree(items, cmpf, !rev))
        }
        "descendingiterator" if tree => {
            let mut items = items_of(object);
            items.reverse();
            Ok(make_iter(
                object,
                kind,
                Some(items),
                0,
                false,
                "java.util.TreeMap$NavigableSubMap$DescendingSubMapKeyIterator",
            ))
        }
        "comparator" if tree => Ok(cmpf.unwrap_or(CfmlValue::Null)),
        _ => Err(no_such_method(class, m, &args)),
    }
}

// --------------------------------------------------------- BIF interoperation

/// A collection (not an iterator) argument?
fn is_coll_arg(a: &CfmlValue) -> bool {
    matches!(a, CfmlValue::NativeObject(_)) && collection_kind(a).is_some()
}

/// Does any argument hold one of these collections? Cheap: a discriminant test
/// per argument, then a downcast only for a `NativeObject`.
pub(crate) fn has_coll_arg(args: &[CfmlValue]) -> bool {
    args.iter().any(is_coll_arg)
}

/// `queryNew(cols, types, [list1, list2])`: the collection is not an argument
/// itself but one row of the data array, so [`has_coll_arg`] cannot see it.
pub(crate) fn query_rows_hold_list(name: &str, args: &[CfmlValue]) -> bool {
    match args.get(2) {
        Some(CfmlValue::Array(rows)) if args.len() == 3 && name.eq_ignore_ascii_case("querynew") => {
            rows.snapshot().iter().any(is_list)
        }
        _ => false,
    }
}

/// A List or Set as a CFML array of its elements; any other value is returned
/// untouched.
pub(crate) fn arrayify(v: &mut CfmlValue) {
    if is_coll_arg(v) {
        if let Some(items) = collection_items(v) {
            *v = CfmlValue::array(items);
        }
    }
}

/// A `List` (never a Set) as a CFML array. Where Lucee casts a value to an array
/// it accepts a List and rejects, or stringifies, a Set.
///
/// `depth` is how many array levels below `v` are searched for Lists too: the
/// rows of `queryNew(cols, types, [list1, list2])`. An array is only rebuilt
/// when one of its elements was a List, so a plain array stays the same shared
/// value.
pub(crate) fn arrayify_lists(v: &mut CfmlValue, depth: usize) {
    if is_list(v) {
        if let Some(items) = collection_items(v) {
            *v = CfmlValue::array(items);
        }
    }
    if depth == 0 {
        return;
    }
    if let CfmlValue::Array(a) = v {
        let mut items = a.snapshot();
        if items.iter().any(is_list) {
            for e in items.iter_mut() {
                arrayify_lists(e, depth - 1);
            }
            *v = CfmlValue::array(items);
        }
    }
}

/// `isArray`, `len`, `isValid`, `isInstanceOf`, `isObject`, `isEmpty` and
/// `arrayIsEmpty`: how a collection answers a type question. `None` falls
/// through to the ordinary BIF.
pub(crate) fn predicate_seam(bif: &str, args: &[CfmlValue]) -> Option<CfmlResult> {
    match bif {
        "isarray" => {
            let k = args.first().and_then(collection_kind)?;
            Some(boolean(k.is_list()))
        }
        // len(list) is the element count (Lucee reads a List as an array here).
        "len" => {
            let (kind, n) = with_coll(args.first()?, |c| (c.kind, c.lock().items.len()))?;
            if kind.is_list() {
                Some(Ok(int(n)))
            } else {
                None
            }
        }
        "isvalid" => {
            let ty = args.first()?.as_string().to_ascii_lowercase();
            let kind = args.get(1).and_then(collection_kind)?;
            if ty == "array" {
                Some(boolean(kind.is_list()))
            } else {
                None
            }
        }
        "isinstanceof" => {
            let kind = args.first().and_then(collection_kind)?;
            let want = args.get(1)?.as_string().to_ascii_lowercase();
            // A view or an immutable list is not an ArrayList/HashSet: it reports
            // its own class, and answers to the interfaces.
            let own = match readonly_class(args.first()?) {
                Some(c) => want == c.to_ascii_lowercase(),
                None => want == kind.class().to_ascii_lowercase(),
            };
            let ro = readonly_class(args.first()?).is_some();
            let ok = matches!(want.as_str(), "java.lang.object" | "java.util.collection" | "java.lang.iterable")
                || own
                || (ro && kind.is_list() && want == "java.util.randomaccess")
                || (kind.is_list() && want == "java.util.list")
                || (!kind.is_list() && want == "java.util.set")
                || (kind == Kind::TreeSet && matches!(want.as_str(), "java.util.sortedset" | "java.util.navigableset"))
                || (kind == Kind::LinkedHashSet && !ro && want == "java.util.hashset")
                || (kind == Kind::LinkedList && matches!(want.as_str(), "java.util.deque" | "java.util.queue"));
            Some(boolean(ok))
        }
        // A List is not an "object" to isObject(); a Set is.
        "isobject" => {
            let k = args.first().and_then(collection_kind)?;
            Some(boolean(!k.is_list()))
        }
        // isEmpty() of a List is arrayIsEmpty; of a Set it sees the string form
        // "[...]", which is never empty (Lucee).
        "isempty" => {
            let first = args.first()?;
            let (kind, n) = with_coll(first, |c| (c.kind, c.lock().items.len()))?;
            Some(boolean(kind.is_list() && n == 0))
        }
        "arrayisempty" => {
            let first = args.first()?;
            let n = with_coll(first, |c| c.lock().items.len())?;
            Some(boolean(n == 0))
        }
        _ => None,
    }
}

/// The array BIFs that change the array they are given. A List is changed in
/// place like Lucee does; a Set is "changed" as a no-op copy (Lucee answers as
/// it would for an array, and leaves the Set alone). `arrayAppend(a, list, true)`
/// merges a List's elements, whatever `a` is.
///
/// `Some(result)` — fully handled; `None` — carry on with `args`.
pub(crate) fn mutator_seam(
    vm: &mut CfmlVirtualMachine,
    bif: &str,
    args: &mut Vec<CfmlValue>,
    locals: &ValueMap,
) -> Option<CfmlResult> {
    // The merge form: only a List is spread (a Set is appended as an object).
    if bif == "arrayappend" && args.len() >= 3 && truthy(&args[2]) {
        arrayify_lists(&mut args[1], 0);
    }
    let first = args.first()?.clone();
    let kind = collection_kind(&first)?;
    if kind.is_list() && is_readonly(&first) {
        let len = st_of(&first, |s| s.items.len());
        let member = bif.strip_prefix("array").unwrap_or(bif);
        if let Some(e) = readonly_refusal(kind, member, &args[1..], len, &|| items_of(&first)) {
            return Some(Err(e));
        }
    }
    let arr = CfmlValue::array(ordered_of(&first, kind));
    args[0] = arr.clone();
    let f = CfmlVirtualMachine::builtin_fn_value(bif);
    let out = vm.call_function(&f, std::mem::take(args), locals);
    if kind.is_list() && out.is_ok() && !is_readonly(&first) {
        if let CfmlValue::Array(a) = &arr {
            st_of(&first, |s| {
                s.items = a.snapshot();
                s.mods += 1;
            });
        }
    }
    Some(out)
}

/// The array BIFs that only read the array: every collection argument becomes a
/// snapshot array (`arrayLen(set)` works on Lucee).
pub(crate) fn reader_seam(bif: &str, args: &mut [CfmlValue]) {
    // `arrayFind(arrayOfLists, aList)`: Lucee compares the Lists by value, so the
    // lists inside the searched array are read as arrays too.
    let by_value = (bif.starts_with("arraycontains") || bif.starts_with("arrayfind"))
        && args.get(1).map(is_coll_arg).unwrap_or(false);
    for a in args.iter_mut() {
        arrayify(a);
    }
    if by_value {
        if let Some(first) = args.first_mut() {
            arrayify_lists(first, 1);
        }
    }
}

/// The BIFs that read a List where they read an array, but not a Set: `each`,
/// `queryNew` (and a List of rows), `queryAddRow`, `queryAddColumn` and the
/// parameters of `queryExecute`.
pub(crate) fn list_arg_seam(bif: &str, args: &mut [CfmlValue]) {
    match bif {
        "querynew" => {
            for (i, a) in args.iter_mut().enumerate() {
                // The third argument is the rows, each of which may be a List.
                arrayify_lists(a, if i == 2 { 1 } else { 0 });
            }
        }
        "queryaddrow" | "queryaddcolumn" | "queryexecute" | "each" => {
            for a in args.iter_mut().skip(usize::from(bif != "each")) {
                arrayify_lists(a, 0);
            }
        }
        _ => {}
    }
}

/// `for (x in coll)`: the elements, in Java iteration order, as an array.
pub(crate) fn for_in_view(v: &CfmlValue) -> Option<CfmlValue> {
    collection_items(v).map(CfmlValue::array)
}

/// Is `v` a collection or an iterator from this module?
pub(crate) fn handles(v: &CfmlValue) -> bool {
    matches!(v, CfmlValue::NativeObject(_))
        && (with_coll(v, |_| ()).is_some() || with_iter(v, |_| ()).is_some())
}

/// The fused `arrayAppend(<ident>, v)` op, for a collection held in a variable: a
/// List grows in place; a Set is left alone, as on Lucee. `false` if `target` is
/// not one of these collections.
pub(crate) fn append_in_place(target: &CfmlValue, value: &CfmlValue) -> Result<bool, CfmlError> {
    match with_coll(target, |c| {
        if c.kind.is_list() {
            if c.readonly.is_some() {
                return Err(uoe());
            }
            let mut s = c.lock();
            s.items.push(value.clone());
            s.mods += 1;
        }
        Ok(())
    }) {
        Some(done) => done.map(|()| true),
        None => Ok(false),
    }
}

/// Is `v` a List (ArrayList / LinkedList)?
pub(crate) fn is_list(v: &CfmlValue) -> bool {
    matches!(v, CfmlValue::NativeObject(_)) && collection_kind(v).map(Kind::is_list).unwrap_or(false)
}

/// `list[n]`, 1-based; `None` when out of range.
pub(crate) fn list_get_1based(v: &CfmlValue, n: i64) -> Option<CfmlValue> {
    if n < 1 {
        return None;
    }
    with_coll(v, |c| c.lock().items.get(n as usize - 1).cloned()).flatten()
}

/// `list[n] = value`, 1-based; past the end pads with null holes (Lucee).
///
/// Growth is capped at `MAX_GROW_PER_CALL` slots, as for a CFML array: the index
/// is caller-controlled (`l[url.i] = 1`), and an unchecked `resize` to
/// `1e15` aborts the process on allocation failure, which no `try` can catch.
pub(crate) fn list_set_1based(v: &CfmlValue, n: i64, value: CfmlValue) -> Result<(), CfmlError> {
    with_coll(v, |c| {
        if c.readonly.is_some() {
            return Err(uoe());
        }
        let mut s = c.lock();
        let i = usize::try_from(n.saturating_sub(1)).unwrap_or(usize::MAX);
        if i >= s.items.len() {
            let grow = (i - s.items.len()).saturating_add(1);
            if grow > cfml_common::container_size::MAX_GROW_PER_CALL {
                return Err(CfmlError::expression(format!(
                    "can not set Element at position [{}]: growing the list by [{}] elements \
                     exceeds the maximum of [{}] in one write",
                    n,
                    grow,
                    cfml_common::container_size::MAX_GROW_PER_CALL
                )));
            }
            s.items.resize(i + 1, CfmlValue::Null);
        }
        s.items[i] = value;
        s.mods += 1;
        Ok(())
    })
    .unwrap_or(Ok(()))
}
