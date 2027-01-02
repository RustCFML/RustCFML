//! Code and branch coverage: a process-wide recorder.
//!
//! Coverage is opt-in. When [`enable`] has been called, the bytecode compiler
//! registers every statement and every arm of a decision (`if` / `else if` /
//! `else`, `switch` case / default, `try` / `catch` / `finally`, loop body) of
//! each file it compiles, and emits a `CoverageHit(file, site)` op in front of
//! each. The VM counts executions here. Nothing is emitted, and nothing is
//! counted, while coverage is off.
//!
//! Sites carry the SOURCE position the front-end recorded (line, 0-based column,
//! character offset), so a tag template is reported against the tag it came from.
//! Compiled code can be duplicated (a `finally` body is emitted once per exit
//! path), so the report merges sites that are the same source construct and sums
//! their hits.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Coverage was switched on by configuration (`enable()`): the only way the
/// provider API exists. `start()` can never turn instrumentation on without it.
static ENABLED: AtomicBool = AtomicBool::new(false);
/// Files compiled from now on carry probes.
static ON: AtomicBool = AtomicBool::new(false);
/// Probes that run add to the counts. Off between `stop()` and the next `start()`.
static COUNTING: AtomicBool = AtomicBool::new(false);
static REGISTRY: Mutex<Registry> = Mutex::new(Registry { files: Vec::new() });

thread_local! {
    /// The analysis API compiles a page that never ran to list its executable
    /// lines: instrumented on THIS thread only, whatever `ON` says.
    static FORCED: Cell<bool> = const { Cell::new(false) };
    /// The next `begin_file` is that analysis compile.
    static ANALYSIS: Cell<bool> = const { Cell::new(false) };
    /// CRC-32 of the raw bytes of the file the next `begin_file` is for.
    static COMPILE_CRC: Cell<Option<u32>> = const { Cell::new(None) };
}

/// Whether coverage was enabled by configuration (`RUSTCFML_COVERAGE`,
/// `coverage.enabled`). The provider shim and its component exist only then.
pub fn provider_enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Turn recording on for the rest of the process (`RUSTCFML_COVERAGE`, or
/// `coverage.enabled` in the configuration): every file compiled from now on
/// carries probes and they count.
pub fn enable() {
    ENABLED.store(true, Ordering::Relaxed);
    ON.store(true, Ordering::Relaxed);
    COUNTING.store(true, Ordering::Relaxed);
}

/// Begin a capture: files compiled from now on carry probes, every count is
/// cleared and counting starts. Sites of files already compiled stay registered.
pub fn start() {
    if !provider_enabled() {
        return;
    }
    reset();
    forget_requests();
    ON.store(true, Ordering::Relaxed);
    COUNTING.store(true, Ordering::Relaxed);
}

/// End a capture: probes stop counting. Files compiled from now on still carry
/// them (instrumentation is the process's configuration, not the capture's), so
/// a page loaded after `stop()` reads as executable lines with 0 hits.
/// What was recorded, and the sites, stay readable.
pub fn stop() {
    COUNTING.store(false, Ordering::Relaxed);
    // The requests still running are added to the report now, once each.
    fold_running();
}

/// Whether probes currently count.
pub fn counting() -> bool {
    COUNTING.load(Ordering::Relaxed)
}

/// Whether a file compiled now carries probes.
#[inline]
pub fn enabled() -> bool {
    ON.load(Ordering::Relaxed) || FORCED.with(|f| f.get())
}

/// Run `f` with instrumentation forced on for this thread; the file compiled
/// inside is registered as an analysis compile (it never ran, so its counts are
/// real zeros, but it does not count as "measured").
pub fn with_analysis_compile<R>(crc: u32, f: impl FnOnce() -> R) -> R {
    let (pf, pa, pc) = (FORCED.with(|c| c.replace(true)), ANALYSIS.with(|c| c.replace(true)), COMPILE_CRC.with(|c| c.replace(Some(crc))));
    let r = f();
    FORCED.with(|c| c.set(pf));
    ANALYSIS.with(|c| c.set(pa));
    COMPILE_CRC.with(|c| c.set(pc));
    r
}

/// Tell the recorder the CRC-32 of the raw bytes of the file the compile that
/// follows on this thread reads (consumed by the next `begin_file`).
pub fn set_compile_crc(crc: Option<u32>) {
    COMPILE_CRC.with(|c| c.set(crc));
}

/// [`set_compile_crc`], unless an analysis compile already set it.
pub fn set_compile_crc_if_unset(f: impl FnOnce() -> Option<u32>) {
    COMPILE_CRC.with(|c| {
        if c.get().is_none() {
            c.set(f());
        }
    });
}

/// `path` canonicalised; as given when it cannot be, or when the process is
/// sandboxed (the host file system is not looked at).
fn canonical(path: &str) -> String {
    if cfml_common::host_policy::is_sandboxed() {
        return path.to_string();
    }
    std::fs::canonicalize(path).map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| path.to_string())
}

/// CRC-32 (IEEE) of `bytes`, as the contract's staleness check wants it.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A source position: 1-based line, 0-based column, character offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Pos {
    pub line: u32,
    pub column: u32,
    pub offset: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteKind {
    /// An executable statement.
    Statement,
    /// One arm of a decision.
    Arm,
}

#[derive(Debug, Clone)]
pub struct Site {
    pub kind: SiteKind,
    pub start: Pos,
    pub end: Pos,
    /// For an arm: what decides (`if`, `switch`, `try`, `loop`), where it starts,
    /// the arm's label (`then`, `elseif`, `else`, `case`, `default`, `try`,
    /// `catch`, `finally`, `body`, `skip`) and its position within the decision.
    pub decision: &'static str,
    pub decision_start: Pos,
    pub label: &'static str,
    pub arm: u16,
    /// An arm with no statement to count (an empty body) is registered, so the
    /// report can say so, but nothing counts it: `false`.
    pub measurable: bool,
    /// For an arm: the extent `(from, to)` of the expression the decision tests (an `if` /
    /// `else if` condition, a loop's condition, the `switch` expression), `to` exclusive;
    /// `None` when there is none to measure. Columns are 0-based like every [`Pos`].
    pub condition: Option<(Pos, Pos)>,
    /// An arm of an EXPRESSION decision (`and`, `or`, `ternary`, `elvis`): the extent of the part
    /// of the source this arm tells about (the operand tested, the `then` result, ...), `to`
    /// exclusive. For these arms `decision_start` is `{ line: the line of the statement the
    /// expression is in, offset: where the decision's first part starts }` and `decision_end`
    /// is where it ends, so two decisions that start at the same place (`a && b && c`) differ.
    pub part: Option<(Pos, Pos)>,
    /// The two parts the decision's `condition` runs between (first part, last part), raw.
    pub whole: Option<[(Pos, Pos); 2]>,
    pub decision_end: u32,
}

#[derive(Clone)]
struct FileCov {
    path: String,
    /// `path` canonicalised, when the file system could.
    canon: String,
    sites: Arc<Vec<Site>>,
    hits: Vec<u64>,
    /// Forgotten by [`forget_file`]: the slot stays (ids are positions and compiled
    /// code still carries them) but holds no sites, and a late hit finds nothing.
    forgotten: bool,
    /// CRC-32 of the raw bytes this compile read, when the caller knew them.
    crc: Option<u32>,
    /// Compiled by the analysis API, not by running code.
    analysis: bool,
}

struct Registry {
    files: Vec<FileCov>,
}

/// Start recording a compilation of `path`; returns the id its ops carry.
pub fn begin_file(path: &str) -> u32 {
    let canon = canonical(path);
    let crc = COMPILE_CRC.with(|c| c.take());
    let analysis = ANALYSIS.with(|c| c.get());
    let mut r = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    r.files.push(FileCov { path: path.to_string(), canon, sites: Arc::new(Vec::new()), hits: Vec::new(), forgotten: false, crc, analysis });
    (r.files.len() - 1) as u32
}

/// Register a site of `file`; returns the site id its op carries.
pub fn add_site(file: u32, site: Site) -> u32 {
    let mut r = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    let f = &mut r.files[file as usize];
    Arc::make_mut(&mut f.sites).push(site);
    f.hits.push(0);
    (f.sites.len() - 1) as u32
}

/// Count one execution of a site.
///
/// Only the "is anything counting?" test is inlined into the interpreter's dispatch loop; the rest
/// lives out of line, so a process that is not measuring pays one relaxed load and a branch.
#[inline(always)]
pub fn hit(file: u32, site: u32) {
    if !COUNTING.load(Ordering::Relaxed) {
        return;
    }
    hit_counting(file, site);
}

#[inline(never)]
fn hit_counting(file: u32, site: u32) {
    // A request (or a task of one) is running somewhere: this thread may be recording for it.
    if RUNNING.load(Ordering::Relaxed) != 0 && request_hit(file, site) {
        return;
    }
    let mut r = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(h) = r.files.get_mut(file as usize).and_then(|f| f.hits.get_mut(site as usize)) {
        *h += 1;
    }
}

/// At most this many finished reports are kept (the oldest goes first).
pub const MAX_FINISHED_REQUESTS: usize = 256;
/// A finished report older than this is dropped.
pub const REQUEST_TTL: std::time::Duration = std::time::Duration::from_secs(600);

/// Requests and tasks of requests that have not ended: the hit path reads this to know whether
/// to look for a request at all (0: no cost beyond one relaxed load).
static RUNNING: AtomicUsize = AtomicUsize::new(0);
/// Requests that have begun and not ended (what [`requests_running`] answers).
static REQ_RUNNING: AtomicUsize = AtomicUsize::new(0);
static LIVE_READ: AtomicBool = AtomicBool::new(false);
/// Taken (first) by everything that folds a request into the global counters and by a live
/// global read, so a request is counted once, folded or running, never both.
static FOLD: Mutex<()> = Mutex::new(());
static REQUESTS: Mutex<Requests> = Mutex::new(Requests { by_id: BTreeMap::new() });

thread_local! {
    /// The request this thread records for.
    static CURRENT: RefCell<Option<Arc<Request>>> = const { RefCell::new(None) };
}

struct Requests {
    by_id: BTreeMap<String, Arc<Request>>,
}

/// One request's counters. The mutex is the request's own (a thread, and the tasks it started):
/// it is uncontended, which is the point of keeping the counts apart from the global ones.
pub struct Request {
    id: String,
    inner: Mutex<ReqInner>,
}

struct ReqInner {
    /// By file id (the compilation the probe belongs to).
    files: Vec<Option<ReqFile>>,
    /// Set when the request ends: hits that still arrive (a task that outlived it) go global.
    ended: Option<Instant>,
    /// Added to the global counters (by its end or by `stop()`): never again.
    folded: bool,
    /// Began in a capture that `start()` has since replaced: never folded into the new one.
    orphan: bool,
}

#[derive(Clone)]
struct ReqFile {
    path: String,
    canon: String,
    /// The sites as they were when the request first ran the file: `recompile` forgets the
    /// global ones, a request keeps what it recorded (contract 10.8 P5).
    sites: Arc<Vec<Site>>,
    hits: Vec<u64>,
    crc: Option<u32>,
}

/// What a task started by a request carries to its thread.
#[derive(Clone)]
pub struct RequestHandle(Arc<Request>);

/// Counts the task as running, and records for its request, until dropped.
pub struct TaskGuard {
    previous: Option<Arc<Request>>,
}

impl Drop for TaskGuard {
    fn drop(&mut self) {
        CURRENT.with(|c| *c.borrow_mut() = self.previous.take());
        RUNNING.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Request {
    /// Count one hit for the request. `false`: the request is over (the hit is the global one's).
    fn hit(&self, file: u32, site: u32) -> bool {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.ended.is_some() && !g.orphan {
            return false;
        }
        let f = file as usize;
        if g.files.len() <= f {
            g.files.resize(f + 1, None);
        }
        if g.files[f].is_none() {
            let r = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
            let Some(fc) = r.files.get(f) else { return true };
            if fc.forgotten {
                return true;
            }
            g.files[f] = Some(ReqFile {
                path: fc.path.clone(),
                canon: fc.canon.clone(),
                sites: Arc::clone(&fc.sites),
                hits: vec![0; fc.sites.len()],
                crc: fc.crc,
            });
        }
        if let Some(rf) = g.files[f].as_mut() {
            let s = site as usize;
            if s >= rf.hits.len() {
                rf.hits.resize(s + 1, 0);
            }
            rf.hits[s] += 1;
        }
        true
    }
}

/// `hit`'s request half: `true` when the hit was the current request's.
#[inline]
fn request_hit(file: u32, site: u32) -> bool {
    CURRENT.with(|c| match c.borrow().as_ref() {
        Some(r) => r.hit(file, site),
        None => false,
    })
}

/// Fold what `req` counted into the global counters, once.
fn fold(req: &Request) {
    let _fold = FOLD.lock().unwrap_or_else(|e| e.into_inner());
    let mut g = req.inner.lock().unwrap_or_else(|e| e.into_inner());
    if g.folded {
        return;
    }
    g.folded = true;
    if g.orphan {
        return;
    }
    let mut r = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    for (i, rf) in g.files.iter().enumerate() {
        let (Some(rf), Some(fc)) = (rf, r.files.get_mut(i)) else { continue };
        if fc.forgotten {
            continue;
        }
        for (h, add) in fc.hits.iter_mut().zip(&rf.hits) {
            *h += add;
        }
    }
}

/// Open the request `id` on this thread. `Err` when `id` names a request that has not ended, or
/// this thread is already in one.
pub fn begin_request(id: &str) -> Result<(), String> {
    if !provider_enabled() {
        return Err("coverage is not enabled".to_string());
    }
    if CURRENT.with(|c| c.borrow().as_ref().is_some_and(|r| r.inner.lock().map(|g| g.ended.is_none()).unwrap_or(false))) {
        return Err("this thread is already in a request".to_string());
    }
    let req = Arc::new(Request {
        id: id.to_string(),
        inner: Mutex::new(ReqInner { files: Vec::new(), ended: None, folded: false, orphan: false }),
    });
    {
        let mut rs = REQUESTS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(old) = rs.by_id.get(id) {
            if old.inner.lock().map(|g| g.ended.is_none()).unwrap_or(false) {
                return Err(format!("the request [{id}] has not ended"));
            }
        }
        rs.by_id.insert(id.to_string(), Arc::clone(&req));
    }
    RUNNING.fetch_add(1, Ordering::Relaxed);
    REQ_RUNNING.fetch_add(1, Ordering::Relaxed);
    CURRENT.with(|c| *c.borrow_mut() = Some(req));
    Ok(())
}

/// End the request: its counts are folded into the global ones and its report stays readable
/// until [`release_request`], the cap or the TTL. `false` for an id that is not known.
pub fn end_request(id: &str) -> bool {
    let req = {
        let rs = REQUESTS.lock().unwrap_or_else(|e| e.into_inner());
        match rs.by_id.get(id) {
            Some(r) => Arc::clone(r),
            None => return false,
        }
    };
    let first = {
        let mut g = req.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.ended.is_none() {
            g.ended = Some(Instant::now());
            true
        } else {
            false
        }
    };
    if first {
        fold(&req);
        RUNNING.fetch_sub(1, Ordering::Relaxed);
        REQ_RUNNING.fetch_sub(1, Ordering::Relaxed);
        CURRENT.with(|c| {
            let mut c = c.borrow_mut();
            if c.as_ref().is_some_and(|r| Arc::ptr_eq(r, &req)) {
                *c = None;
            }
        });
    }
    prune_requests();
    true
}

/// Free the report of a request (nothing for an unknown id, and nothing for one still running).
pub fn release_request(id: &str) {
    let mut rs = REQUESTS.lock().unwrap_or_else(|e| e.into_inner());
    if rs.by_id.get(id).is_some_and(|r| r.inner.lock().map(|g| g.ended.is_some()).unwrap_or(false)) {
        rs.by_id.remove(id);
    }
}

/// The id of the request this thread records for ("" outside one).
pub fn current_request() -> String {
    CURRENT.with(|c| match c.borrow().as_ref() {
        Some(r) if r.inner.lock().map(|g| g.ended.is_none()).unwrap_or(false) => r.id.clone(),
        _ => String::new(),
    })
}

/// How many requests and tasks of requests have not ended: while above 0 the global report
/// (without live read) and the reports of those requests are not final.
pub fn requests_running() -> usize {
    RUNNING.load(Ordering::Relaxed)
}

/// Whether a request is known and has not ended.
pub fn request_running(id: &str) -> bool {
    let rs = REQUESTS.lock().unwrap_or_else(|e| e.into_inner());
    rs.by_id.get(id).is_some_and(|r| r.inner.lock().map(|g| g.ended.is_none()).unwrap_or(false))
}

/// The ids of the reports held (running and finished), sorted.
pub fn request_ids() -> Vec<String> {
    REQUESTS.lock().unwrap_or_else(|e| e.into_inner()).by_id.keys().cloned().collect()
}

/// A global read also adds the requests that are running (low, never high, never decreasing).
pub fn set_live_global_read(on: bool) {
    LIVE_READ.store(on, Ordering::Relaxed);
}

pub fn live_global_read() -> bool {
    LIVE_READ.load(Ordering::Relaxed)
}

/// Drop finished reports past the TTL, then the oldest past the cap. Running ones stay.
fn prune_requests() {
    let mut rs = REQUESTS.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    let mut finished: Vec<(Instant, String)> = Vec::new();
    for (id, r) in rs.by_id.iter() {
        if let Some(t) = r.inner.lock().ok().and_then(|g| g.ended) {
            finished.push((t, id.clone()));
        }
    }
    finished.sort();
    let mut keep = finished.len();
    for (t, id) in &finished {
        if now.duration_since(*t) > REQUEST_TTL || keep > MAX_FINISHED_REQUESTS {
            rs.by_id.remove(id);
            keep -= 1;
        }
    }
}

/// `stop()`'s part: the running requests are added to the global counters now, each once.
fn fold_running() {
    for r in running_requests() {
        fold(&r);
    }
}

/// `start()`'s part: the reports of the capture that ends are forgotten; a request still
/// running goes on and ends into the capture it began in, not the new one. The request that
/// calls `start()` is the exception: it begins again, empty, in the new capture.
fn forget_requests() {
    let caller = CURRENT.with(|c| c.borrow().clone());
    let mut rs = REQUESTS.lock().unwrap_or_else(|e| e.into_inner());
    rs.by_id.retain(|_, r| {
        let mut g = r.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.ended.is_none() {
            if caller.as_ref().is_some_and(|c| Arc::ptr_eq(c, r)) {
                g.files.clear();
                g.folded = false;
                g.orphan = false;
            } else {
                g.orphan = true;
            }
            true
        } else {
            false
        }
    });
}

/// The request of the current thread, to hand to a task it starts (`None` outside a request or
/// when it has ended: a task that begins after the request is over is not credited).
pub fn request_handle() -> Option<RequestHandle> {
    CURRENT.with(|c| {
        c.borrow().as_ref().filter(|r| r.inner.lock().map(|g| g.ended.is_none()).unwrap_or(false)).map(|r| RequestHandle(Arc::clone(r)))
    })
}

/// On the task's thread: record for the request of the task's parent until the guard drops.
pub fn adopt_request(h: RequestHandle) -> Option<TaskGuard> {
    // A request that ended in between is not credited with what the task runs from now on.
    if h.0.inner.lock().map(|g| g.ended.is_some()).unwrap_or(true) {
        return None;
    }
    RUNNING.fetch_add(1, Ordering::Relaxed);
    let previous = CURRENT.with(|c| c.borrow_mut().replace(h.0));
    Some(TaskGuard { previous })
}

/// What a request recorded, as `FileCov`s for [`build_report`]: the files it ran, with ITS hits.
fn request_files(id: &str) -> Option<Vec<FileCov>> {
    let req = REQUESTS.lock().unwrap_or_else(|e| e.into_inner()).by_id.get(id).cloned()?;
    let g = req.inner.lock().unwrap_or_else(|e| e.into_inner());
    Some(
        g.files
            .iter()
            .flatten()
            .map(|rf| FileCov {
                path: rf.path.clone(),
                canon: rf.canon.clone(),
                sites: Arc::clone(&rf.sites),
                hits: rf.hits.clone(),
                forgotten: false,
                crc: rf.crc,
                analysis: false,
            })
            .collect(),
    )
}

fn running_requests() -> Vec<Arc<Request>> {
    let rs = REQUESTS.lock().unwrap_or_else(|e| e.into_inner());
    rs.by_id.values().filter(|r| r.inner.lock().map(|g| g.ended.is_none()).unwrap_or(false)).cloned().collect()
}

// ---- automatic mode: every request is a request -------------------------------------------

static AUTO: AtomicBool = AtomicBool::new(false);
static AUTO_SEQ: AtomicUsize = AtomicUsize::new(1);

/// From now on every request the server (or the CLI) starts is a request of its own, named
/// `auto-<n>`. A request already running is not touched.
pub fn set_per_request_auto(on: bool) {
    AUTO.store(on && provider_enabled(), Ordering::Relaxed);
}

pub fn per_request_auto() -> bool {
    AUTO.load(Ordering::Relaxed)
}

/// Held for the length of one request on its thread. With the automatic mode on it began a
/// request of its own; whatever the mode, a request left open on this thread (a `beginRequest`
/// never ended: an abort, a timeout, an error) ends when the request does.
pub struct RequestScope {
    auto: Option<String>,
}

/// Call at the start of every request. Free (one atomic load) while coverage is not enabled.
pub fn request_scope() -> Option<RequestScope> {
    if !ENABLED.load(Ordering::Relaxed) {
        return None;
    }
    let mut auto = None;
    if AUTO.load(Ordering::Relaxed) && current_request().is_empty() {
        let id = format!("auto-{}", AUTO_SEQ.fetch_add(1, Ordering::Relaxed));
        if begin_request(&id).is_ok() {
            auto = Some(id);
        }
    }
    Some(RequestScope { auto })
}

impl Drop for RequestScope {
    fn drop(&mut self) {
        let open = current_request();
        if !open.is_empty() {
            end_request(&open);
        } else if let Some(id) = self.auto.take() {
            end_request(&id);
        }
    }
}

/// Forget every count (the sites stay registered).
pub fn reset() {
    let mut r = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    for f in r.files.iter_mut() {
        f.hits.iter_mut().for_each(|h| *h = 0);
    }
}

/// One statement in a report.
#[derive(Debug, Clone)]
pub struct StatementReport {
    pub start: Pos,
    pub end: Pos,
    pub hits: u64,
}

/// One arm of a decision in a report.
#[derive(Debug, Clone)]
pub struct ArmReport {
    pub label: &'static str,
    pub arm: u16,
    pub start: Pos,
    pub end: Pos,
    pub hits: u64,
    /// `false` for an arm with no body to count (see [`Site::measurable`]).
    pub measurable: bool,
    /// See [`Site::condition`].
    pub condition: Option<(Pos, Pos)>,
    /// See [`Site::part`].
    pub part: Option<(Pos, Pos)>,
    /// See [`Site::whole`].
    pub whole: Option<[(Pos, Pos); 2]>,
}

#[derive(Debug, Clone)]
pub struct BranchReport {
    pub decision: &'static str,
    pub start: Pos,
    /// See [`Site::decision_end`] (0 for a statement decision).
    pub end_key: u32,
    pub arms: Vec<ArmReport>,
    /// How many times the statement that holds the decision (the `if`, the loop, the
    /// `try`, the `switch`) was reached: the hits of the one counted statement that starts
    /// where the decision starts. `None` when there is not exactly one (then nothing is
    /// claimed). With the arms it gives `reached` without guessing.
    pub entered: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct FileReport {
    pub path: String,
    pub statements: Vec<StatementReport>,
    pub branches: Vec<BranchReport>,
}

/// Merge the compilations `files` of one source file into a report: sites that
/// are the same source construct (a `finally` body emitted once per exit path, a
/// file compiled twice) are one, and their hits add up.
fn build_report(path: &str, files: &[&FileCov]) -> FileReport {
    let mut rep = FileReport { path: path.to_string(), ..Default::default() };
    // statement (start offset, end offset) / (decision start, decision kind) -> index
    let mut stmt_ix: BTreeMap<(u32, u32), usize> = BTreeMap::new();
    let mut branch_ix: BTreeMap<(u32, u32, &str), usize> = BTreeMap::new();
    for f in files {
        for (site, &hits) in f.sites.iter().zip(&f.hits) {
            match site.kind {
                SiteKind::Statement => {
                    let key = (site.start.offset, site.end.offset);
                    match stmt_ix.get(&key) {
                        Some(&i) => rep.statements[i].hits += hits,
                        None => {
                            stmt_ix.insert(key, rep.statements.len());
                            rep.statements.push(StatementReport { start: site.start, end: site.end, hits });
                        }
                    }
                }
                SiteKind::Arm => {
                    let key = (site.decision_start.offset, site.decision_end, site.decision);
                    let bi = match branch_ix.get(&key) {
                        Some(&i) => i,
                        None => {
                            branch_ix.insert(key, rep.branches.len());
                            rep.branches.push(BranchReport { decision: site.decision, start: site.decision_start, end_key: site.decision_end, arms: Vec::new(), entered: None });
                            rep.branches.len() - 1
                        }
                    };
                    let arms = &mut rep.branches[bi].arms;
                    match arms.iter_mut().find(|a| a.arm == site.arm && a.label == site.label) {
                        Some(a) => {
                            a.hits += hits;
                            a.measurable |= site.measurable;
                            a.condition = a.condition.or(site.condition);
                        }
                        None => arms.push(ArmReport { label: site.label, arm: site.arm, start: site.start, end: site.end, hits, measurable: site.measurable, condition: site.condition, part: site.part, whole: site.whole }),
                    }
                }
            }
        }
    }
    rep.statements.sort_by_key(|s| (s.start.offset, s.end.offset));
    rep.branches.sort_by_key(|b| (b.start.offset, b.end_key));
    for b in rep.branches.iter_mut() {
        b.arms.sort_by_key(|a| a.arm);
        if is_expression_decision(b.decision) {
            continue;
        }
        let mut at = rep.statements.iter().filter(|s| s.start.offset == b.start.offset);
        b.entered = match (at.next(), at.next()) {
            (Some(s), None) => Some(s.hits),
            _ => None,
        };
    }
    rep
}

/// Every statement site registered for `path`, as compiled and counted: NOT merged by
/// position (see [`snapshot`]). For tests that assert how many statements a source
/// construct registers.
pub fn raw_statements(path: &str) -> Vec<StatementReport> {
    let r = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    r.files
        .iter()
        .filter(|f| f.path == path && !f.forgotten)
        .flat_map(|f| f.sites.iter().zip(&f.hits))
        .filter(|(s, _)| s.kind == SiteKind::Statement)
        .map(|(s, &hits)| StatementReport { start: s.start, end: s.end, hits })
        .collect()
}

/// The recorded coverage, one entry per file, merged across recompilations and
/// duplicated code, ordered by path then position.
pub fn snapshot() -> Vec<FileReport> {
    // Copy the counts out under the lock (request threads take it on every hit);
    // the merge below runs without it.
    let files = global_files(|f| !f.forgotten);
    let mut by_path: BTreeMap<&str, Vec<&FileCov>> = BTreeMap::new();
    for f in &files {
        by_path.entry(f.path.as_str()).or_default().push(f);
    }
    by_path.into_iter().map(|(path, fs)| build_report(path, &fs)).collect()
}

/// Forget everything recorded for the file at `path` (as given, or canonical): the counts
/// and the sites of every compilation of it. Returns how many compilations were dropped.
/// The slots keep their ids (compiled code that is still running carries them; its late
/// hits find no site and count nothing), but hold no sites any more.
pub fn forget_file(path: &str) -> usize {
    let canon = canonical(path);
    let mut r = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    let mut n = 0;
    for f in r.files.iter_mut().filter(|f| !f.forgotten && (f.path == path || f.canon == canon || f.canon == path)) {
        f.sites = Arc::new(Vec::new());
        f.hits = Vec::new();
        f.forgotten = true;
        n += 1;
    }
    n
}

/// Canonical paths of the files the recorder compiled that had nothing to count (no
/// statement site: an interface, an empty component), sorted. Forgotten files are not listed.
pub fn unmeasured_files() -> Vec<String> {
    let r = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    let mut with: BTreeSet<&str> = BTreeSet::new();
    let mut all: BTreeSet<&str> = BTreeSet::new();
    for f in r.files.iter().filter(|f| !f.forgotten) {
        let key = if f.canon.is_empty() { f.path.as_str() } else { f.canon.as_str() };
        all.insert(key);
        if f.sites.iter().any(|s| s.kind == SiteKind::Statement) {
            with.insert(key);
        }
    }
    all.difference(&with).map(|p| p.to_string()).collect()
}

/// The files of the global report matching `keep`, as copies (a reader works without the lock).
/// With the live global read on, what the running requests have counted so far is added.
fn global_files(keep: impl Fn(&FileCov) -> bool) -> Vec<FileCov> {
    let live = LIVE_READ.load(Ordering::Relaxed) && REQ_RUNNING.load(Ordering::Relaxed) != 0;
    // Taken first, as `fold` does: a request is counted once, folded or running, never both.
    let _fold = if live { Some(FOLD.lock().unwrap_or_else(|e| e.into_inner())) } else { None };
    let mut files: Vec<(usize, FileCov)> = {
        let r = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        r.files.iter().enumerate().filter(|(_, f)| keep(f)).map(|(i, f)| (i, f.clone())).collect()
    };
    if live {
        for req in running_requests() {
            let g = req.inner.lock().unwrap_or_else(|e| e.into_inner());
            if g.folded || g.orphan {
                continue;
            }
            for (i, f) in files.iter_mut() {
                if let Some(Some(rf)) = g.files.get(*i) {
                    for (h, add) in f.hits.iter_mut().zip(&rf.hits) {
                        *h += add;
                    }
                }
            }
        }
    }
    files.into_iter().map(|(_, f)| f).collect()
}

/// [`view_of`] for a consumer that wants the CURRENT source's sites even when what ran was
/// other source (`fileHits`): never [`FileView::Stale`]. Counts that were recorded for the
/// current bytes are used; otherwise it is `Unseen` (the caller compiles it for analysis).
pub fn view_current(path: &str, crc: u32) -> FileView {
    match view_of(path, crc) {
        FileView::Stale => {
            let canon = canonical(path);
            let files = global_files(|f| !f.forgotten && (f.path == path || f.canon == canon || f.canon == path) && f.crc == Some(crc));
            if files.is_empty() {
                FileView::Unseen
            } else {
                let refs: Vec<&FileCov> = files.iter().collect();
                FileView::Measured(build_report(path, &refs))
            }
        }
        v => v,
    }
}

/// What the analysis API knows about one source file.
#[derive(Debug, Clone)]
pub enum FileView {
    /// Compiled with probes by running code, from the source it has now.
    Measured(FileReport),
    /// Compiled with probes by running code, but the file has changed since: its
    /// figures describe other source.
    Stale,
    /// Never compiled by this process (or only by the analysis): the caller
    /// compiles it with [`with_analysis_compile`] to learn its sites.
    Unseen,
}

/// The recorded coverage of the file at `path` (as given, or canonical) whose
/// current raw bytes have CRC-32 `crc`. A compile that did not know its CRC (the
/// CLI's own script) is taken to match.
pub fn view_of(path: &str, crc: u32) -> FileView {
    let canon = canonical(path);
    let files = global_files(|f| !f.forgotten && (f.path == path || f.canon == canon || f.canon == path));
    view_from(path, crc, files)
}

/// [`view_of`] for what one request recorded: the files it ran with ITS counts, and the files
/// it did not run (known to the global report) with none. An id that is not known is a request
/// that ran nothing.
pub fn view_of_request(path: &str, crc: u32, id: &str) -> FileView {
    let canon = canonical(path);
    let matches = |f: &FileCov| !f.forgotten && (f.path == path || f.canon == canon || f.canon == path);
    let mut files: Vec<FileCov> = request_files(id).unwrap_or_default().into_iter().filter(|f| matches(f)).collect();
    if files.is_empty() {
        files = global_files(matches);
        for f in files.iter_mut() {
            f.hits.iter_mut().for_each(|h| *h = 0);
        }
    }
    view_from(path, crc, files)
}

fn view_from(path: &str, crc: u32, files: Vec<FileCov>) -> FileView {
    let current = |f: &&FileCov| f.crc.map_or(true, |c| c == crc);
    let mine: Vec<&FileCov> = files.iter().filter(current).collect();
    let ran: Vec<&FileCov> = mine.iter().copied().filter(|f| !f.analysis).collect();
    if !ran.is_empty() {
        // Count what running code recorded; an analysis compile adds only zeros.
        return FileView::Measured(build_report(path, &ran));
    }
    if files.iter().any(|f| !f.analysis) {
        // Run under other source than the file has now.
        return FileView::Stale;
    }
    if !mine.is_empty() {
        return FileView::Measured(build_report(path, &mine));
    }
    FileView::Unseen
}

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o
}

fn pos_json(p: Pos) -> String {
    format!("{{\"line\":{},\"column\":{},\"offset\":{}}}", p.line, p.column, p.offset)
}

/// Whether no file has been registered: there is nothing to report yet.
pub fn is_empty() -> bool {
    snapshot().is_empty()
}

/// The report as JSON:
/// `{ "files": [ { "path", "statements": [ {start,end,hits} ], "branches": [ {decision,start,arms:[{label,arm,start,end,hits}]} ] } ] }`.
pub fn report_json() -> String {
    let mut o = String::from("{\"files\":[");
    for (i, f) in snapshot().iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        o.push_str(&format!("{{\"path\":\"{}\",\"statements\":[", esc(&f.path)));
        for (j, s) in f.statements.iter().enumerate() {
            if j > 0 {
                o.push(',');
            }
            o.push_str(&format!("{{\"start\":{},\"end\":{},\"hits\":{}}}", pos_json(s.start), pos_json(s.end), s.hits));
        }
        o.push_str("],\"branches\":[");
        for (j, b) in f.branches.iter().enumerate() {
            if j > 0 {
                o.push(',');
            }
            o.push_str(&format!("{{\"decision\":\"{}\",\"start\":{},\"arms\":[", b.decision, pos_json(b.start)));
            for (k, a) in b.arms.iter().enumerate() {
                if k > 0 {
                    o.push(',');
                }
                o.push_str(&format!(
                    "{{\"label\":\"{}\",\"arm\":{},\"start\":{},\"end\":{},\"hits\":{}{}}}",
                    a.label, a.arm, pos_json(a.start), pos_json(a.end), a.hits,
                    if a.measurable { "" } else { ",\"measurable\":false" }
                ));
            }
            o.push_str("]}");
        }
        o.push_str("]}");
    }
    o.push_str("]}");
    o
}

/// One arm of a [`Decision`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionArm {
    pub label: &'static str,
    pub hits: u64,
    /// `false`: the arm has no body to count, or its count cannot be derived;
    /// `hits` is then 0 and means nothing.
    pub measurable: bool,
}

/// A decision as lucee-coverage's contract states it (`kind`, `line`, `reached`,
/// `arms`): what the provider API returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    /// `if`, `switch`, `loop` or `catch`.
    pub kind: &'static str,
    pub line: u32,
    /// Source offset the decision starts at (the tie-break inside a line).
    pub offset: u32,
    /// Times the decision was evaluated; -1 when that cannot be known.
    pub reached: i64,
    pub arms: Vec<DecisionArm>,
    /// The extent of the tested expression `(from, to)`, `to` exclusive, when the decision
    /// has one (an `if` / `else if` condition, a loop condition, the `switch` expression).
    pub condition: Option<(Pos, Pos)>,
    /// The parts of the source the decision tells about (`and` / `or`: the operand tested;
    /// `ternary`: the `then` and `else` results; `elvis`: the left side and the right side).
    /// Only expression decisions have any. Raw: see [`complete_decisions`].
    pub spans: Vec<DecisionSpan>,
    /// The two parts `condition` runs between (first, last), raw; expression decisions only.
    pub whole: Option<[(Pos, Pos); 2]>,
}

/// One span of an expression [`Decision`]: `to` exclusive, `hits` as often as it was evaluated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionSpan {
    pub from: Pos,
    pub to: Pos,
    pub hits: u64,
    /// The label of the decision's arm the span is evaluated for (`then`, `else`, `right`);
    /// `None` on the part that is tested (an operand, the left side of an elvis).
    pub arm: Option<&'static str>,
}

/// The kinds of decision that live inside expressions.
pub fn is_expression_decision(kind: &str) -> bool {
    matches!(kind, "and" | "or" | "ternary" | "elvis")
}

/// How a decision is measured, following lucee-coverage:
///
/// * an `if` / `else if` / `else` chain is one decision per condition, each with
///   two arms, `then` and `else`: the condition's body, and "not taken" (the
///   next `else if`, the `else`, or nothing). An `else if` is its own decision,
///   on its own line. An explicitly empty body is not measurable (the arm stays,
///   marked so);
/// * a `switch` is one decision, one arm per `case` body and the default;
/// * a loop has one arm, "body entered";
/// * a `try` is a `catch` decision, one arm per `catch` (the `try` body always
///   runs and `finally` is not a decision).
///
/// `reached` is the sum of the arms of an `if` / `switch` when every arm is
/// counted (an `else if` was reached as often as the condition before it was
/// false), and -1 otherwise, and for a loop or a `catch`: the statement that
/// holds them cannot be told from the other statements a tag lowers to at the
/// same position, so its count is not used.
pub fn decisions_of(b: &BranchReport) -> Vec<Decision> {
    let arm = |label: &'static str, hits: u64, measurable: bool| DecisionArm { label, hits, measurable };
    match b.decision {
        k if is_expression_decision(k) => expression_decision(b).into_iter().collect(),
        "try" => {
            let arms: Vec<DecisionArm> = b.arms.iter().filter(|a| a.label == "catch").map(|a| arm("catch", a.hits, a.measurable)).collect();
            if arms.is_empty() {
                return vec![];
            }
            vec![Decision { kind: "catch", line: b.start.line, offset: b.start.offset, reached: b.entered.map_or(-1, |h| h as i64), arms, condition: None, spans: vec![], whole: None }]
        }
        "if" => {
            let conds: Vec<&ArmReport> = b.arms.iter().filter(|a| a.label == "then" || a.label == "elseif").collect();
            let else_arm = b.arms.iter().find(|a| a.label == "else");
            let mut out = Vec::new();
            // How often the condition `i` was evaluated, as far as it can be known.
            let mut reached: Option<u64> = b.entered;
            if conds.is_empty() {
                // Only an `else` was registered (the `then` was a generated one).
                if let Some(e) = else_arm {
                    out.push(Decision { kind: "if", line: b.start.line, offset: b.start.offset, reached: reached.map_or(-1, |h| h as i64), arms: vec![arm("else", e.hits, e.measurable)], condition: None, spans: vec![], whole: None });
                }
                return out;
            }
            for (i, c) in conds.iter().enumerate() {
                let last = i + 1 == conds.len();
                let (line, offset) = if i == 0 { (b.start.line, b.start.offset) } else { (c.start.line, c.start.offset) };
                // The later arms are all counted: their sum is exactly how often
                // this condition was false. Otherwise subtract what is known.
                let later_known = conds[i + 1..].iter().all(|x| x.measurable) && else_arm.map_or(true, |e| e.measurable);
                let later_sum = conds[i + 1..].iter().map(|x| x.hits).sum::<u64>() + else_arm.map_or(0, |e| e.hits);
                if reached.is_none() && c.measurable && later_known {
                    reached = Some(c.hits + later_sum);
                }
                let not_taken: Option<u64> = if last {
                    None
                } else if later_known {
                    Some(later_sum)
                } else {
                    match (reached, c.measurable) {
                        (Some(r), true) => r.checked_sub(c.hits),
                        _ => None,
                    }
                };
                let else_side = if last {
                    match else_arm {
                        Some(e) => arm("else", e.hits, e.measurable),
                        None => arm("else", 0, false),
                    }
                } else {
                    match not_taken {
                        Some(h) => arm("else", h, true),
                        None => arm("else", 0, false),
                    }
                };
                out.push(Decision {
                    kind: "if",
                    line,
                    offset,
                    reached: reached.map_or(-1, |h| h as i64),
                    arms: vec![arm("then", if c.measurable { c.hits } else { 0 }, c.measurable), else_side],
                    condition: c.condition,
                    spans: vec![],
                    whole: None,
                });
                reached = not_taken;
            }
            out
        }
        other => {
            let kind: &'static str = if other == "switch" { "switch" } else { "loop" };
            let arms: Vec<DecisionArm> = b.arms.iter().map(|a| arm(a.label, a.hits, a.measurable)).collect();
            if arms.is_empty() {
                return vec![];
            }
            let reached = match b.entered {
                Some(h) => h as i64,
                None if kind == "switch" && arms.iter().all(|a| a.measurable) => arms.iter().map(|a| a.hits as i64).sum(),
                None => -1,
            };
            let condition = b.arms.iter().find_map(|a| a.condition);
            vec![Decision { kind, line: b.start.line, offset: b.start.offset, reached, arms, condition, spans: vec![], whole: None }]
        }
    }
}

/// A decision inside an expression (contract 4, 10.1, 10.3). One `a && b` is TWO decisions:
/// the left operand (`left true` / `left false`) and the right one (`right true` /
/// `right false`), each with its own `reached`; `a && b && c` nests them. Every arm is
/// counted by a probe, so `reached` is the sum of the arms and every count is exact.
/// `ternary`: `then` / `else`; `elvis`: `left` (the value was there) / `right` (the default ran).
fn expression_decision(b: &BranchReport) -> Option<Decision> {
    if b.arms.len() != 2 {
        return None;
    }
    let arms: Vec<DecisionArm> = b.arms.iter().map(|a| DecisionArm { label: a.label, hits: a.hits, measurable: a.measurable }).collect();
    let reached: u64 = b.arms.iter().map(|a| a.hits).sum();
    let span = |a: &ArmReport, hits: u64, arm: Option<&'static str>| a.part.map(|(from, to)| DecisionSpan { from, to, hits, arm });
    let spans: Vec<DecisionSpan> = match b.decision {
        // the operand tested: evaluated whatever the outcome, so it belongs to no arm
        "and" | "or" => span(&b.arms[0], reached, None).into_iter().collect(),
        "ternary" => [span(&b.arms[0], b.arms[0].hits, Some(b.arms[0].label)), span(&b.arms[1], b.arms[1].hits, Some(b.arms[1].label))].into_iter().flatten().collect(),
        _ => [span(&b.arms[0], reached, None), span(&b.arms[1], b.arms[1].hits, Some(b.arms[1].label))].into_iter().flatten().collect(),
    };
    let whole = b.arms[0].whole;
    let kind: &'static str = match b.decision {
        "and" => "and",
        "or" => "or",
        "ternary" => "ternary",
        _ => "elvis",
    };
    Some(Decision {
        kind,
        line: b.start.line,
        offset: b.start.offset,
        reached: reached as i64,
        arms,
        condition: whole.map(|w| (w[0].0, w[1].1)),
        spans,
        whole,
    })
}

/// Complete the spans and conditions of the expression decisions against the source text
/// (`src`: the code points of the file, BOM removed), as the contract wants them: the
/// brackets that enclose a part are its own (`a || ( b )`: the right operand is `( b )`),
/// blanks are trimmed, and a range outside the file or empty is left out, never guessed.
/// Statement decisions are left as they are.
pub fn complete_decisions(decisions: &mut [Decision], src: &[char]) {
    let widen = |from: Pos, to: Pos| -> Option<(Pos, Pos)> { widen_part(src, from, to) };
    for d in decisions.iter_mut().filter(|d| is_expression_decision(d.kind)) {
        d.spans = std::mem::take(&mut d.spans)
            .into_iter()
            .filter_map(|s| widen(s.from, s.to).map(|(from, to)| DecisionSpan { from, to, ..s }))
            .collect();
        d.condition = match d.whole {
            Some([a, b]) => match (widen(a.0, a.1), widen(b.0, b.1)) {
                (Some(f), Some(l)) => Some((f.0, l.1)),
                _ => None,
            },
            None => None,
        };
    }
}

/// `pos` of code-point offset `offset` in `src`: 1-based line, 0-based column.
fn pos_at(src: &[char], offset: usize) -> Pos {
    let mut line = 1u32;
    let mut col_start = 0usize;
    for (i, c) in src.iter().take(offset).enumerate() {
        if *c == '\n' {
            line += 1;
            col_start = i + 1;
        }
    }
    Pos { line, column: (offset - col_start) as u32, offset: offset as u32 }
}

/// The index of the first char at or after `i` that is not a blank and not inside a comment.
fn skip_blank_and_comments(src: &[char], mut i: usize) -> usize {
    loop {
        while i < src.len() && src[i].is_whitespace() {
            i += 1;
        }
        if i + 1 < src.len() && src[i] == '/' && src[i + 1] == '/' {
            while i < src.len() && src[i] != '\n' {
                i += 1;
            }
        } else if i + 1 < src.len() && src[i] == '/' && src[i + 1] == '*' {
            i += 2;
            while i + 1 < src.len() && !(src[i] == '*' && src[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(src.len());
        } else {
            return i;
        }
    }
}

fn widen_part(src: &[char], from: Pos, to: Pos) -> Option<(Pos, Pos)> {
    let (mut a, mut b) = (from.offset as usize, to.offset as usize);
    if b <= a || b > src.len() {
        return None;
    }
    // Trim blanks at both ends.
    while a < b && src[a].is_whitespace() {
        a += 1;
    }
    while b > a && src[b - 1].is_whitespace() {
        b -= 1;
    }
    if b <= a {
        return None;
    }
    // A pair of brackets right around the part belongs to it, whatever sits between them and it
    // (blanks, `//` and `/* */` comments).
    loop {
        let r = skip_blank_and_comments(src, b);
        if r >= src.len() || src[r] != ')' {
            break;
        }
        // The nearest `(` before the part that only blanks and comments separate from it.
        let from_back = a.saturating_sub(600);
        let open = (from_back..a).rev().find(|&p| src[p] == '(' && skip_blank_and_comments(src, p + 1) == a);
        match open {
            Some(l) => {
                a = l;
                b = r + 1;
            }
            None => break,
        }
    }
    let (f, t) = if a == from.offset as usize && b == to.offset as usize { (from, to) } else { (pos_at(src, a), pos_at(src, b)) };
    Some((f, t))
}

/// Every decision of a file in contract order: by line, then source order.
pub fn file_decisions(f: &FileReport) -> Vec<Decision> {
    let mut v: Vec<Decision> = f.branches.iter().flat_map(decisions_of).collect();
    v.sort_by_key(|d| (d.line, d.offset));
    v
}

/// The executable lines of a file with their hits (the contract's `lines`):
/// statements add up on the line they start on; a decision on a line that holds
/// no statement of its own (`} else if (b) {`) adds that line, with as many hits
/// as it was reached, or the sum of its arms when `reached` is unknown.
pub fn file_lines(f: &FileReport) -> BTreeMap<u32, u64> {
    let mut lines: BTreeMap<u32, u64> = BTreeMap::new();
    for s in &f.statements {
        *lines.entry(s.start.line).or_insert(0) += s.hits;
    }
    let stmt_lines: BTreeSet<u32> = lines.keys().copied().collect();
    let mut added: BTreeMap<u32, u64> = BTreeMap::new();
    for d in file_decisions(f) {
        if stmt_lines.contains(&d.line) {
            continue;
        }
        let h = if d.reached >= 0 { d.reached as u64 } else { d.arms.iter().map(|a| a.hits).sum() };
        let e = added.entry(d.line).or_insert(0);
        *e = (*e).max(h);
    }
    lines.extend(added);
    lines
}

/// The hits of each counted statement of a file, keyed by the statement's START offset
/// (0-based, in code points): the contract's `fileHits`. Statements that share a start offset
/// (none does in the test corpus) have their hits added.
pub fn file_hits(f: &FileReport) -> BTreeMap<u32, u64> {
    let mut m: BTreeMap<u32, u64> = BTreeMap::new();
    for s in &f.statements {
        *m.entry(s.start.offset).or_insert(0) += s.hits;
    }
    m
}

/// A line on which some statements ran and some never did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartialLine {
    pub line: u32,
    /// How many statements start on the line (at least 2).
    pub statements: u32,
    /// How many of them never ran.
    pub not_run: u32,
}

/// The lines with two or more statements that START on them, of which some ran and some
/// never did (`partialLines` of the contract). Computed from the counts of the statements
/// only: a line with one statement is never listed (a function that was not called is a
/// line with 0 hits), and statements that all ran, or none did, are not partial.
pub fn partial_lines(f: &FileReport) -> Vec<PartialLine> {
    let mut by_line: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
    for s in &f.statements {
        let e = by_line.entry(s.start.line).or_insert((0, 0));
        e.0 += 1;
        if s.hits == 0 {
            e.1 += 1;
        }
    }
    by_line
        .into_iter()
        .filter(|(_, (n, not_run))| *n >= 2 && *not_run > 0 && *not_run < *n)
        .map(|(line, (statements, not_run))| PartialLine { line, statements, not_run })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arm(label: &'static str, n: u16, line: u32, hits: u64, measurable: bool) -> ArmReport {
        let p = Pos { line, column: 0, offset: line * 100 };
        ArmReport { label, arm: n, start: p, end: p, hits, measurable, condition: None, part: None, whole: None }
    }
    fn chain(arms: Vec<ArmReport>) -> BranchReport {
        BranchReport { decision: "if", start: Pos { line: 1, column: 0, offset: 100 }, end_key: 0, arms, entered: None }
    }
    fn shape(d: &Decision) -> (u32, i64, Vec<(&'static str, u64, bool)>) {
        (d.line, d.reached, d.arms.iter().map(|a| (a.label, a.hits, a.measurable)).collect())
    }

    #[test]
    fn else_if_is_its_own_decision_on_its_own_line() {
        // if (a) {..} else if (b) {..} else {..}: 5 evaluations, 1 / 1 / 3
        let b = chain(vec![arm("then", 0, 1, 1, true), arm("elseif", 1, 3, 1, true), arm("else", 2, 5, 3, true)]);
        let d = decisions_of(&b);
        assert_eq!(d.len(), 2);
        assert_eq!(shape(&d[0]), (1, 5, vec![("then", 1, true), ("else", 4, true)]));
        assert_eq!(shape(&d[1]), (3, 4, vec![("then", 1, true), ("else", 3, true)]));
    }

    #[test]
    fn an_empty_arm_stays_but_is_not_measurable_and_reached_is_not_invented() {
        // if (a) {} else {X}: the then has nothing to count
        let b = chain(vec![arm("then", 0, 1, 0, false), arm("else", 1, 2, 2, true)]);
        let d = decisions_of(&b);
        assert_eq!(shape(&d[0]), (1, -1, vec![("then", 0, false), ("else", 2, true)]));
        // if (a) {X} else {}: the explicit empty else
        let b = chain(vec![arm("then", 0, 1, 3, true), arm("else", 1, 2, 0, false)]);
        assert_eq!(shape(&decisions_of(&b)[0]), (1, -1, vec![("then", 3, true), ("else", 0, false)]));
    }

    #[test]
    fn a_middle_empty_arm_does_not_corrupt_the_not_taken_count() {
        // if (a) {X} else if (b) {} else {Z}: the empty elseif's entries are unknown, so is
        // how often `a` was false (elseif + else) and how often `a` was evaluated
        let b = chain(vec![arm("then", 0, 1, 4, true), arm("elseif", 1, 3, 0, false), arm("else", 2, 5, 3, true)]);
        let d = decisions_of(&b);
        assert_eq!(shape(&d[0]).2, vec![("then", 4, true), ("else", 0, false)]);
        assert_eq!(d[0].reached, -1);
        assert_eq!(shape(&d[1]), (3, -1, vec![("then", 0, false), ("else", 3, true)]));
    }

    #[test]
    fn switch_loop_and_catch() {
        let sw = BranchReport {
            decision: "switch",
            start: Pos { line: 2, column: 0, offset: 200 }, end_key: 0,
            arms: vec![arm("case", 0, 3, 1, true), arm("default", 1, 4, 2, true)],
            entered: None,
        };
        assert_eq!(shape(&decisions_of(&sw)[0]), (2, 3, vec![("case", 1, true), ("default", 2, true)]));
        let lp = BranchReport { decision: "loop", start: Pos { line: 7, column: 0, offset: 700 }, end_key: 0, arms: vec![arm("body", 0, 7, 9, true)], entered: None };
        let d = &decisions_of(&lp)[0];
        assert_eq!((d.kind, d.reached), ("loop", -1));
        // try: the try body and finally are not arms
        let tr = BranchReport {
            decision: "try",
            start: Pos { line: 9, column: 0, offset: 900 }, end_key: 0,
            arms: vec![arm("try", 0, 9, 4, true), arm("catch", 1, 11, 0, true), arm("finally", 2, 13, 4, true)],
            entered: None,
        };
        let d = &decisions_of(&tr)[0];
        assert_eq!((d.kind, d.arms.len(), d.arms[0].label), ("catch", 1, "catch"));
        let nocatch = BranchReport { decision: "try", start: tr.start, end_key: 0, arms: vec![arm("try", 0, 9, 4, true)], entered: None };
        assert!(decisions_of(&nocatch).is_empty());
    }

    #[test]
    fn the_statement_that_holds_a_decision_gives_reached_exactly() {
        // A loop entered 3 times, a catch whose try ran 3 times, an `if` with an empty arm.
        let lp = BranchReport { decision: "loop", start: Pos { line: 7, column: 0, offset: 700 }, end_key: 0, arms: vec![arm("body", 0, 7, 9, true)], entered: Some(3) };
        assert_eq!(decisions_of(&lp)[0].reached, 3);
        let tr = BranchReport { decision: "try", start: Pos { line: 9, column: 0, offset: 900 }, end_key: 0, arms: vec![arm("try", 0, 9, 4, true), arm("catch", 1, 11, 1, true)], entered: Some(4) };
        assert_eq!(decisions_of(&tr)[0].reached, 4);
        // if (a) {} else {X}: 2 evaluations, the else ran twice; then is not countable but reached is
        let mut b = chain(vec![arm("then", 0, 1, 0, false), arm("else", 1, 2, 2, true)]);
        b.entered = Some(5);
        assert_eq!(shape(&decisions_of(&b)[0]), (1, 5, vec![("then", 0, false), ("else", 2, true)]));
        // if (a) {X} else if (b) {} else {Z}: the first is reached as often as the statement was,
        // the else-if as often as the first was false; the empty arm's entries stay unknown
        let mut b = chain(vec![arm("then", 0, 1, 4, true), arm("elseif", 1, 3, 0, false), arm("else", 2, 5, 3, true)]);
        b.entered = Some(10);
        let d = decisions_of(&b);
        assert_eq!((d[0].reached, d[1].reached), (10, 6));
        // a switch whose stacked empty case cannot be counted is still reached as often as the statement
        let sw = BranchReport { decision: "switch", start: Pos { line: 2, column: 0, offset: 200 }, end_key: 0, arms: vec![arm("case", 0, 3, 0, false), arm("default", 1, 4, 2, true)], entered: Some(2) };
        assert_eq!(decisions_of(&sw)[0].reached, 2);
    }

    // ---- expression decisions ----

    fn p(offset: u32) -> Pos {
        Pos { line: 1, column: offset, offset }
    }
    fn earm(label: &'static str, n: u16, hits: u64, part: (u32, u32), whole: [(u32, u32); 2]) -> ArmReport {
        let w = |(a, b): (u32, u32)| (p(a), p(b));
        ArmReport { label, arm: n, start: p(part.0), end: p(part.1), hits, measurable: true, condition: None, part: Some(w(part)), whole: Some([w(whole[0]), w(whole[1])]) }
    }
    fn ebranch(kind: &'static str, start: u32, end_key: u32, arms: Vec<ArmReport>) -> BranchReport {
        BranchReport { decision: kind, start: p(start), end_key, arms, entered: None }
    }

    #[test]
    fn one_and_is_two_decisions_with_the_operand_as_span() {
        // `a && b` at 10..11 and 15..16: the left decision (a), the right one (b)
        let whole = [(10, 11), (15, 16)];
        let left = ebranch("and", 10, 11, vec![earm("left true", 0, 3, (10, 11), whole), earm("left false", 1, 2, (10, 11), whole)]);
        let right = ebranch("and", 15, 16, vec![earm("right true", 0, 1, (15, 16), whole), earm("right false", 1, 2, (15, 16), whole)]);
        let (l, r) = (&decisions_of(&left)[0], &decisions_of(&right)[0]);
        assert_eq!((l.kind, l.reached, l.condition), ("and", 5, Some((p(10), p(16)))));
        assert_eq!(l.spans, vec![DecisionSpan { from: p(10), to: p(11), hits: 5, arm: None }]);
        assert_eq!((r.reached, r.spans[0].hits, r.spans[0].arm), (3, 3, None));
        assert_eq!(r.arms.iter().map(|a| (a.label, a.hits)).collect::<Vec<_>>(), vec![("right true", 1), ("right false", 2)]);
    }

    #[test]
    fn ternary_and_elvis_spans_carry_their_arm() {
        let whole = [(0, 1), (9, 10)];
        let t = ebranch("ternary", 4, 1, vec![earm("then", 0, 2, (4, 5), whole), earm("else", 1, 3, (9, 10), whole)]);
        let d = &decisions_of(&t)[0];
        assert_eq!((d.reached, d.condition), (5, Some((p(0), p(10)))));
        assert_eq!(d.spans.iter().map(|s| (s.hits, s.arm)).collect::<Vec<_>>(), vec![(2, Some("then")), (3, Some("else"))]);
        let e = ebranch("elvis", 0, 1, vec![earm("left", 0, 4, (0, 1), [(0, 1), (5, 6)]), earm("right", 1, 1, (5, 6), [(0, 1), (5, 6)])]);
        let d = &decisions_of(&e)[0];
        assert_eq!(d.reached, 5);
        // the left side is evaluated whatever the outcome: no arm; the right side is the `right` arm
        assert_eq!(d.spans.iter().map(|s| (s.hits, s.arm)).collect::<Vec<_>>(), vec![(5, None), (1, Some("right"))]);
    }

    #[test]
    fn two_decisions_that_start_at_the_same_place_stay_apart() {
        // `a && b && c`: the outer left operand `a && b` and the inner left operand `a` both start at 0
        let outer = ebranch("and", 0, 6, vec![earm("left true", 0, 1, (0, 6), [(0, 6), (10, 11)]), earm("left false", 1, 1, (0, 6), [(0, 6), (10, 11)])]);
        let inner = ebranch("and", 0, 1, vec![earm("left true", 0, 1, (0, 1), [(0, 1), (5, 6)]), earm("left false", 1, 0, (0, 1), [(0, 1), (5, 6)])]);
        assert_ne!((outer.start.offset, outer.end_key), (inner.start.offset, inner.end_key));
    }

    #[test]
    fn spans_are_completed_with_their_brackets_and_comments() {
        let src: Vec<char> = "x = a || ( // note\n  b ) ;".chars().collect();
        // b is at 21..22; the brackets around it, with a comment after the opening one
        let b_from = src.iter().position(|c| *c == 'b').unwrap() as u32;
        let (f, t) = widen_part(&src, p(b_from), p(b_from + 1)).unwrap();
        let text: String = src[f.offset as usize..t.offset as usize].iter().collect();
        assert_eq!(text, "( // note\n  b )");
        assert_eq!((f.line, t.line), (1, 2));
        // not enclosed: `f( b )` is a call's argument list, not brackets around an operand when the
        // part is followed by an operator
        let src: Vec<char> = "if (a && b) {}".chars().collect();
        let (f, t) = widen_part(&src, p(4), p(5)).unwrap();
        assert_eq!((f.offset, t.offset), (4, 5));
        // outside the file: dropped, never guessed
        assert!(widen_part(&src, p(40), p(50)).is_none());
    }

    #[test]
    fn crc32_is_the_standard_one() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }
}
