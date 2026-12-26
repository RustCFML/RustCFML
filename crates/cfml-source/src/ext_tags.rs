//! The names of the CFML tags that loaded extensions declare (GH #560).
//!
//! The `<cfX>` form lowers any tag the engine does not implement, whatever is
//! loaded. The script forms (`x a=1;`, `x a=1 { }`, `cfX( a=1 ) { }`) cannot:
//! `gauge value="7";` is only a tag statement if something declares `gauge`, and
//! the parser would otherwise read it as a bare name followed by assignments.
//! So the parser consults this set, which an extension fills when it loads.
//!
//! Compiled code now depends on the set, so the disk bytecode cache key folds in
//! [`digest`].

use std::collections::BTreeMap;
use std::sync::RwLock;

/// Declared tag name (lower case, no `cf`) -> the extension module that declared it.
static DECLARED: RwLock<BTreeMap<String, String>> = RwLock::new(BTreeMap::new());

/// Record tag names (without the `cf` prefix) declared by the loaded extension `module`.
pub fn register<'a>(module: &str, names: impl IntoIterator<Item = &'a str>) {
    let mut set = DECLARED.write().unwrap_or_else(|p| p.into_inner());
    for n in names {
        set.insert(n.to_ascii_lowercase(), module.to_string());
    }
}

/// Does a loaded extension declare the tag `bare` (no `cf` prefix, any case)?
pub fn is_declared(bare: &str) -> bool {
    let set = DECLARED.read().unwrap_or_else(|p| p.into_inner());
    !set.is_empty() && set.contains_key(&bare.to_ascii_lowercase())
}

/// The loaded extension that declares the tag `bare`, if one does.
pub fn provider(bare: &str) -> Option<String> {
    let set = DECLARED.read().unwrap_or_else(|p| p.into_inner());
    set.get(&bare.to_ascii_lowercase()).cloned()
}

/// A stable digest of the declared names; `0` when none are declared.
pub fn digest() -> u64 {
    let set = DECLARED.read().unwrap_or_else(|p| p.into_inner());
    if set.is_empty() {
        return 0;
    }
    let mut h: u64 = 0xcbf29ce484222325;
    for n in set.keys() {
        for b in n.bytes().chain(std::iter::once(b',')) {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}
