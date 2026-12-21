//! Which `CfmlArray`s stand for Java *primitive* arrays (`int[]`, `long[]`,
//! `double[]`). CFML arrays carry no element type, so `javaCast("int[]", …)`
//! records the new array's identity here and `Arrays.stream` reads it back to
//! choose `IntStream` over `Stream`. The `Weak` pins the allocation so an
//! address cannot be recycled while listed; dead entries are pruned on insert.

use crate::dynamic::{CfmlArray, PlRwLockVec};
use std::sync::{Mutex, OnceLock, Weak};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrimArrayKind {
    Int,
    Long,
    Double,
}

type Entry = (Weak<PlRwLockVec>, usize, PrimArrayKind);
static REG: OnceLock<Mutex<Vec<Entry>>> = OnceLock::new();

pub fn mark(a: &CfmlArray, kind: PrimArrayKind) {
    let reg = REG.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(mut g) = reg.lock() {
        let addr = a.backing_ptr();
        g.retain(|(w, ad, _)| w.strong_count() > 0 && *ad != addr);
        g.push((a.weak_backing(), addr, kind));
    }
}

pub fn kind_of(a: &CfmlArray) -> Option<PrimArrayKind> {
    let g = REG.get()?.lock().ok()?;
    let addr = a.backing_ptr();
    g.iter()
        .find(|(w, ad, _)| *ad == addr && w.strong_count() > 0)
        .map(|(_, _, k)| *k)
}
