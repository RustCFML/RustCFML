//! The VM's page-global map: a shared, never-written base of builtin function
//! values plus a per-VM map of everything the page itself stores.
//!
//! Every request VM starts with the same ~730 builtin function values in
//! `globals`. Cloning that map into each VM, then freeing it, was a large share
//! of a small request. `Globals` keeps those values behind an `Arc` and gives
//! each VM its own `own` map for what the page writes.
//!
//! It must be indistinguishable from the plain `ValueMap` it replaces:
//!
//! * `get`, `contains_key` and `insert` are answered by the overlay (own map
//!   first, then the base), with no copy.
//! * Anything the overlay cannot answer exactly — a removal of, a mutable
//!   reference to, or an `entry` for a key the base also holds — first
//!   **materializes** a full owned map (`base` cloned, then `own` applied on top,
//!   which is what the old map held, in the old order) and works on that. After
//!   that the VM no longer shares anything, exactly as before.
//! * Removing or borrowing a key the base does NOT hold (`thread`, `cfthread`,
//!   component templates: the common cases) works on `own` directly.
//!
//! The base is never mutated, so one VM cannot change what another sees. The
//! differential test in `tests/globals_overlay.rs` replays long random operation
//! sequences against a plain `ValueMap` and compares every observable result.

use cfml_common::dynamic::{CfmlValue, IntoKey, ProbeKey, ValueMap};
use cfml_common::key::Key;
use std::sync::Arc;

#[derive(Default)]
pub struct Globals {
    /// Shared builtin function values; `None` once materialized (or never set).
    base: Option<Arc<ValueMap>>,
    /// Everything this VM stored. While `base` is `Some` it holds only keys the
    /// page wrote (a key present in both reads as `own`'s value).
    own: ValueMap,
    /// How many keys of `own` are ALSO in `base` (the page shadowed a builtin).
    /// Only `insert` can add one while shared, and materializing drops the base,
    /// so this only grows until `full_mut` resets it. It makes `len` O(1).
    shadowed: usize,
}

impl Globals {
    pub fn new() -> Self {
        Self::default()
    }

    /// A map that starts as exactly the contents of `base`, shared.
    pub fn shared(base: Arc<ValueMap>) -> Self {
        Self { base: Some(base), own: ValueMap::default(), shadowed: 0 }
    }

    /// True while this map still reads through a shared base.
    pub fn is_shared(&self) -> bool {
        self.base.is_some()
    }

    #[inline]
    fn in_base(&self, key: &cfml_common::key::KeyRef<'_>) -> bool {
        match &self.base {
            Some(b) => b.contains_key(*key),
            None => false,
        }
    }

    /// Turn the overlay into one full owned map and return it. A no-op (beyond
    /// the borrow) when nothing is shared.
    pub fn full_mut(&mut self) -> &mut ValueMap {
        if let Some(base) = self.base.take() {
            let mut merged: ValueMap = (*base).clone();
            let own = std::mem::take(&mut self.own);
            for (k, v) in own {
                merged.insert(k, v);
            }
            self.own = merged;
            self.shadowed = 0;
        }
        &mut self.own
    }

    /// The whole map as an owned `ValueMap` (same contents and order the old
    /// plain map held). Copies; does not change this map.
    pub fn to_value_map(&self) -> ValueMap {
        match &self.base {
            None => self.own.clone(),
            Some(base) => {
                let mut merged: ValueMap = (**base).clone();
                for (k, v) in self.own.iter() {
                    merged.insert(k.clone(), v.clone());
                }
                merged
            }
        }
    }

    /// Only what this VM stored itself, without the shared builtin values. For
    /// callers that skip builtin function values anyway.
    pub fn own_entries(&self) -> &ValueMap {
        &self.own
    }

    pub fn get(&self, key: impl ProbeKey) -> Option<&CfmlValue> {
        let k = key.probe();
        if let Some(v) = self.own.get(k) {
            return Some(v);
        }
        self.base.as_ref().and_then(|b| b.get(k))
    }

    pub fn contains_key(&self, key: impl ProbeKey) -> bool {
        let k = key.probe();
        self.own.contains_key(k) || self.in_base(&k)
    }

    /// Insert into this VM's own map; the shared base is never written. Returns
    /// the previous value like `ValueMap::insert`.
    pub fn insert(&mut self, key: impl IntoKey, value: CfmlValue) -> Option<CfmlValue> {
        match &self.base {
            None => self.own.insert(key, value),
            Some(base) => {
                let key: Key = key.into_key();
                let prev = self.own.insert(key.clone(), value);
                if prev.is_none() {
                    if let Some(b) = base.get(&key) {
                        self.shadowed += 1;
                        return Some(b.clone());
                    }
                }
                prev
            }
        }
    }

    pub fn get_mut(&mut self, key: impl ProbeKey) -> Option<&mut CfmlValue> {
        let k = key.probe();
        // The page's own value (it shadows the base's) is the one reads see.
        if self.own.contains_key(k) {
            return self.own.get_mut(k);
        }
        // Only the shared base holds it: a `&mut` into it needs a private copy.
        if self.in_base(&k) {
            return self.full_mut().get_mut(k);
        }
        None
    }

    pub fn entry(&mut self, key: impl IntoKey) -> indexmap::map::Entry<'_, Key, CfmlValue> {
        let key: Key = key.into_key();
        if self.in_base(&key.probe()) {
            self.full_mut();
        }
        self.own.entry(key)
    }

    pub fn shift_remove(&mut self, key: impl ProbeKey) -> Option<CfmlValue> {
        let k = key.probe();
        if self.in_base(&k) {
            return self.full_mut().shift_remove(k);
        }
        self.own.shift_remove(k)
    }

    /// Number of distinct keys, as the plain map would report.
    pub fn len(&self) -> usize {
        match &self.base {
            None => self.own.len(),
            Some(b) => b.len() + self.own.len() - self.shadowed,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.base.as_ref().map_or(true, |b| b.is_empty()) && self.own.is_empty()
    }

    /// First entry whose key equals `name` ignoring ASCII case (the legacy
    /// "scan the whole map" fallback). The own map is checked first: a key in
    /// both is one entry in the plain map, holding the page's value.
    pub fn find_ci(&self, name: &str) -> Option<&CfmlValue> {
        self.own
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
            .or_else(|| {
                self.base.as_ref().and_then(|b| {
                    b.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v)
                })
            })
    }

    /// Every value, base first then the page's, as the plain map yielded them
    /// (a shadowed key yields the page's value once, in the base's position).
    pub fn values_cloned(&self) -> Vec<CfmlValue> {
        self.to_value_map().values().cloned().collect()
    }
}

impl From<ValueMap> for Globals {
    fn from(own: ValueMap) -> Self {
        Self { base: None, own, shadowed: 0 }
    }
}
