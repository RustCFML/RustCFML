//! `java.util.stream` — `Stream`, `IntStream`, `LongStream`, `DoubleStream`,
//! `Stream.Builder`, `Collectors`, the `*SummaryStatistics` classes, and the
//! `java.util.Arrays` entry points that feed them (`Arrays.stream`).
//!
//! This is the engine under ColdBox's `cbstreams` module (and through it
//! TestBox's CodeBrowser). Elements are `CfmlValue`s; the lambdas are CFML
//! closures or `createDynamicProxy` wrappers (cbproxies), invoked through
//! [`CfmlVirtualMachine::js_call`], the same functional-interface bridge the `Optional` and
//! executor shims use.
//!
//! # Laziness
//!
//! A stream is a *recorded pipeline* — a source plus a list of stages — held in
//! a [`StreamHandle`] (a `NativeObject` inside the shim struct). Nothing runs
//! until a terminal operation, which drives the pipeline **push-style, one
//! element at a time**: the source yields an element, it travels through every
//! stage (so `peek`/`map` side effects interleave per element exactly as in
//! Java) and into the terminal sink. Consequences, all as in Java:
//!
//! * `generate`/`iterate` + `limit`: the source is not pulled again once
//!   `limit` is satisfied (the supplier runs exactly `n` times);
//! * `findFirst`/`anyMatch`/`allMatch`/`noneMatch` stop the drive;
//! * `sorted` is a barrier (buffers, then flushes downstream);
//! * `onClose` handlers run on `close()`, never on a terminal operation;
//! * reuse of a linked/consumed stream throws `IllegalStateException`;
//! * `count()` of a SIZED pipeline (array/range source, size-preserving stages
//!   only) does not run the stages, as on JDK 9+ (so `peek` is skipped).
//!
//! `parallel()`/`parallelStream()` execute **sequentially**; `isParallel()`
//! reports what was requested (docs/known-issues.md).

use super::*;
use cfml_common::dynamic::CfmlNative;
use std::cmp::Ordering;
use std::collections::HashSet as StdHashSet;
use std::sync::{Arc as StdArc, Mutex};

pub(crate) const STREAM_CLASS: &str = "java.util.stream.stream";
pub(crate) const INT_STREAM_CLASS: &str = "java.util.stream.intstream";
pub(crate) const LONG_STREAM_CLASS: &str = "java.util.stream.longstream";
pub(crate) const DOUBLE_STREAM_CLASS: &str = "java.util.stream.doublestream";
const BUILDER_CLASS: &str = "java.util.stream.stream$builder";
const COLLECTORS_CLASS: &str = "java.util.stream.collectors";
const COLLECTOR_CLASS: &str = "java.util.stream.collector";
const ARRAYS_CLASS: &str = "java.util.arrays";
const INT_STATS_CLASS: &str = "java.util.intsummarystatistics";
const LONG_STATS_CLASS: &str = "java.util.longsummarystatistics";
const DOUBLE_STATS_CLASS: &str = "java.util.doublesummarystatistics";

/// Is `class` (lowercased) one of the classes this module serves?
pub(crate) fn handles(class: &str) -> bool {
    matches!(
        class,
        STREAM_CLASS
            | INT_STREAM_CLASS
            | LONG_STREAM_CLASS
            | DOUBLE_STREAM_CLASS
            | BUILDER_CLASS
            | COLLECTORS_CLASS
            | COLLECTOR_CLASS
            | ARRAYS_CLASS
            | INT_STATS_CLASS
            | LONG_STATS_CLASS
            | DOUBLE_STATS_CLASS
    )
}

/// `createObject("java", name)` for one of ours: the static-method holder.
pub(crate) fn construct(class: &str) -> Option<CfmlValue> {
    if !handles(class) || class == COLLECTOR_CLASS || class == BUILDER_CLASS {
        return None;
    }
    let mut m = crate::shim_util::shim(class);
    if let Some(n) = display_name(class) {
        m.insert("__class_name".to_string(), CfmlValue::string(n));
    }
    Some(CfmlValue::strukt(m))
}

fn display_name(class: &str) -> Option<&'static str> {
    Some(match class {
        STREAM_CLASS => "java.util.stream.ReferencePipeline",
        INT_STREAM_CLASS => "java.util.stream.IntPipeline",
        LONG_STREAM_CLASS => "java.util.stream.LongPipeline",
        DOUBLE_STREAM_CLASS => "java.util.stream.DoublePipeline",
        COLLECTORS_CLASS => "java.util.stream.Collectors",
        ARRAYS_CLASS => "java.util.Arrays",
        INT_STATS_CLASS => "java.util.IntSummaryStatistics",
        LONG_STATS_CLASS => "java.util.LongSummaryStatistics",
        DOUBLE_STATS_CLASS => "java.util.DoubleSummaryStatistics",
        _ => return None,
    })
}

// ───────────────────────── errors ─────────────────────────

fn jerr(class: &str, msg: impl Into<String>) -> CfmlError {
    CfmlError::new(msg.into(), CfmlErrorType::Custom(class.to_string()))
}
fn ise(msg: &str) -> CfmlError {
    jerr("java.lang.IllegalStateException", msg)
}
fn already_used() -> CfmlError {
    ise("stream has already been operated upon or closed")
}
fn npe(msg: &str) -> CfmlError {
    jerr("java.lang.NullPointerException", msg)
}
fn iae(msg: impl Into<String>) -> CfmlError {
    jerr("java.lang.IllegalArgumentException", msg)
}
fn no_such_method(class: &str, method: &str) -> CfmlError {
    jerr(
        "java.lang.NoSuchMethodException",
        format!("No matching method for {}.{} found.", class, method),
    )
}
fn class_cast(v: &CfmlValue, to: &str) -> CfmlError {
    jerr(
        "java.lang.ClassCastException",
        format!("class {} cannot be cast to class {}", java_type_name(v), to),
    )
}

fn java_type_name(v: &CfmlValue) -> &'static str {
    match v {
        CfmlValue::Int(_) => "java.lang.Long",
        CfmlValue::Double(_) => "java.lang.Double",
        CfmlValue::Bool(_) => "java.lang.Boolean",
        CfmlValue::String(_) => "java.lang.String",
        CfmlValue::Array(_) => "lucee.runtime.type.ArrayImpl",
        CfmlValue::Struct(_) => "lucee.runtime.type.StructImpl",
        _ => "java.lang.Object",
    }
}

// ───────────────────────── value helpers ─────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Obj,
    Int,
    Long,
    Double,
}

impl Kind {
    fn class(self) -> &'static str {
        match self {
            Kind::Obj => STREAM_CLASS,
            Kind::Int => INT_STREAM_CLASS,
            Kind::Long => LONG_STREAM_CLASS,
            Kind::Double => DOUBLE_STREAM_CLASS,
        }
    }
    fn of_class(class: &str) -> Kind {
        match class {
            INT_STREAM_CLASS => Kind::Int,
            LONG_STREAM_CLASS => Kind::Long,
            DOUBLE_STREAM_CLASS => Kind::Double,
            _ => Kind::Obj,
        }
    }
    fn prim(self) -> bool {
        self != Kind::Obj
    }
    fn optional_name(self) -> &'static str {
        match self {
            Kind::Int => "OptionalInt",
            Kind::Long => "OptionalLong",
            Kind::Double => "OptionalDouble",
            Kind::Obj => "Optional",
        }
    }
}

fn as_f64(v: &CfmlValue) -> Option<f64> {
    match v {
        CfmlValue::Int(i) => Some(*i as f64),
        CfmlValue::Double(d) => Some(*d),
        CfmlValue::TimeSpan(d) => Some(*d),
        CfmlValue::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn as_i64(v: &CfmlValue) -> Option<i64> {
    match v {
        CfmlValue::Int(i) => Some(*i),
        CfmlValue::Double(d) if d.is_finite() => Some(*d as i64),
        CfmlValue::TimeSpan(d) if d.is_finite() => Some(*d as i64),
        CfmlValue::String(s) => {
            let t = s.trim();
            t.parse::<i64>().ok().or_else(|| t.parse::<f64>().ok().map(|d| d as i64))
        }
        _ => None,
    }
}

/// Coerce to the element type of a primitive stream (Java's implicit
/// narrowing/widening at the lambda boundary).
fn coerce(kind: Kind, v: CfmlValue) -> Result<CfmlValue, CfmlError> {
    match kind {
        Kind::Obj => Ok(v),
        Kind::Int => as_i64(&v)
            .map(|i| CfmlValue::Int(i as i32 as i64))
            .ok_or_else(|| class_cast(&v, "java.lang.Number")),
        Kind::Long => as_i64(&v)
            .map(CfmlValue::Int)
            .ok_or_else(|| class_cast(&v, "java.lang.Number")),
        Kind::Double => as_f64(&v)
            .map(CfmlValue::Double)
            .ok_or_else(|| class_cast(&v, "java.lang.Number")),
    }
}

fn as_num_strict(v: &CfmlValue) -> Option<f64> {
    match v {
        CfmlValue::Int(i) => Some(*i as f64),
        CfmlValue::Double(d) => Some(*d),
        CfmlValue::TimeSpan(d) => Some(*d),
        _ => None,
    }
}

/// `Comparable.compareTo` for the values a CFML stream can hold.
fn compare_natural(a: &CfmlValue, b: &CfmlValue) -> Result<Ordering, CfmlError> {
    match (a, b) {
        (CfmlValue::Int(x), CfmlValue::Int(y)) => Ok(x.cmp(y)),
        (CfmlValue::String(x), CfmlValue::String(y)) => {
            Ok(x.encode_utf16().cmp(y.encode_utf16()))
        }
        (CfmlValue::Bool(x), CfmlValue::Bool(y)) => Ok(x.cmp(y)),
        (CfmlValue::DateTime(x), CfmlValue::DateTime(y)) => Ok(x.epoch_nanos().cmp(&y.epoch_nanos())),
        (CfmlValue::Null, _) | (_, CfmlValue::Null) => Err(npe("Cannot compare null")),
        _ => match (as_num_strict(a), as_num_strict(b)) {
            (Some(x), Some(y)) => Ok(x.partial_cmp(&y).unwrap_or_else(|| {
                match (x.is_nan(), y.is_nan()) {
                    (true, true) => Ordering::Equal,
                    (true, false) => Ordering::Greater,
                    _ => Ordering::Less,
                }
            })),
            _ => Err(class_cast(a, "java.lang.Comparable")),
        },
    }
}

/// Identity of an element for `distinct()` / set membership / grouping keys.
/// Numbers compare by value (CFML has one number type) but exactly, so large
/// integers do not collapse through `f64`; dates compare by instant (to the
/// nanosecond, not the `{ts ...}` string that drops milliseconds); binaries and
/// containers by content; queries and component instances by identity.
fn value_key(v: &CfmlValue) -> String {
    let mut out = String::new();
    write_key(v, &mut out, 0);
    out
}

fn num_key(d: f64, out: &mut String) {
    use std::fmt::Write;
    if d == 0.0 {
        out.push_str("n0");
    } else if d.is_finite() && d.fract() == 0.0 && d.abs() < 9.2e18 {
        let _ = write!(out, "n{}", d as i64);
    } else {
        let _ = write!(out, "n{}", d);
    }
}

fn write_key(v: &CfmlValue, out: &mut String, depth: usize) {
    use std::fmt::Write;
    match v {
        CfmlValue::Int(i) => {
            let _ = write!(out, "n{}", i);
        }
        CfmlValue::Double(d) | CfmlValue::TimeSpan(d) => num_key(*d, out),
        CfmlValue::Bool(b) => {
            let _ = write!(out, "b{}", b);
        }
        CfmlValue::Null => out.push('z'),
        CfmlValue::DateTime(d) => {
            let _ = write!(out, "d{}", d.epoch_nanos());
        }
        CfmlValue::Binary(b) => {
            out.push_str("x[");
            for byte in b.iter() {
                let _ = write!(out, "{:02x}", byte);
            }
            out.push(']');
        }
        CfmlValue::Array(a) if depth < 24 => {
            out.push_str("a[");
            for e in a.snapshot() {
                write_key(&e, out, depth + 1);
                out.push(',');
            }
            out.push(']');
        }
        CfmlValue::Struct(s) if depth < 24 => {
            let mut entries: Vec<(String, CfmlValue)> =
                s.snapshot().iter().map(|(k, v)| (k.to_lowercase(), v.clone())).collect();
            entries.sort_by(|x, y| x.0.cmp(&y.0));
            out.push_str("t{");
            for (k, e) in entries {
                let _ = write!(out, "{}:{}=", k.len(), k);
                write_key(&e, out, depth + 1);
                out.push(',');
            }
            out.push('}');
        }
        CfmlValue::Array(a) => {
            let _ = write!(out, "p{}", a.backing_ptr());
        }
        CfmlValue::Struct(s) => {
            let _ = write!(out, "p{}", s.backing_ptr());
        }
        CfmlValue::Query(q) => {
            let _ = write!(out, "q{}", q.backing_ptr());
        }
        #[cfg(feature = "component-instance")]
        CfmlValue::Instance(inst) => {
            let _ = write!(out, "i{}", std::sync::Arc::as_ptr(inst) as *const () as usize);
        }
        CfmlValue::Component(c) if depth < 24 => {
            let _ = write!(out, "c{}:", c.name);
            let mut entries: Vec<(String, CfmlValue)> =
                c.properties.iter().map(|(k, v)| (k.to_lowercase(), v.clone())).collect();
            entries.sort_by(|x, y| x.0.cmp(&y.0));
            for (k, e) in entries {
                let _ = write!(out, "{}:{}=", k.len(), k);
                write_key(&e, out, depth + 1);
                out.push(',');
            }
        }
        other => {
            let s = other.as_string();
            let _ = write!(out, "s{}:{}", s.len(), s);
        }
    }
}

/// Java's `Double.toString`.
pub(crate) fn java_double_string(d: f64) -> String {
    if d.is_nan() {
        return "NaN".into();
    }
    if d.is_infinite() {
        return if d > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if d == 0.0 {
        return if d.is_sign_negative() { "-0.0".into() } else { "0.0".into() };
    }
    let a = d.abs();
    if (1e-3..1e7).contains(&a) {
        let s = format!("{}", d);
        return if s.contains('.') { s } else { format!("{}.0", s) };
    }
    let s = format!("{:e}", d);
    let (mant, exp) = s.split_once('e').unwrap_or((&s, "0"));
    let mant = if mant.contains('.') { mant.to_string() } else { format!("{}.0", mant) };
    format!("{}E{}", mant, exp)
}

fn num_str(v: &CfmlValue) -> String {
    match v {
        CfmlValue::Double(d) => java_double_string(*d),
        other => other.as_string(),
    }
}

// ── Java HashMap / HashSet iteration order ──

fn java_hash(v: &CfmlValue) -> i32 {
    match v {
        CfmlValue::Int(i) => {
            if *i >= i32::MIN as i64 && *i <= i32::MAX as i64 {
                *i as i32
            } else {
                (*i ^ ((*i as u64) >> 32) as i64) as i32
            }
        }
        CfmlValue::Double(d) => {
            let b = if *d == 0.0 && !d.is_sign_negative() { 0u64 } else { d.to_bits() };
            (b ^ (b >> 32)) as i32
        }
        CfmlValue::Bool(b) => {
            if *b {
                1231
            } else {
                1237
            }
        }
        CfmlValue::Null => 0,
        other => {
            let mut h: i32 = 0;
            for u in other.as_string().encode_utf16() {
                h = h.wrapping_mul(31).wrapping_add(u as i32);
            }
            h
        }
    }
}

/// Order `items` (given in insertion order, keyed) the way a
/// `java.util.HashMap` / `HashSet` iterates them.
fn hash_order<T>(items: Vec<(CfmlValue, T)>) -> Vec<(CfmlValue, T)> {
    let n = items.len();
    let mut cap: usize = 16;
    while (n as f64) > 0.75 * cap as f64 {
        cap *= 2;
    }
    let mut keyed: Vec<(usize, usize, (CfmlValue, T))> = items
        .into_iter()
        .enumerate()
        .map(|(i, it)| {
            let h = java_hash(&it.0);
            let spread = (h as u32) ^ ((h as u32) >> 16);
            ((spread as usize) & (cap - 1), i, it)
        })
        .collect();
    keyed.sort_by_key(|(b, i, _)| (*b, *i));
    keyed.into_iter().map(|(_, _, it)| it).collect()
}

// The ONLY places that build the Java collection values a collector hands back.

/// A `java.util.List` (what `Collectors.toList()` returns) from its elements.
fn new_java_list(items: Vec<CfmlValue>) -> CfmlValue {
    crate::java_collections::new_array_list(items)
}

/// A `java.util.Set` (`Collectors.toSet()`): `items` are distinct, in insertion order.
fn new_java_set(items: Vec<CfmlValue>) -> CfmlValue {
    crate::java_collections::new_hash_set(items)
}

/// A `java.util.Map` (`groupingBy`/`toMap`) from entries in insertion order.
///
/// The map shim's keys are strings that ignore case, where Java's are exact.
/// Two entries it cannot tell apart are an error: storing them would drop one.
fn new_java_map(entries: Vec<(CfmlValue, CfmlValue)>) -> CfmlResult {
    let mut m = crate::shim_util::shim("java.util.linkedhashmap");
    for (k, v) in hash_order(entries) {
        let key = k.as_string();
        if let Some((held, _)) = m.get_key_value(key.as_str()) {
            return Err(CfmlError::runtime(format!(
                "The keys [{held}] and [{key}] are different in a java.util.Map but the same in RustCFML's, which ignores case and stores keys as strings. Collect under a key that differs in more than that."
            )));
        }
        m.insert(key, v);
    }
    Ok(CfmlValue::strukt(m))
}

/// Compensated double sum (`Collectors.sumWithCompensation`, JDK 17).
#[derive(Clone, Copy, Debug, Default)]
struct DSum {
    sum: f64,
    comp: f64,
    simple: f64,
}
impl DSum {
    fn add(&mut self, v: f64) {
        self.simple += v;
        let tmp = v - self.comp;
        let velvel = self.sum + tmp;
        self.comp = (velvel - self.sum) - tmp;
        self.sum = velvel;
    }
    fn get(&self) -> f64 {
        let tmp = self.sum - self.comp;
        if tmp.is_nan() && self.simple.is_infinite() {
            self.simple
        } else {
            tmp
        }
    }
}

// ───────────────────────── pipeline model ─────────────────────────

#[derive(Clone, Debug)]
enum Stage {
    /// `map` (same kind) or `mapToObj/Int/Long/Double` (`out`).
    Map(CfmlValue, Kind),
    /// `boxed` / `asLongStream` / `asDoubleStream`.
    Convert(Kind),
    FlatMap(CfmlValue),
    Filter(CfmlValue),
    Peek(CfmlValue),
    TakeWhile(CfmlValue),
    DropWhile(CfmlValue),
    Limit(i64),
    Skip(i64),
    Distinct,
    Sorted(Option<CfmlValue>),
}

#[derive(Debug)]
enum Source {
    Values(Vec<CfmlValue>),
    Range { from: i128, to: i128 },
    Generate(CfmlValue, Kind),
    Iterate { seed: CfmlValue, f: CfmlValue, has_next: Option<CfmlValue>, kind: Kind },
    /// Inputs in order. `concat(concat(a, b), c)` is flattened to one list at
    /// construction (see `concat`): a nested tree cost a native frame per level
    /// in every walker, so a long `s = Stream.concat(s, x)` loop aborted the process.
    Concat(Vec<Pipeline>, usize),
}

/// Deepest `Stream.concat` nesting accepted. A bare `concat(concat(a, b), c)`
/// is flattened (see `concat_source`), but a concat that carries stages of its
/// own (`concat(s.peek(f), x)`) stays a level of the tree, and every level costs
/// native frames in each walker, so an unbounded `s = Stream.concat(s.filter(f), x)`
/// loop aborted the process on stack overflow. Past this many levels `concat`
/// throws a catchable error.
const MAX_CONCAT_DEPTH: usize = 1_000;

#[derive(Debug)]
pub(crate) struct Pipeline {
    kind: Kind,
    src: Source,
    stages: Vec<Stage>,
}

/// State shared by every stage of one logical stream (Java keeps it on the
/// source stage): close handlers and the parallel flag.
#[derive(Debug, Default)]
struct Shared {
    closers: Mutex<Vec<CfmlValue>>,
    parallel: Mutex<bool>,
}

/// The Rust side of a stream shim: the pipeline (taken on first use, so a
/// second use is "already operated upon") and the shared close state.
#[derive(Debug)]
pub(crate) struct StreamHandle {
    pipe: Mutex<Option<Pipeline>>,
    shared: StdArc<Shared>,
}

impl CfmlNative for StreamHandle {
    fn class_name(&self) -> &str {
        "java.util.stream.Stream"
    }
    fn call_method(&mut self, name: &str, _args: Vec<CfmlValue>) -> CfmlResult {
        Err(CfmlError::runtime(format!("Stream.{}() is not callable directly", name)))
    }
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

type NativeRef = StdArc<std::sync::RwLock<dyn CfmlNative>>;

fn native_of(object: &CfmlValue, key: &str) -> Option<NativeRef> {
    match object {
        CfmlValue::Struct(s) => match s.get(key) {
            Some(CfmlValue::NativeObject(n)) => Some(n),
            _ => None,
        },
        _ => None,
    }
}

fn with_stream<R>(object: &CfmlValue, f: impl FnOnce(&StreamHandle) -> R) -> Option<R> {
    let n = native_of(object, "__pipe")?;
    let g = n.read().ok()?;
    let h = g.as_any()?.downcast_ref::<StreamHandle>()?;
    Some(f(h))
}

fn new_stream_shim(p: Pipeline, shared: StdArc<Shared>) -> CfmlValue {
    let class = p.kind.class();
    let mut m = crate::shim_util::shim(class);
    if let Some(n) = display_name(class) {
        m.insert("__class_name".to_string(), CfmlValue::string(n));
    }
    let h = StreamHandle { pipe: Mutex::new(Some(p)), shared };
    m.insert(
        "__pipe".to_string(),
        CfmlValue::NativeObject(StdArc::new(std::sync::RwLock::new(h))),
    );
    CfmlValue::strukt(m)
}

fn fresh_stream(p: Pipeline) -> CfmlValue {
    new_stream_shim(p, StdArc::new(Shared::default()))
}

fn values_stream(kind: Kind, vals: Vec<CfmlValue>) -> Result<CfmlValue, CfmlError> {
    let mut out = Vec::with_capacity(vals.len());
    for v in vals {
        out.push(coerce(kind, v)?);
    }
    Ok(fresh_stream(Pipeline { kind, src: Source::Values(out), stages: vec![] }))
}

/// Take the pipeline out of a stream shim: the stream is now linked/consumed.
fn take_pipeline(object: &CfmlValue) -> Result<(Pipeline, StdArc<Shared>), CfmlError> {
    with_stream(object, |h| {
        let p = h.pipe.lock().ok().and_then(|mut g| g.take());
        p.map(|p| (p, h.shared.clone()))
    })
    .flatten()
    .ok_or_else(already_used)
}

/// Intermediate op: take the pipeline, push a stage, hand back a NEW stream
/// sharing the close state. The receiver is linked and unusable.
fn chain(object: &CfmlValue, kind_out: Kind, stage: Stage) -> CfmlResult {
    let (mut p, shared) = take_pipeline(object)?;
    p.stages.push(stage);
    p.kind = kind_out;
    Ok(new_stream_shim(p, shared))
}

// ───────────────────────── execution ─────────────────────────

enum StageRun {
    Map(CfmlValue, Kind),
    Convert(Kind),
    FlatMap(CfmlValue),
    Filter(CfmlValue),
    Peek(CfmlValue),
    TakeWhile { f: CfmlValue, done: bool },
    DropWhile { f: CfmlValue, dropping: bool },
    Limit { left: i64 },
    Skip { left: i64 },
    Distinct(StdHashSet<String>),
    Sorted { cmp: Option<CfmlValue>, buf: Vec<CfmlValue> },
}

enum SrcRun {
    Values(std::vec::IntoIter<CfmlValue>),
    Range { cur: i128, to: i128 },
    Generate(CfmlValue, Kind),
    Iterate {
        prev: Option<CfmlValue>,
        seed: Option<CfmlValue>,
        f: CfmlValue,
        has_next: Option<CfmlValue>,
        kind: Kind,
        done: bool,
    },
    Concat(Vec<Runner>),
}

struct Runner {
    src: SrcRun,
    stages: Vec<StageRun>,
}

/// `Source::Concat` of `a` then `b`, splicing in either side that is itself a
/// bare concat (no stages of its own), so repeated `concat(s, x)` stays one flat list.
fn concat_source(a: Pipeline, b: Pipeline) -> Result<Source, CfmlError> {
    let mut parts: Vec<Pipeline> = Vec::new();
    // Levels below the new node: a spliced bare concat contributes its own depth,
    // any other input is one level.
    let mut depth = 1usize;
    for p in [a, b] {
        match p {
            Pipeline { src: Source::Concat(inner, d), stages, .. } if stages.is_empty() => {
                depth = depth.max(d);
                parts.extend(inner);
            }
            other => {
                depth = depth.max(1 + pipeline_depth(&other));
                parts.push(other);
            }
        }
    }
    if depth > MAX_CONCAT_DEPTH {
        return Err(CfmlError::runtime(format!(
            "Stream.concat: streams nested more than {} levels deep (a concat whose input has intermediate operations adds a level each time)",
            MAX_CONCAT_DEPTH
        )));
    }
    Ok(Source::Concat(parts, depth))
}

/// Concat nesting depth of a pipeline (0 when it is not a concat).
fn pipeline_depth(p: &Pipeline) -> usize {
    match &p.src {
        Source::Concat(_, d) => *d,
        _ => 0,
    }
}

fn runner_of(p: Pipeline) -> Runner {
    let src = match p.src {
        Source::Values(v) => SrcRun::Values(v.into_iter()),
        Source::Range { from, to } => SrcRun::Range { cur: from, to },
        Source::Generate(f, k) => SrcRun::Generate(f, k),
        Source::Iterate { seed, f, has_next, kind } => {
            SrcRun::Iterate { prev: None, seed: Some(seed), f, has_next, kind, done: false }
        }
        Source::Concat(ps, _) => SrcRun::Concat(ps.into_iter().map(runner_of).collect()),
    };
    let stages = p
        .stages
        .into_iter()
        .map(|s| match s {
            Stage::Map(f, k) => StageRun::Map(f, k),
            Stage::Convert(k) => StageRun::Convert(k),
            Stage::FlatMap(f) => StageRun::FlatMap(f),
            Stage::Filter(f) => StageRun::Filter(f),
            Stage::Peek(f) => StageRun::Peek(f),
            Stage::TakeWhile(f) => StageRun::TakeWhile { f, done: false },
            Stage::DropWhile(f) => StageRun::DropWhile { f, dropping: true },
            Stage::Limit(n) => StageRun::Limit { left: n },
            Stage::Skip(n) => StageRun::Skip { left: n },
            Stage::Distinct => StageRun::Distinct(StdHashSet::new()),
            Stage::Sorted(c) => StageRun::Sorted { cmp: c, buf: Vec::new() },
        })
        .collect();
    Runner { src, stages }
}

/// Is any stage at or after `i` asking the source to stop? (Java's
/// `Sink.cancellationRequested()` chain; a `sorted` barrier absorbs it.)
fn cancelled_from(stages: &[StageRun], i: usize) -> bool {
    for s in &stages[i.min(stages.len())..] {
        match s {
            StageRun::Sorted { .. } => return false,
            StageRun::Limit { left } if *left <= 0 => return true,
            StageRun::TakeWhile { done: true, .. } => return true,
            _ => {}
        }
    }
    false
}

type Emit<'a> = &'a mut dyn FnMut(&mut CfmlVirtualMachine, CfmlValue) -> Result<bool, CfmlError>;

/// Did `e` come from the component lacking the function `name` itself? An error
/// of the same shape raised from inside the method (it calling something else
/// that does not exist) must propagate, not trigger the SAM fallback.
fn is_missing_fn(e: &CfmlError, name: &str) -> bool {
    e.message
        .to_lowercase()
        .contains(&format!("has no function with name [{}]", name.to_lowercase()))
}

impl CfmlVirtualMachine {
    /// Invoke a functional-interface argument: a `createDynamicProxy` wrapper
    /// (its SAM method on the wrapped CFC) or a plain CFML closure.
    pub(crate) fn js_call(
        &mut self,
        f: &CfmlValue,
        args: Vec<CfmlValue>,
        loc: &ValueMap,
    ) -> CfmlResult {
        match f {
            CfmlValue::Struct(s) if s.contains_key("__dynamic_proxy") => {
                let target = s.get("__proxy_target").unwrap_or(CfmlValue::Null);
                let sam = s
                    .get("__proxy_method")
                    .map(|v| v.as_string())
                    .filter(|m| !m.is_empty())
                    .unwrap_or_else(|| "run".to_string());
                if let CfmlValue::Function(_) = target {
                    return self.call_function(&target, args, loc);
                }
                let mut a = args.clone();
                match self.call_member_function(&target, &sam, &mut a, None, loc) {
                    Err(e) if is_missing_fn(&e, &sam) => {
                        // A proxy declared for e.g. LongBinaryOperator around a CFC
                        // that only has `apply` (cbproxies' BinaryOperator): a
                        // single-method CFC can only be meant for its own method.
                        for alt in [
                            "apply", "test", "accept", "applyAsInt", "applyAsLong",
                            "applyAsDouble", "compare", "get", "run", "call",
                        ] {
                            if alt.eq_ignore_ascii_case(&sam) {
                                continue;
                            }
                            let mut a = args.clone();
                            match self.call_member_function(&target, alt, &mut a, None, loc) {
                                Err(e2) if is_missing_fn(&e2, alt) => continue,
                                other => return other,
                            }
                        }
                        Err(e)
                    }
                    other => other,
                }
            }
            CfmlValue::Function(_) => self.call_function(f, args, loc),
            CfmlValue::Null => Err(npe("functional interface argument is null")),
            other => Err(class_cast(other, "java.util.function.Function")),
        }
    }

    fn js_comparator(
        &mut self,
        cmp: &Option<CfmlValue>,
        a: &CfmlValue,
        b: &CfmlValue,
        loc: &ValueMap,
    ) -> Result<Ordering, CfmlError> {
        match cmp {
            None => compare_natural(a, b),
            Some(c) => {
                let r = self.js_call(c, vec![a.clone(), b.clone()], loc)?;
                let n = as_f64(&r).ok_or_else(|| class_cast(&r, "java.lang.Integer"))?;
                Ok(if n < 0.0 {
                    Ordering::Less
                } else if n > 0.0 {
                    Ordering::Greater
                } else {
                    Ordering::Equal
                })
            }
        }
    }

    /// Stable merge sort with a fallible, VM-calling comparator.
    fn js_sort(
        &mut self,
        mut right: Vec<CfmlValue>,
        cmp: &Option<CfmlValue>,
        loc: &ValueMap,
    ) -> Result<Vec<CfmlValue>, CfmlError> {
        if right.len() <= 1 {
            return Ok(right);
        }
        let half = right.len() / 2;
        let left: Vec<CfmlValue> = right.drain(..half).collect();
        let left = self.js_sort(left, cmp, loc)?;
        let right = self.js_sort(right, cmp, loc)?;
        let mut out = Vec::with_capacity(left.len() + right.len());
        let (mut li, mut ri) = (left.into_iter().peekable(), right.into_iter().peekable());
        loop {
            let take_right = match (li.peek(), ri.peek()) {
                (Some(a), Some(b)) => self.js_comparator(cmp, b, a, loc)? == Ordering::Less,
                (Some(_), None) => false,
                (None, Some(_)) => true,
                (None, None) => break,
            };
            out.push(if take_right { ri.next().unwrap() } else { li.next().unwrap() });
        }
        Ok(out)
    }

    fn next_source(
        &mut self,
        src: &mut SrcRun,
        loc: &ValueMap,
    ) -> Result<Option<CfmlValue>, CfmlError> {
        match src {
            SrcRun::Values(v) => Ok(v.next()),
            SrcRun::Range { cur, to } => {
                if *cur < *to {
                    let r = *cur;
                    *cur += 1;
                    Ok(Some(CfmlValue::Int(r as i64)))
                } else {
                    Ok(None)
                }
            }
            SrcRun::Generate(f, kind) => {
                let (f, kind) = (f.clone(), *kind);
                let v = self.js_call(&f, vec![], loc)?;
                Ok(Some(coerce(kind, v)?))
            }
            SrcRun::Iterate { prev, seed, f, has_next, kind, done } => {
                if *done {
                    return Ok(None);
                }
                let kind = *kind;
                let cur = match prev.take() {
                    None => seed.take().unwrap_or(CfmlValue::Null),
                    Some(p) => {
                        let f = f.clone();
                        self.js_call(&f, vec![p], loc)?
                    }
                };
                let cur = coerce(kind, cur)?;
                if let Some(h) = has_next.clone() {
                    if !self.js_call(&h, vec![cur.clone()], loc)?.is_true() {
                        *done = true;
                        return Ok(None);
                    }
                }
                *prev = Some(cur.clone());
                Ok(Some(cur))
            }
            SrcRun::Concat(..) => unreachable!("concat is driven, not pulled"),
        }
    }

    /// Push one element through `stages[i..]` into `emit`.
    /// `Ok(false)` means the drive should stop.
    fn push_stage(
        &mut self,
        stages: &mut [StageRun],
        i: usize,
        v: CfmlValue,
        loc: &ValueMap,
        emit: Emit,
    ) -> Result<bool, CfmlError> {
        if i == stages.len() {
            return emit(self, v);
        }
        enum Act {
            Pass(CfmlValue),
            Drop,
            Buffered,
            Stream(CfmlValue),
        }
        let act = match &mut stages[i] {
            StageRun::Map(f, k) => {
                let (f, k) = (f.clone(), *k);
                let r = self.js_call(&f, vec![v], loc)?;
                Act::Pass(coerce(k, r)?)
            }
            StageRun::Convert(k) => Act::Pass(coerce(*k, v)?),
            StageRun::Filter(f) => {
                let f = f.clone();
                if self.js_call(&f, vec![v.clone()], loc)?.is_true() {
                    Act::Pass(v)
                } else {
                    Act::Drop
                }
            }
            StageRun::Peek(f) => {
                let f = f.clone();
                self.js_call(&f, vec![v.clone()], loc)?;
                Act::Pass(v)
            }
            StageRun::TakeWhile { f, done } => {
                if *done {
                    Act::Drop
                } else {
                    let f = f.clone();
                    if self.js_call(&f, vec![v.clone()], loc)?.is_true() {
                        Act::Pass(v)
                    } else {
                        if let StageRun::TakeWhile { done, .. } = &mut stages[i] {
                            *done = true;
                        }
                        Act::Drop
                    }
                }
            }
            StageRun::DropWhile { f, dropping } => {
                if *dropping {
                    let f = f.clone();
                    if self.js_call(&f, vec![v.clone()], loc)?.is_true() {
                        Act::Drop
                    } else {
                        if let StageRun::DropWhile { dropping, .. } = &mut stages[i] {
                            *dropping = false;
                        }
                        Act::Pass(v)
                    }
                } else {
                    Act::Pass(v)
                }
            }
            StageRun::Limit { left } => {
                if *left > 0 {
                    *left -= 1;
                    Act::Pass(v)
                } else {
                    Act::Drop
                }
            }
            StageRun::Skip { left } => {
                if *left > 0 {
                    *left -= 1;
                    Act::Drop
                } else {
                    Act::Pass(v)
                }
            }
            StageRun::Distinct(seen) => {
                if seen.insert(value_key(&v)) {
                    Act::Pass(v)
                } else {
                    Act::Drop
                }
            }
            StageRun::Sorted { buf, .. } => {
                buf.push(v);
                Act::Buffered
            }
            StageRun::FlatMap(f) => {
                let f = f.clone();
                Act::Stream(self.js_call(&f, vec![v], loc)?)
            }
        };
        match act {
            Act::Pass(v) => {
                self.push_stage(stages, i + 1, v, loc, emit)
            }
            Act::Drop => Ok(true),
            Act::Buffered => Ok(true),
            Act::Stream(s) => {
                if matches!(s, CfmlValue::Null) {
                    return Ok(true);
                }
                if native_of(&s, "__pipe").is_none() {
                    return Err(class_cast(&s, "java.util.stream.BaseStream"));
                }
                let (p, shared) = take_pipeline(&s)?;
                let mut inner = runner_of(p);
                // `hard`: the terminal asked to stop. The inner stream's own
                // limit/takeWhile only ends that inner stream, never the outer one.
                let mut hard = false;
                let r = {
                    let st = &mut *stages;
                    let hard = &mut hard;
                    let mut sink = |vm: &mut CfmlVirtualMachine, x: CfmlValue| -> Result<bool, CfmlError> {
                        let r = vm.push_stage(st, i + 1, x, loc, emit)?;
                        if !r {
                            *hard = true;
                        }
                        Ok(r && !cancelled_from(st, i + 1))
                    };
                    self.drive(&mut inner, loc, &mut sink)
                };
                // The mapped stream is closed after its contents are used.
                let closed = self.run_close_handlers(&shared, loc);
                r?;
                closed?;
                Ok(!hard)
            }
        }
    }

    /// Run `r` to completion (or until `emit` says stop). `Ok(false)` = stopped.
    fn drive(&mut self, r: &mut Runner, loc: &ValueMap, emit: Emit) -> Result<bool, CfmlError> {
        let Runner { src, stages } = r;
        let mut go = true;
        match src {
            SrcRun::Concat(parts) => {
                for (i, part) in parts.iter_mut().enumerate() {
                    if i > 0 && !(go && !cancelled_from(stages, 0)) {
                        break;
                    }
                    let st = &mut *stages;
                    let mut hard = false;
                    let mut sink = |vm: &mut CfmlVirtualMachine, x: CfmlValue| -> Result<bool, CfmlError> {
                        let r = vm.push_stage(st, 0, x, loc, emit)?;
                        if !r {
                            hard = true;
                        }
                        Ok(r && !cancelled_from(st, 0))
                    };
                    self.drive(part, loc, &mut sink)?;
                    go = !hard;
                }
            }
            other => loop {
                if cancelled_from(stages, 0) {
                    break;
                }
                match self.next_source(other, loc)? {
                    None => break,
                    Some(v) => {
                        if !self.push_stage(stages, 0, v, loc, emit)? {
                            go = false;
                            break;
                        }
                    }
                }
            },
        }
        // end of input: flush barrier stages in order
        if go {
            for i in 0..stages.len() {
                let (cmp, buf) = match &mut stages[i] {
                    StageRun::Sorted { cmp, buf } => (cmp.clone(), std::mem::take(buf)),
                    _ => continue,
                };
                let sorted = self.js_sort(buf, &cmp, loc)?;
                for v in sorted {
                    if cancelled_from(stages, i + 1) {
                        break;
                    }
                    if !self.push_stage(stages, i + 1, v, loc, emit)? {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(go)
    }

    fn run_close_handlers(&mut self, shared: &Shared, loc: &ValueMap) -> Result<(), CfmlError> {
        let hs: Vec<CfmlValue> = match shared.closers.lock() {
            Ok(mut g) => std::mem::take(&mut *g),
            Err(_) => vec![],
        };
        let mut first: Option<CfmlError> = None;
        for h in hs {
            if let Err(e) = self.js_call(&h, vec![], loc) {
                first.get_or_insert(e);
            }
        }
        match first {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// Terminal drive: take the pipeline, run it into `sink`.
    fn terminal(&mut self, object: &CfmlValue, loc: &ValueMap, sink: Emit) -> Result<(), CfmlError> {
        let (p, _shared) = take_pipeline(object)?;
        let mut runner = runner_of(p);
        self.drive(&mut runner, loc, sink)?;
        Ok(())
    }

    fn collect_all(&mut self, object: &CfmlValue, loc: &ValueMap) -> Result<Vec<CfmlValue>, CfmlError> {
        let mut out = Vec::new();
        self.terminal(object, loc, &mut |_, v| {
            out.push(v);
            Ok(true)
        })?;
        Ok(out)
    }
}

// ───────────────────────── sizes (count() short-circuit) ─────────────────────────

fn known_size(p: &Pipeline) -> Option<i64> {
    let mut n: i64 = match &p.src {
        Source::Values(v) => v.len() as i64,
        Source::Range { from, to } => (*to - *from).max(0) as i64,
        Source::Concat(ps, _) => {
            let mut t: i64 = 0;
            for q in ps {
                t = t.checked_add(known_size(q)?)?;
            }
            t
        }
        Source::Generate(..) | Source::Iterate { .. } => return None,
    };
    for s in &p.stages {
        match s {
            Stage::Map(..) | Stage::Convert(_) | Stage::Peek(_) | Stage::Sorted(_) => {}
            Stage::Limit(l) => n = n.min(*l),
            Stage::Skip(k) => n = (n - *k).max(0),
            _ => return None,
        }
    }
    Some(n)
}

fn is_infinite(p: &Pipeline) -> bool {
    let src_inf = match &p.src {
        Source::Generate(..) => true,
        Source::Iterate { has_next, .. } => has_next.is_none(),
        Source::Concat(ps, _) => ps.iter().any(is_infinite),
        _ => false,
    };
    src_inf && !p.stages.iter().any(|s| matches!(s, Stage::Limit(_) | Stage::TakeWhile(_)))
}

// ───────────────────────── collectors ─────────────────────────

#[derive(Clone, Debug)]
enum Coll {
    ToList,
    ToSet,
    Joining { sep: String, prefix: String, suffix: String },
    Counting,
    Summing(Kind, CfmlValue),
    Averaging(Kind, CfmlValue),
    Summarizing(Kind, CfmlValue),
    MinMax { cmp: CfmlValue, max: bool },
    Mapping(CfmlValue, Box<Coll>),
    Filtering(CfmlValue, Box<Coll>),
    FlatMapping(CfmlValue, Box<Coll>),
    Reducing { identity: Option<CfmlValue>, mapper: Option<CfmlValue>, op: CfmlValue },
    AndThen(Box<Coll>, CfmlValue),
    Grouping { classifier: CfmlValue, down: Box<Coll> },
    Partitioning { pred: CfmlValue, down: Box<Coll> },
    ToMap { kf: CfmlValue, vf: CfmlValue, merge: Option<CfmlValue> },
}

#[derive(Debug)]
struct CollHandle(Coll);
impl CfmlNative for CollHandle {
    fn class_name(&self) -> &str {
        "java.util.stream.Collector"
    }
    fn call_method(&mut self, name: &str, _a: Vec<CfmlValue>) -> CfmlResult {
        Err(CfmlError::runtime(format!("Collector.{}() is not supported", name)))
    }
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

fn make_collector(c: Coll) -> CfmlValue {
    let mut m = crate::shim_util::shim(COLLECTOR_CLASS);
    m.insert(
        "__class_name".to_string(),
        CfmlValue::string("java.util.stream.Collectors$CollectorImpl"),
    );
    m.insert(
        "__coll".to_string(),
        CfmlValue::NativeObject(StdArc::new(std::sync::RwLock::new(CollHandle(c)))),
    );
    CfmlValue::strukt(m)
}

fn coll_of(v: &CfmlValue) -> Result<Coll, CfmlError> {
    let n = native_of(v, "__coll").ok_or_else(|| class_cast(v, "java.util.stream.Collector"))?;
    let g = n.read().map_err(|_| ise("collector lock poisoned"))?;
    g.as_any()
        .and_then(|a| a.downcast_ref::<CollHandle>())
        .map(|h| h.0.clone())
        .ok_or_else(|| class_cast(v, "java.util.stream.Collector"))
}

#[derive(Clone, Debug)]
struct Stats {
    kind: Kind,
    count: i64,
    sum_i: i64,
    ds: DSum,
    min_i: i64,
    max_i: i64,
    min_d: f64,
    max_d: f64,
}

impl Stats {
    fn new(kind: Kind) -> Self {
        let (min_i, max_i) = match kind {
            Kind::Int => (i32::MAX as i64, i32::MIN as i64),
            _ => (i64::MAX, i64::MIN),
        };
        Stats {
            kind,
            count: 0,
            sum_i: 0,
            ds: DSum::default(),
            min_i,
            max_i,
            min_d: f64::INFINITY,
            max_d: f64::NEG_INFINITY,
        }
    }
    fn accept(&mut self, v: &CfmlValue) {
        self.count += 1;
        if self.kind == Kind::Double {
            let d = as_f64(v).unwrap_or(0.0);
            self.ds.add(d);
            self.min_d = self.min_d.min(d);
            self.max_d = self.max_d.max(d);
        } else {
            let i = as_i64(v).unwrap_or(0);
            self.sum_i = self.sum_i.wrapping_add(i);
            self.min_i = self.min_i.min(i);
            self.max_i = self.max_i.max(i);
        }
    }
    fn sum(&self) -> CfmlValue {
        if self.kind == Kind::Double {
            CfmlValue::Double(self.ds.get())
        } else {
            CfmlValue::Int(self.sum_i)
        }
    }
    fn avg(&self) -> f64 {
        if self.count == 0 {
            return 0.0;
        }
        if self.kind == Kind::Double {
            self.ds.get() / self.count as f64
        } else {
            self.sum_i as f64 / self.count as f64
        }
    }
    fn min(&self) -> CfmlValue {
        if self.kind == Kind::Double {
            CfmlValue::Double(self.min_d)
        } else {
            CfmlValue::Int(self.min_i)
        }
    }
    fn max(&self) -> CfmlValue {
        if self.kind == Kind::Double {
            CfmlValue::Double(self.max_d)
        } else {
            CfmlValue::Int(self.max_i)
        }
    }
    fn to_java_string(&self) -> String {
        match self.kind {
            Kind::Double => format!(
                "DoubleSummaryStatistics{{count={}, sum={:.6}, min={:.6}, average={:.6}, max={:.6}}}",
                self.count,
                self.ds.get(),
                self.min_d,
                self.avg(),
                self.max_d
            ),
            k => format!(
                "{}SummaryStatistics{{count={}, sum={}, min={}, average={:.6}, max={}}}",
                if k == Kind::Int { "Int" } else { "Long" },
                self.count,
                self.sum_i,
                self.min_i,
                self.avg(),
                self.max_i
            ),
        }
    }
}

#[derive(Debug)]
struct StatsHandle(Mutex<Stats>);
impl CfmlNative for StatsHandle {
    fn class_name(&self) -> &str {
        "java.util.SummaryStatistics"
    }
    fn call_method(&mut self, name: &str, _a: Vec<CfmlValue>) -> CfmlResult {
        Err(CfmlError::runtime(format!("SummaryStatistics.{}() is not callable directly", name)))
    }
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

fn make_stats(s: Stats) -> CfmlValue {
    let class = match s.kind {
        Kind::Int => INT_STATS_CLASS,
        Kind::Long => LONG_STATS_CLASS,
        _ => DOUBLE_STATS_CLASS,
    };
    let mut m = crate::shim_util::shim(class);
    if let Some(n) = display_name(class) {
        m.insert("__class_name".to_string(), CfmlValue::string(n));
    }
    m.insert(
        "__stats".to_string(),
        CfmlValue::NativeObject(StdArc::new(std::sync::RwLock::new(StatsHandle(Mutex::new(s))))),
    );
    CfmlValue::strukt(m)
}

fn with_stats<R>(object: &CfmlValue, f: impl FnOnce(&mut Stats) -> R) -> Option<R> {
    let n = native_of(object, "__stats")?;
    let g = n.read().ok()?;
    let h = g.as_any()?.downcast_ref::<StatsHandle>()?;
    let mut s = h.0.lock().ok()?;
    Some(f(&mut s))
}

/// A running collector (Java's supplier + accumulator).
enum Acc {
    List(Vec<CfmlValue>),
    Set(Vec<(CfmlValue, ())>, StdHashSet<String>),
    Join { parts: Vec<String>, sep: String, prefix: String, suffix: String },
    Count(i64),
    Sum { kind: Kind, f: CfmlValue, i: i64, d: DSum },
    Avg { kind: Kind, f: CfmlValue, i: i64, d: DSum, n: i64 },
    Summ { f: CfmlValue, st: Stats },
    MinMax { cmp: CfmlValue, max: bool, best: Option<CfmlValue> },
    Mapping(CfmlValue, Box<Acc>),
    Filtering(CfmlValue, Box<Acc>),
    FlatMapping(CfmlValue, Box<Acc>),
    Reducing { mapper: Option<CfmlValue>, op: CfmlValue, acc: Option<CfmlValue>, has_identity: bool },
    AndThen(Box<Acc>, CfmlValue),
    Group {
        classifier: CfmlValue,
        down: Coll,
        groups: Vec<(CfmlValue, Acc)>,
        idx: std::collections::HashMap<String, usize>,
    },
    Partition { pred: CfmlValue, no: Box<Acc>, yes: Box<Acc> },
    ToMap {
        kf: CfmlValue,
        vf: CfmlValue,
        merge: Option<CfmlValue>,
        entries: Vec<(CfmlValue, CfmlValue)>,
        idx: std::collections::HashMap<String, usize>,
    },
}

impl Acc {
    fn new(c: &Coll) -> Acc {
        match c {
            Coll::ToList => Acc::List(vec![]),
            Coll::ToSet => Acc::Set(vec![], StdHashSet::new()),
            Coll::Joining { sep, prefix, suffix } => Acc::Join {
                parts: vec![],
                sep: sep.clone(),
                prefix: prefix.clone(),
                suffix: suffix.clone(),
            },
            Coll::Counting => Acc::Count(0),
            Coll::Summing(k, f) => Acc::Sum { kind: *k, f: f.clone(), i: 0, d: DSum::default() },
            Coll::Averaging(k, f) => {
                Acc::Avg { kind: *k, f: f.clone(), i: 0, d: DSum::default(), n: 0 }
            }
            Coll::Summarizing(k, f) => Acc::Summ { f: f.clone(), st: Stats::new(*k) },
            Coll::MinMax { cmp, max } => Acc::MinMax { cmp: cmp.clone(), max: *max, best: None },
            Coll::Mapping(f, d) => Acc::Mapping(f.clone(), Box::new(Acc::new(d))),
            Coll::Filtering(f, d) => Acc::Filtering(f.clone(), Box::new(Acc::new(d))),
            Coll::FlatMapping(f, d) => Acc::FlatMapping(f.clone(), Box::new(Acc::new(d))),
            Coll::Reducing { identity, mapper, op } => Acc::Reducing {
                mapper: mapper.clone(),
                op: op.clone(),
                acc: identity.clone(),
                has_identity: identity.is_some(),
            },
            Coll::AndThen(d, f) => Acc::AndThen(Box::new(Acc::new(d)), f.clone()),
            Coll::Grouping { classifier, down } => Acc::Group {
                classifier: classifier.clone(),
                down: (**down).clone(),
                groups: vec![],
                idx: Default::default(),
            },
            Coll::Partitioning { pred, down } => Acc::Partition {
                pred: pred.clone(),
                no: Box::new(Acc::new(down)),
                yes: Box::new(Acc::new(down)),
            },
            Coll::ToMap { kf, vf, merge } => Acc::ToMap {
                kf: kf.clone(),
                vf: vf.clone(),
                merge: merge.clone(),
                entries: vec![],
                idx: Default::default(),
            },
        }
    }
}

impl CfmlVirtualMachine {
    fn acc_accept(&mut self, a: &mut Acc, v: CfmlValue, loc: &ValueMap) -> Result<(), CfmlError> {
        match a {
            Acc::List(l) => l.push(v),
            Acc::Set(l, seen) => {
                if seen.insert(value_key(&v)) {
                    l.push((v, ()));
                }
            }
            Acc::Join { parts, .. } => parts.push(v.as_string()),
            Acc::Count(n) => *n += 1,
            Acc::Sum { kind, f, i, d } => {
                let r = self.js_call(&f.clone(), vec![v], loc)?;
                if *kind == Kind::Double {
                    d.add(as_f64(&r).ok_or_else(|| class_cast(&r, "java.lang.Number"))?);
                } else {
                    *i = i.wrapping_add(as_i64(&r).ok_or_else(|| class_cast(&r, "java.lang.Number"))?);
                    if *kind == Kind::Int {
                        *i = *i as i32 as i64;
                    }
                }
            }
            Acc::Avg { kind, f, i, d, n } => {
                let r = self.js_call(&f.clone(), vec![v], loc)?;
                *n += 1;
                if *kind == Kind::Double {
                    d.add(as_f64(&r).ok_or_else(|| class_cast(&r, "java.lang.Number"))?);
                } else {
                    *i = i.wrapping_add(as_i64(&r).ok_or_else(|| class_cast(&r, "java.lang.Number"))?);
                }
            }
            Acc::Summ { f, st } => {
                let r = self.js_call(&f.clone(), vec![v], loc)?;
                st.accept(&r);
            }
            Acc::MinMax { cmp, max, best } => {
                let nb = match best.take() {
                    None => v,
                    Some(b) => {
                        let o = self.js_comparator(&Some(cmp.clone()), &b, &v, loc)?;
                        let keep_b = if *max { o != Ordering::Less } else { o != Ordering::Greater };
                        if keep_b {
                            b
                        } else {
                            v
                        }
                    }
                };
                *best = Some(nb);
            }
            Acc::Mapping(f, d) => {
                let r = self.js_call(&f.clone(), vec![v], loc)?;
                self.acc_accept(d, r, loc)?;
            }
            Acc::Filtering(f, d) => {
                if self.js_call(&f.clone(), vec![v.clone()], loc)?.is_true() {
                    self.acc_accept(d, v, loc)?;
                }
            }
            Acc::FlatMapping(f, d) => {
                let s = self.js_call(&f.clone(), vec![v], loc)?;
                if !matches!(s, CfmlValue::Null) {
                    for x in self.collect_all(&s, loc)? {
                        self.acc_accept(d, x, loc)?;
                    }
                }
            }
            Acc::Reducing { mapper, op, acc, .. } => {
                let x = match mapper {
                    Some(m) => self.js_call(&m.clone(), vec![v], loc)?,
                    None => v,
                };
                let n = match acc.take() {
                    None => x,
                    Some(a0) => self.js_call(&op.clone(), vec![a0, x], loc)?,
                };
                *acc = Some(n);
            }
            Acc::AndThen(d, _) => self.acc_accept(d, v, loc)?,
            Acc::Group { classifier, down, groups, idx } => {
                let k = self.js_call(&classifier.clone(), vec![v.clone()], loc)?;
                if matches!(k, CfmlValue::Null) {
                    return Err(npe("element cannot be mapped to a null key"));
                }
                let ks = value_key(&k);
                let at = match idx.get(&ks) {
                    Some(i) => *i,
                    None => {
                        groups.push((k, Acc::new(down)));
                        idx.insert(ks, groups.len() - 1);
                        groups.len() - 1
                    }
                };
                self.acc_accept(&mut groups[at].1, v, loc)?;
            }
            Acc::Partition { pred, no, yes } => {
                if self.js_call(&pred.clone(), vec![v.clone()], loc)?.is_true() {
                    self.acc_accept(yes, v, loc)?;
                } else {
                    self.acc_accept(no, v, loc)?;
                }
            }
            Acc::ToMap { kf, vf, merge, entries, idx } => {
                let k = self.js_call(&kf.clone(), vec![v.clone()], loc)?;
                let val = self.js_call(&vf.clone(), vec![v], loc)?;
                if matches!(val, CfmlValue::Null) {
                    return Err(npe(""));
                }
                let ks = value_key(&k);
                match idx.get(&ks).copied() {
                    None => {
                        entries.push((k, val));
                        idx.insert(ks, entries.len() - 1);
                    }
                    Some(at) => match merge {
                        None => {
                            return Err(ise(&format!(
                                "Duplicate key {} (attempted merging values {} and {})",
                                k.as_string(),
                                entries[at].1.as_string(),
                                val.as_string()
                            )))
                        }
                        Some(m) => {
                            let old = entries[at].1.clone();
                            let m = m.clone();
                            entries[at].1 = self.js_call(&m, vec![old, val], loc)?;
                        }
                    },
                }
            }
        }
        Ok(())
    }

    fn acc_finish(&mut self, a: Acc, loc: &ValueMap) -> CfmlResult {
        Ok(match a {
            Acc::List(l) => new_java_list(l),
            Acc::Set(l, _) => new_java_set(l.into_iter().map(|(v, _)| v).collect()),
            Acc::Join { parts, sep, prefix, suffix } => {
                CfmlValue::string(format!("{}{}{}", prefix, parts.join(&sep), suffix))
            }
            Acc::Count(n) => CfmlValue::Int(n),
            Acc::Sum { kind, i, d, .. } => match kind {
                Kind::Double => CfmlValue::Double(d.get()),
                _ => CfmlValue::Int(i),
            },
            Acc::Avg { kind, i, d, n, .. } => CfmlValue::Double(if n == 0 {
                0.0
            } else if kind == Kind::Double {
                d.get() / n as f64
            } else {
                i as f64 / n as f64
            }),
            Acc::Summ { st, .. } => make_stats(st),
            Acc::MinMax { best, .. } => opt(Kind::Obj, best),
            Acc::Mapping(_, d) | Acc::Filtering(_, d) | Acc::FlatMapping(_, d) => {
                self.acc_finish(*d, loc)?
            }
            Acc::Reducing { acc, has_identity, .. } => {
                if has_identity {
                    acc.unwrap_or(CfmlValue::Null)
                } else {
                    opt(Kind::Obj, acc)
                }
            }
            Acc::AndThen(d, f) => {
                let r = self.acc_finish(*d, loc)?;
                self.js_call(&f, vec![r], loc)?
            }
            Acc::Group { groups, .. } => {
                let mut entries = Vec::new();
                for (k, g) in groups {
                    let v = self.acc_finish(g, loc)?;
                    entries.push((k, v));
                }
                new_java_map(entries)?
            }
            Acc::Partition { no, yes, .. } => {
                let n = self.acc_finish(*no, loc)?;
                let y = self.acc_finish(*yes, loc)?;
                let mut m = crate::shim_util::shim("java.util.linkedhashmap");
                m.insert("false".to_string(), n);
                m.insert("true".to_string(), y);
                CfmlValue::strukt(m)
            }
            Acc::ToMap { entries, .. } => new_java_map(entries)?,
        })
    }
}

// ───────────────────────── argument helpers ─────────────────────────

fn arg(args: &[CfmlValue], i: usize) -> CfmlValue {
    args.get(i).cloned().unwrap_or(CfmlValue::Null)
}

fn need(args: &[CfmlValue], i: usize, class: &str, method: &str) -> Result<CfmlValue, CfmlError> {
    args.get(i).cloned().ok_or_else(|| no_such_method(class, method))
}

fn opt(kind: Kind, v: Option<CfmlValue>) -> CfmlValue {
    let (present, val) = match v {
        Some(v) => (true, v),
        None => (false, CfmlValue::Null),
    };
    let o = java_shims::make_java_optional(present, val);
    if let CfmlValue::Struct(s) = &o {
        if kind.prim() {
            s.insert("__opt_name".to_string(), CfmlValue::string(kind.optional_name()));
        }
    }
    o
}

fn spread_varargs(args: Vec<CfmlValue>) -> Vec<CfmlValue> {
    if args.len() == 1 {
        if let CfmlValue::Array(a) = &args[0] {
            return a.snapshot();
        }
    }
    args
}

#[derive(Debug)]
struct BuilderHandle(Mutex<Option<Vec<CfmlValue>>>);
impl CfmlNative for BuilderHandle {
    fn class_name(&self) -> &str {
        "java.util.stream.Stream$Builder"
    }
    fn call_method(&mut self, name: &str, _a: Vec<CfmlValue>) -> CfmlResult {
        Err(CfmlError::runtime(format!("Stream.Builder.{}() is not callable directly", name)))
    }
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

fn builder_shim(kind: Kind) -> CfmlValue {
    let mut m = crate::shim_util::shim(BUILDER_CLASS);
    m.insert("__bkind".to_string(), CfmlValue::string(kind.class().to_string()));
    m.insert(
        "__class_name".to_string(),
        CfmlValue::string("java.util.stream.Streams$StreamBuilderImpl"),
    );
    m.insert(
        "__bvals".to_string(),
        CfmlValue::NativeObject(StdArc::new(std::sync::RwLock::new(BuilderHandle(Mutex::new(
            Some(vec![]),
        ))))),
    );
    CfmlValue::strukt(m)
}

// ───────────────────────── dispatch ─────────────────────────

impl CfmlVirtualMachine {
    /// Entry point from `call_member_function` for every class in [`handles`].
    pub(crate) fn handle_java_stream_method(
        &mut self,
        class: &str,
        method: &str,
        args: Vec<CfmlValue>,
        object: &CfmlValue,
        loc: &ValueMap,
    ) -> CfmlResult {
        let r = match class {
            COLLECTORS_CLASS => collectors_method(method, args),
            COLLECTOR_CLASS => Err(CfmlError::shim_unhandled(method)),
            ARRAYS_CLASS => arrays_method(method, args),
            BUILDER_CLASS => builder_method(method, args, object),
            INT_STATS_CLASS | LONG_STATS_CLASS | DOUBLE_STATS_CLASS => {
                stats_method(class, method, args, object)
            }
            _ => self.stream_method(class, method, args, object, loc),
        };
        match r {
            Err(e) if !e.is_shim_unhandled() => Err(self.wrap_error(e)),
            other => other,
        }
    }

    fn stream_method(
        &mut self,
        class: &str,
        method: &str,
        args: Vec<CfmlValue>,
        object: &CfmlValue,
        loc: &ValueMap,
    ) -> CfmlResult {
        let skind = Kind::of_class(class);
        let is_instance = native_of(object, "__pipe").is_some();
        // Static factories: callable on the class holder and, as in Java, also
        // through an instance.
        match method {
            "init" if !is_instance => return Ok(construct(class).unwrap_or(CfmlValue::Null)),
            "empty" => {
                return Ok(fresh_stream(Pipeline {
                    kind: skind,
                    src: Source::Values(vec![]),
                    stages: vec![],
                }))
            }
            "of" => return values_stream(skind, spread_varargs(args)),
            "ofnullable" if skind == Kind::Obj => {
                let v = arg(&args, 0);
                return values_stream(
                    Kind::Obj,
                    if matches!(v, CfmlValue::Null) { vec![] } else { vec![v] },
                );
            }
            "range" | "rangeclosed" if skind == Kind::Int || skind == Kind::Long => {
                let a = as_i64(&arg(&args, 0)).ok_or_else(|| no_such_method(class, method))?;
                let b = as_i64(&arg(&args, 1)).ok_or_else(|| no_such_method(class, method))?;
                let to = if method == "range" { b as i128 } else { b as i128 + 1 };
                return Ok(fresh_stream(Pipeline {
                    kind: skind,
                    src: Source::Range { from: a as i128, to },
                    stages: vec![],
                }));
            }
            "generate" => {
                let f = need(&args, 0, class, method)?;
                if matches!(f, CfmlValue::Null) {
                    return Err(npe(""));
                }
                return Ok(fresh_stream(Pipeline {
                    kind: skind,
                    src: Source::Generate(f, skind),
                    stages: vec![],
                }));
            }
            "iterate" => {
                let seed = coerce(skind, need(&args, 0, class, method)?)?;
                let (has_next, f) = if args.len() >= 3 {
                    (Some(arg(&args, 1)), arg(&args, 2))
                } else {
                    (None, need(&args, 1, class, method)?)
                };
                return Ok(fresh_stream(Pipeline {
                    kind: skind,
                    src: Source::Iterate { seed, f, has_next, kind: skind },
                    stages: vec![],
                }));
            }
            "concat" if args.len() == 2 => {
                let (pa, sa) = take_pipeline(&args[0])?;
                let (pb, sb) = take_pipeline(&args[1])?;
                // Closing the result closes both inputs.
                let shared = StdArc::new(Shared::default());
                for s in [&sa, &sb] {
                    if let (Ok(mut dst), Ok(mut src)) = (shared.closers.lock(), s.closers.lock()) {
                        dst.append(&mut src);
                    }
                }
                let par = sa.parallel.lock().map(|g| *g).unwrap_or(false)
                    || sb.parallel.lock().map(|g| *g).unwrap_or(false);
                if let Ok(mut g) = shared.parallel.lock() {
                    *g = par;
                }
                let kind = pa.kind;
                return Ok(new_stream_shim(
                    Pipeline { kind, src: concat_source(pa, pb)?, stages: vec![] },
                    shared,
                ));
            }
            "builder" if args.is_empty() => return Ok(builder_shim(skind)),
            _ => {}
        }
        if !is_instance {
            return Err(CfmlError::shim_unhandled(method));
        }
        let kind = with_stream(object, |h| {
            h.pipe.lock().ok().and_then(|g| g.as_ref().map(|p| p.kind))
        })
        .flatten()
        .unwrap_or(skind);
        let fnarg = |i: usize| -> Result<CfmlValue, CfmlError> {
            let f = need(&args, i, class, method)?;
            if matches!(f, CfmlValue::Null) {
                Err(npe(""))
            } else {
                Ok(f)
            }
        };
        match method {
            // ── intermediate ──
            "filter" => chain(object, kind, Stage::Filter(fnarg(0)?)),
            "map" => chain(object, kind, Stage::Map(fnarg(0)?, kind)),
            "peek" => chain(object, kind, Stage::Peek(fnarg(0)?)),
            "maptoobj" if kind.prim() => chain(object, Kind::Obj, Stage::Map(fnarg(0)?, Kind::Obj)),
            "maptoint" => chain(object, Kind::Int, Stage::Map(fnarg(0)?, Kind::Int)),
            "maptolong" => chain(object, Kind::Long, Stage::Map(fnarg(0)?, Kind::Long)),
            "maptodouble" => chain(object, Kind::Double, Stage::Map(fnarg(0)?, Kind::Double)),
            "boxed" if kind.prim() => chain(object, Kind::Obj, Stage::Convert(Kind::Obj)),
            "aslongstream" if kind == Kind::Int => {
                chain(object, Kind::Long, Stage::Convert(Kind::Long))
            }
            "asdoublestream" if kind == Kind::Int || kind == Kind::Long => {
                chain(object, Kind::Double, Stage::Convert(Kind::Double))
            }
            "flatmap" => chain(object, kind, Stage::FlatMap(fnarg(0)?)),
            "distinct" => chain(object, kind, Stage::Distinct),
            "sorted" => {
                let c = args.first().cloned().filter(|c| !matches!(c, CfmlValue::Null));
                if kind.prim() && c.is_some() {
                    return Err(no_such_method(class, method));
                }
                chain(object, kind, Stage::Sorted(c))
            }
            "limit" | "skip" => {
                let n = as_i64(&arg(&args, 0)).ok_or_else(|| no_such_method(class, method))?;
                if n < 0 {
                    return Err(iae(n.to_string()));
                }
                chain(object, kind, if method == "limit" { Stage::Limit(n) } else { Stage::Skip(n) })
            }
            "takewhile" => chain(object, kind, Stage::TakeWhile(fnarg(0)?)),
            "dropwhile" => chain(object, kind, Stage::DropWhile(fnarg(0)?)),
            // These return the SAME stream (the flag lives on the source stage).
            "sequential" | "parallel" | "unordered" => with_stream(object, |h| {
                if h.pipe.lock().map(|g| g.is_none()).unwrap_or(true) {
                    return Err(already_used());
                }
                if method != "unordered" {
                    if let Ok(mut g) = h.shared.parallel.lock() {
                        *g = method == "parallel";
                    }
                }
                Ok(object.clone())
            })
            .unwrap_or_else(|| Err(already_used())),
            "onclose" => {
                let f = fnarg(0)?;
                with_stream(object, |h| {
                    if h.pipe.lock().map(|g| g.is_none()).unwrap_or(true) {
                        return Err(already_used());
                    }
                    if let Ok(mut g) = h.shared.closers.lock() {
                        g.push(f);
                    }
                    Ok(object.clone())
                })
                .unwrap_or_else(|| Err(already_used()))
            }
            "isparallel" => Ok(CfmlValue::Bool(
                with_stream(object, |h| h.shared.parallel.lock().map(|g| *g).unwrap_or(false))
                    .unwrap_or(false),
            )),
            "close" => {
                let shared = with_stream(object, |h| {
                    if let Ok(mut g) = h.pipe.lock() {
                        g.take();
                    }
                    h.shared.clone()
                })
                .ok_or_else(already_used)?;
                self.run_close_handlers(&shared, loc)?;
                Ok(CfmlValue::Null)
            }
            // ── terminal ──
            "foreach" | "foreachordered" => {
                let f = fnarg(0)?;
                self.terminal(object, loc, &mut |vm, v| {
                    vm.js_call(&f, vec![v], loc)?;
                    Ok(true)
                })?;
                Ok(CfmlValue::Null)
            }
            "toarray" => Ok(CfmlValue::array(self.collect_all(object, loc)?)),
            "count" => {
                let (p, _s) = take_pipeline(object)?;
                if let Some(n) = known_size(&p) {
                    return Ok(CfmlValue::Int(n));
                }
                let mut runner = runner_of(p);
                let mut n = 0i64;
                self.drive(&mut runner, loc, &mut |_, _| {
                    n += 1;
                    Ok(true)
                })?;
                Ok(CfmlValue::Int(n))
            }
            "findfirst" | "findany" => {
                let mut found: Option<CfmlValue> = None;
                self.terminal(object, loc, &mut |_, v| {
                    found = Some(v);
                    Ok(false)
                })?;
                if matches!(found, Some(CfmlValue::Null)) {
                    return Err(npe(""));
                }
                Ok(opt(kind, found))
            }
            "anymatch" | "allmatch" | "nonematch" => {
                let f = fnarg(0)?;
                let mut result = method != "anymatch";
                let m = method.to_string();
                let mut err = None;
                self.terminal(object, loc, &mut |vm, v| {
                    let t = match vm.js_call(&f, vec![v], loc) {
                        Ok(t) => t.is_true(),
                        Err(e) => {
                            err = Some(e);
                            return Ok(false);
                        }
                    };
                    match m.as_str() {
                        "anymatch" if t => {
                            result = true;
                            Ok(false)
                        }
                        "allmatch" if !t => {
                            result = false;
                            Ok(false)
                        }
                        "nonematch" if t => {
                            result = false;
                            Ok(false)
                        }
                        _ => Ok(true),
                    }
                })?;
                if let Some(e) = err {
                    return Err(e);
                }
                Ok(CfmlValue::Bool(result))
            }
            "reduce" => {
                let (identity, op) = match args.len() {
                    1 => (None, fnarg(0)?),
                    2 => (Some(arg(&args, 0)), fnarg(1)?),
                    3 if kind == Kind::Obj => (Some(arg(&args, 0)), fnarg(1)?),
                    _ => return Err(no_such_method(class, method)),
                };
                let mut acc: Option<CfmlValue> = match &identity {
                    Some(i) => Some(coerce(kind, i.clone())?),
                    None => None,
                };
                let mut err = None;
                self.terminal(object, loc, &mut |vm, v| {
                    let next = match acc.take() {
                        None => Ok(v),
                        Some(a) => vm.js_call(&op, vec![a, v], loc).and_then(|r| coerce(kind, r)),
                    };
                    match next {
                        Ok(n) => {
                            acc = Some(n);
                            Ok(true)
                        }
                        Err(e) => {
                            err = Some(e);
                            Ok(false)
                        }
                    }
                })?;
                if let Some(e) = err {
                    return Err(e);
                }
                if identity.is_some() {
                    Ok(acc.unwrap_or(CfmlValue::Null))
                } else {
                    Ok(opt(kind, acc))
                }
            }
            "max" | "min" => {
                let is_max = method == "max";
                let cmp = args.first().cloned().filter(|c| !matches!(c, CfmlValue::Null));
                if (kind == Kind::Obj) == cmp.is_none() {
                    return Err(no_such_method(class, method));
                }
                let mut best: Option<CfmlValue> = None;
                let mut err = None;
                self.terminal(object, loc, &mut |vm, v| {
                    let nb = match best.take() {
                        None => v,
                        Some(b) => {
                            let o = if kind.prim() {
                                compare_natural(&b, &v)
                            } else {
                                vm.js_comparator(&cmp, &b, &v, loc)
                            };
                            match o {
                                Ok(o) => {
                                    let keep =
                                        if is_max { o != Ordering::Less } else { o != Ordering::Greater };
                                    if keep {
                                        b
                                    } else {
                                        v
                                    }
                                }
                                Err(e) => {
                                    err = Some(e);
                                    return Ok(false);
                                }
                            }
                        }
                    };
                    best = Some(nb);
                    Ok(true)
                })?;
                if let Some(e) = err {
                    return Err(e);
                }
                Ok(opt(kind, best))
            }
            "sum" | "average" | "summarystatistics" if kind.prim() => {
                let mut st = Stats::new(kind);
                self.terminal(object, loc, &mut |_, v| {
                    st.accept(&v);
                    Ok(true)
                })?;
                match method {
                    // IntStream.sum() is an int: wraps at 32 bits.
                    "sum" => Ok(match kind {
                        Kind::Int => CfmlValue::Int(st.sum_i as i32 as i64),
                        _ => st.sum(),
                    }),
                    "average" => Ok(opt(
                        Kind::Double,
                        if st.count == 0 { None } else { Some(CfmlValue::Double(st.avg())) },
                    )),
                    _ => Ok(make_stats(st)),
                }
            }
            "collect" => {
                if args.len() == 1 {
                    let c = coll_of(&arg(&args, 0))?;
                    let (p, _s) = take_pipeline(object)?;
                    let mut runner = runner_of(p);
                    let mut acc = Acc::new(&c);
                    let mut err: Option<CfmlError> = None;
                    self.drive(&mut runner, loc, &mut |vm, v| match vm.acc_accept(&mut acc, v, loc) {
                        Ok(()) => Ok(true),
                        Err(e) => {
                            err = Some(e);
                            Ok(false)
                        }
                    })?;
                    if let Some(e) = err {
                        return Err(e);
                    }
                    return self.acc_finish(acc, loc);
                }
                if args.len() == 3 {
                    let supplier = fnarg(0)?;
                    let accumulator = fnarg(1)?;
                    let container = self.js_call(&supplier, vec![], loc)?;
                    let mut err = None;
                    self.terminal(object, loc, &mut |vm, v| {
                        match vm.js_call(&accumulator, vec![container.clone(), v], loc) {
                            Ok(_) => Ok(true),
                            Err(e) => {
                                err = Some(e);
                                Ok(false)
                            }
                        }
                    })?;
                    if let Some(e) = err {
                        return Err(e);
                    }
                    return Ok(container);
                }
                Err(no_such_method(class, method))
            }
            "iterator" => {
                let (p, _s) = take_pipeline(object)?;
                if is_infinite(&p) {
                    return Err(CfmlError::runtime(
                        "Stream.iterator() on an unbounded stream (generate/iterate without limit) \
                         is not supported by RustCFML: the iterator is materialised eagerly."
                            .to_string(),
                    ));
                }
                let mut runner = runner_of(p);
                let mut items = Vec::new();
                self.drive(&mut runner, loc, &mut |_, v| {
                    items.push(v);
                    Ok(true)
                })?;
                let mut shim = ValueMap::default();
                shim.insert(
                    "__java_class".to_string(),
                    CfmlValue::string("java.util.iterator".to_string()),
                );
                shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
                shim.insert("__iter_items".to_string(), CfmlValue::array(items));
                shim.insert("__iter_pos".to_string(), CfmlValue::Int(0));
                Ok(CfmlValue::strukt(shim))
            }
            _ => Err(CfmlError::shim_unhandled(method)),
        }
    }
}

fn arrays_method(method: &str, args: Vec<CfmlValue>) -> CfmlResult {
    match method {
        "init" => Ok(construct(ARRAYS_CLASS).unwrap_or(CfmlValue::Null)),
        "stream" => {
            let arr = match args.first() {
                Some(CfmlValue::Array(a)) => a.snapshot(),
                Some(CfmlValue::Null) | None => return Err(npe("")),
                Some(other) => return Err(class_cast(other, "java.lang.Object[]")),
            };
            let kind = typed_array_kind(&args[0]);
            let (from, to) = if args.len() == 3 {
                let f = as_i64(&args[1]).unwrap_or(0);
                let t = as_i64(&args[2]).unwrap_or(0);
                if f > t {
                    return Err(iae(format!("origin({}) > fence({})", f, t)));
                }
                if f < 0 || t as usize > arr.len() {
                    return Err(jerr(
                        "java.lang.ArrayIndexOutOfBoundsException",
                        format!("Array index out of range: {}", if f < 0 { f } else { t }),
                    ));
                }
                (f as usize, t as usize)
            } else {
                (0, arr.len())
            };
            values_stream(kind, arr[from..to].to_vec())
        }
        "aslist" => Ok(CfmlValue::array(spread_varargs(args))),
        "tostring" => match args.first() {
            Some(CfmlValue::Array(a)) => Ok(CfmlValue::string(format!(
                "[{}]",
                a.snapshot().iter().map(num_str).collect::<Vec<_>>().join(", ")
            ))),
            _ => Ok(CfmlValue::string("null".to_string())),
        },
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

fn collectors_method(method: &str, args: Vec<CfmlValue>) -> CfmlResult {
    let cn = "java.util.stream.Collectors";
    let f = |i: usize| -> Result<CfmlValue, CfmlError> {
        let v = need(&args, i, cn, method)?;
        if matches!(v, CfmlValue::Null) {
            Err(npe(""))
        } else {
            Ok(v)
        }
    };
    let down_or_list = |i: usize| -> Result<Coll, CfmlError> {
        match args.get(i) {
            Some(c) => coll_of(c),
            None => Ok(Coll::ToList),
        }
    };
    let c = match method {
        "init" => return Ok(construct(COLLECTORS_CLASS).unwrap_or(CfmlValue::Null)),
        "tolist" | "tounmodifiablelist" => Coll::ToList,
        "toset" | "tounmodifiableset" => Coll::ToSet,
        "joining" => Coll::Joining {
            sep: args.first().map(|v| v.as_string()).unwrap_or_default(),
            prefix: args.get(1).map(|v| v.as_string()).unwrap_or_default(),
            suffix: args.get(2).map(|v| v.as_string()).unwrap_or_default(),
        },
        "counting" => Coll::Counting,
        "summingint" => Coll::Summing(Kind::Int, f(0)?),
        "summinglong" => Coll::Summing(Kind::Long, f(0)?),
        "summingdouble" => Coll::Summing(Kind::Double, f(0)?),
        "averagingint" => Coll::Averaging(Kind::Int, f(0)?),
        "averaginglong" => Coll::Averaging(Kind::Long, f(0)?),
        "averagingdouble" => Coll::Averaging(Kind::Double, f(0)?),
        "summarizingint" => Coll::Summarizing(Kind::Int, f(0)?),
        "summarizinglong" => Coll::Summarizing(Kind::Long, f(0)?),
        "summarizingdouble" => Coll::Summarizing(Kind::Double, f(0)?),
        "minby" => Coll::MinMax { cmp: f(0)?, max: false },
        "maxby" => Coll::MinMax { cmp: f(0)?, max: true },
        "mapping" => Coll::Mapping(f(0)?, Box::new(coll_of(&f(1)?)?)),
        "filtering" => Coll::Filtering(f(0)?, Box::new(coll_of(&f(1)?)?)),
        "flatmapping" => Coll::FlatMapping(f(0)?, Box::new(coll_of(&f(1)?)?)),
        "collectingandthen" => Coll::AndThen(Box::new(coll_of(&f(0)?)?), f(1)?),
        "reducing" => match args.len() {
            1 => Coll::Reducing { identity: None, mapper: None, op: f(0)? },
            2 => Coll::Reducing { identity: Some(arg(&args, 0)), mapper: None, op: f(1)? },
            3 => Coll::Reducing { identity: Some(arg(&args, 0)), mapper: Some(f(1)?), op: f(2)? },
            _ => return Err(no_such_method(cn, method)),
        },
        "groupingby" => match args.len() {
            1 | 2 => Coll::Grouping { classifier: f(0)?, down: Box::new(down_or_list(1)?) },
            // groupingBy(classifier, mapFactory, downstream): the factory is
            // honoured only as "some Map"; the result is HashMap-shaped.
            3 => Coll::Grouping { classifier: f(0)?, down: Box::new(down_or_list(2)?) },
            _ => return Err(no_such_method(cn, method)),
        },
        "partitioningby" => Coll::Partitioning { pred: f(0)?, down: Box::new(down_or_list(1)?) },
        "tomap" | "tounmodifiablemap" => match args.len() {
            2 => Coll::ToMap { kf: f(0)?, vf: f(1)?, merge: None },
            3 | 4 => Coll::ToMap { kf: f(0)?, vf: f(1)?, merge: Some(f(2)?) },
            _ => return Err(no_such_method(cn, method)),
        },
        _ => return Err(CfmlError::shim_unhandled(method)),
    };
    Ok(make_collector(c))
}

fn builder_method(method: &str, args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    let n = native_of(object, "__bvals").ok_or_else(|| ise("builder"))?;
    let g = n.read().map_err(|_| ise("builder lock poisoned"))?;
    let h = g
        .as_any()
        .and_then(|a| a.downcast_ref::<BuilderHandle>())
        .ok_or_else(|| ise("builder"))?;
    let kind = match object {
        CfmlValue::Struct(s) => {
            Kind::of_class(&s.get("__bkind").map(|v| v.as_string()).unwrap_or_default())
        }
        _ => Kind::Obj,
    };
    let mut slot = h.0.lock().map_err(|_| ise("builder lock poisoned"))?;
    match method {
        "add" | "accept" => {
            let vals = slot.as_mut().ok_or_else(|| ise(""))?;
            vals.push(coerce(kind, arg(&args, 0))?);
            // add() returns the builder (fluent); accept() is void.
            Ok(if method == "add" { object.clone() } else { CfmlValue::Null })
        }
        "build" => {
            let vals = slot.take().ok_or_else(|| ise(""))?;
            drop(slot);
            Ok(fresh_stream(Pipeline { kind, src: Source::Values(vals), stages: vec![] }))
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

fn stats_method(class: &str, method: &str, args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    let kind = match class {
        INT_STATS_CLASS => Kind::Int,
        LONG_STATS_CLASS => Kind::Long,
        _ => Kind::Double,
    };
    if native_of(object, "__stats").is_none() {
        return match method {
            "init" => Ok(make_stats(Stats::new(kind))),
            _ => Err(CfmlError::shim_unhandled(method)),
        };
    }
    let r = with_stats(object, |st| -> CfmlResult {
        Ok(match method {
            "accept" => {
                let v = coerce(kind, arg(&args, 0))?;
                st.accept(&v);
                CfmlValue::Null
            }
            "getcount" => CfmlValue::Int(st.count),
            "getsum" => st.sum(),
            "getmin" => st.min(),
            "getmax" => st.max(),
            "getaverage" => CfmlValue::Double(st.avg()),
            "tostring" => CfmlValue::string(st.to_java_string()),
            _ => return Err(CfmlError::shim_unhandled(method)),
        })
    });
    r.unwrap_or_else(|| Err(ise("statistics")))
}

// ───────────────────────── typed arrays ─────────────────────────

/// `Arrays.stream(array)`: an `int[]`/`long[]`/`double[]` gives a primitive
/// stream, anything else an object stream. CFML arrays carry no element type,
/// so the type comes from `cfml_common::typed_array` (what `javaCast("int[]", …)`
/// records).
fn typed_array_kind(v: &CfmlValue) -> Kind {
    match v {
        CfmlValue::Array(a) => match cfml_common::typed_array::kind_of(a) {
            Some(cfml_common::typed_array::PrimArrayKind::Int) => Kind::Int,
            Some(cfml_common::typed_array::PrimArrayKind::Long) => Kind::Long,
            Some(cfml_common::typed_array::PrimArrayKind::Double) => Kind::Double,
            None => Kind::Obj,
        },
        _ => Kind::Obj,
    }
}

/// `collection.stream()` / `.parallelStream()` on a Java collection (CFML array).
pub(crate) fn stream_of_collection(items: Vec<CfmlValue>, parallel: bool) -> CfmlValue {
    let s = fresh_stream(Pipeline { kind: Kind::Obj, src: Source::Values(items), stages: vec![] });
    if parallel {
        with_stream(&s, |h| {
            if let Ok(mut g) = h.shared.parallel.lock() {
                *g = true;
            }
        });
    }
    s
}

/// `Optional.toString()` name: `Optional` / `OptionalInt` / ...
pub(crate) fn optional_display_name(o: &CfmlValue) -> String {
    match o {
        CfmlValue::Struct(s) => s
            .get("__opt_name")
            .map(|v| v.as_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Optional".to_string()),
        _ => "Optional".to_string(),
    }
}
