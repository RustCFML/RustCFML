//! Dynamic value types for CFML runtime

use crate::key::{Key, KeyBuildHasher, KeyRef};
use crate::vm::{CfmlError, CfmlResult};
use indexmap::IndexMap;
use parking_lot::RwLock as PlRwLock;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, RwLock, Weak};

/// Build-hasher for all per-call scope maps, struct maps, and query-row maps.
///
/// CFML scope/struct keys are short ASCII identifiers and case-insensitivity is
/// handled by callers (`get_ci`, `eq_ignore_ascii_case` scans), NOT the hasher —
/// so SipHash's DoS-resistance buys nothing here. `FxHasher` is ~3-5x faster on
/// short keys; hashing was the #1 self-time bucket in the v0.192 `/posts` profile.
pub type ValueBuildHasher = std::hash::BuildHasherDefault<rustc_hash::FxHasher>;

/// The raw ordered map underneath [`ValueMap`]. Keyed by [`Key`], which hashes
/// and compares case-insensitively while preserving the casing a key was first
/// written with — so this map *is* CFML struct semantics, with no side index.
pub type RawValueMap = IndexMap<Key, CfmlValue, KeyBuildHasher>;

/// The ordered key-value map underpinning CFML structs, scopes, and query rows.
///
/// A thin newtype over [`RawValueMap`] whose lookup/insert methods accept a
/// `&str`, a `String`, or a pre-built [`Key`] ([`IntoKey`] / [`ProbeKey`]).
/// That is the whole point: a call site holding only a string keeps working
/// unchanged (it pays one fold-hash, about what the old `ci`-index path cost),
/// while a hot call site that already holds a `Key` — a name interned once at
/// codegen and cloned thereafter — pays no hashing and no allocation at all.
///
/// Construct with `ValueMap::default()`, pre-size with
/// `ValueMap::with_capacity_and_hasher(n, Default::default())`. Everything not
/// defined inline here (`keys`, `values`, `iter`, `retain`, `get_index`, …)
/// reaches the inner `IndexMap` through `Deref`/`DerefMut`.
#[derive(Clone, Default)]
pub struct ValueMap(RawValueMap, u32);

/// Types that can be turned into an owned [`Key`] for insertion. Passing a
/// `Key` moves it (no hash, no allocation); passing a string builds one.
///
/// # Why there is a second method
///
/// Building a `Key` from a string ALLOCATES: `Arc<str>` cannot adopt a
/// `String`'s buffer (it needs the refcount header inline), so `Key::new` /
/// `Key::from_string` is one malloc plus a copy, and — when the key turns out
/// to be already present — one free straight afterwards, because
/// `IndexMap::insert` keeps the key it already stores and drops the new one.
/// Overwriting an existing key is the COMMON case for a CFML struct
/// (`st[k] = v` in a loop, a scope key rewritten each request), so
/// [`IntoKey::insert_into`] probes with a non-allocating [`KeyRef`] first and
/// only builds the owned key on a genuine miss.
///
/// The default body is the old behaviour, and it is what the `Key`/`&Key`
/// impls keep: cloning an existing `Key` is an atomic increment, so
/// probe-then-insert would only add a second lookup on the miss path.
pub trait IntoKey {
    fn into_key(self) -> Key;

    /// Insert `value` under this key, replacing any existing entry's value and
    /// keeping the stored key (CFML's first-written-casing rule). Semantically
    /// identical to `map.insert(self.into_key(), value)`.
    #[inline]
    fn insert_into(self, map: &mut RawValueMap, value: CfmlValue) -> Option<CfmlValue>
    where
        Self: Sized,
    {
        map.insert(self.into_key(), value)
    }
}

impl IntoKey for Key {
    #[inline]
    fn into_key(self) -> Key {
        self
    }
}

impl IntoKey for &Key {
    #[inline]
    fn into_key(self) -> Key {
        self.clone()
    }
}

impl IntoKey for String {
    #[inline]
    fn into_key(self) -> Key {
        Key::from_string(self)
    }

    #[inline]
    fn insert_into(self, map: &mut RawValueMap, value: CfmlValue) -> Option<CfmlValue> {
        {
            let probe = KeyRef::new(self.as_str());
            if let Some(slot) = map.get_mut(&probe) {
                return Some(std::mem::replace(slot, value));
            }
        }
        map.insert(Key::from_string(self), value)
    }
}

impl IntoKey for &str {
    #[inline]
    fn into_key(self) -> Key {
        Key::new(self)
    }

    #[inline]
    fn insert_into(self, map: &mut RawValueMap, value: CfmlValue) -> Option<CfmlValue> {
        let probe = KeyRef::new(self);
        if let Some(slot) = map.get_mut(&probe) {
            return Some(std::mem::replace(slot, value));
        }
        // The probe already folded and hashed the name — reuse it.
        map.insert(probe.to_key(), value)
    }
}

impl IntoKey for &String {
    #[inline]
    fn into_key(self) -> Key {
        Key::new(self.as_str())
    }

    #[inline]
    fn insert_into(self, map: &mut RawValueMap, value: CfmlValue) -> Option<CfmlValue> {
        self.as_str().insert_into(map, value)
    }
}

/// Types that can probe a [`ValueMap`] without building an owned key. A
/// pre-built [`Key`] reuses its stored hash; a string hashes on the fly.
pub trait ProbeKey {
    fn probe(&self) -> KeyRef<'_>;
}

impl<'a> KeyRef<'a> {
    /// Hash once, then reuse: methods that probe several maps (instance map,
    /// then the shared method table) take a `KeyRef` so a `&str` caller pays
    /// one fold-hash instead of one per probe.
    #[inline]
    pub fn text(&self) -> &'a str {
        self.as_str()
    }
}

impl ProbeKey for Key {
    #[inline]
    fn probe(&self) -> KeyRef<'_> {
        #[cfg(feature = "probe-sites")]
        crate::perf_counters::bump(&crate::perf_counters::PROBE_PRECOMPUTED);
        self.as_ref()
    }
}

impl ProbeKey for KeyRef<'_> {
    #[inline]
    fn probe(&self) -> KeyRef<'_> {
        *self
    }
}

impl ProbeKey for str {
    #[inline]
    #[cfg_attr(feature = "probe-sites", track_caller)]
    fn probe(&self) -> KeyRef<'_> {
        #[cfg(feature = "probe-sites")]
        crate::perf_counters::bump(&crate::perf_counters::PROBE_HASHED);
        #[cfg(feature = "probe-sites")]
        crate::perf_counters::probe_sites::record();
        KeyRef::new(self)
    }
}

impl ProbeKey for String {
    #[inline]
    #[cfg_attr(feature = "probe-sites", track_caller)]
    fn probe(&self) -> KeyRef<'_> {
        #[cfg(feature = "probe-sites")]
        crate::perf_counters::bump(&crate::perf_counters::PROBE_HASHED);
        #[cfg(feature = "probe-sites")]
        crate::perf_counters::probe_sites::record();
        KeyRef::new(self.as_str())
    }
}

impl ProbeKey for std::borrow::Cow<'_, str> {
    #[inline]
    #[cfg_attr(feature = "probe-sites", track_caller)]
    fn probe(&self) -> KeyRef<'_> {
        KeyRef::new(self.as_ref())
    }
}

impl<T: ProbeKey + ?Sized> ProbeKey for Arc<T> {
    #[inline]
    #[cfg_attr(feature = "probe-sites", track_caller)]
    fn probe(&self) -> KeyRef<'_> {
        (**self).probe()
    }
}

impl<T: ProbeKey + ?Sized> ProbeKey for &T {
    #[inline]
    #[cfg_attr(feature = "probe-sites", track_caller)]
    fn probe(&self) -> KeyRef<'_> {
        (**self).probe()
    }
}

/// Move a vector's elements into a fresh allocation sized exactly for them.
/// The array counterpart of [`ValueMap::compact`], and for the same reason:
/// mimalloc keeps the old block on a realloc that shrinks by less than half.
pub(crate) fn compact_vec(vec: &mut Vec<CfmlValue>) {
    if vec.capacity() > vec.len() {
        let mut fresh = Vec::with_capacity(vec.len());
        fresh.append(vec);
        *vec = fresh;
    }
}

impl ValueMap {
    #[inline]
    pub fn with_capacity_and_hasher(n: usize, _h: ValueBuildHasher) -> Self {
        ValueMap(RawValueMap::with_capacity_and_hasher(n, KeyBuildHasher::default()), 0)
    }

    /// Move the entries into freshly allocated storage sized exactly for them,
    /// releasing the growth slack of a map built one insert at a time.
    ///
    /// Not `shrink_to_fit`: under mimalloc a realloc that shrinks a block by
    /// less than half returns the SAME block, so `shrink_to_fit` on a 9-of-14
    /// map frees nothing. Only a new allocation lands in the smaller size
    /// class. Contents and order are unchanged; the hasher is an identity over
    /// each `Key`'s stored hash, so re-inserting does no string hashing. Use it
    /// on maps that will live long and rarely grow again.
    pub fn compact(&mut self) {
        let len = self.0.len();
        if self.0.capacity() <= len {
            return;
        }
        let mut fresh = RawValueMap::with_capacity_and_hasher(len, KeyBuildHasher::default());
        fresh.extend(self.0.drain(..));
        self.0 = fresh;
    }

    /// Monotonic mutation counter. Every `&mut` accessor on this type bumps it,
    /// including `deref_mut`, so a caller that snapshots this and later finds it
    /// unchanged **knows** the map was not mutated in between — there is no way
    /// to mutate an `IndexMap` except through a `&mut` method, and this newtype
    /// owns all of them.
    ///
    /// Used by the frame epilogue to skip the classic-localMode parent-scope
    /// writeback diff, which on live Preside scans 3.36 M keys per boot+30
    /// renders to produce 38 writes: if the frame never touched its locals, the
    /// diff cannot produce anything, because every seeded key either came from
    /// the parent (so compares equal) or is filtered out (param / declared /
    /// `arguments` / `__*`).
    #[inline]
    pub fn version(&self) -> u32 {
        self.1
    }

    #[inline]
    pub fn with_capacity(n: usize) -> Self {
        ValueMap(RawValueMap::with_capacity_and_hasher(n, KeyBuildHasher::default()), 0)
    }

    /// The inner map, for the few places that need the raw `IndexMap` API.
    #[inline]
    pub fn raw(&self) -> &RawValueMap {
        &self.0
    }

    #[inline]
    pub fn into_raw(self) -> RawValueMap {
        self.0
    }

    /// Insert, keeping the FIRST-written casing of an existing equal key and
    /// replacing its value — CFML's `s.Foo = 1; s.FOO = 2` semantics.
    #[inline]
    pub fn insert(&mut self, key: impl IntoKey, value: CfmlValue) -> Option<CfmlValue> {
        self.1 = self.1.wrapping_add(1);
        key.insert_into(&mut self.0, value)
    }

    #[inline]
    #[cfg_attr(feature = "probe-sites", track_caller)]
    pub fn get(&self, key: impl ProbeKey) -> Option<&CfmlValue> {
        self.0.get(&key.probe())
    }

    #[inline]
    #[cfg_attr(feature = "probe-sites", track_caller)]
    pub fn get_mut(&mut self, key: impl ProbeKey) -> Option<&mut CfmlValue> {
        self.1 = self.1.wrapping_add(1);
        self.0.get_mut(&key.probe())
    }

    #[inline]
    #[cfg_attr(feature = "probe-sites", track_caller)]
    pub fn contains_key(&self, key: impl ProbeKey) -> bool {
        self.0.contains_key(&key.probe())
    }

    /// The stored key equal to `key`, in its original casing.
    #[inline]
    #[cfg_attr(feature = "probe-sites", track_caller)]
    pub fn get_key(&self, key: impl ProbeKey) -> Option<&Key> {
        self.0.get_key_value(&key.probe()).map(|(k, _)| k)
    }

    #[inline]
    #[cfg_attr(feature = "probe-sites", track_caller)]
    pub fn get_key_value(&self, key: impl ProbeKey) -> Option<(&Key, &CfmlValue)> {
        self.0.get_key_value(&key.probe())
    }

    #[inline]
    #[cfg_attr(feature = "probe-sites", track_caller)]
    pub fn get_full(&self, key: impl ProbeKey) -> Option<(usize, &Key, &CfmlValue)> {
        self.0.get_full(&key.probe())
    }

    #[inline]
    #[cfg_attr(feature = "probe-sites", track_caller)]
    pub fn get_index_of(&self, key: impl ProbeKey) -> Option<usize> {
        self.0.get_index_of(&key.probe())
    }

    /// Remove, preserving order (CFML struct key order is observable).
    #[inline]
    #[cfg_attr(feature = "probe-sites", track_caller)]
    pub fn shift_remove(&mut self, key: impl ProbeKey) -> Option<CfmlValue> {
        self.1 = self.1.wrapping_add(1);
        self.0.shift_remove(&key.probe())
    }

    #[inline]
    #[cfg_attr(feature = "probe-sites", track_caller)]
    pub fn swap_remove(&mut self, key: impl ProbeKey) -> Option<CfmlValue> {
        self.1 = self.1.wrapping_add(1);
        self.0.swap_remove(&key.probe())
    }

    #[inline]
    #[cfg_attr(feature = "probe-sites", track_caller)]
    pub fn shift_remove_entry(&mut self, key: impl ProbeKey) -> Option<(Key, CfmlValue)> {
        self.1 = self.1.wrapping_add(1);
        self.0.shift_remove_entry(&key.probe())
    }

    #[inline]
    pub fn entry(&mut self, key: impl IntoKey) -> indexmap::map::Entry<'_, Key, CfmlValue> {
        self.1 = self.1.wrapping_add(1);
        self.0.entry(key.into_key())
    }

    // By-value iteration helpers. `Deref` can only hand out borrows, so these
    // consuming forms have to be spelled out.
    #[inline]
    pub fn into_keys(self) -> indexmap::map::IntoKeys<Key, CfmlValue> {
        self.0.into_keys()
    }

    #[inline]
    pub fn into_values(self) -> indexmap::map::IntoValues<Key, CfmlValue> {
        self.0.into_values()
    }
}

impl std::ops::Deref for ValueMap {
    type Target = RawValueMap;
    #[inline]
    fn deref(&self) -> &RawValueMap {
        &self.0
    }
}

impl std::ops::DerefMut for ValueMap {
    #[inline]
    fn deref_mut(&mut self) -> &mut RawValueMap {
        // Conservative: hands out `&mut` to the raw map, so assume a mutation.
        // Being wrong here only costs a scan that was going to happen anyway;
        // NOT bumping would be a correctness hole.
        self.1 = self.1.wrapping_add(1);
        &mut self.0
    }
}

impl<K: IntoKey> FromIterator<(K, CfmlValue)> for ValueMap {
    fn from_iter<I: IntoIterator<Item = (K, CfmlValue)>>(iter: I) -> Self {
        ValueMap(iter.into_iter().map(|(k, v)| (k.into_key(), v)).collect(), 0)
    }
}

impl<K: IntoKey> Extend<(K, CfmlValue)> for ValueMap {
    fn extend<I: IntoIterator<Item = (K, CfmlValue)>>(&mut self, iter: I) {
        // Every `&mut` path bumps `version()`; callers treat an unchanged
        // version as "no mutation" and skip a write-back.
        self.1 = self.1.wrapping_add(1);
        self.0.extend(iter.into_iter().map(|(k, v)| (k.into_key(), v)));
    }
}

impl IntoIterator for ValueMap {
    type Item = (Key, CfmlValue);
    type IntoIter = indexmap::map::IntoIter<Key, CfmlValue>;
    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a> IntoIterator for &'a ValueMap {
    type Item = (&'a Key, &'a CfmlValue);
    type IntoIter = indexmap::map::Iter<'a, Key, CfmlValue>;
    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'a> IntoIterator for &'a mut ValueMap {
    type Item = (&'a Key, &'a mut CfmlValue);
    type IntoIter = indexmap::map::IterMut<'a, Key, CfmlValue>;
    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        // Hands out `&mut` values: assume a mutation, as `DerefMut` does.
        self.1 = self.1.wrapping_add(1);
        self.0.iter_mut()
    }
}

impl<Q: ProbeKey> std::ops::Index<Q> for ValueMap {
    type Output = CfmlValue;
    #[inline]
    fn index(&self, key: Q) -> &CfmlValue {
        self.get(key).expect("no entry found for key")
    }
}

impl serde::Serialize for ValueMap {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(s)
    }
}

impl<'de> serde::Deserialize<'de> for ValueMap {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(ValueMap(RawValueMap::deserialize(d)?, 0))
    }
}

impl From<RawValueMap> for ValueMap {
    #[inline]
    fn from(m: RawValueMap) -> Self {
        ValueMap(m, 0)
    }
}

impl fmt::Debug for ValueMap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}



/// A minimal interface-metadata stub: `{ name, fullname, type:"interface" }`.
/// Used as the value for each entry of the `implements` / interface-`extends`
/// metadata structs. Lucee/ACF store the interface's full metadata here, but
/// every consumer that matters (and the Wheels interface specs) only reads the
/// key (the interface FQN) and `name`, so a stub is sufficient and avoids a
/// recursive template resolve.
pub fn interface_meta_stub(fqn: &str) -> CfmlValue {
    let mut m = ValueMap::default();
    m.insert("name".to_string(), CfmlValue::string(fqn.to_string()));
    m.insert("fullname".to_string(), CfmlValue::string(fqn.to_string()));
    m.insert("type".to_string(), CfmlValue::string("interface".to_string()));
    CfmlValue::strukt(m)
}

/// Build the `implements` metadata struct for a component: a struct keyed by
/// each implemented interface's declared FQN, value = [`interface_meta_stub`].
/// Sources the transitive `__implements_chain` (so an interface's own `extends`
/// ancestors appear) unioned with the directly-declared `__implements` list,
/// dedup'd case-insensitively (first-seen casing wins, matching the declared
/// case). Returns `None` when the component implements nothing. Shared by
/// `getMetadata()` and `getComponentMetaData()` so both forms agree.
pub fn build_implements_meta(s: &ValueMap) -> Option<CfmlValue> {
    let mut seen = std::collections::HashSet::new();
    let mut out = ValueMap::default();
    // Read the directly-declared list first so its original-case FQNs win; the
    // transitive chain (built during inheritance merge, lowercased) then adds
    // only purely-inherited interface ancestors.
    for key in ["__implements", "__implements_chain"] {
        if let Some(CfmlValue::Array(arr)) = s.get(key) {
            for v in arr.iter() {
                let fqn = v.as_string();
                if fqn.is_empty() || !seen.insert(fqn.to_lowercase()) {
                    continue;
                }
                out.insert(fqn.clone(), interface_meta_stub(&fqn));
            }
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(CfmlValue::strukt(out))
    }
}

/// Marker key that tags a struct as a Lucee-style "magic" scope (currently the
/// `cgi` scope): reading ANY missing key returns an empty string `""` rather
/// than throwing / yielding null, while `structKeyExists` still reports the
/// unset key as absent. The marker is engine-internal and must never surface
/// in struct introspection (`structKeyList`, `structCount`, for-in, JSON, …).
pub const EMPTY_DEFAULT_SCOPE_MARKER: &str = "__cfml_empty_default_scope__";


/// Shared, interior-mutable backing for a CFML array — the basis of Lucee-style
/// **reference semantics**. Cloning a `CfmlArray` bumps the `Arc` (it does NOT
/// copy the elements), so `b = a` makes `a` and `b` two handles onto the *same*
/// `Vec`; a mutation through either is visible through both. Contrast the old
/// `Arc<Vec>` + copy-on-write model, which diverged aliases on first write.
///
/// All locking lives behind this type's methods so callers (especially
/// `cfml-stdlib`, which doesn't depend on `parking_lot`) never hold a raw guard.
/// Lock discipline: methods take a guard, do one thing, and drop it before
/// returning — never call back into VM/user code while a guard is held, and
/// never lock the same array twice on one thread (parking_lot locks are not
/// reentrant). Anything that needs to iterate-then-call (higher-order fns,
/// equality) must `snapshot()` first to release the lock.
/// The backing store type of a [`CfmlArray`] (for `weak_backing` holders).
pub type PlRwLockVec = PlRwLock<Vec<CfmlValue>>;

#[derive(Clone)]
pub struct CfmlArray(Arc<PlRwLock<Vec<CfmlValue>>>);

impl CfmlArray {
    #[inline]
    pub fn new(v: Vec<CfmlValue>) -> Self {
        let arc = Arc::new(PlRwLock::new(v));
        crate::cycle_gc::log_array(&arc);
        CfmlArray(arc)
    }

    #[inline]
    pub fn empty() -> Self {
        CfmlArray::new(Vec::new())
    }

    /// Two handles onto the same backing store (reference identity).
    #[inline]
    pub fn ptr_eq(&self, other: &CfmlArray) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Stable identity of the shared backing store, for cycle detection in
    /// recursive walks (reference-typed arrays can alias / form cycles).
    #[inline]
    pub fn backing_ptr(&self) -> usize {
        Arc::as_ptr(&self.0) as *const () as usize
    }

    /// A non-owning handle to the backing store. While it is held the
    /// allocation's address cannot be reused, so `(weak, backing_ptr)` is a
    /// safe identity key for side tables (typed Java arrays from `javaCast`).
    pub fn weak_backing(&self) -> std::sync::Weak<PlRwLock<Vec<CfmlValue>>> {
        Arc::downgrade(&self.0)
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.0.read().len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.read().is_empty()
    }

    /// Clone the element at a 0-based index, or `None` if out of range.
    #[inline]
    pub fn get(&self, idx: usize) -> Option<CfmlValue> {
        self.0.read().get(idx).cloned()
    }

    #[inline]
    pub fn first(&self) -> Option<CfmlValue> {
        self.0.read().first().cloned()
    }

    #[inline]
    pub fn last(&self) -> Option<CfmlValue> {
        self.0.read().last().cloned()
    }

    /// Overwrite an existing 0-based index in place. Returns false if out of
    /// range (no auto-grow — see `set_or_grow`).
    #[inline]
    pub fn set(&self, idx: usize, value: CfmlValue) -> bool {
        let mut g = self.0.write();
        if idx < g.len() {
            g[idx] = value;
            true
        } else {
            false
        }
    }

    /// Set a 0-based index, growing the array (filling gaps with `Null`, Lucee
    /// semantics) when `idx` is past the end.
    ///
    /// Refuses to grow by more than `MAX_GROW_PER_CALL` slots: `a[4000000000]
    /// = 1` used to fill 4e9 nulls (minutes, then OOM) and
    /// `a[9223372036854775807] = 1` overflowed the `Vec` capacity and panicked.
    /// The error names the 1-based position the caller wrote.
    pub fn set_or_grow(&self, idx: usize, value: CfmlValue) -> Result<(), CfmlError> {
        let mut g = self.0.write();
        if idx < g.len() {
            g[idx] = value;
        } else {
            // Saturating: `idx == usize::MAX` (reachable on 32-bit wasm) made
            // `+ 1` wrap to 0, slip past the cap, and `resize` abort.
            let grow = (idx - g.len()).saturating_add(1);
            if grow > crate::container_size::MAX_GROW_PER_CALL {
                return Err(CfmlError::expression(format!(
                    "can not set Element at position [{}]: growing the array by [{}] elements \
                     exceeds the maximum of [{}] in one write",
                    idx as u128 + 1,
                    grow,
                    crate::container_size::MAX_GROW_PER_CALL
                )));
            }
            g.resize(idx, CfmlValue::Null);
            g.push(value);
        }
        Ok(())
    }

    #[inline]
    pub fn push(&self, value: CfmlValue) {
        self.0.write().push(value);
    }

    /// A point-in-time copy of the contents. Use this before iterating when the
    /// loop body may call back into code that touches the same array (closures,
    /// equality, dump) — it releases the lock so re-entrancy can't deadlock.
    #[inline]
    pub fn snapshot(&self) -> Vec<CfmlValue> {
        self.0.read().clone()
    }

    /// Iterate a point-in-time **snapshot** of the elements (yields owned
    /// `CfmlValue`s, not borrows). Iterating a snapshot — rather than holding
    /// the lock across the loop — is what makes reference-typed arrays safe to
    /// walk while the body may mutate the same array (and can't deadlock). This
    /// is the reference-semantics analogue of `Vec::iter()`; it snapshots, so
    /// avoid it on hot paths where `len()`/`get()` suffice.
    #[inline]
    pub fn iter(&self) -> std::vec::IntoIter<CfmlValue> {
        self.snapshot().into_iter()
    }

    /// Alias for `snapshot()` — owned copy of the elements.
    #[inline]
    pub fn to_vec(&self) -> Vec<CfmlValue> {
        self.snapshot()
    }

    /// Run a closure with exclusive (write) access to the backing `Vec`. The
    /// closure MUST NOT touch this same array again (would deadlock).
    #[inline]
    pub fn with_write<R>(&self, f: impl FnOnce(&mut Vec<CfmlValue>) -> R) -> R {
        f(&mut self.0.write())
    }

    /// Run a closure with shared (read) access. Same re-entrancy caveat.
    #[inline]
    pub fn with_read<R>(&self, f: impl FnOnce(&Vec<CfmlValue>) -> R) -> R {
        f(&self.0.read())
    }
}

impl FromIterator<CfmlValue> for CfmlArray {
    fn from_iter<I: IntoIterator<Item = CfmlValue>>(iter: I) -> Self {
        CfmlArray::new(iter.into_iter().collect())
    }
}

/// Shared, interior-mutable backing for a CFML struct — the struct analogue of
/// [`CfmlArray`], giving structs Lucee-style **reference semantics**. Cloning a
/// `CfmlStruct` bumps the `Arc` (it does NOT copy the entries), so `b = a` makes
/// `a` and `b` two handles onto the *same* `IndexMap`; a mutation through either
/// (and through any CFC instance that shares the handle) is visible through both.
///
/// All locking lives behind this type's methods so callers (especially
/// `cfml-stdlib`, which doesn't depend on `parking_lot`) never hold a raw guard.
/// Lock discipline (critical — parking_lot is NOT reentrant): a method takes a
/// guard, does one thing, drops it. Never call back into VM/user code while a
/// guard is held, and never lock the same struct twice on one thread. Anything
/// iterate-then-call (higher-order struct fns, equality, dump, CFC method
/// dispatch) must `snapshot()` / `iter()` first to release the lock.
/// v0.99.4 — inner struct payload. `shape_id` is bumped on every
/// **structural** change (new key inserted, key removed, clear when
/// non-empty, or any `with_write` access). Value-only updates do NOT
/// bump shape — the same `(name → index)` mapping holds, and inline
/// caches over `GetProperty(name)` stay valid. `with_write` exposes the
/// inner `IndexMap` directly, so it must bump unconditionally (the
/// closure could do anything). Shape IDs are allocated from a process-
/// wide atomic counter; `0` is reserved (never used) so an
/// uninitialised IC slot is always a miss.
pub struct StructInner {
    pub map: ValueMap,
    pub shape_id: u64,
    /// Set on a scope the engine hands to CFML code but does not let it write —
    /// today that is `cgi` alone (GitHub #372; Lucee rejects a `cgi` write with
    /// "struct is readonly" while leaving `url`/`form`/`cookie` writable).
    ///
    /// The flag lives on the STRUCT rather than being a check on the name `cgi`
    /// at each assignment, because that is what Lucee is actually modelling: it
    /// is the scope object that is read-only, so `local.c = cgi; local.c.x = 1`
    /// is refused too. A name-based guard would let every alias through.
    /// Enforced by [`CfmlValue::check_struct_writable`] at the mutation entry
    /// points; see its callers.
    pub read_only: bool,
    /// Set on a PERSISTENT scope struct (application / session / server).
    ///
    /// A value displaced from such a scope may be a cyclic graph that was
    /// allocated in an earlier request, which the request-bounded cycle
    /// collector would otherwise never examine — see
    /// [`CfmlValue::relog_cycle_nodes`], which this flag gates. Lives on the
    /// STRUCT, like `read_only`, so an alias of the scope is treated the same
    /// way the scope itself is.
    pub persistent_scope: bool,
    /// Set on the request's `cookie` scope. CFML's long form
    /// `cookie.x = {value=.., httpOnly=.., path=..}` is a *write instruction*,
    /// not the value: Lucee reads the cookie back as its string within the same
    /// request. [`CfmlStruct::insert`] therefore collapses such a struct to its
    /// `value` and parks the attributes in [`Self::cookie_attrs`], where the
    /// response-time `Set-Cookie` render picks them up (GH #480). The flag lives
    /// on the struct, like `read_only`, so every write path — `cookie.x =`,
    /// `cookie["x"] =`, `structInsert` — is covered by one choke point.
    pub cookie_scope: bool,
    /// Attributes of cookies written in long form, keyed by lower-cased name.
    /// `None` on every struct but the cookie scope. Boxed because an inline
    /// `HashMap` is 48 bytes on EVERY struct in the process: it pushed the
    /// struct's allocation from the 128-byte size class into the 192-byte one,
    /// a third of the ~86 MB of struct headers on a Preside admin.
    pub cookie_attrs: Option<Box<std::collections::HashMap<String, CfmlValue>>>,
    /// Live `variables.this` alias (Lucee/ACF semantics). When set on a CFC's
    /// private `__variables` struct, a read of the `this` key resolves to the
    /// upgraded handle — the component's live public scope — rather than a
    /// stored value. Held as a `Weak` so it never forms a strong Arc cycle
    /// (`instance -> __variables -> this -> instance`), which would leak the
    /// instance forever (the v0.185.0 per-request serve-mode leak). `None` on
    /// every non-component struct, so unrelated structs pay nothing.
    pub this_alias: Option<Weak<PlRwLock<StructInner>>>,
    /// Flyweight `variables.this` alias to the OWNING `Instance` (component-model).
    /// When set (only on a flyweight instance's private `__variables` scope) it takes
    /// precedence over [`Self::this_alias`] when resolving the `this` key, so
    /// `variables.this` reads back as `CfmlValue::Instance` — the whole object — rather
    /// than the bare public DATA map. That is what the marker path did implicitly (its
    /// `this` scope struct carried `__name`/`__source_file`), and what
    /// `getMetadata(variables.this).fullname` (Wheels `Plugins.$initializeMixins`) and
    /// `isObject(variables.this)` need to recognize a component. Writes
    /// (`StructAppend(variables.this, fns)`, `variables.this.x = v`) still reach the
    /// public scope — they route through the Instance's public-member setter. Held as a
    /// `Weak` so it forms no strong Arc cycle (`instance -> __variables -> this ->
    /// instance` would leak — the v0.185.0 serve-mode leak). Feature-gated: the default
    /// (marker) build's `StructInner` layout is byte-identical.
    #[cfg(feature = "component-instance")]
    pub this_instance_alias: Option<Weak<PlRwLock<crate::component::Instance>>>,
    /// Shared per-class method table (component-model flyweight). When set (only
    /// on a component instance's `this` and `__variables` scope structs), method
    /// lookups that MISS the per-instance `map` fall through here. The `Arc` is
    /// ONE table per class, shared by every instance — so the ~40 method entries
    /// (name + `Arc<CfmlFunction>`) that used to be copied into each instance's
    /// two scope maps (~360 B/method/instance, the dominant per-instance cost of
    /// a method-heavy CFC) live once per class instead. `None` on every plain
    /// struct, so unrelated structs pay nothing (one `Option` check). Writes
    /// always go to `map`, so an injected/overridden method (MockBox `$()`,
    /// `structAppend`, `this.fn = …`) shadows the table entry naturally.
    pub method_table: Option<Arc<ValueMap>>,
}

static STRUCT_SHAPE_COUNTER: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1);

#[inline]
fn next_shape_id() -> u64 {
    STRUCT_SHAPE_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl StructInner {
    /// Resolve `key` case-insensitively to the ORIGINAL-cased key stored in
    /// `map`, or `None`.
    ///
    /// v0.599 — this used to be the "indexed vs linear scan" decision point,
    /// backed by a side `ci` index of folded → stored casing (issue #262).
    /// [`Key`] hashes and compares case-insensitively itself, so the map *is*
    /// the index: this is now a single probe, and it exists only for the
    /// callers that need the stored key's original casing back.
    #[inline]
    fn resolve_ci_key(&self, key: &str) -> Option<&Key> {
        self.map.get_key(key)
    }
}

/// Format an f64 the way Lucee/ACF stringify numbers, rather than Rust's
/// shortest-round-trip `f64::to_string` (which leaks IEEE noise like
/// `1756.8000000000002`). The CFML rule, verified against Lucee 7:
///   * integer-valued doubles print as a whole number (no `.0`, no scientific);
///   * otherwise, start from the shortest round-trip decimal and, only if it
///     carries more than 12 fractional digits, round to 12 decimal places;
///     then strip trailing zeros (and a bare trailing `.`).
/// Working from the shortest round-trip (not the raw f64 expansion) is what
/// keeps genuine precision on large magnitudes — `99999999999.9999` and
/// `1234567890123.456` already have ≤12 fractional digits so survive intact —
/// while still collapsing noise: `1/3` → `0.333333333333`,
/// `3.14159265358979` → `3.14159265359`, `0.1+0.2` → `0.3`, `1e-13` → `0`.
pub fn format_double(d: f64) -> String {
    if d.is_nan() {
        return "NaN".to_string();
    }
    if d.is_infinite() {
        return if d > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    // Integer-valued: print as a whole number with no decimals or exponent.
    if d.fract() == 0.0 {
        // Below 2^53 every integer is exactly representable; use i64 for speed.
        if d.abs() < 1e15 {
            return (d as i64).to_string();
        }
        return format!("{:.0}", d);
    }
    // Rust's Display gives the shortest round-trip in plain (non-scientific)
    // form for normal magnitudes. If that already fits in ≤12 fractional
    // digits, it is exactly what Lucee prints.
    let short = d.to_string();
    if !short.contains(['e', 'E']) {
        if let Some(dot) = short.find('.') {
            if short.len() - dot - 1 <= 12 {
                return short;
            }
        }
    }
    let mut s = format!("{:.12}", d);
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    // `-0.0000000000004` rounds to "-0"; normalise to "0" like Lucee.
    if s == "-0" {
        s = "0".to_string();
    }
    s
}

/// If `s` is a Java-object shim (`createObject("java", …)`, represented
/// internally as a struct tagged with `__java_shim`), return its Java
/// `toString()` string. Lucee coerces Java objects to their `toString()` in
/// every string context — `"" & obj`, `replace(obj, …)`, `<cfoutput>#obj#` —
/// rather than dumping the object or throwing, so RustCFML must do the same for
/// its shim representation. Mirrors the per-class `toString` handlers in
/// cfml-vm's `java_shims.rs` for the classes whose string form real apps rely
/// on (UUID, StringBuilder/Buffer, Locale, URL, InetAddress, …); any other
/// shim falls back to its Java class name — never a struct dump, never a throw.
///
/// Returns `None` for a plain CFML struct so the caller keeps normal
/// struct-dump / throw behaviour.
fn java_shim_string(s: &CfmlStruct) -> Option<String> {
    if !s.get("__java_shim").map(|v| v.is_true()).unwrap_or(false) {
        return None;
    }
    // java.util.UUID -> canonical 8-4-4-4-12 form (matches UUID.toString()).
    if let Some(u) = s.get("__uuid") {
        let uuid = u.as_string();
        if uuid.len() >= 32 {
            return Some(format!(
                "{}-{}-{}-{}-{}",
                &uuid[0..8],
                &uuid[8..12],
                &uuid[12..16],
                &uuid[16..20],
                &uuid[20..32]
            ));
        }
        return Some(uuid);
    }
    // java.util.Date -> the engine's own datetime form, so the CFML date BIFs
    // accept it. On the JVM a java.util.Date IS a date: isDate() is true and
    // dateAdd/dateDiff/dateCompare/dateTimeFormat all take one. Rendering the
    // class name instead made every one of them fail with "Invalid date:
    // java.util.date" — which bites hardest on jwt-cfml, whose epoch-claim
    // conversion anchors on `Date(0)` and does date maths against it.
    // Local time, as Java's Date.toString() uses the default zone.
    if let Some(ms) = s.get("__millis") {
        let millis = match &ms {
            CfmlValue::Int(n) => *n,
            CfmlValue::Double(d) => *d as i64,
            other => other.as_string().trim().parse::<i64>().unwrap_or(0),
        };
        // Lucee's Caster.toString(java.util.Date) is the date's `{ts '…'}`
        // form, in the request zone.
        return Some(crate::datetime::CfmlDate::from_epoch_millis(millis).to_cfml_string());
    }
    // java.lang.StringBuilder / StringBuffer -> buffered contents.
    if let Some(b) = s.get("__buffer") {
        return Some(b.as_string());
    }
    // java.util.Locale -> its id (`en`, `en_US`), matching Locale.toString().
    if let Some(id) = s.get("__locale_id") {
        return Some(id.as_string());
    }
    // java.net.URL -> its spec (URL.toString() == toExternalForm()).
    if let Some(spec) = s.get("__spec") {
        return Some(spec.as_string());
    }
    // java.net.InetAddress -> its hostname.
    if let Some(h) = s.get("__hostname") {
        return Some(h.as_string());
    }
    // Generic single-value wrapper shims store the scalar under `__value`.
    if let Some(v) = s.get("__value") {
        return Some(v.as_string());
    }
    // Any other Java object: fall back to its class name (never a struct dump,
    // never a coercion throw).
    s.get("__java_class").map(|c| c.as_string())
}

/// True when a struct is a CFC instance's internal backing map. Re-exported from
/// the [`crate::component`] facade — the single source of truth for the marker
/// predicate. Kept as a local alias here because the string-coercion / dump paths
/// below (and their doc-comments) reference it: this engine materialises
/// components as marker-bearing structs (carrying a `__variables` scope plus a
/// `this`/`__name` marker), and those backing structs sometimes land in value
/// slots (async cbproxies, a component stored in another object's data). Their
/// `__variables` scope holds the whole object graph — for framework objects
/// (WireBox's injector↔binder, the async scheduler↔executor↔task) that graph is
/// BOTH cyclic and densely shared, so deep-rendering it as `{k: v}` re-emits each
/// shared subtree once per path → O(2^depth) BYTES (memoization bounds the compute
/// but not the output size, and cyclic nodes are never cacheable). Lucee never
/// dumps a component's internals on string coercion, so `as_string`/
/// `to_string_sorted` render the same bounded `<Component>` token.
use crate::component::is_component_backing;

/// True when `s` is an XML DOM value produced by `xmlParse`/`xmlNew`/`xmlSearch`:
/// a document node (`__xmlDoc` marker or an `xmlRoot` key) or an element node
/// (`xmlName` + `xmlChildren` + `xmlAttributes`). `isStruct` is true for these,
/// so without this they would hit the generic "Can't cast … [Struct]" throw in
/// `to_string_strict` (GH #277 — the XML analog of the v0.495 `<Component>` fix).
fn is_xml_backing(s: &CfmlStruct) -> bool {
    s.contains_key_ci("__xmlDoc")
        || s.contains_key_ci("xmlRoot")
        || (s.contains_key_ci("xmlName")
            && s.contains_key_ci("xmlChildren")
            && s.contains_key_ci("xmlAttributes"))
}

/// Serialize an XML DOM struct back to markup, matching Lucee 7's `toString(xml)`
/// form. RustCFML stores XML as a parsed DOM (`xmlName`/`xmlAttributes`/`xmlText`/
/// `xmlChildren`) and keeps no source text, so the tree is walked and re-emitted.
/// Deterministic (same DOM → same string) so TestBox's `toString(a) eq toString(b)`
/// XML comparison works. Attribute order is the DOM's insertion order (= source
/// order from the parser), matching Lucee and keeping equal docs byte-identical.
pub fn xml_backing_to_markup(s: &CfmlStruct) -> String {
    // Document node → XML declaration (with `standalone`), then the root
    // element with the comments and processing instructions around it.
    if s.contains_key_ci("xmlRoot") {
        let mut out =
            String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\"?>");
        xml_serialize_children(s, &mut out);
        return out;
    }
    // A document marker with no root element yet (`xmlNew()`): declaration only.
    if s.contains_key_ci("__xmlDoc") {
        return String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\"?>");
    }
    // Element node → declaration (no `standalone`, matching Lucee) + the element.
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    xml_serialize_node(s, &mut out);
    out
}

fn xml_serialize_node(s: &CfmlStruct, out: &mut String) {
    let (name, attrs) = s.with_read(|m| {
        let name = match m.get("xmlName") {
            Some(CfmlValue::String(n)) => n.clone(),
            Some(other) => other.as_string().into(),
            None => String::new().into(),
        };
        let attrs = match m.get("xmlAttributes") {
            Some(CfmlValue::Struct(a)) => Some(a.clone()),
            _ => None,
        };
        (name, attrs)
    });
    if name.is_empty() {
        return;
    }
    out.push('<');
    out.push_str(&name);
    if let Some(attrs) = attrs {
        attrs.with_read(|m| {
            for (k, v) in m.iter() {
                out.push(' ');
                out.push_str(k.as_str());
                out.push_str("=\"");
                match v {
                    CfmlValue::String(sv) => xml_escape_into(sv.as_str(), true, out),
                    other => xml_escape_into(&other.as_string(), true, out),
                }
                out.push('"');
            }
        });
    }
    let mark = out.len();
    out.push('>');
    xml_serialize_children(s, out);
    if out.len() == mark + 1 {
        // Nothing inside: the empty-element form.
        out.truncate(mark);
        out.push_str("/>");
        return;
    }
    out.push_str("</");
    out.push_str(&name);
    out.push('>');
}

/// The children of an element or document, in document order (see
/// [`crate::xml_dom::ordered_children`]).
fn xml_serialize_children(s: &CfmlStruct, out: &mut String) {
    use crate::xml_dom::{self, LeafKind, XmlChild};
    for child in xml_dom::ordered_children(s) {
        match child {
            XmlChild::Element(e) => xml_serialize_node(&e, out),
            XmlChild::Text(t) => xml_escape_into(&t, false, out),
            XmlChild::Leaf {
                kind,
                value,
                target,
                ..
            } => match kind {
                LeafKind::Text => xml_escape_into(&value, false, out),
                LeafKind::CData => {
                    out.push_str("<![CDATA[");
                    out.push_str(&value);
                    out.push_str("]]>");
                }
                LeafKind::Comment => {
                    out.push_str("<!--");
                    out.push_str(&value);
                    out.push_str("-->");
                }
                LeafKind::ProcessingInstruction => {
                    out.push_str("<?");
                    out.push_str(target.as_deref().map(|t| t.as_str()).unwrap_or_default());
                    if !value.is_empty() {
                        out.push(' ');
                        out.push_str(&value);
                    }
                    out.push_str("?>");
                }
            },
        }
    }
}

/// Entity-escape XML character data (`&`, `<`, `>`) — plus `"` when `in_attr`.
fn xml_escape_into(s: &str, in_attr: bool, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if in_attr => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}

/// Receiver-shape flags for a member-method dispatch, computed in one read
/// lock by [`CfmlStruct::probe_dispatch_shape`]. The marker keys distinguish
/// CFC instances (`__variables`/`__name`), java shims (`__java_shim`) and the
/// `super` dispatch struct (`__is_super`) from plain structs.
#[derive(Clone, Copy, Debug, Default)]
pub struct DispatchShape {
    pub has_variables: bool,
    pub has_name: bool,
    pub has_java_shim: bool,
    pub has_is_super: bool,
    /// True when the probed method name resolves to a `CfmlValue::Function`
    /// member (a plain struct key holding a function shadows the built-in
    /// member function of the same name).
    pub method_is_fn: bool,
}

/// Maximum containers walked by one [`CfmlValue::relog_cycle_nodes`] call. A
/// displaced persistent-scope value is usually a small graph, but frameworks
/// also cache large query structs there, and an unbounded walk on a write path
/// would trade a leak for a latency spike. Exceeding the budget stops early:
/// the un-walked remainder simply is not collected this time, which is exactly
/// the behaviour before this hook existed.
fn relog_budget() -> usize {
    static B: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *B.get_or_init(|| {
        std::env::var("RUSTCFML_RELOG_BUDGET")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(20_000)
    })
}

impl CfmlValue {
    /// Enter an ALREADY-ALLOCATED value graph into the current request's cycle
    /// collection set.
    ///
    /// The collector is bounded to containers *this* request allocated, which is
    /// sound for per-request garbage but misses one real case: a cyclic graph
    /// that escaped into a persistent scope in an EARLIER request and is
    /// displaced in this one. No request's survivor set ever contains it, and
    /// refcounting cannot free it because it is a cycle — so it leaks forever.
    ///
    /// That is the shape every DI container has: WireBox wires services to each
    /// other, so replacing the registry on a framework reload stranded the whole
    /// previous object graph. Measured on Preside, ~100MB per `?fwreinit=true`,
    /// linear and unbounded. A graph of MUTUALLY-referencing components leaks;
    /// self-referencing ones do not, because the flyweight component model keeps
    /// methods in a per-class table rather than per instance.
    ///
    /// Re-logging the displaced subgraph lets the existing trial-deletion pass
    /// evaluate it. The correctness argument is unchanged: a node still owned
    /// from outside the survivor set reads `external > 0` and is kept, so a
    /// value merely ALIASED elsewhere (another key, a session, an in-flight
    /// request) is never collected. The WHOLE subgraph is entered, not just its
    /// root — an un-entered parent's reference would read as external and pin
    /// its children.
    pub fn relog_cycle_nodes(&self) {
        if !crate::cycle_gc::is_armed() {
            return;
        }
        // Re-entering a displaced graph is not creating it: keep it out of the
        // per-request "created" counts.
        let _relog = crate::cycle_gc::RelogGuard::new();
        // Diagnostic: RUSTCFML_RELOG_DEBUG=1 reports how often the hook fires
        // and how much graph it enters, so "is this path even taken?" is a
        // measurement rather than a guess.
        static DEBUG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let debug = *DEBUG.get_or_init(|| std::env::var("RUSTCFML_RELOG_DEBUG").is_ok());
        let mut budget = relog_budget();
        // Per-interval de-dup lives in the collector (`relog_first_sight`): a
        // node already entered since the last sweep is in the log and needs no
        // second entry. `entered` counts the nodes THIS call added.
        let mut entered = 0usize;
        let mut stack: Vec<CfmlValue> = vec![self.clone()];
        while let Some(v) = stack.pop() {
            if budget == 0 {
                if debug {
                    eprintln!("[relog] BUDGET EXHAUSTED after {} nodes", entered);
                }
                // Exhausting the budget IS the generation-sized case — the one
                // the displacement sweep exists for — so it must set the flag
                // too, not only the normal exit below.
                crate::cycle_gc::note_displacement(entered);
                return;
            }
            match &v {
                CfmlValue::Struct(s) => {
                    if !crate::cycle_gc::relog_first_sight(Arc::as_ptr(&s.0) as *const () as usize) {
                        continue;
                    }
                    budget -= 1;
                    entered += 1;
                    crate::cycle_gc::log_struct(&s.0);
                    s.0.read().map.values().for_each(|c| stack.push(c.clone()));
                }
                CfmlValue::Array(a) => {
                    if !crate::cycle_gc::relog_first_sight(Arc::as_ptr(&a.0) as *const () as usize) {
                        continue;
                    }
                    budget -= 1;
                    entered += 1;
                    crate::cycle_gc::log_array(&a.0);
                    a.0.read().iter().for_each(|c| stack.push(c.clone()));
                }
                #[cfg(feature = "component-instance")]
                CfmlValue::Instance(inst) => {
                    if !crate::cycle_gc::relog_first_sight(Arc::as_ptr(inst) as *const () as usize) {
                        continue;
                    }
                    budget -= 1;
                    entered += 1;
                    crate::cycle_gc::log_instance(inst);
                    // Same handles the collector itself walks for an Instance.
                    if let Some(g) = inst.try_read() {
                        let (pub_m, priv_m) = (g.public_map_handle(), g.private_map_handle());
                        drop(g);
                        pub_m.with_read(|m| m.values().for_each(|c| stack.push(c.clone())));
                        priv_m.with_read(|m| m.values().for_each(|c| stack.push(c.clone())));
                    }
                }
                CfmlValue::Query(q) => {
                    if !crate::cycle_gc::relog_first_sight(Arc::as_ptr(&q.0) as *const () as usize) {
                        continue;
                    }
                    budget -= 1;
                    entered += 1;
                    crate::cycle_gc::log_query(&q.0);
                    let g = q.0.read();
                    for col in &g.data {
                        col.iter().for_each(|c| stack.push(c.clone()));
                    }
                }
                // A closure's captured scope is its OWN collectible node type
                // (`TrackedAlloc::Scope`), and the collector treats it exactly
                // like a Struct: terminal in `classify`, walked as a survivor in
                // its own right. Entering the struct that holds a closure but not
                // the scope the closure captured is worse than entering neither —
                // the un-entered scope's reference to the struct reads as
                // EXTERNAL ownership, so the whole graph is pinned live. That is
                // the shape a DI container has (WireBox wires providers and
                // listeners as closures over the injector), and it is why the
                // relog hook alone did not reclaim Preside's displaced graph.
                CfmlValue::Function(f) => {
                    if let Some(sc) = &f.captured_scope {
                        if !crate::cycle_gc::relog_first_sight(Arc::as_ptr(sc) as *const () as usize) {
                            continue;
                        }
                        budget -= 1;
                        entered += 1;
                        crate::cycle_gc::log_scope(sc);
                        if let Ok(g) = sc.read() {
                            g.values().for_each(|c| stack.push(c.clone()));
                        }
                    }
                }
                // Marker-path component: not a node itself (no shared backing of
                // its own), so descend into the parts that can carry nodes —
                // mirroring `cycle_gc::classify`.
                CfmlValue::Component(c) => {
                    for pv in c.properties.values() {
                        stack.push(pv.clone());
                    }
                    for m in c.methods.values() {
                        if let Some(sc) = &m.captured_scope {
                            if !crate::cycle_gc::relog_first_sight(Arc::as_ptr(sc) as *const () as usize) {
                                continue;
                            }
                            budget -= 1;
                            entered += 1;
                            crate::cycle_gc::log_scope(sc);
                            if let Ok(g) = sc.read() {
                                g.values().for_each(|c| stack.push(c.clone()));
                            }
                        }
                    }
                }
                CfmlValue::Closure(c) => {
                    for cv in c.captured_vars.values() {
                        stack.push(cv.clone());
                    }
                }
                CfmlValue::QueryColumn(col, _) => {
                    col.iter().for_each(|c| stack.push(c.clone()));
                }
                _ => {}
            }
        }
        if debug && entered > 0 {
            eprintln!("[relog] entered {} containers", entered);
        }
        // A generation-sized displacement is the moment its subgraph became
        // garbage: tell the collector so it sweeps at this request's end (or when
        // the last thread of the reload finishes) instead of on the doubling
        // budget, which would leave the dead generation resident for two or
        // three more reloads. See `cycle_gc::note_displacement`.
        crate::cycle_gc::note_displacement(entered);
    }
}

#[derive(Clone)]
pub struct CfmlStruct(Arc<PlRwLock<StructInner>>);

/// A non-owning handle to a struct, from [`CfmlStruct::weak_backing`].
pub type WeakStruct = std::sync::Weak<PlRwLock<StructInner>>;

impl CfmlStruct {
    #[inline]
    #[cfg_attr(feature = "alloc-sizing", track_caller)]
    pub fn new(m: ValueMap) -> Self {
        crate::perf_counters::bump(&crate::perf_counters::STRUCT_NEW);
        #[cfg(feature = "alloc-sizing")]
        crate::perf_counters::alloc_sites::record(true);
        let arc = Arc::new(PlRwLock::new(StructInner {
            map: m,
            shape_id: next_shape_id(),
            read_only: false,
            persistent_scope: false,
            cookie_scope: false,
            cookie_attrs: None,
            this_alias: None,
            #[cfg(feature = "component-instance")]
            this_instance_alias: None,
            method_table: None,
        }));
        crate::cycle_gc::log_struct(&arc);
        CfmlStruct(arc)
    }

    /// Like [`CfmlStruct::new`] but SKIPS the cycle-GC allocation log
    /// ([`cycle_gc::log_struct`]) — the per-allocation `LocalKey::with` /
    /// `Weak::downgrade` that dominates serve-mode call dispatch (~25% in the
    /// profile; call-dispatch Lever C).
    ///
    /// SOUNDNESS: only ever pass a struct the caller can PROVE never outlives its
    /// creating call frame — i.e. it is dropped by refcounting at frame return and
    /// can never become part of a cycle that survives the request. An *unlogged*
    /// allocation is absent from the collector's survivor set, so edges to it read
    /// as external ownership (a live root) and its subgraph is protected
    /// (`cycle_gc.rs` "unlogged ⟹ external root ⟹ never over-collected"). Thus an
    /// untracked struct can NEVER be over-collected (no UAF); the only failure mode
    /// of a WRONG call is a bounded per-request leak if the "non-escaping" struct
    /// actually did form a surviving cycle — which the RSS-flat gate guards. When
    /// in doubt, use [`CfmlStruct::new`].
    #[inline]
    #[cfg_attr(feature = "alloc-sizing", track_caller)]
    pub fn new_untracked(m: ValueMap) -> Self {
        crate::perf_counters::bump(&crate::perf_counters::STRUCT_NEW_UNTRACKED);
        #[cfg(feature = "alloc-sizing")]
        crate::perf_counters::alloc_sites::record(false);
        let arc = Arc::new(PlRwLock::new(StructInner {
            map: m,
            shape_id: next_shape_id(),
            read_only: false,
            persistent_scope: false,
            cookie_scope: false,
            cookie_attrs: None,
            this_alias: None,
            #[cfg(feature = "component-instance")]
            this_instance_alias: None,
            method_table: None,
        }));
        // Diagnostics only: `RUSTCFML_GC_TRACK_ALL=1` makes even the deliberately
        // untracked allocations visible, so a pinned root's holder can be NAMED
        // instead of reported as an anonymous external reference. Off by default,
        // and the check is one cached bool.
        if crate::cycle_gc::track_all() {
            crate::cycle_gc::log_struct(&arc);
        }
        CfmlStruct(arc)
    }

    /// Marks this struct as one CFML code may read but not write (GitHub #372).
    /// Set once, when the engine builds the scope; there is deliberately no way
    /// to unset it from CFML.
    #[inline]
    pub fn mark_read_only(&self) {
        self.0.write().read_only = true;
    }

    /// Mark this struct as the request's `cookie` scope — see
    /// [`StructInner::cookie_scope`].
    pub fn mark_cookie_scope(&self) {
        self.0.write().cookie_scope = true;
    }

    /// Attributes recorded for cookies written in long form, keyed by
    /// lower-cased cookie name.
    pub fn cookie_attrs(&self) -> std::collections::HashMap<String, CfmlValue> {
        self.0.read().cookie_attrs.as_deref().cloned().unwrap_or_default()
    }

    /// Mark this struct as a persistent scope (application / session / server),
    /// so a displaced value's cycle nodes are re-entered into the collector.
    /// See [`StructInner::persistent_scope`].
    pub fn mark_persistent_scope(&self) {
        self.0.write().persistent_scope = true;
    }

    /// True for a scope CFML code may not write — see [`StructInner::read_only`].
    #[inline]
    pub fn is_read_only(&self) -> bool {
        self.0.read().read_only
    }

    /// Attach a shared per-class method table (component-model flyweight). After
    /// this, method lookups that miss the per-instance `map` fall through to
    /// `table`. Bumps `shape_id` so any index cache re-resolves.
    #[inline]
    pub fn set_method_table(&self, table: Arc<ValueMap>) {
        let mut g = self.0.write();
        g.method_table = Some(table);
        g.shape_id = next_shape_id();
    }

    /// Drop the shared method table for THIS struct only (e.g. `structClear()`
    /// on a component empties its public scope, methods included).
    #[inline]
    pub fn clear_method_table(&self) {
        let mut g = self.0.write();
        if g.method_table.take().is_some() {
            g.shape_id = next_shape_id();
        }
    }

    /// The shared method table, if any. Component-aware iteration
    /// (`structKeyList`/for-in/`getMetadata`) unions these keys with `map`.
    #[inline]
    pub fn method_table(&self) -> Option<Arc<ValueMap>> {
        self.0.read().method_table.clone()
    }

    #[inline]
    #[cfg_attr(feature = "alloc-sizing", track_caller)]
    pub fn empty() -> Self {
        CfmlStruct::new(ValueMap::default())
    }

    /// Like [`CfmlStruct::empty`] but SKIPS the cycle-GC allocation log — see
    /// [`CfmlStruct::new_untracked`] for the soundness contract. Used for the
    /// flyweight [`Instance`](crate::component::Instance) data maps, whose sole
    /// owner is the tracked `Instance` Arc: they must NOT be independent
    /// collection candidates (that caused the over-collection regression), and
    /// the collector reaches their contents by walking the Instance node instead.
    #[inline]
    #[cfg_attr(feature = "alloc-sizing", track_caller)]
    pub fn empty_untracked() -> Self {
        CfmlStruct::new_untracked(ValueMap::default())
    }

    /// Two handles onto the same backing store (reference identity).
    #[inline]
    pub fn ptr_eq(&self, other: &CfmlStruct) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// A non-owning handle to the shared backing store. Lets a caller observe
    /// whether this struct is still alive without keeping it alive — which is
    /// how the collector's own tests assert that a cycle was reclaimed.
    #[inline]
    pub fn weak_backing(&self) -> std::sync::Weak<PlRwLock<StructInner>> {
        Arc::downgrade(&self.0)
    }

    /// The struct behind a handle from [`Self::weak_backing`], if it is still
    /// alive.
    #[inline]
    pub fn from_weak_backing(weak: &std::sync::Weak<PlRwLock<StructInner>>) -> Option<Self> {
        weak.upgrade().map(CfmlStruct)
    }

    /// Stable identity of the shared backing store, for cycle detection in
    /// recursive struct walks (reference-typed structs can alias / form cycles).
    #[inline]
    pub fn backing_ptr(&self) -> usize {
        Arc::as_ptr(&self.0) as *const () as usize
    }

    /// v0.99.4 — current shape generation. Bumped on every structural
    /// change. Index-cache fast path: load this, compare with cached
    /// `shape_id`; on match the cached `(name → index)` is still valid
    /// so the IC can index directly into `map.get_index(cached_idx)`.
    /// On miss the slow path re-resolves the key and updates the IC.
    #[inline]
    pub fn shape_id(&self) -> u64 {
        self.0.read().shape_id
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.0.read().map.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.read().map.is_empty()
    }

    /// Clone the value for `key`, or `None`.
    ///
    /// v0.599 — case-INSENSITIVE, like every other keyed read: the map's key
    /// type folds case. (It was documented as case-sensitive when keys were
    /// `String`, which meant callers had to know to reach for `get_ci`.)
    #[inline]
    #[cfg_attr(feature = "probe-sites", track_caller)]
    pub fn get(&self, key: impl ProbeKey) -> Option<CfmlValue> {
        // Hash the probe ONCE for every map touched below. Passing a `Name`
        // (a bytecode operand) makes even that free — its `Key` was built at
        // compile time.
        let key = key.probe();
        {
            let g = self.0.read();
            if let Some(v) = g.map.get(key) {
                return Some(v.clone());
            }
            // Shared per-class method table (component flyweight): a method
            // missing from this instance's `map` resolves here. Method names are
            // case-insensitive, so exact then a scan (tables are small).
            if let Some(t) = &g.method_table {
                // Instance data ALWAYS shadows a shared class method, so before
                // consulting the table resolve a case-variant *map* key first.
                // (Without this, `test = createObject(...)` stored under casing
                // `Test` in the map is shadowed by a class method `test()` in
                // the table — TestBox's xUnit `test` var vs BaseSpec.test().)
                // This only matters when a table is present; plain structs keep
                // `get()`'s exact-case contract.
                if let Some(v) = t.get(key) {
                    return Some(v.clone());
                }
            }
        }
        // Live `variables.this` alias (Lucee/ACF): a CFC `__variables` with no
        // stored `this` key resolves it to the live public scope via a Weak
        // back-edge. Only consulted on a miss, and only for the `this` key.
        if key.text().eq_ignore_ascii_case("this") {
            return self.this_alias_value();
        }
        None
    }

    /// Set (or refresh) the live `variables.this` alias to `target`'s backing
    /// store, but only when it differs from what is already stored — avoids a
    /// write lock on the hot `variables` read path once the alias is stamped.
    /// Held as a `Weak`, so this never extends `target`'s lifetime. Does NOT
    /// bump `shape_id`: the key set is unchanged (the alias is resolved lazily
    /// on read, never materialized into the map), so index caches stay
    /// valid.
    pub fn set_this_alias_if_changed(&self, target: &CfmlStruct) {
        // Fast path: already aliased to this exact backing store.
        {
            let g = self.0.read();
            if let Some(w) = &g.this_alias {
                if let Some(cur) = w.upgrade() {
                    if Arc::ptr_eq(&cur, &target.0) {
                        return;
                    }
                }
            }
        }
        self.0.write().this_alias = Some(Arc::downgrade(&target.0));
    }

    /// Whether this is a CFC's `variables` scope: the one struct that carries
    /// the live `this` alias. Enumerating it lists `this` and hides the engine
    /// bookkeeping stored beside the user's variables (`__static`), as Lucee
    /// does — see [`crate::component::variables_scope_keys`].
    #[inline]
    pub fn is_component_variables_scope(&self) -> bool {
        let g = self.0.read();
        #[cfg(feature = "component-instance")]
        if g.this_instance_alias.is_some() {
            return true;
        }
        g.this_alias.is_some()
    }

    /// Upgrade the live `variables.this` alias to a strong handle, if set and
    /// still alive.
    #[inline]
    pub fn this_alias_struct(&self) -> Option<CfmlStruct> {
        self.0.read().this_alias.as_ref().and_then(|w| w.upgrade()).map(CfmlStruct)
    }

    /// Flyweight (component-model): point the `variables.this` alias at the OWNING
    /// `Instance`, so a `this`-key read resolves to `CfmlValue::Instance` (the whole
    /// component) rather than the bare public data map. See
    /// [`StructInner::this_instance_alias`]. Idempotent write-avoidance mirrors
    /// [`Self::set_this_alias_if_changed`]; held as a `Weak` (no Arc cycle).
    #[cfg(feature = "component-instance")]
    pub fn set_this_instance_alias(&self, inst: &crate::component::InstanceRef) {
        {
            let g = self.0.read();
            if let Some(w) = &g.this_instance_alias {
                if let Some(cur) = w.upgrade() {
                    if Arc::ptr_eq(&cur, inst) {
                        return;
                    }
                }
            }
        }
        self.0.write().this_instance_alias = Some(Arc::downgrade(inst));
    }

    /// Resolve the live `variables.this` alias to the value a `this`-key read should
    /// yield: the flyweight `Instance` alias wins (so `getMetadata`/`isObject`
    /// recognize the component), falling back to the marker struct alias. `None` when
    /// neither is set or both have expired. This is the single source of truth for the
    /// `this`-key fallthrough in `get`/`get_ci` and the `StructKeyExists(_, "this")`
    /// checks.
    #[inline]
    pub fn this_alias_value(&self) -> Option<CfmlValue> {
        #[cfg(feature = "component-instance")]
        {
            let inst = self
                .0
                .read()
                .this_instance_alias
                .as_ref()
                .and_then(|w| w.upgrade());
            if let Some(inst) = inst {
                return Some(CfmlValue::Instance(inst));
            }
        }
        self.this_alias_struct().map(CfmlValue::Struct)
    }

    /// Clone the value for `key`, matching keys case-insensitively (CFML keys
    /// are case-insensitive). Returns the first matching entry's value.
    #[cfg_attr(feature = "probe-sites", track_caller)]
    pub fn get_ci(&self, key: impl ProbeKey) -> Option<CfmlValue> {
        let key = key.probe();
        {
            let g = self.0.read();
            if let Some(v) = g.map.get(key) {
                return Some(v.clone());
            }
            // Shared per-class method table fallthrough (component flyweight).
            if let Some(t) = &g.method_table {
                if let Some(v) = t.get(key) {
                    return Some(v.clone());
                }
            }
        }
        // Live `variables.this` alias on a miss (see `get`).
        if key.text().eq_ignore_ascii_case("this") {
            return self.this_alias_value();
        }
        None
    }

    /// v0.442 — resolve `key` case-insensitively to the ORIGINAL-cased key as
    /// stored in the map, in O(1) via the ci index. Returns `None` if no
    /// case-variant is present. Used by `structKeyExists`/`structFindKey`-style
    /// callers that need the real stored key, not just presence.
    #[inline]
    pub fn key_ci(&self, key: &str) -> Option<String> {
        let g = self.0.read();
        // v0.599 — one probe; the map returns the stored key in its original
        // casing directly, so the old exact-then-resolve pair is redundant.
        if let Some(orig) = g.resolve_ci_key(key) {
            return Some(orig.as_str().to_string());
        }
        // Shared method table (component flyweight): resolve a tabled method to
        // its stored key so structKeyExists/structFindKey see it as a member.
        if let Some(t) = &g.method_table {
            if t.contains_key(key) {
                return Some(key.to_string());
            }
            if let Some((k, _)) = t.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
                return Some(k.as_str().to_string());
            }
        }
        None
    }

    #[inline]
    #[cfg_attr(feature = "probe-sites", track_caller)]
    pub fn contains_key(&self, key: impl ProbeKey) -> bool {
        let key = key.probe();
        {
            let g = self.0.read();
            if g.map.contains_key(key) {
                return true;
            }
            // Shared method table (component flyweight): the method exists on the
            // instance even though it lives once per class, not in `map`.
            if let Some(t) = &g.method_table {
                if t.contains_key(key) {
                    return true;
                }
            }
        }
        key.text().eq_ignore_ascii_case("this") && self.this_alias_value().is_some()
    }

    /// Case-insensitive key presence check.
    #[cfg_attr(feature = "probe-sites", track_caller)]
    pub fn contains_key_ci(&self, key: impl ProbeKey) -> bool {
        let key = key.probe();
        let g = self.0.read();
        if g.map.contains_key(key) {
            return true;
        }
        // Shared method table fallthrough (component flyweight).
        if let Some(t) = &g.method_table {
            if t.contains_key(key) {
                return true;
            }
        }
        drop(g);
        // `StructKeyExists(variables, "this")` must see the live alias (Lucee
        // parity — Wheels Plugins.cfc gates the public mixin append on it).
        key.text().eq_ignore_ascii_case("this") && self.this_alias_value().is_some()
    }

    /// Single-lock probe for the VM's member-dispatch prologue: answers, under
    /// ONE read guard, which of the receiver-shape marker keys are present and
    /// whether `method` resolves to a plain `Function` member. Replaces a chain
    /// of `contains_key`/`get_ci` calls that each took their own read lock (the
    /// old CallMethod prologue took ~12 per dispatch). Marker-key presence
    /// mirrors `contains_key` (exact map hit, plus method-table fallthrough);
    /// `method_is_fn` mirrors `get_ci`'s resolution order (exact, CI index,
    /// method table) minus the `this` alias — a member literally named "this"
    /// is a struct, never a Function, so the flag's value is unaffected.
    pub fn probe_dispatch_shape(&self, method: &str) -> DispatchShape {
        let g = self.0.read();
        // v0.599 — the trailing `keys().any(eq_ignore_ascii_case)` scan of the
        // shared method table is gone: `contains_key` folds case itself, so the
        // scan could only ever repeat the probe's answer.
        let contains = |k: &str| {
            g.map.contains_key(k)
                || g.method_table.as_ref().is_some_and(|t| t.contains_key(k))
        };
        let method_val = g
            .map
            .get(method)
            .or_else(|| g.resolve_ci_key(method).and_then(|orig| g.map.get(orig)))
            .or_else(|| {
                g.method_table.as_ref().and_then(|t| {
                    t.get(method).or_else(|| {
                        t.iter()
                            .find(|(k, _)| k.eq_ignore_ascii_case(method))
                            .map(|(_, v)| v)
                    })
                })
            });
        DispatchShape {
            has_variables: contains("__variables"),
            has_name: contains("__name"),
            has_java_shim: contains("__java_shim"),
            has_is_super: contains("__is_super"),
            method_is_fn: matches!(method_val, Some(CfmlValue::Function(_))),
        }
    }

    /// Insert (interior mutability — visible to all aliases). Returns the
    /// previous value if the key already existed. v0.99.4 — shape_id is
    /// bumped iff the key is genuinely new (no prior value); value-only
    /// updates leave shape alone so index caches stay warm.
    ///
    /// v0.116.0 — case-insensitive on write to match Lucee/ACF: when a key
    /// already exists under a different casing, update its value in place and
    /// preserve the FIRST-WRITTEN casing in the key list (`StructKeyList`,
    /// iteration order, etc.). Writes that hit an exact case match are
    /// unchanged. Prior behavior forked the key — `s={a:1}; s["A"]=2` left
    /// two physical entries, poisoning set-one-case / read-another-case flows
    /// (URL/form params, query columnList lookups, option-struct merges).
    /// v0.599 — case-variant dedup is now the map's own behaviour: [`Key`]
    /// compares case-insensitively and `IndexMap::insert` keeps the key already
    /// stored, so a write under a different casing updates in place and the
    /// first-written casing survives, with no side index to maintain.
    pub fn insert(&self, key: impl IntoKey, value: CfmlValue) -> Option<CfmlValue> {
        // The cookie scope collapses CFML's long form
        // `cookie.x = {value=.., httpOnly=..}` to the plain value, keeping the
        // attributes for the response render (see `StructInner::cookie_scope`,
        // GH #480). Only a struct-valued write even looks at the flag, so every
        // other insert in the engine is untouched.
        if matches!(value, CfmlValue::Struct(_)) && self.0.read().cookie_scope {
            let k = key.into_key();
            let plain = match &value {
                CfmlValue::Struct(attrs) => attrs.get_ci("value").map(|v| CfmlValue::string(v.as_string())),
                _ => None,
            };
            if let Some(plain) = plain {
                self.0
                    .write()
                    .cookie_attrs
                    .get_or_insert_with(Default::default)
                    .insert(k.as_str().to_ascii_lowercase(), value);
                return self.insert_inner(k, plain);
            }
            return self.insert_inner(k, value);
        }
        self.insert_inner(key, value)
    }

    fn insert_inner(&self, key: impl IntoKey, value: CfmlValue) -> Option<CfmlValue> {
        let mut g = self.0.write();
        let prev = g.map.insert(key, value);
        if prev.is_none() {
            g.shape_id = next_shape_id();
        }
        // Overwriting a key in a PERSISTENT scope can strand a cyclic graph the
        // request-bounded collector would never look at (it was allocated in an
        // earlier request). Enter the displaced subgraph into this request's
        // collection set. The lock is released first: the walk clones values and
        // must not re-enter this struct's own lock.
        let persistent = g.persistent_scope;
        drop(g);
        if persistent {
            if let Some(ref old) = prev {
                old.relog_cycle_nodes();
            }
        }
        prev
    }

    /// Merge every entry of `other` into `self` (insert-or-overwrite, with the
    /// same case-insensitive overwrite semantics as [`insert`]).
    ///
    /// **Reference-identity fast path:** when `other` is the *same* backing
    /// store as `self` (`ptr_eq`), this is a no-op — the entries are literally
    /// already present, so there is nothing to copy. This is the common case
    /// for CFC method `variables`-scope write-back: the method mutates the
    /// instance's `__variables` through a shared `Arc`, so by the time we go to
    /// "write it back" the data already landed. Avoids cloning the whole map on
    /// every method return.
    pub fn merge_from(&self, other: &CfmlStruct) {
        if self.ptr_eq(other) {
            return;
        }
        for (k, v) in other.snapshot() {
            self.insert(k, v);
        }
    }

    /// Remove a key, returning its value if present. Uses `shift_remove` to
    /// preserve insertion order of the remaining entries.
    /// v0.99.4 — shape_id bumps iff a key was actually removed.
    ///
    /// v0.599 — now case-INSENSITIVE, and so identical to [`Self::remove_ci`].
    /// Key lookup is case-insensitive at the map level, which is what CFML's
    /// `structDelete` has always meant; the old case-sensitive variant could
    /// only ever have deleted nothing where the two differed.
    #[inline]
    pub fn remove(&self, key: &str) -> Option<CfmlValue> {
        let mut g = self.0.write();
        let prev = g.map.shift_remove(key);
        if prev.is_some() {
            g.shape_id = next_shape_id();
            // A deleted cookie takes its parked long-form attributes with it,
            // or a later plain write under the same name would be rendered
            // from the dead struct (GH #486). Free inside the write lock we
            // already hold, and the map is empty for every non-cookie scope.
            if let Some(attrs) = g.cookie_attrs.as_mut() {
                attrs.remove(&key.to_ascii_lowercase());
            }
        }
        let persistent = g.persistent_scope;
        drop(g);
        // See the note in `insert`: a value leaving a persistent scope may be a
        // cyclic graph from an earlier request.
        if persistent {
            if let Some(ref old) = prev {
                old.relog_cycle_nodes();
            }
        }
        prev
    }

    /// Remove a key case-insensitively, returning its value if present.
    /// v0.99.4 — shape_id bumps iff a key was actually removed.
    #[inline]
    pub fn remove_ci(&self, key: &str) -> Option<CfmlValue> {
        self.remove(key)
    }

    /// v0.99.4 — shape_id bumps iff the map was non-empty before clear.
    #[inline]
    pub fn clear(&self) {
        let mut g = self.0.write();
        // Clearing a persistent scope displaces EVERYTHING in it at once — this
        // is the `applicationStop()` / framework-reload path, and it is the
        // single biggest source of stranded cycles. Take the values out before
        // dropping them so the subgraphs can be entered into the collector.
        let displaced: Vec<CfmlValue> = if g.persistent_scope {
            g.map.values().cloned().collect()
        } else {
            Vec::new()
        };
        if !g.map.is_empty() {
            g.map.clear();
            g.shape_id = next_shape_id();
        }
        drop(g);
        for v in &displaced {
            v.relog_cycle_nodes();
        }
    }

    #[inline]
    pub fn keys(&self) -> Vec<String> {
        self.0.read().map.keys().map(|k| k.as_str().to_string()).collect()
    }

    /// Per-instance keys UNIONED with the shared method-table keys (component
    /// flyweight). Own keys first (they shadow same-named table entries), then
    /// any table method not already present. For a plain struct (no table) this
    /// is exactly `keys()`. Component-aware introspection (structKeyList/for-in/
    /// getMetadata) uses this so methods — which now live once per class in the
    /// table rather than per-instance in `map` — still enumerate as members.
    pub fn all_keys(&self) -> Vec<String> {
        let g = self.0.read();
        let mut keys: Vec<String> = g.map.keys().map(|k| k.as_str().to_string()).collect();
        if let Some(t) = &g.method_table {
            // `Key` hashes and compares case-insensitively, so the map probe
            // alone decides shadowing. (A linear `eq_ignore_ascii_case` re-scan
            // of the collected keys per table entry made this quadratic in the
            // method count: `structKeyList` / `structAppend` over an 86-method
            // CFC ran 4x Lucee, a 173-method subclass 5x — GH #402.)
            for k in t.keys() {
                if !g.map.contains_key(k) {
                    keys.push(k.as_str().to_string());
                }
            }
        }
        keys
    }

    /// A point-in-time copy of the contents. Use this before iterating when the
    /// loop body may call back into code that touches the same struct — it
    /// releases the lock so re-entrancy can't deadlock.
    #[inline]
    /// Take the map out of a struct nobody else holds (a just-built literal
    /// handed to a BIF), or give the struct back when it is shared. Lets a
    /// consumer that needs an owned map (`queryAddRow(q, {…})`) skip a clone.
    pub fn try_into_map(self) -> Result<ValueMap, CfmlStruct> {
        match Arc::try_unwrap(self.0) {
            Ok(lock) => Ok(lock.into_inner().map),
            Err(arc) => Err(CfmlStruct(arc)),
        }
    }

    pub fn snapshot(&self) -> ValueMap {
        self.0.read().map.clone()
    }

    /// Read the map UNDER THE LOCK, without copying it.
    ///
    /// `iter()`/`snapshot()` clone the whole `IndexMap` on every call, which on a
    /// live Preside admin profile was ~10% of total CPU (v0.565.0) — scope scans
    /// that only ever compare keys and clone one value were deep-copying the
    /// entire scope to do it. Use this instead when the closure is a PURE read.
    ///
    /// 🚨 The closure runs while the read lock is HELD. It must NOT call back into
    /// anything that can touch this same struct (no CFML execution, no builtin
    /// dispatch, no `write()`/`insert()`/`clear()` on `self`) or it will deadlock.
    /// That re-entrancy hazard is exactly why `snapshot()` exists — when in doubt,
    /// or when the loop body runs user code, keep using `snapshot()`/`iter()`.
    #[inline]
    pub fn with_map<R>(&self, f: impl FnOnce(&ValueMap) -> R) -> R {
        f(&self.0.read().map)
    }

    /// A `snapshot()` UNIONED with the shared method table (component flyweight):
    /// a `ValueMap` containing the per-instance data + the class methods. Used by
    /// component-metadata builders that consume a flat `ValueMap` and must still
    /// see the methods. Plain structs (no table) == `snapshot()`.
    pub fn snapshot_with_methods(&self) -> ValueMap {
        let g = self.0.read();
        let mut m = g.map.clone();
        if let Some(t) = &g.method_table {
            for (k, v) in t.iter() {
                if !m.contains_key(k) {
                    m.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
        }
        m
    }

    /// Owned `(key, value)` pairs UNIONED with the shared method table (component
    /// flyweight): own entries first (they shadow same-named table methods), then
    /// table methods not present in `map`. Plain structs (no table) == `iter()`.
    /// Used by component-aware value iteration (e.g. `getMetadata()`'s function
    /// enumeration) so methods that now live once per class still appear.
    pub fn all_entries(&self) -> Vec<(String, CfmlValue)> {
        self.all_entries_keyed()
            .into_iter()
            .map(|(k, v)| (k.as_str().to_string(), v))
            .collect()
    }

    /// [`Self::all_entries`] keeping the pre-hashed `Key`s, for a consumer that
    /// inserts them straight into another struct (`structAppend`) and would
    /// otherwise re-intern every name. Same order and shadowing rules.
    pub fn all_entries_keyed(&self) -> Vec<(Key, CfmlValue)> {
        let g = self.0.read();
        let mut out: Vec<(Key, CfmlValue)> = Vec::with_capacity(
            g.map.len() + g.method_table.as_ref().map_or(0, |t| t.len()),
        );
        out.extend(g.map.iter().map(|(k, v)| (k.clone(), v.clone())));
        if let Some(t) = &g.method_table {
            // The CI map probe alone decides shadowing — see `all_keys`.
            for (k, v) in t.iter() {
                if !g.map.contains_key(k) {
                    out.push((k.clone(), v.clone()));
                }
            }
        }
        out
    }

    /// Iterate a point-in-time **snapshot** of the entries (yields owned
    /// `(String, CfmlValue)` pairs, not borrows). Iterating a snapshot — rather
    /// than holding the lock across the loop — is what makes reference-typed
    /// structs safe to walk while the body may mutate the same struct (and
    /// can't deadlock). Snapshots, so avoid on hot paths where `get()`/`len()`
    /// suffice.
    #[inline]
    pub fn iter(&self) -> indexmap::map::IntoIter<Key, CfmlValue> {
        self.snapshot().into_iter()
    }

    /// The value stored under `key` in this struct's own DATA map: what
    /// [`iter`](Self::iter) walks, without the shared method table or the live
    /// `this` alias that [`get`](Self::get) also consults. Case-insensitive,
    /// and O(1) — use it instead of `iter().find(|(k, _)| k.eq_ignore_ascii_case(..))`,
    /// which snapshots the whole map to answer one key.
    #[inline]
    pub fn data_get(&self, key: impl ProbeKey) -> Option<CfmlValue> {
        self.0.read().map.get(key.probe()).cloned()
    }

    /// Whether this struct's own DATA map holds `key` (see [`data_get`](Self::data_get)).
    #[inline]
    pub fn data_contains_key(&self, key: impl ProbeKey) -> bool {
        self.0.read().map.contains_key(key.probe())
    }

    /// Run a closure with exclusive (write) access to the backing map. The
    /// closure MUST NOT touch this same struct again (would deadlock).
    /// v0.99.4 — bumps shape_id unconditionally on entry because the
    /// closure can do anything (insert / remove / restructure); we can't
    /// see whether the operation was structural. Conservative: every
    /// `with_write` invalidates all ICs on this struct.
    #[inline]
    /// Move a String value out of the data map, leaving `Null` in its slot, when
    /// `key` currently holds one; `None` (and no change) otherwise. Used by the
    /// `x &= <simple>` move-out load so the concat appends to a uniquely-owned
    /// buffer; the store that follows puts the result back under the same key.
    ///
    /// No `shape_id` bump: the key set is unchanged, and the store that follows
    /// writes the same key back (S6 — an `&=` loop must not look structural).
    pub fn take_if_string(&self, key: impl ProbeKey) -> Option<CfmlValue> {
        let mut g = self.0.write();
        match g.map.get_mut(key) {
            Some(v) if matches!(v, CfmlValue::String(_)) => Some(std::mem::replace(v, CfmlValue::Null)),
            _ => None,
        }
    }

    pub fn with_write<R>(&self, f: impl FnOnce(&mut ValueMap) -> R) -> R {
        let mut g = self.0.write();
        g.shape_id = next_shape_id();
        // v0.599 — the closure may restructure `map` arbitrarily, which used
        // to force a full O(n) rebuild of the side `ci` index here (~2.7% of a
        // warm request, since `deep_copy_guarded` goes through this path).
        // There is no side index any more, so nothing to restore.
        f(&mut g.map)
    }

    /// Run a closure with shared (read) access. Same re-entrancy caveat.
    #[inline]
    pub fn with_read<R>(&self, f: impl FnOnce(&ValueMap) -> R) -> R {
        f(&self.0.read().map)
    }

    /// Get the value at `key` as a shared struct handle, inserting a fresh
    /// empty struct if the key is absent (or holds a non-struct). Returns the
    /// handle so the caller can mutate it (visible to all aliases). Holds the
    /// write guard only for the get-or-insert — never calls user code — so it
    /// can't deadlock. The replacement template for the old
    /// `entry(..).or_insert_with(..)` + `as_struct_mut()` idiom.
    /// v0.99.4 — shape_id bumps iff the key was absent OR held a non-struct
    /// (in either case the entry is overwritten / created).
    pub fn get_or_insert_struct(&self, key: &str) -> CfmlStruct {
        let mut g = self.0.write();
        // Case-insensitive locate, matching `insert`'s write semantics: an
        // existing key under a different casing (`assetManager` vs
        // `assetmanager`) must be navigated into, NOT forked into a second
        // physical entry. Forking here was the root of the Preside boot bug —
        // a nested dotted assignment `settings.assetmanager.x = v` created a
        // parallel lowercase key, and a later `structAppend` then merged both
        // (the partial fork last-writer-wins), dropping most keys.
        // v0.599 — one probe: map lookup is itself case-insensitive.
        let existing_idx = g.map.get_index_of(key);
        if let Some(idx) = existing_idx {
            let (_, entry) = g.map.get_index_mut(idx).expect("existing_idx in range");
            if let CfmlValue::Struct(s) = entry {
                return s.clone();
            }
            // Present but not a struct — overwrite in place (preserves the
            // original key casing/order), bumping the shape.
            let s = CfmlStruct::empty();
            *entry = CfmlValue::Struct(s.clone());
            g.shape_id = next_shape_id();
            return s;
        }
        // Brand-new key.
        let s = CfmlStruct::empty();
        g.map.insert(key, CfmlValue::Struct(s.clone()));
        g.shape_id = next_shape_id();
        s
    }
}

impl FromIterator<(String, CfmlValue)> for CfmlStruct {
    fn from_iter<I: IntoIterator<Item = (String, CfmlValue)>>(iter: I) -> Self {
        CfmlStruct::new(iter.into_iter().collect())
    }
}

/// Trait implemented by Rust types that want to be addressable as CFML
/// objects (`new rust:MyClass()` / member-call dispatch).
///
/// Implementers must be `Send + Sync` because instances can be shared across
/// cfthread boundaries via the surrounding `Arc<RwLock<…>>`. `Debug` is
/// required so the runtime can stringify native objects in dump output
/// without an extra trait.
///
/// `call_method` is the single dispatch entry point: the runtime looks up
/// `name` on the object and forwards `args`. Method names are matched
/// case-insensitively at the call site, so implementers can choose either
/// style — the convention is camelCase to match the rest of the CFML
/// surface.
pub trait CfmlNative: Send + Sync + fmt::Debug {
    /// Logical class name (e.g. "Counter"). Used for `type_name`,
    /// `getMetadata`, and dump output.
    fn class_name(&self) -> &str;

    /// Invoke a method on the underlying Rust value. Return
    /// `Err(CfmlError::…)` for unknown methods or argument mismatches.
    fn call_method(&mut self, name: &str, args: Vec<CfmlValue>) -> CfmlResult;

    /// Optional hook exposing the `CfmlValue`s this native holds, so the cycle
    /// collector can see THROUGH it.
    ///
    /// A `NativeObject` is not a collectible node and the collector does not
    /// descend into one, so every value reachable only from a native reads as
    /// EXTERNALLY owned — which pins it and its whole transitive closure. That is
    /// how a finished async task's body (`{logevent, thisappender}` from a
    /// framework's async log appender) kept an entire generation of the
    /// application alive: one untracked holder, `external = 1`, ~111,000 nodes
    /// behind it.
    ///
    /// Defaulted to a no-op so external `.rcx` modules are unaffected — a native
    /// that does not implement this is simply treated as an external owner, which
    /// is the conservative direction (it can under-collect, never over-collect).
    fn visit_values(&self, _f: &mut dyn FnMut(&CfmlValue)) {}

    /// For a native whose values live in storage it can SHARE with other native
    /// objects (a read-only view of a list): that storage's address and its
    /// current number of owners. The cycle collector then counts the values once
    /// per storage and keeps them while any owner is alive. `None` (the default)
    /// when the values belong to this object alone.
    fn shared_storage(&self) -> Option<(usize, usize)> {
        None
    }

    /// Optional downcast hook. Engine-internal natives (the executor pool)
    /// need their concrete type back from a `dyn CfmlNative`. Defaulted to
    /// `None` so external `.rcx` module authors implementing this trait are
    /// unaffected; implement it as `Some(self)` if you need the same.
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        None
    }

    /// Optional deep-copy hook for `duplicate()`. `Some(copy)` returns an
    /// independent object; `None` (the default) keeps the old behaviour of
    /// sharing the handle, which is what an `.rcx` class that never thought
    /// about copying gets.
    fn duplicate(&self) -> Option<CfmlValue> {
        None
    }

    /// Cycle-safe form of [`duplicate`](Self::duplicate), for a native that can
    /// hold other values (a collection). Returns an EMPTY shell of the same
    /// kind; the engine registers it as "the copy of `self`" BEFORE calling
    /// [`duplicate_fill`](Self::duplicate_fill), so a value that reaches `self`
    /// again while being copied resolves to the shell instead of recursing, and
    /// two references to one object stay two references to one copy.
    /// `None` (the default) means "use `duplicate()` / share the handle".
    fn duplicate_shell(&self) -> Option<CfmlValue> {
        None
    }

    /// Fill `shell` (from [`duplicate_shell`](Self::duplicate_shell)) with
    /// copies of what `self` holds, using `copy` for every held value. Must not
    /// keep `self`'s own locks while calling `copy`.
    fn duplicate_fill(&self, _shell: &CfmlValue, _copy: &mut dyn FnMut(&CfmlValue) -> CfmlValue) {}

    /// Does this native read as a sequence (a `java.util` List or Set)? Cheap:
    /// engine code asks it where it only needs the yes/no (a type check) before
    /// paying for [`sequence_items`](Self::sequence_items).
    fn is_sequence(&self) -> bool {
        false
    }

    /// For a sequence: does it count as a CFML ARRAY? A List does (`isArray`
    /// is true) and a Set does not, as on Lucee. Only read when
    /// [`is_sequence`](Self::is_sequence) is true.
    fn sequence_is_array(&self) -> bool {
        false
    }

    /// The elements of a sequence, in iteration order. Lets code that cannot
    /// depend on the VM (the JSON writer, query-parameter expansion, the type
    /// checker) read a collection as the array Lucee reads it as. `None` (the
    /// default) for every native that is not a collection.
    fn sequence_items(&self) -> Option<Vec<CfmlValue>> {
        None
    }

    /// Optional property read. Used when a CFC declares
    /// `extends="rust:Name"` and host code reads `this.X` (or `inst.X`)
    /// for a key the CFC struct doesn't define. Default returns `None` —
    /// the runtime falls back to the standard CFC property lookup.
    /// Implementers expose Rust-side state to the CFC half by returning
    /// `Some(value)` for the names they recognise.
    fn get_property(&self, _name: &str) -> Option<CfmlValue> {
        None
    }

    /// Optional property write. Mirrors `get_property`: return `None` to
    /// let the CFC struct take the assignment, or `Some(Ok(()))` /
    /// `Some(Err(…))` to indicate the native side handled (or rejected)
    /// the write. Default returns `None`.
    fn set_property(&mut self, _name: &str, _value: CfmlValue) -> Option<Result<(), crate::vm::CfmlError>> {
        None
    }

    /// The declared parameter names of `method`, in positional order, so the
    /// host can bind a **named** call — `wb.renameSheet( sheetNumber=1,
    /// sheetName="Zed" )` — to the positions `call_method` expects.
    ///
    /// Returning `None` means "this method does not declare its parameters".
    /// The host then **refuses** a named call rather than passing the values in
    /// call-site order, which binds them to the wrong parameters and corrupts
    /// silently (the `renameSheet` example above renamed the sheet to "1").
    /// Positional calls are unaffected either way.
    ///
    /// Names are matched case-insensitively. Omitted middle parameters arrive
    /// as `CfmlValue::Null`; omitted trailing ones are simply absent, so
    /// `args.get(n)` defaulting keeps working unchanged.
    fn method_params(&self, _method: &str) -> Option<&'static [&'static str]> {
        None
    }

    /// Must dispatch hold this object's **exclusive** lock for the whole call?
    ///
    /// `true` — the default, and what every Rust-implemented class in the engine
    /// wants — gives `call_method` its `&mut self`. The cost is that a method
    /// which calls back into CFML that touches the same object deadlocks: the
    /// re-entry needs the lock the outer call is still holding. A dependency
    /// container resolving a bean whose provider resolves another bean from the
    /// same container is exactly that shape, so for anything re-entrant this is
    /// the main line, not a corner case.
    ///
    /// `false` says "I synchronise myself". Dispatch then takes only a *shared*
    /// lock and calls [`CfmlNative::call_method_shared`], so several frames of
    /// the same object can be live at once and CFML re-entry works. Nothing
    /// takes the exclusive lock for such an object, so shared re-entry cannot be
    /// starved by a waiting writer.
    fn needs_exclusive(&self) -> bool {
        true
    }

    /// Dispatch for an object that synchronises itself
    /// ([`CfmlNative::needs_exclusive`] returning `false`).
    ///
    /// Only ever called for such an object, which is why the default is an
    /// error rather than a forward to `call_method`: silently succeeding here
    /// would mean an implementor had opted out of the lock without providing the
    /// lock-free entry point, and the engine would be calling `&mut self` logic
    /// through a shared reference.
    fn call_method_shared(&self, name: &str, _args: Vec<CfmlValue>) -> CfmlResult {
        Err(crate::vm::CfmlError::runtime(format!(
            "{} declares it does not need the exclusive dispatch lock but provides no \
             lock-free entry point (method [{}])",
            self.class_name(),
            name
        )))
    }
}

#[derive(Clone)]
pub enum CfmlValue {
    Null,
    Bool(bool),
    Int(i64),
    Double(f64),
    /// A CFML timespan (the value produced by `createTimeSpan`/`createTimespan`).
    /// Numerically it IS a `Double` — the count of fractional days (Lucee/ACF
    /// semantics: `createTimeSpan(1,0,0,0)` == 1.0), and it behaves exactly like
    /// `Double` in every arithmetic, comparison, coercion and stringification
    /// context. It is a distinct variant ONLY so the engine can answer the two
    /// type-introspection questions Lucee answers via its dedicated `TimeSpan`
    /// class: `x.getClass().getName()` (→ a name containing "timespan") and the
    /// `timespan` argument-type / `isValid("timespan", x)` check. Without a
    /// distinct type a timespan is indistinguishable from a plain number, which
    /// broke Preside's `AdHocTaskManagerService._isTimespan()` (a `getClass()`
    /// class-name sniff) and `timespan`-typed params. Treat it as `Double`
    /// everywhere except those introspection sites.
    TimeSpan(f64),
    /// A CFML date: an instant (see `crate::datetime`). Converts to its
    /// `{ts '…'}` string form wherever a string is wanted, as on Lucee, but
    /// keeps sub-second precision and reads its calendar fields in the request
    /// zone. Dates used to be `String`s, which lost milliseconds (GH #441).
    DateTime(crate::datetime::CfmlDate),
    /// CFML string value. Wrapped in `Arc<String>` (v0.87.0) so cloning a
    /// `CfmlValue::String` is an `Arc::clone` (refcount bump) instead of a
    /// heap allocation + copy. Mutating string ops (rare in CFML — strings
    /// are usually returned as new values from `uCase`/`trim`/...) should
    /// use `Arc::make_mut` for copy-on-write. The prerequisite for Option-γ
    /// tag-pointer polymorphic values.
    String(crate::cfmstr::CfmString),
    /// Reference-typed array (Lucee semantics): a shared, interior-mutable
    /// handle. Aliases see each other's mutations. See `CfmlArray`.
    Array(CfmlArray),
    /// Lucee-style query column proxy: behaves as Array for iteration/indexing/length,
    /// but stringifies to the query's current-row value (so `q.col & "x"` works) and
    /// reports `type_name()` as "Array" so `isArray()` is true. Produced by
    /// `query.colname` member-access on a Query. The first payload is the column's row
    /// values; the second is the 0-based row the proxy stands in for in scalar contexts
    /// — snapshotted from the query's cursor at access time, so it reflects the current
    /// row inside a `<cfloop query>`/`<cfoutput query>` (0 = first row, the default).
    QueryColumn(Arc<Vec<CfmlValue>>, usize),
    /// Reference-typed struct (Lucee semantics): a shared, interior-mutable
    /// handle. Aliases (and CFC instances sharing it) see each other's
    /// mutations. See `CfmlStruct`.
    Struct(CfmlStruct),
    Closure(Box<CfmlClosure>),
    Component(Box<CfmlComponent>),
    // `Arc`-handle (was `Box<CfmlFunction>`): a `CfmlFunction` carries a `name`
    // String, a `params` Vec<CfmlParam>, and a body — so a `Box` clone deep-copied
    // all of it plus a fresh allocation. Profiling stock Wheels (`/posts`, 100-row
    // ORM + view render) showed ~50% of request CPU was `CfmlFunction` clone+drop:
    // scopes are IndexMaps full of CFC-method `Function` values, and every scope
    // clone (per call / per CFC-method dispatch) deep-cloned every method. Sharing
    // the function behind an `Arc` makes a `CfmlValue::Function` clone a refcount
    // bump (no alloc, no copy) — the same handle pattern already used for String/
    // Array/Struct/Query. Still an 8 B pointer, so `CfmlValue` stays 32 B. Arc
    // deref-coerces, so field/method reads are unchanged; in-place field writes
    // (only `captured_scope`) go through `Arc::make_mut` (copy-on-write).
    Function(Arc<CfmlFunction>),
    /// Reference-typed query (Lucee/BoxLang semantics): a shared, interior-
    /// mutable handle. `b = a` aliases (a mutation through either is visible
    /// through both); `duplicate(a)` deep-copies. The `Arc` is the indirection,
    /// so no `Box` is needed. See `CfmlQuery`.
    Query(CfmlQuery),
    /// Binary data (Java `byte[]` on Lucee). A value type held in an `Arc`
    /// like `String`: reading or passing a binary variable is a refcount bump,
    /// and the rare in-place edit goes through `Arc::make_mut` (copy-on-write).
    /// It was a bare `Vec<u8>`, so every read COPIED the bytes — a ColdBox
    /// DiskStore cache hit copied its ~200 KB blob just to hand it to
    /// `objectLoad()`.
    Binary(Arc<Vec<u8>>),
    /// Instance of a Rust-backed class registered via
    /// `CfmlVirtualMachine::register_native_class`. Method dispatch goes
    /// through the `CfmlNative` trait.
    NativeObject(Arc<RwLock<dyn CfmlNative>>),
    /// Flyweight CFC instance: a thin per-instance value sharing its
    /// class-invariant bulk (methods + metadata) via an `Arc<ClassBlueprint>`,
    /// replacing the marker `Struct` representation.
    ///
    /// Gated on the `component-instance` feature, which has been **ON by
    /// default for native builds since v0.519.0** (`90cf11dd`) — the two flip
    /// blockers were an `Instance`↔`Instance` cycle-GC leak and a Wheels boot
    /// failure via the `variables.this` alias, both fixed in v0.517–518. The
    /// gate is kept so the wasm targets (which omit it) and a bisect can still
    /// build the marker representation; with the feature off this variant does
    /// not exist and no match arm changes.
    #[cfg(feature = "component-instance")]
    Instance(crate::component::InstanceRef),
}

thread_local! {
    /// Backing-Arc pointers of the containers currently being Debug-formatted.
    /// Reference-typed arrays/structs can alias and form cycles (e.g. a TestBox
    /// mock holds `this.mockBox`, whose generator holds the mock back); without
    /// this guard `{:?}` — used by writeDump and logging — recurses until the
    /// native stack overflows and aborts the whole process (uncatchable SIGABRT).
    static DEBUG_VISITED: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Set by `deep_copy_guarded` when it ran out of native stack and shared a
    /// subtree instead of copying it; read (and cleared) by `deep_copy_checked`.
    static DEEP_COPY_OVERFLOW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Hand-rolled Debug elides the Arc<_> wrapper on Array/Struct so log diffs
/// and test output remain byte-identical to the pre-Arc-flip representation.
impl fmt::Debug for CfmlValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CfmlValue::Null => f.write_str("Null"),
            CfmlValue::Bool(b) => f.debug_tuple("Bool").field(b).finish(),
            CfmlValue::Int(i) => f.debug_tuple("Int").field(i).finish(),
            CfmlValue::Double(d) => f.debug_tuple("Double").field(d).finish(),
            CfmlValue::TimeSpan(d) => f.debug_tuple("TimeSpan").field(d).finish(),
            CfmlValue::DateTime(d) => f.debug_tuple("DateTime").field(d).finish(),
            CfmlValue::String(s) => f.debug_tuple("String").field(s).finish(),
            CfmlValue::Array(a) => {
                let ptr = a.backing_ptr();
                if DEBUG_VISITED.with(|v| v.borrow().contains(&ptr)) {
                    return f.write_str("Array(<recursive>)");
                }
                DEBUG_VISITED.with(|v| v.borrow_mut().push(ptr));
                let r = f.debug_tuple("Array").field(&a.snapshot()).finish();
                DEBUG_VISITED.with(|v| { v.borrow_mut().pop(); });
                r
            }
            CfmlValue::QueryColumn(a, row) => f.debug_tuple("QueryColumn").field(&**a).field(row).finish(),
            CfmlValue::Struct(s) => {
                let ptr = s.backing_ptr();
                if DEBUG_VISITED.with(|v| v.borrow().contains(&ptr)) {
                    return f.write_str("Struct(<recursive>)");
                }
                DEBUG_VISITED.with(|v| v.borrow_mut().push(ptr));
                let r = f.debug_tuple("Struct").field(&s.snapshot()).finish();
                DEBUG_VISITED.with(|v| { v.borrow_mut().pop(); });
                r
            }
            CfmlValue::Closure(c) => f.debug_tuple("Closure").field(c).finish(),
            CfmlValue::Component(c) => f.debug_tuple("Component").field(c).finish(),
            CfmlValue::Function(fun) => f.debug_tuple("Function").field(fun).finish(),
            CfmlValue::Query(q) => f.debug_tuple("Query").field(q).finish(),
            CfmlValue::Binary(b) => f.debug_tuple("Binary").field(b).finish(),
            // `try_read`: `call_method` runs under the write lock, so a native
            // that formats itself (or a value holding it) would deadlock on a
            // blocking `read()` from the same thread.
            CfmlValue::NativeObject(obj) => match obj.try_read() {
                Ok(g) => f
                    .debug_tuple("NativeObject")
                    .field(&g.class_name().to_string())
                    .finish(),
                Err(std::sync::TryLockError::WouldBlock) => {
                    f.debug_tuple("NativeObject").field(&"<busy>").finish()
                }
                Err(std::sync::TryLockError::Poisoned(_)) => {
                    f.debug_tuple("NativeObject").field(&"<poisoned>").finish()
                }
            },
            #[cfg(feature = "component-instance")]
            CfmlValue::Instance(inst) => f.debug_tuple("Instance").field(inst).finish(),
        }
    }
}

/// The arguments scope is a hybrid array/struct carrying marker keys. It has its
/// own array-ish handling at each call site (`arrayLen(arguments)` counts the
/// bound args), so the generic struct→array view below must decline it rather
/// than re-view it — coercing it turned `serializeJSON(arguments)` into an error.
pub fn is_arguments_scope(s: &CfmlStruct) -> bool {
    s.contains_key("__arguments_scope")
}

/// Lucee's struct→array view at an array-BIF argument boundary (GH #429).
///
/// Since #429 an undefined root subscript-assigned with a numeric index
/// vivifies a STRUCT (`u[2]=1` → `{"2":1}`, Lucee parity) rather than an array,
/// so the array BIFs have to accept the container that idiom produces —
/// otherwise `for(i=1;i<=n;i++){ u[i]=…; } arrayLen(u)` answers nonsense and
/// `arrayAppend(u,x)` REPLACES the struct with a one-element array, losing every
/// element already in it.
///
/// Lucee wraps such a struct in `StructAsArray`, a POSITIONAL view over the keys
/// `"1".."n"` where n is the struct's size — NOT the keys sorted. That wrapper is
/// only coherent when the keys are exactly 1..n: given `{20:…,4:…,13:…}` Lucee's
/// `arrayToList` yields `,,` (three empty strings) and its `arrayFirst` throws
/// `key [1] doesn't exist`. We keep the positional rule, which is the part real
/// code depends on, and render a missing position as null rather than reproduce
/// the throw — deliberately not bug-for-bug; see docs/known-issues.md.
///
/// A struct with any non-numeric key is refused with Lucee's own wording, which
/// is a genuine cast error on both engines rather than a silent zero.
pub fn struct_as_positional_array(s: &CfmlStruct) -> Result<Vec<CfmlValue>, CfmlError> {
    debug_assert!(!is_arguments_scope(s), "callers skip the arguments scope");
    let keys = s.keys();
    for k in &keys {
        if k.parse::<i64>().is_err() {
            return Err(CfmlError::expression(format!(
                "can't cast struct to an array, key [{}] is not a number",
                k.to_uppercase()
            )));
        }
    }
    let n = keys.len();
    let mut out = Vec::with_capacity(n);
    for i in 1..=n {
        out.push(s.get(i.to_string().as_str()).unwrap_or(CfmlValue::Null));
    }
    Ok(out)
}

/// Append to a struct being used as an array (GH #429). The new key is
/// `max(existing numeric key) + 1`, floored at 1 — **not** `size + 1`.
///
/// Those coincide only for a dense 1..n struct, which is why size+1 passed every
/// dense test and then destroyed the sparse case that is the whole point of
/// #429: `u[2]=1` gives `{"2":1}`, size 1, so size+1 targeted key "2" and
/// OVERWROTE the element instead of appending. Measured on Lucee 7.1.0.204:
/// `{"2":1}`→`{"2":1,"3":5}`, `{"5":1}`→`{"5":1,"6":9}`,
/// `{"1":1,"5":2}`→`{…,"6":9}`, `{}`→`{"1":9}`, and a non-positive max
/// (`{"0":1}`, `{"-1":1}`) still appends at key 1.
pub fn struct_array_push(s: &CfmlStruct, value: CfmlValue) -> Result<(), CfmlError> {
    let next = struct_array_max_key(s)? + 1;
    s.insert(next.to_string().as_str(), value);
    Ok(())
}

/// The largest numeric key of a struct-as-array, floored at 0 (so an append
/// lands on key 1 for an empty struct, or one keyed only 0 / negative).
/// Validates the keys the same way the positional view does.
pub fn struct_array_max_key(s: &CfmlStruct) -> Result<i64, CfmlError> {
    let mut max = 0i64;
    for k in s.keys() {
        match k.parse::<i64>() {
            Ok(n) => max = max.max(n),
            Err(_) => {
                return Err(CfmlError::expression(format!(
                    "can't cast struct to an array, key [{}] is not a number",
                    k.to_uppercase()
                )))
            }
        }
    }
    Ok(max)
}

/// Insert at position 1 of a struct-as-array, shifting every existing numeric
/// key up by one — Lucee's `arrayPrepend` rule. `{"2":1}` becomes
/// `{"1":9,"3":1}` and `{"5":1}` becomes `{"1":9,"6":1}`; renumbering densely to
/// 1..n instead DROPPED the shifted value on a sparse struct.
pub fn struct_array_unshift(s: &CfmlStruct, value: CfmlValue) -> Result<(), CfmlError> {
    struct_array_max_key(s)?;
    let mut shifted: Vec<(i64, CfmlValue)> = Vec::with_capacity(s.len());
    for k in s.keys() {
        let n: i64 = k.parse().unwrap_or(0);
        if let Some(v) = s.get(k.as_str()) {
            shifted.push((n + 1, v));
        }
    }
    s.clear();
    s.insert("1", value);
    for (k, v) in shifted {
        s.insert(k.to_string().as_str(), v);
    }
    Ok(())
}

/// Remove one positional key from a struct-as-array, returning its value.
/// Lucee refuses a key that is not there — `can't remove key [1] from struct,
/// key does not exist` — rather than silently doing nothing, and does NOT
/// renumber what remains (`arrayShift({"1":10,"2":20})` leaves `{"2":20}`).
pub fn struct_array_remove_key(s: &CfmlStruct, key: i64) -> Result<CfmlValue, CfmlError> {
    struct_array_max_key(s)?;
    let k = key.to_string();
    match s.get(k.as_str()) {
        Some(v) => {
            s.remove(k.as_str());
            Ok(v)
        }
        None => Err(CfmlError::expression(format!(
            "can't remove key [{}] from struct, key does not exist",
            key
        ))),
    }
}

impl CfmlValue {
    pub fn type_name(&self) -> &'static str {
        match self {
            CfmlValue::Null => "Null",
            CfmlValue::Bool(_) => "Boolean",
            CfmlValue::Int(_) => "Integer",
            CfmlValue::Double(_) => "Double",
            // A timespan is numerically a Double; report it as such so any
            // type-name-based numeric handling treats it identically. Its
            // distinct identity is surfaced only via getClass()/the timespan
            // type-check, which match the variant directly.
            CfmlValue::TimeSpan(_) => "Double",
            CfmlValue::DateTime(_) => "Date",
            CfmlValue::String(_) => "String",
            CfmlValue::Array(_) => "Array",
            // Lucee@7: `isArray(q.col)` is false — QueryColumn is a string proxy
            // with bracket-indexing for rows, not an array. Distinct type_name
            // means isArray/isStruct/etc. all report false.
            CfmlValue::QueryColumn(..) => "QueryColumn",
            CfmlValue::Struct(_) => "Struct",
            CfmlValue::Closure(_) => "Closure",
            CfmlValue::Component(_) => "Component",
            CfmlValue::Function(_) => "Function",
            CfmlValue::Query(_) => "Query",
            CfmlValue::Binary(_) => "Binary",
            CfmlValue::NativeObject(_) => "NativeObject",
            // A flyweight instance IS a component; reports the same as the (dead)
            // Component variant it revives. NOTE: the *marker-struct* component
            // representation reports "Struct" (it is a Struct), so isStruct()/
            // getMetaData() sites that key on type_name may differ once the C.2.2
            // producer swaps Instance in — a behaviour-identity item to reconcile
            // during the producer step / measured in C.2.3.
            #[cfg(feature = "component-instance")]
            CfmlValue::Instance(_) => "Component",
        }
    }

    /// A value used as a CONDITION (`if`, `while`, `!`, `&&`, `?:`), with
    /// Lucee's rules: booleans, numbers, numeric strings and the boolean words
    /// (`yes`/`no`/`true`/`false`) convert; any other string, and any complex
    /// value, throws a catchable `expression` error. [`Self::is_true`] guesses
    /// instead (`"abc"` was true) and stays for the engine's own internal
    /// truthiness checks (GH #451 follow-up).
    pub fn to_condition(&self) -> Result<bool, CfmlError> {
        match self {
            CfmlValue::Bool(b) => Ok(*b),
            CfmlValue::Int(i) => Ok(*i != 0),
            CfmlValue::Double(d) | CfmlValue::TimeSpan(d) => Ok(*d != 0.0),
            CfmlValue::Null => Ok(false),
            // Lucee: "Can't cast Date [Fri, 02-Jan-2026 10:20:30 GMT] to boolean value".
            CfmlValue::DateTime(d) => Err(CfmlError::expression(format!(
                "Can't cast Date [{}] to boolean value",
                crate::datetime::http_string(d, true)
            ))),
            CfmlValue::String(s) => {
                let trimmed = s.trim();
                if trimmed.eq_ignore_ascii_case("true") || trimmed.eq_ignore_ascii_case("yes") {
                    return Ok(true);
                }
                if trimmed.eq_ignore_ascii_case("false") || trimmed.eq_ignore_ascii_case("no") {
                    return Ok(false);
                }
                match crate::numeric::numeric_string_value(trimmed) {
                    Some(n) if !trimmed.is_empty() => Ok(n != 0.0),
                    _ => Err(CfmlError::expression(format!(
                        "Can't cast String [{}] to a boolean",
                        s
                    ))),
                }
            }
            CfmlValue::QueryColumn(a, row) => a
                .get(*row)
                .or_else(|| a.first())
                .map(|v| v.to_condition())
                .unwrap_or(Ok(false)),
            other => Err(CfmlError::expression(format!(
                "can't cast Complex Object Type [{}] to a boolean value",
                match other {
                    CfmlValue::Array(_) => "Array",
                    CfmlValue::Query(_) => "Query",
                    CfmlValue::Binary(_) => "Binary",
                    CfmlValue::Function(_) | CfmlValue::Closure(_) => "Function",
                    CfmlValue::Component(_) | CfmlValue::NativeObject(_) => "Component",
                    #[cfg(feature = "component-instance")]
                    CfmlValue::Instance(_) => "Component",
                    _ => "Struct",
                }
            ))),
        }
    }

    pub fn is_true(&self) -> bool {
        match self {
            CfmlValue::Null => false,
            CfmlValue::Bool(b) => *b,
            CfmlValue::Int(i) => *i != 0,
            CfmlValue::Double(d) => *d != 0.0,
            CfmlValue::TimeSpan(d) => *d != 0.0,
            CfmlValue::DateTime(_) => true,
            CfmlValue::String(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    return false;
                }
                match trimmed.to_lowercase().as_str() {
                    "false" | "no" | "0" => false,
                    // A numeric string is its number: "0.0" is false.
                    _ => crate::numeric::numeric_string_value(trimmed).map_or(true, |n| n != 0.0),
                }
            }
            CfmlValue::Array(a) => !a.is_empty(),
            // (CfmlArray::is_empty locks briefly.)
            // QueryColumn truthiness: the current row's truthiness (Lucee proxies
            // to the query's cursor row; falls back to the first row).
            CfmlValue::QueryColumn(a, row) => {
                a.get(*row).or_else(|| a.first()).map(|v| v.is_true()).unwrap_or(false)
            }
            CfmlValue::Struct(s) => !s.is_empty(),
            CfmlValue::Closure(_) => true,
            CfmlValue::Component(_) => true,
            #[cfg(feature = "component-instance")]
            CfmlValue::Instance(_) => true,
            CfmlValue::Function(_) => true,
            CfmlValue::Query(q) => !q.is_empty(),
            CfmlValue::Binary(b) => !b.is_empty(),
            CfmlValue::NativeObject(_) => true,
        }
    }

    /// Borrowing counterpart of [`as_string`](Self::as_string) — perf plan §3.5.
    ///
    /// `as_string()` on a `CfmlValue::String` is `(**s).clone()`: one heap
    /// allocation plus a full memcpy of the contents, every call, at ~576 call
    /// sites. The overwhelming majority of those sites only ever *read* the
    /// result — as a map lookup key, a comparison operand, or something pushed
    /// straight into an output buffer — so the copy is pure waste.
    ///
    /// This returns `Cow::Borrowed` for the already-a-string case (zero
    /// allocation) and falls back to `Cow::Owned(self.as_string())` for
    /// everything else, so the produced text is byte-identical to `as_string()`
    /// for every variant. Use it anywhere a `&str` would do; keep `as_string()`
    /// where an owned `String` is genuinely needed.
    #[inline]
    pub fn as_str_cow(&self) -> std::borrow::Cow<'_, str> {
        match self {
            CfmlValue::String(s) => std::borrow::Cow::Borrowed(&**s),
            _ => std::borrow::Cow::Owned(self.as_string()),
        }
    }

    /// Consuming counterpart of [`as_string`](Self::as_string) — perf plan §3.5.
    ///
    /// When the receiver is a `String` whose `Arc` is uniquely owned (the common
    /// case for a value just popped off the operand stack), this MOVES the
    /// backing `String` out instead of copying it. A shared `Arc` still has to
    /// clone. Use at sites that need an owned `String` and already own the
    /// value — e.g. building a struct key from a popped stack operand.
    #[inline]
    pub fn into_string(self) -> String {
        match self {
            CfmlValue::String(s) => match s.try_unwrap() {
                Ok(owned) => owned,
                Err(shared) => (*shared).clone(),
            },
            other => other.as_string(),
        }
    }

    pub fn as_string(&self) -> String {
        let mut path: Vec<usize> = Vec::new();
        let mut memo: HashMap<usize, String> = HashMap::new();
        self.as_string_memo(&mut path, &mut memo).0
    }

    /// Lucee-parity strict string coercion for the contexts Lucee *rejects* for
    /// complex values — the `&` concat operator, output (`<cfoutput>#x#</cfoutput>`
    /// / `writeOutput`), and `toString()`. Lucee throws
    /// `Can't cast Complex Object Type [Struct] to String` (type `expression`)
    /// rather than dumping a `{k: v}` representation; RustCFML historically
    /// produced the dump, which — on a densely cross-linked object graph like
    /// WireBox's injector↔binder↔builder — expanded to an O(2^depth) string and
    /// hung the process (ColdBox boot). Matching Lucee both fixes that and
    /// surfaces the real coercion site to the CFML author.
    ///
    /// Scalars, dates, binary, XML, Java `NativeObject`s and `QueryColumn`
    /// proxies coerce normally (Lucee casts those); only the genuinely-complex
    /// types throw.
    pub fn to_string_strict(&self) -> Result<String, CfmlError> {
        match self {
            // A Java-object shim (`createObject("java", …)`) is represented
            // internally as a tagged struct, but Lucee coerces Java objects to
            // their `toString()` in string contexts (concat, output) rather than
            // throwing — e.g. `"" & java.util.UUID.randomUUID()` yields the UUID
            // string. Route those through the shim stringifier; only genuine
            // CFML structs throw.
            CfmlValue::Struct(s) if java_shim_string(s).is_some() => {
                Ok(java_shim_string(s).unwrap())
            }
            // An XML document/element coerces to its serialized markup (Lucee
            // parity), not a throw — GH #277. `isStruct` is true for XML, so this
            // must precede the generic Struct throw below.
            CfmlValue::Struct(s) if is_xml_backing(s) => Ok(xml_backing_to_markup(s)),
            CfmlValue::Struct(_) => Err(CfmlError::expression(
                "Can't cast Complex Object Type [Struct] to String".to_string(),
            )),
            CfmlValue::Array(_) => Err(CfmlError::expression(
                "Can't cast Complex Object Type [Array] to String".to_string(),
            )),
            CfmlValue::Query(_) => Err(CfmlError::expression(
                "Can't cast Complex Object Type [Query] to String".to_string(),
            )),
            CfmlValue::Component(c) => Err(CfmlError::expression(format!(
                "Can't cast Component [{}] to String",
                c.name
            ))),
            CfmlValue::Function(f) => Err(CfmlError::expression(format!(
                "Can't cast Object type [user defined function ({})] to a value of type [string]",
                f.name
            ))),
            CfmlValue::Closure(_) => Err(CfmlError::expression(
                "Can't cast Object type [user defined function (closure)] to a value of type [string]"
                    .to_string(),
            )),
            // Flyweight component instance: like a marker Struct component, it must
            // THROW in a strict string context (Lucee parity) — not silently return
            // the "<Component>" anti-hang token (which `as_string` yields).
            #[cfg(feature = "component-instance")]
            CfmlValue::Instance(inst) => Err(CfmlError::expression(format!(
                "Can't cast Component [{}] to String",
                inst.read().class.name
            ))),
            _ => Ok(self.as_string()),
        }
    }

    /// Content-deterministic stringification: identical to `as_string` except a
    /// `Struct`'s keys are emitted in case-insensitive sorted order rather than
    /// insertion order, recursively.
    ///
    /// Lucee/ACF back a plain `{}` struct with a Java `HashMap`, so its
    /// `toString()` is hash-bucket order — neither insertion nor alphabetical,
    /// but DETERMINISTIC FOR A GIVEN CONTENT (the same keys always stringify the
    /// same way regardless of how the struct was built). RustCFML's `IndexMap`
    /// is insertion-ordered, so two structs with identical content but different
    /// build order stringify differently. That bites any code that hashes a
    /// stringified struct as an identity key — notably TestBox/MockBox's
    /// `normalizeArguments()`, which `$args( {...} )` then matches against the
    /// struct the system-under-test builds (e.g. Preside's
    /// `AdHocTaskManagerService.createTask` lists `next_attempt_date` /
    /// `retry_interval` in a different order than the spec's `$args` literal).
    /// On RustCFML the hashes diverged, the mock fell through to a null result,
    /// and `var x = mock(...)` deleted `x` → "Variable X undefined". Sorting the
    /// keys makes our `toString()` content-deterministic like Lucee's, so the
    /// setup and call hashes match. See docs/known-issues.md §15.
    /// The arguments scope's internal bookkeeping keys. They back positional
    /// `arguments[i]` access and the scope sentinel. Every CFML-visible view of
    /// a struct already hides them — `structKeyList`, `structCount`,
    /// `serializeJson`, a `collection` loop — and a STRINGIFICATION must too:
    /// ColdBox's WireBox Builder puts a captured arguments scope straight into
    /// its DSLDependencyNotFoundException message, so the leak surfaced
    /// verbatim in a user-facing Preside error as
    /// `{__arguments_params: [...], __arguments_scope: true, ...}`.
    #[inline]
    fn is_internal_arguments_key(k: &str) -> bool {
        k == "__arguments_scope" || k == "__arguments_params"
    }

    pub fn to_string_sorted(&self) -> String {
        let mut path: Vec<usize> = Vec::new();
        let mut memo: HashMap<usize, String> = HashMap::new();
        self.to_string_sorted_memo(&mut path, &mut memo).0
    }

    /// Sorted-key counterpart of [`as_string_memo`]. Same memoization contract:
    /// `path` guards cycles on the current chain, `memo` caches the rendered
    /// string of every *clean* (cycle-free) container so a shared sub-graph is
    /// rendered once, not once per path to it.
    fn to_string_sorted_memo(
        &self,
        path: &mut Vec<usize>,
        memo: &mut HashMap<usize, String>,
    ) -> (String, bool) {
        match self {
            CfmlValue::Array(a) => {
                let ptr = a.backing_ptr();
                if path.contains(&ptr) {
                    return ("[...]".to_string(), false);
                }
                // Depth cut-off, like a cycle: past the native stack's headroom
                // the rest of the nesting is elided instead of aborting the process.
                if !crate::stack_guard::has_headroom(crate::stack_guard::WALK_RED_ZONE) {
                    return ("[...]".to_string(), false);
                }
                if let Some(cached) = memo.get(&ptr) {
                    return (cached.clone(), true);
                }
                path.push(ptr);
                let mut clean = true;
                let items: Vec<String> = a
                    .snapshot()
                    .iter()
                    .map(|v| {
                        let (s, c) = v.to_string_sorted_memo(path, memo);
                        clean &= c;
                        s
                    })
                    .collect();
                path.pop();
                let out = format!("[{}]", items.join(", "));
                if clean {
                    memo.insert(ptr, out.clone());
                }
                (out, clean)
            }
            CfmlValue::Struct(s) => {
                if let Some(js) = java_shim_string(s) {
                    return (js, true);
                }
                // A CFC instance's backing struct renders as a bounded token,
                // exactly like a `CfmlValue::Component`, rather than deep-dumping
                // its `__variables` graph (cyclic + shared → O(2^depth) bytes).
                if is_component_backing(s) {
                    return ("<Component>".to_string(), true);
                }
                // An XML document/element renders as its serialized markup
                // (Lucee parity, GH #277) — deterministic, so writeDump / `#xml#`
                // / mock-arg hashing stay consistent with `toString`.
                if is_xml_backing(s) {
                    return (xml_backing_to_markup(s), true);
                }
                let ptr = s.backing_ptr();
                if path.contains(&ptr) {
                    return ("{...}".to_string(), false);
                }
                // Depth cut-off, like a cycle: past the native stack's headroom
                // the rest of the nesting is elided instead of aborting the process.
                if !crate::stack_guard::has_headroom(crate::stack_guard::WALK_RED_ZONE) {
                    return ("{...}".to_string(), false);
                }
                if let Some(cached) = memo.get(&ptr) {
                    return (cached.clone(), true);
                }
                path.push(ptr);
                let mut entries: Vec<(String, CfmlValue)> = s
                    .iter()
                    .filter(|(k, _)| !Self::is_internal_arguments_key(k.as_str()))
                    .map(|(k, v)| (k.as_str().to_string(), v))
                    .collect();
                entries.sort_by(|a, b| {
                    a.0.to_lowercase().cmp(&b.0.to_lowercase()).then_with(|| a.0.cmp(&b.0))
                });
                let mut clean = true;
                let items: Vec<String> = entries
                    .iter()
                    .map(|(k, v)| {
                        let (s, c) = v.to_string_sorted_memo(path, memo);
                        clean &= c;
                        format!("{}: {}", k, s)
                    })
                    .collect();
                path.pop();
                let out = format!("{{{}}}", items.join(", "));
                if clean {
                    memo.insert(ptr, out.clone());
                }
                (out, clean)
            }
            // Everything else stringifies identically to as_string.
            _ => self.as_string_memo(path, memo),
        }
    }

    /// Cycle- *and* sharing-guarded stringification. Structs/arrays are reference
    /// types, so an object graph can contain both cycles (WireBox's injector ↔
    /// binder ↔ builder) and *shared* sub-graphs reachable by many paths (a
    /// densely cross-linked config/metadata tree). The old per-path `visited`
    /// guard stopped cycles from overflowing the stack, but a shared child was
    /// still re-rendered once per path to it — O(2^depth) time and intermediate
    /// string allocation. On ColdBox boot that hung the process at ~14 GB RSS.
    ///
    /// Two-part guard:
    /// - `path` is the set of container pointers on the *current* recursion
    ///   chain; revisiting one is a genuine cycle → emit `{...}`/`[...]`.
    /// - `memo` caches the finished string of every container whose whole
    ///   sub-graph rendered *without* hitting a cycle placeholder ("clean"). A
    ///   shared clean sub-graph is then rendered once and reused, collapsing the
    ///   exponential blow-up to O(nodes). The output is byte-identical to the old
    ///   full re-rendering — only faster.
    ///
    /// A node is memoized only when clean, because a string that embedded a
    /// `{...}` placeholder is context-dependent (the placeholder fired only
    /// because an ancestor was mid-render) and must not be reused on another path.
    /// Returns `(rendered, clean)`.
    fn as_string_memo(
        &self,
        path: &mut Vec<usize>,
        memo: &mut HashMap<usize, String>,
    ) -> (String, bool) {
        match self {
            CfmlValue::Null => (String::new(), true),
            CfmlValue::Bool(b) => (b.to_string(), true),
            CfmlValue::Int(i) => (i.to_string(), true),
            CfmlValue::Double(d) => (format_double(*d), true),
            // Stringifies exactly like its fractional-day Double value, so string
            // concatenation and number-via-string coercion are unchanged.
            CfmlValue::TimeSpan(d) => (format_double(*d), true),
            CfmlValue::DateTime(d) => (d.to_cfml_string(), true),
            CfmlValue::String(s) => ((**s).clone(), true),
            CfmlValue::Array(a) => {
                let ptr = a.backing_ptr();
                if path.contains(&ptr) {
                    return ("[...]".to_string(), false);
                }
                // Depth cut-off, like a cycle: past the native stack's headroom
                // the rest of the nesting is elided instead of aborting the process.
                if !crate::stack_guard::has_headroom(crate::stack_guard::WALK_RED_ZONE) {
                    return ("[...]".to_string(), false);
                }
                if let Some(cached) = memo.get(&ptr) {
                    return (cached.clone(), true);
                }
                path.push(ptr);
                let mut clean = true;
                let items: Vec<String> = a
                    .snapshot()
                    .iter()
                    .map(|v| {
                        let (s, c) = v.as_string_memo(path, memo);
                        clean &= c;
                        s
                    })
                    .collect();
                path.pop();
                let out = format!("[{}]", items.join(", "));
                if clean {
                    memo.insert(ptr, out.clone());
                }
                (out, clean)
            }
            // QueryColumn stringifies to the current-row value, matching Lucee's
            // proxy behavior so `q.col & "x"` concatenates the query's cursor row
            // (falls back to the first row).
            CfmlValue::QueryColumn(a, row) => (
                a.get(*row).or_else(|| a.first()).map(|v| v.as_string()).unwrap_or_default(),
                true,
            ),
            CfmlValue::Struct(s) => {
                // A java.util.Locale shim stringifies to its Java-style id
                // (`en`, `en_US`) — matching Locale.toString() — so cbi18n's
                // `arrayToList( Locale.getAvailableLocales() )` yields the ids
                // it validates against (rather than a struct dump).
                if let Some(js) = java_shim_string(s) {
                    return (js, true);
                }
                // A CFC instance's backing struct renders as a bounded token,
                // exactly like a `CfmlValue::Component`, rather than deep-dumping
                // its `__variables` graph (cyclic + shared → O(2^depth) bytes).
                if is_component_backing(s) {
                    return ("<Component>".to_string(), true);
                }
                // An XML document/element renders as its serialized markup
                // (Lucee parity, GH #277) — deterministic, so writeDump / `#xml#`
                // / mock-arg hashing stay consistent with `toString`.
                if is_xml_backing(s) {
                    return (xml_backing_to_markup(s), true);
                }
                let ptr = s.backing_ptr();
                if path.contains(&ptr) {
                    return ("{...}".to_string(), false);
                }
                // Depth cut-off, like a cycle: past the native stack's headroom
                // the rest of the nesting is elided instead of aborting the process.
                if !crate::stack_guard::has_headroom(crate::stack_guard::WALK_RED_ZONE) {
                    return ("{...}".to_string(), false);
                }
                if let Some(cached) = memo.get(&ptr) {
                    return (cached.clone(), true);
                }
                path.push(ptr);
                let mut clean = true;
                // Take the entries as a flat `Vec` of handle clones rather than
                // `iter()`, which is `snapshot()` — a clone of the whole backing
                // `IndexMap`, hashbrown table and all, so every stringification
                // of a struct paid a full rehash. `Key` and `CfmlValue` are both
                // refcount bumps, so this copies pointers, not contents.
                //
                // The recursion below deliberately runs OUTSIDE the read lock:
                // `with_map`'s contract forbids calling anything that could touch
                // the same struct while its lock is held, and a nested value can
                // reach back to this one. The `path` guard above catches those
                // cycles, but holding the lock across the walk would turn any
                // case it did not catch into a deadlock rather than a "{...}".
                let entries: Vec<(Key, CfmlValue)> = s.with_map(|m| {
                    m.iter()
                        .filter(|(k, _)| !Self::is_internal_arguments_key(k.as_str()))
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect()
                });
                let items: Vec<String> = entries
                    .into_iter()
                    .map(|(k, v)| {
                        let (sv, c) = v.as_string_memo(path, memo);
                        clean &= c;
                        format!("{}: {}", k, sv)
                    })
                    .collect();
                path.pop();
                let out = format!("{{{}}}", items.join(", "));
                if clean {
                    memo.insert(ptr, out.clone());
                }
                (out, clean)
            }
            CfmlValue::Closure(_) => ("<Closure>".to_string(), true),
            CfmlValue::Component(_) => ("<Component>".to_string(), true),
            CfmlValue::Function(f) => (f.name.clone(), true),
            CfmlValue::Query(_) => ("<Query>".to_string(), true),
            CfmlValue::Binary(_) => ("<Binary>".to_string(), true),
            // `try_read` for the same reason as `Debug`: this can run while the
            // object's own method holds its write lock.
            CfmlValue::NativeObject(obj) => match obj.try_read() {
                Ok(g) => (format!("<NativeObject:{}>", g.class_name()), true),
                Err(std::sync::TryLockError::WouldBlock) => ("<NativeObject>".to_string(), true),
                Err(std::sync::TryLockError::Poisoned(_)) => {
                    ("<NativeObject:poisoned>".to_string(), true)
                }
            },
            // Same bounded token as a marker-struct component (which returns
            // "<Component>" via the is_component_backing branch above) — never a
            // deep dump of the instance graph.
            #[cfg(feature = "component-instance")]
            CfmlValue::Instance(_) => ("<Component>".to_string(), true),
        }
    }

    /// For a `QueryColumn` proxy, the scalar value it stands in for — its first
    /// row (Lucee treats `q.col` as a proxy that behaves like the first row in
    /// scalar contexts: numeric coercion, comparison). For anything else,
    /// returns `self` unchanged.
    ///
    /// A NULL first cell (or an empty column) resolves to the empty string,
    /// not `Null`: with full-null support off — the engine default — Lucee/ACF
    /// read a NULL query cell as `""`, so `q.col EQ ""`, `isSimpleValue(q.col)`,
    /// and `Len(q.col)` all behave as for an empty string. (Without this, an
    /// aggregate over zero matching rows — `SELECT MAX(x) … WHERE id=0`, one
    /// row, NULL cell — compared `!=` to `""` and reported as non-simple.)
    pub fn query_column_scalar(&self) -> &CfmlValue {
        static EMPTY: std::sync::LazyLock<CfmlValue> =
            std::sync::LazyLock::new(|| CfmlValue::string(String::new()));
        match self {
            CfmlValue::QueryColumn(a, row) => match a.get(*row).or_else(|| a.first()) {
                Some(CfmlValue::Null) | None => &*EMPTY,
                Some(v) => v,
            },
            _ => self,
        }
    }

    pub fn get(&self, key: &str) -> Option<CfmlValue> {
        match self {
            CfmlValue::Struct(s) => s.get(key),
            CfmlValue::Array(a) => key.parse::<usize>().ok().and_then(|idx| a.get(idx)),
            CfmlValue::QueryColumn(a, _) => {
                if let Ok(idx) = key.parse::<usize>() {
                    a.get(idx).cloned()
                } else {
                    None
                }
            }
            // Flyweight component: resolve a member (data then method, table-aware)
            // so generic navigation (`deep_set`/`path_leaf_exists` walking through a
            // component held inside a plain struct/array, e.g. `s.comp.inner`) sees
            // it instead of the `_ => None` dead-end. `get_ci` routes here too.
            #[cfg(feature = "component-instance")]
            CfmlValue::Instance(inst) => inst.read().get_member(key),
            _ => None,
        }
    }

    /// Case-insensitive struct-key lookup (CFML keys are case-insensitive).
    /// Mirrors `get` but resolves struct members regardless of casing — e.g.
    /// `this.MockBox` reaching a stored `mockbox`. Arrays/query columns are
    /// numeric-indexed, so casing does not apply; they defer to `get`.
    pub fn get_ci(&self, key: &str) -> Option<CfmlValue> {
        match self {
            CfmlValue::Struct(s) => s.get_ci(key),
            other => other.get(key),
        }
    }

    pub fn set(&mut self, key: String, value: CfmlValue) {
        match self {
            CfmlValue::Struct(s) => {
                s.insert(key, value);
            }
            CfmlValue::Array(a) => {
                if let Ok(idx) = key.parse::<usize>() {
                    // Interior mutability: no `&mut`/make_mut needed; the shared
                    // backing is updated so aliases observe the write.
                    a.set(idx, value);
                }
            }
            CfmlValue::Query(q) => {
                // Dot-form column write-back `q.col = arrayOrColumn` (the outer
                // step of `q.col[row] = v`). Replace the column in place on the
                // shared query so all aliases observe it.
                let new_values: Vec<CfmlValue> = match value {
                    CfmlValue::QueryColumn(a, _) => a.as_ref().clone(),
                    CfmlValue::Array(a) => a.snapshot(),
                    other => vec![other],
                };
                q.set_column(&key, new_values);
            }
            // Flyweight component: write a public member in place (shared Arc), so a
            // generic `deep_set` through a component node persists instead of no-oping.
            #[cfg(feature = "component-instance")]
            CfmlValue::Instance(inst) => {
                inst.read().set_public_member(key, value);
            }
            _ => {}
        }
    }

    /// Construct a `CfmlValue::String` from anything `Into<String>`. Wraps
    /// the owned `String` in an `Arc` so cloning a `CfmlValue::String` is a
    /// refcount bump instead of a heap allocation. Use this helper at every
    /// new construction site; pattern matches stay unchanged thanks to
    /// `Arc`'s `Deref<Target = String>`.
    #[inline]
    pub fn string(s: impl Into<String>) -> Self {
        CfmlValue::String(crate::cfmstr::CfmString::new(s.into()))
    }

    /// A string whose encoding class is already known (see `cfmstr`). The
    /// claim must be provable; debug builds re-scan and assert.
    #[inline]
    pub fn string_with_enc(s: String, enc: crate::cfmstr::Enc) -> Self {
        CfmlValue::String(crate::cfmstr::CfmString::with_enc(s, enc))
    }

    /// A string scanned now (ingress paths: an `is_ascii` fast path sets the class).
    #[inline]
    pub fn string_scanned(s: String) -> Self {
        CfmlValue::String(crate::cfmstr::CfmString::scanned(s))
    }

    /// The string's shared handle, when this is a string.
    #[inline]
    pub fn as_cfm_str(&self) -> Option<&crate::cfmstr::CfmString> {
        match self {
            CfmlValue::String(s) => Some(s),
            _ => None,
        }
    }

    /// Construct a `CfmlValue::Binary` from owned bytes.
    #[inline]
    pub fn binary(bytes: Vec<u8>) -> Self {
        CfmlValue::Binary(Arc::new(bytes))
    }

    /// Construct a `CfmlValue::Array` from an owned `Vec`, wrapping in the
    /// shared Arc layer. `#[inline]` because this is called from every
    /// Array-producing builtin across crate boundaries.
    #[inline]
    pub fn array(v: Vec<CfmlValue>) -> Self {
        CfmlValue::Array(CfmlArray::new(v))
    }

    /// Construct a `CfmlValue::Struct` from an owned `IndexMap`, wrapping in
    /// the shared Arc layer. Named `strukt` because `struct` is a keyword.
    #[inline]
    #[cfg_attr(feature = "alloc-sizing", track_caller)]
    pub fn strukt(m: ValueMap) -> Self {
        CfmlValue::Struct(CfmlStruct::new(m))
    }

    /// `strukt` variant for a scope CFML code may read but not write — the `cgi`
    /// scope (GitHub #372). See [`StructInner::read_only`] for why the mark sits
    /// on the struct rather than on the name it is published under.
    #[inline]
    pub fn read_only_strukt(m: ValueMap) -> Self {
        let s = CfmlStruct::new(m);
        s.mark_read_only();
        CfmlValue::Struct(s)
    }

    /// `strukt` variant that skips the cycle-GC allocation log — see
    /// [`CfmlStruct::new_untracked`] for the strict soundness contract. Use ONLY
    /// for a struct provably confined to its creating call frame.
    #[inline]
    #[cfg_attr(feature = "alloc-sizing", track_caller)]
    pub fn strukt_untracked(m: ValueMap) -> Self {
        CfmlValue::Struct(CfmlStruct::new_untracked(m))
    }

    /// GH #340 — a binary viewed as an array.
    ///
    /// On Lucee a `Binary` IS a Java `byte[]`, so the array BIFs operate on it
    /// directly and its elements are **signed** bytes (`0xFF` reads back as
    /// `-1`, not `255`). This is the same shape `String.getBytes()` already
    /// returns here (GH #271, `java_shims::bytes_to_signed_array`).
    ///
    /// Returns the equivalent `CfmlValue::Array`, or `None` when `self` is not
    /// `Binary` — so a caller can write `v.binary_as_byte_array().unwrap_or(v)`
    /// and leave every other type untouched.
    ///
    /// This is a fresh COPY, not a view: mutating the result does not write
    /// back into the binary. Lucee's in-place `b[1] = 99` element write is
    /// therefore still a divergence (see `docs/known-issues.md`).
    pub fn binary_as_byte_array(&self) -> Option<CfmlValue> {
        match self {
            CfmlValue::Binary(b) => Some(CfmlValue::array(
                b.iter().map(|byte| CfmlValue::Int(*byte as i8 as i64)).collect(),
            )),
            _ => None,
        }
    }

    /// Borrow the shared array handle (no copy). Mutating through it is visible
    /// to all aliases. Returns `None` for non-arrays (QueryColumn excluded).
    pub fn as_cfml_array(&self) -> Option<&CfmlArray> {
        match self {
            CfmlValue::Array(a) => Some(a),
            _ => None,
        }
    }

    /// A point-in-time copy of the array's elements. Returns `None` for
    /// non-arrays. (A snapshot, not a borrow — the backing is behind a lock.)
    pub fn as_array(&self) -> Option<Vec<CfmlValue>> {
        match self {
            CfmlValue::Array(a) => Some(a.snapshot()),
            _ => None,
        }
    }

    /// Like `as_array` but also returns the row view when called on a
    /// `QueryColumn`. Use for narrow opt-in cases (e.g. `valueList(q.col)`
    /// which canonically iterates rows on Lucee). Most array consumers
    /// should stay on `as_array` so that `arrayLen(q.col)` etc. cleanly
    /// reject the value, matching Lucee@7.
    pub fn as_array_or_query_column(&self) -> Option<Vec<CfmlValue>> {
        match self {
            CfmlValue::Array(a) => Some(a.snapshot()),
            CfmlValue::QueryColumn(a, _) => Some((**a).clone()),
            _ => None,
        }
    }

    /// Borrow the shared struct handle (no copy). Mutating through it is visible
    /// to all aliases. Returns `None` for non-structs.
    /// `Err` when this value is a struct the engine marked read-only — the `cgi`
    /// scope (GitHub #372). `Ok` for everything else, so a mutation entry point
    /// can guard itself with one `?` regardless of what it was handed.
    ///
    /// The message deliberately matches Lucee's wording, because CFML code that
    /// cares about this branch has to match on the message: Lucee raises a plain
    /// expression exception with no distinguishing type. `key` is passed through
    /// verbatim — Lucee echoes a string-literal key as written (`cgi["b"]` →
    /// `[b]`) and an identifier key upper-cased (`cgi.b` → `[B]`), because its
    /// compiler upper-cases member names, so the CASING IS THE CALLER'S JOB.
    /// Cheap precondition for [`Self::check_struct_writable`]: is this a struct
    /// marked read-only?
    ///
    /// The check itself needs the key only to NAME it in the error, so every
    /// caller used to materialise the key string (`index.as_string()`,
    /// `name.to_uppercase()`) on every write to produce a message that is
    /// almost never emitted — one malloc, one copy and one free per struct
    /// write. Guard the call with this and build the string only when it is
    /// actually about to be reported.
    #[inline]
    pub fn is_read_only_struct(&self) -> bool {
        matches!(self, CfmlValue::Struct(s) if s.is_read_only())
    }

    pub fn check_struct_writable(&self, key: &str) -> Result<(), crate::vm::CfmlError> {
        match self {
            CfmlValue::Struct(s) if s.is_read_only() => Err(crate::vm::CfmlError::expression(
                format!("can't set key [{}] to struct, struct is readonly", key),
            )),
            _ => Ok(()),
        }
    }

    /// `Err` when this value is a read-only struct being emptied wholesale
    /// (`structClear`), which Lucee words differently from a keyed write.
    pub fn check_struct_clearable(&self) -> Result<(), crate::vm::CfmlError> {
        match self {
            CfmlValue::Struct(s) if s.is_read_only() => Err(crate::vm::CfmlError::expression(
                "can't clear struct, struct is readonly".to_string(),
            )),
            _ => Ok(()),
        }
    }

    pub fn as_cfml_struct(&self) -> Option<&CfmlStruct> {
        match self {
            CfmlValue::Struct(s) => Some(s),
            _ => None,
        }
    }

    /// A point-in-time copy of the struct's entries. Returns `None` for
    /// non-structs. (A snapshot, not a borrow — the backing is behind a lock.)
    pub fn as_struct(&self) -> Option<ValueMap> {
        match self {
            CfmlValue::Struct(s) => Some(s.snapshot()),
            _ => None,
        }
    }

    /// Approximate heap bytes owned by this value, DIAGNOSTICS ONLY: strings by
    /// length, containers by entry count plus recursion, each shared backing
    /// store (`Arc` identity) counted once via `seen`. Ignores function bodies
    /// and bytecode (those are counted with the bytecode cache). Used by the
    /// `RUSTCFML_CACHE_CENSUS` report to answer "which scope / cache holds the
    /// heap" — a question a sampling heap profiler (allocation sites) cannot.
    pub fn approx_heap_bytes(&self, seen: &mut HashSet<usize>) -> usize {
        use crate::container_size::{ARRAY_BASE, STRUCT_BASE, STRUCT_ENTRY};
        // Query and component-instance handles are sized as a bare container.
        const HANDLE: usize = ARRAY_BASE;
        match self {
            CfmlValue::String(s) => {
                let p = s.identity_ptr() as *const () as usize;
                if seen.insert(p) { 24 + s.len() } else { 0 }
            }
            CfmlValue::Array(a) => {
                if !seen.insert(a.backing_ptr()) { return 0; }
                a.with_read(|v| {
                    crate::container_size::array_bytes(v.len()) as usize
                        + v.iter().map(|x| x.approx_heap_bytes(seen)).sum::<usize>()
                })
            }
            CfmlValue::QueryColumn(col, _) => {
                let p = Arc::as_ptr(col) as *const () as usize;
                if !seen.insert(p) { return 0; }
                col.len() * 24 + col.iter().map(|x| x.approx_heap_bytes(seen)).sum::<usize>()
            }
            CfmlValue::Struct(st) => {
                if !seen.insert(st.backing_ptr()) { return 0; }
                st.with_read(|m| {
                    STRUCT_BASE + m.len() * STRUCT_ENTRY
                        + m.iter().map(|(k, v)| k.as_str().len() + v.approx_heap_bytes(seen)).sum::<usize>()
                })
            }
            CfmlValue::Query(q) => {
                if !seen.insert(q.backing_ptr()) { return 0; }
                q.with_read(|d| {
                    HANDLE + d.columns.iter().map(|c| c.len() + 24).sum::<usize>()
                        + d.data.iter().map(|col| col.len() * 24 + col.iter().map(|x| x.approx_heap_bytes(seen)).sum::<usize>()).sum::<usize>()
                })
            }
            CfmlValue::Closure(c) => {
                c.captured_vars.iter().map(|(k, v)| k.as_str().len() + 40 + v.approx_heap_bytes(seen)).sum::<usize>()
            }
            CfmlValue::Component(c) => {
                c.properties.iter().map(|(k, v)| k.as_str().len() + 40 + v.approx_heap_bytes(seen)).sum::<usize>()
            }
            CfmlValue::Function(f) => {
                let p = Arc::as_ptr(f) as *const () as usize;
                if !seen.insert(p) { return 0; }
                let mut n = 96 + f.name.len() + f.params.len() * 64;
                if let Some(sc) = &f.captured_scope {
                    let sp = Arc::as_ptr(sc) as *const () as usize;
                    if seen.insert(sp) {
                        if let Ok(g) = sc.read() {
                            n += g.iter().map(|(k, v)| k.as_str().len() + 40 + v.approx_heap_bytes(seen)).sum::<usize>();
                        }
                    }
                }
                n
            }
            CfmlValue::Binary(b) => 24 + b.len(),
            #[cfg(feature = "component-instance")]
            CfmlValue::Instance(inst) => {
                let p = Arc::as_ptr(inst) as *const () as usize;
                if !seen.insert(p) { return 0; }
                let Some(g) = inst.try_read() else { return HANDLE };
                let (pub_m, priv_m) = (g.public_map_handle(), g.private_map_handle());
                drop(g);
                HANDLE + CfmlValue::Struct(pub_m).approx_heap_bytes(seen) + CfmlValue::Struct(priv_m).approx_heap_bytes(seen)
            }
            _ => 0,
        }
    }

    /// Recursively copy a value, breaking all shared references. Arrays and
    /// structs get fresh backing stores with deep-copied elements, so the
    /// result is fully independent of the source (this is what `duplicate()`
    /// must do now that arrays/structs are reference-typed — a plain `clone()`
    /// only shares the handle). Scalars/immutable variants fall back to
    /// `clone()`. Internal aliasing is PRESERVED: a struct/array/query reachable
    /// from more than one place in the source graph (a DAG, or a cycle where it
    /// is reachable from itself) maps to a single shared copy in the result —
    /// matching Lucee's `duplicate()`, which keeps shared references shared and
    /// terminates on circular references. The `seen` map records, per source
    /// backing-store pointer, the new copy already created for it; revisiting a
    /// pointer returns that same copy rather than splitting it into an
    /// independent duplicate. (This is also what makes component instantiation
    /// correct: a single object stored in both `this.x` and `variables.x` stays
    /// one shared reference after the instance template is deep-copied.)
    pub fn deep_copy(&self) -> CfmlValue {
        let mut seen: HashMap<usize, CfmlValue> = HashMap::new();
        // `duplicate()` clones everything, including nested components (Lucee's
        // deep `duplicate()` recurses into a struct's nested CFCs).
        self.deep_copy_guarded(&mut seen)
    }

    /// `deep_copy` for the user-facing `duplicate()`: a value nested too deep
    /// for the native stack to walk is a CFML error, not an abort (a 100k-deep
    /// array of arrays overflowed the stack here) and not a silently shared
    /// subtree. Internal callers (component instantiation, MCP handles) copy
    /// engine-built values of bounded depth and keep the plain `deep_copy`.
    pub fn deep_copy_checked(&self) -> Result<CfmlValue, crate::vm::CfmlError> {
        let mut seen: HashMap<usize, CfmlValue> = HashMap::new();
        DEEP_COPY_OVERFLOW.with(|f| f.set(false));
        let out = self.deep_copy_guarded(&mut seen);
        if DEEP_COPY_OVERFLOW.with(|f| f.replace(false)) {
            return Err(crate::vm::CfmlError::runtime(
                "duplicate: value nesting too deep — the native stack cannot hold a copy of it".to_string(),
            ));
        }
        Ok(out)
    }

    /// One-level copy — what `duplicate(value, false)` does on Lucee.
    ///
    /// Only the TOP-LEVEL container is copied; every value inside it is shared
    /// by reference. Verified against Lucee 7.0.4.34: `duplicate(s, false)` on
    /// `s = { n: { v: 1 } }` yields a struct whose own keys are independent
    /// (adding/overwriting a key on the copy does not touch `s`) but whose `n`
    /// is the SAME struct, so `d.n.v = 99` is visible through `s.n.v`. The same
    /// rule holds for an array root (`d[1] = x` independent, `d[1][1] = x`
    /// shared), a query root (copied), and a component root (copied) — while a
    /// query or component nested INSIDE the root is shared.
    ///
    /// Unlike `deep_copy` this needs no `seen` map: it never recurses, so a
    /// cyclic graph terminates trivially.
    pub fn shallow_copy(&self) -> CfmlValue {
        match self {
            CfmlValue::Array(a) => {
                let dest = CfmlArray::empty();
                let items = a.snapshot();
                dest.with_write(|w| *w = items);
                CfmlValue::Array(dest)
            }
            CfmlValue::Struct(s) => {
                let dest = CfmlStruct::empty();
                let entries: ValueMap = s.iter().collect();
                dest.with_write(|w| *w = entries);
                // Same flyweight caveat as `deep_copy`: `iter()` yields only the
                // per-instance data, so re-attach the Arc-shared method table or
                // a duplicated component loses its methods.
                if let Some(t) = s.method_table() {
                    dest.set_method_table(t);
                }
                CfmlValue::Struct(dest)
            }
            // Fresh backing store, but the per-column `Arc<Vec<_>>`s are shared:
            // they are copy-on-write, so a `querySetCell` through either handle
            // forks just that column and leaves the other untouched. That is
            // exactly Lucee's observable behaviour for a query root.
            CfmlValue::Query(q) => {
                let (columns, data, sql) =
                    q.with_read(|d| (d.columns.clone(), d.data.clone(), d.sql.clone()));
                CfmlValue::Query(CfmlQuery::from_data(CfmlQueryData {
                    columns,
                    data,
                    sql,
                    execution_time: None,
                    current_row: 1,
                    row_keys: Default::default(),
                }))
            }
            #[cfg(feature = "component-instance")]
            CfmlValue::Instance(inst) => {
                let g = inst.read();
                let this_members = CfmlStruct::empty_untracked();
                let variables_members = CfmlStruct::empty_untracked();
                this_members.set_method_table(g.class.method_values.clone());
                variables_members.set_method_table(g.class.method_values.clone());
                if let Some(ref stat) = g.class.static_scope {
                    variables_members.insert("__static".to_string(), stat.clone());
                }
                for (k, v) in g.public_entries() {
                    this_members.insert(k, v);
                }
                for (k, v) in g.private_entries() {
                    if k.eq_ignore_ascii_case("__static") {
                        continue; // shared, already attached
                    }
                    variables_members.insert(k, v);
                }
                let new_inst = std::sync::Arc::new(parking_lot::RwLock::new(
                    crate::component::Instance {
                        class: g.class.clone(),
                        this_members,
                        variables_members,
                        instance_id: g.instance_id,
                        native_parent: g.native_parent.clone(),
                        call_name: g.call_name.clone(),
                    },
                ));
                crate::cycle_gc::log_instance(&new_inst);
                CfmlValue::Instance(new_inst)
            }
            other => other.clone(),
        }
    }

    fn deep_copy_guarded(&self, seen: &mut HashMap<usize, CfmlValue>) -> CfmlValue {
        // Out of native stack: share the rest of this subtree instead of
        // recursing into an abort, and flag it so `deep_copy_checked` can
        // throw. Only containers recurse, so only they are checked.
        if matches!(self, CfmlValue::Array(_) | CfmlValue::Struct(_) | CfmlValue::Query(_) | CfmlValue::NativeObject(_))
            && !crate::stack_guard::has_headroom(crate::stack_guard::WALK_RED_ZONE)
        {
            DEEP_COPY_OVERFLOW.with(|f| f.set(true));
            return self.clone();
        }
        match self {
            // A native that knows how to copy itself does; the rest stay
            // shared handles. `try_read`: a native whose method is running
            // (and so holds its own lock) is shared rather than deadlocked.
            CfmlValue::NativeObject(o) => {
                let ptr = Arc::as_ptr(o) as *const () as usize;
                if let Some(existing) = seen.get(&ptr) {
                    return existing.clone();
                }
                if let Ok(g) = o.try_read() {
                    // A native that can hold values copies in two steps so the
                    // copy is registered before its contents are walked.
                    if let Some(shell) = g.duplicate_shell() {
                        seen.insert(ptr, shell.clone());
                        g.duplicate_fill(&shell, &mut |child| child.deep_copy_guarded(seen));
                        return shell;
                    }
                }
                let copy = o.try_read().ok().and_then(|g| g.duplicate()).unwrap_or_else(|| self.clone());
                seen.insert(ptr, copy.clone());
                copy
            }
            CfmlValue::Array(a) => {
                let ptr = a.backing_ptr();
                if let Some(existing) = seen.get(&ptr) {
                    return existing.clone();
                }
                // Register the (empty) destination BEFORE recursing so a cycle
                // or a second reference to this same array resolves to this one
                // copy instead of recursing forever / splitting into two.
                let dest = CfmlArray::empty();
                seen.insert(ptr, CfmlValue::Array(dest.clone()));
                let items: Vec<CfmlValue> = a
                    .snapshot()
                    .iter()
                    .map(|v| v.deep_copy_guarded(seen))
                    .collect();
                dest.with_write(|w| *w = items);
                CfmlValue::Array(dest)
            }
            CfmlValue::Struct(s) => {
                let ptr = s.backing_ptr();
                if let Some(existing) = seen.get(&ptr) {
                    return existing.clone();
                }
                let dest = CfmlStruct::empty();
                seen.insert(ptr, CfmlValue::Struct(dest.clone()));
                let entries: ValueMap = s
                    .iter()
                    .map(|(k, v)| (k, v.deep_copy_guarded(seen)))
                    .collect();
                dest.with_write(|w| *w = entries);
                // Preserve the shared per-class method table (component
                // flyweight): `iter()` yields only the per-instance `map` (data),
                // so the copy must re-attach the Arc-shared method table, else a
                // duplicated component would lose its methods.
                if let Some(t) = s.method_table() {
                    dest.set_method_table(t);
                }
                CfmlValue::Struct(dest)
            }
            // Queries are reference-typed, so `duplicate()` must break the
            // shared handle: snapshot the data (releases the lock), deep-copy
            // every cell, and wrap in a fresh backing store.
            CfmlValue::Query(q) => {
                let ptr = q.backing_ptr();
                if let Some(existing) = seen.get(&ptr) {
                    return existing.clone();
                }
                // Pre-register the original handle as a cycle-breaker (a query
                // reachable from itself terminates); overwrite with the real
                // copy once built so later DAG revisits share the duplicate.
                seen.insert(ptr, self.clone());
                let (columns, data, sql) =
                    q.with_read(|d| (d.columns.clone(), d.data.clone(), d.sql.clone()));
                // Genuinely deep-copy each column so the duplicate shares NO
                // storage with the original. Arc::clone alone wouldn't suffice —
                // a later mutation through `duplicate(q)` would CoW the column
                // but the per-cell nested arrays/structs would still alias.
                let data: Vec<Arc<Vec<CfmlValue>>> = data
                    .into_iter()
                    .map(|col| {
                        Arc::new(
                            col.iter()
                                .map(|v| v.deep_copy_guarded(seen))
                                .collect(),
                        )
                    })
                    .collect();
                let copy = CfmlValue::Query(CfmlQuery::from_data(CfmlQueryData { columns, data, sql, execution_time: None, current_row: 1, row_keys: Default::default() }));
                seen.insert(ptr, copy.clone());
                copy
            }
            // Phase C.3 — Slice 5: `duplicate()` of a flyweight instance. Break the
            // shared handle: fresh instance with DEEP-copied data maps, but the
            // class blueprint + static scope stay shared (class-invariant). Cycle-
            // safe: the new (empty-map) instance is registered in `seen` BEFORE the
            // data is copied, so a self-reference resolves to the copy.
            #[cfg(feature = "component-instance")]
            CfmlValue::Instance(inst) => {
                let ptr = std::sync::Arc::as_ptr(inst) as *const () as usize;
                if let Some(existing) = seen.get(&ptr) {
                    return existing.clone();
                }
                let g = inst.read();
                // Untracked: owned by the new Instance Arc (tracked below), never
                // an independent cycle-GC candidate. Mirrors `Instance::from_marker`.
                let this_members = CfmlStruct::empty_untracked();
                let variables_members = CfmlStruct::empty_untracked();
                this_members.set_method_table(g.class.method_values.clone());
                variables_members.set_method_table(g.class.method_values.clone());
                if let Some(ref stat) = g.class.static_scope {
                    // Shared per-class static store — attach, do NOT deep-copy.
                    variables_members.insert("__static".to_string(), stat.clone());
                }
                let new_inst = std::sync::Arc::new(parking_lot::RwLock::new(
                    crate::component::Instance {
                        class: g.class.clone(),
                        this_members: this_members.clone(),
                        variables_members: variables_members.clone(),
                        instance_id: g.instance_id,
                        // A `rust:` native parent is an opaque NativeObject: carry
                        // the handle (shared Arc), matching how the marker path's
                        // `__super` NativeObject survives a duplicate().
                        native_parent: g.native_parent.clone(),
                        call_name: g.call_name.clone(),
                    },
                ));
                // Track the duplicated Instance Arc as a cycle-GC node (its data
                // maps are untracked, reached via the Instance node walk).
                crate::cycle_gc::log_instance(&new_inst);
                seen.insert(ptr, CfmlValue::Instance(new_inst.clone()));
                for (k, v) in g.public_entries() {
                    let dv = v.deep_copy_guarded(seen);
                    this_members.insert(k, dv);
                }
                for (k, v) in g.private_entries() {
                    if k.eq_ignore_ascii_case("__static") {
                        continue; // shared, already attached
                    }
                    let dv = v.deep_copy_guarded(seen);
                    variables_members.insert(k, dv);
                }
                CfmlValue::Instance(new_inst)
            }
            other => other.clone(),
        }
    }

    pub fn eq(&self, other: &CfmlValue) -> bool {
        // A timespan compares as its fractional-day Double value. Rewrite either
        // operand to Double up-front so all the numeric arms below apply without
        // duplicating every Int/Double combination for TimeSpan.
        if let CfmlValue::TimeSpan(d) = self {
            return CfmlValue::Double(*d).eq(other);
        }
        if let CfmlValue::TimeSpan(d) = other {
            return self.eq(&CfmlValue::Double(*d));
        }
        match (self, other) {
            (CfmlValue::Null, CfmlValue::Null) => true,
            // NativeObjects compare by identity: two CFML references that
            // point at the same underlying Rust object are equal. A second
            // `createObject("rust", "Name")` returns a fresh Arc and so is
            // NOT equal even if the Rust state matches.
            (CfmlValue::NativeObject(a), CfmlValue::NativeObject(b)) => Arc::ptr_eq(a, b),
            (CfmlValue::Bool(a), CfmlValue::Bool(b)) => a == b,
            (CfmlValue::Int(a), CfmlValue::Int(b)) => a == b,
            (CfmlValue::Double(a), CfmlValue::Double(b)) => a == b,
            // Same Unicode lowercasing as `to_lowercase() ==`, compared lazily
            // instead of allocating two folded copies.
            (CfmlValue::String(a), CfmlValue::String(b)) => a
                .chars()
                .flat_map(char::to_lowercase)
                .eq(b.chars().flat_map(char::to_lowercase)),
            (CfmlValue::Int(a), CfmlValue::Double(b)) => *a as f64 == *b,
            (CfmlValue::Double(a), CfmlValue::Int(b)) => *a == *b as f64,
            (CfmlValue::Array(a), CfmlValue::Array(b)) => {
                // Identity short-circuit avoids locking the same array twice
                // (and terminates self-referential structures).
                if a.ptr_eq(b) {
                    return true;
                }
                // Snapshot to release the locks before the (possibly recursive)
                // element comparison — prevents re-entrant lock deadlocks.
                let (a, b) = (a.snapshot(), b.snapshot());
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.eq(y))
            }
            (
                CfmlValue::Array(a),
                CfmlValue::QueryColumn(b, _),
            ) => {
                let a = a.snapshot();
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.eq(y))
            }
            (
                CfmlValue::QueryColumn(a, _),
                CfmlValue::Array(b),
            ) => {
                let b = b.snapshot();
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.eq(y))
            }
            (CfmlValue::QueryColumn(a, _), CfmlValue::QueryColumn(b, _)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.eq(y))
            }
            (CfmlValue::Struct(a), CfmlValue::Struct(b)) => {
                // Identity short-circuit avoids locking the same struct twice
                // (and terminates self-referential structures).
                if a.ptr_eq(b) {
                    return true;
                }
                // Snapshot both sides to release the locks before the (possibly
                // recursive) value comparison — prevents re-entrant deadlocks.
                let (a, b) = (a.snapshot(), b.snapshot());
                if a.len() != b.len() {
                    return false;
                }
                a.iter()
                    .all(|(k, v)| b.get(k).map(|bv| v.eq(bv)).unwrap_or(false))
            }
            // Queries compare by reference identity (Lucee errors on query
            // comparison; pointer-equality is the safe, useful answer — two
            // handles onto the same data are equal, distinct queries are not).
            (CfmlValue::Query(a), CfmlValue::Query(b)) => a.ptr_eq(b),
            // Flyweight component instances compare by reference identity (Arc),
            // consistent with `===`/`cfml_deep_equal` and the reference-typed
            // Query/NativeObject arms above. (This `eq` has no live operator caller
            // today, but keep it consistent so a future caller can't reintroduce the
            // "two components are always equal" footgun.)
            #[cfg(feature = "component-instance")]
            (CfmlValue::Instance(a), CfmlValue::Instance(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl Default for CfmlValue {
    fn default() -> Self {
        CfmlValue::Null
    }
}

impl fmt::Display for CfmlValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_string())
    }
}

#[derive(Debug, Clone)]
pub struct CfmlClosure {
    pub params: Vec<String>,
    pub body: Box<CfmlClosureBody>,
    pub captured_vars: ValueMap,
}

#[derive(Debug, Clone)]
pub enum CfmlClosureBody {
    Expression(Box<CfmlValue>),
    Statements(Vec<CfmlStatement>),
}

#[derive(Debug, Clone)]
pub enum CfmlStatement {
    Expression(CfmlValue),
    Return(Option<CfmlValue>),
    Assignment(String, CfmlValue),
}

#[derive(Debug, Clone)]
pub struct CfmlComponent {
    pub name: String,
    pub properties: ValueMap,
    pub methods: HashMap<String, CfmlFunction>,
    pub extends: Option<String>,
    pub implements: Vec<String>,
}

impl CfmlComponent {
    pub fn new(name: String) -> Self {
        Self {
            name,
            properties: ValueMap::default(),
            methods: HashMap::new(),
            extends: None,
            implements: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CfmlFunction {
    pub name: String,
    pub params: Vec<CfmlParam>,
    pub body: CfmlClosureBody,
    pub return_type: Option<String>,
    pub access: CfmlAccess,
    /// Captured scope for closures — shared mutable environment so multiple
    /// invocations (and sibling closures) see each other's mutations.
    pub captured_scope: Option<Arc<RwLock<ValueMap>>>,
}

#[derive(Debug, Clone)]
pub struct CfmlParam {
    pub name: String,
    pub param_type: Option<String>,
    pub default: Option<CfmlValue>,
    pub required: bool,
    /// Javadoc-style annotations attached to this parameter, e.g.
    /// `@configuredFeatures.inject coldbox:setting:features` → `("inject",
    /// "coldbox:setting:features")`. Surfaced in getMetadata()/
    /// getComponentMetadata() so WireBox-style DI can read `param.inject`.
    pub annotations: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum CfmlAccess {
    Public,
    Private,
    Package,
    Remote,
}

/// Column-major backing data for a CFML query — the store behind the shared
/// [`CfmlQuery`] handle. Held directly (no lock) by the QoQ engine while it
/// builds a result; wrapped in a `CfmlQuery` handle at the value boundary.
///
/// `data[col_idx]` is one column's values in row order. All inner `Vec`s have
/// the same length (= [`row_count`](Self::row_count)). The outer `Vec` is
/// parallel to `columns`. Use [`row_at`](Self::row_at) /
/// [`synthesise_rows`](Self::synthesise_rows) to get a row-shaped view for
/// CFML callers that want struct rows.
#[derive(Debug, Clone, Default)]
pub struct CfmlQueryData {
    pub columns: Vec<String>,
    /// Column-major data. Each column is wrapped in `Arc<Vec<_>>` so that
    /// `CfmlQueryData::clone()` is O(columns) Arc bumps instead of deep-cloning
    /// every cell. Mutations go through `Arc::make_mut` — free when the column
    /// Arc is unique (the common case for in-place builders), copy-on-write
    /// otherwise.
    pub data: Vec<Arc<Vec<CfmlValue>>>,
    pub sql: Option<String>,
    /// Wall-clock execution time in milliseconds, recorded when the query was
    /// run via `queryExecute`/`cfquery`. `None` for queries built in memory
    /// (queryNew, QoQ before timing). Surfaced in `writeDump`'s query metadata.
    pub execution_time: Option<i64>,
    /// 1-based cursor row — the "current row" of the recordset. Advanced by
    /// `<cfloop query>`/`<cfoutput query>` so that `q.col` reads the current
    /// row's value and `q.currentRow` reports the position, matching Lucee/ACF
    /// (where the cursor lives on the query object). `0` is treated as row 1 —
    /// see [`current_row`](Self::current_row) — so `#[derive(Default)]` and the
    /// pre-cursor struct literals keep working.
    pub current_row: usize,
    /// Column names as prebuilt [`Key`]s for [`row_at`](Self::row_at), so a
    /// row struct clones a key (an atomic increment) instead of allocating
    /// one per column per row. Built on first use and checked against
    /// `columns` every time, so code that edits `columns` directly never sees
    /// a stale key; it just falls back to building keys.
    pub row_keys: std::sync::OnceLock<Vec<Key>>,
}

impl CfmlQueryData {
    /// Empty data block with the given columns.
    pub fn new(columns: Vec<String>) -> Self {
        let n = columns.len();
        Self { columns, data: (0..n).map(|_| Arc::new(Vec::new())).collect(), sql: None, execution_time: None, current_row: 1, row_keys: Default::default() }
    }

    /// The 1-based cursor row, normalising the `0` default to row 1.
    #[inline]
    pub fn current_row(&self) -> usize {
        if self.current_row == 0 { 1 } else { self.current_row }
    }

    /// Build from columns + already-row-shaped rows (the legacy IndexMap shape).
    /// Rows are unpacked into column-major storage; unknown columns in rows
    /// extend the column list (matching Lucee/ACF row-then-column behaviour).
    pub fn from_named_rows(
        columns: Vec<String>,
        rows: Vec<ValueMap>,
    ) -> Self {
        let mut q = Self::new(columns);
        for row in rows {
            q.push_row_named(row);
        }
        q
    }

    #[inline]
    pub fn column_count(&self) -> usize { self.columns.len() }

    #[inline]
    pub fn row_count(&self) -> usize { self.data.first().map_or(0, |c| c.len()) }

    #[inline]
    pub fn is_empty(&self) -> bool { self.row_count() == 0 }

    /// Case-insensitive column lookup.
    #[inline]
    pub fn column_index_ci(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c.eq_ignore_ascii_case(name))
    }

    /// Borrow a cell by (row, col_idx).
    #[inline]
    pub fn cell(&self, row: usize, col_idx: usize) -> Option<&CfmlValue> {
        self.data.get(col_idx).and_then(|c| c.get(row))
    }

    #[inline]
    pub fn cell_mut(&mut self, row: usize, col_idx: usize) -> Option<&mut CfmlValue> {
        self.data.get_mut(col_idx).and_then(|c| Arc::make_mut(c).get_mut(row))
    }

    /// Set a cell by column name (CI). Unknown columns are added (pre-existing
    /// rows in that new column are Null). Returns false if `row` is out of range.
    pub fn set_cell_named(&mut self, row: usize, name: &str, val: CfmlValue) -> bool {
        if row >= self.row_count() {
            return false;
        }
        if let Some(ci) = self.column_index_ci(name) {
            Arc::make_mut(&mut self.data[ci])[row] = val;
        } else {
            self.columns.push(name.to_string());
            let rows = self.row_count();
            let mut col = vec![CfmlValue::Null; rows];
            col[row] = val;
            self.data.push(Arc::new(col));
        }
        true
    }

    /// Borrow one column's values by index.
    #[inline]
    pub fn column_data(&self, col_idx: usize) -> Option<&Vec<CfmlValue>> {
        self.data.get(col_idx).map(|a| a.as_ref())
    }

    /// Borrow one column's values by name (CI). Zero-copy.
    #[inline]
    pub fn column_data_ci(&self, name: &str) -> Option<&Vec<CfmlValue>> {
        self.column_index_ci(name).and_then(|i| self.data.get(i)).map(|a| a.as_ref())
    }

    /// Borrow one column's Arc directly — lets callers cheaply `Arc::clone` and
    /// share the column without re-cloning. Used by `column_values_ci` to hand
    /// the same Arc straight to `CfmlValue::QueryColumn`.
    #[inline]
    pub fn column_arc_ci(&self, name: &str) -> Option<&Arc<Vec<CfmlValue>>> {
        self.column_index_ci(name).and_then(|i| self.data.get(i))
    }

    /// Synthesise a single row as an `IndexMap` keyed by canonical column names.
    pub fn row_at(&self, row: usize) -> Option<ValueMap> {
        if row >= self.row_count() {
            return None;
        }
        let mut m = ValueMap::with_capacity_and_hasher(self.columns.len(), Default::default());
        let keys = self.row_keys.get_or_init(|| self.columns.iter().map(Key::new).collect());
        let keys_current = keys.len() == self.columns.len()
            && keys.iter().zip(&self.columns).all(|(k, c)| k.as_str() == c);
        for (ci, col) in self.columns.iter().enumerate() {
            // A SQL-NULL cell surfaces as an empty string, not `Null`. This is
            // the CFML default (`nullSupport = false`): every column of a query
            // row is a PRESENT key whose NULL value reads as "". A `Null` here
            // would make the column vanish from the row struct — `structKeyExists`
            // / `structKeyList` / `cfparam` treat a Null-valued key as absent —
            // so `for row in q { row.nullCol }` and a `param name="args.nullCol"
            // type="string"` (Preside sitetree `_node.cfm`) would wrongly see the
            // column as missing. Lucee/ACF include it as "".
            let cell = match &self.data[ci][row] {
                // `nullSupport = true`: the cell stays a null, a present key.
                CfmlValue::Null if !crate::null_support::enabled() => CfmlValue::string(String::new()),
                other => other.clone(),
            };
            if keys_current {
                m.insert(keys[ci].clone(), cell);
            } else {
                m.insert(col.clone(), cell);
            }
        }
        Some(m)
    }

    /// Synthesise every row as an `IndexMap` (used by Debug, serde, snapshot).
    pub fn synthesise_rows(&self) -> Vec<ValueMap> {
        (0..self.row_count()).map(|r| self.row_at(r).unwrap()).collect()
    }

    /// Fast path for `queryAddRow([positional])`. Extra values are dropped;
    /// missing cells filled with Null.
    pub fn push_row_positional(&mut self, mut vals: Vec<CfmlValue>) {
        let n = self.columns.len();
        vals.resize_with(n, || CfmlValue::Null);
        for (ci, v) in vals.into_iter().enumerate() {
            Arc::make_mut(&mut self.data[ci]).push(v);
        }
    }

    /// Append a row keyed by column name (CI). Any column in `row` that is not
    /// already known extends `columns` (and back-fills prior rows with Null).
    /// Missing columns get Null. Keeps the column-major invariant.
    pub fn push_row_named(&mut self, row: ValueMap) {
        // Extend columns with any new keys (rare in practice — most rows have
        // the same shape).
        for k in row.keys() {
            if self.column_index_ci(k).is_none() {
                self.columns.push(k.as_str().to_string());
                let prev = self.row_count();
                self.data.push(Arc::new(vec![CfmlValue::Null; prev]));
            }
        }
        // Lowercase the row keys once for the lookup loop (case-insensitive
        // match against canonical columns).
        for ci in 0..self.columns.len() {
            let col_name = self.columns[ci].as_str();
            // One probe per column: the row map's keys fold case, so the linear
            // case-insensitive scan this replaces was redundant.
            let val = row.get(col_name).cloned().unwrap_or(CfmlValue::Null);
            Arc::make_mut(&mut self.data[ci]).push(val);
        }
    }

    pub fn insert_row_named(&mut self, at: usize, row: ValueMap) {
        for k in row.keys() {
            if self.column_index_ci(k).is_none() {
                self.columns.push(k.as_str().to_string());
                let prev = self.row_count();
                self.data.push(Arc::new(vec![CfmlValue::Null; prev]));
            }
        }
        for ci in 0..self.columns.len() {
            let col_name = self.columns[ci].as_str();
            let val = row.get(col_name).cloned()
                .unwrap_or(CfmlValue::Null);
            Arc::make_mut(&mut self.data[ci]).insert(at, val);
        }
    }

    /// Remove a row and return its synthesised `IndexMap`, or None if oob.
    pub fn remove_row(&mut self, row: usize) -> Option<ValueMap> {
        if row >= self.row_count() {
            return None;
        }
        let m = self.row_at(row);
        for col in &mut self.data {
            Arc::make_mut(col).remove(row);
        }
        m
    }

    pub fn swap_rows(&mut self, r1: usize, r2: usize) {
        for col in &mut self.data {
            Arc::make_mut(col).swap(r1, r2);
        }
    }

    pub fn reverse_rows(&mut self) {
        for col in &mut self.data {
            Arc::make_mut(col).reverse();
        }
    }

    /// Add a column, truncating/padding `values` to `row_count`.
    pub fn add_column(&mut self, name: String, values: Vec<CfmlValue>) {
        let r = self.row_count();
        let mut col = values;
        if col.len() > r {
            // Lucee: adding a column with MORE values than the current row count
            // EXTENDS the query — existing columns get Null-padded up to the new
            // length so recordcount grows to fit the longest column.
            let new_len = col.len();
            for c in self.data.iter_mut() {
                Arc::make_mut(c).resize_with(new_len, || CfmlValue::Null);
            }
        } else if col.len() < r {
            col.resize_with(r, || CfmlValue::Null);
        }
        self.columns.push(name);
        self.data.push(Arc::new(col));
    }

    /// Remove a column by case-insensitive name. Returns true if it existed.
    pub fn remove_column_by_name(&mut self, name: &str) -> bool {
        if let Some(idx) = self.column_index_ci(name) {
            self.columns.remove(idx);
            self.data.remove(idx);
            true
        } else {
            false
        }
    }

    /// Append the rows of `other`, adding any missing columns and filling with
    /// Null where columns don't overlap.
    pub fn append_query(&mut self, other: &CfmlQueryData) {
        for col in &other.columns {
            if self.column_index_ci(col).is_none() {
                self.columns.push(col.clone());
                let r = self.row_count();
                self.data.push(Arc::new(vec![CfmlValue::Null; r]));
            }
        }
        let or = other.row_count();
        for ci in 0..self.columns.len() {
            let col_name = self.columns[ci].as_str();
            match other.column_index_ci(col_name) {
                Some(oci) => {
                    let extra = other.data[oci].iter().cloned();
                    Arc::make_mut(&mut self.data[ci]).extend(extra);
                }
                None => {
                    let new_len = self.data[ci].len() + or;
                    Arc::make_mut(&mut self.data[ci]).resize_with(new_len, || CfmlValue::Null);
                }
            }
        }
    }

    /// Prepend the rows of `other`. Columns merge as with `append_query`.
    pub fn prepend_query(&mut self, other: &CfmlQueryData) {
        for col in &other.columns {
            if self.column_index_ci(col).is_none() {
                self.columns.push(col.clone());
                let r = self.row_count();
                self.data.push(Arc::new(vec![CfmlValue::Null; r]));
            }
        }
        let or = other.row_count();
        for ci in 0..self.columns.len() {
            let col_name = self.columns[ci].as_str();
            let mut prefix: Vec<CfmlValue> = match other.column_index_ci(col_name) {
                Some(oci) => (*other.data[oci]).clone(),
                None => vec![CfmlValue::Null; or],
            };
            let owned = Arc::make_mut(&mut self.data[ci]);
            prefix.append(owned);
            *owned = prefix;
        }
    }
}

/// Shared, interior-mutable backing for a CFML query — the query analogue of
/// [`CfmlArray`]/[`CfmlStruct`], giving queries Lucee/BoxLang-style **reference
/// semantics**. Cloning a `CfmlQuery` bumps the `Arc` (it does NOT copy the
/// rows), so `b = a` makes `a` and `b` two handles onto the *same* data; a
/// mutation through either (e.g. `queryAddRow`) is visible through both, and
/// passing a query to a function lets the callee mutate the caller's query.
/// `duplicate(q)` makes an independent copy (see `CfmlValue::deep_copy`).
///
/// Crucially this also makes `q.addRow(...)` an **O(1)** in-place push instead
/// of the old value-typed clone-the-whole-query-per-row (which made building an
/// N-row query O(n²)).
///
/// All locking lives behind this type's methods so callers (especially
/// `cfml-stdlib`, which doesn't depend on `parking_lot`) never hold a raw guard.
/// Lock discipline (parking_lot is NOT reentrant): a method takes a guard, does
/// one thing, drops it. Never call back into VM/user code while a guard is held.
/// Anything iterate-then-call must `rows()`/`columns()` (snapshot) first.
#[derive(Clone)]
pub struct CfmlQuery(Arc<PlRwLock<CfmlQueryData>>);

impl CfmlQuery {
    /// A query with the given columns and no rows.
    pub fn new(columns: Vec<String>) -> Self {
        let arc = Arc::new(PlRwLock::new(CfmlQueryData::new(columns)));
        crate::cycle_gc::log_query(&arc);
        CfmlQuery(arc)
    }

    /// Wrap an already-built data block (e.g. a QoQ result) into a handle.
    #[inline]
    pub fn from_data(data: CfmlQueryData) -> Self {
        let arc = Arc::new(PlRwLock::new(data));
        crate::cycle_gc::log_query(&arc);
        CfmlQuery(arc)
    }

    /// Build from columns + row-shaped data (sql = None). Rows are unpacked
    /// into column-major storage.
    pub fn from_parts(columns: Vec<String>, rows: Vec<ValueMap>) -> Self {
        CfmlQuery::from_data(CfmlQueryData::from_named_rows(columns, rows))
    }

    /// Build from columns + row-shaped data + originating SQL.
    pub fn from_parts_sql(
        columns: Vec<String>,
        rows: Vec<ValueMap>,
        sql: Option<String>,
    ) -> Self {
        let mut d = CfmlQueryData::from_named_rows(columns, rows);
        d.sql = sql;
        CfmlQuery::from_data(d)
    }

    /// Clone the raw column-major backing arc so QoQ can hold a read guard
    /// across `run_statement` and borrow column slices zero-copy. Internal.
    #[inline]
    pub fn backing(&self) -> Arc<PlRwLock<CfmlQueryData>> {
        Arc::clone(&self.0)
    }

    /// Two handles onto the same backing store (reference identity).
    #[inline]
    pub fn ptr_eq(&self, other: &CfmlQuery) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Stable identity of the shared backing store, for cycle detection.
    #[inline]
    pub fn backing_ptr(&self) -> usize {
        Arc::as_ptr(&self.0) as *const () as usize
    }

    /// The text Lucee's `Query.toString()` returns: a fixed-width table dump.
    ///
    /// ```text
    /// | Query: query<TAB>RecordCount: 1
    /// +---------------------+---------------------+
    /// |a                    |b                    |
    /// +=====================+=====================+
    /// |1                    |x                    |
    /// +---------------------+---------------------+
    /// ```
    ///
    /// Every column is 21 characters wide; a longer name or cell is cut to its
    /// first 18 characters plus `...`. Null is blank. A query that came from
    /// `queryExecute` also carries its SQL and execution time between the first
    /// line and the table. Only the *member* `q.toString()` does this: Lucee
    /// throws on `toString(q)` and on every implicit string conversion.
    pub fn to_lucee_table_string(&self) -> String {
        const W: usize = 21;
        fn fit(s: &str) -> String {
            let n = s.chars().count();
            if n > W {
                let mut t: String = s.chars().take(W - 3).collect();
                t.push_str("...");
                t
            } else {
                format!("{}{}", s, " ".repeat(W - n))
            }
        }
        // Lucee renders a struct as `{KEY={value}, ...}` and an array as `[a, b]`.
        fn cell(v: &CfmlValue, depth: usize) -> String {
            match v {
                CfmlValue::Null => String::new(),
                // A query inside a cell is cut to 18 characters by `fit`, and its table
                // opens with a 28-character header line, so only that line's first
                // 18 characters can ever show. Render the header alone: recursing
                // into the whole table restarted `depth` per query, so a query that
                // holds itself (directly or via another query) never terminated.
                CfmlValue::Query(q) => format!("| Query: query\tRecordCount: {}\n", q.row_count()),
                CfmlValue::Binary(b) => format!("[B@{:x}", b.len()),
                CfmlValue::Array(a) if depth < 8 => format!(
                    "[{}]",
                    a.snapshot().iter().map(|x| cell(x, depth + 1)).collect::<Vec<_>>().join(", ")
                ),
                CfmlValue::Struct(s)
                    if depth < 8 && !is_component_backing(s) && !is_xml_backing(s) =>
                {
                    let entries: Vec<(Key, CfmlValue)> = s.with_map(|m| {
                        m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
                    });
                    format!(
                        "{{{}}}",
                        entries
                            .iter()
                            .map(|(k, v)| format!(
                                "{}={{{}}}",
                                k.as_str().to_uppercase(),
                                cell(v, depth + 1)
                            ))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
                other => other.as_string(),
            }
        }
        let (columns, sql, exec_ms, rows, ncols) = {
            let d = self.0.read();
            (d.columns.clone(), d.sql.clone(), d.execution_time, d.row_count(), d.column_count())
        };
        let mut out = format!("| Query: query\tRecordCount: {}\n", rows);
        if let Some(sql) = sql {
            let dash = "-".repeat(51);
            out.push_str(&format!(
                "{}\n{}\nExecution Time (ns): {}\n{}\n",
                sql,
                dash,
                exec_ms.unwrap_or(0).saturating_mul(1_000_000),
                dash
            ));
        }
        let rule = |ch: &str| format!("+{}", format!("{}+", ch.repeat(W)).repeat(ncols));
        let sep = rule("-");
        out.push_str(&sep);
        out.push('\n');
        out.push('|');
        for c in &columns {
            out.push_str(&fit(c));
            out.push('|');
        }
        out.push('\n');
        out.push_str(&rule("="));
        out.push('\n');
        for r in 0..rows {
            out.push('|');
            for ci in 0..ncols {
                let text = {
                    let d = self.0.read();
                    d.cell(r, ci).cloned()
                };
                out.push_str(&fit(&text.map(|v| cell(&v, 0)).unwrap_or_default()));
                out.push('|');
            }
            out.push('\n');
            out.push_str(&sep);
            out.push('\n');
        }
        out
    }

    /// Snapshot of the column names, in order.
    #[inline]
    pub fn columns(&self) -> Vec<String> {
        self.0.read().columns.clone()
    }

    #[inline]
    pub fn column_count(&self) -> usize {
        self.0.read().column_count()
    }

    #[inline]
    pub fn row_count(&self) -> usize {
        self.0.read().row_count()
    }

    /// 1-based cursor row (the recordset's "current row"). Defaults to 1.
    #[inline]
    pub fn current_row(&self) -> usize {
        self.0.read().current_row()
    }

    /// Move the 1-based cursor row (used by `<cfloop query>`/`<cfoutput query>`).
    /// Shared through the backing Arc, so all handles onto the same recordset —
    /// and any `QueryColumn` proxies created afterwards — observe the new row.
    #[inline]
    pub fn set_current_row(&self, row: usize) {
        self.0.write().current_row = row.max(1);
    }

    /// True when the query has no rows.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.read().is_empty()
    }

    /// Case-insensitive column presence check.
    pub fn has_column_ci(&self, name: &str) -> bool {
        self.0.read().columns.iter().any(|c| c.eq_ignore_ascii_case(name))
    }

    /// What a bare `name` reads inside a query loop over this recordset: the
    /// pseudo-columns `currentRow`, `recordCount` and `columnList`, or a
    /// column's value at the cursor row. `None` when the query has neither, so
    /// the lookup moves on (to an outer loop's query, then `variables`).
    ///
    /// As on Lucee 7.1: a real column wins over a pseudo-column of the same
    /// name, and a NULL cell reads as `""`.
    pub fn loop_scope_get(&self, name: &str) -> Option<CfmlValue> {
        let data = self.0.read();
        if let Some(col) = data.column_index_ci(name) {
            return Some(match data.cell(data.current_row() - 1, col) {
                Some(CfmlValue::Null) if crate::null_support::enabled() => CfmlValue::Null,
                Some(CfmlValue::Null) | None => CfmlValue::string(String::new()),
                Some(v) => v.clone(),
            });
        }
        if name.eq_ignore_ascii_case("currentrow") {
            return Some(CfmlValue::Int(data.current_row() as i64));
        }
        if name.eq_ignore_ascii_case("recordcount") {
            return Some(CfmlValue::Int(data.row_count() as i64));
        }
        if name.eq_ignore_ascii_case("columnlist") {
            drop(data);
            return Some(CfmlValue::string(self.column_list()));
        }
        None
    }

    /// Uppercased, comma-joined column list (Lucee/ACF `columnList` convention).
    pub fn column_list(&self) -> String {
        self.0
            .read()
            .columns
            .iter()
            .map(|c| c.to_uppercase())
            .collect::<Vec<_>>()
            .join(",")
    }

    /// A point-in-time snapshot of the rows as `IndexMap`s. Synthesised from
    /// column-major storage on demand.
    #[inline]
    pub fn rows(&self) -> Vec<ValueMap> {
        self.0.read().synthesise_rows()
    }

    /// Snapshot of a single 0-based row, or `None` if out of range.
    pub fn get_row(&self, row0: usize) -> Option<ValueMap> {
        self.0.read().row_at(row0)
    }

    /// All values for a column (case-insensitive), one per row, in row order.
    /// `None` if the column doesn't exist. Used to build a `QueryColumn` proxy.
    /// Returns the column's Arc directly — sharing storage with the underlying
    /// query (zero copy). Mutations through the query will CoW the column.
    pub fn column_values_ci(&self, name: &str) -> Option<Arc<Vec<CfmlValue>>> {
        self.0.read().column_arc_ci(name).cloned()
    }

    /// Append a row in place (interior mutability — visible to all aliases).
    /// This is the **O(1)** push that fixes the old O(n²) query build.
    #[inline]
    pub fn add_row(&self, row: ValueMap) {
        self.0.write().push_row_named(row);
    }

    /// Append a row from positional cell values (fast path — no IndexMap alloc
    /// per row). Extra values are dropped; missing cells are Null.
    #[inline]
    pub fn add_row_positional(&self, vals: Vec<CfmlValue>) {
        self.0.write().push_row_positional(vals);
    }

    /// Set a cell at 0-based `row0` for `column` (in place). Returns false if
    /// the row is out of range.
    pub fn set_cell(&self, row0: usize, column: String, value: CfmlValue) -> bool {
        self.0.write().set_cell_named(row0, &column, value)
    }

    /// Replace an entire column's values by name (case-insensitive), in place on
    /// the shared backing so all aliases observe it. If the column doesn't
    /// exist it is appended. The supplied vec is normalised to the query's
    /// current row count (Null-padded or truncated). Used by indexed query-cell
    /// write-back (`q[col][row] = v`), where the modified (CoW-detached) column
    /// is written back wholesale, and by whole-column assignment (`q.col = arr`).
    pub fn set_column(&self, name: &str, mut values: Vec<CfmlValue>) {
        let mut g = self.0.write();
        let rows = g.row_count();
        if values.len() < rows {
            values.resize(rows, CfmlValue::Null);
        } else if values.len() > rows && rows > 0 {
            values.truncate(rows);
        }
        if let Some(ci) = g.column_index_ci(name) {
            g.data[ci] = Arc::new(values);
        } else {
            g.columns.push(name.to_string());
            g.data.push(Arc::new(values));
        }
    }

    pub fn sql(&self) -> Option<String> {
        self.0.read().sql.clone()
    }

    pub fn set_sql(&self, sql: Option<String>) {
        self.0.write().sql = sql;
    }

    pub fn execution_time(&self) -> Option<i64> {
        self.0.read().execution_time
    }

    pub fn set_execution_time(&self, ms: Option<i64>) {
        self.0.write().execution_time = ms;
    }

    /// Run a closure with shared (read) access to the backing data. MUST NOT
    /// touch this same query again, and MUST NOT call back into VM/user code.
    #[inline]
    pub fn with_read<R>(&self, f: impl FnOnce(&CfmlQueryData) -> R) -> R {
        f(&self.0.read())
    }

    /// Run a closure with exclusive (write) access. Same re-entrancy caveat.
    #[inline]
    pub fn with_write<R>(&self, f: impl FnOnce(&mut CfmlQueryData) -> R) -> R {
        f(&mut self.0.write())
    }
}

/// Debug delegates to the backing data so output matches the pre-handle
/// representation (`CfmlQuery { columns, rows, sql }`).
impl fmt::Debug for CfmlQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let d = self.0.read();
        f.debug_struct("CfmlQuery")
            .field("columns", &d.columns)
            .field("rows", &d.synthesise_rows())
            .field("sql", &d.sql)
            .finish()
    }
}

// ─────────────────────────────────────────────
// CfmlValue serde support (for session serialization)
// ─────────────────────────────────────────────

impl serde::Serialize for CfmlValue {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::{SerializeMap, SerializeSeq};
        match self {
            CfmlValue::Null => s.serialize_none(),
            CfmlValue::Bool(b) => s.serialize_bool(*b),
            CfmlValue::Int(i) => s.serialize_i64(*i),
            CfmlValue::Double(d) => s.serialize_f64(*d),
            // serializeJSON emits a timespan as its numeric (fractional-day) value.
            CfmlValue::TimeSpan(d) => s.serialize_f64(*d),
            // Tagged so a session/cache round trip gives a date back, at full
            // precision (the string form drops everything below a second).
            CfmlValue::DateTime(d) => {
                let mut map = s.serialize_map(Some(4))?;
                map.serialize_entry("_cftype", "datetime")?;
                map.serialize_entry("secs", &d.epoch_secs())?;
                map.serialize_entry("nanos", &d.subsec_nanos())?;
                map.serialize_entry(
                    "kind",
                    match d.kind() {
                        crate::datetime::DateKind::DateTime => "ts",
                        crate::datetime::DateKind::Date => "d",
                        crate::datetime::DateKind::Time => "t",
                    },
                )?;
                map.end()
            }
            CfmlValue::String(st) => s.serialize_str(st),
            CfmlValue::Array(a) => {
                let snap = a.snapshot();
                let mut seq = s.serialize_seq(Some(snap.len()))?;
                for v in snap.iter() {
                    seq.serialize_element(v)?;
                }
                seq.end()
            }
            CfmlValue::QueryColumn(a, _) => {
                let mut seq = s.serialize_seq(Some(a.len()))?;
                for v in a.iter() {
                    seq.serialize_element(v)?;
                }
                seq.end()
            }
            CfmlValue::Struct(m) => {
                let snap = m.snapshot();
                let mut map = s.serialize_map(Some(snap.len()))?;
                for (k, v) in snap.iter() {
                    map.serialize_entry(k, v)?;
                }
                map.end()
            }
            CfmlValue::Binary(b) => {
                let hex: String = b.iter().map(|byte| format!("{:02x}", byte)).collect();
                let mut map = s.serialize_map(Some(2))?;
                map.serialize_entry("_cftype", "binary")?;
                map.serialize_entry("data", &hex)?;
                map.end()
            }
            CfmlValue::Query(q) => {
                let d = q.0.read();
                let mut map = s.serialize_map(Some(3))?;
                map.serialize_entry("_cftype", "query")?;
                map.serialize_entry("columns", &d.columns)?;
                let synth = d.synthesise_rows();
                let rows: Vec<std::collections::HashMap<&str, &CfmlValue>> = synth
                    .iter()
                    .map(|row| row.iter().map(|(k, v)| (k.as_str(), v)).collect())
                    .collect();
                map.serialize_entry("rows", &rows)?;
                map.end()
            }
            CfmlValue::Closure(_) | CfmlValue::Function(_) | CfmlValue::Component(_) | CfmlValue::NativeObject(_) => {
                log::debug!("serializing non-serializable CfmlValue variant as null");
                s.serialize_none()
            }
            // Serialize a flyweight instance as its public `this` data map — the
            // marker-struct component serializes through the Struct arm above, so
            // this keeps serializeJSON output component-shaped. (Note: the marker
            // path also carries `__variables`/`__name`; serializeJSON of a CFC is
            // VM-intercepted, so this raw serde path is a rarely-hit fallback.)
            #[cfg(feature = "component-instance")]
            CfmlValue::Instance(inst) => {
                let g = inst.read();
                let snap = g.public_entries();
                let mut map = s.serialize_map(Some(snap.len()))?;
                for (k, v) in snap.iter() {
                    map.serialize_entry(k, v)?;
                }
                map.end()
            }
        }
    }
}

impl<'de> serde::Deserialize<'de> for CfmlValue {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(CfmlValueVisitor)
    }
}

struct CfmlValueVisitor;

impl<'de> serde::de::Visitor<'de> for CfmlValueVisitor {
    type Value = CfmlValue;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "a CFML value (null, bool, number, string, array, or object)")
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<CfmlValue, E> {
        Ok(CfmlValue::Null)
    }
    fn visit_none<E: serde::de::Error>(self) -> Result<CfmlValue, E> {
        Ok(CfmlValue::Null)
    }
    fn visit_some<D: serde::Deserializer<'de>>(self, d: D) -> Result<CfmlValue, D::Error> {
        serde::Deserialize::deserialize(d)
    }
    fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<CfmlValue, E> {
        Ok(CfmlValue::Bool(v))
    }
    fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<CfmlValue, E> {
        Ok(CfmlValue::Int(v))
    }
    fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<CfmlValue, E> {
        Ok(CfmlValue::Int(v as i64))
    }
    fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<CfmlValue, E> {
        if v.fract() == 0.0 && v >= i64::MIN as f64 && v <= i64::MAX as f64 {
            Ok(CfmlValue::Int(v as i64))
        } else {
            Ok(CfmlValue::Double(v))
        }
    }
    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<CfmlValue, E> {
        Ok(CfmlValue::string(v.to_string()))
    }
    fn visit_string<E: serde::de::Error>(self, v: String) -> Result<CfmlValue, E> {
        Ok(CfmlValue::string(v))
    }
    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut a: A) -> Result<CfmlValue, A::Error> {
        let mut vec = Vec::new();
        while let Some(v) = a.next_element::<CfmlValue>()? {
            vec.push(v);
        }
        Ok(CfmlValue::array(vec))
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut a: A) -> Result<CfmlValue, A::Error> {
        let mut map: ValueMap = ValueMap::default();
        while let Some((k, v)) = a.next_entry::<String, CfmlValue>()? {
            map.insert(k, v);
        }
        Ok(CfmlValue::from_json_map(map))
    }
}

impl CfmlValue {
    /// Finish a deserialized JSON object: a `_cftype`-tagged map (what
    /// `objectSave`/serialization writes for Binary, Query and DateTime values)
    /// becomes that value again; anything else is a struct. Shared by the serde
    /// visitor and `objectLoad`'s direct reader so the two cannot drift.
    pub fn from_json_map(map: ValueMap) -> CfmlValue {
        // Detect tagged special types
        if let Some(CfmlValue::String(t)) = map.get("_cftype") {
            match t.as_str() {
                "binary" => {
                    if let Some(CfmlValue::String(hex)) = map.get("data") {
                        let bytes: Vec<u8> = (0..hex.len())
                            .step_by(2)
                            .filter_map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
                            .collect();
                        return CfmlValue::binary(bytes);
                    }
                }
                "query" => {
                    if let Some(CfmlValue::Array(cols)) = map.get("columns") {
                        let columns: Vec<String> =
                            cols.snapshot().iter().map(|v| v.as_string()).collect();
                        let mut rows: Vec<ValueMap> = Vec::new();
                        if let Some(CfmlValue::Array(row_arr)) = map.get("rows") {
                            for row_val in row_arr.snapshot() {
                                if let CfmlValue::Struct(row_map) = row_val {
                                    rows.push(row_map.snapshot());
                                }
                            }
                        }
                        return CfmlValue::Query(CfmlQuery::from_parts(columns, rows));
                    }
                }
                "datetime" => {
                    let num = |k: &str| -> Option<i64> {
                        match map.get(k)? {
                            CfmlValue::Int(i) => Some(*i),
                            CfmlValue::Double(d) => Some(*d as i64),
                            other => other.as_string().trim().parse().ok(),
                        }
                    };
                    if let (Some(secs), Some(nanos)) = (num("secs"), num("nanos")) {
                        let kind = match map.get("kind").map(|k| k.as_string()).as_deref() {
                            Some("d") => crate::datetime::DateKind::Date,
                            Some("t") => crate::datetime::DateKind::Time,
                            _ => crate::datetime::DateKind::DateTime,
                        };
                        return CfmlValue::DateTime(
                            crate::datetime::CfmlDate::from_epoch(secs, nanos).with_kind(kind),
                        );
                    }
                }
                _ => {}
            }
        }
        CfmlValue::strukt(map)
    }
}

#[cfg(test)]
mod size_probe {
    //! PR-0 size probes (RustCFML performance plan). These print the live size
    //! of the core value/runtime types and assert a non-regression *ceiling*.
    //!
    //! Run with: `cargo test -p cfml-common size_probe -- --nocapture`
    //!
    //! When an intentional shrink lands (e.g. boxing `Function`/`Query`,
    //! `String(Arc<str>)`), tighten the ceiling here so the win is recorded and
    //! protected against future regressions.
    use super::*;
    use std::mem::size_of;

    #[test]
    fn report_sizes() {
        let cfml_value = size_of::<CfmlValue>();
        eprintln!("size_of::<CfmlValue>()      = {cfml_value} B");
        eprintln!("size_of::<CfmlFunction>()   = {} B", size_of::<CfmlFunction>());
        eprintln!("size_of::<CfmlQuery>()      = {} B (Arc handle)", size_of::<CfmlQuery>());
        eprintln!("size_of::<CfmlQueryData>()  = {} B", size_of::<CfmlQueryData>());
        eprintln!("size_of::<CfmlComponent>()  = {} B", size_of::<CfmlComponent>());
        eprintln!("size_of::<CfmlClosure>()    = {} B", size_of::<CfmlClosure>());

        // Ceiling, not an exact match: catches accidental growth, tolerates
        // shrinks. Lower this number whenever a planned shrink lands.
        //
        // Baseline as of PR-0 (2026-05-30): 112 B. PR-A (T1.1) boxed the two
        // large variants — `Function(CfmlFunction)` (112 B inline) and
        // `Query(CfmlQuery)` (72 B) — dropping the enum to 32 B, now floored
        // by `String(String)` (24 B) + discriminant. The next planned shrink
        // (interning idents / `String(Arc<str>)`, PR-B) could take it to ~24 B.
        // `String(Arc<str>)` landed: 24 B since.
        assert!(
            cfml_value <= 24,
            "CfmlValue grew to {cfml_value} B (ceiling 24 B) — a perf regression. \
             If intentional, justify and raise the ceiling."
        );

        // A boxed error keeps `CfmlResult` the size of a value: an inline
        // 80-byte `CfmlError` made every result 80 bytes and pinned ~3 KB of
        // error slots in the dispatch loop's frame (see `CfmlError`).
        let err = size_of::<crate::vm::CfmlError>();
        let res = size_of::<crate::vm::CfmlResult>();
        eprintln!("size_of::<CfmlError>()      = {err} B");
        eprintln!("size_of::<CfmlResult>()     = {res} B");
        assert_eq!(err, size_of::<usize>(), "CfmlError must stay one pointer");
        assert!(res <= 24, "CfmlResult grew to {res} B (ceiling 24 B)");
    }
}

#[cfg(test)]
mod component_backing_render {
    //! A CFC instance's backing struct (this engine materialises components as
    //! marker-bearing structs) must render as a bounded `<Component>` token in
    //! `as_string`/`to_string_sorted`, NOT deep-dump its `__variables` graph.
    //! On framework objects that graph is cyclic AND densely shared, so the old
    //! deep dump was O(2^depth) BYTES and hung ColdBox boot (the async scheduler
    //! stringifying `task.getStats()`, whose members reach back into the
    //! scheduler/executor). Memoization bounds compute but not output size, and
    //! cyclic nodes are never cacheable — so the fix is to prune at the component
    //! boundary. See is_component_backing.
    use super::*;

    fn backing(name: &str) -> CfmlValue {
        let mut m = ValueMap::default();
        m.insert("__name".to_string(), CfmlValue::string(name));
        m.insert("this".to_string(), CfmlValue::strukt(ValueMap::default()));
        CfmlValue::strukt(m)
    }

    #[test]
    fn component_backing_renders_as_bounded_token_not_its_variables_graph() {
        // A component backing whose private `__variables` scope holds many
        // members AND a back-reference to the component itself (a cycle) — the
        // shape ColdBox's async scheduler produces (task.getStats() reaches back
        // into the scheduler/executor). The fix must render the bounded token and
        // NEVER descend into `__variables`.
        let comp = backing("SchedulerTask");
        let mut vars = ValueMap::default();
        for i in 0..50 {
            vars.insert(format!("member{i}"), CfmlValue::string(format!("value-{i}")));
        }
        vars.insert("selfRef".to_string(), comp.clone()); // cycle
        if let CfmlValue::Struct(cs) = &comp {
            cs.insert("__variables".to_string(), CfmlValue::strukt(vars));
        }

        // Both stringifiers emit exactly the bounded token a real
        // `CfmlValue::Component` does — not the `__variables` dump.
        assert_eq!(comp.as_string(), "<Component>");
        assert_eq!(comp.to_string_sorted(), "<Component>");

        // A struct that references the SAME component under 50 keys stays linear
        // in the number of references (each collapses to `<Component>`); it never
        // expands the member/cyclic graph, so the output is tiny.
        let mut wide = ValueMap::default();
        for i in 0..50 {
            wide.insert(format!("ref{i}"), comp.clone());
        }
        let root = CfmlValue::strukt(wide);
        let start = std::time::Instant::now();
        let s = root.to_string_sorted();
        let elapsed = start.elapsed();

        assert!(elapsed.as_secs() < 2, "component-graph stringify took {elapsed:?}");
        assert!(!s.contains("value-"), "must not descend into the component's __variables members");
        assert!(!s.contains("selfRef"), "must not descend into the component's __variables");
        assert_eq!(s.matches("<Component>").count(), 50, "each ref collapses to a bounded token");
    }
}

/// The elements of `value` when it is a native collection that counts as a
/// CFML array (a `java.util.List`); `None` for everything else, a Set included.
pub fn native_array_items(value: &CfmlValue) -> Option<Vec<CfmlValue>> {
    let CfmlValue::NativeObject(o) = value else { return None };
    let g = o.read().ok()?;
    if g.is_sequence() && g.sequence_is_array() {
        g.sequence_items()
    } else {
        None
    }
}

/// The elements of `value` when it is any native collection (List or Set), in
/// iteration order; `None` otherwise.
pub fn native_sequence_items(value: &CfmlValue) -> Option<Vec<CfmlValue>> {
    let CfmlValue::NativeObject(o) = value else { return None };
    let g = o.read().ok()?;
    if g.is_sequence() {
        g.sequence_items()
    } else {
        None
    }
}

/// Is `value` a native collection (List or Set)?
pub fn is_native_sequence(value: &CfmlValue) -> bool {
    match value {
        CfmlValue::NativeObject(o) => o.read().map(|g| g.is_sequence()).unwrap_or(false),
        _ => false,
    }
}

/// Expand a `cfqueryparam list="true"` value into one bind value per element.
///
/// Lucee accepts an **array** here as readily as a delimited string —
/// `value="#someArray#"` inside `IN (...)` is a standard idiom — and binds one
/// parameter per element. Stringifying an array first and splitting on the
/// separator instead produced a single bogus bind, and the failure mode was
/// driver-dependent: PostgreSQL rejected the serialised form outright, while
/// Query-of-Queries silently matched zero rows, so a search screen just looked
/// empty. Only strings are split; array elements are already the values.
///
/// Like Lucee (`ListUtil.listToArrayRemoveEmpty` in both `QueryParam.java` and
/// `QueryParamConverter.java`), empty elements are dropped: Preside binds a
/// page lineage `"/1/3/"` with `separator="/"` to an integer column, and the
/// leading/trailing empties must not become `""` binds (PostgreSQL rejects
/// `""` as `int4`). A wholly empty value still binds one `""`, as Lucee does.
pub fn expand_list_param(value: &CfmlValue, separator: &str) -> Vec<CfmlValue> {
    // A `java.util.List` binds one parameter per element, like an array. A Set
    // does not: Lucee turns it into its string form, so it falls to the text
    // branch below.
    if let Some(items) = native_array_items(value) {
        return items;
    }
    match value {
        CfmlValue::Array(a) => a.snapshot(),
        other => {
            let text = other.as_string();
            if text.is_empty() {
                return vec![CfmlValue::string(String::new())];
            }
            text.split(separator)
                .filter(|part| !part.is_empty())
                .map(|part| CfmlValue::string(part.trim().to_string()))
                .collect()
        }
    }
}

/// Intern the SHORT string VALUES of a freshly-built metadata graph against a
/// bounded process-wide pool, so the resident copies share one `Arc<String>`
/// per spelling. On one real application's 4,286 classes the metadata held
/// 454,281 string values with only 40,141 distinct — `"any"` alone appeared
/// 62,802 times — and the class cache keeps every class's metadata for the
/// life of the process, so the duplicates were pure resident waste.
///
/// Safe because CFML strings are immutable values: every string operation
/// produces a new value, so two metadata graphs sharing one `Arc<String>` can
/// never observe each other. (Sharing whole SUB-STRUCTS across classes would
/// NOT be safe — metadata structs are reference-typed and callers mutate them,
/// Lucee-visibly — so this interns leaves only.)
///
/// Only strings <= 48 bytes are pooled (type names, access levels, parameter
/// names; longer strings are hints/paths and mostly unique), the pool is
/// capped at 32,768 spellings (first come wins), and the walk is bounded by
/// a visited set and a depth cap so a cyclic or adversarial graph terminates.
///
/// The same walk also RIGHT-SIZES every struct and array it visits. Metadata is
/// built one key at a time, so each map carries IndexMap's growth slack (a
/// 9-key function struct sits in 14 slots, a 1-key one in 3), and the class
/// cache then keeps it for the life of the process. On a Preside admin the
/// metadata builders owned ~65 MB of grown map entries. A later write simply
/// regrows the map, so shrinking is invisible to callers.
pub fn intern_metadata_string_values(v: &CfmlValue) {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static POOL: OnceLock<Mutex<HashMap<String, crate::cfmstr::CfmString>>> = OnceLock::new();
    const CAP: usize = 32_768;
    const MAX_LEN: usize = 48;
    const MAX_DEPTH: usize = 32;

    fn walk(
        v: &CfmlValue,
        pool: &mut HashMap<String, crate::cfmstr::CfmString>,
        seen: &mut rustc_hash::FxHashSet<usize>,
        depth: usize,
    ) {
        if depth >= MAX_DEPTH {
            return;
        }
        match v {
            CfmlValue::Struct(s) => {
                if !seen.insert(s.backing_ptr()) {
                    return;
                }
                s.with_write(|m| {
                    for (_k, val) in m.iter_mut() {
                        intern_leaf(val, pool);
                    }
                    m.compact();
                });
                // Recurse outside the write lock: a nested value is its own
                // Arc, so the parent's lock need not be held while walking it.
                for (_k, val) in s.snapshot() {
                    if matches!(val, CfmlValue::Struct(_) | CfmlValue::Array(_)) {
                        walk(&val, pool, seen, depth + 1);
                    }
                }
            }
            CfmlValue::Array(a) => {
                if !seen.insert(a.backing_ptr()) {
                    return;
                }
                a.with_write(|vec| {
                    for val in vec.iter_mut() {
                        intern_leaf(val, pool);
                    }
                    compact_vec(vec);
                });
                let items = a.with_read(|vec| vec.clone());
                for val in items {
                    if matches!(val, CfmlValue::Struct(_) | CfmlValue::Array(_)) {
                        walk(&val, pool, seen, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }

    fn intern_leaf(val: &mut CfmlValue, pool: &mut HashMap<String, crate::cfmstr::CfmString>) {
        if let CfmlValue::String(a) = val {
            if a.len() > MAX_LEN {
                return;
            }
            if let Some(shared) = pool.get(a.as_str()) {
                *a = shared.clone();
            } else if pool.len() < CAP {
                pool.insert((**a).clone(), a.clone());
            }
        }
    }

    let Ok(mut pool) = POOL.get_or_init(|| Mutex::new(HashMap::new())).lock() else {
        return;
    };
    let mut seen = rustc_hash::FxHashSet::default();
    walk(v, &mut pool, &mut seen, 0);
}

#[cfg(test)]
mod metadata_value_intern {
    //! Interning metadata string values shares one Arc per spelling without
    //! changing what any reader sees.
    use super::*;

    #[test]
    fn repeated_values_share_and_content_is_unchanged() {
        let mk = || {
            let mut p = ValueMap::default();
            p.insert("type", CfmlValue::string("any"));
            p.insert("name", CfmlValue::string("event"));
            CfmlValue::strukt(p)
        };
        let mut f = ValueMap::default();
        f.insert("parameters", CfmlValue::array(vec![mk(), mk()]));
        let meta = CfmlValue::strukt(f);
        intern_metadata_string_values(&meta);
        let CfmlValue::Struct(s) = &meta else { unreachable!() };
        let Some(CfmlValue::Array(params)) = s.get("parameters") else { unreachable!() };
        let (a, b) = params.with_read(|v| (v[0].clone(), v[1].clone()));
        let get = |p: &CfmlValue, k: &str| -> crate::cfmstr::CfmString {
            let CfmlValue::Struct(ps) = p else { unreachable!() };
            let Some(CfmlValue::String(st)) = ps.get(k) else { unreachable!() };
            st
        };
        assert_eq!(get(&a, "type").as_str(), "any");
        assert!(get(&a, "type").ptr_eq(&get(&b, "type")), "values must share one Arc");
        assert!(get(&a, "name").ptr_eq(&get(&b, "name")));
    }
}
