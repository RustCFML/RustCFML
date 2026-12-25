// Java shim handlers - to be inserted into lib.rs

use cfml_common::dynamic::{CfmlValue, ValueMap};
use cfml_common::vm::{CfmlError, CfmlErrorType, CfmlResult};
use chrono::{Datelike, NaiveDateTime, Timelike};
use std::sync::Arc;
use crate::shim_util::shim as java_shim_map;

/// Process-global system-properties map, shared by every `java.lang.System`
/// shim instance (mirrors the JVM's single process-wide property table). Written
/// by `setProperty`, read by `getProperty` (GitHub #249). A plain string map —
/// no JVM required.
fn system_property_store(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, String>> {
    static PROPS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, String>>,
    > = std::sync::OnceLock::new();
    PROPS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// The JVM's `os.name`, not Rust's.
///
/// `std::env::consts::OS` is `"macos"`/`"windows"`; a JVM reports `"Mac OS X"`
/// and `"Windows ..."`, and real code string-matches the JVM spelling —
/// CommandBox's `preside start` does `FindNoCase( osInfo['os.name'], "Mac OS" )`,
/// which cannot match `"macos"` however the properties map is populated (GH
/// #412). Every consumer here is case-insensitive on the words themselves, so
/// the substring a caller looks for ("Windows", "Mac OS", "Linux") is what
/// matters, not the exact JVM build suffix.
pub fn os_name() -> String {
    match std::env::consts::OS {
        "macos" => "Mac OS X".to_string(),
        "linux" => "Linux".to_string(),
        "windows" => "Windows".to_string(),
        "freebsd" => "FreeBSD".to_string(),
        "openbsd" => "OpenBSD".to_string(),
        "netbsd" => "NetBSD".to_string(),
        "android" => "Android".to_string(),
        "ios" => "iOS".to_string(),
        other => other.to_string(),
    }
}

/// Every system property this engine knows, as `(key, value)` in JVM-ish order.
///
/// SINGLE SOURCE OF TRUTH for all three surfaces that expose them:
/// `server.system.properties`, `java.lang.System.getProperty(k)` and
/// `java.lang.System.getProperties()`. They used to be built independently and
/// had silently drifted apart — the `getProperty` shim knew five keys where the
/// `server` scope knew eleven, disagreed with it on `line.separator` (hardcoded
/// `"\n"` vs the platform's) and on `java.version`, and had no `os.arch`,
/// `os.version`, `user.name`, `java.io.tmpdir` or `file.encoding` at all. A
/// caller therefore got a different answer for the same property depending on
/// which door it came through.
///
/// Values set at runtime by `System.setProperty` are NOT merged here — callers
/// overlay the store themselves, because the store must win.
pub fn system_property_defaults() -> Vec<(String, String)> {
    let file_sep = std::path::MAIN_SEPARATOR.to_string();
    let path_sep = if cfg!(windows) { ";" } else { ":" }.to_string();
    let line_sep = if cfg!(windows) { "\r\n" } else { "\n" }.to_string();
    vec![
        ("os.name".to_string(), os_name()),
        ("os.arch".to_string(), std::env::consts::ARCH.to_string()),
        ("os.version".to_string(), crate::os_version_string()),
        (
            "user.dir".to_string(),
            std::env::current_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default(),
        ),
        (
            "user.home".to_string(),
            std::env::var("HOME")
                .or_else(|_| std::env::var("USERPROFILE"))
                .unwrap_or_default(),
        ),
        (
            "user.name".to_string(),
            std::env::var("USER")
                .or_else(|_| std::env::var("USERNAME"))
                .unwrap_or_default(),
        ),
        (
            "java.io.tmpdir".to_string(),
            std::env::temp_dir().to_string_lossy().to_string(),
        ),
        ("file.separator".to_string(), file_sep),
        ("path.separator".to_string(), path_sep),
        ("line.separator".to_string(), line_sep),
        ("file.encoding".to_string(), "UTF-8".to_string()),
    ]
}

/// One system property, with a `setProperty` override taking precedence over the
/// built-in default. `None` for a key we do not know — the JVM returns null for
/// an unset property, and a `""` there flipped portable isNull() save/restore
/// guards (GitHub #249).
fn system_property(key: &str) -> Option<String> {
    if let Some(v) = system_property_store().lock().unwrap().get(key) {
        return Some(v.clone());
    }
    let lower = key.to_lowercase();
    system_property_defaults()
        .into_iter()
        .find(|(k, _)| *k == lower)
        .map(|(_, v)| v)
}

/// Max distinct patterns held by [`java_cached_regex`].
// See `REGEX_CACHE_CAP` in cfml-stdlib for why this is 256 and not 4,096: a
// compiled `regex::Regex` is up to ~3 MB (one-pass DFA + lazy-DFA cache), so the
// old cap was a multi-GB ceiling, and a Wheels suite run filled 620 MB of this
// cache alone with interpolated one-off patterns.
const JAVA_REGEX_CACHE_CAP: usize = 256;
/// Per-pattern lazy-DFA cache cap, matching cfml-stdlib's `cached_regex` (no NFA
/// cap: see the note there).
const JAVA_REGEX_DFA_CACHE_BYTES: usize = 256 * 1024;

/// Compile `pattern`, memoized process-wide.
///
/// `java.util.regex` shims used to call `Regex::new` on every operation —
/// including `java_matcher_step`, which runs once per `while (m.find())`
/// iteration, so a loop over N matches recompiled the same pattern N times.
/// On a warm Preside profile that made the Java regex shims ~19% of ALL
/// allocation (`java_matcher_step` 14.3% + `handle_java_pattern` 5.0%), with
/// `regex_automata`'s NFA compiler visible in the allocation shapes.
///
/// This is a pure memoization: same input, same `Regex`, same compile errors
/// (which stay uncached — they're cheap and vanishingly rare). Bounded exactly
/// like `cfml-stdlib`'s `REGEX_CACHE`: a small entry cap, per-pattern size
/// limits, and least-recently-used eviction so a workload minting unique
/// patterns cycles the cold ones out while the patterns the application reuses
/// on every request stay compiled.
pub(crate) fn java_cached_regex(
    pattern: &str,
) -> Result<std::sync::Arc<regex::Regex>, regex::Error> {
    use std::sync::atomic::{AtomicU64, Ordering};
    struct Entry {
        re: std::sync::Arc<regex::Regex>,
        last_used: AtomicU64,
    }
    static CACHE: std::sync::OnceLock<
        std::sync::RwLock<std::collections::HashMap<String, Entry>>,
    > = std::sync::OnceLock::new();
    static CLOCK: AtomicU64 = AtomicU64::new(1);
    let cache = CACHE.get_or_init(|| std::sync::RwLock::new(std::collections::HashMap::new()));

    if let Some(e) = cache.read().unwrap_or_else(|e| e.into_inner()).get(pattern) {
        e.last_used.store(CLOCK.fetch_add(1, Ordering::Relaxed), Ordering::Relaxed);
        return Ok(std::sync::Arc::clone(&e.re)); // refcount bump, not a recompile
    }
    let re = std::sync::Arc::new(
        regex::RegexBuilder::new(pattern)
            .dfa_size_limit(JAVA_REGEX_DFA_CACHE_BYTES)
            .build()?,
    );
    let mut w = cache.write().unwrap_or_else(|e| e.into_inner());
    if w.len() >= JAVA_REGEX_CACHE_CAP {
        // LRU quarter, not clear-all: keep what the application actually reuses.
        // See `evict_lru_quarter` in cfml-stdlib.
        let mut stamps: Vec<u64> = w.values().map(|e| e.last_used.load(Ordering::Relaxed)).collect();
        stamps.sort_unstable();
        let cutoff = stamps[stamps.len() / 4];
        w.retain(|_, e| e.last_used.load(Ordering::Relaxed) > cutoff);
    }
    let now = CLOCK.fetch_add(1, Ordering::Relaxed);
    let stored = w.entry(pattern.to_string()).or_insert_with(|| Entry {
        re: std::sync::Arc::clone(&re),
        last_used: AtomicU64::new(now),
    });
    Ok(std::sync::Arc::clone(&stored.re))
}

/// Coerce a CFML value used as a Java `byte[]` into raw bytes. Accepts:
/// - `Binary` (from `toBinary`, `binaryDecode`, …) verbatim;
/// - an `Array` of signed-byte ints (what `String.getBytes()` returns — see
///   GH #271); each element is masked to its low 8 bits;
/// - anything else, via its UTF-8 string form (lenient fallback).
fn java_byte_array(v: &CfmlValue) -> Vec<u8> {
    match v {
        CfmlValue::Binary(b) => b.to_vec(),
        CfmlValue::Array(a) => a
            .snapshot()
            .iter()
            .map(|e| match e {
                CfmlValue::Int(i) => (*i & 0xFF) as u8,
                CfmlValue::Double(d) => (*d as i64 & 0xFF) as u8,
                other => other.as_string().parse::<i64>().unwrap_or(0) as u8,
            })
            .collect(),
        other => cfml_common::utf16::java_bytes(other.as_string()),
    }
}

/// Coerce a CFML value to an `i64` the way a Java numeric arg would be — used by
/// the ByteBuffer / ByteArrayOutputStream shims for `putLong`, `write(int)`, etc.
fn to_i64(v: &CfmlValue) -> i64 {
    match v {
        CfmlValue::Int(n) => *n,
        CfmlValue::Double(d) => *d as i64,
        CfmlValue::Bool(b) => *b as i64,
        other => other.as_string().trim().parse::<i64>().unwrap_or_else(|_| {
            other.as_string().trim().parse::<f64>().map(|f| f as i64).unwrap_or(0)
        }),
    }
}

// ─────────────────────────────────────────────
// java.util.concurrent — executor family
//
// RustCFML has no JVM thread pool. These shims present the ExecutorService /
// ScheduledExecutorService / Executors / TimeUnit surface that ColdBox
// (`coldbox/system/async/*`) and Preside (`system/externals/cfconcurrent/*`)
// build on, and route the *executing* methods (submit/execute/schedule) through
// the engine's native async kernel (`runAsync`/`_schedule`) — those live VM-side
// (they need `&mut VM`); the pure lifecycle/stat methods live here.
// ─────────────────────────────────────────────

pub const EXECUTORS_CLASS: &str = "java.util.concurrent.executors";
pub const EXECUTOR_SERVICE_CLASS: &str = "java.util.concurrent.threadpoolexecutor";
pub const SCHEDULED_EXECUTOR_CLASS: &str = "java.util.concurrent.scheduledthreadpoolexecutor";
pub const TIMEUNIT_CLASS: &str = "java.util.concurrent.timeunit";
pub const THREADFACTORY_CLASS: &str = "java.util.concurrent.threadfactory";
pub const COMPLETION_SERVICE_CLASS: &str = "java.util.concurrent.executorcompletionservice";

/// `java.util.concurrent.Executors` — a static factory holder. Method calls
/// (newFixedThreadPool/newScheduledThreadPool/…) are handled VM-side.
pub fn make_executors_static() -> CfmlValue {
    CfmlValue::strukt(java_shim_map(EXECUTORS_CLASS))
}

/// An ExecutorService / ThreadPoolExecutor shim. `kind` is informational
/// ("fixed"/"cached"/"single"). Carries a `__shutdown` flag toggled by
/// shutdown()/shutdownNow() (via method writeback).
pub fn make_executor_service(kind: &str) -> CfmlValue {
    let mut m = java_shim_map(EXECUTOR_SERVICE_CLASS);
    m.insert("__executor_kind".to_string(), CfmlValue::string(kind.to_string()));
    m.insert("__shutdown".to_string(), CfmlValue::Bool(false));
    CfmlValue::strukt(m)
}

/// A ScheduledExecutorService / ScheduledThreadPoolExecutor shim.
pub fn make_scheduled_executor() -> CfmlValue {
    let mut m = java_shim_map(SCHEDULED_EXECUTOR_CLASS);
    m.insert("__executor_kind".to_string(), CfmlValue::string("scheduled".to_string()));
    m.insert("__shutdown".to_string(), CfmlValue::Bool(false));
    CfmlValue::strukt(m)
}

/// A `ThreadPoolExecutor$*Policy` marker. Unlike the other opaque markers this
/// one carries its class name: the pool reads it to decide what to do with a
/// task submitted to a full queue.
pub fn make_rejection_policy(class: &str) -> CfmlValue {
    let mut m = java_shim_map(class);
    m.insert(
        "__reject_policy".to_string(),
        CfmlValue::string(class.to_string()),
    );
    CfmlValue::strukt(m)
}

/// The rejection-policy name carried by a policy marker, if this is one.
pub fn rejection_policy_name(v: &CfmlValue) -> Option<String> {
    match v {
        CfmlValue::Struct(s) => s.get("__reject_policy").map(|p| p.as_string()),
        _ => None,
    }
}

/// The bounded capacity recorded on a work-queue shim, if it has one.
pub fn queue_capacity(v: &CfmlValue) -> Option<i64> {
    match v {
        CfmlValue::Struct(s) => s
            .get("__queue_capacity")
            .and_then(|c| c.as_string().parse::<i64>().ok()),
        _ => None,
    }
}

/// `java.util.concurrent.TimeUnit` — an enum holder. Reads of `.SECONDS` etc.
/// (property access) return the token string; `.toString()` on a token is the
/// token itself. RustCFML never feeds these to a live executor, so opaque
/// string tokens are sufficient (matches Preside's own RustCFML branch).
pub fn make_timeunit() -> CfmlValue {
    let mut m = java_shim_map(TIMEUNIT_CLASS);
    for u in [
        "NANOSECONDS",
        "MICROSECONDS",
        "MILLISECONDS",
        "SECONDS",
        "MINUTES",
        "HOURS",
        "DAYS",
    ] {
        m.insert(u.to_string(), CfmlValue::string(u.to_string()));
    }
    CfmlValue::strukt(m)
}

thread_local! {
    /// The name `java.lang.Thread.currentThread().getName()` reports on THIS
    /// OS thread. Set when an executor task's child VM starts (from the CFML
    /// ThreadFactory's `${poolno}`/`${threadno}` pattern) and never cleared —
    /// the thread is the task. Defaults to "main" on the request thread, which
    /// is what a CFML page sees on Lucee too.
    static CURRENT_THREAD_NAME: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}

/// Name this OS thread for `Thread.currentThread().getName()`.
pub fn set_current_thread_name(name: String) {
    CURRENT_THREAD_NAME.with(|c| *c.borrow_mut() = Some(name));
}

/// The name this OS thread reports. "main" when unnamed.
pub fn current_thread_name() -> String {
    CURRENT_THREAD_NAME.with(|c| c.borrow().clone()).unwrap_or_else(|| "main".to_string())
}

/// Monotonic pool / thread counters behind `Executors.defaultThreadFactory()`.
/// The JVM names its threads `pool-<N>-thread-<M>`, and Preside's
/// `ThreadFactory.cfc` REGEX-PARSES exactly that shape to pull N and M out
/// before substituting them into its own pattern — so the shim must produce
/// it verbatim or the rename silently leaves `${poolno}` literal in the name.
static POOL_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static THREAD_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn next_pool_number() -> u64 {
    POOL_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

pub fn next_thread_number() -> u64 {
    THREAD_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

pub const LUCEE_RUNNABLE_CLASS: &str = "org.pixl8.cfconcurrent.luceerunnable";
pub const LUCEE_CALLABLE_CLASS: &str = "org.pixl8.cfconcurrent.luceecallable";

/// `org.pixl8.cfconcurrent.LuceeRunnable` / `LuceeCallable` — Preside's own
/// 4.7KB helper jar (`system/externals/cfconcurrent/luceelib/`). On Lucee it
/// wraps a CFC in a java Runnable/Callable that rebuilds a PageContext on the
/// worker thread. RustCFML's thread seed already carries the application
/// context, so the ctor's contextRoot/appContext arguments are not needed; the
/// host is kept (see `lucee_proxy_init`). The shim collapses to the same
/// wrapper `createDynamicProxy` produces, and the executor shims unwrap it
/// identically. This is what lets UNMODIFIED
/// upstream cfconcurrent run: its `_isLucee5()` gate sends RustCFML down the
/// jar path (server.lucee.version is "7.x"), not the createDynamicProxy path.
pub fn make_lucee_proxy_class(class: &str) -> CfmlValue {
    CfmlValue::strukt(java_shim_map(class))
}

/// `.init( cfc, contextRoot, appContext, host )` on the above — build the proxy.
pub fn lucee_proxy_init(class: &str, args: &[CfmlValue]) -> CfmlValue {
    let sam = if class == LUCEE_CALLABLE_CLASS { "call" } else { "run" };
    let mut w = ValueMap::default();
    w.insert("__dynamic_proxy".to_string(), CfmlValue::Bool(true));
    w.insert(
        "__proxy_target".to_string(),
        args.first().cloned().unwrap_or(CfmlValue::Null),
    );
    w.insert("__proxy_method".to_string(), CfmlValue::string(sam.to_string()));
    // init( runnableCfc, contextRoot, appContext, host ) — the 4th argument is
    // the hostname the task must see as `cgi.server_name`. Preside uses it so a
    // background heartbeat resolves the right SITE (`autoSetSiteByHost`), so
    // dropping it silently runs every task against the wrong site.
    if let Some(h) = args.get(3) {
        let h = h.as_string();
        if !h.is_empty() {
            w.insert("__proxy_hostname".to_string(), CfmlValue::string(h));
        }
    }
    CfmlValue::strukt(w)
}

/// The `cgi.server_name` a proxied task must run under, if it carries one.
pub fn proxy_hostname(v: &CfmlValue) -> Option<String> {
    if let CfmlValue::Struct(s) = v {
        if let Some(h) = s.get("__proxy_hostname") {
            let h = h.as_string();
            if !h.is_empty() {
                return Some(h);
            }
        }
    }
    None
}

/// `java.util.concurrent.ThreadFactory` (or Executors.defaultThreadFactory()).
pub fn make_threadfactory() -> CfmlValue {
    CfmlValue::strukt(java_shim_map(THREADFACTORY_CLASS))
}

/// `java.util.concurrent.ExecutorCompletionService(executor[, queue])`. Wraps a
/// backing executor; submit() runs the task and stashes the Future so poll()/
/// take() can return it in completion order. The completed-future queue lives on
/// the shim struct and is mutated via method writeback.
pub fn make_completion_service(executor: CfmlValue) -> CfmlValue {
    let mut m = java_shim_map(COMPLETION_SERVICE_CLASS);
    m.insert("__cs_executor".to_string(), executor);
    // Shared by Arc, NOT copied per struct — see CompletionQueueNative.
    m.insert(
        "__cs_queue".to_string(),
        crate::async_kernel::CompletionQueueNative::new_value(),
    );
    CfmlValue::strukt(m)
}

/// `System.out` / `System.err` PrintStream methods. `println`/`print` write to
/// the process stdout/stderr (Java semantics — console, NOT the HTTP output
/// buffer); `flush`/`close`/`write`/`append` are accepted. Used by ColdBox's
/// ConsoleAppender.
pub fn handle_java_printstream(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    let is_err = matches!(object, CfmlValue::Struct(s)
        if s.get("__java_class")
            .map(|v| v.as_string())
            .unwrap_or_default()
            .ends_with(".err"));
    let text: String = args.iter().map(|a| a.as_string()).collect::<Vec<_>>().join("");
    match method {
        "println" => {
            if is_err {
                eprintln!("{}", text);
            } else {
                println!("{}", text);
            }
        }
        "print" | "write" | "append" | "printf" | "format" => {
            if is_err {
                eprint!("{}", text);
            } else {
                print!("{}", text);
            }
        }
        _ => {} // flush/close/checkError/etc — no-op
    }
    // Return the stream object so a `.append(x).append(y)` chain still resolves,
    // and so the caller treats this as authoritatively handled (not a miss).
    Ok(object.clone())
}

/// TimeUnit method dispatch — only `toString()`/`name()` are ever called; both
/// return the token. Property reads (`.SECONDS`) are handled by generic struct
/// member access, not here.
pub fn handle_java_timeunit(method: &str, _args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    let m = method.to_ascii_lowercase();
    if m == "tostring" || m == "name" {
        // The token is stored per-constant, not on the class object; a bare
        // TimeUnit class .toString() has no single value, so return "TimeUnit".
        if let CfmlValue::Struct(s) = object {
            if let Some(t) = s.get("__timeunit_token") {
                return Ok(CfmlValue::string(t.as_string()));
            }
        }
        return Ok(CfmlValue::string("TimeUnit".to_string()));
    }
    Ok(CfmlValue::Null)
}

/// ThreadFactory.newThread(runnable) → a lightweight Thread shim carrying the
/// runnable. RustCFML never starts it via the factory (the executor shim runs
/// tasks directly), so this only needs getName/setName to satisfy Preside's
/// `ThreadFactory.cfc` naming logic.
pub fn handle_java_threadfactory(
    method: &str,
    args: Vec<CfmlValue>,
    _object: &CfmlValue,
) -> CfmlResult {
    if method.eq_ignore_ascii_case("newThread") {
        let mut m = java_shim_map("java.lang.thread");
        if let Some(r) = args.into_iter().next() {
            m.insert("__runnable".to_string(), r);
        }
        // `pool-N-thread-M`, the exact JVM shape ThreadFactory.cfc parses.
        m.insert(
            "__name".to_string(),
            CfmlValue::string(format!(
                "pool-{}-thread-{}",
                next_pool_number(),
                next_thread_number()
            )),
        );
        return Ok(CfmlValue::strukt(m));
    }
    Ok(CfmlValue::Null)
}

/// Pure ExecutorService methods: lifecycle flags + pool statistics. The
/// executing methods (submit/execute/schedule/invokeAll) are VM-side. Returns
/// `Ok(Null)` for anything unrecognised so the caller can fall through.
/// `shutdown`/`shutdownNow` mutate the `__shutdown` flag; the VM caller writes
/// the returned struct back (via `method_this_writeback`) — signalled by the
/// second tuple element being `Some(new_self)`.
pub fn handle_java_executor_service_pure(
    method: &str,
    object: &CfmlValue,
) -> (CfmlResult, Option<CfmlValue>) {
    let m = method.to_ascii_lowercase();
    let is_shut = matches!(object, CfmlValue::Struct(s)
        if s.get("__shutdown").map(|v| v.is_true()).unwrap_or(false));
    match m.as_str() {
        // `createObject("java", "...ThreadPoolExecutor").init( … )` — the JVM
        // constructor. The shim is already fully formed by make_executor_service /
        // make_scheduled_executor, so init() just hands the object back. Returning
        // Null here (the old `_` arm) is why cfconcurrent's `variables.workExecutor`
        // came out undefined: it ALWAYS constructs via `.init()`.
        "init" => (Ok(object.clone()), None),
        "shutdown" => {
            let mut ns = match object {
                CfmlValue::Struct(s) => s.snapshot(),
                _ => ValueMap::default(),
            };
            ns.insert("__shutdown".to_string(), CfmlValue::Bool(true));
            (Ok(CfmlValue::Null), Some(CfmlValue::strukt(ns)))
        }
        "shutdownnow" => {
            let mut ns = match object {
                CfmlValue::Struct(s) => s.snapshot(),
                _ => ValueMap::default(),
            };
            ns.insert("__shutdown".to_string(), CfmlValue::Bool(true));
            // Returns the list of never-started tasks — always empty for us.
            (Ok(CfmlValue::array(vec![])), Some(CfmlValue::strukt(ns)))
        }
        "isshutdown" | "isterminated" => (Ok(CfmlValue::Bool(is_shut)), None),
        "isterminating" => (Ok(CfmlValue::Bool(false)), None),
        // awaitTermination(timeout, unit) → true (nothing is still running that
        // we track; tasks are detached real threads).
        "awaittermination" => (Ok(CfmlValue::Bool(true)), None),
        "purge" => (Ok(CfmlValue::Null), None),
        // Pool statistics — no real pool, so report benign zeros.
        "getactivecount" | "gettaskcount" | "getcompletedtaskcount" | "getpoolsize"
        | "getlargestpoolsize" => (Ok(CfmlValue::Int(0)), None),
        "getcorepoolsize" | "getmaximumpoolsize" => (Ok(CfmlValue::Int(0)), None),
        "getqueue" => (Ok(CfmlValue::array(vec![])), None),
        _ => (Ok(CfmlValue::Null), None),
    }
}

/// Convert a `java.util.concurrent.TimeUnit` token (the shim's opaque string,
/// e.g. "MILLISECONDS") plus a magnitude into milliseconds. Unknown/absent
/// units default to MILLISECONDS, matching how Preside's cfconcurrent passes
/// its heartbeat intervals (already in ms with `objectFactory.MILLISECONDS`).
pub fn timeunit_to_millis(amount: i64, unit: &str) -> i64 {
    match unit.trim().to_ascii_uppercase().as_str() {
        "NANOSECONDS" => amount / 1_000_000,
        "MICROSECONDS" => amount / 1_000,
        "SECONDS" => amount.saturating_mul(1_000),
        "MINUTES" => amount.saturating_mul(60_000),
        "HOURS" => amount.saturating_mul(3_600_000),
        "DAYS" => amount.saturating_mul(86_400_000),
        _ => amount,
    }
}

/// Map a Java single-abstract-method (SAM) interface name to the CFML method
/// name a `createDynamicProxy` target is expected to expose. Used by the
/// java.util.concurrent shim to invoke a proxied CFC. Matches the functional
/// interfaces ColdBox/Preside proxy: Callable→call, Runnable→run,
/// ThreadFactory→newThread, Function/BiFunction→apply, Consumer/BiConsumer→
/// accept, Supplier→get. Unknown interfaces default to `run`.
pub fn sam_method_for_interface(iface: &str) -> String {
    let last = iface
        .rsplit(['.', '$'])
        .next()
        .unwrap_or(iface)
        .to_ascii_lowercase();
    match last.as_str() {
        "callable" => "call",
        "runnable" => "run",
        "threadfactory" => "newThread",
        "supplier" => "get",
        "function" | "bifunction" | "futurefunction" | "binaryoperator" | "unaryoperator" => {
            "apply"
        }
        "consumer" | "biconsumer" => "accept",
        // Remaining java.util.function SAMs used by ColdBox's cbproxies
        // (Predicate/Comparator + the primitive-returning To*Function set).
        "predicate" | "bipredicate" => "test",
        "comparator" => "compare",
        "tointfunction" | "tointbifunction" | "intunaryoperator" | "intbinaryoperator"
        | "longtointfunction" | "doubletointfunction" => "applyAsInt",
        "tolongfunction" | "tolongbifunction" | "longunaryoperator" | "longbinaryoperator"
        | "inttolongfunction" | "doubletolongfunction" => "applyAsLong",
        "todoublefunction" | "todoublebifunction" | "doubleunaryoperator"
        | "doublebinaryoperator" | "inttodoublefunction" | "longtodoublefunction" => {
            "applyAsDouble"
        }
        // Primitive specialisations of Function / Predicate / Consumer.
        "intfunction" | "longfunction" | "doublefunction" => "apply",
        "intpredicate" | "longpredicate" | "doublepredicate" => "test",
        "intconsumer" | "longconsumer" | "doubleconsumer" | "objintconsumer"
        | "objlongconsumer" | "objdoubleconsumer" => "accept",
        "intsupplier" => "getAsInt",
        "longsupplier" => "getAsLong",
        "doublesupplier" => "getAsDouble",
        "booleansupplier" => "getAsBoolean",
        _ => "run",
    }
    .to_string()
}

/// `org.mindrot.jbcrypt.BCrypt` construction. Returns a marker shim; the actual
/// gensalt/hashpw/checkpw method calls are routed (VM-side) to the pure-Rust
/// bcrypt builtins (the crypto crate lives in cfml-stdlib, not cfml-vm). This
/// lets legacy Preside's BCryptService work without a JVM while the canonical
/// BCryptHash()/BCryptVerify() BIFs give native bcrypt to all RustCFML code.
pub fn handle_java_bcrypt(
    _method: &str,
    _args: Vec<CfmlValue>,
    _object: &CfmlValue,
) -> CfmlResult {
    let mut shim = ValueMap::default();
    shim.insert(
        "__java_class".to_string(),
        CfmlValue::string("org.mindrot.jbcrypt.bcrypt".to_string()),
    );
    shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
    Ok(CfmlValue::strukt(shim))
}

/// `org.owasp.esapi.reference.DefaultSecurityConfiguration` — OWASP ESAPI's
/// default SecurityConfiguration implementation. On Lucee this class exists
/// only because ESAPI ships in the servlet container; application code reaches
/// for it to *name* it, not to use it. Preside's saml2-sso extension does
/// exactly that at config time:
///
/// ```cfml
/// var defaultVal = CreateObject( "java", "org.owasp.esapi.reference.DefaultSecurityConfiguration" )
///                    .getClass().getName();
/// System.setProperty( "org.owasp.esapi.SecurityConfiguration", defaultVal );
/// ```
///
/// So the shim is deliberately narrow: it constructs, answers the class-name
/// reflection calls, and throws a clear error on every genuine ESAPI method
/// (RustCFML has no JVM and no ESAPI runtime). ESAPI's *encoding* surface is
/// already native — see the `encodeFor*` / `esapiEncode` BIFs.
pub const ESAPI_SECURITY_CONFIG_CLASS: &str =
    "org.owasp.esapi.reference.defaultsecurityconfiguration";

/// The canonical (cased) class name the shim reports from getName()/toString().
const ESAPI_SECURITY_CONFIG_NAME: &str =
    "org.owasp.esapi.reference.DefaultSecurityConfiguration";

pub fn handle_esapi_security_config(
    method: &str,
    _args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    match method {
        "init" => {
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string(ESAPI_SECURITY_CONFIG_CLASS.to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert(
                "__class_name".to_string(),
                CfmlValue::string(ESAPI_SECURITY_CONFIG_NAME.to_string()),
            );
            Ok(CfmlValue::strukt(shim))
        }
        // DefaultSecurityConfiguration.getInstance() — the singleton accessor.
        // The receiver already is that singleton.
        "getinstance" => Ok(object.clone()),
        // Reflection surface: the only thing callers actually want.
        "getclass" => Ok(make_class_shim(ESAPI_SECURITY_CONFIG_NAME)),
        "getname" | "getcanonicalname" | "gettypename" => {
            Ok(CfmlValue::string(ESAPI_SECURITY_CONFIG_NAME.to_string()))
        }
        "tostring" => Ok(CfmlValue::string(ESAPI_SECURITY_CONFIG_NAME.to_string())),
        _ => Err(CfmlError::runtime(format!(
            "{}.{}() is not supported: RustCFML has no JVM and no ESAPI runtime. \
             This class is shimmed only so class-name reflection \
             (getClass().getName()) works; ESAPI's encoding surface is available \
             natively via the encodeFor*() / esapiEncode() functions.",
            ESAPI_SECURITY_CONFIG_NAME, method
        ))),
    }
}

/// `org.yaml.snakeyaml.Yaml` construction. Returns a marker shim; the `load`
/// method is routed (VM-side) to the native `yamlDeserialize` builtin. The jar
/// path arg is ignored. Lets legacy Preside's cfflow YamlParser work without a
/// JVM while the canonical yamlDeserialize()/yamlSerialize() BIFs give YAML to
/// all RustCFML code.
pub fn handle_java_yaml(
    _method: &str,
    _args: Vec<CfmlValue>,
    _object: &CfmlValue,
) -> CfmlResult {
    let mut shim = ValueMap::default();
    shim.insert(
        "__java_class".to_string(),
        CfmlValue::string("org.yaml.snakeyaml.yaml".to_string()),
    );
    shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
    Ok(CfmlValue::strukt(shim))
}

/// `ca.vanmulligen.json.schema.Validator` construction. Returns an unconfigured
/// marker shim; `.init(schema, baseUri)` (VM-routed) returns a configured shim,
/// and `.isValid(json)` validates via the native validateJSON builtin. Lets
/// legacy Preside's cfflow JsonSchemaValidator work without a JVM.
pub fn handle_java_jsonvalidator(
    _method: &str,
    _args: Vec<CfmlValue>,
    _object: &CfmlValue,
) -> CfmlResult {
    let mut shim = ValueMap::default();
    shim.insert(
        "__java_class".to_string(),
        CfmlValue::string("ca.vanmulligen.json.schema.validator".to_string()),
    );
    shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
    Ok(CfmlValue::strukt(shim))
}

pub const COMMONS_IMAGING_CLASS: &str = "org.apache.commons.imaging.imaging";
pub const COMMONS_IMAGING_INFO_CLASS: &str = "org.apache.commons.imaging.imageinfo";

/// `org.apache.commons.imaging.Imaging` construction — a static-method holder.
/// Preside's `JavaImageMetaReader.readMeta()` does
/// `Imaging.getImageInfo(file).getWidth()/getHeight()/getFormatName()/…` to
/// validate uploaded images (`isValidImageFile`) and read dimensions. With no
/// JVM this class was unsupported, so `readMeta` caught the error, returned an
/// empty struct, and every image upload failed with "Unrecognized image
/// format". The shim routes `getImageInfo` through the native `imageInfo`
/// builtin (VM-side, see `handle_commons_imaging_method`).
pub fn make_commons_imaging_static() -> CfmlValue {
    CfmlValue::strukt(java_shim_map(COMMONS_IMAGING_CLASS))
}

/// Detect an image format from its magic bytes and return the name Apache
/// Commons Imaging's `ImageInfo.getFormatName()` would report. Pure byte
/// inspection — no image crate (cfml-vm doesn't depend on it).
pub fn detect_image_format(bytes: &[u8]) -> &'static str {
    const PNG: &[u8] = &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    if bytes.starts_with(PNG) {
        "PNG"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "JPEG"
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "GIF"
    } else if bytes.starts_with(b"BM") {
        "BMP"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "WEBP"
    } else if bytes.starts_with(&[0x49, 0x49, 0x2A, 0x00]) || bytes.starts_with(&[0x4D, 0x4D, 0x00, 0x2A]) {
        "TIFF"
    } else if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        "ICO"
    } else {
        "UNKNOWN"
    }
}

/// What Apache Commons Imaging reports for a format: `getFormatName()`,
/// `getFormatDetails()`, and (where the library derives them from the file
/// rather than the decoded image) bits per pixel and the image count. Strings
/// taken from the real library on Lucee 7.1. Preside stores the format name in
/// asset metadata, so these have to match it exactly.
fn commons_imaging_format_facts(format: &str, bytes: &[u8]) -> (String, String, Option<i64>, i64) {
    match format {
        "PNG" => ("PNG Portable Network Graphics".into(), "Png".into(), None, 1),
        "JPEG" => {
            // APP0 JFIF segment: FF D8 FF E0 len(2) "JFIF\0" major minor
            let details = if bytes.len() >= 13 && &bytes[6..11] == b"JFIF\0" {
                format!("Jpeg/JFIF v.{}.{}", bytes[11], bytes[12])
            } else {
                "Jpeg".to_string()
            };
            ("JPEG (Joint Photographic Experts Group) Format".into(), details, None, 1)
        }
        "GIF" => {
            let version = if bytes.starts_with(b"GIF87a") { "87a" } else { "89a" };
            // Logical screen descriptor packed field: bits 4-6 are the colour
            // resolution, which the library reports as bits per pixel - 1.
            let bpp = bytes.get(10).map(|p| (((p >> 4) & 0x07) + 1) as i64);
            ("GIF Graphics Interchange Format".into(), format!("Gif {}", version), bpp, 1)
        }
        "BMP" => (
            "BMP Windows Bitmap".into(),
            "Bmp (BM: Windows 3.1x, 95, NT,)".into(),
            None,
            -1,
        ),
        other => (other.to_string(), format!("{} image", other), None, 1),
    }
}

/// `(transparent, interlaced)` for the first frame of a GIF: walk the blocks
/// after the header and global colour table up to the first image descriptor.
fn gif_flags(b: &[u8]) -> (bool, bool) {
    if b.len() < 13 {
        return (false, false);
    }
    let mut i = 13;
    if b[10] & 0x80 != 0 {
        i += 3 * (1usize << ((b[10] & 0x07) + 1));
    }
    let mut transparent = false;
    while i < b.len() {
        match b[i] {
            0x21 => {
                // Extension: label, then sub-blocks until a zero-length one.
                let label = b.get(i + 1).copied().unwrap_or(0);
                if label == 0xF9 && b.get(i + 2) == Some(&4) {
                    transparent = b.get(i + 3).map(|p| p & 0x01 != 0).unwrap_or(false);
                }
                i += 2;
                while let Some(&len) = b.get(i) {
                    i += 1 + len as usize;
                    if len == 0 {
                        break;
                    }
                }
            }
            0x2C => {
                let interlaced = b.get(i + 9).map(|p| p & 0x40 != 0).unwrap_or(false);
                return (transparent, interlaced);
            }
            _ => break,
        }
    }
    (transparent, false)
}

/// Build the `ImageInfo` result shim returned by `Imaging.getImageInfo(...)`.
/// Carries the computed metadata as stored keys; the getter methods
/// (`getWidth()` etc.) read them back in `handle_java_commons_imaging_info`.
pub fn make_commons_imaging_info(
    width: i64,
    height: i64,
    format: &str,
    bits_per_pixel: i64,
    transparent: bool,
    grayscale: bool,
    bytes: &[u8],
) -> CfmlValue {
    let (name, details, file_bpp, images) = commons_imaging_format_facts(format, bytes);
    let bits_per_pixel = file_bpp.unwrap_or(bits_per_pixel);
    // For a GIF the library reads both flags from the file, not the decoded
    // image: transparency from the Graphic Control Extension, progressive from
    // the image descriptor's interlace bit.
    let (transparent, progressive) = if format == "GIF" {
        gif_flags(bytes)
    } else {
        (transparent, false)
    };
    let mut m = java_shim_map(COMMONS_IMAGING_INFO_CLASS);
    m.insert("__progressive".to_string(), CfmlValue::Bool(progressive));
    m.insert("__format_name".to_string(), CfmlValue::string(name));
    m.insert("__format_details".to_string(), CfmlValue::string(details));
    m.insert("__number_of_images".to_string(), CfmlValue::Int(images));
    m.insert("__width".to_string(), CfmlValue::Int(width));
    m.insert("__height".to_string(), CfmlValue::Int(height));
    m.insert("__format".to_string(), CfmlValue::string(format.to_string()));
    m.insert("__bitsperpixel".to_string(), CfmlValue::Int(bits_per_pixel));
    m.insert("__transparent".to_string(), CfmlValue::Bool(transparent));
    m.insert("__grayscale".to_string(), CfmlValue::Bool(grayscale));
    CfmlValue::strukt(m)
}

/// Method dispatch for the `ImageInfo` shim — the getters Apache Commons
/// Imaging's `org.apache.commons.imaging.ImageInfo` exposes. Pure reads off the
/// stored keys, so no VM state is needed.
pub fn handle_java_commons_imaging_info(
    method: &str,
    _args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    let s = match object {
        CfmlValue::Struct(s) => s,
        _ => return Ok(CfmlValue::Null),
    };
    let get_int = |k: &str| s.get(k).and_then(|v| match v {
        CfmlValue::Int(n) => Some(n),
        other => other.as_string().trim().parse::<i64>().ok(),
    }).unwrap_or(0);
    let get_bool = |k: &str| matches!(s.get(k), Some(CfmlValue::Bool(true)));
    let format = s.get("__format").map(|v| v.as_string()).unwrap_or_else(|| "UNKNOWN".to_string());
    let grayscale = get_bool("__grayscale");
    match method {
        "getwidth" => Ok(CfmlValue::Int(get_int("__width"))),
        "getheight" => Ok(CfmlValue::Int(get_int("__height"))),
        "getformatname" => Ok(s
            .get("__format_name")
            .unwrap_or_else(|| CfmlValue::string(format.clone()))),
        "getformatdetails" => Ok(s
            .get("__format_details")
            .unwrap_or_else(|| CfmlValue::string(format!("{} image", format)))),
        "getbitsperpixel" => Ok(CfmlValue::Int(get_int("__bitsperpixel"))),
        "isprogressive" => Ok(CfmlValue::Bool(get_bool("__progressive"))),
        "istransparent" => Ok(CfmlValue::Bool(get_bool("__transparent"))),
        "getnumberofimages" => Ok(s.get("__number_of_images").unwrap_or(CfmlValue::Int(1))),
        "getcompressionalgorithm" => Ok(CfmlValue::string("UNKNOWN".to_string())),
        "getcolortype" | "getcolortypedescription" => Ok(CfmlValue::string(
            if grayscale { "GRAYSCALE" } else { "RGB" }.to_string(),
        )),
        "tostring" => Ok(CfmlValue::string(format!(
            "ImageInfo: {} {}x{}",
            format,
            get_int("__width"),
            get_int("__height")
        ))),
        other => Err(CfmlError::runtime(format!(
            "org.apache.commons.imaging.ImageInfo shim has no method [{}]",
            other
        ))),
    }
}

pub fn handle_java_messagedigest(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    match method {
        "init" | "getinstance" => {
            let algorithm = args
                .first()
                .map(|a| a.as_string().to_lowercase())
                .unwrap_or_else(|| "sha-256".to_string());
            // Java validates the algorithm name at getInstance() time and throws
            // NoSuchAlgorithmException; it does NOT silently substitute another
            // digest. We used to fall through to MD5 inside message_digest_hash,
            // so a caller asking for an unsupported algorithm got an MD5 hash
            // that looked entirely plausible.
            if canonical_digest_algorithm(&algorithm).is_none() {
                let requested = args
                    .first()
                    .map(|a| a.as_string())
                    .unwrap_or_else(|| algorithm.clone());
                return Err(CfmlError::no_such_algorithm(&requested));
            }
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.security.messagedigest".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert("__algorithm".to_string(), CfmlValue::string(algorithm));
            // Accumulate the fed bytes verbatim (raw byte[]), so binary input
            // hashes correctly — a lossy UTF-8 String round-trip would corrupt it.
            shim.insert("__data".to_string(), CfmlValue::binary(Vec::new()));
            Ok(CfmlValue::strukt(shim))
        }
        "update" => {
            // Real Java MessageDigest.update takes a byte[]. We accept both
            // Binary (from "...".getBytes()) and String (lenient) so Lucee and
            // RustCFML run the same interop code without rewrites.
            if let CfmlValue::Struct(ref shim) = object {
                let mut current = match shim.get("__data") {
                    Some(CfmlValue::Binary(b)) => b.to_vec(),
                    Some(other) => cfml_common::utf16::java_bytes(other.as_string()),
                    None => Vec::new(),
                };
                match args.first() {
                    Some(v) => current.extend_from_slice(&java_byte_array(v)),
                    None => {}
                };
                let mut new_shim = shim.snapshot();
                new_shim.insert("__data".to_string(), CfmlValue::binary(current));
                Ok(CfmlValue::strukt(new_shim))
            } else {
                Ok(CfmlValue::Null)
            }
        }
        "digest" => {
            // Real Java MessageDigest.digest() returns the byte[] hash of the
            // accumulated input under the configured algorithm. An optional arg
            // is a final chunk to feed before finishing (Java's digest(byte[])).
            if let CfmlValue::Struct(ref shim) = object {
                let mut data = match shim.get("__data") {
                    Some(CfmlValue::Binary(b)) => b.to_vec(),
                    Some(other) => cfml_common::utf16::java_bytes(other.as_string()),
                    None => Vec::new(),
                };
                match args.first() {
                    Some(v) => data.extend_from_slice(&java_byte_array(v)),
                    None => {}
                }
                let algorithm = shim
                    .get("__algorithm")
                    .map(|a| a.as_string())
                    .unwrap_or_else(|| "sha-256".to_string());
                message_digest_hash(&algorithm, &data)
            } else {
                Ok(CfmlValue::Null)
            }
        }
        "isequal" => {
            // Real Java MessageDigest.isEqual compares two byte[] for content
            // equality. Args here are almost always Binary (from `.getBytes()`),
            // and Binary stringifies to the constant "<Binary>" — so comparing
            // via as_string() made ANY two byte arrays compare equal, defeating
            // JWT signature / password verification. Compare the raw bytes.
            if args.len() >= 2 {
                Ok(CfmlValue::Bool(java_byte_array(&args[0]) == java_byte_array(&args[1])))
            } else {
                Ok(CfmlValue::Null)
            }
        }
        "reset" => {
            if let CfmlValue::Struct(ref shim) = object {
                let mut new_shim = shim.snapshot();
                new_shim.insert("__data".to_string(), CfmlValue::binary(Vec::new()));
                Ok(CfmlValue::strukt(new_shim))
            } else {
                Ok(CfmlValue::Null)
            }
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

/// Resolve a Java `MessageDigest` algorithm name (case-insensitive, `-`
/// optional, e.g. "SHA-256"/"sha256") to its canonical form, or `None` if it is
/// not one we implement. `getInstance` uses this to reject unknown algorithms
/// the way Java does, instead of silently hashing with something else.
///
/// `"SHA"` is Java's documented alias for SHA-1.
fn canonical_digest_algorithm(algorithm: &str) -> Option<&'static str> {
    match algorithm.to_ascii_uppercase().replace('-', "").as_str() {
        "MD5" => Some("MD5"),
        "SHA" | "SHA1" => Some("SHA1"),
        "SHA256" => Some("SHA256"),
        "SHA384" => Some("SHA384"),
        "SHA512" => Some("SHA512"),
        _ => None,
    }
}

/// Compute a raw byte[] hash of `data` under a Java `MessageDigest` algorithm
/// name. The algorithm is validated by `canonical_digest_algorithm` at
/// `getInstance` time, so an unknown name cannot reach here; if one somehow
/// does, fail loudly rather than substituting a different digest.
fn message_digest_hash(algorithm: &str, data: &[u8]) -> CfmlResult {
    use sha2::Digest;
    let bytes = match canonical_digest_algorithm(algorithm) {
        Some("MD5") => md5::Md5::digest(data).to_vec(),
        Some("SHA1") => sha1::Sha1::digest(data).to_vec(),
        Some("SHA256") => sha2::Sha256::digest(data).to_vec(),
        Some("SHA384") => sha2::Sha384::digest(data).to_vec(),
        Some("SHA512") => sha2::Sha512::digest(data).to_vec(),
        _ => return Err(CfmlError::no_such_algorithm(algorithm)),
    };
    Ok(CfmlValue::binary(bytes))
}

pub fn handle_java_uuid(method: &str, _args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    match method {
        "init" | "randomuuid" => {
            let uuid = format!("{:032x}", random_v4_uuid());
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.util.uuid".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert("__uuid".to_string(), CfmlValue::string(uuid));
            Ok(CfmlValue::strukt(shim))
        }
        "tostring" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::String(uuid)) = shim.get("__uuid") {
                    if uuid.len() >= 32 {
                        let formatted = format!(
                            "{}-{}-{}-{}-{}",
                            &uuid[0..8],
                            &uuid[8..12],
                            &uuid[12..16],
                            &uuid[16..20],
                            &uuid[20..32]
                        );
                        return Ok(CfmlValue::string(formatted));
                    }
                }
            }
            Ok(CfmlValue::Null)
        }
        "getversion" => Ok(CfmlValue::Int(4)),
        "getvariant" => Ok(CfmlValue::Int(2)),
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

/// The three base64 alphabets `java.util.Base64` exposes. Basic and MIME share
/// an alphabet and differ only in line wrapping; URL-safe swaps the last two
/// characters so the output is safe in a URL or filename.
#[derive(Clone, Copy, PartialEq)]
enum B64Variant {
    Basic,
    Url,
    Mime,
}

impl B64Variant {
    fn from_tag(tag: &str) -> Self {
        match tag {
            "url" => B64Variant::Url,
            "mime" => B64Variant::Mime,
            _ => B64Variant::Basic,
        }
    }
    fn tag(self) -> &'static str {
        match self {
            B64Variant::Url => "url",
            B64Variant::Mime => "mime",
            B64Variant::Basic => "basic",
        }
    }
    fn alphabet(self) -> &'static [u8; 64] {
        match self {
            B64Variant::Url => b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_",
            _ => b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/",
        }
    }
}

/// Encode `data`, padding unless `pad` is false. The MIME encoder wraps at 76
/// characters with CRLF, as the JDK's does.
fn b64_encode(data: &[u8], variant: B64Variant, pad: bool) -> String {
    let alpha = variant.alphabet();
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(alpha[((n >> 18) & 63) as usize] as char);
        out.push(alpha[((n >> 12) & 63) as usize] as char);
        match chunk.len() {
            1 => {
                if pad {
                    out.push_str("==");
                }
            }
            2 => {
                out.push(alpha[((n >> 6) & 63) as usize] as char);
                if pad {
                    out.push('=');
                }
            }
            _ => {
                out.push(alpha[((n >> 6) & 63) as usize] as char);
                out.push(alpha[(n & 63) as usize] as char);
            }
        }
    }
    if variant == B64Variant::Mime && out.len() > 76 {
        let mut wrapped = String::with_capacity(out.len() + out.len() / 76 * 2);
        for (i, c) in out.chars().enumerate() {
            if i > 0 && i % 76 == 0 {
                wrapped.push_str("\r\n");
            }
            wrapped.push(c);
        }
        return wrapped;
    }
    out
}

/// Decode `s`, accepting both alphabets so a URL-safe decoder also reads a
/// standard string (the JDK is strict here; being lenient only ever turns a
/// throw into the right answer). Characters outside the alphabet are skipped,
/// which is what makes the MIME decoder tolerate its own line breaks.
fn b64_decode(s: &str) -> Vec<u8> {
    let val = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a' + 26) as u32),
            b'0'..=b'9' => Some((c - b'0' + 52) as u32),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    };
    let filtered: Vec<u32> = s.bytes().filter_map(val).collect();
    let mut out = Vec::with_capacity(filtered.len() / 4 * 3 + 3);
    for group in filtered.chunks(4) {
        if group.len() < 2 {
            break;
        }
        let n = (group[0] << 18)
            | (group[1] << 12)
            | (group.get(2).copied().unwrap_or(0) << 6)
            | group.get(3).copied().unwrap_or(0);
        out.push(((n >> 16) & 0xFF) as u8);
        if group.len() > 2 {
            out.push(((n >> 8) & 0xFF) as u8);
        }
        if group.len() > 3 {
            out.push((n & 0xFF) as u8);
        }
    }
    out
}

/// `java.util.Base64` and the Encoder/Decoder it hands out.
///
/// The JWK-to-PEM idiom every JWKS verifier ends with is
/// `Base64.getEncoder().encodeToString(publicKey.getEncoded())`, so this class
/// is reached immediately after the v0.606.0 KeyFactory shim succeeds.
pub fn handle_java_base64(method: &str, args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    let field = |k: &str| -> Option<CfmlValue> {
        match object {
            CfmlValue::Struct(s) => s.get(k),
            _ => None,
        }
    };
    let variant = B64Variant::from_tag(
        &field("__b64_variant")
            .map(|v| v.as_string())
            .unwrap_or_default(),
    );
    // withoutPadding() is the only mutator, and it only ever turns padding off.
    let pad = field("__b64_pad").map(|v| v.is_true()).unwrap_or(true);

    let make = |class: &str, variant: B64Variant, pad: bool| -> CfmlValue {
        let mut shim = ValueMap::default();
        shim.insert(
            "__java_class".to_string(),
            CfmlValue::string(class.to_string()),
        );
        shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
        shim.insert(
            "__b64_variant".to_string(),
            CfmlValue::string(variant.tag().to_string()),
        );
        shim.insert("__b64_pad".to_string(), CfmlValue::Bool(pad));
        CfmlValue::strukt(shim)
    };

    match method {
        "init" => Ok(make("java.util.base64", B64Variant::Basic, true)),
        // Statics handing out the six encoders/decoders.
        "getencoder" => Ok(make("java.util.base64$encoder", B64Variant::Basic, true)),
        "geturlencoder" => Ok(make("java.util.base64$encoder", B64Variant::Url, true)),
        "getmimeencoder" => Ok(make("java.util.base64$encoder", B64Variant::Mime, true)),
        "getdecoder" => Ok(make("java.util.base64$decoder", B64Variant::Basic, true)),
        "geturldecoder" => Ok(make("java.util.base64$decoder", B64Variant::Url, true)),
        "getmimedecoder" => Ok(make("java.util.base64$decoder", B64Variant::Mime, true)),
        // Encoder
        "withoutpadding" => Ok(make("java.util.base64$encoder", variant, false)),
        "encodetostring" => {
            let data = java_byte_array(args.first().unwrap_or(&CfmlValue::Null));
            Ok(CfmlValue::string(b64_encode(&data, variant, pad)))
        }
        // encode() returns a byte[] of the ASCII encoding, not a String.
        "encode" => {
            let data = java_byte_array(args.first().unwrap_or(&CfmlValue::Null));
            Ok(CfmlValue::binary(
                b64_encode(&data, variant, pad).into_bytes(),
            ))
        }
        // Decoder. The argument is a String on the JVM but a byte[] overload
        // exists too, so accept either.
        "decode" => {
            let text = match args.first() {
                Some(CfmlValue::Binary(b)) => String::from_utf8_lossy(b).into_owned(),
                Some(other) => other.as_string(),
                None => String::new(),
            };
            Ok(CfmlValue::binary(b64_decode(&text)))
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

pub fn handle_java_date(method: &str, args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    // java.util.Date shim. Lucee/Adobe commonly construct it from epoch millis
    // (`new Date(0)` as a UTC base date for date math) and read `getTime()`.
    // State: `__millis` (epoch milliseconds, as a Java `long`). (PR #163.)
    let to_millis = |v: &CfmlValue| -> i64 {
        match v {
            CfmlValue::Int(n) => *n,
            CfmlValue::Double(d) => *d as i64,
            // A CFML date is a java.util.Date: its instant.
            CfmlValue::DateTime(d) => d.epoch_millis(),
            other => other.as_string().trim().parse::<i64>().unwrap_or(0),
        }
    };
    match method {
        "init" => {
            // `Date()` (no arg) = now; `Date(long)` = the given epoch millis.
            let millis = match args.first() {
                Some(v) => to_millis(v),
                None => now_millis(),
            };
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.util.date".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert("__millis".to_string(), CfmlValue::Int(millis));
            Ok(CfmlValue::strukt(shim))
        }
        "gettime" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(v) = shim.get("__millis") {
                    return Ok(CfmlValue::Int(to_millis(&v)));
                }
            }
            Ok(CfmlValue::Int(0))
        }
        "settime" => {
            if let CfmlValue::Struct(ref shim) = object {
                let millis = args.first().map(&to_millis).unwrap_or(0);
                let mut ns = shim.snapshot();
                ns.insert("__millis".to_string(), CfmlValue::Int(millis));
                return Ok(CfmlValue::strukt(ns));
            }
            Ok(CfmlValue::Null)
        }
        // These returned null, which is FALSY — so every `if (d1.before(d2))`
        // silently took the else branch and no comparison ever fired.
        "before" | "after" | "equals" | "compareto" => {
            let mine = match object {
                CfmlValue::Struct(shim) => shim.get("__millis").map(|v| to_millis(&v)).unwrap_or(0),
                _ => 0,
            };
            // The argument is another Date shim (read its `__millis`), or a bare
            // epoch-millis number.
            let theirs = match args.first() {
                Some(CfmlValue::Struct(s)) => s.get("__millis").map(|v| to_millis(&v)).unwrap_or(0),
                Some(other) => to_millis(other),
                None => 0,
            };
            Ok(match method {
                "before" => CfmlValue::Bool(mine < theirs),
                "after" => CfmlValue::Bool(mine > theirs),
                "equals" => CfmlValue::Bool(mine == theirs),
                // compareTo: negative / zero / positive, like Java.
                _ => CfmlValue::Int(match mine.cmp(&theirs) {
                    std::cmp::Ordering::Less => -1,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => 1,
                }),
            })
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

pub const THREAD_STATE_CLASS: &str = "java.lang.thread$state";
pub const STACK_TRACE_ELEMENT_CLASS: &str = "java.lang.stacktraceelement";

/// A `java.lang.StackTraceElement` (from `Thread.getStackTrace()`). Its string
/// form is Java's `class.method(file:line)`.
pub fn make_stack_trace_element(class: &str, method: &str, file: &str, line: i64) -> CfmlValue {
    let mut m = java_shim_map(STACK_TRACE_ELEMENT_CLASS);
    m.insert("__ste_class".to_string(), CfmlValue::string(class.to_string()));
    m.insert("__ste_method".to_string(), CfmlValue::string(method.to_string()));
    m.insert("__ste_file".to_string(), CfmlValue::string(file.to_string()));
    m.insert("__ste_line".to_string(), CfmlValue::Int(line));
    m.insert(
        "__value".to_string(),
        CfmlValue::string(format!("{}.{}({}:{})", class, method, file, line)),
    );
    CfmlValue::strukt(m)
}

pub fn handle_java_stack_trace_element(method: &str, object: &CfmlValue) -> CfmlResult {
    let get = |k: &str| match object {
        CfmlValue::Struct(s) => s.get(k).unwrap_or(CfmlValue::Null),
        _ => CfmlValue::Null,
    };
    match method {
        "getclassname" => Ok(get("__ste_class")),
        "getmethodname" => Ok(get("__ste_method")),
        "getfilename" => Ok(get("__ste_file")),
        "getlinenumber" => Ok(get("__ste_line")),
        "tostring" => Ok(get("__value")),
        "isnativemethod" => Ok(CfmlValue::Bool(false)),
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}
const THREAD_STATES: [&str; 6] =
    ["NEW", "RUNNABLE", "BLOCKED", "WAITING", "TIMED_WAITING", "TERMINATED"];

/// Is this Thread shim the running thread (`currentThread()`, or the class
/// object itself), rather than one a ThreadFactory handed out?
pub fn is_current_thread(object: &CfmlValue) -> bool {
    matches!(object, CfmlValue::Struct(s)
        if s.get("__current_thread").map(|v| v.is_true()).unwrap_or(false))
}

pub fn handle_java_thread(method: &str, args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    // "threadgroup" is a nested shim for java.lang.ThreadGroup accessed via
    // Thread.getThreadGroup(). We route its own methods here too.
    if let CfmlValue::Struct(ref shim) = object {
        if shim
            .get("__java_class")
            .map(|v| v.as_string())
            .unwrap_or_default()
            == "java.lang.threadgroup"
        {
            return match method {
                "getname" => Ok(shim
                    .get("__name")
                    .unwrap_or(CfmlValue::string("main".to_string()))),
                _ => Ok(CfmlValue::Null),
            };
        }
        // java.lang.Thread$State, from getState(): an enum constant.
        if shim.get("__java_class").map(|v| v.as_string()).unwrap_or_default()
            == THREAD_STATE_CLASS
        {
            let name = shim.get("__value").map(|v| v.as_string()).unwrap_or_default();
            return match method {
                "name" | "tostring" => Ok(CfmlValue::string(name)),
                "ordinal" => Ok(CfmlValue::Int(
                    THREAD_STATES.iter().position(|s| *s == name).unwrap_or(0) as i64,
                )),
                "equals" => Ok(CfmlValue::Bool(
                    args.first().map(|a| a.as_string() == name).unwrap_or(false),
                )),
                _ => Err(CfmlError::shim_unhandled(method)),
            };
        }
    }
    match method {
        "init" | "currentthread" => {
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.lang.thread".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert(
                "__name".to_string(),
                CfmlValue::string(current_thread_name()),
            );
            // The thread running this code, as opposed to one a ThreadFactory
            // made: its interrupt flag and context class loader live on the VM.
            shim.insert("__current_thread".to_string(), CfmlValue::Bool(true));
            Ok(CfmlValue::strukt(shim))
        }
        // The current thread is running; a ThreadFactory thread is never
        // started (the executor shims run tasks directly), so it is still NEW.
        "getstate" => {
            let state = if is_current_thread(object) { "RUNNABLE" } else { "NEW" };
            let mut m = ValueMap::default();
            m.insert(
                "__java_class".to_string(),
                CfmlValue::string(THREAD_STATE_CLASS.to_string()),
            );
            m.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            m.insert("__value".to_string(), CfmlValue::string(state.to_string()));
            Ok(CfmlValue::strukt(m))
        }
        // Thread.setName(x) — ThreadFactory.cfc renames the thread it just got
        // from the default factory, then hands it to the pool. The name must
        // survive on the shim so the executor can read it back.
        "setname" => {
            if let CfmlValue::Struct(ref shim) = object {
                let mut m = shim.snapshot();
                m.insert(
                    "__name".to_string(),
                    CfmlValue::string(args.first().map(|v| v.as_string()).unwrap_or_default()),
                );
                return Ok(CfmlValue::strukt(m));
            }
            Ok(CfmlValue::Null)
        }
        "getname" => {
            if let CfmlValue::Struct(ref shim) = object {
                Ok(shim
                    .get("__name")
                    .unwrap_or(CfmlValue::string("main".to_string())))
            } else {
                Ok(CfmlValue::string("main".to_string()))
            }
        }
        "getthreadgroup" => {
            let mut tg = ValueMap::default();
            tg.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.lang.threadgroup".to_string()),
            );
            tg.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            tg.insert("__name".to_string(), CfmlValue::string("main".to_string()));
            Ok(CfmlValue::strukt(tg))
        }
        "getpriority" => Ok(CfmlValue::Int(5)),
        "isdaemon" => Ok(CfmlValue::Bool(false)),
        // Object.hashCode(): stable for the thread's lifetime and distinct per
        // thread. cbproxies' BaseProxy compares `getCurrentThread().hashCode()`
        // between construction and the proxy call to decide whether it is on
        // another thread.
        "hashcode" => {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            if is_current_thread(object) {
                std::thread::current().id().hash(&mut h);
            } else if let CfmlValue::Struct(s) = object {
                s.get("__name").map(|v| v.as_string()).unwrap_or_default().hash(&mut h);
            }
            Ok(CfmlValue::Int((h.finish() & 0x7fff_ffff) as i64))
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

/// Java `InetAddress.isLoopbackAddress()` semantics: true for the entire IPv4
/// 127.0.0.0/8 block and the IPv6 loopback `::1` (in any zero-padded / compressed
/// form), plus the literal host "localhost". Rust's address parsers canonicalise
/// "::1", "0:0:0:0:0:0:0:1" and "0000:…:0001" to the same value.
fn is_loopback_addr(addr: &str) -> bool {
    let a = addr.trim().to_lowercase();
    if a == "localhost" {
        return true;
    }
    if let Ok(v4) = a.parse::<std::net::Ipv4Addr>() {
        return v4.is_loopback();
    }
    if let Ok(v6) = a.parse::<std::net::Ipv6Addr>() {
        return v6.is_loopback();
    }
    false
}

pub fn handle_java_inetaddress(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    match method {
        // `createObject("java", "java.net.InetAddress")` lands here via the
        // "init" path. Java's InetAddress has no public constructor, but we must
        // still return a non-null class-reference shim so the static factory
        // methods can be dispatched on it (e.g.
        // `createObject(...).getLocalHost()`); otherwise the receiver is null
        // and the chained call throws since v0.119.0.
        "init" => {
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.net.inetaddress".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            Ok(CfmlValue::strukt(shim))
        }
        "getlocalhost" => {
            let hostname = std::env::var("HOSTNAME")
                .or_else(|_| std::env::var("HOST"))
                .unwrap_or_else(|_| "localhost".to_string());
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.net.inetaddress".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert(
                "__hostname".to_string(),
                CfmlValue::string(hostname.clone()),
            );
            shim.insert(
                "__address".to_string(),
                CfmlValue::string("127.0.0.1".to_string()),
            );
            Ok(CfmlValue::strukt(shim))
        }
        "getbyname" => {
            let hostname = args
                .first()
                .map(|a| a.as_string())
                .unwrap_or_else(|| "localhost".to_string());
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.net.inetaddress".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert(
                "__hostname".to_string(),
                CfmlValue::string(hostname.clone()),
            );
            // Resolve the address. An IP literal is stored as-is; "localhost"
            // short-circuits to the IPv4 loopback like real Java; anything else
            // goes through the resolver.
            //
            // This used to round-trip the NAME as the address, so
            // `getByName("example.com").getHostAddress()` handed back
            // "example.com" as though it were an IP — a string that looks like a
            // successful lookup and fails much later, wherever it is used as an
            // address. Java resolves or throws UnknownHostException; do the same.
            let address = if hostname.eq_ignore_ascii_case("localhost") {
                "127.0.0.1".to_string()
            } else if hostname.parse::<std::net::IpAddr>().is_ok() {
                hostname.clone()
            } else {
                use std::net::ToSocketAddrs;
                match (hostname.as_str(), 0u16).to_socket_addrs() {
                    Ok(mut addrs) => match addrs.next() {
                        Some(a) => a.ip().to_string(),
                        None => {
                            return Err(CfmlError::new(
                                format!("{}: Name or service not known", hostname),
                                CfmlErrorType::Custom(
                                    "java.net.UnknownHostException".to_string(),
                                ),
                            ))
                        }
                    },
                    Err(e) => {
                        return Err(CfmlError::new(
                            format!("{}: {}", hostname, e),
                            CfmlErrorType::Custom("java.net.UnknownHostException".to_string()),
                        ))
                    }
                }
            };
            shim.insert(
                "__address".to_string(),
                CfmlValue::string(address),
            );
            Ok(CfmlValue::strukt(shim))
        }
        "isloopbackaddress" => {
            if let CfmlValue::Struct(ref shim) = object {
                let addr = shim
                    .get("__address")
                    .map(|v| v.as_string())
                    .unwrap_or_default();
                return Ok(CfmlValue::Bool(is_loopback_addr(&addr)));
            }
            Ok(CfmlValue::Bool(false))
        }
        "gethostname" | "gethostaddress" | "getcanonicalhostname" | "tostring" => {
            if let CfmlValue::Struct(ref shim) = object {
                let key = match method {
                    "gethostname" | "tostring" => "__hostname",
                    "gethostaddress" => "__address",
                    _ => "__hostname",
                };
                Ok(shim
                    .get(key)
                    .unwrap_or(CfmlValue::string("localhost".to_string())))
            } else {
                Ok(CfmlValue::string("localhost".to_string()))
            }
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

/// Default TCP port for a scheme, matching java.net.URL.getDefaultPort().
/// Unknown schemes return -1 (Java's sentinel for "no default").
fn url_default_port(protocol: &str) -> i64 {
    match protocol.to_ascii_lowercase().as_str() {
        "http" => 80,
        "https" => 443,
        "ftp" => 21,
        "file" => -1,
        _ => -1,
    }
}

/// Parse a spec string into the java.net.URL component parts. No JVM, no I/O —
/// a best-effort structural parse covering the accessor surface real CFML code
/// uses (protocol/host/port/path/query/ref/authority/file). Follows java.net.URL
/// conventions: getPort() is -1 when the URL omits the port (default port is a
/// separate getDefaultPort()); getFile() is path+"?"+query; getPath() is bare.
fn parse_url_parts(spec: &str) -> ValueMap {
    let mut m = ValueMap::default();
    let mut rest = spec.trim();

    // protocol: leading "<scheme>:" (scheme is [A-Za-z][A-Za-z0-9+.-]*)
    let mut protocol = String::new();
    if let Some(colon) = rest.find(':') {
        let candidate = &rest[..colon];
        if !candidate.is_empty()
            && candidate.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false)
            && candidate
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '.' || c == '-')
        {
            protocol = candidate.to_string();
            rest = &rest[colon + 1..];
        }
    }

    // fragment (ref): split off trailing "#..."
    let mut reference = String::new();
    if let Some(hash) = rest.find('#') {
        reference = rest[hash + 1..].to_string();
        rest = &rest[..hash];
    }

    // authority: present when the remainder begins with "//"
    let mut authority = String::new();
    let mut userinfo = String::new();
    let mut host = String::new();
    let mut port: i64 = -1;
    if let Some(after) = rest.strip_prefix("//") {
        let auth_end = after.find(['/', '?']).unwrap_or(after.len());
        authority = after[..auth_end].to_string();
        rest = &after[auth_end..];

        let mut auth_body = authority.as_str();
        if let Some(at) = auth_body.rfind('@') {
            userinfo = auth_body[..at].to_string();
            auth_body = &auth_body[at + 1..];
        }
        // host:port — an IPv6 literal is bracketed [::1]:8080
        if let Some(rb) = auth_body.rfind(']') {
            host = auth_body[..=rb].to_string();
            if let Some(colon) = auth_body[rb + 1..].find(':') {
                if let Ok(p) = auth_body[rb + 1 + colon + 1..].parse::<i64>() {
                    port = p;
                }
            }
        } else if let Some(colon) = auth_body.rfind(':') {
            host = auth_body[..colon].to_string();
            if let Ok(p) = auth_body[colon + 1..].parse::<i64>() {
                port = p;
            }
        } else {
            host = auth_body.to_string();
        }
    }

    // query: split off trailing "?..."
    let mut query = String::new();
    if let Some(q) = rest.find('?') {
        query = rest[q + 1..].to_string();
        rest = &rest[..q];
    }
    let path = rest.to_string();

    let file = if query.is_empty() {
        path.clone()
    } else {
        format!("{}?{}", path, query)
    };

    m.insert("__java_class".to_string(), CfmlValue::string("java.net.url".to_string()));
    m.insert("__java_shim".to_string(), CfmlValue::Bool(true));
    m.insert("__spec".to_string(), CfmlValue::string(spec.to_string()));
    m.insert("__protocol".to_string(), CfmlValue::string(protocol));
    m.insert("__authority".to_string(), CfmlValue::string(authority));
    m.insert("__userinfo".to_string(), CfmlValue::string(userinfo));
    m.insert("__host".to_string(), CfmlValue::string(host));
    m.insert("__port".to_string(), CfmlValue::Int(port));
    m.insert("__path".to_string(), CfmlValue::string(path));
    m.insert("__query".to_string(), CfmlValue::string(query));
    m.insert("__ref".to_string(), CfmlValue::string(reference));
    m.insert("__file".to_string(), CfmlValue::string(file));
    m
}

/// Value-equality for two `java.net.URL` shims, matching `java.net.URL.equals()`
/// semantics: same protocol (case-insensitive), same host (case-insensitive),
/// same effective port (a `-1` resolves to the scheme default), same file
/// (path+query) and same ref (anchor). Used by both the `equals()` method and
/// the CFML `eq` operator so two URLs built from the same spec compare equal and
/// two different URLs do not (GH #238). Non-URL operands compare unequal.
pub fn url_shim_equals(a: &CfmlValue, b: &CfmlValue) -> bool {
    let is_url = |v: &CfmlValue| -> bool {
        matches!(v, CfmlValue::Struct(s)
            if s.get("__java_class")
                .map(|c| c.as_string().eq_ignore_ascii_case("java.net.url"))
                .unwrap_or(false))
    };
    if !is_url(a) || !is_url(b) {
        return false;
    }
    let get = |v: &CfmlValue, k: &str| -> String {
        if let CfmlValue::Struct(s) = v {
            s.get(k).map(|x| x.as_string()).unwrap_or_default()
        } else {
            String::new()
        }
    };
    let port = |v: &CfmlValue| -> i64 {
        let raw = if let CfmlValue::Struct(s) = v {
            match s.get("__port") {
                Some(CfmlValue::Int(i)) => i,
                Some(o) => o.as_string().trim().parse().unwrap_or(-1),
                None => -1,
            }
        } else {
            -1
        };
        if raw == -1 {
            url_default_port(&get(v, "__protocol"))
        } else {
            raw
        }
    };
    get(a, "__protocol").eq_ignore_ascii_case(&get(b, "__protocol"))
        && get(a, "__host").eq_ignore_ascii_case(&get(b, "__host"))
        && port(a) == port(b)
        && get(a, "__file") == get(b, "__file")
        && get(a, "__ref") == get(b, "__ref")
}

/// `java.net.URL` shim (no JVM). Covers the parse/accessor surface; network I/O
/// (openConnection/openStream/getContent) throws — there is no JVM behind it.
/// See GH #231.
pub fn handle_java_url(method: &str, args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    let get = |key: &str| -> CfmlValue {
        if let CfmlValue::Struct(ref s) = object {
            s.get(key).unwrap_or(CfmlValue::Null)
        } else {
            CfmlValue::Null
        }
    };
    match method {
        // `createObject("java","java.net.URL")` lands here with empty args: return
        // the bare class-reference shim so a chained `.init(spec)` can build it.
        "init" => {
            match args.len() {
                0 => {
                    let mut shim = ValueMap::default();
                    shim.insert(
                        "__java_class".to_string(),
                        CfmlValue::string("java.net.url".to_string()),
                    );
                    shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
                    Ok(CfmlValue::strukt(shim))
                }
                1 => Ok(CfmlValue::strukt(parse_url_parts(&args[0].as_string()))),
                // URL(protocol, host, port, file) / URL(protocol, host, file):
                // reassemble into a spec then parse for uniform accessors.
                _ => {
                    let protocol = args[0].as_string();
                    let host = args[1].as_string();
                    let (port, file) = if args.len() >= 4 {
                        (args[2].as_string(), args[3].as_string())
                    } else {
                        (String::new(), args[2].as_string())
                    };
                    let hostport = if port.is_empty() || port == "-1" {
                        host
                    } else {
                        format!("{}:{}", host, port)
                    };
                    let file = if file.is_empty() || file.starts_with('/') || file.starts_with('?') {
                        file
                    } else {
                        format!("/{}", file)
                    };
                    let spec = format!("{}://{}{}", protocol, hostport, file);
                    Ok(CfmlValue::strukt(parse_url_parts(&spec)))
                }
            }
        }
        "getprotocol" => Ok(get("__protocol")),
        "gethost" => Ok(get("__host")),
        "getport" => Ok(match get("__port") {
            CfmlValue::Null => CfmlValue::Int(-1),
            v => v,
        }),
        "getdefaultport" => {
            let protocol = get("__protocol").as_string();
            Ok(CfmlValue::Int(url_default_port(&protocol)))
        }
        "getpath" => Ok(get("__path")),
        "getquery" => {
            // Java returns null (not "") when there is no query component.
            match get("__query") {
                CfmlValue::String(s) if s.is_empty() => Ok(CfmlValue::Null),
                v => Ok(v),
            }
        }
        "getref" => match get("__ref") {
            CfmlValue::String(s) if s.is_empty() => Ok(CfmlValue::Null),
            v => Ok(v),
        },
        "getfile" => Ok(get("__file")),
        "getauthority" => match get("__authority") {
            CfmlValue::String(s) if s.is_empty() => Ok(CfmlValue::Null),
            v => Ok(v),
        },
        "getuserinfo" => match get("__userinfo") {
            CfmlValue::String(s) if s.is_empty() => Ok(CfmlValue::Null),
            v => Ok(v),
        },
        "tostring" | "toexternalform" => Ok(get("__spec")),
        // java.net.URL.equals() — value equality, not identity. TestBox's
        // equalize() falls here once isStruct() reports false for the shim
        // (GH #238).
        "equals" => {
            let other = args.into_iter().next().unwrap_or(CfmlValue::Null);
            Ok(CfmlValue::Bool(url_shim_equals(object, &other)))
        }
        "openconnection" | "openstream" | "getcontent" | "getinputstream" => {
            Err(CfmlError::runtime(format!(
                "java.net.URL.{}() requires network I/O, which RustCFML has no JVM \
                 to provide. Use <cfhttp> for HTTP requests.",
                method
            )))
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

pub fn handle_java_file(method: &str, args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    match method {
        "init" => {
            // `new File(pathname)` and the two-argument `new File(parent, child)`,
            // where `parent` is either a path string or another File shim. The
            // second argument used to be dropped silently, so the standard
            // `new File(dir, name)` idiom operated on the DIRECTORY (GH #378).
            // Java resolves the child against the parent; an absolute-looking
            // child is still treated as relative to the parent (unlike a plain
            // concat), and a blank parent yields the child alone.
            let path = match args.len() {
                0 => String::new(),
                1 => args
                    .first()
                    .map(|a| a.as_string())
                    .unwrap_or_default(),
                _ => {
                    let parent = java_path_arg(&args[0])
                        .unwrap_or_else(|| args[0].as_string());
                    let child = java_path_arg(&args[1])
                        .unwrap_or_else(|| args[1].as_string());
                    let child = child.trim_start_matches(['/', '\\']);
                    let parent_trimmed = parent.trim_end_matches(['/', '\\']);
                    if parent_trimmed.is_empty() {
                        // A parent of "" contributes nothing; a parent that was
                        // nothing BUT separators ("/") is the root, and Java
                        // keeps it — `new File("/", "x")` is "/x", not "x".
                        if parent.is_empty() {
                            child.to_string()
                        } else {
                            format!("{}{}", std::path::MAIN_SEPARATOR, child)
                        }
                    } else if child.is_empty() {
                        parent_trimmed.to_string()
                    } else {
                        format!("{}{}{}", parent_trimmed, std::path::MAIN_SEPARATOR, child)
                    }
                }
            };
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.io.file".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert("__path".to_string(), CfmlValue::string(path));
            // Static fields exposed as instance keys so both
            // `File.separator` and `f.separator` resolve (GitHub #245). Reading
            // an absent one used to throw `Variable 'separator' is undefined`.
            let sep = std::path::MAIN_SEPARATOR.to_string();
            let path_sep = if cfg!(unix) { ":" } else { ";" }.to_string();
            shim.insert("separator".to_string(), CfmlValue::string(sep.clone()));
            shim.insert("separatorChar".to_string(), CfmlValue::string(sep));
            shim.insert("pathSeparator".to_string(), CfmlValue::string(path_sep.clone()));
            shim.insert("pathSeparatorChar".to_string(), CfmlValue::string(path_sep));
            Ok(CfmlValue::strukt(shim))
        }
        "mkdirs" | "mkdir" => {
            // mkdirs() creates the directory and all missing parents; mkdir()
            // creates a single level (parent must exist). Both return boolean
            // per the JDK contract: true if created, false on failure — no throw
            // (GitHub #245). Wheels uses this as its cross-engine recursive-mkdir
            // idiom because Adobe CF rejects DirectoryCreate's createPath flag.
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::String(path)) = shim.get("__path") {
                    let p = std::path::Path::new(path.as_str());
                    // JDK returns false (not error) if the directory already exists.
                    if p.is_dir() {
                        return Ok(CfmlValue::Bool(false));
                    }
                    let res = if method == "mkdirs" {
                        std::fs::create_dir_all(p)
                    } else {
                        std::fs::create_dir(p)
                    };
                    return Ok(CfmlValue::Bool(res.is_ok()));
                }
            }
            Ok(CfmlValue::Bool(false))
        }
        "delete" => {
            // File.delete(): remove a file or (empty) directory; boolean result,
            // no throw — matches the JDK contract.
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::String(path)) = shim.get("__path") {
                    let p = std::path::Path::new(path.as_str());
                    let res = if p.is_dir() {
                        std::fs::remove_dir(p)
                    } else {
                        std::fs::remove_file(p)
                    };
                    return Ok(CfmlValue::Bool(res.is_ok()));
                }
            }
            Ok(CfmlValue::Bool(false))
        }
        // `renameTo(dest)` returned null and the file was never renamed — a
        // failed move that reported nothing at all. The JDK contract is a
        // boolean result with no throw, same as `delete` above.
        "renameto" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::String(path)) = shim.get("__path") {
                    // The destination is another File shim, or a bare path string.
                    let dest = match args.first() {
                        Some(CfmlValue::Struct(d)) => {
                            d.get("__path").map(|v| v.as_string()).unwrap_or_default()
                        }
                        Some(other) => other.as_string(),
                        None => String::new(),
                    };
                    if dest.is_empty() {
                        return Ok(CfmlValue::Bool(false));
                    }
                    return Ok(CfmlValue::Bool(
                        std::fs::rename(path.as_str(), &dest).is_ok(),
                    ));
                }
            }
            Ok(CfmlValue::Bool(false))
        }
        "createnewfile" => {
            // Atomically create a new empty file; true if created, false if it
            // already existed (JDK contract).
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::String(path)) = shim.get("__path") {
                    let p = std::path::Path::new(path.as_str());
                    if p.exists() {
                        return Ok(CfmlValue::Bool(false));
                    }
                    return Ok(CfmlValue::Bool(std::fs::File::create(p).is_ok()));
                }
            }
            Ok(CfmlValue::Bool(false))
        }
        "getparent" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::String(path)) = shim.get("__path") {
                    return Ok(std::path::Path::new(path.as_str())
                        .parent()
                        .map(|p| CfmlValue::string(p.to_string_lossy().to_string()))
                        .unwrap_or(CfmlValue::Null));
                }
            }
            Ok(CfmlValue::Null)
        }
        "tostring" | "getpath" => {
            // java.io.File.toString()/getPath() both return the pathname string
            // exactly as the File was constructed with it. getPath() had no arm
            // at all, so it fell through to the unhandled-method error the
            // caller then saw as an empty string.
            if let CfmlValue::Struct(ref shim) = object {
                return Ok(shim
                    .get("__path")
                    .unwrap_or(CfmlValue::string(String::new())));
            }
            Ok(CfmlValue::string(String::new()))
        }
        "getabsolute_path" | "getabsolutepath" => {
            // getAbsolutePath() makes the path absolute but does NOT collapse
            // `.`/`..` segments (Java leaves them for getCanonicalPath).
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::String(path)) = shim.get("__path") {
                    let p = std::path::Path::new(path.as_str());
                    if p.is_absolute() {
                        return Ok(CfmlValue::string(path.to_string()));
                    }
                    if let Ok(cwd) = std::env::current_dir() {
                        return Ok(CfmlValue::string(
                            cwd.join(path.as_str()).to_string_lossy().to_string(),
                        ));
                    }
                }
            }
            Ok(CfmlValue::string(String::new()))
        }
        "getcanonicalpath" => {
            // Absolute, symlinks resolved, `.`/`..` applied and no trailing
            // separator, for paths that don't exist too (Wheels' path-traversal
            // guard relies on this to detect escapes from the assets directory).
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::String(path)) = shim.get("__path") {
                    return Ok(CfmlValue::string(cfml_common::vfs::canonical_path(path.as_str())));
                }
            }
            Ok(CfmlValue::string(String::new()))
        }
        "isabsolute" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::String(path)) = shim.get("__path") {
                    return Ok(CfmlValue::Bool(std::path::Path::new(path.as_str()).is_absolute()));
                }
            }
            Ok(CfmlValue::Bool(false))
        }
        "exists" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::String(path)) = shim.get("__path") {
                    return Ok(CfmlValue::Bool(std::path::Path::new(path.as_str()).exists()));
                }
            }
            Ok(CfmlValue::Bool(false))
        }
        "isfile" | "is_directory" | "isdirectory" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::String(path)) = shim.get("__path") {
                    let p = std::path::Path::new(path.as_str());
                    return Ok(CfmlValue::Bool(if method == "isfile" {
                        p.is_file()
                    } else {
                        p.is_dir()
                    }));
                }
            }
            Ok(CfmlValue::Bool(false))
        }
        "getname" => {
            // Pure string work in Java — the file need not exist. This used to
            // share the metadata-gated arm below, so getName() on a path with
            // nothing behind it returned the integer 0 instead of the filename.
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::String(path)) = shim.get("__path") {
                    if let Some(n) = std::path::Path::new(path.as_str()).file_name() {
                        return Ok(CfmlValue::string(n.to_string_lossy().to_string()));
                    }
                }
            }
            Ok(CfmlValue::string(String::new()))
        }
        "lastmodified" | "length" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::String(path)) = shim.get("__path") {
                    if let Ok(meta) = std::fs::metadata(path.as_str()) {
                        if method == "lastmodified" {
                            if let Ok(t) = meta.modified() {
                                let d = t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                                return Ok(CfmlValue::Double(d.as_millis() as f64));
                            }
                        } else {
                            return Ok(CfmlValue::Int(meta.len() as i64));
                        }
                    }
                }
            }
            Ok(CfmlValue::Int(0))
        }
        "tourl" | "touri" => {
            // File.toURL()/toURI() returns a java.net.URL/URI. cbjavaloader only
            // stuffs the result into a URL[] it hands to a (deferred) class
            // loader and never dereferences it, so a `file:` string suffices.
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::String(path)) = shim.get("__path") {
                    return Ok(CfmlValue::string(format!("file:{}", path)));
                }
            }
            Ok(CfmlValue::string(String::new()))
        }
        "topath" => {
            // File.toPath() returns a java.nio.file.Path. This is the portable
            // alternative to Paths.get(…), which Lucee can't dispatch to
            // cleanly due to its String/varargs signature.
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(path) = shim.get("__path") {
                    let mut ps = ValueMap::default();
                    ps.insert(
                        "__java_class".to_string(),
                        CfmlValue::string("java.nio.file.paths".to_string()),
                    );
                    ps.insert("__java_shim".to_string(), CfmlValue::Bool(true));
                    ps.insert("__path".to_string(), path.clone());
                    return Ok(CfmlValue::strukt(ps));
                }
            }
            Ok(CfmlValue::Null)
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

/// Extract a filesystem path string from an argument that may be either a
/// java.nio.file.Path / java.io.File shim struct (carrying `__path`) or a
/// plain string.
fn java_path_arg(arg: &CfmlValue) -> Option<String> {
    match arg {
        CfmlValue::String(s) => Some(s.to_string()),
        CfmlValue::Struct(shim) => match shim.get("__path") {
            Some(CfmlValue::String(p)) => Some(p.to_string()),
            _ => None,
        },
        _ => None,
    }
}

/// java.nio.file.Files — static helper class. The CreateObject shim carries no
/// state; the path is always passed as the first argument (a Path shim or a
/// string). Only the members Wheels' plugin loader uses are implemented:
/// isSymbolicLink (does NOT follow links) and delete (removes the link/file
/// itself without following symlinks).
pub fn handle_java_files(method: &str, args: Vec<CfmlValue>, _object: &CfmlValue) -> CfmlResult {
    match method {
        "init" => {
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.nio.file.files".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            Ok(CfmlValue::strukt(shim))
        }
        "issymboliclink" => {
            if let Some(path) = args.first().and_then(java_path_arg) {
                let is_link = std::fs::symlink_metadata(&path)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false);
                return Ok(CfmlValue::Bool(is_link));
            }
            Ok(CfmlValue::Bool(false))
        }
        // These returned null and performed NO I/O — a write path that appears
        // to succeed while nothing reaches disk. Java signals failure by
        // throwing IOException, so a real error surfaces rather than a bool.
        "write" | "writestring" => {
            let Some(path) = args.first().and_then(java_path_arg) else {
                return Err(CfmlError::runtime(
                    "Files.write: first argument must be a Path or path string".to_string(),
                ));
            };
            // Content is a byte[] (CFML Array of ints), Binary, or a string.
            let bytes: Vec<u8> = match args.get(1) {
                Some(CfmlValue::Binary(b)) => b.to_vec(),
                Some(v @ CfmlValue::Array(_)) => java_byte_array(v),
                Some(other) => cfml_common::utf16::java_bytes(other.as_string()),
                None => Vec::new(),
            };
            std::fs::write(&path, &bytes).map_err(|e| {
                CfmlError::io_exception(format!("Files.write({}): {}", path, e))
            })?;
            // Java returns the Path it wrote to.
            Ok(args.into_iter().next().unwrap_or(CfmlValue::Null))
        }
        "copy" | "move" => {
            let (Some(src), Some(dst)) = (
                args.first().and_then(java_path_arg),
                args.get(1).and_then(java_path_arg),
            ) else {
                return Err(CfmlError::runtime(format!(
                    "Files.{}: source and target must both be a Path or path string",
                    method
                )));
            };
            if method == "copy" {
                std::fs::copy(&src, &dst).map_err(|e| {
                    CfmlError::io_exception(format!("Files.copy({} -> {}): {}", src, dst, e))
                })?;
            } else {
                std::fs::rename(&src, &dst).map_err(|e| {
                    CfmlError::io_exception(format!("Files.move({} -> {}): {}", src, dst, e))
                })?;
            }
            // Java returns the target Path.
            Ok(args.into_iter().nth(1).unwrap_or(CfmlValue::Null))
        }
        "createdirectories" | "createdirectory" => {
            let Some(path) = args.first().and_then(java_path_arg) else {
                return Err(CfmlError::runtime(
                    "Files.createDirectories: argument must be a Path or path string".to_string(),
                ));
            };
            let res = if method == "createdirectories" {
                std::fs::create_dir_all(&path)
            } else {
                std::fs::create_dir(&path)
            };
            res.map_err(|e| {
                CfmlError::io_exception(format!("Files.{}({}): {}", method, path, e))
            })?;
            Ok(args.into_iter().next().unwrap_or(CfmlValue::Null))
        }
        "readallbytes" => {
            let Some(path) = args.first().and_then(java_path_arg) else {
                return Err(CfmlError::runtime(
                    "Files.readAllBytes: argument must be a Path or path string".to_string(),
                ));
            };
            let data = cfml_common::vfs::read_regular_file(&path).map_err(|e| {
                CfmlError::io_exception(format!("Files.readAllBytes({}): {}", path, e))
            })?;
            // Same "native byte[]" shape as String.getBytes() — a CFML Array of
            // signed ints — so arrayLen()/1-based indexing work on the result
            // (GH #271). Returning Binary here made arrayLen() report 0.
            Ok(bytes_to_signed_array(&data))
        }
        "delete" => {
            // Files.delete removes the symlink/file itself and does NOT follow
            // links. On Unix std::fs::remove_file removes a symlink without
            // touching its target; fall back to remove_dir for an empty dir.
            if let Some(path) = args.first().and_then(java_path_arg) {
                let p = std::path::Path::new(&path);
                let meta = std::fs::symlink_metadata(p);
                let res = match meta {
                    Ok(m) if m.file_type().is_dir() => std::fs::remove_dir(p),
                    _ => std::fs::remove_file(p),
                };
                if let Err(e) = res {
                    return Err(CfmlError::runtime(format!(
                        "java.nio.file.Files.delete failed for '{}': {}",
                        path, e
                    )));
                }
            }
            Ok(CfmlValue::Null)
        }
        "exists" => {
            // Files.exists(path) — follows symlinks like the real API default.
            if let Some(path) = args.first().and_then(java_path_arg) {
                return Ok(CfmlValue::Bool(std::path::Path::new(&path).exists()));
            }
            Ok(CfmlValue::Bool(false))
        }
        "isdirectory" => {
            if let Some(path) = args.first().and_then(java_path_arg) {
                return Ok(CfmlValue::Bool(std::path::Path::new(&path).is_dir()));
            }
            Ok(CfmlValue::Bool(false))
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

/// java.lang.ProcessBuilder — supports the `init(List<String> command)` →
/// `start()` → Process pattern Wheels uses to shell out to `ln -s`. ACF/Lucee
/// resolve ProcessBuilder's List ctor cleanly (unlike Files' varargs), so the
/// tests deliberately go through it. We collapse start()+waitFor() by running
/// the command to completion synchronously inside start() — the caller always
/// calls waitFor() immediately, so this is behaviourally equivalent.
pub fn handle_java_processbuilder(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    match method {
        "init" => {
            // command is supplied as an array (List) or as varargs strings.
            let cmd: Vec<CfmlValue> = match args.first() {
                Some(CfmlValue::Array(a)) => a.iter().collect(),
                _ => args.clone(),
            };
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.lang.processbuilder".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert("__command".to_string(), CfmlValue::array(cmd));
            Ok(CfmlValue::strukt(shim))
        }
        "command" => {
            // ProcessBuilder.command(list) sets and returns the builder.
            if let CfmlValue::Struct(ref shim) = object {
                let cmd: Vec<CfmlValue> = match args.first() {
                    Some(CfmlValue::Array(a)) => a.iter().collect(),
                    _ => args.clone(),
                };
                shim.insert("__command".to_string(), CfmlValue::array(cmd));
                return Ok(CfmlValue::Struct(shim.clone()));
            }
            Ok(object.clone())
        }
        "start" => {
            if let CfmlValue::Struct(ref shim) = object {
                let parts: Vec<String> = match shim.get("__command") {
                    Some(CfmlValue::Array(a)) => a.iter().map(|v| v.as_string()).collect(),
                    _ => vec![],
                };
                if parts.is_empty() {
                    return Err(CfmlError::runtime(
                        "ProcessBuilder.start() called with empty command".to_string(),
                    ));
                }
                let mut command = std::process::Command::new(&parts[0]);
                command.args(&parts[1..]);
                let exit_code = match command.status() {
                    Ok(status) => status.code().unwrap_or(-1),
                    Err(e) => {
                        return Err(CfmlError::runtime(format!(
                            "ProcessBuilder.start() failed to launch '{}': {}",
                            parts[0], e
                        )));
                    }
                };
                let mut proc = ValueMap::default();
                proc.insert(
                    "__java_class".to_string(),
                    CfmlValue::string("java.lang.process".to_string()),
                );
                proc.insert("__java_shim".to_string(), CfmlValue::Bool(true));
                proc.insert("__exitcode".to_string(), CfmlValue::Int(exit_code as i64));
                return Ok(CfmlValue::strukt(proc));
            }
            Ok(CfmlValue::Null)
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

/// java.lang.Process — the handle returned by ProcessBuilder.start(). Since we
/// run the command synchronously, waitFor()/exitValue() just report the
/// captured exit code.
pub fn handle_java_process(method: &str, _args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    match method {
        "waitfor" | "exitvalue" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(code) = shim.get("__exitcode") {
                    return Ok(code);
                }
            }
            Ok(CfmlValue::Int(0))
        }
        "isalive" => Ok(CfmlValue::Bool(false)),
        "destroy" | "destroyforcibly" => Ok(CfmlValue::Null),
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

pub fn handle_java_system(method: &str, args: Vec<CfmlValue>, _object: &CfmlValue) -> CfmlResult {
    match method {
        // `arraycopy(src, srcPos, dest, destPos, length)` returned null and
        // copied NOTHING — a data-movement call that reported success while the
        // destination stayed untouched. Copies in place through the shared
        // handle, so the caller's `dest` array actually changes (Java's
        // arraycopy mutates the destination; it returns void).
        "arraycopy" => {
            let (src, dest) = match (args.first(), args.get(2)) {
                (Some(CfmlValue::Array(s)), Some(CfmlValue::Array(d))) => (s, d),
                _ => {
                    return Err(CfmlError::runtime(
                        "System.arraycopy: src and dest must both be arrays".to_string(),
                    ))
                }
            };
            let num = |i: usize| -> i64 {
                args.get(i)
                    .map(|a| a.as_string().trim().parse::<i64>().unwrap_or(0))
                    .unwrap_or(0)
            };
            let (src_pos, dest_pos, length) = (num(1), num(3), num(4));
            let src_items = src.with_read(|v| v.clone());
            let src_len = src_items.len() as i64;
            let dest_len = dest.with_read(|v| v.len() as i64);
            if src_pos < 0
                || dest_pos < 0
                || length < 0
                || src_pos + length > src_len
                || dest_pos + length > dest_len
            {
                return Err(CfmlError::new(
                    format!(
                        "System.arraycopy: out of bounds (srcPos={src_pos}, destPos={dest_pos}, \
                         length={length}, src.length={src_len}, dest.length={dest_len})"
                    ),
                    CfmlErrorType::Custom(
                        "java.lang.ArrayIndexOutOfBoundsException".to_string(),
                    ),
                ));
            }
            dest.with_write(|d| {
                for i in 0..length as usize {
                    d[dest_pos as usize + i] = src_items[src_pos as usize + i].clone();
                }
            });
            Ok(CfmlValue::Null)
        }
        "init" => {
            // java.lang.System is a static-only class in real Java, but we
            // return a shim struct so both init() and static-style access work.
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.lang.system".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            // Expose `out` as a nested shim so `system.out.println(...)` works.
            let mut out = ValueMap::default();
            out.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.lang.system.out".to_string()),
            );
            out.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert("out".to_string(), CfmlValue::strukt(out));
            // Expose `err` too, so `System.err.println(...)` works (ColdBox's
            // ConsoleAppender writes error-level output to stderr).
            let mut err = ValueMap::default();
            err.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.lang.system.err".to_string()),
            );
            err.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert("err".to_string(), CfmlValue::strukt(err));
            Ok(CfmlValue::strukt(shim))
        }
        "currenttimemillis" => {
            Ok(CfmlValue::Double(cfml_common::clock::now_unix_millis() as f64))
        }
        "nanotime" => {
            Ok(CfmlValue::Double(cfml_common::clock::now_unix_nanos() as f64))
        }
        "identityhashcode" => {
            // java.lang.System.identityHashCode(obj) — a stable per-object
            // identity hash: same reference -> same value, distinct
            // (reference-typed) objects -> distinct values. Used by CacheBox's
            // CacheFactory (factoryId) and TestBox's assertSame/assertNotSame.
            // Reference types (Struct — incl. live CFC instances — Array, Query,
            // NativeObject, Function) carry an Arc backing pointer that is
            // exactly this identity. Value types have no Java-object identity,
            // so we fold a content hash; either way we never return null.
            let obj = args.first().cloned().unwrap_or(CfmlValue::Null);
            let raw: u64 = match &obj {
                CfmlValue::Struct(s) => s.backing_ptr() as u64,
                CfmlValue::Array(a) => a.backing_ptr() as u64,
                CfmlValue::Query(q) => q.backing_ptr() as u64,
                CfmlValue::NativeObject(n) => std::sync::Arc::as_ptr(n) as *const () as u64,
                CfmlValue::Function(f) => {
                    std::sync::Arc::as_ptr(f) as *const () as u64
                }
                // Flyweight component instance: the per-instance Arc backing IS
                // its object identity (matches the Instance's own `hashCode()`/
                // `equals()` in call_instance_method). Without this arm an Instance
                // fell through to the value-hash below and hashed its constant
                // "<Component>" string, so EVERY instance got the same identity —
                // TestBox's assertSame/assertNotSame (getIdentityHashCode) then saw
                // two distinct beans as one (FW/1 model transient-vs-singleton specs).
                #[cfg(feature = "component-instance")]
                CfmlValue::Instance(inst) => std::sync::Arc::as_ptr(inst) as *const () as u64,
                // Value types (and the cloned-by-value Component) have no
                // shared backing store, so hash their content for a stable,
                // non-null result.
                other => {
                    use std::hash::{Hash, Hasher};
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    other.as_string().hash(&mut h);
                    h.finish()
                }
            };
            // Fold to a positive 31-bit int (Java identity hashes are ints).
            let folded = (raw ^ (raw >> 32)) & 0x7fff_ffff;
            Ok(CfmlValue::Int(folded as i64))
        }
        "setproperty" => {
            // System.setProperty(key, value): store into the process-global map,
            // return the PREVIOUS value (or null if none) — never touch the
            // variable holding the receiver. The value persists process-wide and
            // is visible through any System reference (GitHub #249).
            // Member dispatch prepends the receiver shim; skip shim-struct args.
            let reals: Vec<&CfmlValue> = args
                .iter()
                .filter(|a| !matches!(a, CfmlValue::Struct(s) if s.contains_key("__java_shim")))
                .collect();
            let key = reals.first().map(|v| v.as_string()).unwrap_or_default();
            let value = reals.get(1).map(|v| v.as_string()).unwrap_or_default();
            if key.is_empty() {
                return Ok(CfmlValue::Null);
            }
            let prev = system_property_store().lock().unwrap().insert(key, value);
            match prev {
                Some(p) => Ok(CfmlValue::string(p)),
                None => Ok(CfmlValue::Null),
            }
        }
        "clearproperty" => {
            let reals: Vec<&CfmlValue> = args
                .iter()
                .filter(|a| !matches!(a, CfmlValue::Struct(s) if s.contains_key("__java_shim")))
                .collect();
            let key = reals.first().map(|v| v.as_string()).unwrap_or_default();
            let prev = system_property_store().lock().unwrap().remove(&key);
            match prev {
                Some(p) => Ok(CfmlValue::string(p)),
                None => Ok(CfmlValue::Null),
            }
        }
        "getproperty" => {
            // Some callers pass the key as the first "real" arg, but member
            // dispatch prepends the object — skip leading shim structs.
            let reals: Vec<&CfmlValue> = args
                .iter()
                .filter(|a| !matches!(a, CfmlValue::Struct(s) if s.contains_key("__java_shim")))
                .collect();
            let key = reals.first().map(|v| v.as_string()).unwrap_or_default();
            match system_property(&key) {
                Some(v) => Ok(CfmlValue::string(v)),
                // Unset key: the JVM returns null (isNull() true), NOT "" — a
                // "" flipped portable isNull() save/restore guards (GitHub #249).
                // A `getProperty(key, default)` 2-arg form returns the default.
                None => Ok(reals
                    .get(1)
                    .map(|v| CfmlValue::string(v.as_string()))
                    .unwrap_or(CfmlValue::Null)),
            }
        }
        // java.lang.System.lineSeparator() — the same value as the
        // `line.separator` property. Surfaced the moment unhandled shim methods
        // stopped returning a silent null (GH #412).
        "lineseparator" => Ok(CfmlValue::string(
            system_property("line.separator").unwrap_or_else(|| "\n".to_string()),
        )),
        "getproperties" => {
            // `System.getProperties()` returns a `java.util.Properties`, which
            // IS a Map — so this must be a java.util map shim, not a plain
            // struct, or member calls on the result (`.getProperty(k)`,
            // `.containsKey`, `.keySet`) would not dispatch. Exactly the same
            // reasoning as the no-arg `getenv()` below.
            //
            // Without this arm the method fell to `shim_unhandled`, and the
            // resulting fall-through dispatch produced a SILENT null: `var
            // osInfo = System.getProperties()` left `osInfo` undefined with
            // nothing thrown, and every later read of it failed far from the
            // cause with "Variable 'osInfo' is undefined" (GH #412). That is
            // what breaks CommandBox's `preside start`.
            let mut props = ValueMap::default();
            props.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.util.properties".to_string()),
            );
            props.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            for (k, v) in system_property_defaults() {
                props.insert(k, CfmlValue::string(v));
            }
            // Runtime `setProperty` values win over the defaults, and add keys
            // the engine has no default for.
            for (k, v) in system_property_store().lock().unwrap().iter() {
                props.insert(k.clone(), CfmlValue::string(v.clone()));
            }
            Ok(CfmlValue::strukt(props))
        }
        "getenv" => {
            // Single-arg form returns the value for that key. No-arg form returns
            // a Map (real Java: `Map<String,String>`), so it MUST be a java.util
            // map shim — not a plain struct — or member calls on the result like
            // `System.getenv().get("X")` (Preside's `_getEnvironmentVariable`) and
            // `.containsKey`/`.keySet` would not dispatch and silently return null.
            let key = args.iter().find_map(|a| match a {
                CfmlValue::String(s) => Some(s.clone()),
                _ => None,
            });
            match key {
                // Unset env var → null (JVM parity), not "" — matching getProperty.
                Some(k) => match std::env::var(k.as_str()) {
                    Ok(v) => Ok(CfmlValue::string(v)),
                    Err(_) => Ok(CfmlValue::Null),
                },
                None => {
                    let mut env = ValueMap::default();
                    env.insert(
                        "__java_class".to_string(),
                        CfmlValue::string("java.util.linkedhashmap".to_string()),
                    );
                    env.insert("__java_shim".to_string(), CfmlValue::Bool(true));
                    for (k, v) in std::env::vars() {
                        env.insert(k, CfmlValue::string(v));
                    }
                    Ok(CfmlValue::strukt(env))
                }
            }
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

pub fn handle_java_stringbuilder(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    match method {
        "init" => {
            let init = args.first().map(|a| a.as_string()).unwrap_or_default();
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.lang.stringbuilder".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert("__buffer".to_string(), CfmlValue::string(init));
            Ok(CfmlValue::strukt(shim))
        }
        "append" => {
            if let CfmlValue::Struct(ref shim) = object {
                // Mutate the buffer IN PLACE through the shared handle and return
                // the same builder (Java's `append` returns `this`). A snapshot +
                // new-struct return only survived reassignment writeback
                // (`sb = sb.append(x)`); when the builder was passed into a
                // function (`fn(sb){ sb.append(x); }`, e.g. MockBox's
                // generateMethodsFromMD) the caller's instance never saw the
                // append, so generated stubs came out empty.
                //
                // The buffer is taken OUT of the struct and appended to as an
                // owned `String`: when nothing else holds it (the usual case)
                // `try_unwrap` hands the allocation over, so an append is
                // amortised O(appended) like Java's, not a copy of the whole
                // buffer every call (GH #461). A `toString()` result still
                // sharing it costs one copy, then appends are cheap again.
                let mut buf = match shim.insert("__buffer", CfmlValue::Null) {
                    Some(CfmlValue::String(arc)) => {
                        arc.into_string()
                    }
                    Some(CfmlValue::Null) | None => String::new(),
                    Some(other) => other.as_string(),
                };
                match args.first() {
                    Some(CfmlValue::String(a)) => cfml_common::utf16::push_joined(&mut buf, a),
                    Some(a) => cfml_common::utf16::push_joined(&mut buf, &a.as_string()),
                    None => {}
                }
                shim.insert("__buffer", CfmlValue::string(buf));
                Ok(object.clone())
            } else {
                Ok(CfmlValue::Null)
            }
        }
        "tostring" => {
            if let CfmlValue::Struct(ref shim) = object {
                Ok(shim
                    .get("__buffer")
                    .unwrap_or(CfmlValue::string(String::new())))
            } else {
                Ok(CfmlValue::string(String::new()))
            }
        }
        "length" => {
            if let CfmlValue::Struct(ref shim) = object {
                let b = shim
                    .get("__buffer")
                    .map(|x| x.as_string())
                    .unwrap_or_default();
                Ok(CfmlValue::Int(cfml_common::utf16::unit_len(&b) as i64))
            } else {
                Ok(CfmlValue::Int(0))
            }
        }
        "clear" => {
            if let CfmlValue::Struct(ref shim) = object {
                // Mutate in place + return the builder (see `append`).
                shim.insert("__buffer".to_string(), CfmlValue::string(String::new()));
                Ok(object.clone())
            } else {
                Ok(CfmlValue::Null)
            }
        }
        // The mutators below used to fall through to the terminal arm, so the
        // buffer was left SILENTLY INTACT: `sb.insert(0,"hello ")` followed by
        // `sb.toString()` returned the original string with no error. All of
        // them mutate in place and return the builder, matching `append`.
        //
        // Indices are UTF-16 code units, as in Java.
        "insert" | "delete" | "deletecharat" | "setlength" | "replace" | "reverse" => {
            let shim = match object {
                CfmlValue::Struct(s) => s,
                _ => return Ok(CfmlValue::Null),
            };
            let text = shim.get("__buffer").map(|b| b.as_string()).unwrap_or_default();
            let chars = cfml_common::utf16::to_units(&text);
            let string = cfml_common::utf16::from_units;
            let len = chars.len() as i64;
            let idx = |i: usize| -> i64 {
                args.get(i).map(|a| a.as_string().parse::<i64>().unwrap_or(0)).unwrap_or(0)
            };
            let oob = |what: &str, i: i64| {
                CfmlError::new(
                    format!("StringBuilder.{}: index {} out of range 0..{}", what, i, len),
                    CfmlErrorType::Custom("java.lang.StringIndexOutOfBoundsException".to_string()),
                )
            };

            let updated: String = match method {
                "insert" => {
                    let at = idx(0);
                    if at < 0 || at > len {
                        return Err(oob("insert", at));
                    }
                    let ins = args.get(1).map(|a| a.as_string()).unwrap_or_default();
                    let (a, b) = chars.split_at(at as usize);
                    cfml_common::utf16::join(&[string(a), ins, string(b)], "")
                }
                "delete" => {
                    // Java clamps `end` to length rather than throwing.
                    let start = idx(0);
                    let end = idx(1).min(len);
                    if start < 0 || start > len || end < start {
                        return Err(oob("delete", start));
                    }
                    string(&[&chars[..start as usize], &chars[end as usize..]].concat())
                }
                "deletecharat" => {
                    let at = idx(0);
                    if at < 0 || at >= len {
                        return Err(oob("deleteCharAt", at));
                    }
                    let at = at as usize;
                    string(&[&chars[..at], &chars[at + 1..]].concat())
                }
                "setlength" => {
                    let n = idx(0);
                    if n < 0 {
                        return Err(oob("setLength", n));
                    }
                    if n <= len {
                        string(&chars[..n as usize])
                    } else {
                        cfml_common::container_size::check_string_bytes_per_call(
                            "StringBuilder.setLength",
                            "newLength",
                            1,
                            (n - len) as u64,
                        )?;
                        // Java pads with NUL to the requested length.
                        text + &"\0".repeat((n - len) as usize)
                    }
                }
                "replace" => {
                    let start = idx(0);
                    let end = idx(1).min(len);
                    if start < 0 || start > len || end < start {
                        return Err(oob("replace", start));
                    }
                    let rep = args.get(2).map(|a| a.as_string()).unwrap_or_default();
                    cfml_common::utf16::join(&[string(&chars[..start as usize]), rep, string(&chars[end as usize..])], "")
                }
                // "reverse": Java keeps a surrogate pair in order.
                _ => text.chars().rev().collect(),
            };

            shim.insert("__buffer".to_string(), CfmlValue::string(updated));
            Ok(object.clone())
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

/// Render a raw byte slice as a CFML Array of SIGNED-byte ints (-128..127) — the
/// same "native byte[]" shape `String.getBytes()` returns (GH #271). Callers
/// (`base32Encode`'s `bytes[i]` loop, `arrayLen`, `mac.doFinal`) index it 1-based
/// and re-normalise negatives with `if (b < 0) b += 256`, so signed matches Lucee.
fn bytes_to_signed_array(bytes: &[u8]) -> CfmlValue {
    CfmlValue::array(
        bytes
            .iter()
            .map(|b| CfmlValue::Int(*b as i8 as i64))
            .collect(),
    )
}

// ---- java.nio.ByteBuffer ----
//
// Preside's GoogleAuthenticator (TOTP/2FA) uses a ByteBuffer purely as a
// fixed-size, zero-padded byte accumulator: `allocate(n)` reserves a zero-filled
// backing array, `putLong`/`put` write big-endian bytes at the running position,
// and `array()` hands back the WHOLE backing array (written bytes + trailing
// zeros). That zero-fill is exactly what `base32Encode`'s padding branch relies
// on. No JVM needed — a `Binary` backing buffer + a position cursor.
//
// State: `__buffer` (Binary, the backing array) + `__position` (Int cursor).
/// `java.util.StringTokenizer` — the pre-`split()` tokenizer, still reached for by
/// code that wants "give me the next token, and tell me how many are left"
/// semantics rather than an array.
///
/// Preside's `EmailStyleInliner` walks CSS with it: `new StringTokenizer( rules,
/// "{}" )` then `while( countTokens() > 1 ) { selector = nextToken(); style =
/// nextToken(); }`. That loop depends on `countTokens()` meaning *remaining*, not
/// total, and on `nextToken()` advancing the receiver in place.
///
/// Java's default delimiter set is `" \t\n\r\f"`, empty tokens are never
/// returned (runs of delimiters collapse), and `returnDelims=true` additionally
/// yields each delimiter as its own one-character token.
/// `java.util.Properties` — a `Map<String,String>` with `getProperty`/`setProperty`
/// on top. Callers build one to configure something else: a JavaMail `Session`, a
/// JDBC driver, a resource bundle.
///
/// Entries live as ordinary keys on the shim struct (the same convention the
/// LinkedHashMap/TreeMap shims use), so a consumer can also just read them as
/// struct members. `__`-prefixed keys are the shim's own bookkeeping and never
/// appear in `size()`, `keys()` or `stringPropertyNames()`.
///
/// Property values are strings in Java; `put()` accepts anything and stringifies,
/// which is what a CFML caller passing a number or a boolean means.
pub fn handle_java_properties(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    let user_keys = |obj: &CfmlValue| -> Vec<String> {
        match obj {
            CfmlValue::Struct(s) => s
                .iter()
                .map(|(k, _)| k.as_str().to_string())
                .filter(|k| !k.starts_with("__"))
                .collect(),
            _ => Vec::new(),
        }
    };

    match method {
        "init" => Ok(CfmlValue::strukt(java_shim_map("java.util.properties"))),
        "put" | "setproperty" => {
            let key = args.first().map(|v| v.as_string()).unwrap_or_default();
            let value = args.get(1).map(|v| v.as_string()).unwrap_or_default();
            let previous = match object {
                CfmlValue::Struct(s) => {
                    let prev = s.get_ci(&key);
                    s.insert(key, CfmlValue::string(value));
                    prev
                }
                _ => None,
            };
            // Java returns the displaced value (null if there was none).
            Ok(previous.unwrap_or(CfmlValue::Null))
        }
        // getProperty(key) and getProperty(key, default).
        "get" | "getproperty" => {
            let key = args.first().map(|v| v.as_string()).unwrap_or_default();
            if key.starts_with("__") {
                return Ok(CfmlValue::Null);
            }
            let found = match object {
                CfmlValue::Struct(s) => s.get_ci(&key),
                _ => None,
            };
            Ok(match found {
                Some(v) => v,
                None => args.get(1).cloned().unwrap_or(CfmlValue::Null),
            })
        }
        "containskey" | "containsproperty" | "haskey" => {
            let key = args.first().map(|v| v.as_string()).unwrap_or_default();
            Ok(CfmlValue::Bool(
                !key.starts_with("__")
                    && matches!(object, CfmlValue::Struct(s) if s.get_ci(&key).is_some()),
            ))
        }
        "remove" => {
            let key = args.first().map(|v| v.as_string()).unwrap_or_default();
            if key.starts_with("__") {
                return Ok(CfmlValue::Null);
            }
            Ok(match object {
                CfmlValue::Struct(s) => {
                    let prev = s.get_ci(&key);
                    s.remove_ci(&key);
                    prev.unwrap_or(CfmlValue::Null)
                }
                _ => CfmlValue::Null,
            })
        }
        "size" => Ok(CfmlValue::Int(user_keys(object).len() as i64)),
        "isempty" => Ok(CfmlValue::Bool(user_keys(object).is_empty())),
        "keyset" | "keys" | "stringpropertynames" | "propertynames" => Ok(CfmlValue::array(
            user_keys(object).into_iter().map(CfmlValue::string).collect(),
        )),
        "clear" => {
            if let CfmlValue::Struct(s) = object {
                for k in user_keys(object) {
                    s.remove_ci(&k);
                }
            }
            Ok(CfmlValue::Null)
        }
        "putall" => {
            if let (CfmlValue::Struct(dest), Some(CfmlValue::Struct(src))) =
                (object, args.first())
            {
                for (k, v) in src.iter() {
                    if !k.as_str().starts_with("__") {
                        dest.insert(k.as_str().to_string(), CfmlValue::string(v.as_string()));
                    }
                }
            }
            Ok(CfmlValue::Null)
        }
        // load()/store() read and write the java .properties file format. There
        // is no JVM stream to hand them, and inventing a partial parser here
        // would answer wrongly for escapes and continuations — refuse instead.
        "load" | "store" | "loadfromxml" | "storetoxml" => Err(CfmlError::new(
            format!(
                "java.util.Properties.{}() is not supported by RustCFML's shim — use \
                 getProfileString()/setProfileString() or fileRead() to load a properties file",
                method
            ),
            CfmlErrorType::Custom("java.lang.UnsupportedOperationException".to_string()),
        )),
        other => Err(CfmlError::new(
            format!(
                "java.util.Properties.{}() is not supported by RustCFML's shim",
                other
            ),
            CfmlErrorType::Custom("java.lang.UnsupportedOperationException".to_string()),
        )),
    }
}

pub fn handle_java_stringtokenizer(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    fn tokenize(text: &str, delims: &str, return_delims: bool) -> Vec<String> {
        let set: Vec<char> = delims.chars().collect();
        let mut out = Vec::new();
        let mut cur = String::new();
        for c in text.chars() {
            if set.contains(&c) {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                if return_delims {
                    out.push(c.to_string());
                }
            } else {
                cur.push(c);
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
        out
    }

    let remaining = |obj: &CfmlValue| -> (Vec<CfmlValue>, usize) {
        let items = match obj {
            CfmlValue::Struct(s) => match s.get("__tokens") {
                Some(CfmlValue::Array(a)) => a.snapshot(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        let pos = match obj {
            CfmlValue::Struct(s) => match s.get("__pos") {
                Some(CfmlValue::Int(n)) => n.max(0) as usize,
                _ => 0,
            },
            _ => 0,
        };
        (items, pos)
    };

    match method {
        "init" => {
            let text = args.first().map(|v| v.as_string()).unwrap_or_default();
            let delims = match args.get(1) {
                Some(CfmlValue::Null) | None => " \t\n\r\u{0c}".to_string(),
                Some(v) => v.as_string(),
            };
            let return_delims = matches!(args.get(2), Some(CfmlValue::Bool(true)));
            let mut shim = java_shim_map("java.util.stringtokenizer");
            shim.insert(
                "__tokens".to_string(),
                CfmlValue::array(
                    tokenize(&text, &delims, return_delims)
                        .into_iter()
                        .map(CfmlValue::string)
                        .collect(),
                ),
            );
            shim.insert("__pos".to_string(), CfmlValue::Int(0));
            Ok(CfmlValue::strukt(shim))
        }
        // Remaining, not total — the whole point of the countTokens() loop.
        "counttokens" => {
            let (items, pos) = remaining(object);
            Ok(CfmlValue::Int(items.len().saturating_sub(pos) as i64))
        }
        "hasmoretokens" | "hasmoreelements" => {
            let (items, pos) = remaining(object);
            Ok(CfmlValue::Bool(pos < items.len()))
        }
        "nexttoken" | "nextelement" => {
            let (items, pos) = remaining(object);
            if pos >= items.len() {
                return Err(CfmlError::new(
                    "java.util.NoSuchElementException: StringTokenizer is exhausted".to_string(),
                    CfmlErrorType::Custom("java.util.NoSuchElementException".to_string()),
                ));
            }
            if let CfmlValue::Struct(s) = object {
                s.insert("__pos".to_string(), CfmlValue::Int(pos as i64 + 1));
            }
            Ok(items[pos].clone())
        }
        other => Err(CfmlError::new(
            format!(
                "java.util.StringTokenizer.{}() is not supported by RustCFML's shim",
                other
            ),
            CfmlErrorType::Custom("java.lang.UnsupportedOperationException".to_string()),
        )),
    }
}

pub fn handle_java_bytebuffer(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    // Build a fresh buffer struct wrapping `backing`, cursor at 0.
    let make = |backing: Vec<u8>| -> CfmlValue {
        let mut shim = java_shim_map("java.nio.bytebuffer");
        shim.insert("__buffer".to_string(), CfmlValue::binary(backing));
        shim.insert("__position".to_string(), CfmlValue::Int(0));
        CfmlValue::strukt(shim)
    };
    // Read current backing bytes + position off the receiver.
    let state = |obj: &CfmlValue| -> Option<(Vec<u8>, usize)> {
        if let CfmlValue::Struct(s) = obj {
            let buf = match s.get("__buffer") {
                Some(CfmlValue::Binary(b)) => (*b).clone(),
                _ => Vec::new(),
            };
            let pos = match s.get("__position") {
                Some(CfmlValue::Int(n)) => n.max(0) as usize,
                _ => 0,
            };
            Some((buf, pos))
        } else {
            None
        }
    };
    // Commit mutated backing + position back into the shared handle (in place, so
    // a buffer passed into a function still sees the write — cf. StringBuilder).
    let commit = |obj: &CfmlValue, buf: Vec<u8>, pos: usize| {
        if let CfmlValue::Struct(s) = obj {
            s.insert("__buffer".to_string(), CfmlValue::binary(buf));
            s.insert("__position".to_string(), CfmlValue::Int(pos as i64));
        }
    };

    match method {
        // Static factories (called on the class holder from createObject).
        "allocate" | "allocatedirect" => {
            let cap = args.first().map(|a| to_i64(a).max(0)).unwrap_or(0) as usize;
            Ok(make(vec![0u8; cap]))
        }
        "wrap" => {
            let bytes = args.first().map(java_byte_array).unwrap_or_default();
            Ok(make(bytes))
        }
        // Writers — advance the cursor, return `this` (Java ByteBuffer is fluent).
        "putlong" | "putint" | "putshort" | "putchar" | "putdouble" | "putfloat" => {
            let (mut buf, mut pos) = match state(object) {
                Some(v) => v,
                None => return Ok(CfmlValue::Null),
            };
            let v = args.first().map(to_i64).unwrap_or(0);
            let be: Vec<u8> = match method {
                "putlong" | "putdouble" => v.to_be_bytes().to_vec(),
                "putint" | "putfloat" => (v as i32).to_be_bytes().to_vec(),
                _ => (v as i16).to_be_bytes().to_vec(), // putShort / putChar (2 bytes)
            };
            for b in be {
                if pos < buf.len() {
                    buf[pos] = b;
                } else {
                    buf.push(b);
                }
                pos += 1;
            }
            commit(object, buf, pos);
            Ok(object.clone())
        }
        "put" => {
            let (mut buf, mut pos) = match state(object) {
                Some(v) => v,
                None => return Ok(CfmlValue::Null),
            };
            // put(byte[], offset, length) | put(byte[]) | put(byte)
            let write_slice = |buf: &mut Vec<u8>, pos: &mut usize, src: &[u8]| {
                for &b in src {
                    if *pos < buf.len() {
                        buf[*pos] = b;
                    } else {
                        buf.push(b);
                    }
                    *pos += 1;
                }
            };
            match args.len() {
                3 => {
                    let src = java_byte_array(&args[0]);
                    let off = to_i64(&args[1]).max(0) as usize;
                    let len = to_i64(&args[2]).max(0) as usize;
                    let end = (off + len).min(src.len());
                    if off <= end {
                        write_slice(&mut buf, &mut pos, &src[off..end]);
                    }
                }
                1 => match &args[0] {
                    // A lone int is put(byte); anything array-ish is put(byte[]).
                    CfmlValue::Int(n) => write_slice(&mut buf, &mut pos, &[(*n & 0xFF) as u8]),
                    CfmlValue::Double(d) => {
                        write_slice(&mut buf, &mut pos, &[(*d as i64 & 0xFF) as u8])
                    }
                    other => {
                        let src = java_byte_array(other);
                        write_slice(&mut buf, &mut pos, &src);
                    }
                },
                _ => {}
            }
            commit(object, buf, pos);
            Ok(object.clone())
        }
        // The whole backing array, including unwritten zero padding.
        "array" => {
            let (buf, _) = state(object).unwrap_or_default();
            Ok(bytes_to_signed_array(&buf))
        }
        "capacity" | "limit" => {
            let (buf, _) = state(object).unwrap_or_default();
            Ok(CfmlValue::Int(buf.len() as i64))
        }
        "remaining" => {
            let (buf, pos) = state(object).unwrap_or_default();
            Ok(CfmlValue::Int((buf.len().saturating_sub(pos)) as i64))
        }
        "position" => {
            let (buf, pos) = state(object).unwrap_or_default();
            if let Some(a) = args.first() {
                let new = to_i64(a).max(0) as usize;
                commit(object, buf, new);
                Ok(object.clone())
            } else {
                Ok(CfmlValue::Int(pos as i64))
            }
        }
        // flip/rewind/clear all reset the cursor to 0 for our purposes (we don't
        // track a separate limit — capacity() already reports the full backing).
        "flip" | "rewind" | "clear" | "reset" | "mark" => {
            let (buf, _) = state(object).unwrap_or_default();
            commit(object, buf, 0);
            Ok(object.clone())
        }
        "get" => {
            let (buf, mut pos) = match state(object) {
                Some(v) => v,
                None => return Ok(CfmlValue::Null),
            };
            let b = buf.get(pos).copied().unwrap_or(0);
            pos += 1;
            commit(object, buf, pos);
            Ok(CfmlValue::Int(b as i8 as i64))
        }
        "getlong" | "getint" | "getshort" => {
            let (buf, mut pos) = match state(object) {
                Some(v) => v,
                None => return Ok(CfmlValue::Null),
            };
            let n = match method {
                "getlong" => 8,
                "getint" => 4,
                _ => 2,
            };
            let mut acc: i64 = 0;
            for _ in 0..n {
                acc = (acc << 8) | buf.get(pos).copied().unwrap_or(0) as i64;
                pos += 1;
            }
            commit(object, buf, pos);
            Ok(CfmlValue::Int(acc))
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

// ---- java.io.ByteArrayOutputStream ----
//
// A growable byte sink. Preside's GoogleAuthenticator `base32Decode` writes one
// byte at a time via `write(int)` (low 8 bits) then reads the result back with
// `toByteArray()`; cfflow's PlantUmlDiagramService uses the same. Pure data —
// a `Binary` accumulator. State: `__buffer` (Binary).
pub fn handle_java_bytearrayoutputstream(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    let buf_of = |obj: &CfmlValue| -> Vec<u8> {
        if let CfmlValue::Struct(s) = obj {
            if let Some(CfmlValue::Binary(b)) = s.get("__buffer") {
                return (*b).clone();
            }
        }
        Vec::new()
    };
    let commit = |obj: &CfmlValue, buf: Vec<u8>| {
        if let CfmlValue::Struct(s) = obj {
            s.insert("__buffer".to_string(), CfmlValue::binary(buf));
        }
    };
    match method {
        "init" => {
            let mut shim = java_shim_map("java.io.bytearrayoutputstream");
            shim.insert("__buffer".to_string(), CfmlValue::binary(Vec::new()));
            Ok(CfmlValue::strukt(shim))
        }
        // write(int) writes the low 8 bits; write(byte[]) / write(byte[],off,len)
        // append a range. All are void — the null return is authoritative (see
        // the BAOS entries in call_member_function_impl's map_getter_owns_null).
        "write" => {
            let mut buf = buf_of(object);
            match args.len() {
                3 => {
                    let src = java_byte_array(&args[0]);
                    let off = to_i64(&args[1]).max(0) as usize;
                    let len = to_i64(&args[2]).max(0) as usize;
                    let end = (off + len).min(src.len());
                    if off <= end {
                        buf.extend_from_slice(&src[off..end]);
                    }
                }
                _ => match args.first() {
                    Some(CfmlValue::Int(n)) => buf.push((*n & 0xFF) as u8),
                    Some(CfmlValue::Double(d)) => buf.push((*d as i64 & 0xFF) as u8),
                    Some(other) => buf.extend_from_slice(&java_byte_array(other)),
                    None => {}
                },
            }
            commit(object, buf);
            Ok(CfmlValue::Null)
        }
        "writebytes" => {
            let mut buf = buf_of(object);
            if let Some(a) = args.first() {
                buf.extend_from_slice(&java_byte_array(a));
            }
            commit(object, buf);
            Ok(CfmlValue::Null)
        }
        "tobytearray" => Ok(bytes_to_signed_array(&buf_of(object))),
        "tostring" => {
            let buf = buf_of(object);
            Ok(CfmlValue::string(
                String::from_utf8(buf.clone())
                    .unwrap_or_else(|_| String::from_utf8_lossy(&buf).to_string()),
            ))
        }
        "size" => Ok(CfmlValue::Int(buf_of(object).len() as i64)),
        "reset" => {
            commit(object, Vec::new());
            Ok(CfmlValue::Null)
        }
        // flush/close/writeto are no-ops on an in-memory stream (void).
        "flush" | "close" | "writeto" => Ok(CfmlValue::Null),
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

// ---- TreeMap ----
pub fn handle_java_treemap(method: &str, args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    match method {
        "init" => {
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.util.treemap".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            if let Some(CfmlValue::Struct(init)) = args.first() {
                for (k, v) in init.iter() {
                    shim.insert(k.clone(), v.clone());
                }
            }
            Ok(CfmlValue::strukt(shim))
        }
        "put" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some((k, v)) = args.get(0).zip(args.get(1)) {
                    let mut ns = shim.snapshot();
                    ns.insert(k.as_string(), v.clone());
                    Ok(CfmlValue::strukt(ns))
                } else {
                    Ok(object.clone())
                }
            } else {
                Ok(CfmlValue::Null)
            }
        }
        "keyset" | "keys" => {
            if let CfmlValue::Struct(ref shim) = object {
                let mut ks: Vec<String> = shim
                    .iter()
                    .filter(|(k, _)| !k.starts_with("__"))
                    .map(|(k, _)| k.clone())
                    .map(|k| k.as_str().to_string()).collect();
                ks.sort(); // TreeMap = sorted key order
                Ok(CfmlValue::array(
                    ks.into_iter().map(CfmlValue::string).collect(),
                ))
            } else {
                Ok(CfmlValue::array(Vec::new()))
            }
        }
        "get" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(key) = args.first() {
                    let k = key.as_string();
                    return Ok(shim.get(&k).unwrap_or(CfmlValue::Null));
                }
            }
            Ok(CfmlValue::Null)
        }
        "size" | "len" => {
            if let CfmlValue::Struct(ref shim) = object {
                Ok(CfmlValue::Int(
                    shim.iter().filter(|(k, _)| !k.starts_with("__")).count() as i64,
                ))
            } else {
                Ok(CfmlValue::Int(0))
            }
        }
        "containskey" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(key) = args.first() {
                    let k = key.as_string();
                    return Ok(CfmlValue::Bool(shim.contains_key(&k)));
                }
            }
            Ok(CfmlValue::Bool(false))
        }
        "isempty" => {
            if let CfmlValue::Struct(ref shim) = object {
                Ok(CfmlValue::Bool(
                    shim.iter().all(|(k, _)| k.starts_with("__")),
                ))
            } else {
                Ok(CfmlValue::Bool(true))
            }
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

pub fn handle_java_linkedhashmap(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    match method {
        "init" => {
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.util.linkedhashmap".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            Ok(CfmlValue::strukt(shim))
        }
        "keyset" | "keys" => {
            if let CfmlValue::Struct(ref shim) = object {
                let ks: Vec<CfmlValue> = shim
                    .iter()
                    .filter(|(k, _)| !k.starts_with("__"))
                    .map(|(k, _)| CfmlValue::string(k.clone()))
                    .collect();
                Ok(CfmlValue::array(ks))
            } else {
                Ok(CfmlValue::array(Vec::new()))
            }
        }
        "get" => {
            // Keys are stored by their string form, so a number/boolean key
            // (`groupingBy`/`partitioningBy` results) is looked up by it too.
            if let CfmlValue::Struct(ref shim) = object {
                match args.first() {
                    Some(k) if !matches!(k, CfmlValue::Null) => {
                        Ok(shim.get(k.as_string().as_str()).unwrap_or(CfmlValue::Null))
                    }
                    _ => Ok(CfmlValue::Null),
                }
            } else {
                Ok(CfmlValue::Null)
            }
        }
        "size" | "len" => {
            if let CfmlValue::Struct(ref shim) = object {
                Ok(CfmlValue::Int(
                    shim.iter().filter(|(k, _)| !k.starts_with("__")).count() as i64,
                ))
            } else {
                Ok(CfmlValue::Int(0))
            }
        }
        "containskey" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(k) = args.first().filter(|k| !matches!(k, CfmlValue::Null)) {
                    Ok(CfmlValue::Bool(shim.contains_key(k.as_string().as_str())))
                } else {
                    Ok(CfmlValue::Bool(false))
                }
            } else {
                Ok(CfmlValue::Bool(false))
            }
        }
        "put" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some((k, v)) = args.get(0).zip(args.get(1)) {
                    let mut ns = shim.snapshot();
                    ns.insert(k.as_string(), v.clone());
                    Ok(CfmlValue::strukt(ns))
                } else {
                    Ok(object.clone())
                }
            } else {
                Ok(CfmlValue::Null)
            }
        }
        "isempty" => {
            if let CfmlValue::Struct(ref shim) = object {
                Ok(CfmlValue::Bool(
                    shim.iter().all(|(k, _)| k.starts_with("__")),
                ))
            } else {
                Ok(CfmlValue::Bool(true))
            }
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

pub fn handle_java_concurrentlinkedqueue(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    match method {
        "init" => {
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.util.concurrent.concurrentlinkedqueue".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert("__queue".to_string(), CfmlValue::array(Vec::new()));
            // `new LinkedBlockingQueue( capacity )` — the bound the owning
            // ThreadPoolExecutor enforces. It arrives HERE, at .init(), not at
            // createObject(), so reading it off the createObject args finds
            // nothing and every pool silently becomes unbounded.
            if let Some(c) = args
                .first()
                .and_then(|v| v.as_string().trim().parse::<i64>().ok())
                .filter(|c| *c > 0)
            {
                shim.insert("__queue_capacity".to_string(), CfmlValue::Int(c));
            }
            Ok(CfmlValue::strukt(shim))
        }
        "add" | "offer" => {
            // Append IN PLACE through the shared shim (real Java queues are
            // reference types: `variables.q.add(x)` and a `q` passed into a
            // function must both see it). Java's add/offer return boolean true.
            //
            // The push MUST mutate the existing backing array under its own write
            // lock rather than snapshot-copy-then-replace: a ConcurrentLinkedQueue
            // is expected to be thread-safe, and the old read-copy-replace lost
            // concurrent adds (10 threads × 5 items surfaced ~48/50 — GH #234).
            // A single with_write per add serialises appends on the shared Arc, so
            // no update is lost.
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(item) = args.first() {
                    match shim.get("__queue") {
                        Some(CfmlValue::Array(a)) => {
                            a.with_write(|v| v.push(item.clone()));
                        }
                        _ => {
                            shim.insert(
                                "__queue".to_string(),
                                CfmlValue::array(vec![item.clone()]),
                            );
                        }
                    }
                }
                Ok(CfmlValue::Bool(true))
            } else {
                Ok(CfmlValue::Null)
            }
        }
        "poll" | "remove" => {
            // Remove and RETURN the head element, mutating the queue in place.
            // (The old impl returned the queue struct and discarded the head.)
            if let CfmlValue::Struct(ref shim) = object {
                // Pop the head in place on the shared backing array (same
                // reasoning as add/offer — keep the Arc stable and the mutation
                // atomic under one write lock).
                if let Some(CfmlValue::Array(a)) = shim.get("__queue") {
                    return Ok(a.with_write(|v| {
                        if v.is_empty() {
                            CfmlValue::Null
                        } else {
                            v.remove(0)
                        }
                    }));
                }
                Ok(CfmlValue::Null)
            } else {
                Ok(CfmlValue::Null)
            }
        }
        // `contains` and `drainTo` returned null — falsy and empty respectively —
        // so a membership test silently said "no" and a drain silently moved
        // nothing while reporting success.
        "contains" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let (Some(CfmlValue::Array(a)), Some(needle)) =
                    (shim.get("__queue"), args.first())
                {
                    let want = needle.as_string();
                    return Ok(CfmlValue::Bool(
                        a.with_read(|v| v.iter().any(|x| x.as_string() == want)),
                    ));
                }
            }
            Ok(CfmlValue::Bool(false))
        }
        "drainto" => {
            // Move every element into the supplied collection, returning the
            // count moved (Java's contract). `maxElements` is honoured when given.
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::Array(src)) = shim.get("__queue") {
                    let limit = args
                        .get(1)
                        .map(|v| v.as_string().trim().parse::<usize>().unwrap_or(usize::MAX))
                        .unwrap_or(usize::MAX);
                    // The sink is a CFML array, or another queue shim.
                    let sink = match args.first() {
                        Some(CfmlValue::Array(a)) => Some(a.clone()),
                        Some(CfmlValue::Struct(s)) => match s.get("__queue") {
                            Some(CfmlValue::Array(a)) => Some(a),
                            _ => None,
                        },
                        _ => None,
                    };
                    let Some(sink) = sink else {
                        return Err(CfmlError::runtime(
                            "Queue.drainTo: target must be an array or another queue".to_string(),
                        ));
                    };
                    let moved = src.with_write(|v| {
                        let n = v.len().min(limit);
                        v.drain(..n).collect::<Vec<_>>()
                    });
                    let count = moved.len();
                    sink.with_write(|d| d.extend(moved));
                    return Ok(CfmlValue::Int(count as i64));
                }
            }
            Ok(CfmlValue::Int(0))
        }
        // `take()` blocks until an element is available. This shim backs both
        // ConcurrentLinkedQueue (which has no take() in Java at all) and the
        // blocking queues (where it must block), and it cannot tell them apart —
        // they share one `__java_class`. Returning null silently dropped the work
        // item the caller was waiting for; blocking here would risk the
        // never-terminating failure mode instead. Fail loudly and point at poll().
        "take" => Err(CfmlError::runtime(
            "Queue.take() is not supported: it blocks until an element is available, \
             which this shim cannot do. Use poll(), which returns null when empty."
                .to_string(),
        )),
        "iterator" => {
            // A weakly-consistent snapshot iterator (good enough for the queue's
            // documented use). Returns a java.util.iterator shim with hasNext/next.
            if let CfmlValue::Struct(ref shim) = object {
                let items = match shim.get("__queue") {
                    Some(CfmlValue::Array(a)) => a.snapshot(),
                    _ => Vec::new(),
                };
                let mut it = ValueMap::default();
                it.insert(
                    "__java_class".to_string(),
                    CfmlValue::string("java.util.iterator".to_string()),
                );
                it.insert("__java_shim".to_string(), CfmlValue::Bool(true));
                // Use the engine's existing iterator convention (__iter_items /
                // __iter_pos) so hasNext()/next() — handled in cfml-vm — work.
                it.insert("__iter_items".to_string(), CfmlValue::array(items));
                it.insert("__iter_pos".to_string(), CfmlValue::Int(0));
                Ok(CfmlValue::strukt(it))
            } else {
                Ok(CfmlValue::Null)
            }
        }
        "peek" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::Array(q)) = shim.get("__queue") {
                    if let Some(first) = q.first() {
                        return Ok(first);
                    }
                }
                Ok(CfmlValue::Null)
            } else {
                Ok(CfmlValue::Null)
            }
        }
        "size" | "len" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::Array(q)) = shim.get("__queue") {
                    Ok(CfmlValue::Int(q.len() as i64))
                } else {
                    Ok(CfmlValue::Int(0))
                }
            } else {
                Ok(CfmlValue::Int(0))
            }
        }
        "isempty" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::Array(q)) = shim.get("__queue") {
                    return Ok(CfmlValue::Bool(q.is_empty()));
                }
                Ok(CfmlValue::Bool(true))
            } else {
                Ok(CfmlValue::Bool(true))
            }
        }
        "clear" => {
            if let CfmlValue::Struct(ref shim) = object {
                shim.insert("__queue".to_string(), CfmlValue::array(Vec::new()));
            }
            Ok(CfmlValue::Null)
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

// ---- SoftReference / ReferenceQueue ----
// These are JVM garbage-collection primitives: a SoftReference holds its
// referent until the GC decides to clear it under memory pressure, enqueuing
// the cleared reference onto a ReferenceQueue. RustCFML has no JVM and no such
// GC pass, so we shim them as STRONG references that are never cleared:
// SoftReference.get() always returns the held referent and the ReferenceQueue
// stays empty (poll() == null). The practical effect is that CacheBox's default
// `ConcurrentSoftReferenceStore` constructs and runs unmodified, but loses only
// memory-pressure eviction — entries still expire via the reap policy /
// maxObjects, exactly like the non-soft `ConcurrentStore`. See issue #218.
pub fn handle_java_softreference(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    handle_java_reference("java.lang.ref.softreference", method, args, object)
}

// A WeakReference is the same kind of reference holder as a SoftReference,
// differing only in when the JVM's GC clears it. With no JVM/GC we shim both as
// strong references that are never cleared on our own, so they share one body.
// Preside's `_createWeakReference()` helpers (WebflowSpecLibrary /
// DatamanagerWorkflowSpecLibrary) construct → init(referent) → store → later
// get() the referent back.
pub fn handle_java_weakreference(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    handle_java_reference("java.lang.ref.weakreference", method, args, object)
}

fn handle_java_reference(
    class: &str,
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    match method {
        "init" => {
            // new SoftReference(referent[, queue]) — hold the referent strongly.
            // The optional ReferenceQueue arg is accepted and ignored (nothing is
            // ever enqueued without a GC clearing the reference).
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string(class.to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert(
                "__referent".to_string(),
                args.first().cloned().unwrap_or(CfmlValue::Null),
            );
            Ok(CfmlValue::strukt(shim))
        }
        "get" => {
            // The strongly-held referent (a soft ref is never cleared here).
            if let CfmlValue::Struct(ref shim) = object {
                return Ok(shim.get("__referent").unwrap_or(CfmlValue::Null));
            }
            Ok(CfmlValue::Null)
        }
        "clear" => {
            // Java's clear() drops the referent; mirror that so a subsequent
            // get() returns null.
            if let CfmlValue::Struct(ref shim) = object {
                shim.insert("__referent".to_string(), CfmlValue::Null);
            }
            Ok(CfmlValue::Null)
        }
        "isenqueued" => Ok(CfmlValue::Bool(false)),
        "enqueue" => Ok(CfmlValue::Bool(false)),
        "hashcode" => {
            // A stable, per-reference identity hash. CacheBox keys its
            // soft-ref-key map on "hc-#softRef.hashCode()#", so distinct
            // SoftReference instances must hash distinctly and stably. The shim
            // struct's Arc backing pointer is exactly that identity.
            if let CfmlValue::Struct(ref shim) = object {
                let raw = shim.backing_ptr() as u64;
                let folded = (raw ^ (raw >> 32)) & 0x7fff_ffff;
                return Ok(CfmlValue::Int(folded as i64));
            }
            Ok(CfmlValue::Int(0))
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

pub fn handle_java_referencequeue(
    method: &str,
    _args: Vec<CfmlValue>,
    _object: &CfmlValue,
) -> CfmlResult {
    match method {
        "init" => {
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.lang.ref.referencequeue".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            Ok(CfmlValue::strukt(shim))
        }
        // Nothing is ever enqueued (no GC clears the soft refs), so the queue is
        // permanently empty: poll() returns null, remove(timeout) returns null.
        "poll" | "remove" => Ok(CfmlValue::Null),
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

// ─────────────────────────────────────────────
// java.util.Optional — value container
//
// ColdBox's cbproxies `Optional.cfc` wraps a real `java.util.Optional`:
// `createObject("java","java.util.Optional")` at pseudo-constructor time, then
// `.empty()` / `.of(v)` to build instances and `isPresent()/get()/map()/…` to
// query them. With no JVM we back it with a struct holding `__present` + a
// single `__value`. The construction path (`createObject`) lands here; the
// instance methods — several of which must invoke a `createDynamicProxy`
// wrapping a CFML closure (map/filter/ifPresent) — are dispatched by the VM in
// `Vm::handle_java_optional_method` (lib.rs), which has the `self` needed to
// call the proxy. See `../coldbox-platform/system/async/cbproxies/models/Optional.cfc`.
// ─────────────────────────────────────────────

/// Build a `java.util.Optional` shim carrying its presence flag and value.
pub fn make_java_optional(present: bool, value: CfmlValue) -> CfmlValue {
    let mut m = java_shim_map("java.util.optional");
    m.insert("__present".to_string(), CfmlValue::Bool(present));
    m.insert("__value".to_string(), value);
    CfmlValue::strukt(m)
}

/// `createObject("java","java.util.Optional")` → an empty optional. The CFC
/// treats the class object and instances uniformly (it calls `.empty()`/`.of()`
/// on whatever `createObject` returned), so an empty optional doubles as the
/// factory. All instance methods are handled in the VM.
pub fn handle_java_optional(
    _method: &str,
    _args: Vec<CfmlValue>,
    _object: &CfmlValue,
) -> CfmlResult {
    Ok(make_java_optional(false, CfmlValue::Null))
}

// ---- .properties-file reader chain: FileInputStream / InputStreamReader /
//      PropertyResourceBundle / Enumeration ----
// Preside's i18n ResourceBundleService._propertiesFileToStruct() reads a Java
// `.properties` resource bundle with the classic three-class dance:
//   fis = FileInputStream(path)
//   fir = InputStreamReader(fis, "UTF-8")
//   prb = PropertyResourceBundle(fir)
//   keys = prb.getKeys(); while (keys.hasMoreElements()) prb.handleGetObject(keys.nextElement())
// There is no JVM, but this is pure data: read the file off disk and parse the
// `.properties` text into a struct. FileInputStream just carries the path,
// InputStreamReader carries path+charset, and PropertyResourceBundle does the
// actual read+parse and exposes the key enumeration.

pub fn handle_java_fileinputstream(
    method: &str,
    args: Vec<CfmlValue>,
    _object: &CfmlValue,
) -> CfmlResult {
    match method {
        "init" => {
            // new FileInputStream(path) — path may be a String or a java.io.File
            // shim (which stores its path under __file_path).
            let path = match args.first() {
                Some(CfmlValue::Struct(s)) => s
                    .get("__file_path")
                    .map(|v| v.as_string())
                    .unwrap_or_default(),
                Some(v) => v.as_string(),
                None => String::new(),
            };
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.io.fileinputstream".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert("__stream_path".to_string(), CfmlValue::string(path));
            Ok(CfmlValue::strukt(shim))
        }
        // close() is a no-op (no underlying OS handle is held open). Return an
        // empty string rather than Null so it isn't treated as "unhandled" and
        // re-dispatched against the caller.
        "close" => Ok(CfmlValue::string(String::new())),
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

/// `java.io.FileOutputStream` — append-oriented byte sink used to concatenate
/// files without reading the whole result into memory. Preside's chunked asset
/// uploader (`ChunkedUploadService.assembleTempFile`) builds the assembled file
/// this way: `new FileOutputStream(path)`, then one `write(FileReadBinary(chunk))`
/// per chunk, then `close()`.
///
/// Unlike the `ByteArrayOutputStream` shim, this cannot buffer in the shim struct
/// — the point is to stream to disk — so each call opens the file and appends.
/// `init` truncates (matching `new FileOutputStream(path)` with no append flag);
/// `new FileOutputStream(path, true)` preserves existing content.
pub fn handle_java_fileoutputstream(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    // The target path lives on the shim struct; `init` may receive a String or a
    // `java.io.File` shim (which stores its path under `__file_path`).
    fn path_of(object: &CfmlValue) -> String {
        match object {
            CfmlValue::Struct(s) => s
                .get("__stream_path")
                .map(|v| v.as_string())
                .unwrap_or_default(),
            _ => String::new(),
        }
    }

    match method {
        "init" => {
            let path = match args.first() {
                Some(CfmlValue::Struct(s)) => s
                    .get("__file_path")
                    .map(|v| v.as_string())
                    .unwrap_or_default(),
                Some(v) => v.as_string(),
                None => String::new(),
            };
            let append = matches!(args.get(1), Some(CfmlValue::Bool(true)));
            // `createObject("java", ...)` constructs the shim with NO arguments
            // and the script then calls `.init(path)` explicitly, so an empty
            // path here is the normal construction step, not an error — mirror
            // the FileInputStream shim and just carry the (empty) path. A write
            // with no path is what actually fails.
            if !path.is_empty() && !append {
                // Create/truncate now, so `new FileOutputStream(p)` has the same
                // observable effect as on the JVM even if nothing is written.
                if let Err(e) = std::fs::write(&path, b"") {
                    return Err(CfmlError::runtime(format!(
                        "java.io.FileOutputStream: cannot open '{path}' for writing: {e}"
                    )));
                }
            }
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.io.fileoutputstream".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert("__stream_path".to_string(), CfmlValue::string(path));
            Ok(CfmlValue::strukt(shim))
        }
        // write(int) writes the low 8 bits; write(byte[]) appends the array;
        // write(byte[], off, len) appends a range. All are void.
        "write" | "writebytes" => {
            let path = path_of(object);
            if path.is_empty() {
                return Err(CfmlError::runtime(
                    "java.io.FileOutputStream.write: stream has no path".to_string(),
                ));
            }
            let bytes: Vec<u8> = match args.len() {
                3 => {
                    let src = java_byte_array(&args[0]);
                    let off = to_i64(&args[1]).max(0) as usize;
                    let len = to_i64(&args[2]).max(0) as usize;
                    let end = (off + len).min(src.len());
                    if off <= end {
                        src[off..end].to_vec()
                    } else {
                        Vec::new()
                    }
                }
                _ => match args.first() {
                    Some(CfmlValue::Int(n)) => vec![(*n & 0xFF) as u8],
                    Some(CfmlValue::Double(d)) => vec![(*d as i64 & 0xFF) as u8],
                    Some(other) => java_byte_array(other),
                    None => Vec::new(),
                },
            };
            use std::io::Write as _;
            let opened = std::fs::OpenOptions::new().append(true).open(&path);
            match opened {
                Ok(mut f) => match f.write_all(&bytes) {
                    Ok(()) => Ok(CfmlValue::Null),
                    Err(e) => Err(CfmlError::runtime(format!(
                        "java.io.FileOutputStream.write: writing to '{path}' failed: {e}"
                    ))),
                },
                Err(e) => Err(CfmlError::runtime(format!(
                    "java.io.FileOutputStream.write: cannot open '{path}': {e}"
                ))),
            }
        }
        // Each write already flushed to the OS; nothing is held open. Return an
        // empty string rather than Null so it isn't treated as "unhandled" and
        // re-dispatched against the caller (same reasoning as FileInputStream).
        "flush" | "close" => Ok(CfmlValue::string(String::new())),
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

pub fn handle_java_inputstreamreader(
    method: &str,
    args: Vec<CfmlValue>,
    _object: &CfmlValue,
) -> CfmlResult {
    match method {
        "init" => {
            // new InputStreamReader(fis[, charset]) — carry the path forward off
            // the FileInputStream shim; record the charset for completeness.
            let path = match args.first() {
                Some(CfmlValue::Struct(s)) => s
                    .get("__stream_path")
                    .map(|v| v.as_string())
                    .unwrap_or_default(),
                _ => String::new(),
            };
            let charset = args
                .get(1)
                .map(|v| v.as_string())
                .unwrap_or_else(|| "UTF-8".to_string());
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.io.inputstreamreader".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert("__stream_path".to_string(), CfmlValue::string(path));
            shim.insert("__charset".to_string(), CfmlValue::string(charset));
            Ok(CfmlValue::strukt(shim))
        }
        "close" => Ok(CfmlValue::string(String::new())),
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

pub fn handle_java_bufferedreader(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    match method {
        "init" => {
            // new BufferedReader(reader) — the reader is an InputStreamReader shim
            // carrying the file path + charset. Read the whole file now, split into
            // lines, and expose a `readLine()` cursor (Mura's resourceBundle reads
            // `.properties` files this way). A bare no-arg construction returns an
            // empty reader.
            let (path, charset) = match args.first() {
                Some(CfmlValue::Struct(s)) => (
                    s.get("__stream_path").map(|v| v.as_string()).unwrap_or_default(),
                    s.get("__charset").map(|v| v.as_string()).unwrap_or_else(|| "UTF-8".to_string()),
                ),
                _ => (String::new(), "UTF-8".to_string()),
            };
            let mut lines: Vec<CfmlValue> = Vec::new();
            if !path.is_empty() {
                let content = match cfml_common::vfs::read_regular_file(&path) {
                    Ok(bytes) => decode_bytes(&bytes, &charset),
                    Err(e) => {
                        return Err(CfmlError::runtime(format!(
                            "BufferedReader: cannot read file [{}]: {}",
                            path, e
                        )))
                    }
                };
                // BufferedReader.readLine() splits on \n, \r, or \r\n and drops the
                // terminator. str::lines() matches this (and ignores a trailing
                // newline), which is the behavior resourceBundle depends on.
                for line in content.lines() {
                    lines.push(CfmlValue::string(line.to_string()));
                }
            }
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.io.bufferedreader".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert("__br_lines".to_string(), CfmlValue::array(lines));
            shim.insert("__br_pos".to_string(), CfmlValue::Int(0));
            Ok(CfmlValue::strukt(shim))
        }
        "readline" => {
            // Return the next line, advancing the in-place cursor (Arc-backed
            // shim). At EOF return Null so `isDefined()`/null-check loops end.
            if let CfmlValue::Struct(ref s) = object {
                let pos = s.get("__br_pos").map(|v| java_int_arg(&v)).unwrap_or(0);
                if let Some(CfmlValue::Array(ref a)) = s.get("__br_lines") {
                    if (pos as usize) < a.len() {
                        s.insert("__br_pos".to_string(), CfmlValue::Int(pos + 1));
                        return Ok(a.get(pos as usize).unwrap_or(CfmlValue::Null));
                    }
                }
            }
            Ok(CfmlValue::Null)
        }
        "ready" => {
            if let CfmlValue::Struct(ref s) = object {
                let pos = s.get("__br_pos").map(|v| java_int_arg(&v)).unwrap_or(0);
                if let Some(CfmlValue::Array(ref a)) = s.get("__br_lines") {
                    return Ok(CfmlValue::Bool((pos as usize) < a.len()));
                }
            }
            Ok(CfmlValue::Bool(false))
        }
        "close" => Ok(CfmlValue::string(String::new())),
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

/// Decode raw file bytes with a named charset. UTF-8 (the common case) uses a
/// lossy decode; latin-1/1252 map bytes to code points; unknown charsets fall
/// back to lossy UTF-8.
fn decode_bytes(bytes: &[u8], charset: &str) -> String {
    let cs = charset.to_lowercase().replace(['-', '_', ' '], "");
    match cs.as_str() {
        "iso88591" | "latin1" | "cp1252" | "windows1252" => {
            bytes.iter().map(|&b| b as char).collect()
        }
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

pub fn handle_java_propertyresourcebundle(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    match method {
        "init" => {
            // new PropertyResourceBundle(reader) — read the file the reader points
            // at and parse the `.properties` text into an ordered struct. The
            // bare construction (no reader yet, before the chained .init(reader)
            // member call) just returns an empty shim — don't try to read.
            let path = match args.first() {
                Some(CfmlValue::Struct(s)) => s
                    .get("__stream_path")
                    .map(|v| v.as_string())
                    .unwrap_or_default(),
                _ => String::new(),
            };
            if path.is_empty() {
                let mut shim = ValueMap::default();
                shim.insert(
                    "__java_class".to_string(),
                    CfmlValue::string("java.util.propertyresourcebundle".to_string()),
                );
                shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
                shim.insert("__prb_data".to_string(), CfmlValue::strukt(ValueMap::default()));
                return Ok(CfmlValue::strukt(shim));
            }
            let content = cfml_common::vfs::read_regular_file_to_string(&path).map_err(|e| {
                CfmlError::runtime(format!(
                    "PropertyResourceBundle: cannot read properties file [{}]: {}",
                    path, e
                ))
            })?;
            let mut data = ValueMap::default();
            for (k, v) in parse_properties(&content) {
                data.insert(k, CfmlValue::string(v));
            }
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.util.propertyresourcebundle".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert("__prb_data".to_string(), CfmlValue::strukt(data));
            Ok(CfmlValue::strukt(shim))
        }
        "getkeys" | "keyset" => {
            // getKeys() returns an Enumeration; keySet() returns a Set. Both feed
            // a hasMoreElements()/nextElement() (or iterator) loop here, so we
            // return an Enumeration shim over the parsed key order.
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::Struct(data)) = shim.get("__prb_data") {
                    let keys: Vec<CfmlValue> =
                        data.keys().into_iter().map(CfmlValue::string).collect();
                    return Ok(make_enumeration(keys));
                }
            }
            Ok(make_enumeration(Vec::new()))
        }
        "handlegetobject" | "getobject" | "getstring" => {
            // Look the key up in the parsed data.
            if let (CfmlValue::Struct(ref shim), Some(key)) = (object, args.first()) {
                if let Some(CfmlValue::Struct(data)) = shim.get("__prb_data") {
                    return Ok(data.get(&key.as_string()).unwrap_or(CfmlValue::Null));
                }
            }
            Ok(CfmlValue::Null)
        }
        "containskey" => {
            if let (CfmlValue::Struct(ref shim), Some(key)) = (object, args.first()) {
                if let Some(CfmlValue::Struct(data)) = shim.get("__prb_data") {
                    return Ok(CfmlValue::Bool(data.get(&key.as_string()).is_some()));
                }
            }
            Ok(CfmlValue::Bool(false))
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

// A java.util.Enumeration shim (also serves Iterator) over a fixed list of
// values, advancing an in-place cursor. Yielded by
// PropertyResourceBundle.getKeys().
fn make_enumeration(items: Vec<CfmlValue>) -> CfmlValue {
    let mut shim = ValueMap::default();
    shim.insert(
        "__java_class".to_string(),
        CfmlValue::string("java.util.enumeration".to_string()),
    );
    shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
    shim.insert("__enum_items".to_string(), CfmlValue::array(items));
    shim.insert("__enum_pos".to_string(), CfmlValue::Int(0));
    CfmlValue::strukt(shim)
}

pub fn handle_java_enumeration(
    method: &str,
    _args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    if let CfmlValue::Struct(ref s) = object {
        let pos = s.get("__enum_pos").map(|v| java_int_arg(&v)).unwrap_or(0);
        let len = match s.get("__enum_items") {
            Some(CfmlValue::Array(ref a)) => a.len() as i64,
            _ => 0,
        };
        match method {
            "hasmoreelements" | "hasnext" => {
                return Ok(CfmlValue::Bool(pos < len));
            }
            "nextelement" | "next" => {
                if pos < len {
                    // Advance the cursor in place (the shim struct is Arc-backed).
                    s.insert("__enum_pos".to_string(), CfmlValue::Int(pos + 1));
                    if let Some(CfmlValue::Array(ref a)) = s.get("__enum_items") {
                        return Ok(a.get(pos as usize).unwrap_or(CfmlValue::Null));
                    }
                }
                return Ok(CfmlValue::Null);
            }
            _ => {}
        }
    }
    Ok(CfmlValue::Null)
}

// Minimal but faithful java.util.Properties / .properties text parser: one
// logical entry per line, `#` or `!` comment lines, `=`/`:`/whitespace as the
// first key/value separator, trailing-backslash line continuation, and the
// standard `\t \n \r \f \uXXXX \\` (and escaped separator) escapes.
fn parse_properties(content: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let raw_lines: Vec<&str> = content.lines().collect();
    let mut i = 0;
    while i < raw_lines.len() {
        // Strip leading whitespace; skip blank and comment lines.
        let mut logical = raw_lines[i].trim_start().to_string();
        i += 1;
        if logical.is_empty() || logical.starts_with('#') || logical.starts_with('!') {
            continue;
        }
        // Join continuation lines (line ends with an odd number of backslashes).
        while ends_with_odd_backslash(&logical) {
            logical.pop(); // drop the trailing backslash
            if i < raw_lines.len() {
                logical.push_str(raw_lines[i].trim_start());
                i += 1;
            } else {
                break;
            }
        }
        // Find the first unescaped separator (= or :), else first unescaped
        // whitespace, to split key from value.
        let chars: Vec<char> = logical.chars().collect();
        let mut sep = None;
        let mut j = 0;
        while j < chars.len() {
            let c = chars[j];
            if c == '\\' {
                j += 2; // skip escaped char
                continue;
            }
            if c == '=' || c == ':' {
                sep = Some(j);
                break;
            }
            if (c == ' ' || c == '\t' || c == '\u{c}') && sep.is_none() {
                // Whitespace separator only if no '='/':' found later; remember
                // it but keep scanning in case an explicit separator follows.
                let rest: String = chars[j..].iter().collect();
                if rest.trim_start().starts_with(['=', ':']) {
                    // explicit separator follows the whitespace — let it win
                    let mut k = j;
                    while k < chars.len()
                        && (chars[k] == ' ' || chars[k] == '\t' || chars[k] == '\u{c}')
                    {
                        k += 1;
                    }
                    sep = Some(k);
                } else {
                    sep = Some(j);
                }
                break;
            }
            j += 1;
        }
        let (key_part, val_part) = match sep {
            Some(s) => {
                let key: String = chars[..s].iter().collect();
                // value starts after the separator char, skipping surrounding ws
                let mut vs = s;
                if chars.get(vs).is_some_and(|c| *c == '=' || *c == ':') {
                    vs += 1;
                }
                while vs < chars.len()
                    && (chars[vs] == ' ' || chars[vs] == '\t' || chars[vs] == '\u{c}')
                {
                    vs += 1;
                }
                let val: String = chars[vs..].iter().collect();
                (key.trim_end().to_string(), val)
            }
            None => (logical.trim_end().to_string(), String::new()),
        };
        out.push((unescape_properties(&key_part), unescape_properties(&val_part)));
    }
    out
}

fn ends_with_odd_backslash(s: &str) -> bool {
    let mut count = 0;
    for c in s.chars().rev() {
        if c == '\\' {
            count += 1;
        } else {
            break;
        }
    }
    count % 2 == 1
}

fn unescape_properties(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('f') => out.push('\u{c}'),
            Some('u') => {
                let hex: String = (0..4).filter_map(|_| chars.next()).collect();
                if let Ok(cp) = u32::from_str_radix(&hex, 16) {
                    if let Some(ch) = char::from_u32(cp) {
                        out.push(ch);
                    }
                }
            }
            Some(other) => out.push(other), // \\, \=, \:, \<space>, etc.
            None => {}
        }
    }
    out
}

// ---- ConcurrentHashMap ----
// Preside/ColdBox Cachebox uses ConcurrentHashMap as a thread-safe cache
// pool: init, put, get, remove (returns old value), containsKey, size,
// keys() (fed into Collections.list), clear, isEmpty.
pub fn handle_java_concurrenthashmap(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    match method {
        "init" => {
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.util.concurrent.concurrenthashmap".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            Ok(CfmlValue::strukt(shim))
        }
        "put" | "putifabsent" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some((k, v)) = args.get(0).zip(args.get(1)) {
                    let key = k.as_string();
                    // putIfAbsent is a no-op if key present
                    if method == "putifabsent" && shim.contains_key(&key) {
                        return Ok(object.clone());
                    }
                    // Mutate the shared backing IN PLACE (interior mutability) and
                    // return the SAME handle. Real Java maps are reference types:
                    // `outer.get(k).put(...)` must mutate the nested map still held
                    // inside `outer`. Snapshotting into a fresh struct broke that —
                    // the put landed only in a throwaway copy (the value returned by
                    // `get`), so nested-map writes (e.g. Wheels Channel subscribers)
                    // never persisted. Returning `object.clone()` shares the Arc, so
                    // the VM's mutating-method write-back is a harmless re-assign.
                    shim.insert(key, v.clone());
                }
                return Ok(object.clone());
            }
            Ok(CfmlValue::Null)
        }
        // `replace(k,v)` silently did nothing and the OLD value stayed in the
        // map — a dropped write that looks like a successful one. Java replaces
        // only when the key is present, and returns the previous value.
        "replace" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some((k, v)) = args.first().zip(args.get(1)) {
                    let key = k.as_string();
                    return Ok(match shim.get(&key) {
                        Some(prev) => {
                            shim.insert(key, v.clone());
                            prev
                        }
                        None => CfmlValue::Null,
                    });
                }
            }
            Ok(CfmlValue::Null)
        }
        // `remove(k)` returns the removed value (null when absent).
        "remove" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(k) = args.first() {
                    let key = k.as_string();
                    let prev = shim.get(&key).unwrap_or(CfmlValue::Null);
                    shim.remove_ci(&key);
                    return Ok(prev);
                }
            }
            Ok(CfmlValue::Null)
        }
        // compute/merge/computeIfAbsent/computeIfPresent take a remapping
        // function. These shim handlers are free functions with no VM handle, so
        // they cannot invoke a CFML closure — implementing them needs the
        // VM-intercept treatment the higher-order builtins get.
        //
        // They previously returned null and never wrote the entry, so the
        // computed value was silently lost. Fail loudly instead: a caller using
        // these to populate a cache would otherwise read back an empty map and
        // have no idea why. Tracked in docs/known-issues.md.
        "compute" | "computeifabsent" | "computeifpresent" | "merge" => {
            Err(CfmlError::runtime(format!(
                "ConcurrentHashMap.{}() is not supported: it takes a remapping function, \
                 which this shim cannot invoke. Use get()/put() explicitly instead.",
                method
            )))
        }
        "get" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(k) = args.first() {
                    return Ok(shim.get(&k.as_string()).unwrap_or(CfmlValue::Null));
                }
            }
            Ok(CfmlValue::Null)
        }
        // `getOrDefault(key, default)` was never implemented: it fell to the
        // terminal arm and returned null, and the old `map_getter_owns_null`
        // allowlist then declared that null authoritative — so the caller's
        // default was silently discarded and a miss looked like a stored null.
        "getordefault" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(k) = args.first() {
                    let default = args.get(1).cloned().unwrap_or(CfmlValue::Null);
                    return Ok(shim.get(&k.as_string()).unwrap_or(default));
                }
            }
            Ok(CfmlValue::Null)
        }
        "containskey" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(k) = args.first() {
                    return Ok(CfmlValue::Bool(shim.contains_key(&k.as_string())));
                }
            }
            Ok(CfmlValue::Bool(false))
        }
        "size" | "len" => {
            if let CfmlValue::Struct(ref shim) = object {
                return Ok(CfmlValue::Int(
                    shim.iter().filter(|(k, _)| !k.starts_with("__")).count() as i64,
                ));
            }
            Ok(CfmlValue::Int(0))
        }
        "isempty" => {
            if let CfmlValue::Struct(ref shim) = object {
                return Ok(CfmlValue::Bool(
                    shim.iter().all(|(k, _)| k.starts_with("__")),
                ));
            }
            Ok(CfmlValue::Bool(true))
        }
        "keys" | "keyset" | "values" => {
            // keys() returns an Enumeration in real Java; keySet() returns a
            // Set. Callers typically either iterate or feed into
            // Collections.list(). Returning a CFML Array satisfies both —
            // arrayLen, indexing, and Collections.list() all work on it.
            if let CfmlValue::Struct(ref shim) = object {
                let values = method == "values";
                let items: Vec<CfmlValue> = shim
                    .iter()
                    .filter(|(k, _)| !k.starts_with("__"))
                    .map(|(k, v)| {
                        if values {
                            v.clone()
                        } else {
                            CfmlValue::string(k.clone())
                        }
                    })
                    .collect();
                return Ok(CfmlValue::array(items));
            }
            Ok(CfmlValue::array(Vec::new()))
        }
        "entryset" => {
            // entrySet() returns a Set<Map.Entry>. Callers do
            // `map.entrySet().toArray()` then iterate calling entry.getKey()/
            // getValue() (e.g. Wheels Channel.publish). Return a CFML Array of
            // Map.Entry shims; .toArray() on a CFML array is the existing no-op.
            if let CfmlValue::Struct(ref shim) = object {
                let entries: Vec<CfmlValue> = shim
                    .iter()
                    .filter(|(k, _)| !k.starts_with("__"))
                    .map(|(k, v)| {
                        let mut e = ValueMap::default();
                        e.insert(
                            "__java_class".to_string(),
                            CfmlValue::string("java.util.map.entry".to_string()),
                        );
                        e.insert("__java_shim".to_string(), CfmlValue::Bool(true));
                        e.insert("__entry_key".to_string(), CfmlValue::string(k.clone()));
                        e.insert("__entry_value".to_string(), v.clone());
                        CfmlValue::strukt(e)
                    })
                    .collect();
                return Ok(CfmlValue::array(entries));
            }
            Ok(CfmlValue::array(Vec::new()))
        }
        "clear" => {
            if let CfmlValue::Struct(ref shim) = object {
                // Remove the data keys in place (preserve the `__java_*` markers)
                // so all aliases of the shared map observe the clear.
                for k in shim.keys() {
                    if !k.starts_with("__") {
                        shim.remove(&k);
                    }
                }
                return Ok(object.clone());
            }
            Ok(CfmlValue::Null)
        }
        // remove is handled in the VM dispatch (needs return-and-mutate
        // semantics identical to Queue.poll); this arm is a no-op safety net.
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

// ---- java.lang.Class (returned by value.getClass()) ----
// A minimal Class reflection shim. The carried `__class_name` is the runtime
// class name picked at getClass() time; getName()/getSimpleName() let TestBox's
// instanceOf matcher and Wheels' toXML read a type string off a non-component
// value (boolean/string/array/struct/...).
/// Build a `java.lang.Class` shim carrying the given class name. Its
/// getName()/getSimpleName()/forName() members come from `handle_java_class`.
pub fn make_class_shim(class_name: &str) -> CfmlValue {
    // flexmark classes are shimmed onto the built-in markdown engine rather
    // than deferred — cbmarkdown (vendored into Preside extensions) builds its
    // whole pipeline out of them at module load.
    if crate::java_shims_flexmark::is_flexmark_class(class_name) {
        return crate::java_shims_flexmark::make_flexmark_class(class_name);
    }
    let mut shim = ValueMap::default();
    shim.insert(
        "__java_class".to_string(),
        CfmlValue::string("java.lang.class".to_string()),
    );
    shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
    shim.insert("__class_name".to_string(), CfmlValue::string(class_name.to_string()));
    CfmlValue::strukt(shim)
}

/// The `java.lang.Class` shim for a Java-shim receiver — what `x.getClass()`
/// answers for any shimmed object. The shims store their class two ways
/// (`__class_name` when a shim carries a display name of its own, otherwise the
/// `__java_class` dispatch key), and the dispatch keys are lowercased, so the
/// handful of classes whose real casing callers can see are restored here.
/// Without this, `getPageContext().getClass()` was null and the cbjavaloader /
/// lucee-spreadsheet idiom `getPageContext().getClass().getClassLoader()` blew
/// up with "cannot call method [getClassLoader] on a null value".
pub fn class_shim_for_shim(shim: &cfml_common::dynamic::CfmlStruct) -> CfmlValue {
    let name = shim
        .get("__class_name")
        .map(|v| v.as_string())
        .filter(|n| !n.is_empty())
        .or_else(|| shim.get("__java_class").map(|v| v.as_string()))
        .unwrap_or_else(|| "java.lang.Object".to_string());
    let canonical = match name.as_str() {
        SERVLET_PAGE_CONTEXT_CLASS => "lucee.runtime.PageContextImpl",
        SERVLET_REQUEST_CLASS => "lucee.runtime.net.http.HttpServletRequestWrap",
        SERVLET_RESPONSE_CLASS => "lucee.runtime.net.http.HttpServletResponseDummy",
        other => other,
    };
    make_class_shim(canonical)
}

pub fn handle_java_class(method: &str, args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    let class_name = if let CfmlValue::Struct(ref shim) = object {
        shim.get("__class_name").map(|v| v.as_string()).unwrap_or_default()
    } else {
        String::new()
    };
    match method {
        // createObject("java","java.lang.Class") — the receiver represents the
        // Class class itself; the actual class is supplied later via forName().
        "init" => Ok(make_class_shim("java.lang.Class")),
        // Class.forName("a.b.C") — static factory returning a Class shim for the
        // named class. Used by cbjavaloader's JavaLoader to build URL[] arrays.
        "forname" => {
            let name = args.first().map(|a| a.as_string()).unwrap_or_default();
            Ok(make_class_shim(&name))
        }
        // Class.getClassLoader() — a deferred ClassLoader, which answers the
        // classloader plumbing (getParent/loadClass/addURL/...) and only fails
        // when something actually tries to INSTANTIATE a loaded class. That is
        // the chain cbjavaloader's JavaLoader walks at init
        // (`getPageContext().getClass().getClassLoader()` as the parent loader).
        "getclassloader" => Ok(make_deferred_java("java.lang.ClassLoader")),
        "getname" | "getcanonicalname" | "gettypename" => Ok(CfmlValue::string(class_name)),
        "getsimplename" => {
            let simple = class_name.rsplit('.').next().unwrap_or(&class_name).to_string();
            Ok(CfmlValue::string(simple))
        }
        "tostring" => Ok(CfmlValue::string(format!("class {}", class_name))),
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

/// Build a "deferred Java object" shim: a stand-in for a class/instance that
/// RustCFML cannot truly provide because there is no JVM (java.net.URLClassLoader,
/// coldfusion.runtime.java.JavaProxy, java.lang.ClassLoader, and the classes
/// they "load"). It no-ops the classloader-plumbing calls cbjavaloader makes
/// during boot and throws loudly the moment a genuinely-loaded class is invoked.
/// See `handle_java_classloader`.
pub fn make_deferred_java(class_name: &str) -> CfmlValue {
    if crate::java_shims_flexmark::is_flexmark_class(class_name) {
        return crate::java_shims_flexmark::make_flexmark_class(class_name);
    }
    let mut shim = ValueMap::default();
    shim.insert(
        "__java_class".to_string(),
        CfmlValue::string("java.lang.__deferred".to_string()),
    );
    shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
    shim.insert("__class_name".to_string(), CfmlValue::string(class_name.to_string()));
    CfmlValue::strukt(shim)
}

/// Coerce a CfmlValue argument to an i64 the way the other Java shims do.
fn java_int_arg(v: &CfmlValue) -> i64 {
    match v {
        CfmlValue::Int(n) => *n,
        CfmlValue::Double(d) => *d as i64,
        other => other.as_string().trim().parse::<i64>().unwrap_or(0),
    }
}

/// java.lang.reflect.Array — the static helper cbjavaloader uses to build the
/// `URL[]` it hands to URLClassLoader. We model a Java array as a plain CFML
/// (1-based) array; newInstance(class, n) makes one of `n` nulls and set/get
/// index it 0-based, exactly as the Java API does.
pub fn handle_java_reflect_array(
    method: &str,
    args: Vec<CfmlValue>,
    _object: &CfmlValue,
) -> CfmlResult {
    match method {
        "init" => {
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.lang.reflect.array".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            Ok(CfmlValue::strukt(shim))
        }
        // Array.newInstance(componentType, length) -> a new array of `length`
        // nulls. The component type is irrelevant for our untyped CFML array.
        "newinstance" => {
            let len = args.get(1).map(java_int_arg).unwrap_or(0).max(0) as usize;
            Ok(CfmlValue::array(vec![CfmlValue::Null; len]))
        }
        // Array.set(array, index, value) — 0-based; mutate a copy and write it
        // back is not possible here (static call, no receiver writeback), so the
        // caller must hold the array reference. CfmlArray is Arc-shared, so
        // mutating in place propagates to the holding variable.
        "set" => {
            if let (Some(CfmlValue::Array(arr)), Some(idx), Some(val)) =
                (args.first(), args.get(1), args.get(2))
            {
                let i = java_int_arg(idx);
                if i >= 0 {
                    arr.with_write(|v| {
                        let i = i as usize;
                        if i < v.len() {
                            v[i] = val.clone();
                        } else {
                            while v.len() < i {
                                v.push(CfmlValue::Null);
                            }
                            v.push(val.clone());
                        }
                    });
                }
            }
            Ok(CfmlValue::Null)
        }
        "get" => {
            if let (Some(CfmlValue::Array(arr)), Some(idx)) = (args.first(), args.get(1)) {
                let i = java_int_arg(idx);
                if i >= 0 {
                    return Ok(arr.get(i as usize).unwrap_or(CfmlValue::Null));
                }
            }
            Ok(CfmlValue::Null)
        }
        "getlength" => {
            if let Some(CfmlValue::Array(arr)) = args.first() {
                return Ok(CfmlValue::Int(arr.len() as i64));
            }
            Ok(CfmlValue::Int(0))
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

/// The "deferred Java object" dispatcher (see `make_deferred_java`). Covers
/// java.net.URLClassLoader, coldfusion.runtime.java.JavaProxy,
/// java.lang.ClassLoader and the classes they pretend to load. cbjavaloader's
/// `JavaLoader.cfc` builds a URLClassLoader / NetworkClassLoader tower at module
/// boot; none of the classes it loads are actually used during Preside boot
/// (only at runtime, e.g. GoogleAuthenticator 2FA), so we let the *plumbing*
/// calls succeed and throw clearly only when a genuinely-loaded class is used.
pub fn handle_java_classloader(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    let class_name = if let CfmlValue::Struct(ref s) = object {
        s.get("__class_name").map(|v| v.as_string()).unwrap_or_default()
    } else {
        String::new()
    };
    match method {
        // JavaProxy.init(class) adopts the wrapped class so a later loadClass /
        // create reports the right name. URLClassLoader.init(urls) and the
        // proxy's no-arg .init() just return the (deferred) receiver.
        "init" => match args.first() {
            // `JavaProxy.init( flexmarkClass )` — cbjavaloader wraps EVERY class
            // it loads in a proxy, so the shimmed class must survive the wrap or
            // the proxy swallows it and its static fields vanish. (The flexmark
            // shim is already the class handle; there is nothing to adopt.)
            Some(CfmlValue::Struct(s))
                if s.get("__java_class").map(|v| v.as_string()).as_deref()
                    == Some(crate::java_shims_flexmark::FLEXMARK_CLASS) =>
            {
                Ok(args.first().cloned().unwrap_or(CfmlValue::Null))
            }
            Some(CfmlValue::Struct(s))
                if s.get("__java_class").map(|v| v.as_string()).as_deref()
                    == Some("java.lang.class") =>
            {
                let adopted = s.get("__class_name").map(|v| v.as_string()).unwrap_or_default();
                Ok(make_deferred_java(&adopted))
            }
            Some(CfmlValue::String(name)) => Ok(make_deferred_java(name)),
            _ => Ok(object.clone()),
        },
        // loadClass / forName hand back a Class shim (deferred) — instantiation
        // is what ultimately throws, not the class lookup.
        "loadclass" | "forname" => {
            let name = args.first().map(|a| a.as_string()).unwrap_or_default();
            Ok(make_class_shim(&name))
        }
        "getsystemclassloader" | "getcontextclassloader" | "getparent" | "getclassloader" => {
            Ok(object.clone())
        }
        // void plumbing methods — return a non-null so the dispatcher doesn't
        // treat the result as "method unhandled" and fall through.
        "setcontextclassloader" | "addurl" => Ok(CfmlValue::Bool(true)),
        "geturls" => Ok(CfmlValue::array(vec![])),
        "getname" | "getcanonicalname" | "gettypename" => Ok(CfmlValue::string(class_name)),
        "tostring" => Ok(CfmlValue::string(class_name)),
        _ => Err(CfmlError::runtime(format!(
            "Java class [{}] cannot be used: RustCFML has no JVM, so classes loaded \
             dynamically via cbjavaloader / java.net.URLClassLoader are unavailable \
             (attempted method [{}]).",
            if class_name.is_empty() { "java.net.URLClassLoader" } else { &class_name },
            method
        ))),
    }
}

/// java.lang.Runtime — JVM runtime singleton. ColdBox's CacheBoxProvider builds
/// it eagerly at init for an optional free-memory threshold check (which Preside
/// leaves disabled), so it must construct without error. We back the handful of
/// methods with real host values where we can; gc() is a no-op.
pub fn handle_java_runtime(method: &str, _args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    match method {
        "init" => {
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.lang.runtime".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            Ok(CfmlValue::strukt(shim))
        }
        // Runtime.getRuntime() — static accessor returning the singleton; the
        // receiver already IS that singleton shim.
        "getruntime" => Ok(object.clone()),
        "availableprocessors" => Ok(CfmlValue::Int(
            std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as i64,
        )),
        // We have no JVM heap; report plausible non-zero byte counts so callers
        // computing free/max ratios don't divide by zero. (256 MiB free of 4 GiB.)
        "freememory" => Ok(CfmlValue::Double(268_435_456.0)),
        "totalmemory" => Ok(CfmlValue::Double(536_870_912.0)),
        "maxmemory" => Ok(CfmlValue::Double(4_294_967_296.0)),
        "gc" | "runfinalization" => Ok(CfmlValue::Null),
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

/// java.util.Iterator — produced by `array.iterator()`. Holds a snapshot of the
/// array plus a cursor. `hasNext()` is pure (handled here); `next()` advances
/// the cursor and so is handled at the call site with a receiver write-back
/// (mirroring the Matcher.find pattern in lib.rs).
pub fn handle_java_iterator(
    method: &str,
    _args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    if method == "hasnext" {
        if let CfmlValue::Struct(ref s) = object {
            let pos = s.get("__iter_pos").map(|v| java_int_arg(&v)).unwrap_or(0);
            let len = match s.get("__iter_items") {
                Some(CfmlValue::Array(a)) => a.len() as i64,
                _ => 0,
            };
            return Ok(CfmlValue::Bool(pos < len));
        }
        return Ok(CfmlValue::Bool(false));
    }
    Ok(CfmlValue::Null)
}

// ---- java.util.Map.Entry (yielded by ConcurrentHashMap.entrySet()) ----
pub fn handle_java_map_entry(method: &str, _args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    if let CfmlValue::Struct(ref e) = object {
        match method {
            "getkey" => return Ok(e.get("__entry_key").unwrap_or(CfmlValue::Null)),
            "getvalue" => return Ok(e.get("__entry_value").unwrap_or(CfmlValue::Null)),
            "tostring" => {
                let k = e.get("__entry_key").map(|v| v.as_string()).unwrap_or_default();
                let v = e.get("__entry_value").map(|v| v.as_string()).unwrap_or_default();
                return Ok(CfmlValue::string(format!("{}={}", k, v)));
            }
            _ => {}
        }
    }
    Ok(CfmlValue::Null)
}

// ---- Collections (static utility class) ----
// Preside/ColdBox use-case: Collections.list(map.keys()) converts a legacy
// Enumeration into an ArrayList. Since our ConcurrentHashMap.keys() already
// returns a CFML Array, Collections.list(array) is identity. We also handle
// a handful of other common static helpers so real code runs unchanged.
pub fn handle_java_collections(
    method: &str,
    args: Vec<CfmlValue>,
    _object: &CfmlValue,
) -> CfmlResult {
    match method {
        "init" => {
            // Collections is static-only; return a stub shim so static calls
            // dispatch through to this handler.
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.util.collections".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            Ok(CfmlValue::strukt(shim))
        }
        "list" => {
            // Collections.list(Enumeration) → ArrayList. Our callers hand in
            // a CFML Array already, so this is an identity operation.
            match args.into_iter().next() {
                Some(CfmlValue::Array(a)) => Ok(CfmlValue::Array(a)),
                Some(other) => Ok(other),
                None => Ok(CfmlValue::array(Vec::new())),
            }
        }
        "emptylist" | "emptyset" => Ok(CfmlValue::array(Vec::new())),
        "emptymap" => Ok(CfmlValue::strukt(ValueMap::default())),
        "unmodifiablelist" | "unmodifiableset" | "synchronizedlist" | "synchronizedset" => {
            // A java.util collection from the collection shims gets a real
            // read-only view of its elements.
            if method.starts_with("unmodifiable") {
                if let Some(view) = args.first().and_then(|v| {
                    crate::java_collections::unmodifiable_view(v, method == "unmodifiableset")
                }) {
                    return Ok(view);
                }
            }
            // No true immutability in a CFML array; behave as identity.
            match args.into_iter().next() {
                Some(v) => Ok(v),
                None => Ok(CfmlValue::array(Vec::new())),
            }
        }
        "unmodifiablemap" | "synchronizedmap" => match args.into_iter().next() {
            Some(v) => Ok(v),
            None => Ok(CfmlValue::strukt(ValueMap::default())),
        },
        "sort" => {
            if let Some(CfmlValue::Array(a)) = args.into_iter().next() {
                // Collections.sort mutates the list in place (reference semantics)
                // and orders by the elements' NATURAL ordering (Comparable). This
                // compared `as_string()` unconditionally, so a list of numbers
                // sorted lexicographically — [10,9,2] came back [10,2,9], silently
                // wrong with no error. Sort numerically when every element is a
                // number, and fall back to string ordering otherwise (which is the
                // natural ordering for String elements).
                a.with_write(|v| {
                    let all_numeric = v.iter().all(|x| {
                        matches!(x, CfmlValue::Int(_) | CfmlValue::Double(_))
                            || x.as_string().trim().parse::<f64>().is_ok()
                    });
                    if all_numeric && !v.is_empty() {
                        v.sort_by(|x, y| {
                            let (a, b) = (
                                x.as_string().trim().parse::<f64>().unwrap_or(0.0),
                                y.as_string().trim().parse::<f64>().unwrap_or(0.0),
                            );
                            a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal)
                        });
                    } else {
                        v.sort_by(|x, y| x.as_string().cmp(&y.as_string()));
                    }
                });
                return Ok(CfmlValue::Array(a));
            }
            Err(CfmlError::shim_unhandled(method))
        }
        "reverse" => {
            if let Some(CfmlValue::Array(a)) = args.into_iter().next() {
                a.with_write(|v| v.reverse());
                return Ok(CfmlValue::Array(a));
            }
            Err(CfmlError::shim_unhandled(method))
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

pub fn handle_java_paths(method: &str, args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    match method {
        "init" => {
            // Paths is a static-only class; return a stub shim so that
            // the subsequent .get(path) static call dispatches here.
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.nio.file.paths".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            Ok(CfmlValue::strukt(shim))
        }
        "get" => {
            let path = args.first().map(|a| a.as_string()).unwrap_or_default();
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.nio.file.paths".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert("__path".to_string(), CfmlValue::string(path));
            Ok(CfmlValue::strukt(shim))
        }
        "getparent" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::String(path)) = shim.get("__path") {
                    if let Some(p) = std::path::Path::new(path.as_str()).parent() {
                        let mut ps = ValueMap::default();
                        ps.insert(
                            "__java_class".to_string(),
                            CfmlValue::string("java.nio.file.paths".to_string()),
                        );
                        ps.insert("__java_shim".to_string(), CfmlValue::Bool(true));
                        ps.insert(
                            "__path".to_string(),
                            CfmlValue::string(p.to_string_lossy().to_string()),
                        );
                        return Ok(CfmlValue::strukt(ps));
                    }
                }
                Ok(CfmlValue::Null)
            } else {
                Ok(CfmlValue::Null)
            }
        }
        "isabsolute" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::String(path)) = shim.get("__path") {
                    return Ok(CfmlValue::Bool(std::path::Path::new(path.as_str()).is_absolute()));
                }
                Ok(CfmlValue::Bool(false))
            } else {
                Ok(CfmlValue::Bool(false))
            }
        }
        "tostring" => {
            if let CfmlValue::Struct(ref shim) = object {
                Ok(shim
                    .get("__path")
                    .unwrap_or(CfmlValue::string(String::new())))
            } else {
                Ok(CfmlValue::string(String::new()))
            }
        }
        "toabsolute" | "toabsolutepath" => {
            if let CfmlValue::Struct(ref shim) = object {
                if let Some(CfmlValue::String(path)) = shim.get("__path") {
                    let p = std::path::Path::new(path.as_str());
                    if p.is_absolute() {
                        return Ok(shim.get("__path").unwrap_or(CfmlValue::Null));
                    }
                    if let Ok(cwd) = std::env::current_dir() {
                        let full = cwd.join(path.as_str());
                        let mut ns = shim.snapshot();
                        ns.insert(
                            "__path".to_string(),
                            CfmlValue::string(full.to_string_lossy().to_string()),
                        );
                        return Ok(CfmlValue::strukt(ns));
                    }
                }
                Ok(CfmlValue::Null)
            } else {
                Ok(CfmlValue::Null)
            }
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

/// A random RFC 4122 version 4 UUID as 128 bits, from the OS CSPRNG — what
/// `java.util.UUID.randomUUID()` returns. The old body hashed the clock into a
/// single `u64`, so the top 64 bits were always zero and the version/variant
/// bits were never set (GH #459).
fn random_v4_uuid() -> u128 {
    #[cfg(not(target_arch = "wasm32"))]
    let bits = {
        let mut b = [0u8; 16];
        getrandom::fill(&mut b).expect("OS entropy source unavailable");
        u128::from_be_bytes(b)
    };
    #[cfg(target_arch = "wasm32")]
    let bits = uuid::Uuid::new_v4().as_u128();
    (bits & !(0xF000u128 << 64) & !(0xC000u128 << 48)) | (0x4000u128 << 64) | (0x8000u128 << 48)
}

/// Shim for `java.util.regex.Pattern` and the `Matcher` it produces — used by
/// Lucee apps for dynamic route matching. Backed by Rust's `regex` crate, whose
/// syntax is a close superset for the patterns these apps use.
///
/// Flow: `createObject("java","java.util.regex.Pattern")` → `init`; then
/// `.compile(regex)` → a compiled Pattern shim; `.matcher(input)` → a Matcher
/// shim. `find()`/`matches()`/`lookingAt()` advance the matcher's cursor and
/// stash the capture groups; they are handled inline in the VM (see
/// `java_matcher_step`) because they mutate matcher state that must be written
/// back to the variable. `group(n)`/`groupCount()` read that stashed state and
/// stay here (pure reads).
/// Translate the small subset of Java regex syntax that Rust's `regex` crate
/// does not accept natively into an equivalent it does. Currently: Java's bare
/// `\uXXXX` (exactly 4 hex digits) unicode escape → `\x{XXXX}`. Everything else
/// (including other escape pairs like `\\`, `\d`, `\.`) is preserved verbatim.
/// Used so `String.matches("[-ÿ]")`-style patterns from JVM-oriented
/// CFML (e.g. Preside's PasswordStrengthAnalyzer symbol classes) compile.
pub fn java_regex_to_rust(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            let n = chars[i + 1];
            if n == 'Q' {
                // `\Q…\E` quotes a literal region: everything up to the next
                // `\E` matches verbatim, backslashes included, and an unclosed
                // `\Q` runs to the end of the pattern. Java callers reach for
                // this exactly where an interpolated value must be matched
                // literally, so it turns up in the code most likely to run
                // through these shims — Preside's email token substitution
                // builds `(?i)\Q${param}\E` for every parameter.
                let mut j = i + 2;
                let mut literal = String::new();
                while j < chars.len() {
                    if chars[j] == '\\' && j + 1 < chars.len() && chars[j + 1] == 'E' {
                        break;
                    }
                    literal.push(chars[j]);
                    j += 1;
                }
                out.push_str(&regex::escape(&literal));
                // Skip the closing `\E` when there is one.
                i = if j < chars.len() { j + 2 } else { j };
                continue;
            }
            if n == 'u'
                && i + 6 <= chars.len()
                && chars[i + 2..i + 6].iter().all(|h| h.is_ascii_hexdigit())
            {
                out.push_str("\\x{");
                out.extend(&chars[i + 2..i + 6]);
                out.push('}');
                i += 6;
                continue;
            }
            // Preserve any other escaped pair (\\, \d, \., escaped-separator…).
            out.push(c);
            out.push(n);
            i += 2;
            continue;
        }
        if c == '[' && chars.get(i + 1) == Some(&':') {
            // Java has no POSIX bracket classes: `[[:space:]]` is the union of
            // a nested class holding the characters `:space` — it matches ":"
            // and not " " (verified on Lucee 7.1). The regex crate would read
            // it as ASCII whitespace, so escape the colon to keep Java's
            // reading. (Wanted whitespace? Java spells it `\s`/`\p{Space}`.)
            out.push_str("[\\:");
            i += 2;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Translate a Java *replacement* string into the `regex` crate's dialect.
///
/// These are two different languages and they collide on `$`:
///
/// | intent | Java | `regex` crate |
/// |---|---|---|
/// | group 1 | `$1` | `${1}` |
/// | named group | `${name}` | `${name}` |
/// | literal `$` | `\$` | `$$` |
/// | literal `\` | `\\` | `\` |
///
/// So the two dialects disagree on the very thing `Matcher.quoteReplacement`
/// produces: it escapes with backslashes, which the `regex` crate does not
/// read as escapes at all. Handing its output straight to `replace_all` would
/// leave the backslashes in the text and then read `$b` as a group reference.
///
/// Everything the JVM rejects is rejected here with the JVM's own message,
/// because the `regex` crate's answer to a bad reference is an empty string —
/// silent data loss where Java fails loudly.
pub fn java_replacement_to_rust(
    replacement: &str,
    re: &regex::Regex,
) -> Result<String, String> {
    let group_count = re.captures_len().saturating_sub(1);
    let chars: Vec<char> = replacement.chars().collect();
    let mut out = String::with_capacity(replacement.len());
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            // Java's backslash escape: the next character is always literal.
            '\\' if i + 1 < chars.len() => {
                if chars[i + 1] == '$' {
                    out.push_str("$$");
                } else {
                    out.push(chars[i + 1]);
                }
                i += 2;
            }
            '\\' => return Err("character to be escaped is missing".to_string()),
            '$' if i + 1 < chars.len() && chars[i + 1] == '{' => {
                let close = chars[i + 2..]
                    .iter()
                    .position(|&c| c == '}')
                    .map(|p| i + 2 + p)
                    .ok_or_else(|| "Unclosed group name".to_string())?;
                let name: String = chars[i + 2..close].iter().collect();
                if !re.capture_names().flatten().any(|n| n == name) {
                    return Err(format!("No group with name {{{}}}", name));
                }
                out.push_str(&format!("${{{}}}", name));
                i = close + 1;
            }
            '$' if i + 1 < chars.len() && chars[i + 1].is_ascii_digit() => {
                let mut j = i + 1;
                // The first digit is always part of the reference; Java then
                // extends greedily only while the number is still a real group,
                // so with two groups `$12` is group 1 followed by a literal `2`.
                let mut num = chars[j] as usize - '0' as usize;
                j += 1;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    let next = num * 10 + (chars[j] as usize - '0' as usize);
                    if next > group_count {
                        break;
                    }
                    num = next;
                    j += 1;
                }
                if num > group_count {
                    return Err(format!("No group {}", num));
                }
                out.push_str(&format!("${{{}}}", num));
                i = j;
            }
            '$' if i + 1 < chars.len() => return Err("Illegal group reference".to_string()),
            '$' => return Err("Illegal group reference: group index is missing".to_string()),
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    Ok(out)
}

/// `java.util.regex.Pattern.quote` — wrap `s` so the whole string matches
/// literally. An embedded `\E` has to be broken out of the quoted region and
/// re-quoted, or it would end the region early.
pub fn java_pattern_quote(s: &str) -> String {
    if !s.contains("\\E") {
        return format!("\\Q{}\\E", s);
    }
    let mut out = String::from("\\Q");
    let mut rest = s;
    while let Some(idx) = rest.find("\\E") {
        out.push_str(&rest[..idx]);
        out.push_str("\\E\\\\E\\Q");
        rest = &rest[idx + 2..];
    }
    out.push_str(rest);
    out.push_str("\\E");
    out
}

/// `java.util.regex.Matcher.quoteReplacement` — escape every `\` and `$` so the
/// string is used verbatim as a replacement rather than read as group syntax.
pub fn java_quote_replacement(s: &str) -> String {
    if !s.contains('\\') && !s.contains('$') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 4);
    for c in s.chars() {
        if c == '\\' || c == '$' {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// True if a (Rust-translated) regex references a UTF-16 surrogate code point
/// (`\x{D800}`..`\x{DFFF}`). Java regexes match on code units so these are
/// legal, but Rust strings hold only scalar values — such a class can never
/// match a real char, so `String.matches` should yield false rather than throw
/// on the (unavoidable) compile error.
pub fn regex_references_surrogate(pattern: &str) -> bool {
    let bytes = pattern.as_bytes();
    let mut i = 0;
    while i + 3 < bytes.len() {
        if &bytes[i..i + 3] == b"\\x{" {
            let mut j = i + 3;
            let mut hex = String::new();
            while j < bytes.len() && bytes[j] != b'}' {
                hex.push(bytes[j] as char);
                j += 1;
            }
            if let Ok(v) = u32::from_str_radix(&hex, 16) {
                if (0xD800..=0xDFFF).contains(&v) {
                    return true;
                }
            }
            i = j;
        }
        i += 1;
    }
    false
}

pub fn handle_java_pattern(method: &str, args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    use regex::Regex;

    let object_regex = || -> String {
        if let CfmlValue::Struct(s) = object {
            s.get("__regex").map(|v| v.as_string()).unwrap_or_default()
        } else {
            String::new()
        }
    };
    let compile = |pattern: &str| -> Result<std::sync::Arc<Regex>, CfmlError> {
        java_cached_regex(pattern).map_err(|e| {
            CfmlError::runtime(format!(
                "java.util.regex.Pattern: invalid pattern [{}]: {}",
                pattern, e
            ))
        })
    };

    // Expose `java.util.regex.Pattern`'s public static compile-flag constants as
    // struct fields on the shim, so `pattern.CASE_INSENSITIVE` etc. resolve to
    // their JVM bit values (used e.g. by Mura/Masa resourceBundle.messageFormat:
    // `pattern.compile(re, pattern.CASE_INSENSITIVE)`).
    let add_flag_consts = |shim: &mut ValueMap| {
        for (name, bits) in [
            ("UNIX_LINES", 1),
            ("CASE_INSENSITIVE", 2),
            ("COMMENTS", 4),
            ("MULTILINE", 8),
            ("LITERAL", 16),
            ("DOTALL", 32),
            ("UNICODE_CASE", 64),
            ("CANON_EQ", 128),
            ("UNICODE_CHARACTER_CLASS", 256),
        ] {
            shim.insert(name.to_string(), CfmlValue::Int(bits));
        }
    };
    // Translate the subset of Java Pattern flags Rust's `regex` crate supports
    // into a leading inline-flag group. CASE_INSENSITIVE→(?i), MULTILINE→(?m),
    // DOTALL→(?s), COMMENTS→(?x). LITERAL escapes the whole pattern. Flags with
    // no Rust equivalent (UNIX_LINES, UNICODE_CASE, CANON_EQ) are ignored.
    let apply_flags = |regex: &str, flags: i64| -> String {
        if flags & 16 != 0 {
            // LITERAL: match the pattern verbatim.
            return regex::escape(regex);
        }
        let mut inline = String::new();
        if flags & 2 != 0 {
            inline.push('i');
        }
        if flags & 8 != 0 {
            inline.push('m');
        }
        if flags & 32 != 0 {
            inline.push('s');
        }
        if flags & 4 != 0 {
            inline.push('x');
        }
        if inline.is_empty() {
            regex.to_string()
        } else {
            format!("(?{}){}", inline, regex)
        }
    };

    match method {
        // createObject(...) with no pattern yet — an uncompiled Pattern handle.
        "init" => {
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.util.regex.pattern".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            add_flag_consts(&mut shim);
            Ok(CfmlValue::strukt(shim))
        }
        // Pattern.compile(regex[, flags]) — returns a compiled Pattern shim.
        "compile" => {
            let regex_str = args.first().map(|a| a.as_string()).unwrap_or_default();
            let flags = match args.get(1) {
                Some(CfmlValue::Int(n)) => *n,
                Some(other) => other.as_string().trim().parse::<i64>().unwrap_or(0),
                None => 0,
            };
            let regex_str = apply_flags(&java_regex_to_rust(&regex_str), flags);
            compile(&regex_str)?; // validate up front
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.util.regex.pattern".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert("__regex".to_string(), CfmlValue::string(regex_str));
            add_flag_consts(&mut shim);
            Ok(CfmlValue::strukt(shim))
        }
        // createObject("java","java.util.regex.Matcher") — a class handle. Only
        // the statics are reachable this way; a real Matcher comes from
        // Pattern.matcher(). Preside's EmailTemplateService takes exactly this
        // route to reach the static quoteReplacement.
        "__init_matcher" => {
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.util.regex.matcher".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            Ok(CfmlValue::strukt(shim))
        }
        // Statics. Callable on either class handle, as they are on the JVM.
        "quote" => Ok(CfmlValue::string(java_pattern_quote(
            &args.first().map(|a| a.as_string()).unwrap_or_default(),
        ))),
        "quotereplacement" => Ok(CfmlValue::string(java_quote_replacement(
            &args.first().map(|a| a.as_string()).unwrap_or_default(),
        ))),
        "pattern" | "tostring" => Ok(CfmlValue::string(object_regex())),
        // Pattern.matcher(input) — create a Matcher positioned before the first
        // match. find()/matches()/lookingAt() (handled inline in the VM so they
        // can write the advanced state back) populate the capture groups.
        "matcher" => {
            let regex_str = object_regex();
            // Share the caller's string rather than copying it: Preside scans a
            // whole rendered page this way (once per regex, every request).
            let input = match args.first() {
                Some(v @ CfmlValue::String(_)) => v.clone(),
                Some(other) => CfmlValue::string(other.as_string()),
                None => CfmlValue::string(String::new()),
            };
            let re = compile(&regex_str)?;
            let group_count = re.captures_len() as i64 - 1;
            let mut shim = ValueMap::default();
            shim.insert(
                "__java_class".to_string(),
                CfmlValue::string("java.util.regex.matcher".to_string()),
            );
            shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
            shim.insert("__regex".to_string(), CfmlValue::string(regex_str));
            shim.insert("__input".to_string(), input);
            shim.insert("__groupcount".to_string(), CfmlValue::Int(group_count));
            shim.insert("__matched".to_string(), CfmlValue::Bool(false));
            shim.insert("__findpos".to_string(), CfmlValue::Int(0));
            shim.insert("__findposchar".to_string(), CfmlValue::Int(0));
            shim.insert("__groups".to_string(), CfmlValue::array(Vec::new()));
            Ok(CfmlValue::strukt(shim))
        }
        // Matcher.group([n]) — group 0 is the whole match.
        "group" => {
            if let CfmlValue::Struct(s) = object {
                require_match(s)?;
                let idx = args
                    .first()
                    .and_then(|a| a.as_string().trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if let Some(CfmlValue::Array(groups)) = s.get("__groups") {
                    return Ok(groups.snapshot().get(idx).cloned().unwrap_or(CfmlValue::Null));
                }
            }
            Ok(CfmlValue::Null)
        }
        "groupcount" => {
            if let CfmlValue::Struct(s) = object {
                return Ok(s.get("__groupcount").unwrap_or(CfmlValue::Int(0)));
            }
            Ok(CfmlValue::Int(0))
        }
        // Matcher.regionStart() / regionEnd() — the bounds set by region(); the
        // whole input until then (and again after reset()).
        "regionstart" => {
            if let CfmlValue::Struct(s) = object {
                return Ok(s.get("__regionstart").unwrap_or(CfmlValue::Int(0)));
            }
            Ok(CfmlValue::Int(0))
        }
        "regionend" => {
            if let CfmlValue::Struct(s) = object {
                return Ok(match s.get("__regionend") {
                    Some(v) => v,
                    None => CfmlValue::Int(
                        s.get("__input").map(|v| cfml_common::utf16::unit_len(&v.as_str_cow())).unwrap_or(0) as i64,
                    ),
                });
            }
            Ok(CfmlValue::Int(0))
        }
        // Matcher.start([n]) / end([n]) — 0-based char offset of the most recent
        // match (or group n). Populated by `java_matcher_step` after find()/etc.
        "start" | "end" => {
            if let CfmlValue::Struct(s) = object {
                require_match(s)?;
                let group_arg = args.first().and_then(|a| a.as_string().trim().parse::<usize>().ok());
                let (single_key, group_key) = if method == "start" {
                    ("__start", "__startgroups")
                } else {
                    ("__end", "__endgroups")
                };
                return Ok(match group_arg {
                    None | Some(0) => s.get(single_key).unwrap_or(CfmlValue::Int(-1)),
                    Some(n) => {
                        if let Some(CfmlValue::Array(g)) = s.get(group_key) {
                            g.snapshot().get(n).cloned().unwrap_or(CfmlValue::Int(-1))
                        } else {
                            CfmlValue::Int(-1)
                        }
                    }
                });
            }
            Ok(CfmlValue::Int(-1))
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

/// Java's `group()`/`start()`/`end()` throw when there is no current match —
/// before the first find(), after one that failed, and after region()/reset().
/// (A group that did not take part in a SUCCESSFUL match is null / -1 instead.)
fn require_match(s: &cfml_common::dynamic::CfmlStruct) -> Result<(), CfmlError> {
    match s.get("__matched") {
        Some(CfmlValue::Bool(true)) => Ok(()),
        _ => Err(CfmlError::new(
            "No match found".to_string(),
            CfmlErrorType::Custom("java.lang.IllegalStateException".to_string()),
        )),
    }
}

/// Which matcher operation `java_matcher_step` performs.
pub enum MatchMode {
    /// `find()` — next non-overlapping match from the cursor; advances it.
    Find,
    /// `matches()` — the whole input must match; does not move the cursor.
    Matches,
    /// `lookingAt()` — match anchored at the start; does not move the cursor.
    LookingAt,
}

/// Advance a `java.util.regex.Matcher` shim one step. Returns
/// `(matched, updated_matcher)`: the updated struct carries the refreshed
/// `__groups`/`__matched` (and, for `Find`, the advanced cursor) and must be
/// written back to the matcher variable so a subsequent `group(n)` sees this
/// step's captures. `find()` resumes where the previous match ended, exactly
/// like Java's `Matcher.find()` — after an EMPTY match it moves on one
/// character — so `while (m.find())` terminates.
///
/// The cursor is a byte offset plus its char offset. This used to copy the
/// whole input out of the matcher on every step and find the next match with
/// `captures_iter(..).nth(k)`, rescanning from the start — a `while (m.find())`
/// loop was quadratic in matches and allocated the page size per call.
pub fn java_matcher_step(
    s: &cfml_common::dynamic::CfmlStruct,
    mode: MatchMode,
) -> Result<(bool, CfmlValue), CfmlError> {
    let regex_str = s.get("__regex").map(|v| v.as_string()).unwrap_or_default();
    let input_v = s.get("__input").unwrap_or(CfmlValue::Null);
    let input = input_v.as_str_cow();
    let input: &str = &input;
    let re = java_cached_regex(&regex_str).map_err(|e| {
        CfmlError::runtime(format!(
            "java.util.regex.Matcher: invalid pattern [{}]: {}",
            regex_str, e
        ))
    })?;

    let int_key = |k: &str| -> i64 {
        match s.get(k) {
            Some(CfmlValue::Int(n)) => n,
            Some(v) => v.as_string().trim().parse::<i64>().unwrap_or(0),
            None => 0,
        }
    };
    // The region set by `region(start, end)` — the whole input by default.
    // Searching a SLICE of it gives Java's default bounds for free: anchoring
    // (`^`/`$` match at the region edges) and opaque (`\b` cannot see past
    // them). Match offsets come back relative to the slice; `abs` restores them.
    let (region_byte, region_char) = match s.get("__regionstartbyte") {
        Some(_) => (int_key("__regionstartbyte").max(0) as usize, int_key("__regionstart").max(0)),
        None => (0, 0),
    };
    let region_end_byte = match s.get("__regionendbyte") {
        Some(_) => int_key("__regionendbyte").max(0) as usize,
        None => input.len(),
    };
    let region = input
        .get(region_byte..region_end_byte.min(input.len()))
        .unwrap_or("");
    let abs = |rel: usize| region_byte + rel;

    let (from_byte, from_char) = match mode {
        MatchMode::Find => {
            let at = int_key("__findpos").max(0) as usize;
            if at < region_byte {
                (region_byte, region_char)
            } else {
                (at, int_key("__findposchar").max(0))
            }
        }
        _ => (region_byte, region_char),
    };

    let caps = match mode {
        MatchMode::Find => {
            let rel = from_byte - region_byte;
            if rel > region.len() || !region.is_char_boundary(rel) {
                None
            } else {
                re.captures_at(region, rel)
            }
        }
        MatchMode::Matches => re
            .captures(region)
            .filter(|c| c.get(0).map(|m| m.start() == 0 && m.end() == region.len()).unwrap_or(false)),
        MatchMode::LookingAt => re
            .captures(region)
            .filter(|c| c.get(0).map(|m| m.start() == 0).unwrap_or(false)),
    };

    let mut ns = s.snapshot();
    let matched = caps.is_some();
    // Byte offset → the (0-based) char offset Java's Matcher reports. Every
    // offset of a match lies at or after the search start, so count from there.
    let char_off = |byte: usize| -> i64 {
        if byte >= from_byte {
            from_char + cfml_common::utf16::unit_len(&input[from_byte..byte]) as i64
        } else {
            cfml_common::utf16::unit_len(&input[..byte]) as i64
        }
    };
    let groups: Vec<CfmlValue> = match &caps {
        Some(caps) => (0..re.captures_len())
            .map(|i| {
                caps.get(i)
                    .map(|m| CfmlValue::string(m.as_str().to_string()))
                    .unwrap_or(CfmlValue::Null)
            })
            .collect(),
        None => Vec::new(),
    };
    // Stash per-group start/end char offsets so Matcher.start([n])/end([n]) can
    // read them. Group 0 is the whole match; -1 marks an unmatched group (Java
    // semantics). On no-match the arrays are empty and start()/end() return -1.
    let (start_groups, end_groups): (Vec<CfmlValue>, Vec<CfmlValue>) = match &caps {
        Some(caps) => (0..re.captures_len())
            .map(|i| match caps.get(i) {
                Some(m) => (
                    CfmlValue::Int(char_off(abs(m.start()))),
                    CfmlValue::Int(char_off(abs(m.end()))),
                ),
                None => (CfmlValue::Int(-1), CfmlValue::Int(-1)),
            })
            .unzip(),
        None => (Vec::new(), Vec::new()),
    };
    let group0_start = start_groups.first().cloned().unwrap_or(CfmlValue::Int(-1));
    let group0_end = end_groups.first().cloned().unwrap_or(CfmlValue::Int(-1));
    ns.insert("__matched".to_string(), CfmlValue::Bool(matched));
    ns.insert("__groups".to_string(), CfmlValue::array(groups));
    ns.insert("__start".to_string(), group0_start);
    ns.insert("__end".to_string(), group0_end);
    ns.insert("__startgroups".to_string(), CfmlValue::array(start_groups));
    ns.insert("__endgroups".to_string(), CfmlValue::array(end_groups));
    if let (MatchMode::Find, Some(caps)) = (&mode, &caps) {
        let m = caps.get(0).expect("group 0 always participates");
        let (mut next_byte, mut next_char) = (abs(m.end()), char_off(abs(m.end())));
        if m.start() == m.end() {
            // Java: after an empty match the next search starts one char on.
            match region[m.end()..].chars().next() {
                Some(c) => {
                    next_byte += c.len_utf8();
                    next_char += cfml_common::utf16::unit_len(c.encode_utf8(&mut [0u8; 4])) as i64;
                }
                None => next_byte += 1, // past the end: the next find() fails
            }
        }
        ns.insert("__findpos".to_string(), CfmlValue::Int(next_byte as i64));
        ns.insert("__findposchar".to_string(), CfmlValue::Int(next_char));
    }
    Ok((matched, CfmlValue::strukt(ns)))
}

/// `Matcher.region(start, end)` and `Matcher.reset([input])`. Both return the
/// matcher itself, discard the current match and rewind the cursor to the
/// region start, so — like `find()` — the VM writes the result back to the
/// matcher variable. `region` bounds every later find()/matches()/lookingAt()
/// to `[start, end)` (0-based char offsets, as Java reports them); `reset`
/// lifts the region again and, given an argument, swaps in a new input.
pub fn java_matcher_reset(
    s: &cfml_common::dynamic::CfmlStruct,
    method: &str,
    args: &[CfmlValue],
) -> Result<CfmlValue, CfmlError> {
    let mut ns = s.snapshot();
    if method == "region" {
        let input_v = s.get("__input").unwrap_or(CfmlValue::Null);
        let input = input_v.as_str_cow();
        let len = cfml_common::utf16::unit_len(&input) as i64;
        let arg = |i: usize| -> i64 {
            match args.get(i) {
                Some(CfmlValue::Int(n)) => *n,
                Some(CfmlValue::Double(d)) => *d as i64,
                Some(v) => v.as_string().trim().parse::<f64>().map(|d| d as i64).unwrap_or(-1),
                None => -1,
            }
        };
        let (start, end) = (arg(0), arg(1));
        // Java's own checks, in Java's order, with Java's (terse) messages.
        let oob = |msg: &str| {
            CfmlError::new(
                msg.to_string(),
                CfmlErrorType::Custom("java.lang.IndexOutOfBoundsException".to_string()),
            )
        };
        if start < 0 || start > len {
            return Err(oob("start"));
        }
        if end < 0 || end > len {
            return Err(oob("end"));
        }
        if start > end {
            return Err(oob("start > end"));
        }
        let byte_at = |c: i64| -> i64 {
            cfml_common::utf16::unit_to_byte(&input, c as usize) as i64
        };
        let (start_byte, end_byte) = (byte_at(start), byte_at(end));
        ns.insert("__regionstart".to_string(), CfmlValue::Int(start));
        ns.insert("__regionend".to_string(), CfmlValue::Int(end));
        ns.insert("__regionstartbyte".to_string(), CfmlValue::Int(start_byte));
        ns.insert("__regionendbyte".to_string(), CfmlValue::Int(end_byte));
        ns.insert("__findpos".to_string(), CfmlValue::Int(start_byte));
        ns.insert("__findposchar".to_string(), CfmlValue::Int(start));
    } else {
        if let Some(new_input) = args.first() {
            let new_input = match new_input {
                v @ CfmlValue::String(_) => v.clone(),
                other => CfmlValue::string(other.as_string()),
            };
            ns.insert("__input".to_string(), new_input);
        }
        for k in ["__regionstart", "__regionend", "__regionstartbyte", "__regionendbyte"] {
            ns.shift_remove(k);
        }
        ns.insert("__findpos".to_string(), CfmlValue::Int(0));
        ns.insert("__findposchar".to_string(), CfmlValue::Int(0));
    }
    for k in ["__start", "__end", "__startgroups", "__endgroups"] {
        ns.shift_remove(k);
    }
    ns.insert("__matched".to_string(), CfmlValue::Bool(false));
    ns.insert("__groups".to_string(), CfmlValue::array(Vec::new()));
    Ok(CfmlValue::strukt(ns))
}

// ===============================================================
// Servlet bridge: getPageContext().getRequest() / .getResponse()
// ===============================================================
//
// On Lucee and Adobe CF the page context exposes live servlet request/
// response objects in EVERY execution context — even CLI/task contexts,
// where Lucee synthesizes them (getRequestURL() returns
// "http://localhost/index.cfm" with no real HTTP request in sight).
// Wheels builds request URLs through this exact chain
// (`GetPageContext().getRequest().getRequestURL()`), so the bridge must be
// non-null and method-faithful in both serve and CLI mode.
//
// We model Lucee's behaviour (real servlet objects with the full
// HttpServletRequest/Response surface) rather than BoxLang's narrower
// FakePageContext (whose getRequest()/getResponse() return the page context
// itself). For broad compatibility the page-context shim also forwards the
// request-side accessors BoxLang exposes directly (getRequestURL et al.),
// making the surface a superset of both engines.
//
// Request values are synthesized from the request's CGI scope when present
// (serve mode); absent in bare CLI, we fall back to Lucee's task-context
// defaults (localhost:80, /index.cfm, GET, http). The response side is
// dispatched in `lib.rs` (it mutates `self.response_status` /
// `self.response_headers` so setStatus()/setHeader() are faithful in serve
// mode, not no-ops).

pub const SERVLET_PAGE_CONTEXT_CLASS: &str = "lucee.runtime.pagecontextimpl";
pub const SERVLET_REQUEST_CLASS: &str = "lucee.runtime.net.http.httpservletrequestwrap";
pub const SERVLET_RESPONSE_CLASS: &str = "lucee.runtime.net.http.httpservletresponsedummy";

/// Build the `HttpServletRequest` shim returned by getPageContext().getRequest().
/// `cgi` is the request's CGI scope (serve mode) or `None` in bare CLI.
pub fn build_servlet_request_shim(cgi: Option<&ValueMap>) -> CfmlValue {
    let nonempty = |k: &str| {
        cgi.and_then(|c| c.get(k))
            .map(|v| v.as_string())
            .filter(|s| !s.is_empty())
    };
    let server_name = nonempty("server_name").unwrap_or_else(|| "localhost".to_string());
    let port: i64 = nonempty("server_port")
        .and_then(|s| s.parse().ok())
        .unwrap_or(80);
    let method = nonempty("request_method").unwrap_or_else(|| "GET".to_string());
    let script = nonempty("script_name").unwrap_or_else(|| "/index.cfm".to_string());
    let query = cgi
        .and_then(|c| c.get("query_string"))
        .map(|v| v.as_string())
        .unwrap_or_default();
    let remote = nonempty("remote_addr").unwrap_or_else(|| "127.0.0.1".to_string());
    let secure = cgi
        .and_then(|c| c.get("https"))
        .map(|v| v.as_string().eq_ignore_ascii_case("on"))
        .unwrap_or(false);
    let scheme = if secure { "https" } else { "http" };
    // Lucee omits the port from getRequestURL() when it is the scheme default.
    let port_part = if (!secure && port == 80) || (secure && port == 443) {
        String::new()
    } else {
        format!(":{}", port)
    };
    let request_url = format!("{}://{}{}{}", scheme, server_name, port_part, script);
    let content_type = nonempty("content_type");

    let mut s = ValueMap::default();
    s.insert("__java_shim".to_string(), CfmlValue::Bool(true));
    s.insert(
        "__java_class".to_string(),
        CfmlValue::string(SERVLET_REQUEST_CLASS.to_string()),
    );
    s.insert("__req_url".to_string(), CfmlValue::string(request_url));
    s.insert("__req_uri".to_string(), CfmlValue::string(script.clone()));
    s.insert("__req_query".to_string(), CfmlValue::string(query));
    s.insert("__req_method".to_string(), CfmlValue::string(method));
    s.insert("__req_scheme".to_string(), CfmlValue::string(scheme.to_string()));
    s.insert("__req_server_name".to_string(), CfmlValue::string(server_name));
    s.insert("__req_server_port".to_string(), CfmlValue::Int(port));
    s.insert("__req_servlet_path".to_string(), CfmlValue::string(script));
    s.insert("__req_remote_addr".to_string(), CfmlValue::string(remote));
    s.insert("__req_secure".to_string(), CfmlValue::Bool(secure));
    s.insert(
        "__req_content_type".to_string(),
        content_type.map(CfmlValue::string).unwrap_or(CfmlValue::Null),
    );
    // Retain the CGI snapshot so getHeader(name) can resolve http_* keys.
    if let Some(c) = cgi {
        s.insert("__req_cgi".to_string(), CfmlValue::strukt(c.clone()));
    }
    CfmlValue::strukt(s)
}

/// Build the `HttpServletResponse` shim. State lives on the VM
/// (`response_status`/`response_headers`); the shim itself is just a marker
/// dispatched in `lib.rs`.
pub fn build_servlet_response_shim() -> CfmlValue {
    let mut s = ValueMap::default();
    s.insert("__java_shim".to_string(), CfmlValue::Bool(true));
    s.insert(
        "__java_class".to_string(),
        CfmlValue::string(SERVLET_RESPONSE_CLASS.to_string()),
    );
    CfmlValue::strukt(s)
}

/// Build the page-context shim returned by getPageContext().
pub fn build_page_context_shim(cgi: Option<&ValueMap>) -> CfmlValue {
    let mut s = ValueMap::default();
    s.insert("__java_shim".to_string(), CfmlValue::Bool(true));
    s.insert(
        "__java_class".to_string(),
        CfmlValue::string(SERVLET_PAGE_CONTEXT_CLASS.to_string()),
    );
    s.insert("__pc_request".to_string(), build_servlet_request_shim(cgi));
    s.insert("__pc_response".to_string(), build_servlet_response_shim());
    CfmlValue::strukt(s)
}

/// Dispatch a method call on the `HttpServletRequest` shim. Read-only: every
/// value was synthesized at construction time, so this needs no VM access.
pub fn handle_servlet_request(method: &str, args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    let s = match object {
        CfmlValue::Struct(s) => s,
        _ => return Ok(CfmlValue::Null),
    };
    let get = |k: &str| s.get(k).unwrap_or(CfmlValue::Null);
    Ok(match method {
        "getrequesturl" => get("__req_url"),
        "getrequesturi" => get("__req_uri"),
        "getquerystring" => get("__req_query"),
        "getmethod" => get("__req_method"),
        "getscheme" => get("__req_scheme"),
        "getservername" => get("__req_server_name"),
        "getserverport" => get("__req_server_port"),
        "getservletpath" => get("__req_servlet_path"),
        "getremoteaddr" | "getremotehost" => get("__req_remote_addr"),
        "getcontenttype" => get("__req_content_type"),
        "issecure" => get("__req_secure"),
        "getprotocol" => CfmlValue::string("HTTP/1.1".to_string()),
        // Lucee serves apps at the context root, so contextPath is empty and
        // pathInfo is null for a plain script request.
        "getcontextpath" => CfmlValue::string(String::new()),
        "getpathinfo" => CfmlValue::Null,
        "getcharacterencoding" => CfmlValue::string("UTF-8".to_string()),
        "getlocaladdr" => get("__req_remote_addr"),
        "getlocalport" => get("__req_server_port"),
        "getheader" => {
            let name = args.first().map(|v| v.as_string()).unwrap_or_default();
            let key = format!("http_{}", name.to_lowercase().replace('-', "_"));
            match s.get("__req_cgi") {
                Some(CfmlValue::Struct(cgi)) => cgi.get(&key).unwrap_or(CfmlValue::Null),
                _ => CfmlValue::Null,
            }
        }
        // Unknown method: a non-null receiver is enough to keep call chains
        // alive; return null rather than throwing (matches a servlet getter
        // with no value).
        _ => CfmlValue::Null,
    })
}

// ============================================================================
// java.util.Locale / java.util.TimeZone / java.util.GregorianCalendar and the
// java.text.* date/number-formatting classes. ColdBox's cbi18n module
// (`models/i18n.cfc`) is a thin wrapper over these JVM classes; on a real JVM
// Lucee/ACF hand back the genuine objects, but RustCFML has no JVM, so we shim
// them. These are sufficient to construct + configure cbi18n at boot
// (`buildLocale()` calls Locale.getDefault()/init()/getAvailableLocales(), and
// the GregorianCalendar/DateFormatSymbols `.init(buildLocale())` chains must
// return a non-null receiver). Request-time date/number formatting is
// best-effort.
// ============================================================================

/// Build a base java-shim ValueMap flagged with the given (already-lowercase)
/// class name.
fn jshim(class: &str) -> ValueMap {
    let mut shim = ValueMap::default();
    shim.insert(
        "__java_class".to_string(),
        CfmlValue::string(class.to_string()),
    );
    shim.insert("__java_shim".to_string(), CfmlValue::Bool(true));
    shim
}

/// A reasonable subset of the locale ids the JVM ships from
/// `Locale.getAvailableLocales()`. cbi18n's `isValidLocale()` does
/// `listFind( arrayToList( getAvailableLocales() ), "<id>" )`, so the list must
/// contain the exact Java-style ids (e.g. `en_US`) it validates.
const AVAILABLE_LOCALES: &[&str] = &[
    "ar", "ar_AE", "ar_EG", "ar_SA", "bg", "bg_BG", "ca", "ca_ES", "cs", "cs_CZ", "da", "da_DK",
    "de", "de_AT", "de_CH", "de_DE", "el", "el_GR", "en", "en_AU", "en_CA", "en_GB", "en_IE",
    "en_IN", "en_NZ", "en_US", "en_ZA", "es", "es_AR", "es_ES", "es_MX", "et", "et_EE", "fi",
    "fi_FI", "fr", "fr_BE", "fr_CA", "fr_CH", "fr_FR", "he", "he_IL", "hi", "hi_IN", "hr", "hr_HR",
    "hu", "hu_HU", "id", "id_ID", "is", "is_IS", "it", "it_CH", "it_IT", "iw", "iw_IL", "ja",
    "ja_JP", "ko", "ko_KR", "lt", "lt_LT", "lv", "lv_LV", "nl", "nl_BE", "nl_NL", "no", "no_NO",
    "pl", "pl_PL", "pt", "pt_BR", "pt_PT", "ro", "ro_RO", "ru", "ru_RU", "sk", "sk_SK", "sl",
    "sl_SI", "sr", "sr_RS", "sv", "sv_SE", "th", "th_TH", "tr", "tr_TR", "uk", "uk_UA", "vi",
    "vi_VN", "zh", "zh_CN", "zh_HK", "zh_SG", "zh_TW",
];

fn locale_language_name(code: &str) -> &'static str {
    match code {
        "ar" => "Arabic",
        "bg" => "Bulgarian",
        "ca" => "Catalan",
        "cs" => "Czech",
        "da" => "Danish",
        "de" => "German",
        "el" => "Greek",
        "en" => "English",
        "es" => "Spanish",
        "et" => "Estonian",
        "fi" => "Finnish",
        "fr" => "French",
        "he" | "iw" => "Hebrew",
        "hi" => "Hindi",
        "hr" => "Croatian",
        "hu" => "Hungarian",
        "id" => "Indonesian",
        "is" => "Icelandic",
        "it" => "Italian",
        "ja" => "Japanese",
        "ko" => "Korean",
        "lt" => "Lithuanian",
        "lv" => "Latvian",
        "nl" => "Dutch",
        "no" => "Norwegian",
        "pl" => "Polish",
        "pt" => "Portuguese",
        "ro" => "Romanian",
        "ru" => "Russian",
        "sk" => "Slovak",
        "sl" => "Slovenian",
        "sr" => "Serbian",
        "sv" => "Swedish",
        "th" => "Thai",
        "tr" => "Turkish",
        "uk" => "Ukrainian",
        "vi" => "Vietnamese",
        "zh" => "Chinese",
        _ => "",
    }
}

/// ISO 639-2/T 3-letter language codes for the languages we tabulate (matching
/// `Locale.getISO3Language()`). Empty string => not tabulated.
fn locale_iso3_language(code: &str) -> &'static str {
    match code {
        "ar" => "ara",
        "bg" => "bul",
        "ca" => "cat",
        "cs" => "ces",
        "da" => "dan",
        "de" => "deu",
        "el" => "ell",
        "en" => "eng",
        "es" => "spa",
        "et" => "est",
        "fi" => "fin",
        "fr" => "fra",
        "he" => "heb",
        "iw" => "heb",
        "hi" => "hin",
        "hr" => "hrv",
        "hu" => "hun",
        "id" => "ind",
        "is" => "isl",
        "it" => "ita",
        "ja" => "jpn",
        "ko" => "kor",
        "lt" => "lit",
        "lv" => "lav",
        "nl" => "nld",
        "no" => "nor",
        "pl" => "pol",
        "pt" => "por",
        "ro" => "ron",
        "ru" => "rus",
        "sk" => "slk",
        "sl" => "slv",
        "sr" => "srp",
        "sv" => "swe",
        "th" => "tha",
        "tr" => "tur",
        "uk" => "ukr",
        "vi" => "vie",
        "zh" => "zho",
        _ => "",
    }
}

/// ISO 3166-1 alpha-3 country codes for the countries we tabulate (matching
/// `Locale.getISO3Country()`). Empty string => not tabulated.
fn locale_iso3_country(code: &str) -> &'static str {
    match code {
        "AU" => "AUS",
        "BR" => "BRA",
        "CA" => "CAN",
        "CH" => "CHE",
        "CN" => "CHN",
        "DE" => "DEU",
        "ES" => "ESP",
        "FR" => "FRA",
        "GB" => "GBR",
        "IE" => "IRL",
        "IN" => "IND",
        "IT" => "ITA",
        "JP" => "JPN",
        "KR" => "KOR",
        "MX" => "MEX",
        "NL" => "NLD",
        "NZ" => "NZL",
        "PT" => "PRT",
        "RU" => "RUS",
        "TW" => "TWN",
        "US" => "USA",
        "ZA" => "ZAF",
        _ => "",
    }
}

/// The server/JVM default locale. Java reads the `user.language`/`user.country`
/// system properties, which the JVM derives from the OS locale; we read the
/// POSIX `LC_ALL`/`LANG` environment the same way (e.g. `en_GB.UTF-8` → en/GB).
/// Falls back to `en`/`US` if unset.
fn default_locale_parts() -> (String, String) {
    let raw = std::env::var("LC_ALL")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("LANG").ok())
        .filter(|s| !s.is_empty())
        .unwrap_or_default();
    // Strip the `.charset`/`@modifier` suffix: `en_GB.UTF-8` → `en_GB`.
    let base = raw.split(['.', '@']).next().unwrap_or("").trim();
    if base.is_empty() || base.eq_ignore_ascii_case("C") || base.eq_ignore_ascii_case("POSIX") {
        return ("en".to_string(), "US".to_string());
    }
    let mut parts = base.split(['_', '-']);
    let lang = parts.next().unwrap_or("en").to_lowercase();
    let country = parts.next().unwrap_or("").to_uppercase();
    (lang, country)
}

fn locale_country_name(code: &str) -> &'static str {
    match code {
        "AU" => "Australia",
        "BR" => "Brazil",
        "CA" => "Canada",
        "CH" => "Switzerland",
        "CN" => "China",
        "DE" => "Germany",
        "ES" => "Spain",
        "FR" => "France",
        "GB" => "United Kingdom",
        "IE" => "Ireland",
        "IN" => "India",
        "IT" => "Italy",
        "JP" => "Japan",
        "KR" => "South Korea",
        "MX" => "Mexico",
        "NL" => "Netherlands",
        "NZ" => "New Zealand",
        "PT" => "Portugal",
        "RU" => "Russia",
        "TW" => "Taiwan",
        "US" => "United States",
        "ZA" => "South Africa",
        _ => "",
    }
}

/// Build a Locale instance shim carrying its language/country/variant and the
/// Java-style id (`en`, `en_US`, `en_US_POSIX`).
fn make_locale(lang: &str, country: &str, variant: &str) -> CfmlValue {
    let mut id = lang.to_string();
    if !country.is_empty() {
        id.push('_');
        id.push_str(country);
    }
    if !variant.is_empty() {
        // Java emits language_COUNTRY_VARIANT; if country is empty it uses a
        // double underscore, but cbi18n only feeds us 1-3 well-formed parts.
        id.push('_');
        id.push_str(variant);
    }
    let mut shim = jshim("java.util.locale");
    shim.insert("__locale_lang".to_string(), CfmlValue::string(lang.to_string()));
    shim.insert(
        "__locale_country".to_string(),
        CfmlValue::string(country.to_string()),
    );
    shim.insert(
        "__locale_variant".to_string(),
        CfmlValue::string(variant.to_string()),
    );
    shim.insert("__locale_id".to_string(), CfmlValue::string(id));
    CfmlValue::strukt(shim)
}

pub fn handle_java_locale(method: &str, args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    // Static factory methods first (callable on the class-ref shim).
    match method {
        "init" => {
            // createObject(...) → 0 args → class-ref shim.
            // new Locale(lang[,country[,variant]]) → instance.
            if args.is_empty() {
                return Ok(CfmlValue::strukt(jshim("java.util.locale")));
            }
            let lang = args.first().map(|v| v.as_string()).unwrap_or_default();
            let country = args.get(1).map(|v| v.as_string()).unwrap_or_default();
            let variant = args.get(2).map(|v| v.as_string()).unwrap_or_default();
            return Ok(make_locale(&lang, &country, &variant));
        }
        "getdefault" => {
            let (lang, country) = default_locale_parts();
            return Ok(make_locale(&lang, &country, ""));
        }
        "getavailablelocales" => {
            // Return real Locale shim objects (not strings): cbi18n's
            // isValidLocale() does arrayToList(...) for a listFind — and a
            // Locale shim stringifies to its id (see as_string) — while
            // getLocaleNames() calls `.getDisplayName()` on each element, so
            // they must be Locale objects, matching the JVM's Locale[].
            let arr: Vec<CfmlValue> = AVAILABLE_LOCALES
                .iter()
                .map(|id| {
                    let mut it = id.split('_');
                    let lang = it.next().unwrap_or("");
                    let country = it.next().unwrap_or("");
                    let variant = it.next().unwrap_or("");
                    make_locale(lang, country, variant)
                })
                .collect();
            return Ok(CfmlValue::array(arr));
        }
        "getisolanguages" => {
            let langs = [
                "ar", "bg", "ca", "cs", "da", "de", "el", "en", "es", "et", "fi", "fr", "he", "hi",
                "hr", "hu", "id", "is", "it", "ja", "ko", "lt", "lv", "nl", "no", "pl", "pt", "ro",
                "ru", "sk", "sl", "sr", "sv", "th", "tr", "uk", "vi", "zh",
            ];
            return Ok(CfmlValue::array(
                langs.iter().map(|s| CfmlValue::string(s.to_string())).collect(),
            ));
        }
        "getisocountries" => {
            let countries = [
                "AU", "BR", "CA", "CH", "CN", "DE", "ES", "FR", "GB", "IE", "IN", "IT", "JP", "KR",
                "MX", "NL", "NZ", "PT", "RU", "TW", "US", "ZA",
            ];
            return Ok(CfmlValue::array(
                countries.iter().map(|s| CfmlValue::string(s.to_string())).collect(),
            ));
        }
        _ => {}
    }
    // Instance getters.
    let s = match object {
        CfmlValue::Struct(s) => s,
        _ => return Ok(CfmlValue::Null),
    };
    let lang = s.get("__locale_lang").map(|v| v.as_string()).unwrap_or_default();
    let country = s.get("__locale_country").map(|v| v.as_string()).unwrap_or_default();
    let variant = s.get("__locale_variant").map(|v| v.as_string()).unwrap_or_default();
    let id = s.get("__locale_id").map(|v| v.as_string()).unwrap_or_default();
    Ok(match method {
        "getlanguage" => CfmlValue::string(lang),
        "getcountry" => CfmlValue::string(country),
        "getvariant" => CfmlValue::string(variant),
        "tostring" => CfmlValue::string(id),
        "getdisplaylanguage" => {
            let n = locale_language_name(&lang);
            CfmlValue::string(if n.is_empty() { lang } else { n.to_string() })
        }
        "getdisplaycountry" => {
            let n = locale_country_name(&country);
            CfmlValue::string(if n.is_empty() { country } else { n.to_string() })
        }
        "getdisplayname" => {
            let l = locale_language_name(&lang);
            let lname = if l.is_empty() { lang.clone() } else { l.to_string() };
            let c = locale_country_name(&country);
            if country.is_empty() || c.is_empty() {
                CfmlValue::string(lname)
            } else {
                CfmlValue::string(format!("{} ({})", lname, c))
            }
        }
        "getiso3language" => {
            let i = locale_iso3_language(&lang);
            CfmlValue::string(if i.is_empty() { lang } else { i.to_string() })
        }
        "getiso3country" => {
            let i = locale_iso3_country(&country);
            CfmlValue::string(if i.is_empty() { country } else { i.to_string() })
        }
        _ => CfmlValue::Null,
    })
}

pub fn handle_java_timezone(method: &str, args: Vec<CfmlValue>, object: &CfmlValue) -> CfmlResult {
    let make_tz = |id: &str| -> CfmlValue {
        let mut shim = jshim("java.util.timezone");
        shim.insert("__tz_id".to_string(), CfmlValue::string(id.to_string()));
        CfmlValue::strukt(shim)
    };
    match method {
        "init" => {
            // createObject → class-ref shim. Carry the LONG/SHORT static int
            // constants (TimeZone.LONG=1, TimeZone.SHORT=0) as fields so
            // `tz.LONG` property access resolves.
            let mut shim = jshim("java.util.timezone");
            shim.insert("long".to_string(), CfmlValue::Int(1));
            shim.insert("short".to_string(), CfmlValue::Int(0));
            return Ok(CfmlValue::strukt(shim));
        }
        "getdefault" => {
            // The JVM default is the host zone — the same one a DateFormat with
            // no setTimeZone() formats in. This read only $TZ and otherwise said
            // "UTC", so on a host with no $TZ it disagreed with the formatter.
            return Ok(make_tz(&crate::tz::system_tz_id()));
        }
        "gettimezone" => {
            let id = args.first().map(|v| v.as_string()).unwrap_or_else(|| "UTC".to_string());
            return Ok(make_tz(&id));
        }
        "getavailableids" => {
            let ids = [
                "UTC", "GMT", "Europe/London", "Europe/Paris", "Europe/Berlin", "America/New_York",
                "America/Chicago", "America/Denver", "America/Los_Angeles", "Asia/Tokyo",
                "Asia/Shanghai", "Asia/Kolkata", "Australia/Sydney",
            ];
            return Ok(CfmlValue::array(
                ids.iter().map(|s| CfmlValue::string(s.to_string())).collect(),
            ));
        }
        _ => {}
    }
    let s = match object {
        CfmlValue::Struct(s) => s,
        _ => return Ok(CfmlValue::Null),
    };
    let id = s.get("__tz_id").map(|v| v.as_string()).unwrap_or_else(|| "UTC".to_string());
    // These offset accessors used to return a hardcoded 0 for EVERY zone, so any
    // arithmetic built on them was silently wrong — `America/New_York` reported
    // a raw offset of 0 just like UTC. chrono-tz already backs the rest of the
    // engine's timezone support, so use it.
    use chrono::{Offset, TimeZone as _};
    use chrono_tz::OffsetComponents;
    let zone = crate::tz::resolve_tz(&id);
    // Instant to evaluate at: `getOffset(millis)` / `inDaylightTime(date)` take
    // one, everything else uses "now" (Java's getRawOffset is instant-independent
    // anyway, being the zone's STANDARD offset).
    let at_millis = args
        .first()
        .map(|a| a.as_string())
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());

    Ok(match method {
        "getid" => CfmlValue::string(id),
        "getdisplayname" => CfmlValue::string(id),
        "getrawoffset" | "getdstsavings" | "getoffset" | "usedaylighttime"
        | "indaylighttime" => {
            let Some(tz) = zone else {
                // Unknown id: Java's getTimeZone falls back to GMT, so 0 here is
                // correct rather than a silent lie.
                return Ok(match method {
                    "usedaylighttime" | "indaylighttime" => CfmlValue::Bool(false),
                    _ => CfmlValue::Int(0),
                });
            };
            let dt = chrono::Utc
                .timestamp_millis_opt(at_millis)
                .single()
                .unwrap_or_else(chrono::Utc::now);
            let off = tz.offset_from_utc_datetime(&dt.naive_utc());
            let base_ms = off.base_utc_offset().num_milliseconds();
            let dst_ms = off.dst_offset().num_milliseconds();
            match method {
                // Standard offset, excluding any DST adjustment.
                "getrawoffset" => CfmlValue::Int(base_ms),
                // The DST saving this zone applies (0 when not in DST).
                "getdstsavings" => CfmlValue::Int(dst_ms),
                // Total offset at the instant, DST included.
                "getoffset" => CfmlValue::Int(off.fix().local_minus_utc() as i64 * 1000),
                // `inDaylightTime` is about THIS instant; `useDaylightTime` asks
                // whether the zone observes DST at all — probe both solstices.
                "indaylighttime" => CfmlValue::Bool(dst_ms != 0),
                _ => {
                    let year = dt.naive_utc().date().format("%Y").to_string();
                    let probe = |md: &str| -> i64 {
                        chrono::NaiveDateTime::parse_from_str(
                            &format!("{year}-{md} 12:00:00"),
                            "%Y-%m-%d %H:%M:%S",
                        )
                        .map(|n| tz.offset_from_utc_datetime(&n).dst_offset().num_milliseconds())
                        .unwrap_or(0)
                    };
                    CfmlValue::Bool(probe("01-15") != 0 || probe("07-15") != 0)
                }
            }
        }
        _ => return Err(CfmlError::shim_unhandled(method)),
    })
}

/// Epoch millis via `cfml_common::clock`: `SystemTime::now()` panics on
/// wasm32, and these shims are compiled for the worker too.
fn now_millis() -> i64 {
    cfml_common::clock::now_unix_millis() as i64
}

/// Days in a given month, leap years included.
fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Absolute `Calendar.set(field, value)`. Returns `None` for a field this shim
/// does not model, so the caller can fail loudly rather than no-op.
fn set_calendar_field(
    dt: chrono::NaiveDateTime,
    field: i64,
    value: i64,
) -> Option<chrono::NaiveDateTime> {
    use chrono::{Datelike, Timelike};
    match field {
        1 => dt.with_year(value as i32),
        2 => dt.with_month0(value as u32), // MONTH is 0-based
        5 => dt.with_day(value as u32),
        6 => dt.with_ordinal(value as u32),
        10 => dt.with_hour((value % 12) as u32),
        11 => dt.with_hour(value as u32),
        12 => dt.with_minute(value as u32),
        13 => dt.with_second(value as u32),
        14 => Some(dt), // millisecond precision is carried by the instant itself
        _ => None,
    }
}

/// Java `Calendar` field constants. MONTH is 0-based (JANUARY == 0) — the classic
/// trap, and the reason `set`/`get` must not silently re-index it.
const CALENDAR_FIELDS: &[(&str, i64)] = &[
    ("ERA", 0),
    ("YEAR", 1),
    ("MONTH", 2),
    ("WEEK_OF_YEAR", 3),
    ("WEEK_OF_MONTH", 4),
    ("DATE", 5),
    ("DAY_OF_MONTH", 5),
    ("DAY_OF_YEAR", 6),
    ("DAY_OF_WEEK", 7),
    ("DAY_OF_WEEK_IN_MONTH", 8),
    ("AM_PM", 9),
    ("HOUR", 10),
    ("HOUR_OF_DAY", 11),
    ("MINUTE", 12),
    ("SECOND", 13),
    ("MILLISECOND", 14),
    ("ZONE_OFFSET", 15),
    ("DST_OFFSET", 16),
];

pub fn handle_java_gregoriancalendar(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    use chrono::{Datelike, NaiveDateTime, TimeZone as _, Timelike};

    // Read/write the instant this calendar carries.
    let cur_millis = || -> i64 {
        match object {
            CfmlValue::Struct(s) => s
                .get("__millis")
                .map(|v| v.as_string().trim().parse::<i64>().unwrap_or(0))
                .unwrap_or_else(now_millis),
            _ => now_millis(),
        }
    };
    // Calendar is a mutable object: set/add/roll change THIS instance in place
    // (they return void), so write through the shared handle like StringBuilder.
    let store = |ms: i64| {
        if let CfmlValue::Struct(s) = object {
            s.insert("__millis".to_string(), CfmlValue::Int(ms));
        }
    };
    let to_dt = |ms: i64| -> NaiveDateTime {
        chrono::Utc
            .timestamp_millis_opt(ms)
            .single()
            .unwrap_or_else(chrono::Utc::now)
            .naive_utc()
    };
    let to_ms = |dt: NaiveDateTime| -> i64 { dt.and_utc().timestamp_millis() };
    let argi = |i: usize| -> i64 {
        args.get(i)
            .map(|v| v.as_string().trim().parse::<i64>().unwrap_or(0))
            .unwrap_or(0)
    };

    match method {
        "init" => {
            let mut shim = jshim("java.util.gregoriancalendar");
            // Expose the field constants so `cal.YEAR` / `Calendar.MONTH` resolve
            // as property reads.
            for (name, v) in CALENDAR_FIELDS {
                shim.insert(name.to_ascii_lowercase(), CfmlValue::Int(*v));
            }
            // `new GregorianCalendar(y, m, d[, h, mi, s])` — month 0-based.
            let millis = if args.len() >= 3 {
                chrono::NaiveDate::from_ymd_opt(
                    argi(0) as i32,
                    (argi(1) + 1) as u32,
                    argi(2) as u32,
                )
                .and_then(|d| {
                    d.and_hms_opt(argi(3) as u32, argi(4) as u32, argi(5) as u32)
                })
                .map(to_ms)
                .unwrap_or_else(now_millis)
            } else {
                now_millis()
            };
            shim.insert("__millis".to_string(), CfmlValue::Int(millis));
            Ok(CfmlValue::strukt(shim))
        }
        // set/add/roll/get were all missing, so they fell through and did
        // NOTHING: the calendar never moved and get() returned null, while the
        // caller believed it had built a date.
        "set" | "add" | "roll" | "get" => {
            let dt = to_dt(cur_millis());
            // `set(y, m, d[, h, mi, s])` — the multi-arg form, month 0-based.
            if method == "set" && args.len() >= 3 {
                let built = chrono::NaiveDate::from_ymd_opt(
                    argi(0) as i32,
                    (argi(1) + 1) as u32,
                    argi(2) as u32,
                )
                .and_then(|d| d.and_hms_opt(argi(3) as u32, argi(4) as u32, argi(5) as u32));
                return match built {
                    Some(b) => {
                        store(to_ms(b));
                        Ok(CfmlValue::Null)
                    }
                    None => Err(CfmlError::runtime(
                        "GregorianCalendar.set: invalid date components".to_string(),
                    )),
                };
            }

            let field = argi(0);
            let amount = argi(1);
            // Read a field.
            if method == "get" {
                let v: i64 = match field {
                    0 => 1,                                    // ERA (AD)
                    1 => dt.year() as i64,                     // YEAR
                    2 => dt.month() as i64 - 1,                // MONTH (0-based)
                    3 => dt.iso_week().week() as i64,          // WEEK_OF_YEAR
                    4 => ((dt.day() as i64 - 1) / 7) + 1,      // WEEK_OF_MONTH
                    5 => dt.day() as i64,                      // DATE/DAY_OF_MONTH
                    6 => dt.ordinal() as i64,                  // DAY_OF_YEAR
                    // DAY_OF_WEEK: Java is 1=Sunday..7=Saturday.
                    7 => (dt.weekday().num_days_from_sunday() as i64) + 1,
                    8 => ((dt.day() as i64 - 1) / 7) + 1,      // DAY_OF_WEEK_IN_MONTH
                    9 => i64::from(dt.hour() >= 12),           // AM_PM
                    10 => (dt.hour() % 12) as i64,             // HOUR (12h)
                    11 => dt.hour() as i64,                    // HOUR_OF_DAY
                    12 => dt.minute() as i64,
                    13 => dt.second() as i64,
                    14 => (cur_millis().rem_euclid(1000)) as i64,
                    15 | 16 => 0, // ZONE_OFFSET / DST_OFFSET: this shim is UTC
                    _ => {
                        return Err(CfmlError::runtime(format!(
                            "GregorianCalendar.get: unsupported field {}",
                            field
                        )))
                    }
                };
                return Ok(CfmlValue::Int(v));
            }

            // add(field, amount) carries into larger fields; roll(field, amount)
            // wraps WITHIN the field and leaves the others alone.
            let rolling = method == "roll";
            let new_dt = match field {
                1 => {
                    // YEAR
                    let y = if rolling { dt.year() + amount as i32 } else { dt.year() + amount as i32 };
                    dt.with_year(y)
                }
                2 => {
                    // MONTH
                    let total = dt.month0() as i64 + amount;
                    if rolling {
                        dt.with_month0(total.rem_euclid(12) as u32)
                    } else {
                        let y = dt.year() + (total.div_euclid(12)) as i32;
                        dt.with_month0(total.rem_euclid(12) as u32)
                            .and_then(|d| d.with_year(y))
                    }
                }
                5 | 6 => {
                    // DATE / DAY_OF_YEAR
                    if rolling {
                        let dim = days_in_month(dt.year(), dt.month());
                        let d0 = dt.day0() as i64 + amount;
                        dt.with_day0(d0.rem_euclid(dim as i64) as u32)
                    } else {
                        Some(dt + chrono::Duration::days(amount))
                    }
                }
                10 | 11 => {
                    if rolling {
                        let h = dt.hour() as i64 + amount;
                        dt.with_hour(h.rem_euclid(24) as u32)
                    } else {
                        Some(dt + chrono::Duration::hours(amount))
                    }
                }
                12 => {
                    if rolling {
                        let m = dt.minute() as i64 + amount;
                        dt.with_minute(m.rem_euclid(60) as u32)
                    } else {
                        Some(dt + chrono::Duration::minutes(amount))
                    }
                }
                13 => {
                    if rolling {
                        let s = dt.second() as i64 + amount;
                        dt.with_second(s.rem_euclid(60) as u32)
                    } else {
                        Some(dt + chrono::Duration::seconds(amount))
                    }
                }
                14 => Some(dt + chrono::Duration::milliseconds(amount)),
                3 => Some(dt + chrono::Duration::weeks(amount)),
                _ => {
                    return Err(CfmlError::runtime(format!(
                        "GregorianCalendar.{}: unsupported field {}",
                        method, field
                    )))
                }
            };
            // `set(field, value)` is absolute, not relative — handle it here
            // because it shares the field decoding above.
            let final_dt = if method == "set" {
                match set_calendar_field(dt, field, amount) {
                    Some(d) => Some(d),
                    None => {
                        return Err(CfmlError::runtime(format!(
                            "GregorianCalendar.set: unsupported field {}",
                            field
                        )))
                    }
                }
            } else {
                new_dt
            };
            match final_dt {
                Some(d) => {
                    store(to_ms(d));
                    Ok(CfmlValue::Null)
                }
                None => Err(CfmlError::runtime(format!(
                    "GregorianCalendar.{}: result is not a valid date",
                    method
                ))),
            }
        }
        "settime" => {
            // Takes a java.util.Date — a CFML date, a Date shim — or bare epoch
            // millis. (`cal.setTime(now())` used to read the date as 0.)
            let ms = match args.first() {
                Some(CfmlValue::DateTime(d)) => d.epoch_millis(),
                Some(CfmlValue::Struct(s)) => s
                    .get("__millis")
                    .map(|v| v.as_string().trim().parse::<i64>().unwrap_or(0))
                    .unwrap_or(0),
                Some(other) => other.as_string().trim().parse::<i64>().unwrap_or(0),
                None => now_millis(),
            };
            store(ms);
            Ok(CfmlValue::Null)
        }
        "settimeinmillis" => {
            store(argi(0));
            Ok(CfmlValue::Null)
        }
        "gettime" => {
            // Returns a java.util.Date. Reuse the Date shim shape (`__millis`).
            let millis = match object {
                CfmlValue::Struct(s) => {
                    s.get("__millis").map(|v| v.as_string().parse::<i64>().unwrap_or(0)).unwrap_or(0)
                }
                _ => now_millis(),
            };
            let mut shim = jshim("java.util.date");
            shim.insert("__millis".to_string(), CfmlValue::Int(millis));
            Ok(CfmlValue::strukt(shim))
        }
        "gettimeinmillis" => match object {
            CfmlValue::Struct(s) => Ok(s.get("__millis").unwrap_or(CfmlValue::Int(now_millis()))),
            _ => Ok(CfmlValue::Int(now_millis())),
        },
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

pub fn handle_java_dateformatsymbols(
    method: &str,
    _args: Vec<CfmlValue>,
    _object: &CfmlValue,
) -> CfmlResult {
    let arr = |items: &[&str]| {
        CfmlValue::array(items.iter().map(|s| CfmlValue::string(s.to_string())).collect())
    };
    match method {
        "init" => Ok(CfmlValue::strukt(jshim("java.text.dateformatsymbols"))),
        "getmonths" => Ok(arr(&[
            "January", "February", "March", "April", "May", "June", "July", "August", "September",
            "October", "November", "December", "",
        ])),
        "getshortmonths" => Ok(arr(&[
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec", "",
        ])),
        "getweekdays" => Ok(arr(&[
            "", "Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday",
        ])),
        "getshortweekdays" => {
            Ok(arr(&["", "Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]))
        }
        "getampmstrings" => Ok(arr(&["AM", "PM"])),
        "geteras" => Ok(arr(&["BC", "AD"])),
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

pub fn handle_java_decimalformatsymbols(
    method: &str,
    _args: Vec<CfmlValue>,
    _object: &CfmlValue,
) -> CfmlResult {
    // cbi18n calls `.toString()` on each returned symbol; we return Strings, and
    // String.toString() is the identity, so the chain works.
    let s = |t: &str| Ok(CfmlValue::string(t.to_string()));
    match method {
        "init" => Ok(CfmlValue::strukt(jshim("java.text.decimalformatsymbols"))),
        "getpercent" => s("%"),
        "getminussign" => s("-"),
        "getcurrencysymbol" => s("$"),
        "getinternationalcurrencysymbol" => s("USD"),
        "getmonetarydecimalseparator" | "getdecimalseparator" => s("."),
        "getgroupingseparator" => s(","),
        "getexponentseparator" => s("E"),
        "getpermill" => s("\u{2030}"),
        "getplussign" => s("+"),
        "getzerodigit" => s("0"),
        "getinfinity" => s("\u{221e}"),
        "getnan" => s("NaN"),
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

/// `java.text.DecimalFormat` — pattern-based number formatting.
/// `createObject("java","java.text.DecimalFormat").init("0.##").format(n)`.
///
/// Supports the pattern vocabulary that real CFML code uses: `0` (a digit
/// position that always prints), `#` (one that prints only when significant),
/// `,` (grouping), `.` (the decimal separator), `%` (scale by 100 and append),
/// and a literal prefix/suffix outside the number pattern. Locale-specific
/// separators, scientific notation (`E`), per-mille (`\u{2030}`) and the
/// positive;negative two-pattern form are NOT applied — see docs/known-issues.md.
///
/// Half-EVEN rounding, matching java.text.DecimalFormat's documented default
/// (`RoundingMode.HALF_EVEN`) rather than the half-up most people expect: 0.125
/// at two decimals is "0.12" on both.
pub fn handle_java_decimalformat(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    let pattern_of = |o: &CfmlValue| -> String {
        if let CfmlValue::Struct(s) = o {
            if let Some(p) = s.get("__df_pattern") {
                return p.as_string();
            }
        }
        String::new()
    };
    let make = |pattern: String| {
        let mut shim = jshim("java.text.decimalformat");
        shim.insert("__df_pattern".to_string(), CfmlValue::string(pattern));
        CfmlValue::strukt(shim)
    };
    match method {
        "init" => {
            if args.is_empty() {
                return Ok(CfmlValue::strukt(jshim("java.text.decimalformat")));
            }
            Ok(make(args[0].as_string()))
        }
        // java.text mutates the receiver and returns void. The shim is a struct
        // with a shared backing, so writing the key IS the in-place mutation —
        // returning a fresh shim instead left the caller's formatter on its old
        // pattern, silently.
        "applypattern" | "applylocalizedpattern" => {
            let pattern = args.first().map(|v| v.as_string()).unwrap_or_default();
            if let CfmlValue::Struct(s) = object {
                s.insert("__df_pattern".to_string(), CfmlValue::string(pattern));
                return Ok(CfmlValue::Null);
            }
            Ok(make(pattern))
        }
        "topattern" | "tolocalizedpattern" => Ok(CfmlValue::string(pattern_of(object))),
        "format" => {
            let pattern = {
                let p = pattern_of(object);
                if p.is_empty() {
                    // A bare class-ref receiver formats with Java's default
                    // pattern (grouping on, up to 3 decimals).
                    "#,##0.###".to_string()
                } else {
                    p
                }
            };
            let n = args
                .first()
                .map(|v| v.as_string().trim().parse::<f64>().unwrap_or(0.0))
                .unwrap_or(0.0);
            Ok(CfmlValue::string(format_decimal_pattern(&pattern, n)))
        }
        // Only the accessors whose answer we can state truthfully from the
        // pattern. Anything else (rounding mode, currency, symbol swaps) would
        // be a guess, so it reports unhandled rather than a plausible default.
        "getmaximumfractiondigits" => Ok(CfmlValue::Int(
            decimal_fraction_bounds(&pattern_of(object)).1 as i64,
        )),
        "getminimumfractiondigits" => Ok(CfmlValue::Int(
            decimal_fraction_bounds(&pattern_of(object)).0 as i64,
        )),
        "isgroupingused" => Ok(CfmlValue::Bool(pattern_of(object).contains(','))),
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

/// `(minimum, maximum)` fraction digits a DecimalFormat pattern asks for:
/// `0` positions after the decimal point are required, `#` positions optional.
fn decimal_fraction_bounds(pattern: &str) -> (usize, usize) {
    let body = decimal_pattern_body(pattern).1;
    match body.split_once('.') {
        Some((_, frac)) => (
            frac.chars().filter(|c| *c == '0').count(),
            frac.chars().filter(|c| *c == '0' || *c == '#').count(),
        ),
        None => (0, 0),
    }
}

/// Split a pattern into `(prefix, number-body, suffix)`. The body is the run of
/// pattern characters (`0 # , .`); anything either side is a literal.
fn decimal_pattern_body(pattern: &str) -> (String, String, String) {
    let is_body = |c: char| matches!(c, '0' | '#' | ',' | '.');
    let start = pattern.find(is_body).unwrap_or(pattern.len());
    let end = pattern.rfind(is_body).map(|i| i + 1).unwrap_or(start);
    (
        pattern[..start].to_string(),
        pattern[start..end].to_string(),
        pattern[end..].to_string(),
    )
}

/// Render `value` under a DecimalFormat `pattern`.
///
/// Rounding is delegated to Rust's float formatter, which converts the EXACT
/// binary value and breaks a true tie to even — which is what java.text does.
/// Scaling by a power of ten and rounding the product does NOT work: `0.005 *
/// 100` rounds to exactly `0.5` in f64, losing the fact that 0.005 is really a
/// hair above it, so `0.005` at two decimals came out `0.00` where java.text
/// gives `0.01`. (`0.125` IS exactly representable, so it is a real tie and
/// correctly goes to the even `0.12` on both.)
fn format_decimal_pattern(pattern: &str, value: f64) -> String {
    let (prefix, body, suffix) = decimal_pattern_body(pattern);
    // `%` anywhere in the literal parts scales by 100, as java.text does.
    let percent = prefix.contains('%') || suffix.contains('%');
    let value = if percent { value * 100.0 } else { value };

    let (min_frac, max_frac) = match body.split_once('.') {
        Some((_, frac)) => (
            frac.chars().filter(|c| *c == '0').count(),
            frac.chars().filter(|c| *c == '0' || *c == '#').count(),
        ),
        None => (0, 0),
    };
    let int_pattern = body.split('.').next().unwrap_or("");
    let min_int = int_pattern.chars().filter(|c| *c == '0').count();
    // The GROUP SIZE comes from the pattern, not a fixed 3: java.text uses the
    // digit positions after the LAST comma, so `#,#0.00` groups by TWO and
    // formats 1234567.891 as "1,23,45,67.89" (the Indian lakh/crore grouping is
    // written exactly this way). Verified against a real java.text.DecimalFormat.
    let group_size = match int_pattern.rfind(',') {
        Some(i) => int_pattern[i + 1..]
            .chars()
            .filter(|c| *c == '0' || *c == '#')
            .count(),
        None => 0,
    };
    let grouping = group_size > 0;

    let negative = value < 0.0;
    let rendered = format!("{:.*}", max_frac, value.abs());
    let (mut int_str, frac_src) = match rendered.split_once('.') {
        Some((i, f)) => (i.to_string(), f.to_string()),
        None => (rendered, String::new()),
    };
    // `#` positions drop trailing zeros; `0` positions keep them.
    let mut frac_str = frac_src;
    while frac_str.len() > min_frac && frac_str.ends_with('0') {
        frac_str.pop();
    }

    while int_str.len() < min_int {
        int_str.insert(0, '0');
    }
    // NB no leading-zero suppression: `#.##` of 0.5 is "0.5" in java.text, not
    // ".5" — an all-`#` integer pattern still prints the units digit.
    if grouping && int_str.len() > group_size {
        let mut grouped = String::new();
        for (i, c) in int_str.chars().enumerate() {
            if i > 0 && (int_str.len() - i) % group_size == 0 {
                grouped.push(',');
            }
            grouped.push(c);
        }
        int_str = grouped;
    }

    let mut out = String::new();
    if negative {
        out.push('-');
    }
    out.push_str(&prefix);
    out.push_str(&int_str);
    if !frac_str.is_empty() {
        out.push('.');
        out.push_str(&frac_str);
    }
    out.push_str(&suffix);
    out
}

/// `java.text.MessageFormat` — locale-aware message templating with `{index}`
/// argument placeholders (optionally `{index,number[,style]}` / `{index,date}` /
/// `{index,time}`). Mura/Masa's `resourceBundle.formatRB()` builds one via
/// `msgFormat.init(pattern, locale)` then calls `.format(argsArray)`.
///
/// Supported: positional substitution, MessageFormat quoting (`'text'` is
/// literal, `''` is a literal apostrophe), and the `number` format type with
/// `integer`/`percent`/`currency` sub-styles. `date`/`time`/`choice` types
/// fall back to the value's plain string form (rarely used in resource
/// bundles). Grouping uses the en-style comma/dot separators — locale-specific
/// separators beyond that are not applied (documented in docs/known-issues.md).
pub fn handle_java_messageformat(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    let pattern_of = |o: &CfmlValue| -> String {
        if let CfmlValue::Struct(s) = o {
            if let Some(p) = s.get("__mf_pattern") {
                return p.as_string();
            }
        }
        String::new()
    };
    let make = |pattern: String, locale: String| {
        let mut shim = jshim("java.text.messageformat");
        shim.insert("__mf_pattern".to_string(), CfmlValue::string(pattern));
        shim.insert("__mf_locale".to_string(), CfmlValue::string(locale));
        CfmlValue::strukt(shim)
    };
    match method {
        "init" => {
            // No-arg createObject → bare class-ref shim. `init(pattern[, locale])`
            // (used as the constructor `new MessageFormat(pattern, locale)`) →
            // formatter carrying the pattern.
            if args.is_empty() {
                return Ok(CfmlValue::strukt(jshim("java.text.messageformat")));
            }
            let pattern = args[0].as_string();
            let locale = args.get(1).map(|v| v.as_string()).unwrap_or_default();
            Ok(make(pattern, locale))
        }
        "applypattern" => {
            let pattern = args.first().map(|v| v.as_string()).unwrap_or_default();
            let locale = if let CfmlValue::Struct(s) = object {
                s.get("__mf_locale").map(|v| v.as_string()).unwrap_or_default()
            } else {
                String::new()
            };
            Ok(make(pattern, locale))
        }
        "topattern" => Ok(CfmlValue::string(pattern_of(object))),
        "format" => {
            // `.format(argsArray)` (static-style `MessageFormat.format(pattern,
            // args)` isn't how Mura calls it, but support a 2-arg form too).
            let (pattern, fmt_args) = if let CfmlValue::Struct(s) = object {
                if s.contains_key("__mf_pattern") {
                    (pattern_of(object), args.first().cloned())
                } else {
                    // class-ref receiver: static form format(pattern, args)
                    (
                        args.first().map(|v| v.as_string()).unwrap_or_default(),
                        args.get(1).cloned(),
                    )
                }
            } else {
                (pattern_of(object), args.first().cloned())
            };
            let arg_vec: Vec<CfmlValue> = match fmt_args {
                Some(CfmlValue::Array(a)) => a.iter().collect(),
                Some(other) => vec![other],
                None => Vec::new(),
            };
            Ok(CfmlValue::string(format_message_pattern(&pattern, &arg_vec)))
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

/// Render a `java.text.MessageFormat` pattern against positional `args`.
fn format_message_pattern(pattern: &str, args: &[CfmlValue]) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let len = chars.len();
    let mut out = String::new();
    let mut i = 0;
    while i < len {
        let c = chars[i];
        if c == '\'' {
            // MessageFormat quoting: '' -> literal ', 'text' -> literal text
            if i + 1 < len && chars[i + 1] == '\'' {
                out.push('\'');
                i += 2;
                continue;
            }
            // Opening quote — copy verbatim until the closing quote (or EOS).
            i += 1;
            while i < len && chars[i] != '\'' {
                out.push(chars[i]);
                i += 1;
            }
            if i < len {
                i += 1; // consume closing quote
            }
            continue;
        }
        if c == '{' {
            // Collect up to the matching '}' (account for nested {} in styles).
            let mut depth = 1;
            let mut j = i + 1;
            let mut inner = String::new();
            while j < len && depth > 0 {
                match chars[j] {
                    '{' => {
                        depth += 1;
                        inner.push('{');
                    }
                    '}' => {
                        depth -= 1;
                        if depth > 0 {
                            inner.push('}');
                        }
                    }
                    other => inner.push(other),
                }
                j += 1;
            }
            out.push_str(&format_message_element(&inner, args));
            i = j;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Format one `{index[,type[,style]]}` element.
fn format_message_element(inner: &str, args: &[CfmlValue]) -> String {
    let mut parts = inner.splitn(3, ',');
    let idx_str = parts.next().unwrap_or("").trim();
    let ftype = parts.next().map(|s| s.trim().to_lowercase());
    let fstyle = parts.next().map(|s| s.trim().to_lowercase());

    let idx: usize = match idx_str.parse() {
        Ok(n) => n,
        Err(_) => return format!("{{{}}}", inner),
    };
    let value = match args.get(idx) {
        Some(v) => v,
        None => return String::new(),
    };

    match ftype.as_deref() {
        Some("number") => format_message_number(value, fstyle.as_deref()),
        // date/time/choice: best-effort plain rendering (resource-bundle
        // patterns overwhelmingly use bare {n} and {n,number}).
        _ => value.as_string(),
    }
}

/// `{n,number[,style]}` — en-style grouped number, matching the JVM's default.
fn format_message_number(value: &CfmlValue, style: Option<&str>) -> String {
    let num = match value {
        CfmlValue::Int(n) => *n as f64,
        CfmlValue::Double(d) => *d,
        other => match other.as_string().trim().parse::<f64>() {
            Ok(n) => n,
            Err(_) => return other.as_string(),
        },
    };
    match style {
        Some("integer") => group_thousands(&format!("{}", num.round() as i64)),
        Some("percent") => group_thousands(&format!("{}", (num * 100.0).round() as i64)) + "%",
        Some("currency") => format!("${}", group_decimal(num, 2)),
        _ => {
            if num.fract() == 0.0 && num.abs() < 1e15 {
                group_thousands(&format!("{}", num as i64))
            } else {
                // JVM number format shows up to 3 fraction digits by default.
                let s = format!("{:.3}", num);
                let s = s.trim_end_matches('0').trim_end_matches('.');
                let (int_part, frac_part) = match s.split_once('.') {
                    Some((a, b)) => (a, Some(b)),
                    None => (s, None),
                };
                let neg = int_part.starts_with('-');
                let grouped = group_thousands(int_part.trim_start_matches('-'));
                let mut r = String::new();
                if neg {
                    r.push('-');
                }
                r.push_str(&grouped);
                if let Some(f) = frac_part {
                    r.push('.');
                    r.push_str(f);
                }
                r
            }
        }
    }
}

/// Insert comma thousands separators into an integer string (may be negative).
fn group_thousands(s: &str) -> String {
    let neg = s.starts_with('-');
    let digits = s.trim_start_matches('-');
    let bytes: Vec<char> = digits.chars().collect();
    let mut out = String::new();
    let n = bytes.len();
    for (k, ch) in bytes.iter().enumerate() {
        if k > 0 && (n - k) % 3 == 0 {
            out.push(',');
        }
        out.push(*ch);
    }
    if neg {
        format!("-{}", out)
    } else {
        out
    }
}

/// Grouped fixed-point with `frac` fraction digits (for currency).
fn group_decimal(num: f64, frac: usize) -> String {
    let s = format!("{:.*}", frac, num);
    let neg = s.starts_with('-');
    let s = s.trim_start_matches('-');
    let (int_part, frac_part) = s.split_once('.').unwrap_or((s, ""));
    let mut r = group_thousands(int_part);
    if !frac_part.is_empty() {
        r.push('.');
        r.push_str(frac_part);
    }
    if neg {
        format!("-{}", r)
    } else {
        r
    }
}

/// Locale-aware date/time pattern for `(kind, dateStyle, timeStyle)`, matching
/// what the JVM's `DateFormat.getXInstance(style, locale).toPattern()` returns
/// (verified against Lucee 7.0.4 / OpenJDK 21). Only locales we have explicitly
/// ground-truthed are tabulated; an unverified locale returns Err so we never
/// emit a guessed pattern. Style ints: FULL=0, LONG=1, MEDIUM=2, SHORT=3.
fn java_date_time_pattern(
    locale_id: &str,
    kind: &str,
    date_style: i64,
    time_style: i64,
) -> Result<String, CfmlError> {
    let lc = locale_id.to_lowercase();
    // en, en_US, en_CA, … default to the US CLDR forms; en_GB (and en_IE/en_AU
    // which share the day-first/24h forms) use the GB forms. We only claim the
    // ones verified below.
    let date_pat = |style: i64| -> Option<&'static str> {
        match lc.as_str() {
            "en" | "en_us" => Some(match style {
                0 => "EEEE, MMMM d, y",
                1 => "MMMM d, y",
                2 => "MMM d, y",
                3 => "M/d/yy",
                _ => return None,
            }),
            "en_gb" => Some(match style {
                0 => "EEEE, d MMMM y",
                1 => "d MMMM y",
                2 => "d MMM y",
                3 => "dd/MM/y",
                _ => return None,
            }),
            _ => None,
        }
    };
    let time_pat = |style: i64| -> Option<&'static str> {
        match lc.as_str() {
            // NB: the separator before the AM/PM marker is U+202F (narrow
            // no-break space), matching the JDK 21 / CLDR pattern — NOT an ASCII
            // space. The JVM emits e.g. "2:05\u{202f}PM"; a plain space would
            // diverge byte-for-byte from Lucee.
            "en" | "en_us" => Some(match style {
                0 => "h:mm:ss\u{202f}a zzzz",
                1 => "h:mm:ss\u{202f}a z",
                2 => "h:mm:ss\u{202f}a",
                3 => "h:mm\u{202f}a",
                _ => return None,
            }),
            "en_gb" => Some(match style {
                0 => "HH:mm:ss zzzz",
                1 => "HH:mm:ss z",
                2 => "HH:mm:ss",
                3 => "HH:mm",
                _ => return None,
            }),
            _ => None,
        }
    };
    let unsupported = || {
        CfmlError::runtime(format!(
            "java.text.DateFormat: locale [{}] is not supported by RustCFML's \
             Java shim (only en/en_US/en_GB are CLDR-verified). Add it after \
             ground-truthing its patterns against the JVM, or use CFML's \
             lsDateFormat()/lsDateTimeFormat() which are locale-aware.",
            locale_id
        ))
    };
    match kind {
        "date" => date_pat(date_style).map(|s| s.to_string()).ok_or_else(unsupported),
        "time" => time_pat(time_style).map(|s| s.to_string()).ok_or_else(unsupported),
        // DateFormat.getDateTimeInstance joins the two with ", " (verified:
        // "M/d/yy, h:mm a").
        _ => {
            let d = date_pat(date_style).ok_or_else(unsupported)?;
            let t = time_pat(time_style).ok_or_else(unsupported)?;
            Ok(format!("{}, {}", d, t))
        }
    }
}

enum OffsetStyle {
    /// RFC822: `+0000`, `-0400` (Java `Z`).
    Rfc822,
    /// ISO8601: `Z`, `-04`, `+0530` (Java `X`/`XX`).
    Iso8601,
    /// ISO8601 with colon: `Z`, `-04:00` (Java `XXX`).
    Iso8601Colon,
    /// Localized GMT short: `GMT`, `GMT-4`, `GMT+5:30` (Java `O`).
    GmtShort,
    /// Localized GMT long: `GMT`, `GMT-04:00` (Java `OOOO`).
    GmtColon,
}

/// Format a signed (east-positive) UTC offset in seconds per a Java zone style.
fn format_offset(offset_secs: i64, style: OffsetStyle) -> String {
    let sign = if offset_secs < 0 { '-' } else { '+' };
    let abs = offset_secs.abs();
    let h = abs / 3600;
    let m = (abs % 3600) / 60;
    match style {
        OffsetStyle::Rfc822 => format!("{}{:02}{:02}", sign, h, m),
        OffsetStyle::Iso8601 => {
            if offset_secs == 0 {
                "Z".to_string()
            } else if m == 0 {
                format!("{}{:02}", sign, h)
            } else {
                format!("{}{:02}{:02}", sign, h, m)
            }
        }
        OffsetStyle::Iso8601Colon => {
            if offset_secs == 0 {
                "Z".to_string()
            } else {
                format!("{}{:02}:{:02}", sign, h, m)
            }
        }
        OffsetStyle::GmtShort => {
            if offset_secs == 0 {
                "GMT".to_string()
            } else if m == 0 {
                format!("GMT{}{}", sign, h)
            } else {
                format!("GMT{}{}:{:02}", sign, h, m)
            }
        }
        OffsetStyle::GmtColon => {
            if offset_secs == 0 {
                "GMT".to_string()
            } else {
                format!("GMT{}{:02}:{:02}", sign, h, m)
            }
        }
    }
}

/// The timezone facts a formatter needs to render zone pattern fields, resolved
/// for the specific instant being formatted (so DST is already decided).
struct ZoneCtx {
    /// Abbreviation for this instant (e.g. "EDT" / "EST"), from the verified
    /// table. `None` when the zone is valid but not tabulated — a `z`/`zzzz`
    /// field then fails loudly rather than guessing.
    short: Option<String>,
    /// Long display name for this instant (e.g. "Eastern Daylight Time").
    long: Option<String>,
    /// Canonical zone id, for the error message when names are missing.
    id: String,
    /// Signed UTC offset in seconds, east positive (EDT = -14400).
    offset_secs: i64,
}

/// Render a `NaiveDateTime` per a Java `SimpleDateFormat` pattern, using English
/// month/weekday names (we only support en* locales). Timezone fields
/// (`z`/`Z`/`X`/`O`) are rendered from `zone`; if `zone` is `None` (no resolvable
/// zone) or the field is unsupported (`v` generic), it returns Err rather than
/// guess.
fn format_java_pattern(
    dt: &NaiveDateTime,
    pattern: &str,
    zone: Option<&ZoneCtx>,
) -> Result<String, CfmlError> {
    const MONTHS_FULL: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September",
        "October", "November", "December",
    ];
    const MONTHS_SHORT: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    // chrono Weekday::num_days_from_sunday(): Sun=0 .. Sat=6.
    const WEEKDAYS_FULL: [&str; 7] = [
        "Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday",
    ];
    const WEEKDAYS_SHORT: [&str; 7] =
        ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let month0 = (dt.month() as usize).saturating_sub(1).min(11);
    let wd = dt.weekday().num_days_from_sunday() as usize;
    let hour24 = dt.hour();
    let hour12 = match hour24 % 12 {
        0 => 12,
        h => h,
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            // Java quotes literal text in single quotes; '' is a literal quote.
            i += 1;
            if i < chars.len() && chars[i] == '\'' {
                out.push('\'');
                i += 1;
                continue;
            }
            while i < chars.len() && chars[i] != '\'' {
                out.push(chars[i]);
                i += 1;
            }
            i += 1; // skip closing quote
            continue;
        }
        if !c.is_ascii_alphabetic() {
            out.push(c);
            i += 1;
            continue;
        }
        // Count the run of the same pattern letter.
        let mut n = 0;
        while i < chars.len() && chars[i] == c {
            n += 1;
            i += 1;
        }
        match c {
            'y' | 'Y' => {
                if n == 2 {
                    out.push_str(&format!("{:02}", (dt.year() % 100).abs()));
                } else {
                    out.push_str(&dt.year().to_string());
                }
            }
            'M' | 'L' => match n {
                1 => out.push_str(&dt.month().to_string()),
                2 => out.push_str(&format!("{:02}", dt.month())),
                3 => out.push_str(MONTHS_SHORT[month0]),
                _ => out.push_str(MONTHS_FULL[month0]),
            },
            'd' => {
                if n >= 2 {
                    out.push_str(&format!("{:02}", dt.day()));
                } else {
                    out.push_str(&dt.day().to_string());
                }
            }
            'E' | 'e' | 'c' => {
                if n >= 4 {
                    out.push_str(WEEKDAYS_FULL[wd]);
                } else {
                    out.push_str(WEEKDAYS_SHORT[wd]);
                }
            }
            'h' => {
                if n >= 2 {
                    out.push_str(&format!("{:02}", hour12));
                } else {
                    out.push_str(&hour12.to_string());
                }
            }
            'H' => {
                if n >= 2 {
                    out.push_str(&format!("{:02}", hour24));
                } else {
                    out.push_str(&hour24.to_string());
                }
            }
            'm' => {
                if n >= 2 {
                    out.push_str(&format!("{:02}", dt.minute()));
                } else {
                    out.push_str(&dt.minute().to_string());
                }
            }
            's' => {
                if n >= 2 {
                    out.push_str(&format!("{:02}", dt.second()));
                } else {
                    out.push_str(&dt.second().to_string());
                }
            }
            'a' => out.push_str(if hour24 < 12 { "AM" } else { "PM" }),
            'z' | 'Z' | 'X' | 'O' => {
                let z = zone.ok_or_else(|| {
                    CfmlError::runtime(format!(
                        "java.text.DateFormat: pattern timezone field '{}' needs a \
                         resolvable timezone but none is available.",
                        c
                    ))
                })?;
                let need_name = |name: &Option<String>| -> Result<String, CfmlError> {
                    name.clone().ok_or_else(|| {
                        CfmlError::runtime(format!(
                            "java.text.DateFormat: timezone [{}] is valid but its display \
                             name is not in the verified table (only common zones are \
                             tabulated). See docs/lucee-differences.md.",
                            z.id
                        ))
                    })
                };
                match c {
                    // z/zz/zzz → short abbreviation; zzzz → long display name.
                    'z' if n >= 4 => out.push_str(&need_name(&z.long)?),
                    'z' => out.push_str(&need_name(&z.short)?),
                    // Z → RFC822 numeric offset, e.g. "-0400".
                    'Z' => out.push_str(&format_offset(z.offset_secs, OffsetStyle::Rfc822)),
                    // X/XX/XXX → ISO8601 ("Z" for UTC); XXX uses a colon.
                    'X' => out.push_str(&format_offset(
                        z.offset_secs,
                        if n >= 3 { OffsetStyle::Iso8601Colon } else { OffsetStyle::Iso8601 },
                    )),
                    // O/OOOO → localized GMT offset, e.g. "GMT-4" / "GMT-04:00".
                    'O' => out.push_str(&format_offset(
                        z.offset_secs,
                        if n >= 4 { OffsetStyle::GmtColon } else { OffsetStyle::GmtShort },
                    )),
                    _ => unreachable!(),
                }
            }
            'v' => {
                // Generic non-location zone name ("ET") — needs CLDR generic
                // data we don't carry. Fail loudly rather than guess.
                return Err(CfmlError::runtime(
                    "java.text.DateFormat: generic timezone field 'v' is not supported."
                        .to_string(),
                ));
            }
            _ => {
                // Unhandled pattern letter — fail rather than drop or guess.
                return Err(CfmlError::runtime(format!(
                    "java.text.DateFormat: unsupported pattern field '{}'",
                    c
                )));
            }
        }
    }
    Ok(out)
}

/// Parse the argument handed to `DateFormat.format(...)` into a wall-clock
/// `NaiveDateTime` *in `tz`* plus the zone's offset facts at that instant.
/// cbi18n passes either a numeric Java epoch-millis instant (the `i18n*Format`
/// methods) or a CFML date value/string (the `*LocaleFormat` methods):
///   - epoch millis is an absolute instant → shifted into `tz`'s wall clock,
///     with the offset/DST taken at that instant.
///   - a CFML date string is a wall clock in the REQUEST timezone (setTimezone,
///     else the system zone), i.e. an instant: when `tz` is that same zone it is
///     used verbatim; otherwise it is converted into `tz`, as Lucee does. (It
///     used to be taken verbatim in `tz`, so `setTimeZone(newYork)` on a London
///     server relabelled 14:05 as "2:05 PM EDT" instead of converting it.)
/// Returns `(wall_clock, offset_secs, is_dst)`.
fn parse_dateformat_arg(arg: &CfmlValue, tz: &chrono_tz::Tz) -> Option<(NaiveDateTime, i64, bool)> {
    let from_epoch_millis = |ms: i64| -> Option<(NaiveDateTime, i64, bool)> {
        let utc = chrono::DateTime::from_timestamp_millis(ms)?.naive_utc();
        let info = crate::tz::offset_info_at(tz, utc);
        Some((crate::tz::utc_to_local(tz, utc), info.total_secs, info.is_dst()))
    };
    match arg {
        CfmlValue::DateTime(d) => from_epoch_millis(d.epoch_millis()),
        CfmlValue::Int(n) => from_epoch_millis(*n),
        CfmlValue::Double(d) => from_epoch_millis(*d as i64),
        CfmlValue::Struct(s) if s.contains_key("__millis") => {
            let ms = s.get("__millis").map(|v| match v {
                CfmlValue::Int(n) => n,
                other => other.as_string().trim().parse::<i64>().unwrap_or(0),
            })?;
            from_epoch_millis(ms)
        }
        other => {
            // A CFML date value — a wall-clock string; parse directly. The zone
            // offset/DST is decided by interpreting it as local time in `tz`.
            let s = other.as_string();
            let s = s.trim();
            let wall = {
                let mut found = None;
                for fmt in [
                    "%Y-%m-%d %H:%M:%S",
                    "%Y-%m-%dT%H:%M:%S",
                    "%Y-%m-%d %H:%M",
                    "%m/%d/%Y %H:%M:%S",
                    "%m/%d/%Y",
                ] {
                    if let Ok(dt) = NaiveDateTime::parse_from_str(s, fmt) {
                        found = Some(dt);
                        break;
                    }
                }
                found.or_else(|| {
                    for fmt in ["%Y-%m-%d", "%m/%d/%Y", "%d/%m/%Y"] {
                        if let Ok(d) = chrono::NaiveDate::parse_from_str(s, fmt) {
                            return d.and_hms_opt(0, 0, 0);
                        }
                    }
                    None
                })?
            };
            let req_id = cfml_common::clock::request_timezone()
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(crate::tz::system_tz_id);
            match crate::tz::resolve_tz(&req_id) {
                Some(req) if req != *tz => {
                    let utc = crate::tz::local_to_utc(&req, wall)?;
                    let info = crate::tz::offset_info_at(tz, utc);
                    Some((crate::tz::utc_to_local(tz, utc), info.total_secs, info.is_dst()))
                }
                _ => {
                    let info = crate::tz::offset_info_for_local(tz, wall);
                    Some((wall, info.total_secs, info.is_dst()))
                }
            }
        }
    }
}

/// Shared implementation for java.text.DateFormat and java.text.SimpleDateFormat.
///
/// The factory methods (`getDateInstance`/`getTimeInstance`/`getDateTimeInstance`)
/// return a formatter shim carrying its kind, style(s), locale id and (optional)
/// timezone; `format()` renders a date faithfully per the locale's CLDR pattern
/// (verified against the JVM via Lucee). Unsupported locales and timezone-name
/// pattern fields raise a clear error rather than emitting a guessed string.
pub fn handle_java_dateformat(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    // Read the locale id from a Locale shim arg (its as_string is its id).
    let locale_of = |v: Option<&CfmlValue>| -> String {
        v.map(|x| x.as_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "en".to_string())
    };
    let as_int = |v: Option<&CfmlValue>, default: i64| -> i64 {
        v.map(|x| match x {
            CfmlValue::Int(n) => *n,
            CfmlValue::Double(d) => *d as i64,
            other => other.as_string().trim().parse::<i64>().unwrap_or(default),
        })
        .unwrap_or(default)
    };
    let make_formatter = |kind: &str, ds: i64, ts: i64, loc: String| {
        let mut shim = jshim("java.text.dateformat");
        shim.insert("__df_kind".to_string(), CfmlValue::string(kind.to_string()));
        shim.insert("__df_date_style".to_string(), CfmlValue::Int(ds));
        shim.insert("__df_time_style".to_string(), CfmlValue::Int(ts));
        shim.insert("__df_locale".to_string(), CfmlValue::string(loc));
        CfmlValue::strukt(shim)
    };
    match method {
        "init" => {
            // createObject → class-ref shim carrying DateFormat's style int
            // constants (FULL=0, LONG=1, MEDIUM=2, SHORT=3) for `df[style]` /
            // `df.SHORT` access.
            let mut shim = jshim("java.text.dateformat");
            shim.insert("full".to_string(), CfmlValue::Int(0));
            shim.insert("long".to_string(), CfmlValue::Int(1));
            shim.insert("medium".to_string(), CfmlValue::Int(2));
            shim.insert("short".to_string(), CfmlValue::Int(3));
            Ok(CfmlValue::strukt(shim))
        }
        "getdateinstance" => {
            let style = as_int(args.first(), 2); // DateFormat.DEFAULT == MEDIUM
            Ok(make_formatter("date", style, 2, locale_of(args.get(1))))
        }
        "gettimeinstance" => {
            let style = as_int(args.first(), 2);
            Ok(make_formatter("time", 2, style, locale_of(args.get(1))))
        }
        "getdatetimeinstance" => {
            let ds = as_int(args.first(), 2);
            let ts = as_int(args.get(1), 2);
            Ok(make_formatter("datetime", ds, ts, locale_of(args.get(2))))
        }
        "getinstance" => Ok(make_formatter("datetime", 3, 3, "en".to_string())),
        "settimezone" => {
            // Store the bound zone id; return the (updated) receiver so the
            // chained `.format()` sees it.
            if let CfmlValue::Struct(ref s) = object {
                let mut ns = s.snapshot();
                let tz = args
                    .first()
                    .map(|v| match v {
                        CfmlValue::Struct(ts) => {
                            ts.get("__tz_id").map(|t| t.as_string()).unwrap_or_else(|| v.as_string())
                        }
                        other => other.as_string(),
                    })
                    .unwrap_or_default();
                ns.insert("__df_tz".to_string(), CfmlValue::string(tz));
                return Ok(CfmlValue::strukt(ns));
            }
            Ok(object.clone())
        }
        "setlenient" | "setcalendar" | "applypattern" => Ok(object.clone()),
        "format" => {
            let s = match object {
                CfmlValue::Struct(s) => s,
                _ => return Ok(CfmlValue::Null),
            };
            let kind = s.get("__df_kind").map(|v| v.as_string()).unwrap_or_else(|| "date".to_string());
            let ds = s.get("__df_date_style").map(|v| v.as_string().parse().unwrap_or(2)).unwrap_or(2);
            let ts = s.get("__df_time_style").map(|v| v.as_string().parse().unwrap_or(2)).unwrap_or(2);
            let locale = s.get("__df_locale").map(|v| v.as_string()).unwrap_or_else(|| "en".to_string());
            // The formatter's bound zone (setTimeZone) or, when unset, the JVM
            // default — i.e. the host system zone (TimeZone.getDefault()).
            let tz_id = s
                .get("__df_tz")
                .map(|v| v.as_string())
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(crate::tz::system_tz_id);
            let zone = crate::tz::resolve_tz(&tz_id).ok_or_else(|| {
                CfmlError::runtime(format!(
                    "java.text.DateFormat.format(): unknown timezone id [{}].",
                    tz_id
                ))
            })?;
            let pattern = java_date_time_pattern(&locale, &kind, ds, ts)?;
            let (dt, offset_secs, is_dst) =
                parse_dateformat_arg(args.first().unwrap_or(&CfmlValue::Null), &zone).ok_or_else(
                    || {
                        CfmlError::runtime(
                            "java.text.DateFormat.format(): could not interpret the date \
                             argument."
                                .to_string(),
                        )
                    },
                )?;
            let names = crate::tz::names_for(&zone);
            let zone_ctx = ZoneCtx {
                short: names.map(|(std, dst, _, _)| {
                    if is_dst { dst.to_string() } else { std.to_string() }
                }),
                long: names.map(|(_, _, std, dst)| {
                    if is_dst { dst.to_string() } else { std.to_string() }
                }),
                id: crate::tz::canonical_name(&zone),
                offset_secs,
            };
            Ok(CfmlValue::string(format_java_pattern(&dt, &pattern, Some(&zone_ctx))?))
        }
        _ => Err(CfmlError::shim_unhandled(method)),
    }
}

// ---------------------------------------------------------------------------
// java.lang.Object / Comparable on simple values (added v0.558.0)
//
// Lucee boxes a CFML simple value as a Java object, so `equals`, `hashCode` and
// `compareTo` are callable on it. These reproduce the JVM's exact answers over
// RustCFML's own value model, so a value hashed on Lucee and on RustCFML keys
// the same bucket. Verified against Lucee 7.0.4 — see
// tests/functions/test_java_object_methods.cfm for the pinned table.
// ---------------------------------------------------------------------------

/// `java.lang.String.hashCode()`: s[0]*31^(n-1) + … + s[n-1], wrapping in
/// 32-bit two's complement, over UTF-16 code units.
pub fn java_string_hash(s: &str) -> i32 {
    let mut h: i32 = 0;
    for c in s.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(c as i32);
    }
    h
}

/// The JVM `hashCode()` for a CFML value.
///
/// `Int` hashes as `java.lang.Long` and `Double` as `java.lang.Double` —
/// matching how Lucee boxes the corresponding CFML values. `Array` follows
/// `java.util.List` (`31*h + elem`), `Struct` follows `java.util.Map` (the SUM
/// of per-entry `keyHash ^ valueHash`), and struct keys hash in UPPER case
/// because that is the casing Lucee's case-insensitive `Struct` stores them in
/// — `{a:1}.hashCode()` is 64 (`"A"`=65 ^ 1), not 96 (`"a"`=97 ^ 1).
pub fn java_hash_code(v: &CfmlValue) -> i32 {
    // A cyclic value has no JVM hash (it overflows the stack there). Callers that
    // can report it use `java_hash_code_checked`; this one must not abort the
    // process, and a hash only has to be consistent, so a cycle hashes as 0.
    java_hash_code_checked(v).unwrap_or(0)
}

/// [`java_hash_code`] that fails, catchably, on a value that contains itself
/// (the JVM's `StackOverflowError`) or nests too deep for the native stack.
pub fn java_hash_code_checked(v: &CfmlValue) -> Result<i32, CfmlError> {
    hash_walk(v, &mut Vec::new())
}

fn hash_overflow() -> CfmlError {
    CfmlError::new(
        "java.lang.StackOverflowError".to_string(),
        CfmlErrorType::Custom("java.lang.StackOverflowError".to_string()),
    )
}

fn hash_walk(v: &CfmlValue, path: &mut Vec<usize>) -> Result<i32, CfmlError> {
    match v {
        CfmlValue::Array(a) => {
            let p = a.backing_ptr();
            if path.contains(&p) || !cfml_common::stack_guard::has_headroom(cfml_common::stack_guard::WALK_RED_ZONE) {
                return Err(hash_overflow());
            }
            path.push(p);
            let mut h: i32 = 1;
            for e in a.snapshot().iter() {
                h = h.wrapping_mul(31).wrapping_add(hash_walk(e, path)?);
            }
            path.pop();
            Ok(h)
        }
        CfmlValue::Struct(s) => {
            let p = s.backing_ptr();
            if path.contains(&p) || !cfml_common::stack_guard::has_headroom(cfml_common::stack_guard::WALK_RED_ZONE) {
                return Err(hash_overflow());
            }
            path.push(p);
            let mut h: i32 = 0;
            for (k, val) in s.snapshot().iter() {
                h = h.wrapping_add(java_string_hash(&k.to_uppercase()) ^ hash_walk(val, path)?);
            }
            path.pop();
            Ok(h)
        }
        CfmlValue::QueryColumn(col, row) => match col.get(*row) {
            Some(cell) => hash_walk(cell, path),
            None => Ok(0),
        },
        CfmlValue::NativeObject(o) => {
            let ptr = Arc::as_ptr(o) as *const () as usize;
            let Some((kind, items)) = crate::java_collections::collection_items_try(v) else {
                // Not one of ours, or its lock is held by this very walk:
                // identity, as `Object.hashCode` does.
                return Ok(ptr as u32 as i32);
            };
            if path.contains(&ptr) || !cfml_common::stack_guard::has_headroom(cfml_common::stack_guard::WALK_RED_ZONE) {
                return Err(hash_overflow());
            }
            path.push(ptr);
            // List.hashCode is the 31-chain, Set.hashCode the sum of the elements'.
            let mut h: i32 = if kind.is_list() { 1 } else { 0 };
            for e in items.iter() {
                let eh = hash_walk(e, path)?;
                h = if kind.is_list() { h.wrapping_mul(31).wrapping_add(eh) } else { h.wrapping_add(eh) };
            }
            path.pop();
            Ok(h)
        }
        scalar => Ok(hash_scalar(scalar)),
    }
}

fn hash_scalar(v: &CfmlValue) -> i32 {
    match v {
        CfmlValue::Int(i) => {
            // java.lang.Long.hashCode: (int)(value ^ (value >>> 32))
            let u = *i as u64;
            (u ^ (u >> 32)) as i32
        }
        CfmlValue::Double(d) => {
            // java.lang.Double.hashCode: bits ^ (bits >>> 32), where `bits` is
            // doubleToLongBits — so every NaN hashes alike and -0.0 differs
            // from 0.0, exactly as on the JVM.
            let bits = if d.is_nan() {
                0x7ff8_0000_0000_0000u64
            } else {
                d.to_bits()
            };
            (bits ^ (bits >> 32)) as i32
        }
        CfmlValue::Bool(b) => {
            // java.lang.Boolean.hashCode's two magic constants.
            if *b {
                1231
            } else {
                1237
            }
        }
        CfmlValue::String(s) => java_string_hash(s),
        // java.util.Date.hashCode: (int)(ms ^ (ms >>> 32)).
        CfmlValue::DateTime(d) => {
            let u = d.epoch_millis() as u64;
            (u ^ (u >> 32)) as i32
        }
        // Instances and functions are identity objects on the JVM.
        #[cfg(feature = "component-instance")]
        CfmlValue::Instance(i) => Arc::as_ptr(i) as *const () as usize as u32 as i32,
        CfmlValue::Function(f) => Arc::as_ptr(f) as *const () as usize as u32 as i32,
        CfmlValue::Binary(b) => {
            // java.util.Arrays.hashCode(byte[]) — Java's byte[] is an Object, so
            // `.hashCode()` is really identity; this stable value-based hash is
            // the same trade-off §20 already makes for binary `.equals()`.
            let mut h: i32 = 1;
            for byte in b.iter() {
                h = h.wrapping_mul(31).wrapping_add(*byte as i8 as i32);
            }
            h
        }
        // Null hashes as 0 (Java's convention for a null element inside a
        // collection); anything else falls back to its string form.
        CfmlValue::Null => 0,
        other => java_string_hash(&other.as_string()),
    }
}

/// The JVM `equals()` for a CFML value: TYPE-STRICT, with no CFML coercion.
///
/// Lucee's answer here is `java.lang.Object.equals` on the boxed value, so
/// `1.equals("1")` and `true.equals(1)` are both false, and a Long never equals
/// a Double. `Array` follows `java.util.List.equals` (element-wise) and
/// `Struct` follows Lucee's case-INSENSITIVE `Struct.equals`.
///
/// Residual divergence: which of `Int`/`Double` a numeric LITERAL lands in is
/// each engine's own boxing choice, and the two disagree on negative and
/// large-magnitude integer literals (`-1` is a `Long`-like `Int` here but a
/// `Double` on Lucee). So `x = -1; x.equals( -1.0 )` is false here and true on
/// Lucee. Same-spelling comparisons — the ones code actually writes — agree.
pub fn java_equals(a: &CfmlValue, b: &CfmlValue) -> Result<bool, CfmlError> {
    let mut guard = cfml_common::equality::DeepEqGuard::new();
    java_equals_with(a, b, &mut guard)
}

/// [`java_equals`] continuing an enclosing walk's cycle/depth bookkeeping.
fn java_equals_with(
    a: &CfmlValue,
    b: &CfmlValue,
    guard: &mut cfml_common::equality::DeepEqGuard,
) -> Result<bool, CfmlError> {
    Ok(match (a, b) {
        (CfmlValue::Int(x), CfmlValue::Int(y)) => x == y,
        // Double.equals compares doubleToLongBits, so NaN equals NaN and
        // 0.0 does NOT equal -0.0 — deliberately not `x == y`.
        (CfmlValue::Double(x), CfmlValue::Double(y)) => {
            (x.is_nan() && y.is_nan()) || x.to_bits() == y.to_bits()
        }
        (CfmlValue::Bool(x), CfmlValue::Bool(y)) => x == y,
        (CfmlValue::String(x), CfmlValue::String(y)) => x == y,
        (CfmlValue::Binary(x), CfmlValue::Binary(y)) => x == y, // §20: by value
        // Identity first, as `cfml_deep_equal` does: the same backing handle is
        // equal without walking it, which is what keeps a self-referential graph
        // from recursing forever — a function's live `local` scope holds the
        // variable that holds it (`var s = local; s.equals(s)`, GH #465). Two
        // DISTINCT cyclic graphs (`a.self = a; b.self = b; a.equals(b)`) are
        // the guard's job: it settles a container pair met twice as equal and
        // fails, catchably, when the native stack is nearly gone.
        (CfmlValue::Array(x), CfmlValue::Array(y)) => {
            if guard.enter(x.backing_ptr(), y.backing_ptr())? {
                return Ok(true);
            }
            let (xs, ys) = (x.snapshot(), y.snapshot());
            if xs.len() != ys.len() {
                return Ok(false);
            }
            for (ex, ey) in xs.iter().zip(ys.iter()) {
                if !java_equals_with(ex, ey, guard)? {
                    return Ok(false);
                }
            }
            true
        }
        (CfmlValue::Struct(x), CfmlValue::Struct(y)) => {
            if guard.enter(x.backing_ptr(), y.backing_ptr())? {
                return Ok(true);
            }
            let (xs, ys) = (x.snapshot(), y.snapshot());
            if xs.len() != ys.len() {
                return Ok(false);
            }
            for (k, xv) in xs.iter() {
                match ys.iter().find(|(yk, _)| yk.eq_ignore_ascii_case(k)) {
                    Some((_, yv)) => {
                        if !java_equals_with(xv, yv, guard)? {
                            return Ok(false);
                        }
                    }
                    None => return Ok(false),
                }
            }
            true
        }
        (CfmlValue::Null, CfmlValue::Null) => true,
        // A query column proxy stands for its current-row value (Lucee hands
        // that value to Java, not the proxy).
        (CfmlValue::QueryColumn(col, row), other) => match col.get(*row) {
            Some(cell) => java_equals_with(cell, other, guard)?,
            None => matches!(other, CfmlValue::Null),
        },
        (other, CfmlValue::QueryColumn(col, row)) => match col.get(*row) {
            Some(cell) => java_equals_with(other, cell, guard)?,
            None => matches!(other, CfmlValue::Null),
        },
        // java.util.Date.equals: the same millisecond.
        (CfmlValue::DateTime(x), CfmlValue::DateTime(y)) => x.epoch_millis() == y.epoch_millis(),
        // Components and functions are identity objects. (A timespan has no
        // equals() on Lucee either, so two of them are two elements.)
        #[cfg(feature = "component-instance")]
        (CfmlValue::Instance(x), CfmlValue::Instance(y)) => Arc::ptr_eq(x, y),
        (CfmlValue::Function(x), CfmlValue::Function(y)) => Arc::ptr_eq(x, y),
        (CfmlValue::NativeObject(x), CfmlValue::NativeObject(y)) => {
            if Arc::ptr_eq(x, y) {
                return Ok(true);
            }
            let (Some((ka, ia)), Some((kb, ib))) = (
                crate::java_collections::collection_items_try(a),
                crate::java_collections::collection_items_try(b),
            ) else {
                return Ok(false);
            };
            if ka.is_list() != kb.is_list() || ia.len() != ib.len() {
                return Ok(false);
            }
            if guard.enter(Arc::as_ptr(x) as *const () as usize, Arc::as_ptr(y) as *const () as usize)? {
                return Ok(true);
            }
            if ka.is_list() {
                for (ex, ey) in ia.iter().zip(ib.iter()) {
                    if !java_equals_with(ex, ey, guard)? {
                        return Ok(false);
                    }
                }
                true
            } else {
                // Set.equals: same size and every element of one is in the other.
                for ex in ia.iter() {
                    let mut found = false;
                    for ey in ib.iter() {
                        if java_equals_with(ex, ey, guard)? {
                            found = true;
                            break;
                        }
                    }
                    if !found {
                        return Ok(false);
                    }
                }
                true
            }
        }
        _ => false,
    })
}

/// The JVM `Comparable.compareTo` for a CFML value, as a sign (-1/0/1).
///
/// `None` means the receiver is not `Comparable` (an `Array`/`Struct`/`Query`),
/// which Lucee reports as "The function [compareTo] does not exist in the …".
///
/// Divergence, deliberately: Lucee compares only within one boxed numeric type,
/// so `x = 1.5; x.compareTo( 2 )` throws a raw JVM ClassCastException ("class
/// java.lang.Long cannot be cast to class java.lang.Double"). Mixed numerics
/// are compared NUMERICALLY here. That is a strict superset — code that works on
/// Lucee gets Lucee's answer, and the only affected inputs are ones Lucee
/// refuses outright — and the alternative is reproducing a JVM cast failure
/// that carries no CFML meaning.
fn cmp_as_f64(v: &CfmlValue) -> f64 {
    match v {
        CfmlValue::Int(n) => *n as f64,
        CfmlValue::Double(d) => *d,
        other => other.as_string().trim().parse::<f64>().unwrap_or(f64::NAN),
    }
}

fn cmp_as_bool(v: &CfmlValue) -> bool {
    match v {
        CfmlValue::Bool(b) => *b,
        CfmlValue::Int(n) => *n != 0,
        CfmlValue::Double(d) => *d != 0.0,
        other => matches!(
            other.as_string().trim().to_ascii_lowercase().as_str(),
            "true" | "yes" | "1"
        ),
    }
}

pub fn java_compare_to(a: &CfmlValue, b: &CfmlValue) -> Option<i32> {
    let sign = |o: std::cmp::Ordering| match o {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    };
    match a {
        CfmlValue::Int(x) => match b {
            CfmlValue::Int(y) => Some(sign(x.cmp(y))),
            _ => {
                let y = cmp_as_f64(b);
                Some(sign(
                    (*x as f64).partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
                ))
            }
        },
        CfmlValue::Double(x) => {
            let y = cmp_as_f64(b);
            // Double.compareTo orders NaN above everything and -0.0 below 0.0;
            // total_cmp is exactly that ordering.
            Some(sign(x.total_cmp(&y)))
        }
        // Boolean.compareTo: false < true.
        CfmlValue::Bool(x) => Some(sign(x.cmp(&cmp_as_bool(b)))),
        CfmlValue::String(x) => Some(sign(x.as_str().cmp(b.as_string().as_str()))),
        _ => None,
    }
}

// ---- java.lang.ThreadLocal ----
// One slot per OS thread, keyed by a per-thread id inside the shim's shared
// backing, so a value set on a cfthread is not visible to the request thread
// (and vice versa) -- the property callers rely on. TestBox's BaseSpec keeps its
// per-spec stats in one. Static withInitial(supplier) is not supported.
//
// Java drops a thread's ThreadLocal values when the thread dies. The shim does
// the same: each thread remembers (weakly) every ThreadLocal it wrote to, and a
// thread-local guard removes that thread's slot from each of them when the
// thread exits. Without this a long-lived ThreadLocal (say, in the application
// scope) would keep one slot per pool thread that ever touched it, forever.
pub const THREAD_LOCAL_CLASS: &str = "java.lang.threadlocal";

/// Source of per-thread ids for ThreadLocal slots. ThreadId::as_u64 is not
/// stable and ThreadId's Debug text is not a guaranteed format, so the shim
/// numbers threads itself. Ids are never reused.
static NEXT_THREAD_LOCAL_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// This thread's slot key, plus the ThreadLocal shims it holds a slot in.
/// Dropped when the thread exits, which clears those slots.
struct ThreadLocalSlots {
    key: String,
    touched: std::cell::RefCell<Vec<cfml_common::dynamic::WeakStruct>>,
}

impl ThreadLocalSlots {
    fn new() -> Self {
        let id = NEXT_THREAD_LOCAL_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        ThreadLocalSlots {
            key: format!("__tl_{}", id),
            touched: std::cell::RefCell::new(Vec::new()),
        }
    }

    /// Remember the shim weakly, so the ThreadLocal itself can still be freed.
    fn track(&self, shim: &cfml_common::dynamic::CfmlStruct) {
        let weak = shim.weak_backing();
        let mut touched = self.touched.borrow_mut();
        touched.retain(|w| w.strong_count() > 0);
        if !touched.iter().any(|w| w.ptr_eq(&weak)) {
            touched.push(weak);
        }
    }

    fn untrack(&self, shim: &cfml_common::dynamic::CfmlStruct) {
        let weak = shim.weak_backing();
        self.touched
            .borrow_mut()
            .retain(|w| w.strong_count() > 0 && !w.ptr_eq(&weak));
    }
}

impl Drop for ThreadLocalSlots {
    fn drop(&mut self) {
        for weak in self.touched.get_mut().drain(..) {
            if let Some(shim) = cfml_common::dynamic::CfmlStruct::from_weak_backing(&weak) {
                shim.remove(&self.key);
            }
        }
    }
}

thread_local! {
    static THREAD_LOCAL_SLOTS: ThreadLocalSlots = ThreadLocalSlots::new();
}

pub fn handle_java_threadlocal(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    if method == "init" {
        return Ok(CfmlValue::strukt(java_shim_map(THREAD_LOCAL_CLASS)));
    }
    let CfmlValue::Struct(shim) = object else {
        return Ok(CfmlValue::Null);
    };
    // try_with fails only while this thread is being torn down; its slots are
    // being cleared then anyway, so the call behaves as if nothing were set.
    let Ok(slot) = THREAD_LOCAL_SLOTS.try_with(|t| t.key.clone()) else {
        return Ok(CfmlValue::Null);
    };
    match method {
        "get" => Ok(shim
            .with_map(|m| m.get(&slot).cloned())
            .unwrap_or(CfmlValue::Null)),
        "set" => {
            let _ = THREAD_LOCAL_SLOTS.try_with(|t| t.track(shim));
            shim.insert(slot, args.into_iter().next().unwrap_or(CfmlValue::Null));
            Ok(CfmlValue::Null)
        }
        "remove" => {
            shim.remove(&slot);
            let _ = THREAD_LOCAL_SLOTS.try_with(|t| t.untrack(shim));
            Ok(CfmlValue::Null)
        }
        _ => Err(CfmlError::runtime(format!(
            "ThreadLocal.{}() is not supported by RustCFML's shim.",
            method
        ))),
    }
}

#[cfg(test)]
mod thread_local_tests {
    use super::*;

    fn slot_count(tl: &CfmlValue) -> usize {
        let CfmlValue::Struct(s) = tl else { panic!("not a struct") };
        s.with_map(|m| m.keys().filter(|k| k.starts_with("__tl_")).count())
    }

    fn new_tl() -> CfmlValue {
        handle_java_threadlocal("init", vec![], &CfmlValue::Null).unwrap()
    }

    fn set(tl: &CfmlValue, v: &str) {
        handle_java_threadlocal("set", vec![CfmlValue::string(v.to_string())], tl).unwrap();
    }

    #[test]
    fn a_finished_threads_slot_is_freed() {
        let tl = new_tl();
        set(&tl, "main");
        let tl2 = tl.clone();
        std::thread::spawn(move || {
            set(&tl2, "worker");
            assert_eq!(slot_count(&tl2), 2);
        })
        .join()
        .unwrap();
        assert_eq!(slot_count(&tl), 1, "the worker's slot outlived the worker");
        let v = handle_java_threadlocal("get", vec![], &tl).unwrap();
        assert_eq!(v.as_string(), "main");
    }

    #[test]
    fn many_short_threads_do_not_accumulate_slots() {
        let tl = new_tl();
        for i in 0..50 {
            let t = tl.clone();
            std::thread::spawn(move || set(&t, &i.to_string())).join().unwrap();
        }
        assert_eq!(slot_count(&tl), 0);
    }

    #[test]
    fn the_thread_does_not_keep_a_threadlocal_alive() {
        let tl = new_tl();
        set(&tl, "x");
        let CfmlValue::Struct(s) = &tl else { unreachable!() };
        let weak = s.weak_backing();
        drop(tl);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn remove_untracks_and_threads_get_distinct_keys() {
        let tl = new_tl();
        set(&tl, "x");
        handle_java_threadlocal("remove", vec![], &tl).unwrap();
        assert_eq!(slot_count(&tl), 0);
        let CfmlValue::Struct(s) = &tl else { unreachable!() };
        let w = s.weak_backing();
        THREAD_LOCAL_SLOTS.with(|t| assert!(!t.touched.borrow().iter().any(|x| x.ptr_eq(&w))));
        let here = THREAD_LOCAL_SLOTS.with(|t| t.key.clone());
        let there = std::thread::spawn(|| THREAD_LOCAL_SLOTS.with(|t| t.key.clone()))
            .join()
            .unwrap();
        assert_ne!(here, there);
    }
}

// ---- java.util.concurrent.atomic.* ----
// The value lives in the shim struct's shared backing, so every reference sees
// a write, and compareAndSet/getAndSet/increment* run under the struct's
// single write lock (heartbeats share these across background threads).
pub const ATOMIC_BOOLEAN_CLASS: &str = "java.util.concurrent.atomic.atomicboolean";
pub const ATOMIC_INTEGER_CLASS: &str = "java.util.concurrent.atomic.atomicinteger";
pub const ATOMIC_LONG_CLASS: &str = "java.util.concurrent.atomic.atomiclong";

fn make_atomic_shim(class: &str, value: CfmlValue) -> CfmlValue {
    let mut shim = java_shim_map(class);
    shim.insert("__value".to_string(), value);
    CfmlValue::strukt(shim)
}

pub fn handle_java_atomicboolean(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    let arg = |i: usize| args.get(i).map(|v| v.is_true()).unwrap_or(false);
    if method == "init" {
        return Ok(make_atomic_shim(ATOMIC_BOOLEAN_CLASS, CfmlValue::Bool(arg(0))));
    }
    let CfmlValue::Struct(shim) = object else {
        return Ok(CfmlValue::Null);
    };
    let current = |m: &ValueMap| m.get("__value").map(|v| v.is_true()).unwrap_or(false);
    match method {
        "get" | "getplain" | "getacquire" | "getopaque" | "booleanvalue" => {
            Ok(CfmlValue::Bool(shim.with_map(|m| current(m))))
        }
        "set" | "lazyset" | "setplain" | "setrelease" | "setopaque" => {
            shim.insert("__value", CfmlValue::Bool(arg(0)));
            Ok(CfmlValue::Null)
        }
        "getandset" => Ok(CfmlValue::Bool(shim.with_write(|m| {
            let prev = current(m);
            m.insert("__value".to_string(), CfmlValue::Bool(arg(0)));
            prev
        }))),
        "compareandset" | "weakcompareandset" | "weakcompareandsetplain"
        | "weakcompareandsetvolatile" | "weakcompareandsetacquire"
        | "weakcompareandsetrelease" => Ok(CfmlValue::Bool(shim.with_write(|m| {
            if current(m) != arg(0) {
                return false;
            }
            m.insert("__value".to_string(), CfmlValue::Bool(arg(1)));
            true
        }))),
        "tostring" => Ok(CfmlValue::string(shim.with_map(|m| current(m)).to_string())),
        _ => Err(CfmlError::runtime(format!(
            "AtomicBoolean.{}() is not supported by RustCFML's shim.",
            method
        ))),
    }
}

/// Shared AtomicInteger / AtomicLong surface. `wrap32` mirrors Java's 32-bit
/// silent wrap for AtomicInteger; AtomicLong keeps full i64 arithmetic, which
/// wraps at the 64-bit limits as Java's does (plain `+` would panic there in a
/// build with overflow checks on).
fn handle_java_atomic_number(
    class: &str,
    type_name: &str,
    wrap32: bool,
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    let wrap = |n: i64| -> i64 {
        if wrap32 {
            n as i32 as i64
        } else {
            n
        }
    };
    let arg = |i: usize| args.get(i).map(to_i64).map(wrap).unwrap_or(0);
    if method == "init" {
        return Ok(make_atomic_shim(class, CfmlValue::Int(arg(0))));
    }
    let CfmlValue::Struct(shim) = object else {
        return Ok(CfmlValue::Null);
    };
    let current = |m: &ValueMap| m.get("__value").map(to_i64).map(wrap).unwrap_or(0);
    match method {
        "get" | "getplain" | "getacquire" | "getopaque" | "longvalue" | "floatvalue"
        | "doublevalue" => Ok(CfmlValue::Int(shim.with_map(|m| current(m)))),
        // Number.intValue() is a narrowing conversion: an AtomicLong holding
        // 2^32 + 1 answers 1. (A no-op for AtomicInteger, already 32-bit.)
        "intvalue" => Ok(CfmlValue::Int(shim.with_map(|m| current(m)) as i32 as i64)),
        "set" | "lazyset" | "setplain" | "setrelease" | "setopaque" => {
            shim.insert("__value", CfmlValue::Int(arg(0)));
            Ok(CfmlValue::Null)
        }
        "getandset" => Ok(CfmlValue::Int(shim.with_write(|m| {
            let prev = current(m);
            m.insert("__value".to_string(), CfmlValue::Int(arg(0)));
            prev
        }))),
        "compareandset" | "weakcompareandset" | "weakcompareandsetplain"
        | "weakcompareandsetvolatile" | "weakcompareandsetacquire"
        | "weakcompareandsetrelease" => Ok(CfmlValue::Bool(shim.with_write(|m| {
            if current(m) != arg(0) {
                return false;
            }
            m.insert("__value".to_string(), CfmlValue::Int(arg(1)));
            true
        }))),
        "getandincrement" => Ok(CfmlValue::Int(shim.with_write(|m| {
            let prev = current(m);
            m.insert("__value".to_string(), CfmlValue::Int(wrap(prev.wrapping_add(1))));
            prev
        }))),
        "getanddecrement" => Ok(CfmlValue::Int(shim.with_write(|m| {
            let prev = current(m);
            m.insert("__value".to_string(), CfmlValue::Int(wrap(prev.wrapping_sub(1))));
            prev
        }))),
        "incrementandget" => Ok(CfmlValue::Int(shim.with_write(|m| {
            let next = wrap(current(m).wrapping_add(1));
            m.insert("__value".to_string(), CfmlValue::Int(next));
            next
        }))),
        "decrementandget" => Ok(CfmlValue::Int(shim.with_write(|m| {
            let next = wrap(current(m).wrapping_sub(1));
            m.insert("__value".to_string(), CfmlValue::Int(next));
            next
        }))),
        "getandadd" => Ok(CfmlValue::Int(shim.with_write(|m| {
            let prev = current(m);
            m.insert("__value".to_string(), CfmlValue::Int(wrap(prev.wrapping_add(arg(0)))));
            prev
        }))),
        "addandget" => Ok(CfmlValue::Int(shim.with_write(|m| {
            let next = wrap(current(m).wrapping_add(arg(0)));
            m.insert("__value".to_string(), CfmlValue::Int(next));
            next
        }))),
        "tostring" => Ok(CfmlValue::string(shim.with_map(|m| current(m)).to_string())),
        _ => Err(CfmlError::runtime(format!(
            "{}.{}() is not supported by RustCFML's shim.",
            type_name, method
        ))),
    }
}

pub fn handle_java_atomicinteger(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    handle_java_atomic_number(
        ATOMIC_INTEGER_CLASS,
        "AtomicInteger",
        true,
        method,
        args,
        object,
    )
}

pub fn handle_java_atomiclong(
    method: &str,
    args: Vec<CfmlValue>,
    object: &CfmlValue,
) -> CfmlResult {
    handle_java_atomic_number(ATOMIC_LONG_CLASS, "AtomicLong", false, method, args, object)
}
