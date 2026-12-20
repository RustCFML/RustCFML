//! `Globals` (shared base + per-VM overlay) must be indistinguishable from the
//! plain `ValueMap` it replaced, and must never write through the shared base.
//!
//! The differential tests replay long deterministic pseudo-random operation
//! sequences against both a `Globals` and a plain `ValueMap` model and compare
//! every returned value, then the full contents and ORDER of the map.

use cfml_common::dynamic::{CfmlValue, ValueMap};
use cfml_vm::Globals;
use std::sync::Arc;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const BASE_NAMES: &[&str] = &["len", "writeOutput", "uCase", "arrayAppend", "GetContextRoot", "structKeyExists", "listFind", "dump"];
const PAGE_NAMES: &[&str] = &["thread", "cfthread", "url", "form", "x1", "x2", "X3", "myComponent"];

fn base_map() -> ValueMap {
    let mut m = ValueMap::default();
    for (i, n) in BASE_NAMES.iter().enumerate() {
        m.insert(n.to_string(), CfmlValue::Int(1000 + i as i64));
    }
    m
}

/// A random spelling of a random key (base-named or page-named), random case.
fn key(rng: &mut Rng) -> String {
    let pool = if rng.below(2) == 0 { BASE_NAMES } else { PAGE_NAMES };
    let name = pool[rng.below(pool.len())];
    match rng.below(3) {
        0 => name.to_string(),
        1 => name.to_lowercase(),
        _ => name.to_uppercase(),
    }
}

fn val(v: Option<&CfmlValue>) -> Option<String> {
    v.map(|v| v.as_string())
}

fn contents(m: &ValueMap) -> Vec<(String, String)> {
    m.iter().map(|(k, v)| (k.as_str().to_string(), v.as_string())).collect()
}

fn check_full(step: usize, g: &Globals, model: &ValueMap) {
    let full = g.to_value_map();
    assert_eq!(contents(&full), contents(model), "contents/order diverged at step {step}");
    assert_eq!(g.len(), model.len(), "len at step {step}");
    assert_eq!(g.is_empty(), model.is_empty(), "is_empty at step {step}");
    let got: Vec<String> = g.values_cloned().iter().map(|v| v.as_string()).collect();
    let want: Vec<String> = model.values().map(|v| v.as_string()).collect();
    assert_eq!(got, want, "values at step {step}");
}

fn step_once(rng: &mut Rng, step: usize, g: &mut Globals, model: &mut ValueMap) {
    let k = key(rng);
    let n = rng.next() as i64 % 100_000;
    match rng.below(9) {
        0 => {
            let a = g.insert(k.clone(), CfmlValue::Int(n)).map(|v| v.as_string());
            let b = model.insert(k.clone(), CfmlValue::Int(n)).map(|v| v.as_string());
            assert_eq!(a, b, "insert({k}) previous value at step {step}");
        }
        1 => assert_eq!(val(g.get(k.as_str())), val(model.get(k.as_str())), "get({k}) at step {step}"),
        2 => assert_eq!(g.contains_key(k.as_str()), model.contains_key(k.as_str()), "contains_key({k}) at step {step}"),
        3 => {
            let a = g.get_mut(k.as_str()).map(|v| {
                *v = CfmlValue::Int(n);
                true
            });
            let b = model.get_mut(k.as_str()).map(|v| {
                *v = CfmlValue::Int(n);
                true
            });
            assert_eq!(a, b, "get_mut({k}) presence at step {step}");
        }
        4 => {
            let a = g.entry(k.clone()).or_insert(CfmlValue::Int(n)).as_string();
            let b = model.entry(k.clone()).or_insert(CfmlValue::Int(n)).as_string();
            assert_eq!(a, b, "entry({k}).or_insert at step {step}");
        }
        5 => {
            let a = g.shift_remove(k.as_str()).map(|v| v.as_string());
            let b = model.shift_remove(k.as_str()).map(|v| v.as_string());
            assert_eq!(a, b, "shift_remove({k}) at step {step}");
        }
        6 => {
            let a = val(g.find_ci(&k.to_lowercase()));
            let b = model
                .iter()
                .find(|(mk, _)| mk.eq_ignore_ascii_case(&k))
                .map(|(_, v)| v.as_string());
            assert_eq!(a, b, "find_ci({k}) at step {step}");
        }
        7 => assert_eq!(g.len(), model.len(), "len at step {step}"),
        _ => check_full(step, g, model),
    }
}

#[test]
fn matches_a_plain_value_map_over_random_operation_sequences() {
    for seed in 1..=300u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
        let base = Arc::new(base_map());
        let mut g = Globals::shared(base.clone());
        let mut model = base_map();
        check_full(0, &g, &model);
        for step in 1..=200 {
            step_once(&mut rng, step, &mut g, &mut model);
        }
        check_full(201, &g, &model);
        // The shared base itself was never written.
        assert_eq!(contents(&base), contents(&base_map()), "seed {seed}: the shared base changed");
    }
}

#[test]
fn vms_sharing_one_base_never_see_each_others_writes() {
    for seed in 1..=100u64 {
        let mut rng = Rng(seed.wrapping_mul(0xD1B54A32D192ED03) | 1);
        let base = Arc::new(base_map());
        let (mut ga, mut gb) = (Globals::shared(base.clone()), Globals::shared(base.clone()));
        let (mut ma, mut mb) = (base_map(), base_map());
        for step in 1..=300 {
            // Interleave the two VMs' operations on the one base.
            if rng.below(2) == 0 {
                step_once(&mut rng, step, &mut ga, &mut ma);
            } else {
                step_once(&mut rng, step, &mut gb, &mut mb);
            }
        }
        check_full(301, &ga, &ma);
        check_full(302, &gb, &mb);
        assert_eq!(contents(&base), contents(&base_map()), "seed {seed}: the shared base changed");
    }
}

#[test]
fn reads_and_inserts_do_not_copy_the_base() {
    let base = Arc::new(base_map());
    let mut g = Globals::shared(base.clone());
    g.insert("thread".to_string(), CfmlValue::Int(1));
    g.insert("x1".to_string(), CfmlValue::Int(2));
    assert!(g.get("LEN").is_some());
    assert!(g.contains_key("writeoutput"));
    assert!(g.find_ci("UCASE").is_some());
    g.shift_remove("thread"); // a page key: no base entry, no copy
    assert!(g.get_mut("x1").is_some());
    assert!(g.is_shared(), "page-only operations must leave the base shared");
    g.shift_remove("len"); // a base key: takes a private copy
    assert!(!g.is_shared());
    assert!(g.get("len").is_none());
    assert!(base.get("len").is_some(), "the shared base must keep its entry");
}
