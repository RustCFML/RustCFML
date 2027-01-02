mod engine_cfc_overlay;
/// Loading dynamic native extensions (`.rcx`).
#[cfg(not(target_arch = "wasm32"))]
pub mod extensions;
/// The `rustcfml ext …` subcommand.
#[cfg(not(target_arch = "wasm32"))]
mod ext_cli;
#[cfg(not(target_arch = "wasm32"))]
mod extension_host;
mod dispatch;
mod rewrite;
mod session;
mod mcp;
mod socketio;
mod websocket;
/// OpenTelemetry integration (observability Phase 3). Host-only, behind the
/// `obs-otel` feature — the heavy OTLP/reqwest/prometheus deps never reach wasm.
#[cfg(all(feature = "obs-otel", not(target_arch = "wasm32")))]
mod otel;
/// Native CPU/wall-clock sampling profiler (observability Phase 6). Unix-only,
/// behind the `obs-pprof` feature — wraps pprof-rs (SIGPROF).
#[cfg(all(feature = "obs-pprof", unix))]
mod pprof_profile;

/// Sampling heap profiler (`--memprofile`) — runtime-armed global allocator,
/// behind the `memprofile` feature. Public because the binary crate has to
/// install `SamplingAlloc` as `#[global_allocator]`.
#[cfg(all(feature = "memprofile", unix))]
pub mod memprofile;
/// `--max-memory`: process-wide footprint limit with 503 back-pressure.
pub mod memory_limit;

/// The allocator a `rustcfml` binary installs when the `mimalloc` feature is on.
/// Re-exported because a `#[global_allocator]` must be declared in the *binary*
/// crate, and `rustcfml --build`'s cocktail path synthesises its own `main.rs`
/// (see `build_cocktail_binary`). Without this, a self-compiled binary carrying
/// native modules would silently fall back to the system allocator and lose the
/// whole ~15% warm / ~19% boot win. Guarded to match `main.rs`: the two profiler
/// allocators win, since a build that asked for a heap profile must still get one.
#[cfg(all(
    feature = "mimalloc",
    not(feature = "dhat-heap"),
    not(all(feature = "memprofile", unix))
))]
pub type DefaultAlloc = AccountingAlloc;
#[cfg(all(
    feature = "mimalloc",
    not(feature = "dhat-heap"),
    not(all(feature = "memprofile", unix))
))]
pub const DEFAULT_ALLOC: DefaultAlloc = AccountingAlloc;

/// The release binary's global allocator: mimalloc, plus the per-thread byte
/// counts behind the debug footer's memory panel and the per-request memory
/// metrics (`cfml_common::mem_account`). Counting is on only while debugging is
/// enabled; otherwise each call adds one relaxed load and a predictable branch.
#[cfg(all(
    feature = "mimalloc",
    not(feature = "dhat-heap"),
    not(all(feature = "memprofile", unix))
))]
pub struct AccountingAlloc;

#[cfg(all(
    feature = "mimalloc",
    not(feature = "dhat-heap"),
    not(all(feature = "memprofile", unix))
))]
unsafe impl std::alloc::GlobalAlloc for AccountingAlloc {
    #[inline]
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        cfml_common::mem_account::note_alloc(layout.size());
        std::alloc::GlobalAlloc::alloc(&mimalloc::MiMalloc, layout)
    }
    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        cfml_common::mem_account::note_free(layout.size());
        std::alloc::GlobalAlloc::dealloc(&mimalloc::MiMalloc, ptr, layout)
    }
    #[inline]
    unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
        cfml_common::mem_account::note_alloc(layout.size());
        std::alloc::GlobalAlloc::alloc_zeroed(&mimalloc::MiMalloc, layout)
    }
    #[inline]
    unsafe fn realloc(
        &self,
        ptr: *mut u8,
        layout: std::alloc::Layout,
        new_size: usize,
    ) -> *mut u8 {
        cfml_common::mem_account::note_free(layout.size());
        cfml_common::mem_account::note_alloc(new_size);
        std::alloc::GlobalAlloc::realloc(&mimalloc::MiMalloc, ptr, layout, new_size)
    }
}

/// Counting global allocator for `frame-census` probe builds: forwards every
/// request to mimalloc and bumps a thread-local allocation tally that
/// `cfml_common::perf_counters::frame_census` reads at frame entry and exit.
///
/// Exact counts, not sampled stacks. The sampling profiler already in the tree
/// attributes allocations to SITES; this attributes them to FRAMES, which is the
/// axis the +496 ns/frame Preside surcharge lives on — and it does so without a
/// backtrace, so it cannot repeat the "27% allocator share" artifact that a
/// sampling profile produced on this workload.
///
/// `note_alloc` must not allocate: the thread-locals it touches are
/// const-initialised `Cell<u64>`s with no destructors, so TLS access never
/// re-enters the allocator.
#[cfg(all(
    feature = "frame-census",
    feature = "mimalloc",
    not(feature = "dhat-heap"),
    not(all(feature = "memprofile", unix))
))]
pub struct CountingAlloc;

#[cfg(all(
    feature = "frame-census",
    feature = "mimalloc",
    not(feature = "dhat-heap"),
    not(all(feature = "memprofile", unix))
))]
unsafe impl std::alloc::GlobalAlloc for CountingAlloc {
    #[inline]
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        cfml_common::perf_counters::frame_census::note_alloc(layout.size());
        std::alloc::GlobalAlloc::alloc(&mimalloc::MiMalloc, layout)
    }
    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        std::alloc::GlobalAlloc::dealloc(&mimalloc::MiMalloc, ptr, layout)
    }
    #[inline]
    unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
        cfml_common::perf_counters::frame_census::note_alloc(layout.size());
        std::alloc::GlobalAlloc::alloc_zeroed(&mimalloc::MiMalloc, layout)
    }
    #[inline]
    unsafe fn realloc(
        &self,
        ptr: *mut u8,
        layout: std::alloc::Layout,
        new_size: usize,
    ) -> *mut u8 {
        cfml_common::perf_counters::frame_census::note_alloc(new_size);
        std::alloc::GlobalAlloc::realloc(&mimalloc::MiMalloc, ptr, layout, new_size)
    }
}

use clap::Parser;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
// Code and branch coverage: the report, `RUSTCFML_COVERAGE`, `coverage.enabled`, the request and
// thread hooks. The real module needs the `coverage` feature; without it `coverage_off.rs`
// stands in and REFUSES to start when coverage was asked for (no silent no-op).
#[cfg(feature = "coverage")]
#[path = "coverage.rs"]
mod coverage;
#[cfg(not(feature = "coverage"))]
#[path = "coverage_off.rs"]
mod coverage;

/// `std::process::exit`, after writing the coverage report when one is wanted:
/// a run that fails with `exit(1)` is the one whose coverage people read.
fn exit(code: i32) -> ! {
    coverage::write_pending();
    std::process::exit(code)
}
use std::sync::{Arc, OnceLock, RwLock};

use cfml_codegen::compiler::CfmlCompiler;

/// Labels for the `call-phases` prologue report, in phase order.
#[cfg(feature = "call-phases")]
const CALL_PHASE_LABELS: [&str; 32] = [
    "0 entry: fused-plan take, recursion guard",
    "1 allocate: locals map, operand stack, slots, declared_locals",
    "2 parent-scope seed copy",
    "3 frame_ctx push",
    "4 arguments scope + param binding + required check",
    "5 called_name, call_stack push, entry depths",
    "6 BODY (run-off-end frames only)",
    "7 Return arm TOTAL (= sum of 14..20 below)",
    "8 CALLER pre-call: arg_sources, arg pop, scope merge, slot spill",
    "9 CALLER post-call: arg/closure/result write-back",
    "10 call_function dispatch: disallowed check, id resolve, fused-parent plan",
    "11 call_function return: source_file restore",
    "12 wrapper execute_function_with_args: pre-body",
    "13 wrapper execute_function_with_args: post-body (truncate, buffers, hooks)",
    "14   this_val.clone() + `return this;` variables embed",
    "15   __variables writeback (Arc clone) OR full locals rescan",
    "16   closure parent-scope writeback diff",
    "17   collect_arg_ref_writeback",
    "18   template-frame locals capture",
    "19   call_stack pop, try truncate, tag unwind",
    "20   locals-map recycle",
    "21     argument_scope_key_set build (fixed per frame)",
    "22     fused-env baseline read lock",
    "23     per-key diff loop",
    "24   p8: arg_sources_cached (memo probe + Arc clone)",
    "25   p8: args Vec alloc + stack pop + reverse",
    "26   p8: func_ref pop, pending-field clears, slot-spill probe",
    "27   p8: effective_locals (closure env clone or passthrough)",
    "28   p8: try-stack isolation",
    "29   p4: eagerness decision (memo probes) + containers alloc",
    "30   p4: param binding loop + required-check loop",
    "31   p4: eager tail (extras, markers, __main__ seed, strukt+GC)",
];
use cfml_common::dynamic::{CfmlValue, ValueMap};
use cfml_common::logging;
use cfml_common::vfs::{self, Vfs};
use cfml_config::{resolve, RustCfmlConfig};
use cfml_compiler::lexer;
use cfml_compiler::parser::Parser as CfmlParser;
use cfml_compiler::tag_parser;
use cfml_stdlib::builtins::{get_builtin_functions, get_builtins};
use cfml_vm::{CfmlVirtualMachine, ServerState, ThreadHandle, ThreadSeed};

// Public re-exports for `--build`-produced native-module crates. A module's
// `register(vm)` function only needs to depend on `rustcfml-cli` to reach
// every type required to register builtins and classes.
pub use cfml_common::dynamic::{CfmlNative, CfmlValue as Value};
pub use cfml_common::vm::{CfmlError, CfmlResult};
pub use cfml_vm::CfmlVirtualMachine as Vm;
// QoQ function registration for native modules (`vm.register_native_qoq_fn`).
pub use cfml_qoq::function::QoQFnKind;
// Re-exported so module authors can construct `Value::strukt(ValueMap::default())`
// without declaring indexmap as a separate dep.
pub use indexmap::IndexMap;

/// An empty `cgi` scope tagged as a Lucee-style magic scope: reading any unset
/// key yields `""` (not null), matching the serve-mode cgi. Used for the
/// no-request CLI/`include` paths so cgi semantics are identical in both modes.
fn empty_magic_cgi() -> CfmlValue {
    let mut m = ValueMap::default();
    m.insert(
        cfml_common::dynamic::EMPTY_DEFAULT_SCOPE_MARKER.to_string(),
        CfmlValue::Bool(true),
    );
    // Read-only to CFML code, exactly as in serve mode — a `cgi` write must not
    // depend on which entry point built the scope. GitHub #372.
    CfmlValue::read_only_strukt(m)
}

/// Give `vm` the `url`, `cgi` and `form` scopes CFML guarantees, empty, where a
/// request has not already filled them.
fn ensure_web_scopes(vm: &mut CfmlVirtualMachine) {
    let empty = || CfmlValue::strukt(ValueMap::default());
    vm.globals.entry("url".to_string()).or_insert_with(empty);
    vm.globals.entry("cgi".to_string()).or_insert_with(empty_magic_cgi);
    vm.globals.entry("form".to_string()).or_insert_with(empty);
}

// ---------------------------------------------------------------------------
// Native-module registrar
// ---------------------------------------------------------------------------
//
// External binaries built via `rustcfml --build` from a project containing a
// `native/` directory call `run_with_registrar` (or `set_registrar` + `run`)
// to inject extra Rust-backed builtins and classes into every VM that the
// runtime constructs. The registrar fires after stdlib registration so it
// can (intentionally) override built-ins if needed.

type Registrar = Box<dyn Fn(&mut CfmlVirtualMachine) + Send + Sync>;
static REGISTRAR: OnceLock<Registrar> = OnceLock::new();

/// Install a callback that is invoked on every VM the runtime constructs,
/// immediately after the standard library has been registered. Calling this
/// more than once per process is a no-op after the first; the first
/// registrar wins.
pub fn set_registrar<F>(registrar: F)
where
    F: Fn(&mut CfmlVirtualMachine) + Send + Sync + 'static,
{
    let _ = REGISTRAR.set(Box::new(registrar));
}

/// Apply the installed registrar (if any) to a freshly-built VM. Public so
/// downstream test harnesses can call it directly when they construct a VM
/// outside of `run()`.
pub fn apply_native_modules(vm: &mut CfmlVirtualMachine) {
    // Statically linked modules first (the cocktail `--build` path), then
    // dynamically loaded `.rcx` extensions. Both are per-VM registration only:
    // an extension's expensive work happened once, in its `on_load`.
    if let Some(r) = REGISTRAR.get() {
        r(vm);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(loaded) = LOADED_EXTENSIONS.get() {
        for ext in loaded {
            vm.register_foreign_module(&ext.module);
        }
    }
}

/// Extensions loaded once per process, applied to every VM.
///
/// Deliberately separate from `REGISTRAR`: that is a single-shot slot whose
/// first setter wins, and a `--build` binary that carries static modules must
/// still be able to load dynamic ones.
#[cfg(not(target_arch = "wasm32"))]
static LOADED_EXTENSIONS: OnceLock<Vec<extensions::Extension>> = OnceLock::new();

/// A datasource backed by an extension: the engine's [`DynamicDbDriver`] over
/// the C-ABI driver table a `.rcx` declares.
///
/// Built once at load and shared by every request. The instance pointer is
/// module-owned and lives for the process — extensions are never unloaded —
/// so there is nothing to free and no lifetime to track.
#[cfg(not(target_arch = "wasm32"))]
struct ExtensionDatasource {
    driver: cfml_vm::foreign::ForeignDbDriver,
    data: *mut std::ffi::c_void,
}

// The pointer is module-owned, immutable for the process, and the driver
// table's `Send + Sync` is asserted by the ABI contract: the module owns its
// own synchronisation because a datasource is shared by every request.
#[cfg(not(target_arch = "wasm32"))]
unsafe impl Send for ExtensionDatasource {}
#[cfg(not(target_arch = "wasm32"))]
unsafe impl Sync for ExtensionDatasource {}

#[cfg(not(target_arch = "wasm32"))]
impl ExtensionDatasource {
    fn build(
        driver: cfml_vm::foreign::ForeignDbDriver,
        args: Vec<cfml_common::dynamic::CfmlValue>,
    ) -> Result<Self, cfml_common::vm::CfmlError> {
        let data = driver.construct(args)?;
        Ok(Self { driver, data })
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl cfml_stdlib::DynamicDbDriver for ExtensionDatasource {
    fn execute(
        &self,
        sql: &str,
        params_arg: &cfml_common::dynamic::CfmlValue,
        return_type: &str,
    ) -> cfml_common::vm::CfmlResult {
        self.driver.execute(self.data, sql, params_arg, return_type)
    }

    fn dbinfo(
        &self,
        info_type: &str,
        attrs: &cfml_common::dynamic::CfmlValue,
    ) -> Option<cfml_common::vm::CfmlResult> {
        match self.driver.dbinfo(self.data, info_type, attrs) {
            // A NULL return is the driver declining this `type=`, so the
            // engine's own metadata handling answers it.
            Ok(cfml_common::dynamic::CfmlValue::Null) => None,
            other => Some(other),
        }
    }

    fn begin(
        &self,
        isolation: &str,
    ) -> Result<Box<dyn cfml_stdlib::DynamicTransaction>, cfml_common::vm::CfmlError> {
        let txn = self.driver.begin(self.data, isolation)?;
        Ok(Box::new(ExtensionTransaction {
            driver: self.driver,
            txn,
        }))
    }
}

/// One open transaction on an [`ExtensionDatasource`].
#[cfg(not(target_arch = "wasm32"))]
struct ExtensionTransaction {
    driver: cfml_vm::foreign::ForeignDbDriver,
    txn: *mut std::ffi::c_void,
}

// Held by one request at a time and never shared across threads; `Send` is
// what the engine's type-erased transaction slot requires.
#[cfg(not(target_arch = "wasm32"))]
unsafe impl Send for ExtensionTransaction {}

#[cfg(not(target_arch = "wasm32"))]
impl cfml_stdlib::DynamicTransaction for ExtensionTransaction {
    fn execute(
        &mut self,
        sql: &str,
        params_arg: &cfml_common::dynamic::CfmlValue,
        return_type: &str,
    ) -> cfml_common::vm::CfmlResult {
        self.driver.txn_execute(self.txn, sql, params_arg, return_type)
    }
    fn commit(&mut self) -> Result<(), cfml_common::vm::CfmlError> {
        self.driver.txn_commit(self.txn)
    }
    fn rollback(&mut self) -> Result<(), cfml_common::vm::CfmlError> {
        self.driver.txn_rollback(self.txn)
    }
    fn supports_savepoints(&self) -> bool {
        self.driver.supports_savepoints()
    }
    fn savepoint(&mut self, name: &str) -> Result<(), cfml_common::vm::CfmlError> {
        self.driver.txn_savepoint(self.txn, cfml_module_abi::savepoint_op::SET, name)
    }
    fn release_savepoint(&mut self, name: &str) -> Result<(), cfml_common::vm::CfmlError> {
        self.driver.txn_savepoint(self.txn, cfml_module_abi::savepoint_op::RELEASE, name)
    }
    fn rollback_to_savepoint(&mut self, name: &str) -> Result<(), cfml_common::vm::CfmlError> {
        self.driver
            .txn_savepoint(self.txn, cfml_module_abi::savepoint_op::ROLLBACK_TO, name)
    }
}

/// Driver KINDS an extension supplies, by the name a datasource's `driver` key
/// uses. Each configured datasource of that kind gets its own instance.
#[cfg(not(target_arch = "wasm32"))]
static EXTENSION_DRIVERS: OnceLock<Vec<(String, cfml_vm::foreign::ForeignDbDriver)>> =
    OnceLock::new();

/// A datasource's settings, as the struct a driver's constructor receives.
#[cfg(not(target_arch = "wasm32"))]
fn datasource_cfg_as_struct(
    name: &str,
    ds: &cfml_config::schema::DatasourceCfg,
) -> cfml_common::dynamic::CfmlValue {
    use cfml_common::dynamic::CfmlValue;
    let mut m = cfml_common::dynamic::ValueMap::default();
    // `name` first: a driver that backs SEVERAL datasources of its kind needs
    // to know which one it is being built for — to label its errors, and to
    // key anything it exposes alongside the datasource (a BIF addressing it by
    // the name the CFML author used). The constructor had no way to learn it.
    m.insert("name".to_string(), CfmlValue::string(name.to_string()));
    for (k, v) in [
        ("driver", ds.driver.as_str()),
        ("class", ds.class.as_str()),
        ("host", ds.host.as_str()),
        ("port", ds.port.as_str()),
        ("database", ds.database.as_str()),
        ("username", ds.username.as_str()),
        ("password", ds.password.as_str()),
        ("connectionString", ds.connection_string.as_str()),
        ("timezone", ds.timezone.as_str()),
    ] {
        if !v.is_empty() {
            m.insert(k.to_string(), CfmlValue::string(v.to_string()));
        }
    }
    // The pool-shaping numbers. A driver brings its own pool (the engine's is
    // per-bundled-driver and private), so without these it has to guess at a
    // size the operator already declared.
    for (k, v) in [
        ("connectionLimit", i64::from(ds.connection_limit)),
        ("connectionTimeout", i64::from(ds.connection_timeout)),
        ("idleTimeout", i64::from(ds.idle_timeout)),
    ] {
        if v > 0 {
            m.insert(k.to_string(), CfmlValue::Int(v));
        }
    }
    CfmlValue::strukt(m)
}

/// Bind `name` to the extension driver of kind `kind`, built with `cfg`.
/// Returns false when no extension supplies that kind.
#[cfg(not(target_arch = "wasm32"))]
/// The VM's hook into [`bind_extension_datasource`].
///
/// Datasources declared in Application.cfc are re-read on EVERY request, so
/// this binds a name once and then leaves it alone: rebuilding would discard a
/// live connection pool per request. A redeclaration under the same name is
/// therefore ignored, and a *differing* one is reported rather than silently
/// losing — two applications in one process that disagree about a datasource
/// name would otherwise behave according to whichever served the first request.
fn bind_app_datasource_to_extension(
    name: &str,
    ds: &cfml_config::schema::DatasourceCfg,
) -> bool {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    // Datasource name -> the config fingerprint it was bound with.
    static BOUND: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

    let kind = ds.canonical_driver();
    let fingerprint = format!(
        "{}|{}|{}|{}|{}|{}",
        kind, ds.host, ds.port, ds.database, ds.username, ds.connection_string
    );
    let key = name.to_lowercase();

    let mut bound = BOUND
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());

    if let Some(previous) = bound.get(&key) {
        if previous != &fingerprint {
            log::warn!(
                "datasource '{}' was already bound to extension driver '{}' with a \
                 different configuration; keeping the first. Give the two \
                 datasources different names if both are wanted.",
                name,
                kind
            );
        }
        // Already serving under this name — report success so the caller does
        // not fall through to the bundled route and open the wrong database.
        return true;
    }

    if bind_extension_datasource(name, &kind, datasource_cfg_as_struct(name, ds)) {
        bound.insert(key, fingerprint);
        return true;
    }
    false
}

fn bind_extension_datasource(
    name: &str,
    kind: &str,
    cfg: cfml_common::dynamic::CfmlValue,
) -> bool {
    let Some(drivers) = EXTENSION_DRIVERS.get() else {
        return false;
    };
    let Some((_, driver)) = drivers.iter().find(|(k, _)| k.eq_ignore_ascii_case(kind)) else {
        return false;
    };
    match ExtensionDatasource::build(*driver, vec![cfg]) {
        Ok(d) => {
            cfml_vm::foreign::register_extension_datasource(name, driver.module);
            cfml_stdlib::register_dynamic_datasource(name, std::sync::Arc::new(d));
            true
        }
        Err(e) => {
            log::warn!("datasource '{}': driver '{}' failed to initialise: {}", name, kind, e.message);
            false
        }
    }
}

/// Resolve, verify and load every `.rcx` extension, once per process.
///
/// Problems are printed rather than swallowed: an extension that fails to load
/// changes what the application can do, so it must never fail silently.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_extensions(
    explicit: Option<&str>,
    app_dir: Option<&std::path::Path>,
    cfg: &cfml_config::schema::ExtensionsCfg,
    verbose: bool,
) {
    if LOADED_EXTENSIONS.get().is_some() {
        return;
    }
    // `--extensions` wins over the config's `directory`, which wins over the
    // built-in locations.
    let explicit = explicit.map(str::to_string).or_else(|| cfg.directory.clone());
    let dirs = extensions::search_dirs(explicit.as_deref(), app_dir);
    let (loaded, problems) = extensions::load_all(&dirs, cfg);
    for p in &problems {
        eprintln!("Extension warning: {}", p);
    }
    // Tell codegen which names extensions provide, BEFORE anything is compiled.
    // This is what lets an extension's BIF be bound at compile time exactly as a
    // compiled-in one is — the difference between ~325 ns and ~130 ns per call.
    let names: Vec<String> = loaded
        .iter()
        .flat_map(|e| {
            e.module
                .bifs
                .iter()
                .map(|b| b.name.to_string())
                // A QoQ function is a BIF too, so it gets compile-time bound
                // like any other.
                .chain(e.module.qoq_fns.iter().map(|(n, _, _)| n.clone()))
        })
        .collect();
    if !names.is_empty() {
        cfml_common::builtins_meta::register_foreign_builtin_names(&names);
    }
    // Datasources an extension backs. Registered here rather than in
    // `register_foreign_module`, which runs per request: the registry is
    // process-global and the driver instance is built once. `cfml-vm` cannot do
    // this itself — its dependency on `cfml-stdlib` is optional.
    let mut kinds: Vec<(String, cfml_vm::foreign::ForeignDbDriver)> = Vec::new();
    for ext in &loaded {
        for (kind, driver) in &ext.module.drivers {
            kinds.push((kind.clone(), *driver));
            // The kind doubles as a ready-made datasource name, so
            // `datasource="greptimedb"` works with no configuration at all.
            // A datasource declared with `driver: "<kind>"` overwrites this
            // with a configured instance when the config is read.
            match ExtensionDatasource::build(
                *driver,
                vec![cfml_common::dynamic::CfmlValue::strukt(Default::default())],
            ) {
                Ok(d) => {
                    cfml_vm::foreign::register_extension_datasource(kind, driver.module);
                    cfml_stdlib::register_dynamic_datasource(kind, std::sync::Arc::new(d))
                }
                Err(e) => eprintln!(
                    "Extension warning: {} could not initialise driver '{}': {}",
                    ext.name, kind, e.message
                ),
            }
        }
    }
    let _ = EXTENSION_DRIVERS.set(kinds);
    // Let the VM reach the binder. `this.datasources` in Application.cfc, a
    // per-app `.cfconfig.json` overlay and `cfadmin action="updateDatasource"`
    // all resolve datasources inside cfml-vm, which cannot call this directly:
    // its dependency on cfml-stdlib is optional and it has none on the CLI.
    // Without this hook those three routes saw bundled drivers only — a
    // `driver = "duckdb"` entry was dropped unbound, and one carrying a
    // `connectionString` was opened as a SQLite file named after the string.
    cfml_vm::set_extension_datasource_binder(bind_app_datasource_to_extension);
    // In sandbox mode the extensions that did load were named by the operator in
    // `security.sandboxAllowExtensions`. Say so every time: their code is not
    // confined by the sandbox.
    if cfg.sandbox {
        cfml_common::host_policy::allow_extensions_in_sandbox(&cfg.sandbox_allow);
        for ext in &loaded {
            eprintln!(
                "Sandbox mode: extension [{}] loaded because security.sandboxAllowExtensions names it. \
                 Extensions are native code; the sandbox does not confine them.",
                ext.name
            );
        }
    }
    if verbose && !loaded.is_empty() {
        for ext in &loaded {
            println!(
                "Loaded extension {} {} ({} bif(s), {} class(es), {} sql fn(s), {} datasource(s){}) from {}",
                ext.name,
                ext.version,
                ext.module.bifs.len(),
                ext.module.classes.len(),
                ext.module.qoq_fns.len(),
                ext.module.drivers.len(),
                match &ext.module.cfml_dir {
                    Some(d) => format!(", cfml at {}", d.display()),
                    None => String::new(),
                },
                ext.source.display()
            );
        }
    }
    let _ = LOADED_EXTENSIONS.set(loaded);
}

/// Read just the `extensions` block of the server-level `.cfconfig.json`.
///
/// Loaded separately, and early, because extensions must be in the process
/// before the first template is compiled — which is before the serve/CLI paths
/// resolve the rest of the configuration.
#[cfg(not(target_arch = "wasm32"))]
fn server_extensions_cfg(args: &Args) -> cfml_config::schema::ExtensionsCfg {
    let explicit = args
        .cfconfig
        .clone()
        .or_else(|| std::env::var("CFCONFIG").ok().filter(|s| !s.is_empty()));
    let cfg = match explicit {
        Some(path) => RustCfmlConfig::from_file(std::path::Path::new(&path)).ok(),
        None => {
            let mut search: Vec<PathBuf> = Vec::new();
            if let Some(ref doc_root) = args.serve {
                search.push(PathBuf::from(doc_root));
            } else if !args.file.is_empty() {
                // The same list `load_cli_cfconfig` reads the run's own configuration from: a script
                // folder's `.cfconfig.json` that turns the sandbox on must also stop extensions loading.
                if let Some(parent) = Path::new(&args.file).parent() {
                    search.push(parent.to_path_buf());
                }
            }
            if let Ok(cwd) = std::env::current_dir() {
                search.push(cwd);
            }
            if let Some(d) = resolve::exe_dir() {
                search.push(d);
            }
            RustCfmlConfig::load(&search).ok()
        }
    };
    // Sandbox mode is decided by the same server-level file (the flag-only
    // `--sandbox` belongs to self-contained binaries, which fill these in
    // themselves). Extensions are native code the sandbox cannot confine, so in
    // sandbox mode only the ones `security.sandboxAllowExtensions` names load.
    cfg.map(|c| {
        let mut ext = c.extensions.cfg();
        ext.sandbox = c.security.sandbox;
        ext.sandbox_allow = c.security.sandbox_allow_extensions.clone();
        ext
    })
    .unwrap_or_default()
}

/// Convenience wrapper: install the registrar and then enter the standard
/// CLI/serve entry point. The Model A-generated `main.rs` collapses to:
///
/// ```ignore
/// fn main() {
///     rustcfml_cli::run_with_registrar(|vm| {
///         my_native_hello::register(vm);
///     });
/// }
/// ```
pub fn run_with_registrar<F>(registrar: F)
where
    F: Fn(&mut CfmlVirtualMachine) + Send + Sync + 'static,
{
    set_registrar(registrar);
    run();
}

/// Pre-compile all CFML files under docroot into the bytecode cache
fn warm_bytecode_cache(docroot: &str, cache_dir: &str) {
    use cfml_common::vfs::RealFs;
    use std::path::Path;
    
    let docroot_path = Path::new(docroot);
    if !docroot_path.exists() {
        eprintln!("Error: docroot '{}' does not exist", docroot);
        exit(1);
    }
    
    let cache_path = Path::new(cache_dir);
    let vfs = RealFs;
    
    println!("Warming bytecode cache: {} -> {}", docroot, cache_dir);
    
    let mut compiled = 0;
    let mut failed = 0;
    
    // Walk the directory tree
    fn visit_dir(
        dir: &Path,
        vfs: &RealFs,
        cache_dir: &Path,
        compiled: &mut usize,
        failed: &mut usize,
    ) {
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => return,
        };
        
        for entry in entries.flatten() {
            let path = entry.path();
            
            if path.is_dir() {
                visit_dir(&path, vfs, cache_dir, compiled, failed);
                continue;
            }
            
            let path_str = path.to_string_lossy();
            if !path_str.ends_with(".cfm") && !path_str.ends_with(".cfc") {
                continue;
            }
            
            // Compile the file
            match cfml_vm::compile_file_cached_with_disk_cache(&path_str, None, vfs, Some(cache_dir)) {
                Ok(_) => {
                    *compiled += 1;
                    if *compiled % 100 == 0 {
                        println!("  Compiled {} files...", compiled);
                    }
                }
                Err(e) => {
                    *failed += 1;
                    eprintln!("  Failed to compile {}: {}", path_str, e.message);
                }
            }
        }
    }
    
    visit_dir(docroot_path, &vfs, cache_path, &mut compiled, &mut failed);
    
    println!("\nBytecode cache warming complete:");
    println!("  Compiled: {}", compiled);
    println!("  Failed: {}", failed);
    println!(
        "  Entries are keyed by the path as spelled here; serve with the same docroot \
         spelling (`--serve {}`) or they will not be found.",
        docroot
    );

    // A file that does not compile is reported, not fatal: it fails the same
    // way at request time whether or not it was warmed, and a tree with a
    // deliberately broken fixture (a parser test, a half-written page) must
    // not fail the `docker build` that warms it. Only a run that compiled
    // NOTHING is an error — the docroot held no CFML, or none of it parsed.
    if compiled == 0 {
        eprintln!("Error: no .cfm/.cfc file under '{}' compiled", docroot);
        exit(1);
    }
}

#[derive(Parser, Debug)]
#[command(name = "rustcfml")]
#[command(about = "A CFML interpreter written in Rust", long_about = None)]
struct Args {
    /// The CFML file to execute
    #[arg(default_value = "")]
    file: String,

    /// Execute code from command line
    #[arg(short, long)]
    code: Option<String>,

    /// Directory to load native extensions (`.rcx`) from, searched before the
    /// application's `extensions/`, `~/.rustcfml/extensions/` and the
    /// directory beside this binary.
    #[arg(long, value_name = "DIR")]
    extensions: Option<String>,

    /// Enable debug output
    #[arg(short, long)]
    debug: bool,

    /// Run in interactive REPL mode
    #[arg(short, long)]
    repl: bool,

    /// Enable verbose logging
    #[arg(short, long)]
    verbose: bool,

    /// Show version information
    #[arg(long)]
    version: bool,

    /// Print RustCFML's license plus the third-party attribution notices for
    /// every crate linked into this binary, then exit
    #[arg(long)]
    licenses: bool,

    /// Start web server with document root (default: current directory)
    #[arg(long, num_args = 0..=1, default_missing_value = ".")]
    serve: Option<String>,

    /// Server port (default: 8500)
    #[arg(long, default_value = "8500")]
    port: u16,

    /// Bind the web server to a Unix domain socket instead of a TCP port.
    /// With no value, defaults to /run/rustcfml.sock. When set, --port is
    /// ignored (the socket wins). Unix-only.
    #[arg(long, value_name = "PATH", num_args = 0..=1, default_missing_value = "/run/rustcfml.sock")]
    socket: Option<String>,

    /// Explicit path to the server-baseline `.cfconfig.json`. When set, it is
    /// loaded instead of searching webroot/cwd/exe-dir. Also honored via the
    /// `CFCONFIG` env var (Lucee/CommandBox parity). Per-application
    /// `.cfconfig.json` files beside an `Application.cfc` overlay this baseline.
    #[arg(long, value_name = "PATH")]
    cfconfig: Option<String>,

    /// Use single-threaded async runtime (lower memory, lower concurrency)
    #[arg(long)]
    single_threaded: bool,

    /// Enable production mode: cache Application.cfc resolution, URL→file
    /// resolution, and bytecode cache entries permanently (no mtime checks,
    /// no readdir per request). Restart the server to pick up file changes.
    /// Also honored via `RUSTCFML_PRODUCTION=1`.
    #[arg(long)]
    production: bool,

    /// Directory for the persistent bytecode cache. Compiled bytecode is
    /// written there and reloaded across restarts, keyed by source content,
    /// path and engine version, so boot and first hits skip compilation.
    /// The directory is executed as code: keep it writable by trusted users
    /// only. Pre-fill it at image build time with --warm.
    #[arg(long, value_name = "DIR")]
    bytecode_cache: Option<String>,

    /// Pre-compile every .cfm/.cfc under the given docroot into the bytecode
    /// cache without executing anything. Requires --bytecode-cache. Spell the
    /// docroot exactly as --serve will see it (entries are keyed by path).
    /// For Docker: RUN rustcfml --warm /app --bytecode-cache /app/.rustcfml-bc
    #[arg(long, value_name = "DOCROOT")]
    warm: Option<String>,

    /// Process-wide memory limit for --serve: a size (1.5G, 1536M) or `auto`
    /// (75% of the cgroup limit). Above 85% of it new requests get 503 +
    /// Retry-After while the process sheds; in-flight requests finish. Env form:
    /// RUSTCFML_MAX_MEMORY.
    #[arg(long, value_name = "SIZE")]
    max_memory: Option<String>,

    /// Build a self-contained binary: embed a CFML app into a single executable
    /// Usage: rustcfml --build <app-dir> [-o output-binary] [--mode serve|cli]
    #[arg(long, value_name = "APP_DIR")]
    build: Option<String>,

    /// Output path for the built binary (default: ./app)
    #[arg(short, long, default_value = "app")]
    output: String,

    /// Build mode: "serve" for web server (default), "cli" for command-line tool
    #[arg(long, default_value = "serve")]
    mode: String,

    /// Entry point for CLI mode (default: main.cfm)
    #[arg(long, default_value = "main.cfm")]
    entry: String,

    /// Native CPU/wall-clock sampling profiler (observability Phase 6). Samples
    /// the Rust call stack at ~100 Hz and, on exit, writes `rustcfml-profile.svg`
    /// (flamegraph) + `rustcfml-profile.pb` (pprof protobuf, loadable in
    /// `go tool pprof` / speedscope / Pyroscope). Works for a one-shot run
    /// (profiles that run) and with `--serve` (process-wide aggregate over all
    /// requests; written on graceful Ctrl+C shutdown). Only present in builds
    /// with `--features obs-pprof` (Unix-only) — other builds reject the flag.
    #[cfg(all(feature = "obs-pprof", unix))]
    #[arg(long)]
    profile: bool,

    /// Sampling heap profiler. Arms a global allocator that samples roughly one
    /// allocation per 256 KiB (override with `RUSTCFML_MEMPROFILE_RATE`) and
    /// attributes live bytes to the Rust stack that allocated them. Writes
    /// `rustcfml-memprofile-N-inuse.{pb,folded}` (where the RSS is) and
    /// `-alloc.{pb,folded}` (what is churning), both loadable in `go tool pprof`.
    /// In `--serve` mode, `kill -USR2 <pid>` dumps on demand without stopping the
    /// server; a final dump is written on graceful Ctrl+C shutdown. Only present
    /// in builds with `--features memprofile` (Unix-only) — other builds reject
    /// the flag.
    #[cfg(all(feature = "memprofile", unix))]
    #[arg(long)]
    memprofile: bool,
}

/// Encapsulates the full response from CFML execution, including HTTP metadata.
struct CfmlResponse {
    output: String,
    response_headers: Vec<(String, String)>,
    response_status: Option<(u16, String)>,
    response_content_type: Option<String>,
    response_body: Option<CfmlValue>,
    redirect_url: Option<String>,
    session_id: Option<String>,
    /// True when a session record was actually created/minted this request
    /// (eager start, or the first session write under the lazy default). Drives
    /// whether a `CFID` cookie is emitted — under lazy sessions, a request that
    /// only reads session mints nothing and gets no cookie.
    session_record_created: bool,
    /// Resolved `this.sessioncookie` attributes, used to render the session
    /// `Set-Cookie` header (Secure/HttpOnly/SameSite/Domain/Path).
    session_cookie_policy: cfml_common::session_cookie::SessionCookiePolicy,
    /// Only meaningful on the onMissingTemplate path: true when an
    /// Application.cfc `onMissingTemplate` handler ran and handled the request
    /// (returned anything but `false`). When false the embedder emits its
    /// default 404 instead of this response's output.
    missing_template_handled: bool,
}

/// Error from CFML execution, carrying any output generated before the error.
struct CfmlRunError {
    output: String,
    message: String,
}

/// Standard CLI/serve entry point — what `rustcfml` itself runs. Spawns a
/// big-stack thread for the VM and dispatches to embedded-app / REPL / file /
/// `--serve` / `--build` based on CLI args. Use `run_with_registrar` instead
/// if you need to register native modules first.
pub fn run() {
    // Spawn a thread with a large stack (64 MB) so deep recursion in the VM
    // doesn't blow the default ~8 MB main-thread stack (especially in debug builds).
    const STACK_SIZE: usize = 64 * 1024 * 1024;
    let coverage_out = coverage::start();
    if let Some(out) = &coverage_out {
        coverage::remember(out);
    }
    let builder = std::thread::Builder::new().stack_size(STACK_SIZE);
    let handler = builder
        .spawn(|| {
            // Let the VM turn a would-be native stack overflow (an abort)
            // into a catchable CFML error.
            cfml_common::stack_guard::init(STACK_SIZE);
            real_main()
        })
        .expect("failed to spawn main thread");
    let joined = handler.join();
    if let Some(out) = &coverage_out {
        coverage::write(out);
    }
    if let Err(e) = joined {
        eprintln!("Fatal: {:?}", e);
        exit(1);
    }
}

// RustCFML's own license and the generated third-party attribution notice are
// compiled INTO the binary. Rationale: these binaries are distributed as bare
// single files (see .github/workflows/release.yml) and are routinely copied out
// of the release page, out of a container image, or out of a `--build` bundle.
// A sibling LICENSE/THIRD-PARTY.txt asset does not survive that; an embedded
// one does, so the notices required by the MIT/BSD/ISC/Apache-2.0 terms of our
// ~560 statically linked dependencies always travel with the artifact.
//
// THIRD-PARTY.txt is generated and committed — regenerate with
// `scripts/gen-licenses.sh` after any dependency change.
const OWN_LICENSE: &str = include_str!("../../../LICENSE");
const THIRD_PARTY_NOTICES: &str = include_str!("../../../THIRD-PARTY.txt");

fn print_licenses() {
    use std::io::Write;

    let body = format!(
        "RustCFML v{}\n\n{}\n\n{}\n",
        env!("CARGO_PKG_VERSION"),
        OWN_LICENSE.trim_end(),
        THIRD_PARTY_NOTICES.trim_end()
    );

    // Written with write_all rather than println! so a closed pipe is not a
    // panic. This output is ~13k lines, so `--licenses | head` and
    // `--licenses | less` (quit before the end) are the normal ways to read it,
    // and both close the pipe early. Rust ignores SIGPIPE process-wide, so
    // println! would hit EPIPE and panic with "failed printing to stdout".
    // Restoring SIG_DFL globally is not an option — serve mode relies on socket
    // writes returning EPIPE instead of killing the process when a client
    // disconnects.
    let stdout = std::io::stdout();
    let mut handle = stdout.lock();
    match handle.write_all(body.as_bytes()).and_then(|_| handle.flush()) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {}
        Err(e) => {
            eprintln!("Error writing licenses: {}", e);
            exit(1);
        }
    }
}

fn real_main() {
    // Check for embedded archive — if present, run as self-contained app
    if let Some(files) = vfs::extract_embedded_archive() {
        run_embedded_app(files);
        return;
    }

    // `rustcfml ext …` is a subcommand in front of an otherwise flag-driven
    // CLI, so it is dispatched before clap sees a positional filename.
    let argv: Vec<String> = std::env::args().collect();
    if argv.get(1).map(|s| s.as_str()) == Some("ext") {
        exit(ext_cli::main(&argv[2..]));
    }
    // `rustcfml mcp <name>` serves an MCP server CFC over stdio. Dispatched
    // here for the same reason `ext` is: it is a subcommand in front of an
    // otherwise flag-driven CLI.
    if argv.get(1).map(|s| s.as_str()) == Some("mcp") {
        exit(mcp::stdio::main(&argv[2..]));
    }

    let args = Args::parse();

    if args.version {
        println!("RustCFML v{}", env!("CARGO_PKG_VERSION"));
        exit(0);
    }

    if args.licenses {
        print_licenses();
        exit(0);
    }

    if args.verbose {
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("debug")).init();
    }

    // Handle --warm <docroot>
    if let Some(ref docroot) = args.warm {
        if args.bytecode_cache.is_none() {
            eprintln!("Error: --warm requires --bytecode-cache");
            exit(1);
        }
        coverage::refuse_warm();
        warm_bytecode_cache(docroot, args.bytecode_cache.as_deref().unwrap());
        return;
    }

    // Handle --build <app-dir>
    if let Some(ref app_dir) = args.build {
        let mode = args.mode.to_lowercase();
        if mode != "serve" && mode != "cli" {
            eprintln!("Error: --mode must be 'serve' or 'cli'");
            exit(1);
        }
        build_self_contained(app_dir, &args.output, &mode, &args.entry);
        return;
    }

    // Extensions load once per process, before any VM exists, so that an
    // extension's BIFs are present for the very first request. The application
    // directory is part of the search path (§4.10), which is what makes an
    // extension checked into a project Just Work.
    {
        let app_dir = args
            .serve
            .as_ref()
            .map(PathBuf::from)
            .or_else(|| {
                if args.file.is_empty() {
                    None
                } else {
                    Path::new(&args.file).parent().map(Path::to_path_buf)
                }
            })
            .or_else(|| std::env::current_dir().ok());
        // The SERVER-level `.cfconfig.json` only. Extensions load once per
        // process, before anything is compiled, so a per-application config
        // cannot enable or disable one — by the time an application resolves,
        // the extension is already in the process, and there is no unload.
        //
        // A malformed file is not reported here: the serve/CLI paths below load
        // the same file properly a moment later and report it once, with the
        // right message.
        let ext_cfg = server_extensions_cfg(&args);
        load_extensions(
            args.extensions.as_deref(),
            app_dir.as_deref(),
            &ext_cfg,
            args.verbose,
        );
    }

    if let Some(ref doc_root) = args.serve {
        let mut doc_root = PathBuf::from(doc_root);
        if !doc_root.is_dir() {
            eprintln!("Error: Document root is not a directory: {}", doc_root.display());
            exit(1);
        }
        // --max-memory / RUSTCFML_MAX_MEMORY (flag wins; install is first-wins).
        let max_memory_src = args
            .max_memory
            .clone()
            .or_else(|| std::env::var("RUSTCFML_MAX_MEMORY").ok());
        if let Some(v) = max_memory_src {
            match memory_limit::parse_max_memory(&v) {
                Ok(Some(limit)) => memory_limit::install(limit),
                Ok(None) => {}
                Err(e) => {
                    eprintln!("error: {e}");
                    std::process::exit(2);
                }
            }
        }
        let production = args.production
            || std::env::var("RUSTCFML_PRODUCTION").as_deref() == Ok("1");

        // Server-baseline .cfconfig.json. An explicit `--cfconfig <path>` (or the
        // `CFCONFIG` env var) wins; otherwise search webroot → cwd → exe dir.
        // Per-application `.cfconfig.json` files (beside an Application.cfc) are
        // discovered per-request and overlaid on top of this baseline.
        let explicit_cfconfig = args
            .cfconfig
            .clone()
            .or_else(|| std::env::var("CFCONFIG").ok().filter(|s| !s.is_empty()));
        let mut cfconfig = match explicit_cfconfig {
            Some(path) => match RustCfmlConfig::from_file(std::path::Path::new(&path)) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("Error loading --cfconfig {}: {}", path, e);
                    exit(1);
                }
            },
            None => {
                let mut search_paths: Vec<PathBuf> = vec![doc_root.clone()];
                if let Ok(cwd) = std::env::current_dir() {
                    search_paths.push(cwd);
                }
                if let Some(dir) = resolve::exe_dir() {
                    search_paths.push(dir);
                }
                match RustCfmlConfig::load(&search_paths) {
                    Ok(c) => c,
                    Err(e) => {
                        eprintln!("Error loading .cfconfig.json: {}", e);
                        exit(1);
                    }
                }
            }
        };
        // Start allocation accounting as soon as the config says debugging is
        // on, before the server builds its state, so the live-heap figure
        // includes what the server keeps from startup (see `mem_account`).
        if cfconfig.debugging.enabled {
            cfml_common::mem_account::enable_at_startup();
        }

        // Logging: --verbose and RUST_LOG keep priority. Otherwise apply
        // logging.level from cfconfig (default "warn"). logsDirectory and
        // format are accepted by the schema but not yet wired — log a
        // one-line warning if the user set them so the silence isn't
        // mysterious. logger-name overrides are merged into the same
        // env_logger filter string.
        if !args.verbose && std::env::var("RUST_LOG").is_err() {
            let mut filter = cfconfig.logging.level.clone();
            if filter.is_empty() {
                filter = "warn".to_string();
            }
            for (name, lcfg) in cfconfig.logging.loggers.iter() {
                if !lcfg.level.is_empty() {
                    filter.push_str(&format!(",{}={}", name, lcfg.level));
                }
            }
            let _ = env_logger::Builder::from_env(
                env_logger::Env::default().default_filter_or(filter),
            )
            .try_init();
            if !cfconfig.logging.format.is_empty() && cfconfig.logging.format != "text" {
                log::warn!(
                    "cfconfig logging.format='{}' is not yet supported — using text",
                    cfconfig.logging.format
                );
            }
        }

        // The listening port is a server/environment concern, never a cfconfig
        // setting (cfconfig is application-level). It comes solely from `--port`
        // (clap default 8500).
        let port = args.port;
        // --socket overrides --port (the socket wins). A bare `--socket` with no
        // path falls back to the clap default /run/rustcfml.sock.
        let socket = args.socket.as_ref().map(PathBuf::from);
        // server.webroot from config only applies when --serve had no path.
        if doc_root == PathBuf::from(".") && !cfconfig.server.webroot.is_empty() {
            doc_root = PathBuf::from(&cfconfig.server.webroot);
            if !doc_root.is_dir() {
                eprintln!("Error: cfconfig server.webroot is not a directory: {}", doc_root.display());
                exit(1);
            }
        }

        // `<cflog>`/`writeLog()` file appenders — resolved against the final
        // webroot, so this has to follow the server.webroot fallback above.
        configure_cfml_logging(&mut cfconfig, Some(&doc_root));

        // The profiler flags only exist as CLI args in builds carrying the
        // matching feature; elsewhere they are compile-time false.
        #[cfg(all(feature = "obs-pprof", unix))]
        let profile = args.profile;
        #[cfg(not(all(feature = "obs-pprof", unix)))]
        let profile = false;
        #[cfg(all(feature = "memprofile", unix))]
        let memprofile = args.memprofile;
        #[cfg(not(all(feature = "memprofile", unix)))]
        let memprofile = false;

        run_server(
            &doc_root,
            port,
            socket,
            args.debug,
            args.single_threaded,
            // Overlay the engine-bundled compat CFCs (socket.io trio +
            // Lucee's `new Query()` builder) so they resolve without the
            // user shipping them.
            Arc::new(engine_cfc_overlay::EngineCfcOverlay::new(vfs::real_fs())),
            false,
            production,
            Arc::new(cfconfig),
            profile,
            memprofile,
            args.bytecode_cache.as_ref().map(PathBuf::from),
        );
        return;
    }

    if args.repl {
        run_repl(args.debug);
        return;
    }

    if let Some(code) = args.code {
        execute_code(&code, args.debug);
        return;
    }

    if args.file.is_empty() {
        println!("RustCFML v{}", env!("CARGO_PKG_VERSION"));
        println!("Usage: rustcfml <file.cfm|.cfc>");
        println!("       rustcfml -c \"<code>\"");
        println!("       rustcfml -r (REPL mode)");
        println!("       rustcfml --serve [path] [--port 8500 | --socket [PATH]]");
        println!("       rustcfml --build <app-dir> [-o output]");
        println!("       rustcfml --help");
        exit(0);
    }

    let path = PathBuf::from(&args.file);
    if !path.exists() {
        eprintln!("Error: File not found: {}", args.file);
        exit(1);
    }

    // Native sampling profiler (Phase 6): arm it around the whole run when
    // `--profile` is set. Held until `finish()` writes the flamegraph + pprof.
    #[cfg(all(feature = "obs-pprof", unix))]
    let _profiler = if args.profile {
        pprof_profile::start("rustcfml-profile")
    } else {
        None
    };

    // Sampling heap profiler: arm around the run, dump once it completes.
    #[cfg(all(feature = "memprofile", unix))]
    if args.memprofile {
        memprofile::arm("rustcfml-memprofile");
    }

    execute_file(&path, args.debug, args.bytecode_cache.as_ref().map(PathBuf::from));

    #[cfg(all(feature = "memprofile", unix))]
    if args.memprofile {
        memprofile::finish("rustcfml-memprofile");
    }

    #[cfg(all(feature = "obs-pprof", unix))]
    if let Some(session) = _profiler {
        session.finish();
    }
}

fn execute_file(path: &PathBuf, debug: bool, bytecode_cache_dir: Option<PathBuf>) {
    let source = fs::read_to_string(path).expect("Failed to read file");
    execute_code_with_file(&source, debug, Some(path.to_string_lossy().to_string()), bytecode_cache_dir);
}

fn execute_code(source: &str, debug: bool) {
    execute_code_with_file(source, debug, None, None);
}

/// Resolve cfconfig in CLI (non-serve) mode. Searches the entry file's
/// directory, then cwd, then exe dir. Returns `None` so the VM can still
/// operate without a server_state attached.
fn load_cli_cfconfig(source_file: &Option<String>) -> RustCfmlConfig {
    let mut search: Vec<PathBuf> = Vec::new();
    if let Some(ref f) = source_file {
        if let Some(parent) = std::path::Path::new(f).parent() {
            search.push(parent.to_path_buf());
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        search.push(cwd);
    }
    if let Some(d) = resolve::exe_dir() {
        search.push(d);
    }
    RustCfmlConfig::load(&search).unwrap_or_default()
}

/// Install the CFML log-appender configuration (`<cflog>` / `writeLog()`).
///
/// Directory precedence: `logging.logsDirectory` from cfconfig, else
/// `<webroot>/logs` in serve mode, else `./logs` under the CLI. Lucee's
/// equivalent is the server context's `logs/` directory; keeping ours relative
/// to the webroot means a deployed app's logs sit beside the app.
/// The resolved directory is written back into `logging.logsDirectory`, so CFML
/// can read the *effective* location off `server.cfconfig.logging.logsDirectory`
/// rather than the (usually empty) configured value.
fn configure_cfml_logging(cfconfig: &mut RustCfmlConfig, webroot: Option<&std::path::Path>) {
    let lg = &cfconfig.logging;
    let directory = if !lg.logs_directory.is_empty() {
        PathBuf::from(&lg.logs_directory)
    } else if let Some(root) = webroot {
        root.join("logs")
    } else {
        PathBuf::from("logs")
    };

    let default_level = if lg.cfml_level.is_empty() {
        Some(logging::LogLevel::Trace)
    } else {
        match logging::parse_level_threshold(&lg.cfml_level) {
            Ok(l) => l,
            Err(()) => {
                eprintln!(
                    "Warning: cfconfig logging.cfmlLevel='{}' is not a valid level \
                     (trace|debug|info|warn|error|fatal|off) — logging everything",
                    lg.cfml_level
                );
                Some(logging::LogLevel::Trace)
            }
        }
    };

    let mut levels = std::collections::HashMap::new();
    for (name, lcfg) in lg.loggers.iter() {
        if lcfg.level.is_empty() {
            continue;
        }
        // A `loggers` entry may name an engine (Rust) log target rather than a
        // CFML log; those levels are `log`-crate spellings that don't map here.
        // Skip silently — the entry is still honoured by the env_logger filter.
        if let Ok(threshold) = logging::parse_level_threshold(&lcfg.level) {
            levels.insert(name.to_ascii_lowercase(), threshold);
        }
    }

    logging::configure(logging::LoggingConfig {
        directory: Some(directory.clone()),
        default_level,
        levels,
        max_file_size: lg.max_file_size,
        max_files: lg.max_files,
        echo_stderr: lg.echo_to_stderr || std::env::var("RUSTCFML_LOG_STDERR").is_ok(),
        flush_each_line: lg.flush_each_line,
    });

    // Absolute where we can, so a CFML consumer doesn't have to guess the cwd.
    let resolved = std::fs::canonicalize(&directory)
        .or_else(|_| std::env::current_dir().map(|cwd| cwd.join(&directory)))
        .unwrap_or(directory);
    cfconfig.logging.logs_directory = resolved.to_string_lossy().to_string();
}

/// What `System.exit` finishes before it ends the process: the same things a normal CLI run does
/// right after the script returns (buffered `<cflog>` lines, upload temp files).
fn cli_exit_finalizer() {
    // The coverage report of a run that ends in System.exit is the one people read (as for `exit(n)`).
    coverage::write_pending();
    logging::flush_all();
    cfml_vm::upload_temp::remove_outstanding_upload_temp_files();
}

fn execute_code_with_file(source: &str, debug: bool, source_file: Option<String>, bytecode_cache_dir: Option<PathBuf>) {
    // One-shot script run: `System.exit(code)` is allowed here (and refused under --serve).
    cfml_common::host_policy::enter_cli_script_mode();
    cfml_common::host_policy::set_exit_finalizer(cli_exit_finalizer);
    // CLI mode: load .cfconfig.json once, attach via a minimal ServerState so
    // the VM picks up runtime knobs, datasource registry, and security flags.
    // Without this, CFML tests can't observe cfconfig effects.
    let mut cfconfig_owned = load_cli_cfconfig(&source_file);
    configure_cfml_logging(&mut cfconfig_owned, None);
    let cfconfig = Arc::new(cfconfig_owned);
    populate_datasource_registry(&cfconfig);
    populate_default_mail_server(&cfconfig);
    cfml_stdlib::builtins::set_regex_cache_cap(cfconfig.runtime.regex_cache_size);
    cfml_stdlib::markdown::set_defaults(&cfconfig.markdown);
    cfml_stdlib::builtins::set_security_flags(cfml_stdlib::builtins::SecurityFlags {
        csrf_enabled: cfconfig.security.csrf_enabled,
        secure_json: cfconfig.security.secure_json,
        secure_json_prefix: cfconfig.security.secure_json_prefix.clone(),
    });
    coverage::apply_config(&cfconfig);
    let mut server_state = ServerState::with_config(false, cfconfig.clone());
    server_state.disk_cache_dir = bytecode_cache_dir;
    // Sampling profiler in CLI runs: no watchdog thread, so threshold-based
    // auto-sampling never fires, but `profileNow()` still captures synchronously
    // and `getRequestProfile()` reports it. Armed only when config enables it.
    if cfconfig.observability.enabled && cfconfig.observability.profiler.enabled {
        let p = &cfconfig.observability.profiler;
        server_state.profiler = Some(Arc::new(cfml_vm::profiler::ProfilerHub::new(
            p.threshold_ms,
            p.interval_ms,
            p.max_samples,
        )));
    }
    let cli_vfs: Arc<dyn vfs::Vfs> =
        Arc::new(engine_cfc_overlay::EngineCfcOverlay::new(vfs::real_fs()));
    let result = compile_and_run(
        source,
        debug,
        source_file,
        ValueMap::default(),
        Some(&server_state),
        None,
        cfml_vm::web::UploadRegistry::new(),
        None,
        cli_vfs,
        false,
        None,
        false,
        None,
    );
    // Buffered `<cflog>` lines must reach disk before we return or `exit(1)`
    // — the error path below never unwinds, so no Drop guard would run.
    logging::flush_all();
    // Same reasoning for any upload temp file this run created (GH #386).
    cfml_vm::upload_temp::remove_outstanding_upload_temp_files();
    // Op census for a plain script run (probe builds only). Must happen here:
    // the error arm below `exit(1)`s, and `run()`'s worker thread never rejoins
    // on that path.
    #[cfg(any(feature = "op-census", feature = "call-phases", feature = "bif-census", feature = "frame-census"))]
    if cfml_common::perf_counters::enabled() {
        #[cfg(feature = "frame-census")]
        eprintln!(
            "{}",
            cfml_common::perf_counters::frame_census::report(
                std::env::var("RCFML_FRAME_CENSUS_TOP").ok()
                    .and_then(|v| v.parse().ok()).unwrap_or(40)
            )
        );
        #[cfg(feature = "op-census")]
        eprintln!(
            "{}",
            cfml_common::perf_counters::op_census::report(
                &cfml_codegen::compiler::BytecodeOp::CENSUS_NAMES
            )
        );
        #[cfg(feature = "call-phases")]
        eprintln!(
            "{}",
            cfml_common::perf_counters::call_phases::report(&CALL_PHASE_LABELS)
        );
        #[cfg(feature = "call-phases")]
        eprintln!("{}", cfml_common::perf_counters::call_phases::branch_report());
        #[cfg(feature = "call-phases")]
        eprintln!("{}", cfml_common::perf_counters::call_phases::p8_report());
        #[cfg(feature = "call-phases")]
        eprintln!("{}", cfml_common::perf_counters::call_phases::p4_report());
        #[cfg(feature = "bif-census")]
        eprintln!("{}", cfml_common::perf_counters::bif_census::report(40));
        // Raw dump too: the human report above truncates and shows CUMULATIVE
        // shares, so only a diff of two raw dumps yields one request's real mix.
        #[cfg(feature = "bif-census")]
        eprintln!("{}", cfml_common::perf_counters::bif_census::report_raw());
    }
    match result {
        Ok(response) => {
            if !response.output.is_empty() {
                print!("{}", cfml_common::utf16::lossy_java(&response.output));
            }
        }
        Err(e) => {
            if !e.output.is_empty() {
                print!("{}", cfml_common::utf16::lossy_java(&e.output));
            }
            eprintln!("{}", e.message);
            exit(1);
        }
    }
}

/// Compile and execute CFML source, returning output as a String.
/// `extra_globals` are injected into vm.globals before execution (e.g. web scopes).
fn compile_and_run_with_session(
    source: &str,
    debug: bool,
    source_file: Option<String>,
    extra_globals: ValueMap,
    server_state: Option<&ServerState>,
    http_request_data: Option<CfmlValue>,
    upload_registry: cfml_vm::web::UploadRegistry,
    session_id: Option<String>,
    vfs: Arc<dyn Vfs>,
    sandbox: bool,
    flush_sink: Option<Box<dyn cfml_vm::flush::FlushSink>>,
) -> Result<CfmlResponse, CfmlRunError> {
    compile_and_run(
        source,
        debug,
        source_file,
        extra_globals,
        server_state,
        http_request_data,
        upload_registry,
        session_id,
        vfs,
        sandbox,
        None,
        true,
        flush_sink,
    )
}

/// Run the Application.cfc lifecycle for a requested template that does NOT
/// exist on disk, so an `onMissingTemplate` handler can intercept it. There is
/// no target page to compile — the VM runs onApplicationStart/onSessionStart
/// then onMissingTemplate(targetPage). `would_be_path` is the filesystem path
/// the template would have occupied (used to discover the governing
/// Application.cfc and resolve mappings); `target_page` is the web-root-relative
/// path handed to the handler. Inspect `missing_template_handled` on the result.
#[allow(clippy::too_many_arguments)]
fn run_missing_template(
    would_be_path: String,
    target_page: String,
    extra_globals: ValueMap,
    server_state: Option<&ServerState>,
    http_request_data: Option<CfmlValue>,
    upload_registry: cfml_vm::web::UploadRegistry,
    session_id: Option<String>,
    vfs: Arc<dyn Vfs>,
    sandbox: bool,
) -> Result<CfmlResponse, CfmlRunError> {
    compile_and_run(
        "",
        false,
        Some(would_be_path),
        extra_globals,
        server_state,
        http_request_data,
        upload_registry,
        session_id,
        vfs,
        sandbox,
        Some(target_page),
        true,
        None,
    )
}

/// The stdlib builtin tables, built on first use and copied into every VM.
static BUILTIN_TABLES: OnceLock<cfml_vm::BuiltinTables> = OnceLock::new();

/// Register the standard runtime fixtures onto a fresh VM: builtins, builtin
/// functions, any native modules registered via `set_registrar` /
/// `run_with_registrar`, and the DB transaction/query function pointers.
///
/// Shared by per-request execution (`compile_and_run`) and by spawned
/// `cfthread` child VMs so both get byte-for-byte identical wiring.
fn register_vm_runtime(vm: &mut CfmlVirtualMachine) {
    vm.install_builtin_tables(BUILTIN_TABLES.get_or_init(|| {
        cfml_vm::BuiltinTables::new(get_builtins(), get_builtin_functions())
    }));
    apply_native_modules(vm);
    vm.txn_begin = Some(cfml_stdlib::builtins::txn_begin_boxed);
    vm.txn_commit = Some(cfml_stdlib::builtins::txn_commit_boxed);
    vm.txn_rollback = Some(cfml_stdlib::builtins::txn_rollback_boxed);
    vm.txn_savepoint = Some(cfml_stdlib::builtins::txn_savepoint_boxed);
    vm.txn_rollback_to_savepoint = Some(cfml_stdlib::builtins::txn_rollback_to_savepoint_boxed);
    vm.txn_execute = Some(cfml_stdlib::builtins::txn_execute_boxed);
    vm.default_datasource_fn = Some(cfml_stdlib::builtins::global_default_datasource);
    vm.datasource_resolve_fn = Some(cfml_stdlib::builtins::resolve_datasource);
    vm.query_execute_fn = Some(cfml_stdlib::builtins::fn_query_execute);
    // Real-OS-thread cfthread spawner. The VM only uses this when its
    // `real-threads` feature is on (default); injecting it unconditionally is
    // harmless when the feature is off (the VM ignores it and runs inline).
    vm.thread_spawn_fn = Some(spawn_cfthread);
}

/// Stack size for spawned `cfthread` OS threads. Matches the main thread's
/// 64 MB so deeply-recursive CFML in a thread body can't blow the default
/// ~8 MB stack. This is virtual address space, not committed memory.
const CFTHREAD_STACK_SIZE: usize = 64 * 1024 * 1024;

/// Drop guard that signals thread completion on ALL exit paths (normal, error, panic).
/// Fixes B1: ensures cross-thread joins complete when the thread ends, not when spawner joins.
/// Also updates the shared registry entry with final status/output/error/elapsed (item #4).
struct CompletionGuard {
    handle: Option<Arc<(std::sync::Mutex<Option<cfml_vm::ThreadResult>>, std::sync::Condvar)>>,
    result: Option<cfml_vm::ThreadResult>,
    registry: Option<Arc<std::sync::RwLock<cfml_vm::RequestThreadRegistry>>>,
    thread_name: Option<String>,
}

impl CompletionGuard {
    fn new(
        handle: Option<Arc<(std::sync::Mutex<Option<cfml_vm::ThreadResult>>, std::sync::Condvar)>>,
        registry: Option<Arc<std::sync::RwLock<cfml_vm::RequestThreadRegistry>>>,
        thread_name: Option<String>,
    ) -> Self {
        Self { handle, result: None, registry, thread_name }
    }

    fn set_result(&mut self, result: cfml_vm::ThreadResult) {
        self.result = Some(result);
    }
}

impl Drop for CompletionGuard {
    fn drop(&mut self) {
        if let Some(handle) = &self.handle {
            let (lock, cvar) = &**handle;
            // Recover from poisoning - we still want to signal
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            
            // FIX #4: On panic (when result is None), store a TERMINATED result with an error
            // instead of None, so waiters see a completed thread rather than hanging forever
            if self.result.is_none() {
                if std::thread::panicking() {
                    // Create a proper error struct (Lucee ThreadsImpl L158 parity)
                    let mut error_struct_map = cfml_common::dynamic::ValueMap::default();
                    error_struct_map.insert("message".to_string(), cfml_common::dynamic::CfmlValue::string("Thread panicked".to_string()));
                    error_struct_map.insert("type".to_string(), cfml_common::dynamic::CfmlValue::string("Application".to_string()));
                    
                    self.result = Some(cfml_vm::ThreadResult {
                        status: "TERMINATED".to_string(),
                        output: String::new(),
                        error: "Thread panicked".to_string(),
                        error_struct: Some(cfml_common::dynamic::CfmlValue::strukt(error_struct_map)),
                        mem_allocated: 0,
                        elapsed: 0,
                        thread_vars: cfml_common::dynamic::ValueMap::default(),
                        return_value: None,
                    });
                }
            }
            
            *guard = self.result.clone();
            cvar.notify_all();
        }
        
        // Item #4: Update the shared registry entry with final status/output/error/elapsed
        // so threadData() returns live data even for threads the spawner never joins.
        // Once the root request has ended, the entry is removed instead (see
        // `RequestThreadRegistry::thread_finished`).
        if let (Some(registry), Some(name)) = (&self.registry, &self.thread_name) {
            if let Ok(mut reg) = registry.write() {
                reg.thread_finished(name, self.handle.as_ref(), self.result.as_ref());
            }
        }
    }
}

/// Spawn a `cfthread` body on a real OS thread. Builds a fresh child VM from
/// the seed (same runtime wiring as a request VM, via `register_vm_runtime`),
/// runs the body, and reports the `ThreadResult` back over a channel. The
/// parent joins on the returned handle. Registered as the VM's
/// `thread_spawn_fn` (a plain `fn`, so it coerces to the fn-pointer type).
/// One live cfthread OS thread, counted against `RUSTCFML_MAX_LIVE_THREADS`
/// (default 2048) until dropped — when the body finishes, or at once if the
/// thread never started.
struct LiveThreadSlot;

static LIVE_CFTHREADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl LiveThreadSlot {
    fn cap() -> usize {
        static CAP: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        *CAP.get_or_init(|| {
            std::env::var("RUSTCFML_MAX_LIVE_THREADS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(2048)
        })
    }

    fn claim() -> Option<Self> {
        use std::sync::atomic::Ordering;
        let cap = Self::cap();
        LIVE_CFTHREADS
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| (n < cap).then_some(n + 1))
            .ok()
            .map(|_| Self)
    }
}

impl Drop for LiveThreadSlot {
    fn drop(&mut self) {
        LIVE_CFTHREADS.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

/// A handle for a thread that never ran: reported as TERMINATED with
/// `message`, the same shape as a body that threw, and its completion signalled
/// so joiners and `threadData()` see it finish.
fn refused_thread_handle(
    message: String,
    completion: Option<Arc<(std::sync::Mutex<Option<cfml_vm::ThreadResult>>, std::sync::Condvar)>>,
    registry: Arc<std::sync::RwLock<cfml_vm::RequestThreadRegistry>>,
    name: Option<String>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
) -> ThreadHandle {
    let mut err = cfml_common::dynamic::ValueMap::default();
    err.insert("message".to_string(), CfmlValue::string(message.clone()));
    err.insert("type".to_string(), CfmlValue::string("Application".to_string()));
    let result = cfml_vm::ThreadResult {
        status: "TERMINATED".to_string(),
        output: String::new(),
        error: message,
        error_struct: Some(CfmlValue::strukt(err)),
        mem_allocated: 0,
        elapsed: 0,
        thread_vars: cfml_common::dynamic::ValueMap::default(),
        return_value: None,
    };
    let mut guard = CompletionGuard::new(completion, Some(registry), name);
    guard.set_result(result.clone());
    drop(guard);
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = tx.send(result);
    ThreadHandle { name: String::new(), rx, cancel, join: None, result: None }
}

fn spawn_cfthread(seed: ThreadSeed) -> ThreadHandle {
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = seed.cancel_flag.clone();
    let completion_handle = seed.completion_handle.clone();
    let registry = seed.request_thread_registry.clone();
    let thread_name = seed.cfml_thread_name.clone();
    // Kept for the spawn-failure path below, where the body's own guard never
    // ran: waiters and `threadData()` must still see the thread finish.
    let (fail_completion, fail_registry, fail_name) =
        (completion_handle.clone(), registry.clone(), thread_name.clone());
    // Process-wide ceiling on live cfthread OS threads. The per-request
    // `cfthread` scope cap evicts old entries but does not stop their threads,
    // and threads outlive their request, so a page that spawns in a loop could
    // otherwise grow the process without bound (64 MB of stack each).
    let Some(live_slot) = LiveThreadSlot::claim() else {
        return refused_thread_handle(
            format!(
                "cfthread: {} threads are already running (RUSTCFML_MAX_LIVE_THREADS); \
                 the thread was not started",
                LiveThreadSlot::cap()
            ),
            fail_completion,
            fail_registry,
            fail_name,
            cancel,
        );
    };
    let spawned = std::thread::Builder::new()
        .stack_size(CFTHREAD_STACK_SIZE)
        .spawn(move || {
            let _live_slot = live_slot;
            // B1 fix: Drop guard ensures completion is signaled on ALL exit paths
            // Item #4: Also updates shared registry entry with final status/output/error/elapsed
            let mut guard = CompletionGuard::new(completion_handle, Some(registry), thread_name);
            
            cfml_common::stack_guard::init(CFTHREAD_STACK_SIZE);
            // The allocation log is THREAD-LOCAL, armed per thread by `enable()`,
            // and until now only the request path ever called it. So every
            // struct, array, scope or component instance allocated on a cfthread
            // was never logged: invisible to the collector, it could never be
            // freed as part of a cycle, and — worse — every reference it held
            // read as EXTERNAL ownership of its target, pinning that target's
            // whole graph. Preside's reload spawns ~37 threads (task manager,
            // heartbeats, log listeners, module loaders) whose products land in
            // the application graph; the singletons they referenced came out with
            // a small unexplained refcount surplus and dragged a complete
            // ~111,000-node generation along per reload. Enabling the log here
            // makes those allocations ordinary nodes, and the collect at the end
            // carries the survivors into the cross-request set — after which
            // their edges are counted like anyone else's.
            let armed = cfml_common::cycle_gc::is_armed();
            if armed {
                cfml_common::cycle_gc::enable();
            }
            cfml_common::cycle_gc::body_started();
            let mut vm = CfmlVirtualMachine::new(seed.program.clone());
            register_vm_runtime(&mut vm);
            // A thread body holds its pooled DB connections in the same
            // thread-local map a request does, but this thread exits as soon as
            // the body returns, so they used to be dropped by the thread-local
            // destructor — with the pool-default COM_RESET_CONNECTION, which also
            // deallocates every server-side prepared statement on that
            // connection. A Preside site runs its heartbeats this way every few
            // seconds, each on whichever pooled connection it drew, so a page
            // request drawing that connection next re-prepared all of its
            // statements: on the RI site's /admin/sitetree/, 10 COM_STMT_PREPARE
            // round-trips on 7 renders in 10. Release through the dirty check
            // instead, as the request path does: a clean connection keeps its
            // statement cache, one that ran session-risky SQL still resets.
            let _db_conn_guard = cfml_stdlib::builtins::RequestDbConnGuard::new();
            // What the thread runs is counted for the request that started it (if one is open).
            let _cov_task = coverage::adopt_thread(&seed);
            let (closure, attributes) = vm.apply_thread_seed(seed);
            let result = vm.run_thread_body(&closure, attributes, &ValueMap::default());
            guard.set_result(result.clone()); // Store for drop guard
            if armed {
                // Same contract as the request path: a nested cfthread still
                // running can race the refcounts, so defer this log to it rather
                // than collect under it — and never discard it.
                let running_joins: Vec<std::thread::JoinHandle<()>> = vm
                    .live_threads
                    .values_mut()
                    .filter_map(|h| match &h.join {
                        Some(j) if !j.is_finished() => h.join.take(),
                        _ => None,
                    })
                    .chain(vm.evicted_thread_joins.drain(..).filter(|j| !j.is_finished()))
                    .collect();
                drop(vm);
                if running_joins.is_empty() {
                    cfml_common::cycle_gc::collect();
                    cfml_common::cycle_gc::disable_and_clear();
                } else {
                    cfml_common::cycle_gc::defer_current_log(running_joins);
                }
            }
            // Last body out runs any pending displacement sweep — the old
            // generation is no longer held by anyone once this returns.
            cfml_common::cycle_gc::body_finished();
            // Receiver may be gone if the parent never joined; ignore.
            let _ = tx.send(result);
            // guard drops here, signaling completion
        });
    // The OS can refuse a thread (thread or memory limits — each body asks for
    // a 64 MB stack). That used to be an `expect`, i.e. a panic in the
    // request; now the thread is reported as TERMINATED with the reason, the
    // same shape as a body that threw.
    let join = match spawned {
        Ok(join) => Some(join),
        Err(e) => {
            return refused_thread_handle(
                format!("cfthread: the operating system refused a new thread: {e}"),
                fail_completion,
                fail_registry,
                fail_name,
                cancel,
            );
        }
    };
    ThreadHandle {
        name: String::new(),
        rx,
        cancel,
        join,
        result: None,
    }
}



#[allow(clippy::too_many_arguments)]
fn compile_and_run(
    source: &str,
    debug: bool,
    source_file: Option<String>,
    extra_globals: ValueMap,
    server_state: Option<&ServerState>,
    http_request_data: Option<CfmlValue>,
    upload_registry: cfml_vm::web::UploadRegistry,
    session_id: Option<String>,
    vfs: Arc<dyn Vfs>,
    sandbox: bool,
    missing_template: Option<String>,
    web_context: bool,
    // Installed when the embedder can stream: `<cfflush>` then pushes output
    // to the client mid-request instead of buffering to the end. `None` in CLI
    // mode, where a flush writes to stdout. See `cfml_vm::flush`.
    flush_sink: Option<Box<dyn cfml_vm::flush::FlushSink>>,
) -> Result<CfmlResponse, CfmlRunError> {
    // Counted for `getCFMLFactory().getActiveRequests()` until this returns.
    let _active = server_state.map(cfml_vm::ActiveRequestGuard::new);
    // Connection-per-request DB isolation. Serve-mode requests run on reused
    // tokio blocking threads, and each request holds one pooled DB connection per
    // datasource (so session/user state persists across a request's statements —
    // see REQUEST_MYSQL_CONNS). Release those held connections at the request
    // boundary so their session state (SET foreign_key_checks / sql_mode / …) is
    // reset before the connection serves the next request (GitHub #275) and does
    // not corrupt it (Masa admin boot). Release up-front too, so a prior request
    // that died mid-flight on this thread can't leak its connection into this one.
    // The drop guard covers every early return and panic.
    let _db_conn_guard = cfml_stdlib::builtins::RequestDbConnGuard::new();
    // Per-request coverage: a request of its own in the automatic mode, and a `beginRequest`
    // left open ends with the request (free when coverage is not enabled).
    let _cov_request = coverage::request_scope();

    // onMissingTemplate path: there is no target page to compile, so use an
    // empty program. execute_with_lifecycle never runs it — it dispatches to
    // the Application.cfc onMissingTemplate handler and returns.
    let program = if missing_template.is_some() {
        let compiler = CfmlCompiler::new();
        let ast = CfmlParser::new(String::new()).parse().expect("empty source parses");
        compiler.compile(ast)
    }
    // In serve mode with a source file, use the bytecode cache to skip recompilation
    else if !debug && source_file.is_some() && server_state.is_some() {
        let path = source_file.as_ref().unwrap();
        let state = server_state.unwrap();
        let cache = &state.bytecode_cache;
        let disk_cache_dir = state.disk_cache_dir.as_ref().map(|p| p.as_path());
        cfml_vm::compile_file_cached_with_disk_cache(path, Some(cache), vfs.as_ref(), disk_cache_dir).map_err(|e| CfmlRunError { output: String::new(), message: format!("{}", e) })?
    } else {
        // CLI mode / inline code / debug: full pipeline
        // Strip shebang line if present (e.g. #!/usr/bin/env rustcfml)
        let source = if source.starts_with("#!") {
            source.split_once('\n').map_or("", |(_shebang, rest)| rest)
        } else {
            source
        };

        // A tag template is built into the tree straight from its tags.
        let is_template = tag_parser::has_cfml_tags(source);
        let source = source;

        // The token dump is debug-only: the parser lexes the source itself, so
        // tokenizing here unconditionally lexed every script twice.
        if debug && !is_template {
            let tokens = lexer::tokenize(source.to_string());
            println!("=== TOKENS ===");
            for (i, tok) in tokens.iter().enumerate() {
                println!("{:3}: {:?}", i, tok.token);
            }
            println!();
        }

        // Parse to AST
        let ast = if is_template {
            cfml_compiler::tag_ast::program_from_source(source, source_file.as_deref().unwrap_or("inline.cfm"))
                .map_err(|message| CfmlRunError { output: String::new(), message })?
        } else if source.contains(cfml_compiler::tag_parser::FENCE) {
            cfml_compiler::tag_ast::program_from_source(source, source_file.as_deref().unwrap_or("inline.cfm"))
                .map_err(|message| CfmlRunError { output: String::new(), message })?
        } else {
            let mut parser = CfmlParser::new(source.to_string());
            match parser.parse() {
                Ok(ast) => ast,
                Err(e) => {
                    return Err(CfmlRunError {
                        output: String::new(),
                        message: format!("Parse Error [line {}, col {}]: {}", e.line, e.column, e.message),
                    });
                }
            }
        };

        if debug {
            println!("=== AST ===");
            println!("{:#?}", ast);
            println!();
        }

        // Compile to bytecode
        let compiler = coverage::compiler_for(source_file.as_deref());
        let program = compiler.compile(ast);


        if debug {
            println!("=== BYTECODE ===");
            for func in &program.functions {
                println!("Function: {} (params: {:?})", func.name, func.params);
                for (i, instr) in func.instructions.iter().enumerate() {
                    match instr {
                        cfml_codegen::BytecodeOp::LineInfo(line, col) => {
                            println!("        ; line {}:{}", line, col);
                        }
                        _ => {
                            println!("  {:3}: {:?}", i, instr);
                        }
                    }
                }
            }
            println!();
        }

        program
    };

    // Execute
    let mut vm = CfmlVirtualMachine::new(program);
    vm.vfs = vfs;
    vm.sandbox = sandbox;
    vm.base_template_path = source_file.clone();
    vm.source_file = source_file.map(std::sync::Arc::from);
    vm.flush_sink = flush_sink;

    // Register builtins, builtin functions, native modules, and the DB
    // transaction/query function pointers. Shared with spawned cfthread child
    // VMs so both get identical runtime wiring.
    register_vm_runtime(&mut vm);

    // Ensure web scopes always exist (CFML guarantees url/cgi/form are always defined)
    ensure_web_scopes(&mut vm);

    // Inject extra globals (web scopes, etc.) — overrides defaults above in serve mode
    for (name, value) in extra_globals {
        vm.globals.insert(name, value);
    }

    // Remember the `cookie` scope as it ARRIVED, so a write to it during the
    // request can be turned into a Set-Cookie at response time (GH #423).
    if let Some(CfmlValue::Struct(cs)) = vm.globals.get("cookie") {
        vm.initial_cookies = cs
            .snapshot()
            .iter()
            .map(|(k, v)| (k.as_str().to_string(), v.as_string()))
            .collect();
    }

    // Web request (serve mode) → writeDump emits its HTML widget; CLI runs
    // emit a plain-text tree.
    vm.web_context = web_context;

    // Wire up server state if provided (for --serve mode)
    if let Some(ss) = server_state {
        // Overlay .cfconfig.json runtime knobs onto the VM. ServerState owns
        // the Arc; we only need a borrow long enough to copy values across.
        vm.apply_cfconfig(&ss.cfconfig);
        vm.server_state = Some(ss.clone());
        // Share the server-lifetime object cache (cachePut/cacheGet).
        vm.cache = ss.object_cache.clone();
    }

    // Wire up HTTP request data if provided
    vm.http_request_data = http_request_data;
    // Per-request uploaded-file metadata (GH #546 / #547). Empty for CLI /
    // non-multipart requests.
    vm.upload_registry = upload_registry;

    // Wire up session ID
    vm.session_id = session_id;

    // onMissingTemplate: hand the VM the web-root-relative requested path so
    // execute_with_lifecycle dispatches to the handler instead of a target page.
    vm.missing_template = missing_template;

    // Classic CF debug footer (Phase 1): evaluate the activation gates now that
    // web scopes + cfconfig are in place, and install the per-request collector
    // when they pass. A request that won't show debug output collects nothing.
    vm.maybe_install_debug_collector();

    // Sampling profiler (Phase 2): register this request with the profiler hub
    // (a no-op when the profiler is off). A watchdog thread will ask it to
    // sample its own call stack if it runs past the threshold.
    vm.maybe_arm_profiler();

    // OpenTelemetry (Phase 3): open the request root span + install the
    // per-request span-building observer. No-op (returns None) unless OTel was
    // initialised at server start, so CLI/one-shot runs pay nothing.
    #[cfg(all(feature = "obs-otel", not(target_arch = "wasm32")))]
    let otel_req = otel::begin_request(&mut vm);
    #[cfg(all(feature = "obs-otel", not(target_arch = "wasm32")))]
    let otel_start = std::time::Instant::now();

    // Start logging this request's container allocations so the request-boundary
    // cycle collector can reclaim any reference cycles it built (the serve-mode
    // leak fix). Armed only in serve mode; a no-op otherwise. See cfml_common::cycle_gc.
    if cfml_common::cycle_gc::is_armed() {
        cfml_common::cycle_gc::enable();
    }
    // Meter this request's memory when debugging is enabled for it (whether or
    // not it shows the footer): the footer's memory panel and the per-request
    // memory metrics read it.
    vm.begin_memory_metering();
    // `--max-memory` hard tier: publish this request so the watchdog can compare
    // its allocation odometer with the other in-flight requests and abort the
    // largest if the process reaches its ceiling. RAII — deregisters on every
    // path out of this function, including a panic. No-op without a limit.
    let _mem_slot = cfml_common::mem_guard::register(
        vm.source_file.as_deref().unwrap_or("unknown").to_string(),
    );

    // Perf-plan 3.2 stage-2 sizing: per-request delta of the call-parent
    // seeding counters (RCFML_FUSED_COUNTERS=1). Measurement-only.
    let fuse_before = cfml_vm::fuse_counters::enabled()
        .then(|| (cfml_vm::fuse_counters::snapshot(), std::time::Instant::now()));

    let result = vm.execute_with_lifecycle();

    if let Some((before, started)) = fuse_before {
        let after = cfml_vm::fuse_counters::snapshot();
        let d: Vec<u64> = after.iter().zip(before.iter()).map(|(a, b)| a - b).collect();
        eprintln!(
            "[fuse-counters] {} ms={} frames={} fused={} classic={} env_keys={} caller_keys={} key_bytes={} caller_scanned={} tier_frames(0/B/A)={}/{}/{} tier_keys(0/B/A)={}/{}/{} struct_keys={} param_keys={} tpl_fn_frames={} tpl_fn_keys={} tpl_page_frames={} tpl_page_keys={} tpl_merged={}",
            vm.base_template_path.as_deref().unwrap_or("?"),
            started.elapsed().as_millis(),
            d[0], d[1], d[2], d[3], d[4], d[5], d[6],
            d[7], d[8], d[9], d[10], d[11], d[12], d[13], d[14],
            d[15], d[16], d[17], d[18], d[19]
        );
    }

    // Flush any buffered <cfhtmlhead>/<cfhtmlbody> content into the output
    // before it is consumed.
    vm.finalize_html_injections();

    // Render the debug footer (if a collector was installed and the page is a
    // renderable HTML response not suppressed by <cfsetting showDebugOutput>).
    // Appends to the output buffer, so it flows into the response body below.
    vm.maybe_render_debug_footer();

    // Sampling profiler (Phase 2): fold this request's samples into a call tree,
    // publish it to the hub for the /__rustcfml/profiler admin endpoint, and
    // deregister. A no-op when nothing was sampled.
    vm.finish_profiler();

    // OpenTelemetry (Phase 3): close the request root span + record RED metrics.
    // Reads the outcome BEFORE the redirect/abort remap below so the status code
    // reflects redirect (302) / abort (200) / error (500) accurately.
    #[cfg(all(feature = "obs-otel", not(target_arch = "wasm32")))]
    if let Some((ref root, ref route)) = otel_req {
        // Coarse error label — the message is high-cardinality (never a metric
        // label); the exception *type* is recorded on the span by on_error.
        // The status is the one the client receives: a `cfheader statuscode`
        // wins (as in `build_success_response`), and an unhandled missing
        // template is the 404 the router falls back to. Recording 200 for both
        // made every 404/503 count as a success.
        let set_status = vm.response_status.as_ref().map(|(c, _)| *c);
        let unhandled_missing = vm.missing_template.is_some() && !vm.missing_template_handled;
        let (status, err): (u16, Option<&str>) = match &result {
            Ok(_) if unhandled_missing => (404, None),
            Ok(_) => (set_status.unwrap_or(200), None),
            Err(e) if e.message == "__cflocation_redirect" => (set_status.unwrap_or(302), None),
            Err(e) if e.message == "__cfabort" => (set_status.unwrap_or(200), None),
            Err(_) => (500, Some("error")),
        };
        otel::end_request(root, route, status, otel_start.elapsed().as_secs_f64(), err);
    }

    // Catch redirect errors as success
    let result = match result {
        Err(e) if e.message == "__cflocation_redirect" || e.message == "__cfabort" => Ok(CfmlValue::Null),
        other => other,
    };

    if debug {
        if let Ok(ref value) = result {
            println!("Result: {:?}", value);
        }
    }

    // A transaction still open here was never closed by its block — `abort`, a
    // fatal error or a request timeout can all leave one behind. Roll it back
    // and drop the connection rather than handing it back to the pool
    // mid-transaction, where the next request picks it up dirty (GH #308).
    vm.rollback_open_transaction();

    // Clear the request thread registry at request end (item #5). Child VMs
    // spawned by executors or long-lived threads share the root's registry Arc,
    // so this only clears when the ROOT request finishes (not child threads).
    // Serves both CLI (one-shot) and serve mode (per-request cleanup).
    // Threads that outlive the request are then kept only while they run.
    if let Ok(mut reg) = vm.request_thread_registry.write() {
        reg.finish_request();
    }
    // Also clear the cfthread scope so it doesn't leak into the next request.
    // DO NOT clear vm.live_threads here: the cycle collector (below) needs to
    // read it to check for still-running threads. The VM is dropped after this
    // function anyway, so clearing is unnecessary (serve mode gets a FRESH VM
    // for each request, not a reused one).
    vm.globals.insert("cfthread".to_string(), CfmlValue::strukt(ValueMap::default()));

    // Take the response out of the VM via `mem::take` (leaving every field a
    // valid default) so the VM can then be DROPPED — releasing all of this
    // request's transient roots (page `variables`, request/thread scopes, call
    // frames, the per-request application-scope wrapper) in one go. Persistent
    // state already lives in `ServerState` (Arc-shared), so it survives the drop.
    // Once a <cfflush> has committed the response, everything produced after the
    // last flush — including the debug footer and cfhtmlhead/cfhtmlbody content
    // appended just above — must leave through the same sink. `cfflush` drains
    // the root buffer, so `output` below is then empty and the embedder streams
    // nothing further. The error path does the same before the message is
    // rendered, so a page that failed after flushing still delivers its prefix.
    if vm.response_flushed {
        let _ = vm.cfflush();
    }

    // Writes to the `cookie` scope become Set-Cookie headers here, before the
    // response is assembled (GH #423).
    vm.flush_cookie_scope_writes();

    let response = match result {
        Ok(_) => Ok(CfmlResponse {
            output: std::mem::take(&mut vm.output_buffer),
            response_headers: std::mem::take(&mut vm.response_headers),
            response_status: vm.response_status.take(),
            response_content_type: vm.response_content_type.take(),
            response_body: vm.response_body.take(),
            redirect_url: vm.redirect_url.take(),
            session_id: vm.session_id.take(),
            session_record_created: vm.session_record_created,
            session_cookie_policy: vm.session_cookie_policy.clone(),
            missing_template_handled: vm.missing_template_handled,
        }),
        Err(e) => Err(CfmlRunError {
            output: std::mem::take(&mut vm.output_buffer),
            message: format!("{}", e),
        }),
    };

    // Reclaim any reference cycles this request built (the serve-mode leak fix).
    // SKIP when a `cfthread` is still live — it shares scope Arcs across threads,
    // so `strong_count` reads would race. Dropping the VM first means the only
    // remaining strong refs into the request's graph are from persistent scopes
    // (live roots) or genuine garbage cycles, which `collect` then reclaims.
    // This request's memory meter. Read after the request-end sweep below, so
    // "retained" is what the request left behind once its own garbage is gone.
    let mem_meter = vm.mem_meter.take();
    let thread_mem = vm.thread_mem_allocated;
    if cfml_common::cycle_gc::is_armed() {
        // Pull out the join handles of any `cfthread` still GENUINELY RUNNING
        // (not merely lingering-but-finished). A finished thread has returned
        // from its body and dropped every Arc it held, so `strong_count` reads
        // are stable even though its handle still sits in `live_threads`
        // (cfthreads are fire-and-forget — nothing joins them). Only an
        // *executing* thread can race the count.
        //
        //  - No thread still running  → collect this request's cycles now.
        //  - Some thread still running → DEFER this request's log until those
        //    threads finish (never discard it — that would leak its cycles
        //    permanently). The deferred log is collected at a later request
        //    boundary or by the periodic sweep, once the threads complete.
        let running_joins: Vec<std::thread::JoinHandle<()>> = vm
            .live_threads
            .values_mut()
            .filter_map(|h| match &h.join {
                Some(j) if !j.is_finished() => h.join.take(),
                _ => None,
            })
            .chain(vm.evicted_thread_joins.drain(..).filter(|j| !j.is_finished()))
            .collect();
        let any_running = !running_joins.is_empty();
        static GC_DEBUG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *GC_DEBUG.get_or_init(|| std::env::var("RUSTCFML_GC_DEBUG").is_ok()) {
            let (s, a, q, sc) = cfml_common::cycle_gc::log_type_breakdown();
            eprintln!(
                "[cycle_gc] request end: live_threads={} running={} log_len={:?} \
                 (structs={} arrays={} queries={} scopes={}) deferred_pending={}",
                vm.live_threads.len(),
                running_joins.len(),
                cfml_common::cycle_gc::log_len(),
                s, a, q, sc,
                cfml_common::cycle_gc::deferred_pending(),
            );
            cfml_vm::report_live_seeds();
            cfml_vm::report_live_bodies();
        }
        static CACHE_CENSUS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *CACHE_CENSUS.get_or_init(|| std::env::var("RUSTCFML_CACHE_CENSUS").is_ok()) {
            if let Some(ss) = vm.server_state.as_ref() {
                cfml_vm::report_cache_census(ss);
            }
            if let Some(sites) = cfml_common::cycle_gc::drain_top_sites(25) {
                eprintln!("[cycle_gc] top sampled struct/array allocation sites this request:");
                for (site, n) in sites {
                    eprintln!("    {:>7}  {}", n, site);
                }
            }
        }
        // Diagnostic probe root: the live application scope, so the roots report
        // can say how much of the surviving graph the APPLICATION is holding.
        let mut probes: Vec<(String, cfml_common::dynamic::CfmlValue)> = Vec::new();
        if std::env::var("RUSTCFML_GC_ROOTS").is_ok() {
            use cfml_common::dynamic::CfmlValue;
            if let Some(a) = vm.application_scope.clone() {
                probes.push(("application scope".to_string(), CfmlValue::Struct(a)));
            }
            if let Some(ss) = vm.server_state.as_ref() {
                probes.push((
                    "server scope".to_string(),
                    CfmlValue::Struct(ss.server_scope.clone()),
                ));
                let pcs: Vec<CfmlValue> = ss
                    .pseudo_ctor_app_scopes
                    .read()
                    .values()
                    .cloned()
                    .map(CfmlValue::Struct)
                    .collect();
                for (i, v) in pcs.into_iter().enumerate() {
                    probes.push((format!("pseudo-ctor app scope #{}", i), v));
                }
                // `ApplicationState::config` is the OTHER half of a stored
                // application — Application.cfc's `this.*` — and it is a plain
                // `ValueMap` held by the store, so it is neither a tracked node
                // nor probed. Anything it holds therefore reads as externally
                // owned with no visible holder, which is exactly the shape this
                // hunt keeps ending on. Probe it so "unreachable from any
                // persistent scope" means what it says.
                // Live sessions. The in-process store holds real object
                // references, so a session is a persistent root exactly like the
                // application scope — and it is the one the reports were missing.
                for (id, vars) in ss.sessions.probe_variables() {
                    for (k, v) in vars.iter() {
                        probes.push((format!("session {}.{}", id, k), v.clone()));
                    }
                }
                // Scopes held by threads that are STILL RUNNING. Anything only
                // they can reach is legitimately retained, not leaked — but it
                // is invisible to the collector, so without this it reads as an
                // unexplained orphan and sends the hunt down a blind alley.
                for (n, v) in cfml_vm::live_body_roots() {
                    probes.push((n, v));
                }
                if let Some(name) = vm.application_name() {
                    if let Some(state) = ss.applications.get(name) {
                        for (k, v) in state.config.iter() {
                            probes.push((format!("app config.{}", k), v.clone()));
                        }
                    }
                }
            }
        }
        cfml_common::cycle_gc::set_probe_root(probes);
        drop(vm);
        if any_running {
            cfml_common::cycle_gc::defer_current_log(running_joins);
        } else {
            cfml_common::cycle_gc::collect();
            cfml_common::cycle_gc::disable_and_clear();
        }
        // A reload displaced a generation this request: sweep it now rather than
        // waiting for the doubling budget (see `cycle_gc::DISPLACED_PENDING`). If
        // the reload's threads are still running this is a no-op and the last
        // thread out does it instead.
        cfml_common::cycle_gc::sweep_if_displaced();
        // `--max-memory`: a request that pushed the process over the soft limit
        // sheds now, rather than the next arrival paying for it with a 503.
        if let Some(e) = memory_limit::enforcer() {
            e.on_request_end();
        }
        cfml_common::cycle_gc::set_probe_root(Vec::new());
        // Reclaim any previously-deferred logs whose threads have since finished.
        cfml_common::cycle_gc::collect_ready_deferred();
    }

    #[cfg(all(feature = "obs-otel", not(target_arch = "wasm32")))]
    if let (Some(m), Some((_, route))) = (mem_meter, otel_req.as_ref()) {
        let r = m.read();
        // The response is still held here, on its way to the client: it isn't
        // memory the request left behind.
        let in_flight = match &response {
            Ok(resp) => resp.output.capacity() as u64
                + match &resp.response_body {
                    Some(cfml_common::dynamic::CfmlValue::Binary(b)) => b.len() as u64,
                    Some(v) => v.as_string().len() as u64,
                    None => 0,
                },
            Err(_) => 0,
        };
        otel::record_request_memory(
            route,
            r.allocated + thread_mem,
            r.peak,
            r.retained.saturating_sub(in_flight),
        );
    }
    #[cfg(not(all(feature = "obs-otel", not(target_arch = "wasm32"))))]
    let _ = (mem_meter, thread_mem);
    response
}

// ---------------------------------------------------------------------------
// Web server
// ---------------------------------------------------------------------------

/// `server.cfmlExtensions` with the core CFML extensions always included.
fn effective_cfml_extensions(configured: &[String]) -> Vec<String> {
    let mut out: Vec<String> = ["cfm", "cfc", "cfml"].iter().map(|s| s.to_string()).collect();
    for ext in configured {
        let ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
        if !ext.is_empty() && !out.contains(&ext) {
            out.push(ext);
        }
    }
    out
}

struct AppState {
    doc_root: PathBuf,
    /// Extensions executed as CFML: `server.cfmlExtensions` plus the fixed
    /// core `cfm`, `cfc`, `cfml`. The core is not optional — a config that
    /// listed only `["cfm"]` (to add nothing, or by mistake) used to make
    /// every `.cfc` a static file, serving component SOURCE to any client.
    cfml_extensions: Vec<String>,
    port: u16,
    debug: bool,
    server_state: ServerState,
    rewrite_rules: Vec<rewrite::RewriteRule>,
    vfs: Arc<dyn Vfs>,
    sandbox: bool,
    /// Cache of URL-path → resolved file. Only populated in production mode;
    /// keyed by the rewritten URL path (after rewrite rules have applied).
    resolved_file_cache: Arc<RwLock<HashMap<String, Option<ResolvedFile>>>>,
    /// Front-controller fallback template resolution, computed once per
    /// process (production mode only — dev keeps re-resolving so a template
    /// created while the server runs is picked up). The fallback target is a
    /// fixed config value, so re-running `resolve_file` on it for every
    /// unresolved URL (i.e. every routed request on a front-controller app)
    /// was pure repeated IO. Outer `Option` = "not computed yet".
    fallback_resolved_cache: Arc<RwLock<Option<Option<ResolvedFile>>>>,
    /// Resolved RustCFML configuration. In production mode this is read once
    /// at startup; dev mode currently also reads once (live-reload lands in a
    /// later phase). Used for HTTP-block list and downstream wiring.
    cfconfig: Arc<RustCfmlConfig>,
    /// `server.maxConcurrentRequests`: one permit per request inside
    /// `handle_request`. WebSocket connections take their own route and
    /// `cfthread` bodies run on plain OS threads, so neither holds one.
    request_gate: Arc<tokio::sync::Semaphore>,
}

/// How long an over-cap request waits for a `request_gate` permit before it
/// is shed with 503. Short on purpose: a slot that does not free up within
/// this window means the server is genuinely saturated, and holding the
/// client (and its connection) any longer only deepens the queue.
pub(crate) const REQUEST_GATE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Resolve `server.maxConcurrentRequests` to a permit count: the configured
/// value, or 4 × the available CPU cores when it is 0/unset. The CFML side of
/// a request runs on the blocking pool, so the cap is what keeps a flood of
/// slow pages from piling blocking threads (and their 64 MB stacks) without
/// bound.
fn request_gate_permits(configured: u32) -> usize {
    if configured > 0 {
        return configured as usize;
    }
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .saturating_mul(4)
}

#[allow(clippy::too_many_arguments)]
fn run_server(
    doc_root: &Path,
    port: u16,
    socket: Option<PathBuf>,
    debug: bool,
    single_threaded: bool,
    vfs: Arc<dyn Vfs>,
    sandbox: bool,
    production: bool,
    cfconfig: Arc<RustCfmlConfig>,
    profile: bool,
    memprofile_on: bool,
    bytecode_cache_dir: Option<PathBuf>,
) {
    // Sampling heap profiler. Armed for the life of the server; dumps on
    // SIGUSR2 (no restart needed) and once more on graceful shutdown.
    #[cfg(all(feature = "memprofile", unix))]
    if memprofile_on {
        memprofile::arm("rustcfml-memprofile");
    }
    #[cfg(not(all(feature = "memprofile", unix)))]
    let _ = memprofile_on;

    // Native sampling profiler (Phase 6) in serve mode. Sampling is process-wide
    // (a SIGPROF timer over all worker threads), so it captures aggregate CPU
    // across every request served — profile under load, then Ctrl+C to write the
    // flamegraph. The guard is a plain local held across `block_on` (a blocking
    // call, not an await), so there's no Send/await concern; the report is
    // written after the server shuts down gracefully, below.
    #[cfg(all(feature = "obs-pprof", unix))]
    let profiler = if profile {
        pprof_profile::start("rustcfml-profile")
    } else {
        None
    };
    #[cfg(not(all(feature = "obs-pprof", unix)))]
    let _ = profile;

    // Arm the request-boundary cycle collector so a long-lived serve process
    // reclaims reference cycles instead of leaking them on every request. Opt
    // out with RUSTCFML_NO_CYCLE_GC=1.
    if std::env::var("RUSTCFML_NO_CYCLE_GC").map(|v| v != "0" && !v.is_empty()).unwrap_or(false) {
        log::info!("cycle collector disabled via RUSTCFML_NO_CYCLE_GC");
    } else {
        cfml_common::cycle_gc::arm();
    }

    // The debug footer's memory panel and the memory metrics read the same
    // footprint `--max-memory` acts on. With debugging enabled in the server
    // config, allocation accounting starts now, before anything is allocated
    // for requests, so the process-wide live-heap figure covers everything
    // (see `cfml_common::mem_account`).
    cfml_common::mem_account::set_footprint_fn(memory_limit::footprint_bytes);
    if cfconfig.debugging.enabled {
        cfml_common::mem_account::enable_at_startup();
    }

    let rt = if single_threaded {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            // `spawn_blocking` still runs requests on pool threads here; give
            // them the same stack (and guard) as the multi-threaded runtime.
            .thread_stack_size(64 * 1024 * 1024)
            .on_thread_start(|| cfml_common::stack_guard::init(64 * 1024 * 1024))
            .build()
            .unwrap()
    } else {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_stack_size(64 * 1024 * 1024) // 64MB — parity with the CLI main thread for deep ColdBox/WireBox autowiring
            // Requests run on the blocking pool (`spawn_blocking`); arm the
            // native-stack guard on each of its threads so runaway recursion
            // is a CFML error on that request, not an abort of the server.
            .on_thread_start(|| cfml_common::stack_guard::init(64 * 1024 * 1024))
            .build()
            .unwrap()
    };
    rt.block_on(async_run_server(doc_root, port, socket, debug, single_threaded, vfs, sandbox, production, cfconfig, bytecode_cache_dir));

    // Server has shut down gracefully (Ctrl+C) — write the flamegraph + pprof.
    #[cfg(all(feature = "obs-pprof", unix))]
    if let Some(session) = profiler {
        session.finish();
    }

    if cfml_common::perf_counters::enabled() {
        eprintln!("{}", cfml_common::perf_counters::report());
        #[cfg(feature = "frame-census")]
        eprintln!(
            "{}",
            cfml_common::perf_counters::frame_census::report(
                std::env::var("RCFML_FRAME_CENSUS_TOP").ok()
                    .and_then(|v| v.parse().ok()).unwrap_or(40)
            )
        );
        #[cfg(feature = "op-census")]
        eprintln!(
            "{}",
            cfml_common::perf_counters::op_census::report(
                &cfml_codegen::compiler::BytecodeOp::CENSUS_NAMES
            )
        );
        #[cfg(feature = "call-phases")]
        eprintln!(
            "{}",
            cfml_common::perf_counters::call_phases::report(&CALL_PHASE_LABELS)
        );
        #[cfg(feature = "call-phases")]
        eprintln!("{}", cfml_common::perf_counters::call_phases::branch_report());
        #[cfg(feature = "call-phases")]
        eprintln!("{}", cfml_common::perf_counters::call_phases::p8_report());
        #[cfg(feature = "call-phases")]
        eprintln!("{}", cfml_common::perf_counters::call_phases::p4_report());
        #[cfg(feature = "bif-census")]
        eprintln!("{}", cfml_common::perf_counters::bif_census::report(40));
        // Raw dump too: the human report above truncates and shows CUMULATIVE
        // shares, so only a diff of two raw dumps yields one request's real mix.
        #[cfg(feature = "bif-census")]
        eprintln!("{}", cfml_common::perf_counters::bif_census::report_raw());
    }

    #[cfg(all(feature = "memprofile", unix))]
    if memprofile_on {
        memprofile::finish("rustcfml-memprofile");
    }
}

/// Known Lucee Memcached extension Java class names (both the old and new bundle).
const LUCEE_MEMCACHED_CLASSES: &[&str] = &[
    "org.lucee.extension.io.cache.memcache.memcacheraw",  // Lucee 5 / early 6
    "org.lucee.extension.cache.mc.memcachedcache",        // Lucee 6 current
];

/// Map a Lucee-style `class` field to a RustCFML provider string, or return
/// the `provider` field directly when no class is present.
fn resolve_provider(cache_cfg: &cfml_config::CacheCfg) -> &str {
    if !cache_cfg.provider.is_empty() {
        return &cache_cfg.provider;
    }
    let class_lc = cache_cfg.class.to_lowercase();
    if LUCEE_MEMCACHED_CLASSES.iter().any(|c| class_lc.as_str() == *c) {
        return "memcached";
    }
    ""
}

/// Parse a Memcached server list from either format:
/// - RustCFML `properties.servers` — `["host:port", ...]` JSON array
/// - Lucee `custom.servers` — `"host1:port host2:port"` space/comma-separated string
#[cfg(feature = "memcached")]
fn resolve_memcached_servers(cache_cfg: &cfml_config::CacheCfg) -> Vec<String> {
    if !cache_cfg.properties.servers.is_empty() {
        return cache_cfg.properties.servers.clone();
    }
    if let Some(raw) = cache_cfg.custom.get("servers") {
        return raw
            .split([' ', ','])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
    }
    Vec::new()
}

/// Build a `Discovery` strategy from the cluster cache properties.
///
/// Resolution order:
/// 1. `discovery.method` set explicitly → use that method.
/// 2. Legacy: `discovery.method` empty + `seeds` non-empty → "static".
/// 3. Otherwise → empty static (node starts solo).
#[cfg(feature = "cluster")]
fn build_discovery(
    props: &cfml_config::CacheProperties,
    listen_addr: &str,
) -> session::discovery::Discovery {
    use session::discovery::{
        Discovery, DnsDiscovery, KubernetesDiscovery, MulticastDiscovery, StaticSeeds,
    };

    // Default port for DNS/multicast: pull from listen_addr.
    let default_port: u16 = listen_addr
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse().ok())
        .unwrap_or(7946);

    let method = props.discovery.method.trim().to_lowercase();
    let method = if method.is_empty() && !props.seeds.is_empty() {
        "static".to_string()
    } else if method.is_empty() {
        // Treat absent discovery + empty seeds as a solo-static node.
        "static".to_string()
    } else {
        method
    };

    match method.as_str() {
        "static" => {
            let seeds: Vec<String> = if !props.discovery.seeds.is_empty() {
                props.discovery.seeds.clone()
            } else {
                props.seeds.clone()
            };
            Discovery::Static(StaticSeeds::new(&seeds))
        }
        "dns" => {
            let name = props.discovery.name.clone();
            if name.is_empty() {
                eprintln!(
                    "[session/cluster] discovery.method=dns but discovery.name is empty — falling back to static seeds"
                );
                return Discovery::Static(StaticSeeds::new(&props.seeds));
            }
            let port = if props.discovery.port == 0 {
                default_port
            } else {
                props.discovery.port
            };
            Discovery::Dns(DnsDiscovery::new(name, port, props.discovery.interval_secs))
        }
        "kubernetes" | "k8s" => {
            if props.discovery.label_selector.trim().is_empty() {
                eprintln!(
                    "[session/cluster] discovery.method=kubernetes needs discovery.labelSelector (e.g. \"app=myproject\") — falling back to static seeds"
                );
                return Discovery::Static(StaticSeeds::new(&props.seeds));
            }
            let port = if props.discovery.port == 0 {
                default_port
            } else {
                props.discovery.port
            };
            Discovery::Kubernetes(KubernetesDiscovery::new(
                &props.discovery.api_server,
                &props.discovery.namespace,
                &props.discovery.label_selector,
                port,
                props.discovery.interval_secs,
            ))
        }
        "multicast" => {
            let group = props.discovery.group.clone();
            let port = if props.discovery.port == 0 {
                default_port
            } else {
                props.discovery.port
            };
            // Advertise the listen address so peers can connect back. If
            // the bind is a wildcard, multicast announcements with that
            // address are useless to peers — warn the operator.
            let self_addr: std::net::SocketAddr =
                listen_addr.parse().unwrap_or_else(|_| {
                    "0.0.0.0:7946".parse().expect("hardcoded fallback addr is valid")
                });
            if self_addr.ip().is_unspecified() {
                eprintln!(
                    "[session/cluster] discovery.method=multicast but listenAddr is a wildcard ({}) — peers won't be able to dial back. Set listenAddr to a routable address.",
                    listen_addr
                );
            }
            let key = Some(props.secret_key.trim())
                .filter(|k| !k.is_empty())
                .map(|k| k.as_bytes().to_vec());
            match MulticastDiscovery::start(
                group,
                port,
                props.discovery.interval_secs,
                self_addr,
                key,
            ) {
                Ok(m) => Discovery::Multicast(m),
                Err(e) => {
                    eprintln!(
                        "[session/cluster] failed to start multicast discovery: {} — falling back to static seeds",
                        e
                    );
                    Discovery::Static(StaticSeeds::new(&props.seeds))
                }
            }
        }
        other => {
            eprintln!(
                "[session/cluster] unknown discovery.method='{}' — falling back to static seeds",
                other
            );
            Discovery::Static(StaticSeeds::new(&props.seeds))
        }
    }
}

/// Construct the session store from `.cfconfig.json` settings.
///
/// Resolution order: `sessionStorage` name in cfconfig → look up `caches`
/// entry → dispatch on `provider` (or Lucee `class`). Falls back to
/// `MemoryStore` if no config is present or the named cache is not found.
/// The process's one gossip cluster node, shared by clustered sessions,
/// WebSocket fan-out and application messaging (`cbjgroups`).
#[cfg(feature = "cluster")]
static CLUSTER_NODE: tokio::sync::OnceCell<Option<session::cluster::ClusterNode>> =
    tokio::sync::OnceCell::const_new();

/// Start the cluster node from `props` — the top-level `cluster` block or a
/// `provider: "cluster"` cache — unless one is already running, in which case
/// that one is returned (a second set of addressing is ignored, and said so).
#[cfg(feature = "cluster")]
async fn ensure_cluster_node(
    props: &cfml_config::CacheProperties,
    ws_registry: &Arc<cfml_vm::websocket::WebSocketRegistry>,
) -> Option<&'static session::cluster::ClusterNode> {
    if CLUSTER_NODE.initialized() {
        if !props.listen_addr.is_empty() {
            println!(
                "[cluster] a cluster node is already running; ignoring the second cluster configuration (listenAddr {})",
                props.listen_addr
            );
        }
        return CLUSTER_NODE.get().and_then(|n| n.as_ref());
    }
    CLUSTER_NODE
        .get_or_init(|| async {
            let listen_addr = if !props.listen_addr.is_empty() {
                props.listen_addr.clone()
            } else {
                "0.0.0.0:7946".to_string()
            };
            let node_name = if !props.node_name.is_empty() {
                props.node_name.clone()
            } else if !props.advertise_addr.is_empty() {
                props.advertise_addr.clone()
            } else {
                format!("{}-{}", listen_addr, uuid::Uuid::new_v4().simple())
            };
            // The cluster bus carries every session document and accepts
            // writes to them, so it must not be open to whoever can reach the
            // port. A key is required unless the node only listens on loopback.
            let secret_key = match parse_cluster_secret_key(&props.secret_key) {
                Ok(k) => k,
                Err(e) => {
                    eprintln!("[cluster] refusing to start: {e}");
                    return None;
                }
            };
            if secret_key.is_none() {
                let loopback = listen_addr
                    .parse::<std::net::SocketAddr>()
                    .map(|a| a.ip().is_loopback())
                    .unwrap_or(false);
                if !loopback {
                    eprintln!(
                        "[cluster] refusing to start: listenAddr {listen_addr} is reachable from \
                         other hosts but no `secretKey` is configured. Without one any host that \
                         can reach the port can read and forge every session. Set `secretKey` \
                         (base64 of 16, 24 or 32 random bytes, e.g. `openssl rand -base64 32`) \
                         on every member, or bind listenAddr to 127.0.0.1."
                    );
                    return None;
                }
                eprintln!("[cluster] no secretKey: gossip is unencrypted (loopback only)");
            }
            let discovery = build_discovery(props, &listen_addr);
            let label = discovery.label();
            // Unify the WebSocket registry's node id with the cluster node name
            // BEFORE any connection: cross-node ids and `NodeGone` eviction key
            // off this match. Must happen before the registry mints conn ids.
            ws_registry.set_node_id(node_name.clone());
            match session::cluster::ClusterNode::start(
                &listen_addr,
                discovery,
                node_name.clone(),
                Some(ws_registry.clone()),
                secret_key,
            )
            .await
            {
                Ok(node) => {
                    println!(
                        "[cluster] node '{}' up (listen={}, discovery={})",
                        node_name, listen_addr, label
                    );
                    ws_registry.set_broker(node.ws_broker());
                    cfml_vm::cluster_bus::install_transport(node.app_transport());
                    Some(node)
                }
                Err(e) => {
                    eprintln!("[cluster] failed to start the cluster node on {}: {}", listen_addr, e);
                    None
                }
            }
        })
        .await
        .as_ref()
}

/// `secretKey` from the cluster properties: empty = none; otherwise base64 of
/// exactly 16, 24 or 32 bytes.
#[cfg(feature = "cluster")]
fn parse_cluster_secret_key(raw: &str) -> Result<Option<memberlist::proto::SecretKey>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    raw.parse::<memberlist::proto::SecretKey>().map(Some).map_err(|e| {
        format!("secretKey must be base64 of 16, 24 or 32 bytes (AES-128/192/256): {e}")
    })
}

async fn build_session_store(
    cfconfig: &RustCfmlConfig,
    #[cfg_attr(not(feature = "cluster"), allow(unused_variables))]
    ws_registry: &Arc<cfml_vm::websocket::WebSocketRegistry>,
) -> Arc<dyn cfml_vm::session_store::SessionStore> {
    let storage_name = cfconfig.session_storage.trim();
    if storage_name.is_empty() || storage_name.eq_ignore_ascii_case("memory") {
        return Arc::new(cfml_vm::session_store::MemoryStore::new());
    }

    let cache_cfg = match cfconfig.caches.get(storage_name) {
        Some(c) => c,
        None => {
            // Lucee compat: `sessionStorage` may name a defined datasource
            // directly (no cache entry). That's the form Lucee `.cfconfig.json`
            // exports use for DB session storage.
            if cfconfig
                .datasources
                .keys()
                .any(|k| k.eq_ignore_ascii_case(storage_name))
            {
                println!(
                    "[session] Using datasource session store (datasource={}, table={})",
                    storage_name,
                    session::datasource::DEFAULT_TABLE
                );
                return Arc::new(session::datasource::DatasourceStore::new(
                    storage_name,
                    session::datasource::DEFAULT_TABLE,
                    storage_name,
                ));
            }
            eprintln!(
                "[session] sessionStorage cache '{}' not found in caches — using in-process memory store",
                storage_name
            );
            return Arc::new(cfml_vm::session_store::MemoryStore::new());
        }
    };

    // Warn if the cache is not flagged for storage (Lucee requires storage=true).
    // We emit a warning but do not refuse — RustCFML configs may omit the flag.
    if !cache_cfg.storage {
        eprintln!(
            "[session] Cache '{}' does not have storage=true — if this came from a Lucee \
             .cfconfig.json, add \"storage\": true to the cache definition",
            storage_name
        );
    }

    let provider = resolve_provider(cache_cfg).to_lowercase();

    match provider.as_str() {
        "memory" | "" => Arc::new(cfml_vm::session_store::MemoryStore::new()),

        "datasource" => {
            // `properties.datasource` names the backing datasource; fall back
            // to the cache name itself if omitted (a cache literally named
            // after the datasource). `properties.table` overrides the default.
            let ds = if !cache_cfg.properties.datasource.is_empty() {
                cache_cfg.properties.datasource.clone()
            } else {
                storage_name.to_string()
            };
            let table = if !cache_cfg.properties.table.is_empty() {
                cache_cfg.properties.table.clone()
            } else {
                session::datasource::DEFAULT_TABLE.to_string()
            };
            if !cfconfig
                .datasources
                .keys()
                .any(|k| k.eq_ignore_ascii_case(&ds))
            {
                eprintln!(
                    "[session] datasource provider references datasource '{}' which is not defined in cfconfig.datasources — using memory store",
                    ds
                );
                return Arc::new(cfml_vm::session_store::MemoryStore::new());
            }
            println!(
                "[session] Using datasource session store (datasource={}, table={})",
                ds, table
            );
            Arc::new(session::datasource::DatasourceStore::new(&ds, &table, &ds))
        }

        #[cfg(feature = "memcached")]
        "memcached" => {
            let servers = resolve_memcached_servers(cache_cfg);
            if servers.is_empty() {
                eprintln!("[session] Memcached provider configured but no servers listed — using memory store");
                return Arc::new(cfml_vm::session_store::MemoryStore::new());
            }
            let key_prefix = if !cache_cfg.properties.key_prefix.is_empty() {
                cache_cfg.properties.key_prefix.clone()
            } else {
                "rustcfml:sess:".to_string()
            };
            match session::memcached::MemcachedStore::new(&servers, &key_prefix) {
                Ok(store) => {
                    println!("[session] Using Memcached session store ({})", servers.join(", "));
                    Arc::new(store)
                }
                Err(e) => {
                    eprintln!("[session] Failed to connect to Memcached: {} — falling back to memory store", e);
                    Arc::new(cfml_vm::session_store::MemoryStore::new())
                }
            }
        }

        #[cfg(not(feature = "memcached"))]
        "memcached" => {
            eprintln!("[session] Memcached provider requested but binary was not compiled with --features memcached — using memory store");
            Arc::new(cfml_vm::session_store::MemoryStore::new())
        }

        #[cfg(feature = "cluster")]
        "cluster" => match ensure_cluster_node(&cache_cfg.properties, ws_registry).await {
            Some(node) => {
                println!("[session] Using cluster session store; WebSocket fan-out clustered");
                Arc::new(node.session_store())
            }
            None => {
                eprintln!("[session] Cluster unavailable — falling back to memory store");
                Arc::new(cfml_vm::session_store::MemoryStore::new())
            }
        },

        #[cfg(not(feature = "cluster"))]
        "cluster" => {
            eprintln!("[session] Cluster provider requested but binary was not compiled with --features cluster — using memory store");
            Arc::new(cfml_vm::session_store::MemoryStore::new())
        }

        other => {
            eprintln!("[session] Unknown session storage provider '{}' — using memory store", other);
            Arc::new(cfml_vm::session_store::MemoryStore::new())
        }
    }
}

/// Spawn the background session-expiry reaper. The reaper wakes on a timer,
/// drains every expired session out of the store (off the request path), and
/// queues an `onSessionEnd` delivery per drained session against its owning
/// application. The hook fires on the next request for that application
/// (cleanup-only delivery). A `reapIntervalSecs` of 0 disables the reaper
/// entirely — read-path exactness and native store TTL still apply.
fn spawn_session_reaper(server_state: cfml_vm::ServerState, cfconfig: &RustCfmlConfig) {
    let cfg = cfconfig.session.clone();
    if cfg.reap_interval_secs == 0 {
        println!("[session] background reaper disabled (reapIntervalSecs = 0)");
        return;
    }
    let interval = std::time::Duration::from_secs(cfg.reap_interval_secs);
    let batch_max = cfg.reap_batch_max;
    let adaptive = cfg.reap_adaptive;
    println!(
        "[session] background reaper enabled (interval={}s, adaptive={}, batchMax={})",
        cfg.reap_interval_secs, adaptive, batch_max
    );
    let sessions = server_state.sessions.clone();
    let pending_owner = server_state;

    tokio::spawn(async move {
        // First tick is a full interval away — don't reap immediately on boot.
        loop {
            // Decide how long to sleep. Adaptive: until the earliest known
            // expiry, capped at the configured tick (and floored at 1s so a
            // burst of already-expired sessions can't spin). Stores that can't
            // compute the next expiry return None and fall back to the tick.
            let delay = if adaptive {
                let now = now_unix_secs();
                match sessions.next_expiry(now) {
                    Some(next) => {
                        let secs = next.saturating_sub(now).clamp(1, cfg.reap_interval_secs);
                        std::time::Duration::from_secs(secs)
                    }
                    None => interval,
                }
            } else {
                interval
            };
            tokio::time::sleep(delay).await;

            let now = now_unix_secs();
            // `take_expired` may run blocking SQL (datasource store) — keep it
            // off the async worker threads.
            let sessions_for_blocking = sessions.clone();
            let drained =
                tokio::task::spawn_blocking(move || sessions_for_blocking.take_expired(now))
                    .await
                    .unwrap_or_default();

            if drained.is_empty() {
                continue;
            }
            let count = drained.len();
            let mut dropped_any = false;
            for (app_name, _id, vars) in drained {
                // app_name is "" for stores that don't record it (memcached /
                // KV); those never reach here because their take_expired is a
                // no-op, but guard anyway — an unkeyed hook can never be
                // delivered, so skip queuing it rather than stranding memory.
                if app_name.is_empty() {
                    continue;
                }
                if pending_owner.queue_session_end(&app_name, vars, batch_max) {
                    dropped_any = true;
                }
            }
            if dropped_any {
                log::warn!(
                    "[session] reaper dropped the oldest pending onSessionEnd for at least one \
                     application (reapBatchMax = {} reached — that application has not been \
                     requested recently)",
                    batch_max
                );
            }
            log::debug!("[session] reaper drained {} expired session(s)", count);
        }
    });
}

/// Current unix epoch seconds (wall clock).
fn now_unix_secs() -> u64 {
    cfml_common::clock::now_unix_secs()
}

/// The serve-mode startup banner. Called ONLY after a listener has been bound,
/// so its appearance is proof the server is accepting — it previously printed
/// during setup and could be immediately followed by a fatal bind error.
///
/// Carries the binary's version so a running server can be identified at a
/// glance (which build is this? did my install actually take?) without having
/// to stop it and run `--version`.
fn print_ready_banner(what: &str, mode: &str, doc_root: &Path) {
    println!(
        "RustCFML server v{} {} ({})",
        env!("CARGO_PKG_VERSION"),
        what,
        mode
    );
    println!("Document root: {}", doc_root.display());
    // `--max-memory` status belongs at EVERY bind site, not just the TCP one.
    // A socket deployment — the engine behind nginx — is precisely where an
    // operator has no other way to see whether the limit took effect, and it is
    // where the "cannot be enforced" warning matters most.
    if let Some(e) = memory_limit::enforcer() {
        match memory_limit::footprint_bytes() {
            Some(fp) => println!(
                "Memory limit: {} (new requests refused with 503 above {}, largest \
                 in-flight request aborted above {}; {} now {})",
                memory_limit::human(e.limit().max),
                memory_limit::human(e.limit().soft),
                memory_limit::human(e.limit().hard),
                memory_limit::footprint_source(),
                memory_limit::human(fp)
            ),
            None => println!(
                "warning: --max-memory {} cannot be enforced: the process's memory \
                 footprint can't be measured on this platform",
                memory_limit::human(e.limit().max)
            ),
        }
    }
    println!("Press Ctrl+C to stop\n");
}

async fn async_run_server(
    doc_root: &Path,
    port: u16,
    socket: Option<PathBuf>,
    debug: bool,
    single_threaded: bool,
    vfs: Arc<dyn Vfs>,
    sandbox: bool,
    production: bool,
    cfconfig: Arc<RustCfmlConfig>,
    bytecode_cache_dir: Option<PathBuf>,
) {
    let mut server_state = ServerState::with_config(production, cfconfig.clone());
    server_state.disk_cache_dir = bytecode_cache_dir;
    // The standalone cluster (`cluster` block) comes up first, so a cluster
    // session store configured alongside it shares the same node.
    #[cfg(feature = "cluster")]
    if let Some(props) = cfconfig.cluster.as_ref() {
        ensure_cluster_node(props, &server_state.websocket).await;
    }
    server_state.sessions = build_session_store(&cfconfig, &server_state.websocket).await;
    // `strip_verbatim_prefix`: on Windows `canonicalize` yields the `\\?\D:\...`
    // extended-length form, and the webroot is the ROOT of every path expandPath
    // and the file BIFs build (GH #422 — `expandPath("/")` handed back a path
    // `directoryList` could not use).
    server_state.webroot = Some(std::path::PathBuf::from(
        cfml_common::vfs::strip_verbatim_prefix(
            &fs::canonicalize(doc_root)
                .unwrap_or_else(|_| doc_root.to_path_buf())
                .to_string_lossy(),
        ),
    ));

    // Sampling profiler (Phase 2 of the observability plan). When
    // `observability.profiler.enabled`, build the shared registry and spawn a
    // single watchdog thread that asks slow in-flight requests to sample their
    // own call stacks. Off by default — the field stays `None` and the VM never
    // installs a per-request handle, so the LineInfo hook remains a `None` branch.
    {
        let pcfg = &cfconfig.observability.profiler;
        if cfconfig.observability.enabled && pcfg.enabled {
            let hub = Arc::new(cfml_vm::profiler::ProfilerHub::new(
                pcfg.threshold_ms,
                pcfg.interval_ms,
                pcfg.max_samples,
            ));
            server_state.profiler = Some(hub.clone());
            let tick = std::time::Duration::from_millis(pcfg.watchdog_tick_ms.max(1));
            std::thread::Builder::new()
                .name("rustcfml-profiler-watchdog".into())
                .spawn(move || loop {
                    std::thread::sleep(tick);
                    hub.tick();
                })
                .expect("spawn profiler watchdog thread");
            println!(
                "Sampling profiler armed (threshold {}ms, interval {}ms, max {} samples)",
                pcfg.threshold_ms, pcfg.interval_ms, pcfg.max_samples
            );
        }
    }

    // OpenTelemetry (Phase 3): initialise the global tracer provider + OTLP
    // batch exporter and the Prometheus metric registry. Off by default; the
    // per-request span-building observer is installed only when this succeeds.
    #[cfg(all(feature = "obs-otel", not(target_arch = "wasm32")))]
    {
        let obs = &cfconfig.observability;
        let ocfg = &obs.otel;
        // `observability.metrics` (metrics alone) names the path when it is on.
        let metrics_path = if obs.metrics.enabled {
            obs.metrics.prometheus_path.as_str()
        } else {
            ocfg.metrics.prometheus_path.as_str()
        };
        if obs.enabled && ocfg.enabled {
            if otel::init(ocfg, metrics_path, obs.metrics.jvm_compatibility).is_some() {
                println!(
                    "OpenTelemetry enabled — traces → OTLP {} (sampleRatio {}), metrics → {}",
                    ocfg.endpoint, ocfg.sample_ratio, metrics_path
                );
            }
        } else if obs.enabled && obs.metrics.enabled {
            otel::init_metrics_only(metrics_path, obs.metrics.jvm_compatibility);
            println!("Prometheus metrics enabled → {}", metrics_path);
        }
    }

    // Populate the global datasource registry from cfconfig so cfquery /
    // queryExecute can resolve `datasource="myDSN"` lookups. Done once per
    // process; replaying with new values is idempotent for tests.
    populate_datasource_registry(&cfconfig);
    populate_default_mail_server(&cfconfig);
    cfml_stdlib::builtins::set_regex_cache_cap(cfconfig.runtime.regex_cache_size);
    cfml_stdlib::markdown::set_defaults(&cfconfig.markdown);
    cfml_stdlib::builtins::set_security_flags(cfml_stdlib::builtins::SecurityFlags {
        csrf_enabled: cfconfig.security.csrf_enabled,
        secure_json: cfconfig.security.secure_json,
        secure_json_prefix: cfconfig.security.secure_json_prefix.clone(),
    });
    coverage::apply_config(&cfconfig);

    // Load URL rewrite rules from cfconfig.urlRewriting.configFile (default
    // "urlrewrite.xml"). Skipped entirely if urlRewriting.enabled = false.
    let rewrite_rules = if !cfconfig.url_rewriting.enabled {
        Vec::new()
    } else {
        let cfg_path = if cfconfig.url_rewriting.config_file.is_empty() {
            "urlrewrite.xml".to_string()
        } else {
            cfconfig.url_rewriting.config_file.clone()
        };
        let rewrite_xml = if std::path::Path::new(&cfg_path).is_absolute() {
            PathBuf::from(&cfg_path)
        } else {
            doc_root.join(&cfg_path)
        };
        let rewrite_xml_str = rewrite_xml.to_string_lossy().to_string();
        if vfs.is_file(&rewrite_xml_str) {
            // Read through the VFS so embedded urlrewrite.xml in a
            // self-contained binary is honoured; reading the real filesystem
            // here would look for an absolute path that does not exist on the
            // deployment machine.
            let rules = match vfs.read_to_string(&rewrite_xml_str) {
                Ok(content) => rewrite::parse_urlrewrite_xml_content(&content),
                Err(e) => {
                    eprintln!("Warning: Could not read urlrewrite.xml: {}", e);
                    Vec::new()
                }
            };
            println!(
                "Loaded {} URL rewrite rule(s) from {}",
                rules.len(),
                rewrite_xml.display()
            );
            rules
        } else {
            Vec::new()
        }
    };

    let mode = if single_threaded { "single-threaded" } else { "multi-threaded" };
    // The banner is NOT printed here. It used to be, ~120 lines before the
    // listener was actually created, so a failed bind printed "RustCFML server
    // running on ..." and only then "Failed to start server: Address already in
    // use" — the success line arriving before the fatal error that contradicted
    // it. It is now emitted by `print_ready_banner` at each bind site, once the
    // listener exists, and reports the address actually bound rather than a
    // hardcoded 0.0.0.0 (which was wrong whenever `server.host` was set).
    let banner_root = fs::canonicalize(doc_root).unwrap_or_else(|_| doc_root.to_path_buf());

    // Spawn the background session reaper (serve mode only). It drains expired
    // session data off the request path on a timer and queues `onSessionEnd`
    // deliveries per application; the hooks themselves fire on the next request
    // for the owning application. Disabled when reapIntervalSecs = 0.
    spawn_session_reaper(server_state.clone(), &cfconfig);
    spawn_upload_reaper(&cfconfig);

    // Drop datasource pools that have sat unused past the idle TTL
    // (RUSTCFML_DB_POOL_IDLE_TTL, default 600 s, 0 disables), so the driver
    // connections — and the per-connection I/O buffers that grow to the largest
    // result they ever carried — go back to the OS instead of being retained
    // for the life of the process. Its own timer, not the session reaper's:
    // that one can be disabled (reapIntervalSecs = 0) or sleep adaptively.
    let housekeeping_state = server_state.clone();
    tokio::spawn(async move {
        // Idle allocator collect: request threads that have exited leave their
        // mimalloc heaps abandoned, and freed pages sit in the allocator's
        // reserve — on a warm Preside server that is a large share of the
        // footprint OUTSIDE the live heap. Collecting on every request cost
        // 31% throughput (GH #354), so instead collect when the server is
        // QUIET: no request in flight, traffic has happened since the last
        // collect, and at least five minutes have passed. An idle server
        // settles back toward its live heap; a busy one never pays.
        let mut last_collect_marker: u64 = 0;
        let mut last_collect = std::time::Instant::now();
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            cfml_stdlib::builtins::sweep_idle_datasource_pools();
            #[cfg(all(
                feature = "mimalloc",
                not(feature = "dhat-heap"),
                not(all(feature = "memprofile", unix))
            ))]
            {
                use std::sync::atomic::Ordering;
                let started = housekeeping_state.requests_started.load(Ordering::Relaxed);
                let active = housekeeping_state.active_requests.load(Ordering::Relaxed);
                if active == 0
                    && started != last_collect_marker
                    && last_collect.elapsed() >= std::time::Duration::from_secs(300)
                {
                    unsafe { libmimalloc_sys::mi_collect(true) };
                    last_collect_marker = started;
                    last_collect = std::time::Instant::now();
                    log::debug!("[memory] idle allocator collect");
                }
            }
            #[cfg(not(all(
                feature = "mimalloc",
                not(feature = "dhat-heap"),
                not(all(feature = "memprofile", unix))
            )))]
            let _ = (&housekeeping_state, &mut last_collect_marker, &mut last_collect);
        }
    });

    // Spawn the deferred cycle-GC sweep (serve mode only, when the collector is
    // armed). Request boundaries already drain deferred logs under load; this
    // timer guarantees a request that spawned a background thread is still
    // reclaimed once that thread finishes even if NO further request ever
    // arrives (an otherwise-idle server). Cheap: an uncontended lock + a length
    // check per tick when the queue is empty.
    if cfml_common::cycle_gc::is_armed() {
        tokio::spawn(async move {
            let tick = std::time::Duration::from_secs(2);
            loop {
                tokio::time::sleep(tick).await;
                tokio::task::spawn_blocking(cfml_common::cycle_gc::collect_ready_deferred)
                    .await
                    .ok();
            }
        });
    }

    // Bind address from cfconfig `server.host`. Captured here because
    // `cfconfig` is moved into `AppState` just below and `app_state` is itself
    // moved into the router before the listener is created.
    let bind_host = {
        let h = cfconfig.server.host.trim();
        if h.is_empty() { "0.0.0.0".to_string() } else { h.to_string() }
    };
    // `server.headerReadTimeout` for the accept loop; `0` = none.
    let header_read_timeout = match cfconfig.server.header_read_timeout {
        0 => None,
        secs => Some(std::time::Duration::from_secs(u64::from(secs))),
    };
    let request_permits = request_gate_permits(cfconfig.server.max_concurrent_requests);
    log::info!(
        "server.maxConcurrentRequests = {} ({})",
        request_permits,
        if cfconfig.server.max_concurrent_requests == 0 { "4 x available cores" } else { "configured" }
    );

    let app_state = Arc::new(AppState {
        doc_root: doc_root.to_path_buf(),
        cfml_extensions: effective_cfml_extensions(&cfconfig.server.cfml_extensions),
        port,
        debug,
        server_state,
        rewrite_rules,
        vfs,
        sandbox,
        resolved_file_cache: Arc::new(RwLock::new(HashMap::new())),
        fallback_resolved_cache: Arc::new(RwLock::new(None)),
        cfconfig,
        request_gate: Arc::new(tokio::sync::Semaphore::new(request_permits)),
    });

    // socket.io transport (Phase 3): a tower layer that owns `/socket.io/` and
    // passes everything else through to the router below. Channel CFCs are
    // reached as socket.io namespaces (`/chat`) — the same CFCs the raw `/ws/`
    // route serves, sharing one registry.
    let socketio_layer = socketio::build_layer(app_state.clone());

    // MCP endpoints are only registered when the app actually has an `mcp/`
    // directory — otherwise a matched `/mcp/{name}` route would shadow a real
    // page at that path. Even then each handler falls back to ordinary request
    // handling when the name resolves to no server CFC.
    let mut app = axum::Router::new()
        // Raw-WebSocket upgrade for channel CFCs under <docroot>/websockets/.
        // Everything else falls through to the normal request handler.
        .route("/ws/{channel}", axum::routing::get(websocket::ws_handler));
    if mcp::app_has_mcp(&app_state.doc_root, &app_state.vfs) {
        mcp::http::spawn_reaper(app_state.server_state.clone());
        app = app.route(
            "/mcp/{name}",
            axum::routing::post(mcp::http::post)
                .get(mcp::http::get)
                .delete(mcp::http::delete),
        );
        // OAuth protected-resource metadata, only when an authorization
        // server is configured. Nothing else under `/.well-known/` is ours:
        // `oauth-authorization-server`, `/authorize`, `/token` and the rest
        // stay with the application.
        if app_state.cfconfig.mcp.oauth.enabled() {
            app = app
                .route(
                    "/.well-known/oauth-protected-resource",
                    axum::routing::get(mcp::http::protected_resource_metadata),
                )
                .route(
                    "/.well-known/oauth-protected-resource/{*resource}",
                    axum::routing::get(mcp::http::protected_resource_metadata),
                );
        }
    }
    let app = app
        .fallback(handle_request)
        .layer(socketio_layer)
        .with_state(app_state.clone());

    // Extension listeners. Started from each bind site below, once the bind has
    // succeeded; stopped as soon as the shutdown signal arrives, so they drain
    // alongside HTTP rather than accepting work until the last request ends.
    let (extensions_stopped_tx, extensions_stopped) = tokio::sync::oneshot::channel::<()>();
    let start_extensions = {
        let webroot = banner_root.clone();
        async move {
            let running = extension_host::start(&app_state, &webroot, production).await;
            // Installed here, before the bind site prints its banner: anyone
            // who has seen the server ready may stop it.
            let signalled = shutdown_signal();
            async move {
                signalled.await;
                tokio::spawn(async move {
                    extension_host::stop(running).await;
                    let _ = extensions_stopped_tx.send(());
                });
            }
        }
    };

    match socket {
        // --socket: bind a Unix domain socket instead of a TCP port.
        Some(sock_path) => {
            #[cfg(unix)]
            {
                // Remove any stale socket file left over from a previous run;
                // bind(2) fails with EADDRINUSE if the path already exists.
                if sock_path.exists() {
                    if let Err(e) = std::fs::remove_file(&sock_path) {
                        eprintln!("Failed to remove stale socket {}: {}", sock_path.display(), e);
                        exit(1);
                    }
                }
                let listener = tokio::net::UnixListener::bind(&sock_path).unwrap_or_else(|e| {
                    eprintln!("Failed to bind Unix socket {}: {}", sock_path.display(), e);
                    exit(1);
                });
                let shutdown = start_extensions.await;
                print_ready_banner(
                    &format!("listening on Unix socket: {}", sock_path.display()),
                    mode,
                    &banner_root,
                );
                // Graceful shutdown on SIGINT/SIGTERM: stop accepting, let
                // in-flight requests finish, then remove the socket file so the
                // next start binds cleanly. Unix-socket peers have no IP
                // address, so the ConnectInfo<SocketAddr> extractor in
                // `handle_request` would fail at runtime; the accept loop
                // stamps a synthetic loopback peer on every request instead so
                // the shared handler works unchanged.
                let cleanup_path = sock_path.clone();
                serve_with_header_timeout(
                    listener,
                    app,
                    header_read_timeout,
                    |_| std::net::SocketAddr::from(([127, 0, 0, 1], 0)),
                    shutdown,
                )
                .await;
                let _ = extensions_stopped.await;
                cfml_vm::upload_temp::remove_outstanding_upload_temp_files();
                #[cfg(all(feature = "obs-otel", not(target_arch = "wasm32")))]
                otel::shutdown();
                let _ = std::fs::remove_file(&cleanup_path);
            }
            #[cfg(not(unix))]
            {
                let _ = &sock_path;
                eprintln!("Unix domain sockets are not supported on this platform");
                exit(1);
            }
        }
        // Default: TCP listener on the configured port.
        None => {
            // `server.host` from cfconfig. This key existed but was never read —
            // the listener hardcoded "0.0.0.0", so a config asking to bind
            // loopback-only was silently ignored and the server was reachable
            // from every interface regardless. The default is "0.0.0.0" (what
            // the engine has always done); set the key to restrict it.
            let host = bind_host;
            let listener = tokio::net::TcpListener::bind((host.as_str(), port)).await.unwrap_or_else(|e| {
                eprintln!("Failed to start server on {}:{}: {}", host, port, e);
                exit(1);
            });
            // Report the address the OS actually gave us — with `--port 0` that
            // is the assigned ephemeral port, not the literal 0 that was asked for.
            let bound = listener
                .local_addr()
                .map(|a| a.to_string())
                .unwrap_or_else(|_| format!("{host}:{port}"));
            let shutdown = start_extensions.await;
            print_ready_banner(&format!("running on http://{bound}"), mode, &banner_root);
            // Disable Nagle's algorithm on accepted connections. For a request/response
            // HTTP server, Nagle adds latency by holding small writes, and can stall on
            // the classic Nagle + delayed-ACK interaction. The accept loop does not set
            // this by default, so opt in via tap_io. (Go net/http, nginx, Node all default on.)
            use axum::serve::ListenerExt;
            let listener = listener.tap_io(|tcp_stream| {
                let _ = tcp_stream.set_nodelay(true);
            });
            // Graceful shutdown on SIGINT/SIGTERM so `main` returns normally.
            // This lets a held resource (e.g. the DHAT Profiler under
            // `--features dhat-heap`) run its Drop and flush its dump instead of
            // being killed mid-flight by the signal — and it is what makes
            // `docker stop` / `kubectl delete pod` exit promptly and cleanly
            // instead of waiting out the grace period (see `shutdown_signal`).
            serve_with_header_timeout(listener, app, header_read_timeout, |a| *a, shutdown).await;
            let _ = extensions_stopped.await;
            // Nothing can be reading this process's upload temp files once it
            // is gone (GH #386).
            cfml_vm::upload_temp::remove_outstanding_upload_temp_files();
            #[cfg(all(feature = "obs-otel", not(target_arch = "wasm32")))]
            otel::shutdown();
        }
    }
}

/// The accept loop. `axum::serve` would do, except that it builds each hyper
/// connection WITHOUT a timer, and hyper disables its header-read timeout
/// (nominally 30 s) when it has no timer to run it on. So a client that sent
/// `GET / HTTP/1.1\r\nX-Slow: ` and then nothing held its connection — and
/// the server's accept slot, socket and buffers — for as long as it cared
/// to, and a few thousand of them is a slowloris that needs no bandwidth at
/// all. The builder is ours here so it carries a `TokioTimer` and
/// `server.headerReadTimeout`; a connection whose header block does not
/// finish in time is closed (there is no request yet to answer with 408).
///
/// Everything else mirrors `axum::serve`: HTTP/1 with upgrades (WebSocket)
/// and HTTP/2 auto-detected on the same port, the peer address stamped on
/// each request as `ConnectInfo<SocketAddr>` (`remote_addr` maps the
/// listener's address type — a Unix socket has none, so it supplies a
/// loopback stand-in), and graceful shutdown: `signal` stops the accept
/// loop, every live connection is told to finish its in-flight request, and
/// the future resolves once the last one has gone.
async fn serve_with_header_timeout<L, F>(
    mut listener: L,
    app: axum::Router,
    header_read_timeout: Option<std::time::Duration>,
    remote_addr: fn(&L::Addr) -> std::net::SocketAddr,
    signal: F,
) where
    L: axum::serve::Listener,
    F: std::future::Future<Output = ()> + Send + 'static,
{
    use futures_util::FutureExt;
    use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
    use hyper_util::server::conn::auto::Builder;
    use hyper_util::service::TowerToHyperService;
    use tokio::sync::watch;
    use tower::ServiceExt;

    // `signal_rx` is dropped when the signal fires; `signal_tx.closed()` is
    // how the accept loop and every connection task learn of it.
    let (signal_tx, signal_rx) = watch::channel(());
    tokio::spawn(async move {
        signal.await;
        drop(signal_rx);
    });
    // Each connection task holds a `close_rx` clone; `close_tx.closed()`
    // resolves once the last of them has finished.
    let (close_tx, close_rx) = watch::channel(());

    loop {
        let (io, addr) = tokio::select! {
            conn = listener.accept() => conn,
            _ = signal_tx.closed() => break,
        };
        let peer = remote_addr(&addr);
        let service = app.clone().map_request(move |mut req: axum::http::Request<_>| {
            req.extensions_mut().insert(axum::extract::ConnectInfo(peer));
            req
        });
        let hyper_service = TowerToHyperService::new(service);
        let signal_tx = signal_tx.clone();
        let close_rx = close_rx.clone();

        tokio::spawn(async move {
            let mut builder = Builder::new(TokioExecutor::new());
            builder
                .http1()
                .timer(TokioTimer::new())
                .header_read_timeout(header_read_timeout);
            let mut conn = std::pin::pin!(
                builder.serve_connection_with_upgrades(TokioIo::new(io), hyper_service)
            );
            let mut signal_closed = std::pin::pin!(signal_tx.closed().fuse());
            loop {
                tokio::select! {
                    result = conn.as_mut() => {
                        if let Err(e) = result {
                            // Includes the header-read timeout firing and the
                            // peer hanging up mid-request: routine, not an error.
                            log::trace!("connection from {peer} ended: {e:#}");
                        }
                        break;
                    }
                    _ = &mut signal_closed => {
                        conn.as_mut().graceful_shutdown();
                    }
                }
            }
            drop(close_rx);
        });
    }

    drop(close_rx);
    drop(listener);
    log::debug!("shutdown: waiting for {} connection(s) to finish", close_tx.receiver_count());
    close_tx.closed().await;
}

/// The first shutdown signal: `SIGINT` (Ctrl+C) or, on unix, `SIGTERM`.
///
/// The handlers are installed by the CALL, not by the first poll of the future
/// it returns: until they are, a signal takes its default action.
///
/// SIGTERM matters more than it looks, and in two different ways.
///
/// * **Outside a container** an unhandled SIGTERM takes the default action and
///   kills the process on the spot: in-flight requests are cut off mid-response,
///   the Unix socket file is left behind, and anything holding a `Drop` (the
///   heap-profiler dump, the OTel exporter flush) never runs.
/// * **As PID 1 in a container** it is worse: the kernel installs no default
///   dispositions for PID 1, so an unhandled SIGTERM is simply IGNORED. That is
///   the stop signal `docker stop`, Kubernetes and systemd all send, so every
///   stop became "wait the full grace period, then SIGKILL" — which is why the
///   reference image had to set `STOPSIGNAL SIGINT` to work around it.
///
/// Handling it turns both cases into the same graceful path Ctrl+C already took:
/// stop accepting, let in-flight requests finish, then return so cleanup runs.
#[cfg(all(not(target_arch = "wasm32"), unix))]
fn shutdown_signal() -> impl std::future::Future<Output = ()> {
    use tokio::signal::unix::{signal, SignalKind};
    let interrupt = signal(SignalKind::interrupt());
    let terminate = signal(SignalKind::terminate());
    async move {
        match (interrupt, terminate) {
            (Ok(mut int), Ok(mut term)) => {
                tokio::select! {
                    _ = int.recv() => eprintln!("\nSIGINT received, shutting down..."),
                    _ = term.recv() => eprintln!("SIGTERM received, shutting down..."),
                }
            }
            // Registration can only fail in exotic conditions; fall back to
            // Ctrl+C rather than refusing to serve.
            (Err(e), _) | (_, Err(e)) => {
                eprintln!("warning: could not listen for SIGTERM ({e}); Ctrl+C only");
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), not(unix)))]
fn shutdown_signal() -> impl std::future::Future<Output = ()> {
    async {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// Render one call-tree node (and its children) as JSON for the profiler
/// admin endpoint.
fn profiler_node_json(node: &cfml_vm::profiler::CallNode, total: f64) -> serde_json::Value {
    serde_json::json!({
        "function": node.function,
        "template": node.template,
        "line": node.line,
        "self": node.self_count,
        "total": node.total_count,
        "selfPercent": (node.self_count as f64 / total) * 100.0,
        "totalPercent": (node.total_count as f64 / total) * 100.0,
        "children": node.children.iter().map(|c| profiler_node_json(c, total)).collect::<Vec<_>>(),
    })
}

/// The `/__rustcfml/profiler` admin endpoint. Returns `None` when the profiler
/// is off (so the request falls through to the normal 404 path); otherwise a
/// JSON document of the recent profiled requests, newest first.
fn profiler_endpoint(state: &Arc<AppState>) -> Option<axum::response::Response> {
    use axum::response::IntoResponse;
    let hub = state.server_state.profiler.as_ref()?;
    let profiles: Vec<serde_json::Value> = hub
        .recent_profiles()
        .iter()
        .map(|p| {
            let total = p.tree.total_count.max(1) as f64;
            serde_json::json!({
                "id": p.id,
                "route": p.route,
                "sampleCount": p.sample_count,
                "tree": profiler_node_json(&p.tree, total),
            })
        })
        .collect();
    let body = serde_json::json!({ "profiles": profiles });
    Some(
        (
            [(axum::http::header::CONTENT_TYPE, "application/json")],
            serde_json::to_string_pretty(&body).unwrap_or_else(|_| "{}".to_string()),
        )
            .into_response(),
    )
}

/// Request entry point. Wraps [`handle_request_inner`] so that whichever of its
/// many exits is taken, the request's buffered `<cflog>` lines reach disk before
/// the response goes out — the durability bound we document for log buffering
/// (at most one request's lines can be lost to a hard crash).
/// Ordinary request handling, reachable from the MCP routes so a `/mcp/...`
/// URL that names no server CFC is still served as the application's own page.
async fn handle_request_for_mcp(
    state: axum::extract::State<Arc<AppState>>,
    addr: axum::extract::ConnectInfo<std::net::SocketAddr>,
    req: axum::extract::Request,
) -> axum::response::Response {
    handle_request(state, addr, req).await
}

tokio::task_local! {
    /// The status a matching urlrewrite rule set with `<set type="status">`,
    /// applied as the response leaves `handle_request`.
    static REWRITE_STATUS: std::cell::Cell<Option<u16>>;
}

async fn handle_request(
    state: axum::extract::State<Arc<AppState>>,
    addr: axum::extract::ConnectInfo<std::net::SocketAddr>,
    req: axum::extract::Request,
) -> axum::response::Response {
    // Admission, in this order, before anything is read off the body:
    //
    // 1. `--max-memory` back-pressure. Over the soft limit the answer is 503
    //    whatever the gate says, so it is decided first — a request the
    //    enforcer is going to shed must not sit in the permit queue for up
    //    to `REQUEST_GATE_WAIT` only to be refused on the other side.
    // 2. `server.maxConcurrentRequests`. The permit lives in `_permit` for
    //    the rest of the handler, so it is released when the response is
    //    built — not when the body has drained — and a request that waited
    //    the whole window without one is shed with `Retry-After: 1`. The
    //    two are never both charged: a memory-shed request never takes a
    //    permit, and a gate-shed one never reaches the enforcer.
    if let Some(fp) = memory_limit::enforcer().and_then(|e| e.check_admission()) {
        let limit = memory_limit::enforcer().map(|e| e.limit().max).unwrap_or(0);
        return axum::response::Response::builder()
            .status(503)
            .header("Retry-After", memory_limit::RETRY_AFTER_SECS.to_string())
            .header("Content-Type", "text/plain; charset=utf-8")
            .body(axum::body::Body::from(format!(
                "503 Service Unavailable: process memory {} is over the configured limit {} (--max-memory); shedding, retry shortly\n",
                memory_limit::human(fp),
                memory_limit::human(limit)
            )))
            .unwrap();
    }
    let gate = state.request_gate.clone();
    let _permit = match tokio::time::timeout(REQUEST_GATE_WAIT, gate.acquire_owned()).await {
        Ok(Ok(permit)) => permit,
        // Closed never happens (the semaphore lives in AppState); treat it
        // like saturation rather than let a request through ungated.
        Ok(Err(_)) | Err(_) => {
            log::warn!(
                "503 {} {}: server.maxConcurrentRequests ({}) reached; no slot freed within {:?}",
                req.method(),
                req.uri().path(),
                state.cfconfig.server.max_concurrent_requests,
                REQUEST_GATE_WAIT
            );
            return axum::response::Response::builder()
                .status(503)
                .header("Retry-After", "1")
                .header("Content-Type", "text/plain; charset=utf-8")
                .body(axum::body::Body::from(
                    "503 Service Unavailable: too many concurrent requests (server.maxConcurrentRequests); retry shortly\n",
                ))
                .unwrap();
        }
    };

    // Whole-request deadline. `server.requestTimeout` bounds the VM from
    // inside (Lucee-faithfully, at blocking points), but a request also
    // spends time outside the VM: reading its body, and in the error page
    // after the VM stops. Capping the handler at `requestTimeout +
    // bodyReadTimeout` means nothing with `requestTimeout` set can outlive
    // both — a request past this point is answered 503 and the VM's own
    // clock finishes the blocking thread. `0` keeps the VM's clock the only
    // bound, as before.
    let deadline = {
        let s = &state.cfconfig.server;
        (s.request_timeout > 0).then(|| {
            std::time::Duration::from_secs(u64::from(s.request_timeout) + u64::from(s.body_read_timeout))
        })
    };
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let scoped = REWRITE_STATUS.scope(std::cell::Cell::new(None), async {
        let r = handle_request_inner(state, addr, req).await;
        (r, REWRITE_STATUS.with(|c| c.get()))
    });
    let (mut response, rewrite_status) = match deadline {
        None => scoped.await,
        Some(limit) => match tokio::time::timeout(limit, scoped).await {
            Ok(done) => done,
            Err(_) => {
                log::error!(
                    "503 {method} {path}: request exceeded server.requestTimeout + server.bodyReadTimeout ({}s) and was abandoned",
                    limit.as_secs()
                );
                (
                    axum::response::Response::builder()
                        .status(503)
                        .header("Content-Type", "text/plain; charset=utf-8")
                        .header("Connection", "close")
                        .body(axum::body::Body::from(format!(
                            "503 Service Unavailable: request exceeded the server deadline of {}s (server.requestTimeout + server.bodyReadTimeout)\n",
                            limit.as_secs()
                        )))
                        .unwrap(),
                    None,
                )
            }
        },
    };
    // Like tuckey, the rule sets the status before the forwarded page runs, so
    // a page that sets its own status (cfheader) keeps it: only a plain 200 is
    // replaced.
    if let Some(code) = rewrite_status {
        if response.status() == axum::http::StatusCode::OK {
            if let Ok(sc) = axum::http::StatusCode::from_u16(code) {
                *response.status_mut() = sc;
            }
        }
    }
    logging::flush_all();
    // Counter-first lever sizing: cumulative totals after every request, so a
    // boot request and warm requests can be separated by diffing consecutive
    // reports. Diagnostics only, opt-in via RUSTCFML_COUNTERS=1.
    if cfml_common::perf_counters::enabled() {
        eprintln!("{}", cfml_common::perf_counters::report());
        #[cfg(feature = "frame-census")]
        eprintln!(
            "{}",
            cfml_common::perf_counters::frame_census::report(
                std::env::var("RCFML_FRAME_CENSUS_TOP").ok()
                    .and_then(|v| v.parse().ok()).unwrap_or(40)
            )
        );
        #[cfg(feature = "op-census")]
        eprintln!(
            "{}",
            cfml_common::perf_counters::op_census::report(
                &cfml_codegen::compiler::BytecodeOp::CENSUS_NAMES
            )
        );
        #[cfg(feature = "call-phases")]
        eprintln!(
            "{}",
            cfml_common::perf_counters::call_phases::report(&CALL_PHASE_LABELS)
        );
        #[cfg(feature = "call-phases")]
        eprintln!("{}", cfml_common::perf_counters::call_phases::branch_report());
        #[cfg(feature = "call-phases")]
        eprintln!("{}", cfml_common::perf_counters::call_phases::p8_report());
        #[cfg(feature = "call-phases")]
        eprintln!("{}", cfml_common::perf_counters::call_phases::p4_report());
        #[cfg(feature = "bif-census")]
        eprintln!("{}", cfml_common::perf_counters::bif_census::report(40));
        // Raw dump too: the human report above truncates and shows CUMULATIVE
        // shares, so only a diff of two raw dumps yields one request's real mix.
        #[cfg(feature = "bif-census")]
        eprintln!("{}", cfml_common::perf_counters::bif_census::report_raw());
    }
    response
}

/// Did this body-read failure come from the size cap, or from the transport?
///
/// `axum::body::to_bytes` wraps both in the same opaque `axum::Error`, so the
/// only honest way to tell them apart is to walk the source chain looking for
/// `http_body_util::LengthLimitError`. Anything else (client aborted mid-POST,
/// truncated body, connection reset) is NOT a size problem and must not be
/// reported as one.
fn body_read_error_is_length_limit(err: &axum::Error) -> bool {
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(e) = source {
        if e.downcast_ref::<http_body_util::LengthLimitError>().is_some() {
            return true;
        }
        source = e.source();
    }
    false
}

/// The `408` for a body that did not finish arriving within
/// `server.bodyReadTimeout`. `Connection: close` because the unread remainder
/// of the body is still on the wire: hyper would otherwise try to drain it
/// before the next request, which is the very wait this timeout exists to end.
fn body_read_timeout_response(
    method: &str,
    url: &str,
    headers: &axum::http::HeaderMap,
    timeout_secs: u32,
) -> axum::response::Response {
    let declared = headers
        .get(axum::http::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("unknown");
    log::warn!(
        "408 {method} {url}: request body not fully received within server.bodyReadTimeout \
         ({timeout_secs}s); declared content-length {declared}"
    );
    axum::response::Response::builder()
        .status(408)
        .header("Content-Type", "text/plain; charset=utf-8")
        .header("Connection", "close")
        .body(axum::body::Body::from(format!(
            "408 Request Timeout: the request body was not received within {timeout_secs}s \
             (server.bodyReadTimeout in cfconfig; 0 = no limit).\n"
        )))
        .unwrap()
}

/// Longest `filename=` a part may carry. Every filesystem we save to caps a
/// name at 255 bytes, and a client sending more is not a browser.
const MAX_UPLOAD_FILENAME_CHARS: usize = 255;

/// Why a multipart body was not parsed: multer's own errors (the size caps,
/// malformed framing, a transport failure), or one of the two limits multer
/// does not enforce itself.
enum MultipartRejection {
    Multer(multer::Error),
    /// More parts than `server.maxMultipartParts`.
    TooManyParts { max: u32 },
    /// A `filename=` over [`MAX_UPLOAD_FILENAME_CHARS`].
    FilenameTooLong { len: usize },
}

impl From<multer::Error> for MultipartRejection {
    fn from(e: multer::Error) -> Self {
        MultipartRejection::Multer(e)
    }
}

impl std::fmt::Display for MultipartRejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MultipartRejection::Multer(e) => write!(f, "{e}"),
            MultipartRejection::TooManyParts { max } => {
                write!(f, "more than {max} parts in the multipart body")
            }
            MultipartRejection::FilenameTooLong { len } => write!(
                f,
                "a part's filename is {len} characters long (limit {MAX_UPLOAD_FILENAME_CHARS})"
            ),
        }
    }
}

/// Parse a `multipart/form-data` body straight off the wire, writing each file
/// part to its own temp file as the bytes arrive.
///
/// Peak memory is one copy buffer plus the non-file form fields, whatever the
/// upload size — the body is never assembled. `limit` is
/// `server.maxRequestBodySize` applied to the whole stream (and to each part),
/// so an over-limit upload still fails with the same 413 it did when the body
/// was buffered, but without allocating the limit first. `max_parts` is
/// `server.maxMultipartParts` (`0` = unlimited): the size cap on its own left
/// the part count unbounded, and every part costs a form key or a temp file.
async fn stream_multipart_form(
    body: axum::body::Body,
    content_type: &str,
    limit: usize,
    max_parts: u32,
    uploads: &mut cfml_vm::upload_temp::UploadTempFiles,
) -> Result<
    (cfml_common::dynamic::ValueMap, cfml_vm::web::UploadRegistry, Vec<String>),
    MultipartRejection,
> {
    use cfml_common::dynamic::ValueMap;
    use tokio::io::AsyncWriteExt;

    let boundary = multer::parse_boundary(content_type)?;
    let constraints = if limit == usize::MAX {
        multer::Constraints::new()
    } else {
        multer::Constraints::new().size_limit(
            multer::SizeLimit::new()
                .whole_stream(limit as u64)
                .per_field(limit as u64),
        )
    };
    let mut multipart =
        multer::Multipart::with_constraints(body.into_data_stream(), boundary, constraints);

    let mut form = ValueMap::default();
    let mut registry = cfml_vm::web::UploadRegistry::new();
    // Every field name as the request spelt it, for form.fieldnames.
    let mut names = Vec::new();
    let mut parts: u32 = 0;
    while let Some(mut field) = multipart.next_field().await? {
        parts += 1;
        if max_parts != 0 && parts > max_parts {
            return Err(MultipartRejection::TooManyParts { max: max_parts });
        }
        let field_name = match field.name() {
            Some(n) => n.to_string(),
            None => continue,
        };
        if field_name.is_empty() {
            continue;
        }
        names.push(field_name.clone());
        let file_name = field.file_name().map(|f| f.to_string());
        if let Some(raw) = &file_name {
            let len = raw.chars().count();
            if len > MAX_UPLOAD_FILENAME_CHARS {
                return Err(MultipartRejection::FilenameTooLong { len });
            }
        }
        // A file input left empty is no upload: no temp file, "" in form.
        if file_name
            .as_deref()
            .is_some_and(cfml_vm::web::is_empty_file_input)
        {
            while field.chunk().await?.is_some() {}
            cfml_vm::web::insert_query_value(&mut form, field_name.to_lowercase(), String::new());
            continue;
        }
        let part_content_type = field.content_type().map(|m| m.to_string());

        match file_name {
            Some(raw_name) => {
                let client_file = cfml_vm::web::sanitize_upload_filename(&raw_name);
                let (path, server_dir, temp_path) = cfml_vm::web::next_upload_temp_path();
                // Owned by the request from here on, so a parse that fails
                // part-way still deletes what it already wrote (GH #386).
                uploads.push(path.clone());
                let mut file = match cfml_vm::web::create_upload_temp_file(&path)
                    .map(tokio::fs::File::from_std)
                {
                    Ok(f) => f,
                    Err(e) => {
                        log::error!(
                            "upload: could not create temp file {}: {e}",
                            path.display()
                        );
                        // Drain the rest of this part so the stream stays in
                        // sync, then skip the field rather than aborting the
                        // whole request.
                        while field.chunk().await?.is_some() {}
                        continue;
                    }
                };
                let mut written: i64 = 0;
                let mut saved = true;
                while let Some(chunk) = field.chunk().await? {
                    if let Err(e) = file.write_all(&chunk).await {
                        log::error!("upload: write to {} failed: {e}", path.display());
                        saved = false;
                        break;
                    }
                    written += chunk.len() as i64;
                }
                if let Err(e) = file.flush().await {
                    log::error!("upload: flush of {} failed: {e}", path.display());
                    saved = false;
                }
                drop(file);

                let info = cfml_vm::web::uploaded_file_info(
                    &client_file,
                    part_content_type,
                    server_dir,
                    temp_path.clone(),
                    written,
                    saved,
                );
                // form.<field> = temp path string(s); registry keeps metadata
                // and every part under a repeated name (GH #546, #547).
                cfml_vm::web::record_uploaded_file(
                    &mut form,
                    &mut registry,
                    field_name.to_lowercase(),
                    temp_path,
                    info,
                );
            }
            None => {
                // Plain form fields are small by construction and are the whole
                // point of the form scope, so these DO stay in memory — Lucee
                // reads them the same way (`IOUtil.toBytes` per field).
                // Repeated names (a checkbox group) merge as the urlencoded
                // path does; insert() kept only the last value.
                let text = field.text().await?;
                cfml_vm::web::insert_query_value(&mut form, field_name.to_lowercase(), text);
            }
        }
    }

    Ok((form, registry, names))
}

/// Run one request on the current (blocking) thread, then settle the upload
/// temp files it owns: deleted now, unless the request handed CFML work to
/// another thread (`cfthread`, `runAsync`, an executor task) that may still be
/// reading `tempFilePath` — those are left for the age reaper (GH #386).
///
/// Lucee deletes at request end too, but skips the deletion entirely for any
/// request that used `cfthread`, leaking those files for good.
fn with_request_uploads<R>(
    mut uploads: cfml_vm::upload_temp::UploadTempFiles,
    run: impl FnOnce() -> R,
) -> R {
    // Clear a mark an earlier request left on this pooled thread.
    let _ = cfml_vm::upload_temp::take_background_body_spawned();
    let result = run();
    if cfml_vm::upload_temp::take_background_body_spawned() {
        uploads.keep();
    }
    drop(uploads);
    result
}

/// Sweep stale upload temp files on a fixed tick (GH #386). Same shape as
/// [`spawn_session_reaper`]: a `tokio` task, the filesystem work kept off the
/// async workers, `0` disables. One sweep also runs at startup, which is what
/// clears files a previous, crashed run of the server left behind.
fn spawn_upload_reaper(cfconfig: &RustCfmlConfig) {
    let cfg = cfconfig.uploads.clone();
    if cfg.reap_interval_secs == 0 {
        log::info!("[uploads] temp-file reaper disabled (reapIntervalSecs = 0)");
        return;
    }
    let interval = std::time::Duration::from_secs(cfg.reap_interval_secs);
    let max_age = std::time::Duration::from_secs(cfg.max_age_secs);
    tokio::spawn(async move {
        loop {
            let removed = tokio::task::spawn_blocking(move || {
                cfml_vm::upload_temp::reap_stale_upload_temp_files(
                    &std::env::temp_dir(),
                    max_age,
                    std::time::SystemTime::now(),
                    &process_is_alive,
                )
            })
            .await
            .unwrap_or(0);
            if removed > 0 {
                log::info!("[uploads] reaper removed {removed} stale upload temp file(s)");
            }
            tokio::time::sleep(interval).await;
        }
    });
}

/// Is a process with this pid still running? Used only to decide whether
/// another process's upload temp files can be reaped early, so an answer of
/// "alive" when unsure is the safe one.
#[cfg(unix)]
fn process_is_alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return true;
    };
    if pid <= 0 {
        return true;
    }
    // Signal 0 checks for existence without sending anything. EPERM means the
    // process exists but belongs to someone else.
    let rc = unsafe { libc::kill(pid, 0) };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

#[cfg(not(unix))]
fn process_is_alive(_pid: u32) -> bool {
    true
}

/// Turn a streaming-multipart failure into the same 413/400 split the buffered
/// path produces.
///
/// The distinction matters as much here as it did for `to_bytes`: a client that
/// aborted mid-upload must not be told it exceeded a limit it never approached.
fn multipart_error_response(
    err: MultipartRejection,
    method: &str,
    url: &str,
    declared: &str,
    configured_limit: u64,
) -> axum::response::Response {
    let plain = |status: u16, body: String| {
        axum::response::Response::builder()
            .status(status)
            .header("Content-Type", "text/plain; charset=utf-8")
            .body(axum::body::Body::from(body))
            .unwrap()
    };
    let err = match err {
        MultipartRejection::TooManyParts { max } => {
            log::error!(
                "413 {method} {url}: multipart body exceeds server.maxMultipartParts ({max}); \
                 declared content-length {declared}"
            );
            return plain(
                413,
                format!(
                    "Too many parts in the request body. The server limit is {max} parts \
                     (server.maxMultipartParts in cfconfig; 0 = unlimited)."
                ),
            );
        }
        MultipartRejection::FilenameTooLong { len } => {
            log::error!(
                "400 {method} {url}: a multipart part carries a {len}-character filename \
                 (limit {MAX_UPLOAD_FILENAME_CHARS}); declared content-length {declared}"
            );
            return plain(
                400,
                format!(
                    "Could not read the request body: an uploaded file's name is {len} \
                     characters long; the limit is {MAX_UPLOAD_FILENAME_CHARS}."
                ),
            );
        }
        MultipartRejection::Multer(err) => err,
    };
    let over_limit = matches!(
        err,
        multer::Error::StreamSizeExceeded { .. } | multer::Error::FieldSizeExceeded { .. }
    );
    if over_limit {
        log::error!(
            "413 {method} {url}: request body exceeds server.maxRequestBodySize \
             ({configured_limit} bytes); declared content-length {declared}: {err}"
        );
        return axum::response::Response::builder()
            .status(413)
            .header("Content-Type", "text/plain; charset=utf-8")
            .body(axum::body::Body::from(format!(
                "Request body too large. The server limit is {configured_limit} bytes \
                 (server.maxRequestBodySize in cfconfig; 0 = unlimited)."
            )))
            .unwrap();
    }
    log::error!(
        "400 {method} {url}: could not read the multipart request body \
         (declared content-length {declared}, server.maxRequestBodySize {configured_limit} bytes \
         was NOT reached): {err}"
    );
    axum::response::Response::builder()
        .status(400)
        .header("Content-Type", "text/plain; charset=utf-8")
        .body(axum::body::Body::from(format!(
            "Could not read the request body: {err}"
        )))
        .unwrap()
}

async fn handle_request_inner(
    axum::extract::State(state): axum::extract::State<Arc<AppState>>,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    req: axum::extract::Request,
) -> axum::response::Response {
    let (parts, body) = req.into_parts();
    let method = parts.method.to_string();
    let remote_addr = addr.ip().to_string();
    // Error detail (message, `Detail:`, stack trace with absolute paths) goes
    // to the same viewers as the debug footer, never to every client.
    let error_detail_allowed = state.cfconfig.debugging.enabled
        && state
            .cfconfig
            .debugging
            .show_from_ips
            .iter()
            .any(|a| a.trim().eq_ignore_ascii_case(remote_addr.trim()));
    let url = parts.uri.path_and_query().map(|pq| pq.as_str()).unwrap_or("/").to_string();
    // (`--max-memory` admission and the concurrency gate have already run in
    // `handle_request`, before this is called.)

    // Extract headers as Vec<(String, String)>
    let peer_is_trusted_proxy =
        crate::mcp::auth::ip_allowed_strict(&state.cfconfig.server.trusted_proxies, addr.ip());
    let mut headers: Vec<(String, String)> = parts.headers.iter()
        .map(|(name, value)| (name.as_str().to_string(), value.to_str().unwrap_or("").to_string()))
        // `X-Original-URL` / `X-Rewrite-URL` are how a front controller learns
        // the URL a rewrite forwarded from (Preside's pathInfoProvider reads
        // the first one before anything else). Only this server may set them —
        // below, when one of its own Forward rules fired. A client-supplied
        // value used to reach the application whenever no rule matched, letting
        // any visitor choose the route the router saw.
        .filter(|(name, _)| {
            !name.eq_ignore_ascii_case("x-original-url") && !name.eq_ignore_ascii_case("x-rewrite-url")
        })
        // `X-Forwarded-Proto` is believed only from `server.trustedProxies`;
        // from any other peer a client could claim HTTPS for itself.
        .filter(|(name, _)| {
            !name.eq_ignore_ascii_case("x-forwarded-proto")
                || peer_is_trusted_proxy
        })
        .collect();

    // `server.allowedHosts`: refuse a Host this server does not serve.
    if !state.cfconfig.server.allowed_hosts.is_empty() {
        let host = headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case("host"))
            .map(|(_, v)| crate::mcp::auth::origin_host(v))
            .unwrap_or_default();
        let ok = state.cfconfig.server.allowed_hosts.iter().any(|allowed| {
            let allowed = allowed.trim().to_ascii_lowercase();
            match allowed.strip_prefix("*.") {
                Some(suffix) => host.ends_with(&format!(".{suffix}")),
                None => host == allowed,
            }
        });
        if !ok {
            return axum::response::Response::builder()
                .status(400)
                .header("Content-Type", "text/plain; charset=utf-8")
                .body(axum::body::Body::from("Bad Request: unknown host"))
                .unwrap();
        }
    }

    // Read body bytes. `server.maxRequestBodySize` from cfconfig caps the
    // allowed size (`0` = unlimited).
    let body_limit = match state.cfconfig.server.max_request_body_size {
        0 => usize::MAX,
        n => n as usize,
    };

    // A `multipart/form-data` body is parsed off the wire and its file parts
    // written straight to temp files, so it is NEVER materialised in memory.
    // Buffering it cost the full upload size in resident memory per concurrent
    // request before the template ran (and, with the old lossy `content` copy,
    // rather more than that) — a 200 MB default limit was effectively a 200 MB
    // per-request allocation permit. Lucee streams the same upload
    // (`FormImpl.initializeMultiPart` -> `FileItemIterator` -> `IOUtil.copy`).
    let multipart_ct = parts
        .headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .filter(|ct| {
            ct.trim_start()
                .to_ascii_lowercase()
                .starts_with("multipart/form-data")
        })
        .map(|ct| ct.to_string());

    let mut streamed_form: Option<(
        cfml_common::dynamic::ValueMap,
        cfml_vm::web::UploadRegistry,
        Vec<String>,
    )> = None;
    // The upload temp files this request creates. Dropping the guard deletes
    // them, so every return below — a 404, a blocked path, a static file, a
    // parse error — cleans up; the template-running branches move it onto the
    // request thread instead and keep the files if the request started
    // background work (GH #386).
    let mut uploads = cfml_vm::upload_temp::UploadTempFiles::new();
    let mut body = body;
    // `server.bodyReadTimeout`: the whole body must arrive within this many
    // seconds of the server starting to read it, on both paths below. A
    // client that declares a Content-Length and then trickles (or stops)
    // otherwise holds its blocking slot and connection forever — hyper's
    // header timeout only covers the header block. `0` = no limit.
    let body_timeout = match state.cfconfig.server.body_read_timeout {
        0 => None,
        secs => Some(std::time::Duration::from_secs(u64::from(secs))),
    };
    if let Some(ct) = multipart_ct {
        let read = stream_multipart_form(
            body,
            &ct,
            body_limit,
            state.cfconfig.server.max_multipart_parts,
            &mut uploads,
        );
        let read = match body_timeout {
            Some(limit) => match tokio::time::timeout(limit, read).await {
                Ok(r) => r,
                Err(_) => {
                    return body_read_timeout_response(
                        &method,
                        &url,
                        &parts.headers,
                        state.cfconfig.server.body_read_timeout,
                    )
                }
            },
            None => read.await,
        };
        match read {
            Ok(parsed) => {
                streamed_form = Some(parsed);
                body = axum::body::Body::empty();
            }
            Err(e) => {
                let declared = parts
                    .headers
                    .get(axum::http::header::CONTENT_LENGTH)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("unknown")
                    .to_string();
                return multipart_error_response(
                    e,
                    &method,
                    &url,
                    &declared,
                    state.cfconfig.server.max_request_body_size,
                );
            }
        }
    }
    // An over-limit body MUST fail loudly with 413. This previously used
    // `.unwrap_or_default()`, which silently substituted an EMPTY body: the
    // request then ran with no form scope at all (not just a missing file), so
    // a too-large upload surfaced as a baffling downstream "variable is
    // undefined". Preside's asset upload hit exactly that.
    //
    // `to_bytes` fails for two unrelated reasons and they MUST NOT be conflated:
    // an actual `LengthLimitError`, or a transport error (client aborted, body
    // truncated, connection reset). Reporting the latter as 413 sends the
    // uploader chasing a size limit it never came close to — we shipped exactly
    // that, logging "exceeds maxRequestBodySize (209715200 bytes)" for a request
    // whose declared content-length was 23282.
    let read = axum::body::to_bytes(body, body_limit);
    let read = match body_timeout {
        Some(limit) => match tokio::time::timeout(limit, read).await {
            Ok(r) => r,
            Err(_) => {
                return body_read_timeout_response(
                    &method,
                    &url,
                    &parts.headers,
                    state.cfconfig.server.body_read_timeout,
                )
            }
        },
        None => read.await,
    };
    let body_bytes = match read {
        Ok(bytes) => bytes,
        Err(e) => {
            let declared = parts
                .headers
                .get(axum::http::header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("unknown");
            if body_read_error_is_length_limit(&e) {
                // Note the limit can trip before the whole body is read, so the
                // declared content-length is logged for context rather than a
                // byte count we measured.
                log::error!(
                    "413 {method} {url}: request body exceeds server.maxRequestBodySize ({} bytes); \
                     declared content-length {declared}: {e}",
                    state.cfconfig.server.max_request_body_size
                );
                return axum::response::Response::builder()
                    .status(413)
                    .header("Content-Type", "text/plain; charset=utf-8")
                    .body(axum::body::Body::from(format!(
                        "Request body too large. The server limit is {} bytes \
                         (server.maxRequestBodySize in cfconfig; 0 = unlimited).",
                        state.cfconfig.server.max_request_body_size
                    )))
                    .unwrap();
            }
            log::error!(
                "400 {method} {url}: could not read the request body \
                 (declared content-length {declared}, server.maxRequestBodySize {} bytes \
                 was NOT reached): {e}",
                state.cfconfig.server.max_request_body_size
            );
            return axum::response::Response::builder()
                .status(400)
                .header("Content-Type", "text/plain; charset=utf-8")
                .body(axum::body::Body::from(format!(
                    "Could not read the request body: {e}"
                )))
                .unwrap();
        }
    };

    let debug = state.debug;

    log::debug!("{} {}", method, url);

    // Split URL into path and query string
    let (raw_path, original_qs) = match url.find('?') {
        Some(pos) => (&url[..pos], &url[pos + 1..]),
        None => (url.as_str(), ""),
    };

    // Block direct access to config and meta files. 404 (not 403) so the
    // existence of the file is not confirmed to a probing client. Always
    // applies regardless of any rewrite rules.
    if is_blocked_path(raw_path, &state.cfconfig) {
        log::debug!("  -> 404 (blocked path)");
        return axum::response::Response::builder()
            .status(404)
            .header("Content-Type", "text/plain; charset=utf-8")
            .body(axum::body::Body::from("Not found"))
            .unwrap();
    }

    // Apply URL rewrite rules before file resolution
    let mut path = raw_path.to_string();
    let mut query_string = original_qs.to_string();
    // When a Forward rewrite maps the request onto a front controller (e.g.
    // Preside/ColdBox `/admin/` → `/index.cfm`), the original URI must still be
    // discoverable by the app's SES router. On Lucee behind Tuckey that arrives
    // via the servlet forward attributes / `X-Original-URL`; RustCFML has no
    // servlet layer, so we surface the original URI as an `X-Original-URL`
    // request header (Preside's `pathInfoProvider` reads it first). Without this
    // the forwarded path is lost — `cgi.path_info` becomes "/" — and every deep
    // URL (the whole admin) mis-routes to the site homepage.
    let mut forward_original_uri: Option<String> = None;
    // `<set type="status">` from a matching rule.
    let mut rewrite_status: Option<u16> = None;
    if !state.rewrite_rules.is_empty() {
        let mut header_map = HashMap::new();
        for (name, value) in &headers {
            header_map.insert(name.clone(), value.clone());
        }

        if let Some(result) = rewrite::apply_rewrite_rules(&state.rewrite_rules, &path, &method, state.port, &header_map, original_qs, &remote_addr) {
            rewrite_status = result.status;
            match result.rewrite_type {
                rewrite::RewriteType::PermanentRedirect => {
                    log::debug!("  -> 301 redirect to {}", result.new_path);
                    return finish_response(
                        axum::response::Response::builder()
                            .status(301)
                            .header("Location", &result.new_path),
                        axum::body::Body::empty(),
                    );
                }
                rewrite::RewriteType::Redirect => {
                    log::debug!("  -> 302 redirect to {}", result.new_path);
                    return finish_response(
                        axum::response::Response::builder()
                            .status(302)
                            .header("Location", &result.new_path),
                        axum::body::Body::empty(),
                    );
                }
                rewrite::RewriteType::Forward => {
                    if result.new_path != path {
                        log::debug!("  -> rewrite to {}", result.new_path);
                    }
                    // Split rewritten path from its query string
                    if let Some(qpos) = result.new_path.find('?') {
                        let rewritten_qs = &result.new_path[qpos + 1..];
                        // Merge: rewritten QS params, then original QS params
                        if !rewritten_qs.is_empty() && !query_string.is_empty() {
                            query_string = format!("{}&{}", rewritten_qs, query_string);
                        } else if !rewritten_qs.is_empty() {
                            query_string = rewritten_qs.to_string();
                        }
                        path = result.new_path[..qpos].to_string();
                    } else {
                        path = result.new_path;
                    }
                    // A forward that changed the executed path onto a front
                    // controller: remember the original request URI (path +
                    // original query string) so the app's SES router can recover
                    // it. Only when the path actually changed — a no-op forward
                    // (path unchanged) leaves normal path_info handling intact.
                    if path != raw_path {
                        forward_original_uri = Some(if original_qs.is_empty() {
                            raw_path.to_string()
                        } else {
                            format!("{}?{}", raw_path, original_qs)
                        });
                    }
                }
            }
        }
    }

    // The engine's own admin endpoints are answered on the ORIGINAL path, but
    // only after `security.blockedPaths` (above) and the rewrite rules have had
    // their say, so an app can keep them internal like any other path: a
    // blocked path 404s, a redirect has already been sent, and a rule that sets
    // an error status (e.g. 404 when `X-Forwarded-For` is present) refuses
    // them. A plain forward does not — Preside/Wheels catch-all rules forward
    // every request to /index.cfm and must not hide the metrics. (GH #456:
    // these used to be answered before any of that ran.)
    let is_admin_endpoint = raw_path == "/__rustcfml/profiler" || {
        #[cfg(all(feature = "obs-otel", not(target_arch = "wasm32")))]
        {
            otel::metrics_path() == Some(raw_path)
        }
        #[cfg(not(all(feature = "obs-otel", not(target_arch = "wasm32"))))]
        {
            false
        }
    };
    if is_admin_endpoint {
        let allowed_ips = &state.cfconfig.server.admin_allowed_ips;
        let peer_ok = addr.ip();
        let proxied = !allowed_ips.is_empty()
            && headers.iter().any(|(n, _)| {
                matches!(
                    n.to_ascii_lowercase().as_str(),
                    "x-forwarded-for" | "forwarded" | "x-real-ip" | "x-forwarded-host"
                )
            });
        if proxied || !crate::mcp::auth::ip_allowed(allowed_ips, peer_ok) {
            log::debug!("  -> 404 (admin endpoint: client not in server.adminAllowedIPs)");
            return finish_response(
                axum::response::Response::builder()
                    .status(404)
                    .header("Content-Type", "text/plain; charset=utf-8"),
                axum::body::Body::from("Not found"),
            );
        }
        if let Some(code) = rewrite_status.filter(|c| *c >= 400) {
            log::debug!("  -> {} (admin endpoint refused by a rewrite rule)", code);
            return finish_response(
                axum::response::Response::builder()
                    .status(code)
                    .header("Content-Type", "text/plain; charset=utf-8"),
                axum::body::Body::from("Not found"),
            );
        }
        // Sampling-profiler admin endpoint (Phase 2): recent profiled requests
        // as JSON, only while the profiler is armed.
        if raw_path == "/__rustcfml/profiler" {
            if let Some(resp) = profiler_endpoint(&state) {
                return resp;
            }
        }
        // OpenTelemetry RED metrics scrape endpoint (Phase 3), Prometheus text
        // exposition, only while metrics are on.
        #[cfg(all(feature = "obs-otel", not(target_arch = "wasm32")))]
        if otel::metrics_path() == Some(raw_path) {
            if let Some(text) = otel::render_metrics() {
                use axum::response::IntoResponse;
                return (
                    [(axum::http::header::CONTENT_TYPE, "text/plain; version=0.0.4")],
                    text,
                )
                    .into_response();
            }
        }
    }
    if let Some(code) = rewrite_status {
        let _ = REWRITE_STATUS.try_with(|c| c.set(Some(code)));
    }

    // Surface the pre-rewrite URI as `X-Original-URL` (see note above). Any
    // client-supplied value was already dropped when the headers were read.
    if let Some(ref original_uri) = forward_original_uri {
        headers.push(("X-Original-URL".to_string(), original_uri.clone()));
    }

    // Resolve file path from URL (memoized in production mode)
    let welcome_files = &state.cfconfig.server.welcome_files;
    let cfml_exts = &state.cfml_extensions;
    let resolved = if state.server_state.production_mode {
        let cached = state.resolved_file_cache.read().unwrap().get(&path).cloned();
        match cached {
            Some(hit) => hit,
            None => {
                let r = resolve_file(&state.doc_root, &path, state.vfs.as_ref(), welcome_files, cfml_exts);
                // The key is the client's path, so caching every distinct one
                // let `GET /x1`, `/x2`, ... grow the map until memory shedding
                // refused all traffic. Misses are not cached at all; hits are
                // still unbounded (`/index.cfm/<anything>` is a path-info hit,
                // `//` and `/./` variants resolve too), so the map is capped and
                // starts over when full, letting the hot paths back in.
                if r.is_some() {
                    let mut cache = state.resolved_file_cache.write().unwrap();
                    if cache.len() >= RESOLVED_FILE_CACHE_CAP {
                        cache.clear();
                    }
                    cache.insert(path.clone(), r.clone());
                }
                r
            }
        }
    } else {
        resolve_file(&state.doc_root, &path, state.vfs.as_ref(), welcome_files, cfml_exts)
    };

    // Front-controller fallback: an unresolved URL is routed to a configured
    // template (instead of 404), with the original path exposed in the URL
    // scope and the original query string preserved.
    let fallback = &state.cfconfig.server.fallback;
    let resolved = if resolved.is_none() && !fallback.template.is_empty() {
        // The fallback target is a fixed config value — resolve it once per
        // process in production instead of per unresolved URL.
        let fallback_resolved = if state.server_state.production_mode {
            let cached = state.fallback_resolved_cache.read().unwrap().clone();
            match cached {
                Some(hit) => hit,
                None => {
                    let r = resolve_file(
                        &state.doc_root,
                        &fallback.template,
                        state.vfs.as_ref(),
                        welcome_files,
                        cfml_exts,
                    );
                    *state.fallback_resolved_cache.write().unwrap() = Some(r.clone());
                    r
                }
            }
        } else {
            resolve_file(
                &state.doc_root,
                &fallback.template,
                state.vfs.as_ref(),
                welcome_files,
                cfml_exts,
            )
        };
        match fallback_resolved {
            Some(rf) => {
                // Inject the original path as url.<routeParam>, ahead of the
                // original params (the template reads it via the URL scope).
                let route_param = if fallback.route_param.is_empty() {
                    "route"
                } else {
                    fallback.route_param.as_str()
                };
                let route_pair = format!("{}={}", route_param, query_encode(&path));
                query_string = if query_string.is_empty() {
                    route_pair
                } else {
                    format!("{}&{}", route_pair, query_string)
                };
                log::debug!("  -> front-controller fallback to {}", fallback.template);
                Some(rf)
            }
            None => None,
        }
    } else {
        resolved
    };

    // CFML extensions to dispatch through the interpreter. `.cfc` files are
    // never served as static even if absent from cfml_extensions — that would
    // expose source. Likewise `.cfm` stays in the default list.
    let is_cfml_file = |p: &Path| {
        p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| cfml_exts.iter().any(|ext| ext.eq_ignore_ascii_case(e)))
    };

    match resolved {
        Some(ref rf) if is_cfml_file(&rf.file_path) => {
            // Execute .cfm file — in non-debug serve mode the bytecode cache reads the
            // file itself, so we pass an empty source and skip the redundant read.
            let source = if debug {
                match fs::read_to_string(&rf.file_path) {
                    Ok(s) => s,
                    Err(e) => {
                        return axum::response::Response::builder()
                            .status(500)
                            .header("Content-Type", "text/html; charset=utf-8")
                            .body(axum::body::Body::from(format!(
                                "<html><body><h1>500 Internal Server Error</h1><p>Error reading file: {}</p></body></html>",
                                html_escape(&e.to_string())
                            )))
                            .unwrap();
                    }
                }
            } else {
                String::new()
            };

            // Build web scopes using resolved script_name and path_info
            let (extra_globals, http_request_data, upload_registry) = build_web_scopes(
                &method, &headers, &mut streamed_form, &body_bytes, &rf.script_name, &rf.path_info, &query_string, state.port, &remote_addr,
            );

            let file_path = rf.file_path.to_string_lossy().to_string();
            let server_state = state.server_state.clone();
            let vfs = state.vfs.clone();
            let sandbox = state.sandbox;

            // Extract the session ID from the incoming CFID cookie, if any.
            // Under the lazy-session default we do NOT pre-mint an id here:
            // the VM mints one only when code actually writes to session, so a
            // read-only/never-touched request hands out no cookie.
            let existing_sid: Option<String> = {
                let cookie_header = headers.iter()
                    .find(|(n, _)| n.to_lowercase() == "cookie")
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default();
                cookie_header.split(';')
                    .find_map(|c| {
                        let c = c.trim();
                        if c.starts_with("CFID=") {
                            Some(c[5..].to_string())
                        } else {
                            None
                        }
                    })
                    // Client input: anything that is not an id we could have
                    // minted is treated as no cookie at all.
                    .filter(|id| cfml_vm::session_store::is_valid_session_id(id))
            };
            let session_id_clone = existing_sid.clone();

            // The server is HTTP-only and meant to sit behind a TLS-terminating
            // proxy, so a request is "secure" iff the proxy told us so via
            // `X-Forwarded-Proto: https`. Drives the auto-`Secure` cookie default.
            let conn_is_secure = headers.iter().any(|(n, v)| {
                n.eq_ignore_ascii_case("x-forwarded-proto") && v.eq_ignore_ascii_case("https")
            });

            // A <cfflush> anywhere in the page turns this into a streaming
            // response. Until the first flush arrives nothing is committed, so
            // a page that never flushes takes exactly the buffered path it
            // always did — the channel simply closes unused.
            let (flush_tx, mut flush_rx) = tokio::sync::mpsc::channel::<FlushEvent>(8);
            let sink: Box<dyn cfml_vm::flush::FlushSink> =
                Box::new(ChannelFlushSink { tx: flush_tx });

            let handle = tokio::task::spawn_blocking(move || {
                with_request_uploads(uploads, || {
                    compile_and_run_with_session(
                        &source,
                        debug,
                        Some(file_path),
                        extra_globals,
                        Some(&server_state),
                        Some(http_request_data),
                        upload_registry,
                        session_id_clone,
                        vfs,
                        sandbox,
                        Some(sink),
                    )
                })
            });

            // The request thread owns the only sender, so `None` here means it
            // finished without ever flushing.
            match flush_rx.recv().await {
                None => match handle.await {
                    Ok(Ok(response)) => build_success_response(response, existing_sid.as_ref(), conn_is_secure),
                    Ok(Err(e)) => render_error_response_off_worker(&state, e, error_detail_allowed).await,
                    Err(join_err) => request_task_failed_response(&path, join_err),
                },
                Some(FlushEvent::Commit(commit, first_chunk)) => build_streaming_response(
                    *commit,
                    first_chunk,
                    flush_rx,
                    handle,
                    existing_sid.as_ref(),
                    conn_is_secure,
                ),
                // The VM always sends the commit snapshot on the first flush.
                Some(FlushEvent::Chunk(chunk)) => {
                    debug_assert!(false, "first flush event must carry the commit snapshot");
                    build_streaming_response(
                        cfml_vm::flush::FlushCommit::default(),
                        chunk,
                        flush_rx,
                        handle,
                        existing_sid.as_ref(),
                        conn_is_secure,
                    )
                }
            }
        }
        Some(ref rf) => {
            // Serve static file (via VFS for embedded support), with
            // conditional-GET support: validators derive from the file mtime,
            // so a repeat visitor's revalidation is answered 304 from a stat
            // instead of re-reading and re-sending the whole body.
            let path_str = rf.file_path.to_string_lossy();
            let mtime = state.vfs.modified(&path_str).ok();
            let etag = mtime
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| format!("\"{:x}-{:x}\"", d.as_secs(), d.subsec_nanos()));
            let req_header = |name: &str| {
                headers
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v.as_str())
            };
            // If-None-Match wins over If-Modified-Since (RFC 9110 §13.1.3).
            let not_modified = if let (Some(etag), Some(inm)) =
                (etag.as_deref(), req_header("if-none-match"))
            {
                inm.split(',')
                    .any(|c| c.trim().trim_start_matches("W/") == etag || c.trim() == "*")
            } else if let (Some(mtime), Some(ims)) =
                (mtime, req_header("if-modified-since"))
            {
                // IMS carries second precision; truncate the mtime to seconds
                // so an unchanged file with sub-second mtime still matches.
                httpdate::parse_http_date(ims).is_ok_and(|since| {
                    let secs = |t: std::time::SystemTime| {
                        t.duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0)
                    };
                    secs(mtime) <= secs(since)
                })
            } else {
                false
            };
            let with_validators = |mut b: axum::http::response::Builder| {
                // The type is decided by the extension; a browser must not
                // sniff an uploaded `.txt`/`.jpg` into HTML and run it.
                b = b.header("X-Content-Type-Options", "nosniff");
                if let Some(t) = mtime {
                    b = b.header("Last-Modified", httpdate::fmt_http_date(t));
                }
                if let Some(ref e) = etag {
                    b = b.header("ETag", e.as_str());
                }
                b
            };
            if not_modified {
                return finish_response(
                    with_validators(axum::response::Response::builder().status(304)),
                    axum::body::Body::empty(),
                );
            }
            match state.vfs.read(&path_str) {
                Ok(data) => {
                    let ct = content_type_for(&rf.file_path);
                    finish_response(
                        with_validators(
                            axum::response::Response::builder()
                                .status(200)
                                .header("Content-Type", ct),
                        ),
                        axum::body::Body::from(data),
                    )
                }
                Err(_) => {
                    axum::response::Response::builder()
                        .status(500)
                        .header("Content-Type", "text/html; charset=utf-8")
                        .body(axum::body::Body::from(
                            "<html><body><h1>500 Internal Server Error</h1><p>Error reading file</p></body></html>"
                        ))
                        .unwrap()
                }
            }
        }
        None => {
            // A missing template that maps to the CFML engine (.cfm/.cfc) gets a
            // chance to be handled by Application.cfc onMissingTemplate before the
            // default 404. Non-CFML 404s (images, .html, directory requests) bypass
            // the engine entirely — they never reach a handler in ColdFusion/Lucee.
            if is_cfml_file(Path::new(&path)) {
                let relative = path.trim_start_matches('/');
                let would_be_path = state.doc_root.join(relative).to_string_lossy().to_string();
                // target_page is web-root-relative, as ColdFusion passes it.
                let target_page = if path.starts_with('/') { path.clone() } else { format!("/{}", path) };

                let (extra_globals, http_request_data, upload_registry) = build_web_scopes(
                    &method, &headers, &mut streamed_form, &body_bytes, &target_page, "", &query_string, state.port, &remote_addr,
                );

                let existing_sid: Option<String> = {
                    let cookie_header = headers.iter()
                        .find(|(n, _)| n.to_lowercase() == "cookie")
                        .map(|(_, v)| v.clone())
                        .unwrap_or_default();
                    cookie_header.split(';').find_map(|c| {
                        let c = c.trim();
                        c.strip_prefix("CFID=").map(|v| v.to_string())
                    })
                };
                let conn_is_secure = headers.iter().any(|(n, v)| {
                    n.eq_ignore_ascii_case("x-forwarded-proto") && v.eq_ignore_ascii_case("https")
                });

                let server_state = state.server_state.clone();
                let vfs = state.vfs.clone();
                let sandbox = state.sandbox;
                let session_id_clone = existing_sid.clone();
                let result = tokio::task::spawn_blocking(move || {
                    with_request_uploads(uploads, || {
                        run_missing_template(
                            would_be_path,
                            target_page,
                            extra_globals,
                            Some(&server_state),
                            Some(http_request_data),
                            upload_registry,
                            session_id_clone,
                            vfs,
                            sandbox,
                        )
                    })
                }).await;
                let result = match result {
                    Ok(r) => r,
                    Err(join_err) => return request_task_failed_response(&path, join_err),
                };

                match result {
                    Ok(response) if response.missing_template_handled => {
                        return build_success_response(response, existing_sid.as_ref(), conn_is_secure);
                    }
                    // Unhandled (no handler, or it returned false) → default 404.
                    Ok(_) => {}
                    // A throw inside onMissingTemplate (with no onError) surfaces as
                    // a normal 500 error page, like any other uncaught CFML error.
                    Err(e) => {
                        return render_error_response_off_worker(&state, e, error_detail_allowed).await;
                    }
                }
            }

            axum::response::Response::builder()
                .status(404)
                .header("Content-Type", "text/html; charset=utf-8")
                .body(axum::body::Body::from(format!(
                    "<html><body><h1>404 Not Found</h1><p>The requested URL {} was not found.</p></body></html>",
                    html_escape(&path)
                )))
                .unwrap()
        }
    }
}

/// Entries kept in the production-mode URL-path → file cache before it is
/// cleared and repopulated. A site has far fewer distinct live URLs than this.
const RESOLVED_FILE_CACHE_CAP: usize = 10_000;

/// The request's blocking task panicked (or was cancelled) instead of
/// returning. Unwrapping the `JoinError` panicked the async handler, which
/// tokio swallowed: the client saw a reset with no status line and nothing
/// was logged against the request. Log it and answer a plain 500.
fn request_task_failed_response(
    path: &str,
    join_err: tokio::task::JoinError,
) -> axum::response::Response {
    let reason = match join_err.try_into_panic() {
        Ok(payload) => payload
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".to_string()),
        Err(e) => e.to_string(),
    };
    eprintln!("Request failed [{path}]: {reason}");
    axum::response::Response::builder()
        .status(500)
        .header("Content-Type", "text/html; charset=utf-8")
        .body(axum::body::Body::from(
            "<html><body><h1>500 Internal Server Error</h1></body></html>",
        ))
        .unwrap_or_default()
}

/// One `<cfflush>` crossing from the request's blocking thread to the async
/// response task. The first event always carries the [`FlushCommit`] snapshot,
/// because the status line and headers must precede the first body byte.
enum FlushEvent {
    Commit(Box<cfml_vm::flush::FlushCommit>, String),
    Chunk(String),
}

/// [`FlushSink`](cfml_vm::flush::FlushSink) that hands flushed output to the
/// async side over a bounded channel.
///
/// Bounded on purpose: it applies backpressure, so a page that flushes in a
/// tight loop is paced by how fast the client reads instead of building an
/// unbounded queue in memory. `blocking_send` is the correct call here — the
/// request runs inside `spawn_blocking`, never on a runtime worker.
struct ChannelFlushSink {
    tx: tokio::sync::mpsc::Sender<FlushEvent>,
}

impl cfml_vm::flush::FlushSink for ChannelFlushSink {
    fn flush(&mut self, commit: Option<cfml_vm::flush::FlushCommit>, chunk: String) -> bool {
        let event = match commit {
            Some(c) => FlushEvent::Commit(Box::new(c), chunk),
            None => FlushEvent::Chunk(chunk),
        };
        // Err means the receiver is gone: the client disconnected, so tell the
        // VM to stop flushing.
        self.tx.blocking_send(event).is_ok()
    }
}

/// Build a chunked, streaming response for a request that called `<cfflush>`.
///
/// The status and headers come from `commit` — the snapshot taken at the moment
/// of the first flush — because by definition they can no longer be revised.
/// Everything the page produces afterwards, including the trailing flush that
/// `compile_and_run` performs at the end, arrives on `rx` and is forwarded as
/// it comes. No `Content-Length` is set, so hyper frames the body with chunked
/// transfer-encoding.
fn build_streaming_response(
    commit: cfml_vm::flush::FlushCommit,
    first_chunk: String,
    mut rx: tokio::sync::mpsc::Receiver<FlushEvent>,
    handle: tokio::task::JoinHandle<Result<CfmlResponse, CfmlRunError>>,
    existing_sid: Option<&String>,
    conn_is_secure: bool,
) -> axum::response::Response<axum::body::Body> {
    let (content_type, emit_headers) = cfml_vm::web::resolve_response_headers(
        commit.content_type.as_deref(),
        &commit.headers,
    );

    let status_code = commit.status.as_ref().map(|(c, _)| *c).unwrap_or(200);
    let mut builder = axum::response::Response::builder()
        .status(status_code)
        .header("Content-Type", content_type.as_str());
    for (name, value) in &emit_headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    if let Some(ref sid) = commit.session_id {
        if commit.session_record_created || Some(sid) != existing_sid {
            builder = builder.header(
                "Set-Cookie",
                commit.session_cookie_policy.render("CFID", sid, conn_is_secure),
            );
        }
    }

    // Forward the remaining chunks, then — once the blocking task has finished —
    // append the message of an error raised AFTER the commit. There is no way to
    // turn that into a 500 at this point: the 200 and its headers are already on
    // the wire, so the truthful thing is to let the partial page carry the error
    // rather than to end the stream as if the page had completed. (This is what
    // Lucee does too: an exception after flush is written into the response.)
    let (out_tx, out_rx) = tokio::sync::mpsc::channel::<bytes::Bytes>(8);
    tokio::spawn(async move {
        if !first_chunk.is_empty() && out_tx.send(bytes::Bytes::from(first_chunk)).await.is_err() {
            return;
        }
        while let Some(event) = rx.recv().await {
            let chunk = match event {
                // Only the first event commits, and the caller consumed it.
                FlushEvent::Commit(_, c) => c,
                FlushEvent::Chunk(c) => c,
            };
            if chunk.is_empty() {
                continue;
            }
            if out_tx.send(bytes::Bytes::from(chunk)).await.is_err() {
                return;
            }
        }
        // `rx` closed ⇒ the request thread dropped its sender ⇒ it is done.
        match handle.await {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => {
                let _ = out_tx
                    .send(bytes::Bytes::from(format!(
                        "\n<!-- error after cfflush -->\n<pre>{}</pre>\n",
                        html_escape(&e.message)
                    )))
                    .await;
            }
            Err(join_err) => {
                let _ = out_tx
                    .send(bytes::Bytes::from(format!(
                        "\n<!-- request failed after cfflush: {} -->\n",
                        html_escape(&join_err.to_string())
                    )))
                    .await;
            }
        }
    });

    let stream = futures_util::stream::unfold(out_rx, |mut rx| async move {
        rx.recv()
            .await
            .map(|chunk| (Ok::<bytes::Bytes, std::io::Error>(chunk), rx))
    });

    finish_response(builder, axum::body::Body::from_stream(stream))
}

/// Turn a response builder into a response WITHOUT unwrapping. The builder
/// carries the first error it met — a status outside 100..=999, a header name
/// that is not a token, a value with a CR/LF — and every one of those can come
/// from CFML (`cfheader`, `cfcookie`, `cflocation`, `cfcontent`). The VM now
/// validates those at the tag, but the server must never panic on a value it
/// did not build itself: a panic here killed the worker thread for that
/// request, so any remaining path (or a future one) degrades to a 500.
fn finish_response(
    builder: axum::http::response::Builder,
    body: axum::body::Body,
) -> axum::response::Response<axum::body::Body> {
    match builder.body(body) {
        Ok(resp) => resp,
        Err(e) => {
            log::error!("could not build HTTP response: {}", e);
            axum::response::Response::builder()
                .status(axum::http::StatusCode::INTERNAL_SERVER_ERROR)
                .header("Content-Type", "text/plain; charset=utf-8")
                .body(axum::body::Body::from(format!(
                    "500 Internal Server Error: invalid response header or status ({})",
                    e
                )))
                .unwrap_or_default()
        }
    }
}

/// Build the HTTP response for a successful CFML execution: honour a
/// `cflocation` redirect, resolve singleton headers + content-type, pick the
/// `cfheader` status (default 200), emit the body, and attach the session
/// `CFID` cookie when one was minted or rotated this request. Shared by the
/// normal target-page path and the onMissingTemplate path.
fn build_success_response(
    response: CfmlResponse,
    existing_sid: Option<&String>,
    conn_is_secure: bool,
) -> axum::response::Response<axum::body::Body> {
    // Check for redirect
    if let Some(ref redirect_url) = response.redirect_url {
        let status_code = response.response_status
            .as_ref()
            .map(|(c, _)| *c)
            .unwrap_or(302);
        let mut builder = axum::response::Response::builder()
            .status(status_code)
            .header("Location", redirect_url.as_str());
        for (name, value) in &response.response_headers {
            if name.to_lowercase() != "location" {
                builder = builder.header(name.as_str(), value.as_str());
            }
        }
        // Carry the session cookie through a redirect too, so a
        // write-then-cflocation (the POST/redirect/GET pattern)
        // hands the new CFID to the browser.
        if let Some(ref sid) = response.session_id {
            if response.session_record_created || Some(sid) != existing_sid {
                builder = builder.header(
                    "Set-Cookie",
                    response.session_cookie_policy.render("CFID", sid, conn_is_secure),
                );
            }
        }
        return finish_response(builder, axum::body::Body::empty());
    }

    // Resolve the singleton Content-Type and de-duplicate other
    // singleton headers so a cfheader(name="Content-Type") (or
    // Content-Length/Location) replaces rather than appends to
    // the engine default (issue #148).
    let (content_type, emit_headers) = cfml_vm::web::resolve_response_headers(
        response.response_content_type.as_deref(),
        &response.response_headers,
    );

    // Determine body. A binary cfcontent payload (CfmlValue::Binary) must be
    // emitted as raw bytes; routing it through as_string() would substitute the
    // diagnostic placeholder text and corrupt the response.
    let body = if let Some(ref body_override) = response.response_body {
        match body_override {
            CfmlValue::Binary(bytes) => axum::body::Body::from(bytes.to_vec()),
            other => axum::body::Body::from(lossy_body(other.as_string())),
        }
    } else {
        axum::body::Body::from(lossy_body(response.output))
    };

    // Determine status code
    let status_code = response.response_status
        .as_ref()
        .map(|(c, _)| *c)
        .unwrap_or(200);

    let mut builder = axum::response::Response::builder()
        .status(status_code)
        .header("Content-Type", content_type.as_str());

    for (name, value) in &emit_headers {
        builder = builder.header(name.as_str(), value.as_str());
    }

    // Set session cookie only when a record was minted this
    // request (lazy default: a read-only request writes nothing
    // and gets no cookie) or the id changed (sessionRotate).
    if let Some(ref sid) = response.session_id {
        if response.session_record_created || Some(sid) != existing_sid {
            builder = builder.header(
                "Set-Cookie",
                response.session_cookie_policy.render("CFID", sid, conn_is_secure),
            );
        }
    }

    finish_response(builder, body)
}

use cfml_vm::web::{ResolvedFile, resolve_file};

/// Build CGI, URL, and Form scopes from extracted HTTP request data.
///
/// Thin shim over `cfml_vm::web::build_web_scopes` retained for callsite
/// stability inside the CLI serve handler.
fn build_web_scopes(
    method: &str,
    headers: &[(String, String)],
    streamed_form: &mut Option<(ValueMap, cfml_vm::web::UploadRegistry, Vec<String>)>,
    body_bytes: &[u8],
    script_name: &str,
    path_info: &str,
    query_string: &str,
    port: u16,
    remote_addr: &str,
) -> (ValueMap, CfmlValue, cfml_vm::web::UploadRegistry) {
    // A streamed multipart upload has no body left to pass — its file parts are
    // already on disk and `streamed_form` is what the parse produced. Taking it
    // here (rather than at the callsites) keeps the two serve-handler branches,
    // only one of which ever runs, from having to move the same value.
    let body = match streamed_form.take() {
        Some((form, uploads, names)) => {
            cfml_vm::web::RequestBody::StreamedForm { form, uploads, names }
        }
        None => cfml_vm::web::RequestBody::Buffered(body_bytes),
    };
    cfml_vm::web::build_web_scopes(
        method, headers, body, script_name, path_info, query_string, port, remote_addr,
    )
}


fn content_type_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "application/javascript; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Percent-encode a value for safe placement in a query-string pair. Encodes
/// the characters that would otherwise be reinterpreted by the query parser
/// (`&`, `=`, `+`, `%`, space) while leaving path-friendly chars like `/` and
/// `.` intact, so it round-trips through `parse_query_string`'s `url_decode`.
fn query_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'&' | b'=' | b'+' | b'%' | b' ' | b'#' | b'?' => {
                out.push_str(&format!("%{:02X}", b));
            }
            // Non-ASCII and control bytes: percent-encode each byte so the
            // value survives the decoder and stays valid UTF-8.
            _ if b < 0x20 || b >= 0x7F => out.push_str(&format!("%{:02X}", b)),
            _ => out.push(b as char),
        }
    }
    out
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Render the response body for an unhandled CFML execution error, honoring
/// the `debugging.*` section of cfconfig:
///   * `enabled`        — when false, the underlying error message is hidden
///                        from the client; full detail still hits the server log.
///   * `errorStatusCode` — when false, response status is 200 (handy when
///                        a front-end takes over error rendering).
///   * `errorTemplate`   — when set, the file is rendered as a fresh CFML
///                        request with the error available as request._error.
///                        Render failure falls back to the inline page.
/// `render_error_response` from an async handler. With
/// `debugging.errorTemplate` set the render compiles and runs CFML, so it goes
/// to the blocking pool like the page itself: run inline, a burst of 500s
/// pinned the runtime's worker threads.
async fn render_error_response_off_worker(
    state: &Arc<AppState>,
    e: CfmlRunError,
    show_detail: bool,
) -> axum::response::Response {
    if state.cfconfig.debugging.error_template.is_empty() {
        return render_error_response(state, &e, show_detail);
    }
    let st = state.clone();
    tokio::task::spawn_blocking(move || render_error_response(&st, &e, show_detail))
        .await
        .unwrap_or_else(|join_err| request_task_failed_response("errorTemplate", join_err))
}

/// `show_detail`: the client may see the error message and stack trace —
/// `debugging.enabled` AND its address is in `debugging.showFromIPs`, the same
/// viewer test as the debug footer. Everyone else gets the generic page.
fn render_error_response(
    state: &Arc<AppState>,
    e: &CfmlRunError,
    show_detail: bool,
) -> axum::response::Response {
    let dbg = &state.cfconfig.debugging;
    let status: u16 = if dbg.error_status_code { 500 } else { 200 };

    // Always log full detail server-side regardless of the public surface.
    log::error!("CFML error: {}", e.message);

    // errorTemplate path: best effort. If the template isn't readable or
    // execution itself errors, fall through to the inline render.
    if !dbg.error_template.is_empty() {
        let template_path = if std::path::Path::new(&dbg.error_template).is_absolute() {
            PathBuf::from(&dbg.error_template)
        } else {
            state.doc_root.join(&dbg.error_template)
        };
        if let Ok(source) = fs::read_to_string(&template_path) {
            let mut extra = ValueMap::default();
            let mut err_struct = ValueMap::default();
            err_struct.insert("message".to_string(), CfmlValue::string(e.message.clone()));
            err_struct.insert("output".to_string(), CfmlValue::string(e.output.clone()));
            let mut req = ValueMap::default();
            req.insert("_error".to_string(), CfmlValue::strukt(err_struct));
            extra.insert("request".to_string(), CfmlValue::strukt(req));
            if let Ok(resp) = compile_and_run(
                &source,
                state.debug,
                Some(template_path.to_string_lossy().to_string()),
                extra,
                Some(&state.server_state),
                None,
                cfml_vm::web::UploadRegistry::new(),
                None,
                state.vfs.clone(),
                state.sandbox,
                None,
                true,
                None,
            ) {
                let (content_type, emit_headers) = cfml_vm::web::resolve_response_headers(
                    resp.response_content_type.as_deref(),
                    &resp.response_headers,
                );
                let mut builder = axum::response::Response::builder()
                    .status(status)
                    .header("Content-Type", content_type.as_str());
                for (k, v) in &emit_headers {
                    builder = builder.header(k, v);
                }
                return builder
                    .body(axum::body::Body::from(lossy_body(resp.output)))
                    .unwrap();
            }
        }
        log::warn!(
            "debugging.errorTemplate '{}' could not be rendered; falling back",
            dbg.error_template
        );
    }

    // Inline render.
    let mut body = String::new();
    if !e.output.is_empty() {
        body.push_str(&e.output);
    }
    if show_detail {
        body.push_str(&format!(
            "<html><body><h1>{} Internal Server Error</h1><pre>{}</pre></body></html>",
            status,
            html_escape(&e.message)
        ));
    } else {
        body.push_str(&format!(
            "<html><body><h1>{} Internal Server Error</h1><p>The server encountered an error processing your request.</p></body></html>",
            status,
        ));
    }
    axum::response::Response::builder()
        .status(status)
        .header("Content-Type", "text/html; charset=utf-8")
        .body(axum::body::Body::from(lossy_body(body)))
        .unwrap()
}

/// Resolve cfconfig for a `--build`-produced binary at runtime. Resolution
/// order, first match wins:
///   1. `.cfconfig.json` in the same directory as the running binary
///      (operator override — no rebuild needed)
///   2. `.cfconfig.json` embedded in the VFS at build time (read via the
///      `vfs` arg using the embedded base dir)
///   3. Compiled-in defaults
pub(crate) fn load_embedded_cfconfig(vfs: &dyn Vfs, base_dir: &str) -> RustCfmlConfig {
    // 1. External next to the binary
    if let Some(dir) = resolve::exe_dir() {
        let external = dir.join(".cfconfig.json");
        if external.is_file() {
            match RustCfmlConfig::from_file(&external) {
                Ok(c) => {
                    log::info!("loaded external .cfconfig.json from {}", external.display());
                    return c;
                }
                Err(e) => log::warn!("failed to load external .cfconfig.json: {}", e),
            }
        }
    }
    // 2. Embedded copy
    let embedded_path = format!("{}/.cfconfig.json", base_dir);
    if vfs.is_file(&embedded_path) {
        if let Ok(bytes) = vfs.read(&embedded_path) {
            if let Ok(text) = std::str::from_utf8(&bytes) {
                match RustCfmlConfig::from_str(text) {
                    Ok(c) => {
                        log::info!("loaded embedded .cfconfig.json from VFS");
                        return c;
                    }
                    Err(e) => log::warn!("failed to parse embedded .cfconfig.json: {}", e),
                }
            }
        }
    }
    // 3. Defaults
    RustCfmlConfig::default()
}

/// Push every cfconfig datasource into the cfml-stdlib global registry so
/// cfquery / queryExecute can resolve `datasource="myDSN"` to a connection
/// URL. Drivers that don't compile in (e.g. mssql without the feature) are
/// still registered — they'll fail later at query time with a clearer
/// "driver not available" error from the stdlib than from a silent miss.
fn populate_datasource_registry(cfg: &RustCfmlConfig) {
    // Relative SQLite paths anchor to the directory of the .cfconfig.json that
    // declared them (not the process cwd), so a configured `database: "app.db"`
    // lands next to the config predictably instead of in the launch directory.
    let base_dir = cfg
        .source_path
        .as_ref()
        .and_then(|p| p.parent())
        .map(std::path::Path::to_path_buf);
    for (name, ds) in cfg.datasources.iter() {
        // An extension's driver kind is offered the datasource FIRST, because
        // `connection_url` returns a URL for anything carrying a
        // `connectionString` whatever its driver — so a `duckdb` datasource
        // that declared one was handed to the bundled drivers, fell through
        // their catch-all, and was opened as a SQLite file named after the
        // connection string. It answered `select 1` and was the wrong
        // database. Bundled kinds keep their existing route, so an extension
        // cannot quietly take over `mysql`.
        if !ds.is_bundled_driver()
            && bind_extension_datasource(
                name,
                &ds.canonical_driver(),
                datasource_cfg_as_struct(name, ds),
            )
        {
            if ds.default {
                cfml_stdlib::builtins::set_default_datasource(name.to_string());
            }
        } else if let Some(url) = ds.connection_url_anchored(base_dir.as_deref()) {
            cfml_stdlib::builtins::register_datasource(name, url.clone());
            cfml_stdlib::builtins::register_datasource_timeout(&url, ds.connection_timeout);
            if ds.default {
                cfml_stdlib::builtins::set_default_datasource(url);
            }
        } else {
            // Every extension kind was offered this datasource above, so there
            // is nothing left to try.
            log::warn!(
                "cfconfig datasource '{}': unrecognised driver '{}'; skipping",
                name,
                ds.driver
            );
        }
    }
}

/// First mailServers entry from cfconfig becomes the process-wide default
/// for cfmail when its tag attributes omit `server`. Empty list leaves the
/// stdlib unconfigured — cfmail will keep raising the existing
/// "no SMTP Server defined" error.
fn populate_default_mail_server(cfg: &RustCfmlConfig) {
    if let Some(m) = cfg.mail_servers.first() {
        cfml_stdlib::builtins::set_default_mail_server(
            cfml_stdlib::builtins::DefaultMailServer {
                server: m.smtp.clone(),
                port: m.port,
                username: m.username.clone(),
                password: m.password.clone(),
                tls: m.tls,
                ssl: m.ssl,
                timeout: m.timeout,
            },
        );
    }
}

/// Return true if the URL path points at a file the web server must not serve
/// directly. Covers `.cfconfig*` / `.env` / `*.lex` unconditionally, then
/// applies the glob patterns from `security.blockedPaths`.
/// Every path SEGMENT is tested, not only the last one: `/.git/config` is
/// blocked by its `.git` directory, and `/Application.cfc/x` — which the
/// path-info walk resolves to `Application.cfc` with path info `/x` and used
/// to EXECUTE as a page — by its `Application.cfc` segment.
fn is_blocked_path(url_path: &str, cfconfig: &RustCfmlConfig) -> bool {
    let url_lower = url_path.to_ascii_lowercase();
    let segments: Vec<&str> = url_lower.split('/').filter(|s| !s.is_empty()).collect();
    if segments.iter().any(|seg| cfml_config::resolve::is_protected_filename(seg)) {
        return true;
    }
    for pat in &cfconfig.security.blocked_paths {
        let pat_lower = pat.to_ascii_lowercase();
        if glob_matches(&pat_lower, &url_lower)
            || segments.iter().any(|seg| glob_matches(&pat_lower, seg))
        {
            return true;
        }
    }
    false
}

/// Minimal `*` glob matcher (no `?`, no character classes). Sufficient for
/// the simple patterns used in `security.blockedPaths` (e.g. `*.cfm.bak`,
/// `Application.cfc`, `*.config.cfm`).
fn glob_matches(pattern: &str, text: &str) -> bool {
    let p: Vec<&str> = pattern.split('*').collect();
    if p.len() == 1 {
        return pattern == text;
    }
    let mut cursor = 0;
    if !p[0].is_empty() {
        if !text.starts_with(p[0]) {
            return false;
        }
        cursor = p[0].len();
    }
    for (idx, segment) in p.iter().enumerate().skip(1) {
        if segment.is_empty() {
            continue;
        }
        if idx == p.len() - 1 {
            // Last segment must match the tail.
            if cursor > text.len() {
                return false;
            }
            return text[cursor..].ends_with(segment);
        }
        match text[cursor..].find(segment) {
            Some(pos) => cursor += pos + segment.len(),
            None => return false,
        }
    }
    true
}

#[cfg(test)]
mod cfconfig_block_tests {
    use super::*;

    #[test]
    fn glob_star_extension() {
        assert!(glob_matches("*.cfm.bak", "foo.cfm.bak"));
        assert!(!glob_matches("*.cfm.bak", "foo.cfm"));
    }

    #[test]
    fn glob_exact_name() {
        assert!(glob_matches("application.cfc", "application.cfc"));
        assert!(!glob_matches("application.cfc", "myapp.cfc"));
    }

    #[test]
    fn glob_internal_wildcard() {
        assert!(glob_matches("foo*bar", "foo123bar"));
        assert!(glob_matches("foo*bar", "foobar"));
        assert!(!glob_matches("foo*bar", "foo123"));
    }

    #[test]
    fn block_protects_cfconfig() {
        let cfg = RustCfmlConfig::default();
        assert!(is_blocked_path("/.cfconfig.json", &cfg));
        assert!(is_blocked_path("/sub/.cfconfig.json", &cfg));
        assert!(is_blocked_path("/.CFConfig.json", &cfg));
        assert!(is_blocked_path("/.env", &cfg));
        assert!(!is_blocked_path("/index.cfm", &cfg));
    }

    #[test]
    fn block_honors_default_patterns() {
        let cfg = RustCfmlConfig::default();
        assert!(is_blocked_path("/Application.cfc", &cfg));
        assert!(is_blocked_path("/sub/foo.cfm.bak", &cfg));
        // Any segment, not just the last.
        assert!(is_blocked_path("/Application.cfc/x", &cfg));
        assert!(is_blocked_path("/Application.cfc/", &cfg));
        assert!(is_blocked_path("/.git/config", &cfg));
        assert!(is_blocked_path("/sub/.git/HEAD", &cfg));
        assert!(is_blocked_path("/.htaccess", &cfg));
        assert!(is_blocked_path("/.env.production", &cfg));
        assert!(!is_blocked_path("/.well-known/acme-challenge/x", &cfg));
        assert!(!is_blocked_path("/application.cfm", &cfg));
    }
}

// ---------------------------------------------------------------------------
// REPL
// ---------------------------------------------------------------------------

/// Compile a single REPL line through the full pipeline (tag preprocess → lex →
/// parse → bytecode), returning a runnable program or a human-readable error.
fn compile_repl_line(source: &str, debug: bool) -> Result<cfml_codegen::BytecodeProgram, String> {
    if debug && !tag_parser::has_cfml_tags(source) {
        let tokens = lexer::tokenize(source.to_string());
        eprintln!("=== TOKENS ===");
        for (i, tok) in tokens.iter().enumerate() {
            eprintln!("{:3}: {:?}", i, tok.token);
        }
    }
    let ast = cfml_compiler::tag_ast::program_from_source(source, "repl.cfm")?;
    Ok(CfmlCompiler::new().compile(ast))
}

fn run_repl(debug: bool) {
    // `System.exit(code)` ends the session, as it ends a script run.
    cfml_common::host_policy::enter_cli_script_mode();
    cfml_common::host_policy::set_exit_finalizer(cli_exit_finalizer);
    println!("RustCFML REPL v{}", env!("CARGO_PKG_VERSION"));
    println!("Type 'exit' or 'quit' to exit\n");

    // A single, persistent VM lives for the whole session so that variables and
    // function declarations carry across lines (the page/`variables` scope is
    // `vm.globals`, which `repl_eval` preserves). Start from an empty program
    // and swap each line's compiled `__main__` in via `repl_eval`.
    let empty = match compile_repl_line("", false) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("REPL init failed: {}", e);
            return;
        }
    };
    let mut vm = CfmlVirtualMachine::new(empty);
    vm.vfs = vfs::real_fs();
    register_vm_runtime(&mut vm);
    // CFML guarantees url/cgi/form always exist.
    ensure_web_scopes(&mut vm);

    loop {
        print!("cfml> ");
        std::io::Write::flush(&mut std::io::stdout()).unwrap();

        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).unwrap() == 0 {
            println!();
            break;
        }

        let line = line.trim();
        if line == "exit" || line == "quit" {
            break;
        }

        if line.is_empty() {
            continue;
        }

        let program = match compile_repl_line(line, debug) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("{}", e);
                continue;
            }
        };

        let result = vm.repl_eval(program);
        vm.finalize_html_injections();
        if !vm.output_buffer.is_empty() {
            print!("{}", vm.output_buffer);
            // Ensure the next prompt starts on its own line.
            if !vm.output_buffer.ends_with('\n') {
                println!();
            }
        }
        // An error prints but never terminates the session — a typo at the
        // prompt must not kill the REPL (it used to `exit(1)`).
        if let Err(e) = result {
            eprintln!("{}", e);
        }
    }
}

// ---------------------------------------------------------------------------
// Self-contained binary: build & run
// ---------------------------------------------------------------------------

/// Build a self-contained binary by embedding all files from `app_dir` into a
/// copy of the current rustcfml executable.
///
/// Two paths:
/// - **Bundling path (default).** App contains no `native/` directory. We
///   read the running `rustcfml` exe, strip any existing archive, and append
///   the app's VFS archive. Toolchain-free.
/// - **Cocktail path.** App contains `native/<mod>/Cargo.toml` for one or more
///   Rust modules. We generate a Cargo workspace that depends on
///   `rustcfml-cli` plus each user module, synthesise a `main.rs` that calls
///   `run_with_registrar`, shell out to `cargo build --release`, and then
///   append the VFS archive to the freshly-built binary. Requires `cargo`
///   on PATH.
fn build_self_contained(app_dir: &str, output: &str, mode: &str, entry: &str) {
    use std::collections::HashMap;

    let app_path = PathBuf::from(app_dir);
    if !app_path.is_dir() {
        eprintln!("Error: '{}' is not a directory", app_dir);
        exit(1);
    }

    let app_path = fs::canonicalize(&app_path).unwrap_or(app_path);
    println!("Embedding app from: {}", app_path.display());
    println!("Mode: {}, Entry: {}", mode, entry);

    let native_modules = discover_native_modules(&app_path);
    if !native_modules.is_empty() {
        println!(
            "Detected {} native module(s): {}",
            native_modules.len(),
            native_modules
                .iter()
                .map(|m| m.crate_name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }

    // Walk directory and collect all files. The output binary is excluded: it
    // usually lives IN the app directory, and embedding the previous build's
    // ~100 MB self-contained binary into the new one doubles the size on every
    // rebuild while still running perfectly, so nothing ever notices.
    let skip_output = fs::canonicalize(output).ok();
    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    collect_files(&app_path, &app_path, skip_output.as_deref(), &mut files);

    if files.is_empty() {
        eprintln!("Error: No files found in '{}'", app_dir);
        exit(1);
    }

    // Validate entry point exists for CLI mode
    if mode == "cli" {
        let entry_lower = entry.to_lowercase();
        if !files.keys().any(|k| k.to_lowercase() == entry_lower) {
            eprintln!("Error: Entry point '{}' not found in '{}'", entry, app_dir);
            eprintln!("Available files: {}", files.keys().cloned().collect::<Vec<_>>().join(", "));
            exit(1);
        }
    }

    // Embed metadata: mode and entry point
    let meta = format!("mode={}\nentry={}", mode, entry);
    files.insert("__rustcfml_meta__".to_string(), meta.into_bytes());

    let total_size: usize = files.values().map(|v| v.len()).sum();
    println!("Collected {} files ({:.1} KB)", files.len() - 1, total_size as f64 / 1024.0);

    // Determine base binary. With native modules we have to shell out to
    // cargo build a fresh binary that wires in the registrar calls; without
    // them we can reuse the currently-running rustcfml exe (toolchain-free).
    let base_binary: Vec<u8> = if native_modules.is_empty() {
        let exe_path = std::env::current_exe().expect("Cannot determine current executable path");
        let base_binary = fs::read(&exe_path).expect("Cannot read current executable");
        strip_existing_archive(&base_binary).to_vec()
    } else {
        match build_cocktail_binary(&app_path, &native_modules) {
            Ok(bytes) => bytes,
            Err(e) => {
                eprintln!("Error: {}", e);
                exit(1);
            }
        }
    };

    // On macOS, strip the code signature from the base binary before
    // appending. Apple Silicon requires signed binaries, so we'll re-sign
    // after writing. The cocktail path produces a fresh binary that hasn't
    // been signed yet — strip is a no-op then but cheap.
    #[cfg(target_os = "macos")]
    let base_binary = strip_macos_signature(base_binary);
    #[cfg(not(target_os = "macos"))]
    let base_binary = base_binary;

    // Create self-contained binary
    let output_data = vfs::create_self_contained_binary(&base_binary, &files);

    // Write output
    let output_path = PathBuf::from(output);
    fs::write(&output_path, &output_data).expect("Failed to write output binary");

    // Make executable on Unix
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&output_path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&output_path, perms).unwrap();
    }

    // On macOS (especially Apple Silicon), binaries must be code-signed.
    // The base binary's signature was stripped before appending; now re-sign.
    #[cfg(target_os = "macos")]
    {
        let out = output_path.to_str().unwrap_or("");
        let status = std::process::Command::new("codesign")
            .args(["--force", "--sign", "-", "--no-strict", out])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if let Ok(s) = status {
            if !s.success() {
                eprintln!("Warning: Failed to re-sign binary (codesign). The binary may not run on macOS.");
            }
        }
    }

    // Verify the archive is extractable from the final binary
    let final_data = fs::read(&output_path).expect("Cannot read output binary for verification");
    if vfs::extract_archive_from_bytes(&final_data).is_none() {
        eprintln!("Error: Archive verification failed — the embedded archive is not readable.");
        eprintln!("This may be caused by code signing. Try running: codesign --remove-signature {}", output_path.display());
        exit(1);
    }

    println!("Built: {} ({:.1} MB)", output_path.display(), final_data.len() as f64 / (1024.0 * 1024.0));
    println!("Run with: ./{}", output_path.display());
}

// ---------------------------------------------------------------------------
// Cocktail build: native modules + cargo
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct NativeModule {
    /// Absolute path to the module crate (the directory containing its
    /// `Cargo.toml`).
    crate_path: PathBuf,
    /// Cargo package name as declared in the module's `Cargo.toml`. Used as
    /// the path-dep key in the generated workspace.
    crate_name: String,
    /// Rust import name (`crate_name` with dashes converted to underscores).
    /// Used in the generated `main.rs`.
    import_name: String,
}

/// Walk `app_dir/native/` and return each immediate subdirectory that
/// contains a `Cargo.toml`. Returns empty when the project has no native
/// modules — that's the toolchain-free bundling path.
fn discover_native_modules(app_dir: &Path) -> Vec<NativeModule> {
    let native_dir = app_dir.join("native");
    if !native_dir.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let entries = match fs::read_dir(&native_dir) {
        Ok(e) => e,
        Err(_) => return out,
    };
    for entry in entries.flatten() {
        let crate_path = entry.path();
        if !crate_path.is_dir() {
            continue;
        }
        let manifest = crate_path.join("Cargo.toml");
        if !manifest.is_file() {
            continue;
        }
        let manifest_text = match fs::read_to_string(&manifest) {
            Ok(s) => s,
            Err(_) => continue,
        };
        // Trivial parse: find `name = "..."` in `[package]`.
        let crate_name = manifest_text
            .lines()
            .skip_while(|l| !l.trim_start().starts_with("[package]"))
            .skip(1)
            .take_while(|l| !l.trim_start().starts_with('['))
            .find_map(|l| {
                let l = l.trim();
                let rest = l.strip_prefix("name")?.trim_start();
                let rest = rest.strip_prefix('=')?.trim();
                let rest = rest.strip_prefix('"')?;
                let end = rest.find('"')?;
                Some(rest[..end].to_string())
            });
        let crate_name = match crate_name {
            Some(n) => n,
            None => {
                eprintln!(
                    "Warning: skipping native module at {} — could not read [package].name from Cargo.toml",
                    crate_path.display()
                );
                continue;
            }
        };
        let import_name = crate_name.replace('-', "_");
        out.push(NativeModule {
            crate_path,
            crate_name,
            import_name,
        });
    }
    out.sort_by(|a, b| a.crate_name.cmp(&b.crate_name));
    out
}

/// Locate the RustCFML source checkout so we can use `rustcfml-cli` as a
/// path dependency in the generated workspace.
///
/// Resolution order:
/// 1. `RUSTCFML_SOURCE` env var pointing at a workspace root.
/// 2. `CARGO_MANIFEST_DIR` baked in at compile time — two levels up from
///    `crates/cli` is the workspace root. Works during development.
///
/// Returns `None` when neither path exists on disk. Module-using `--build`
/// requires a checkout (or a published rustcfml-cli on crates.io, which
/// doesn't exist yet).
pub(crate) fn rustcfml_source_root() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("RUSTCFML_SOURCE") {
        let pb = PathBuf::from(p);
        if pb.join("Cargo.toml").is_file() {
            return Some(pb);
        }
    }
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let root = PathBuf::from(manifest_dir).parent()?.parent()?.to_path_buf();
    if root.join("Cargo.toml").is_file() {
        return Some(root);
    }
    None
}

/// Detect whether `cargo` is callable on PATH. Returns the version string on
/// success.
fn probe_cargo() -> Result<String, String> {
    let out = std::process::Command::new("cargo")
        .arg("--version")
        .output()
        .map_err(|e| format!("failed to invoke cargo: {}", e))?;
    if !out.status.success() {
        return Err(format!(
            "cargo exited with status {:?}",
            out.status.code()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Format a filesystem path as a TOML literal string (single-quoted, no
/// escape processing). Works for any platform path that doesn't contain a
/// literal single-quote character — paths with `'` would conflict with TOML
/// literal-string syntax and are rejected with a clear error rather than
/// silently producing broken output.
fn toml_path_literal(path: &Path) -> Result<String, String> {
    let s = path.to_string_lossy();
    if s.contains('\'') {
        return Err(format!(
            "path contains a single quote, which conflicts with TOML \
             literal-string syntax used in the generated Cargo.toml: {}",
            s
        ));
    }
    Ok(format!("'{}'", s))
}

/// Generate the cocktail workspace, run `cargo build --release`, and return
/// the bytes of the resulting binary (ready to have a VFS archive appended).
fn build_cocktail_binary(
    app_path: &Path,
    modules: &[NativeModule],
) -> Result<Vec<u8>, String> {
    let cargo_version = probe_cargo().map_err(|e| {
        format!(
            "This project references native Rust modules under `native/`. \
             Building requires a Rust toolchain (cargo/rustc) on PATH — install \
             from https://rustup.rs and re-run. ({})",
            e
        )
    })?;
    println!("Using: {}", cargo_version);

    let source_root = rustcfml_source_root().ok_or_else(|| {
        "Could not locate the RustCFML source checkout. Set RUSTCFML_SOURCE \
         to the absolute path of your RustCFML repo, then re-run."
            .to_string()
    })?;

    // Build dir: app/.rustcfml-cocktail/. Deterministic, inspectable, lives
    // alongside the app so cargo's incremental cache survives between runs.
    let build_dir = app_path.join(".rustcfml-cocktail");
    let _ = fs::create_dir_all(build_dir.join("src"));

    // Write Cargo.toml. Path values use TOML literal strings (single
    // quotes) so Windows backslashes don't need escaping — and so we
    // don't depend on Rust's Debug formatter producing valid TOML.
    let mut deps = String::new();
    deps.push_str(&format!(
        "rustcfml-cli = {{ path = {} }}\n",
        toml_path_literal(&source_root.join("crates").join("cli"))?
    ));
    for m in modules {
        deps.push_str(&format!(
            "{} = {{ path = {} }}\n",
            m.crate_name,
            toml_path_literal(&m.crate_path)?
        ));
    }
    let manifest = format!(
        r#"# Auto-generated by `rustcfml --build`. Do not edit by hand.
[workspace]

[package]
name = "rustcfml-cocktail-build"
version = "0.0.0"
edition = "2021"
publish = false

[[bin]]
name = "rustcfml-cocktail"
path = "src/main.rs"

[dependencies]
{deps}
"#,
        deps = deps
    );
    fs::write(build_dir.join("Cargo.toml"), manifest)
        .map_err(|e| format!("write Cargo.toml: {}", e))?;

    // Seed the lockfile from the checkout's.
    //
    // Without this the generated workspace resolves from scratch and takes the
    // newest version of everything — including `rustcfml-cli`'s OPTIONAL aws-*
    // crates, which we never enable but cargo still resolves. Their
    // `rust-version` runs ahead of the toolchain that can build RustCFML itself,
    // so `--build` failed before compiling a line:
    //
    //     error: rustc 1.93.0 is not supported by the following packages:
    //       aws-config@1.11.0 requires rustc 1.94.1
    //
    // The main workspace never sees this because its committed Cargo.lock pins
    // versions that do build. Copying that lock gives the cocktail the same
    // pins; cargo then resolves ONLY the crates the user's modules add. It also
    // means a cocktail binary is built from the same dependency versions as the
    // release binary, which is worth having on its own.
    //
    // Only when absent, so a rebuild keeps whatever the previous one resolved.
    let cocktail_lock = build_dir.join("Cargo.lock");
    if !cocktail_lock.exists() {
        if let Ok(lock) = fs::read(source_root.join("Cargo.lock")) {
            let _ = fs::write(&cocktail_lock, lock);
        }
    }

    // Synthesise main.rs: chain each module's register(vm) inside
    // run_with_registrar.
    let imports: String = modules
        .iter()
        .map(|m| format!("use {} as {};\n", m.import_name, m.import_name))
        .collect();
    let calls: String = modules
        .iter()
        .map(|m| format!("        {}::register(vm);\n", m.import_name))
        .collect();
    // Mirror the parent binary's global allocator into the generated one. The
    // cocktail depends on `rustcfml-cli` with default features, so if THIS
    // binary was built with mimalloc the produced one must install it too —
    // a `#[global_allocator]` only takes effect in the binary crate, so
    // inheriting the dependency is not enough.
    let alloc_decl = if cfg!(all(
        feature = "mimalloc",
        not(feature = "dhat-heap"),
        not(all(feature = "memprofile", unix))
    )) {
        "#[global_allocator]\nstatic ALLOC: rustcfml_cli::DefaultAlloc = rustcfml_cli::DEFAULT_ALLOC;\n\n"
    } else {
        ""
    };
    let main_src = format!(
        r#"// Auto-generated by `rustcfml --build`. Do not edit by hand.
{imports}
{alloc_decl}fn main() {{
    rustcfml_cli::run_with_registrar(|vm| {{
{calls}    }});
}}
"#,
        imports = imports,
        alloc_decl = alloc_decl,
        calls = calls
    );
    fs::write(build_dir.join("src").join("main.rs"), main_src)
        .map_err(|e| format!("write main.rs: {}", e))?;

    // Run cargo build --release inside the build dir. We forward cargo's
    // stdout/stderr to the terminal (the default for .status()) so the user
    // sees compile errors live rather than having them buffered.
    println!("Mixing cocktail (cargo build --release)…");
    let status = std::process::Command::new("cargo")
        .arg("build")
        .arg("--release")
        .current_dir(&build_dir)
        .status()
        .map_err(|e| format!("invoke cargo build: {}", e))?;
    if !status.success() {
        // Surface a multi-line hint pointing at the build dir so users can
        // iterate on their module without going through `rustcfml --build`
        // each time (which re-generates the workspace).
        eprintln!();
        eprintln!("─── Cocktail build failed ───");
        eprintln!("To iterate on the error above without re-running `rustcfml --build`:");
        eprintln!("    cd {}", build_dir.display());
        eprintln!("    cargo build --release");
        eprintln!("The generated workspace there path-deps directly on your native modules,");
        eprintln!("so edits to native/<crate>/src/*.rs pick up incrementally.");
        eprintln!();
        return Err(format!(
            "cargo build failed (exit {:?}). Build dir: {}",
            status.code(),
            build_dir.display()
        ));
    }

    let bin_path = build_dir
        .join("target")
        .join("release")
        .join(if cfg!(windows) {
            "rustcfml-cocktail.exe"
        } else {
            "rustcfml-cocktail"
        });
    fs::read(&bin_path).map_err(|e| {
        format!("read cocktail binary at {}: {}", bin_path.display(), e)
    })
}

/// Recursively collect files from a directory into a HashMap.
/// Keys are relative paths with forward slashes.
fn collect_files(
    base: &Path,
    dir: &Path,
    skip: Option<&Path>,
    files: &mut std::collections::HashMap<String, Vec<u8>>,
) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("Warning: Cannot read directory {}: {}", dir.display(), e);
            return;
        }
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            // Skip hidden directories, common non-app dirs, and — when at
            // the root — the `native/` directory itself (Rust source has
            // been compiled into the binary already; no need to also ship
            // it in the embedded archive).
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name == "node_modules" || name == ".git" {
                continue;
            }
            if name == "native" && path.parent() == Some(base) {
                continue;
            }
            collect_files(base, &path, skip, files);
        } else if path.is_file() {
            if let Some(skip) = skip {
                if fs::canonicalize(&path).is_ok_and(|p| p == skip) {
                    continue;
                }
            }
            let relative = path.strip_prefix(base)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            match fs::read(&path) {
                Ok(data) => {
                    files.insert(relative, data);
                }
                Err(e) => {
                    eprintln!("Warning: Cannot read {}: {}", path.display(), e);
                }
            }
        }
    }
}

/// Strip macOS code signature from binary data using codesign CLI.
/// This is needed because appending data to a signed Mach-O invalidates the
/// signature, and codesign won't re-sign a binary with a stale signature.
#[cfg(target_os = "macos")]
fn strip_macos_signature(data: Vec<u8>) -> Vec<u8> {
    let tmp = std::env::temp_dir().join("rustcfml_strip_sig");
    if fs::write(&tmp, &data).is_ok() {
        let status = std::process::Command::new("codesign")
            .args(["--remove-signature", tmp.to_str().unwrap_or("")])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if let Ok(s) = status {
            if s.success() {
                if let Ok(stripped) = fs::read(&tmp) {
                    let _ = fs::remove_file(&tmp);
                    return stripped;
                }
            }
        }
        let _ = fs::remove_file(&tmp);
    }
    data
}

/// Strip an existing embedded archive from a binary (if present).
fn strip_existing_archive(data: &[u8]) -> &[u8] {
    let len = data.len();
    if len < vfs::ARCHIVE_MAGIC.len() + 8 {
        return data;
    }
    let magic_start = len - vfs::ARCHIVE_MAGIC.len();
    if &data[magic_start..] != vfs::ARCHIVE_MAGIC.as_slice() {
        return data;
    }
    let len_start = magic_start - 8;
    let archive_len = u64::from_le_bytes(data[len_start..len_start + 8].try_into().unwrap()) as usize;
    let archive_start = len_start - archive_len;
    &data[..archive_start]
}

/// Parse metadata from the embedded archive.
fn parse_embedded_meta(files: &std::collections::HashMap<String, Vec<u8>>) -> (String, String) {
    let meta = files.get("__rustcfml_meta__")
        .map(|data| String::from_utf8_lossy(data).to_string())
        .unwrap_or_default();
    let mut mode = "serve".to_string();
    let mut entry = "main.cfm".to_string();
    for line in meta.lines() {
        if let Some(val) = line.strip_prefix("mode=") {
            mode = val.to_string();
        } else if let Some(val) = line.strip_prefix("entry=") {
            entry = val.to_string();
        }
    }
    (mode, entry)
}

/// Run the embedded app (self-contained binary mode).
/// Supports both "serve" (web server) and "cli" (command-line) modes.
fn run_embedded_app(mut files: std::collections::HashMap<String, Vec<u8>>) {
    use cfml_common::vfs::{EmbeddedFs, FallbackFs, RealFs};

    // stdout is claimed FIRST, before extension loading or any banner, because
    // in MCP stdio mode a single stray byte on fd 1 corrupts the protocol
    // stream irrecoverably. The guard redirects fd 1 to stderr and keeps a
    // private handle for the protocol writer.
    let mcp_stdout = (std::env::args().nth(1).as_deref() == Some("mcp"))
        .then(mcp::stdio::claim_stdout)
        .flatten();

    // A self-contained binary can still load `.rcx` extensions — from beside
    // itself, from the user's directory, or from `extensions/` in the working
    // directory. This path never sees the CLI flags (it returns before they are
    // parsed), so the search list is the default one.
    // (Loaded below, once sandbox mode is known: in sandbox mode an extension is
    // native code the sandbox cannot confine, so only allowed ones may load.)

    let (mode, entry) = parse_embedded_meta(&files);

    // Remove metadata file from the archive so it's not visible to CFML code
    files.remove("__rustcfml_meta__");
    let file_count = files.len();

    // Determine base dir: use CWD as the virtual base
    let base_dir = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .to_string_lossy()
        .to_string();

    // FallbackFs: try embedded files first, then real filesystem.
    // This allows embedded apps to load external files (e.g. modules on disk).
    //
    // Sandbox mode hides the host filesystem entirely. It is decided HERE, before
    // any CFML runs, from `--sandbox` or `security.sandbox` in the binary's
    // configuration — the VFS used to be built with sandbox off and nothing ever
    // turned it on, so a `--sandbox` binary read any host file it was asked for.
    let fallback = Arc::new(FallbackFs::new(
        EmbeddedFs::new(files, base_dir.clone()),
        RealFs,
        false,
    ));
    let embedded_cfg = load_embedded_cfconfig(fallback.as_ref(), &base_dir);
    let sandbox = std::env::args().skip(1).any(|a| a == "--sandbox") || embedded_cfg.security.sandbox;
    {
        let ext_cfg = cfml_config::schema::ExtensionsCfg {
            sandbox,
            sandbox_allow: embedded_cfg.security.sandbox_allow_extensions.clone(),
            ..Default::default()
        };
        load_extensions(None, std::env::current_dir().ok().as_deref(), &ext_cfg, false);
    }
    if sandbox {
        fallback.enable_sandbox();
        cfml_common::host_policy::enable_sandbox();
        cfml_common::host_policy::confine_host_reads();
    }
    let vfs: Arc<dyn Vfs> = fallback;

    // `<app> mcp <name>` serves an embedded MCP server CFC over stdio — the
    // shape a client launches from its config. Dispatched here because the
    // embedded binary has its own argument parsing and would otherwise treat
    // the subcommand as noise and start a web server instead.
    if let Some(out) = mcp_stdout {
        let argv: Vec<String> = std::env::args().collect();
        exit(mcp::stdio::embedded(&argv[2..], vfs, &base_dir, out));
    }

    if mode == "cli" {
        run_embedded_cli(vfs, &base_dir, &entry, file_count, sandbox);
    } else {
        run_embedded_serve(vfs, &base_dir, file_count, sandbox);
    }
}

/// Run embedded app in CLI mode: execute entry point with command-line args.
fn run_embedded_cli(vfs: Arc<dyn Vfs>, base_dir: &str, entry: &str, file_count: usize, sandbox: bool) {
    let cli_args: Vec<String> = std::env::args().collect();

    // Check for --help / --version / --sandbox
    for arg in &cli_args[1..] {
        match arg.as_str() {
            "--version" => {
                println!("Built with RustCFML v{} ({} embedded files)", env!("CARGO_PKG_VERSION"), file_count);
                exit(0);
            }
            // A `--build` binary redistributes the same statically linked
            // dependencies, so it carries the same attribution obligation.
            "--licenses" => {
                print_licenses();
                exit(0);
            }
            _ => {}
        }
    }

    // Build the entry point path and read source from VFS
    let entry_path = format!("{}/{}", base_dir, entry);
    let source = match vfs.read_to_string(&entry_path) {
        Ok(s) => s,
        Err(_) => {
            // Try just the entry name (relative)
            match vfs.read_to_string(entry) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("Error: Cannot read entry point '{}': {}", entry, e);
                    exit(1);
                }
            }
        }
    };

    // Parse CLI args into the "cli" scope (ordered struct).
    // Works like CFML's arguments scope:
    //   --name value  → cli.name = "value"   (named)
    //   --flag        → cli.flag = true       (boolean flag)
    //   positional    → cli[1], cli[2], ...   (1-based numeric keys)
    let mut cli_scope = ValueMap::default();
    let mut positional_idx: usize = 1;
    let mut i = 1;
    while i < cli_args.len() {
        let arg = &cli_args[i];
        if arg.starts_with("--") {
            let raw = arg.trim_start_matches('-');
            // Handle --key=value syntax
            if let Some(eq_pos) = raw.find('=') {
                let key = raw[..eq_pos].to_lowercase();
                let value = raw[eq_pos + 1..].to_string();
                cli_scope.insert(key, CfmlValue::string(value));
                i += 1;
            } else {
                let key = raw.to_lowercase();
                if i + 1 < cli_args.len() && !cli_args[i + 1].starts_with("--") {
                    cli_scope.insert(key, CfmlValue::string(cli_args[i + 1].clone()));
                    i += 2;
                } else {
                    cli_scope.insert(key, CfmlValue::Bool(true));
                    i += 1;
                }
            }
        } else if arg.starts_with("-") && !arg.starts_with("--") {
            let raw = arg.trim_start_matches('-');
            if let Some(eq_pos) = raw.find('=') {
                let key = raw[..eq_pos].to_lowercase();
                let value = raw[eq_pos + 1..].to_string();
                cli_scope.insert(key, CfmlValue::string(value));
                i += 1;
            } else {
                let key = raw.to_lowercase();
                if i + 1 < cli_args.len() && !cli_args[i + 1].starts_with("-") {
                    cli_scope.insert(key, CfmlValue::string(cli_args[i + 1].clone()));
                    i += 2;
                } else {
                    cli_scope.insert(key, CfmlValue::Bool(true));
                    i += 1;
                }
            }
        } else {
            // Positional: 1-based numeric key like CFML arguments scope
            cli_scope.insert(positional_idx.to_string(), CfmlValue::string(arg.clone()));
            positional_idx += 1;
            i += 1;
        }
    }

    let mut extra_globals = ValueMap::default();
    extra_globals.insert("cli".to_string(), CfmlValue::strukt(cli_scope));
    // A bundled CLI app is a one-shot script run too: `System.exit(code)` is allowed.
    cfml_common::host_policy::enter_cli_script_mode();
    cfml_common::host_policy::set_exit_finalizer(cli_exit_finalizer);

    // Execute
    match compile_and_run(
        &source,
        false,
        Some(entry_path),
        extra_globals,
        None,
        None,
        cfml_vm::web::UploadRegistry::new(),
        None,
        vfs,
        sandbox,
        None,
        false,
        None,
    ) {
        Ok(response) => {
            if !response.output.is_empty() {
                print!("{}", cfml_common::utf16::lossy_java(&response.output));
            }
        }
        Err(e) => {
            if !e.output.is_empty() {
                print!("{}", cfml_common::utf16::lossy_java(&e.output));
            }
            eprintln!("{}", e.message);
            exit(1);
        }
    }
}

/// Run embedded app in serve mode with start/stop/foreground support.
fn run_embedded_serve(vfs: Arc<dyn Vfs>, base_dir: &str, file_count: usize, sandbox: bool) {
    let cli_args: Vec<String> = std::env::args().collect();

    // Parse args
    let mut port: u16 = 8500;
    let mut socket: Option<PathBuf> = None;
    let mut single_threaded = false;
    let mut command = ""; // "", "start", "stop", "status"
    let mut i = 1;
    while i < cli_args.len() {
        match cli_args[i].as_str() {
            "--port" if i + 1 < cli_args.len() => {
                port = cli_args[i + 1].parse().unwrap_or(8500);
                i += 2;
            }
            // --max-memory 1.5G|auto: process-wide footprint limit (see memory_limit).
            "--max-memory" if i + 1 < cli_args.len() => {
                match memory_limit::parse_max_memory(&cli_args[i + 1]) {
                    Ok(Some(limit)) => memory_limit::install(limit),
                    Ok(None) => {}
                    Err(e) => {
                        eprintln!("error: {e}");
                        std::process::exit(2);
                    }
                }
                i += 2;
            }
            // --socket [PATH]: bind a Unix socket; bare flag uses the default path.
            "--socket" => {
                if i + 1 < cli_args.len() && !cli_args[i + 1].starts_with('-') {
                    socket = Some(PathBuf::from(&cli_args[i + 1]));
                    i += 2;
                } else {
                    socket = Some(PathBuf::from("/run/rustcfml.sock"));
                    i += 1;
                }
            }
            "--single-threaded" => {
                single_threaded = true;
                i += 1;
            }
            // Decided by the caller, before the VFS was handed out.
            "--sandbox" => {
                i += 1;
            }
            "--version" => {
                println!("RustCFML v{} (self-contained, {} files)", env!("CARGO_PKG_VERSION"), file_count);
                exit(0);
            }
            // Same obligation as the CLI-mode embedded binary above.
            "--licenses" => {
                print_licenses();
                exit(0);
            }
            "start" | "stop" | "status" => {
                command = match cli_args[i].as_str() {
                    "start" => "start",
                    "stop" => "stop",
                    "status" => "status",
                    _ => "",
                };
                i += 1;
            }
            _ => { i += 1; }
        }
    }
    // RUSTCFML_MAX_MEMORY is the flag's environment form (containers set env,
    // not argv). The flag wins if both are given because it installs first.
    if memory_limit::enforcer().is_none() {
        if let Ok(v) = std::env::var("RUSTCFML_MAX_MEMORY") {
            match memory_limit::parse_max_memory(&v) {
                Ok(Some(limit)) => memory_limit::install(limit),
                Ok(None) => {}
                Err(e) => eprintln!("warning: RUSTCFML_MAX_MEMORY ignored: {e}"),
            }
        }
    }

    let exe_name = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()))
        .unwrap_or_else(|| "app".to_string());
    let pid_file = format!("/tmp/{}.pid", exe_name);

    match command {
        "stop" => {
            embedded_stop(&pid_file);
        }
        "status" => {
            embedded_status(&pid_file);
        }
        "start" => {
            // On unix this re-executes the binary detached and exits; the
            // code below is the non-unix fallback, which runs in place.
            embedded_start(&pid_file, port, file_count);
            if sandbox { println!("Sandbox mode: host filesystem access disabled"); }
            println!("RustCFML self-contained app ({} embedded files)", file_count);
            let doc_root = PathBuf::from(base_dir);
            // Sandbox-mode binaries serve exclusively from the embedded
            // archive (immutable at runtime), so production-mode caches are
            // always safe and beneficial. Non-sandbox binaries can read from
            // the host FS, so respect the explicit env-var opt-in.
            let production = sandbox
                || std::env::var("RUSTCFML_PRODUCTION").as_deref() == Ok("1");
            // Resolve cfconfig for an embedded binary: external file next to
            // the exe wins so operators can tweak settings without rebuilding;
            // otherwise read the copy embedded into the VFS at build time;
            // otherwise defaults.
            let cfconfig = Arc::new(load_embedded_cfconfig(vfs.as_ref(), base_dir));
            populate_datasource_registry(&cfconfig);
            populate_default_mail_server(&cfconfig);
            cfml_stdlib::builtins::set_regex_cache_cap(cfconfig.runtime.regex_cache_size);
            cfml_stdlib::markdown::set_defaults(&cfconfig.markdown);
            cfml_stdlib::builtins::set_security_flags(cfml_stdlib::builtins::SecurityFlags {
                csrf_enabled: cfconfig.security.csrf_enabled,
                secure_json: cfconfig.security.secure_json,
                secure_json_prefix: cfconfig.security.secure_json_prefix.clone(),
            });
            coverage::apply_config(&cfconfig);
            run_server(&doc_root, port, socket, false, single_threaded, vfs, sandbox, production, cfconfig, false, false, None);
        }
        _ => {
            // Foreground mode (default: just run)
            if sandbox { println!("Sandbox mode: host filesystem access disabled"); }
            println!("RustCFML self-contained app ({} embedded files)", file_count);
            let doc_root = PathBuf::from(base_dir);
            // Sandbox-mode binaries serve exclusively from the embedded
            // archive (immutable at runtime), so production-mode caches are
            // always safe and beneficial. Non-sandbox binaries can read from
            // the host FS, so respect the explicit env-var opt-in.
            let production = sandbox
                || std::env::var("RUSTCFML_PRODUCTION").as_deref() == Ok("1");
            // Resolve cfconfig for an embedded binary: external file next to
            // the exe wins so operators can tweak settings without rebuilding;
            // otherwise read the copy embedded into the VFS at build time;
            // otherwise defaults.
            let cfconfig = Arc::new(load_embedded_cfconfig(vfs.as_ref(), base_dir));
            populate_datasource_registry(&cfconfig);
            populate_default_mail_server(&cfconfig);
            cfml_stdlib::builtins::set_regex_cache_cap(cfconfig.runtime.regex_cache_size);
            cfml_stdlib::markdown::set_defaults(&cfconfig.markdown);
            cfml_stdlib::builtins::set_security_flags(cfml_stdlib::builtins::SecurityFlags {
                csrf_enabled: cfconfig.security.csrf_enabled,
                secure_json: cfconfig.security.secure_json,
                secure_json_prefix: cfconfig.security.secure_json_prefix.clone(),
            });
            coverage::apply_config(&cfconfig);
            run_server(&doc_root, port, socket, false, single_threaded, vfs, sandbox, production, cfconfig, false, false, None);
        }
    }
}

/// Daemonize: start a detached copy of this binary and write its PID file.
///
/// This used to `fork()` in place. By the time `start` runs, the process
/// already has other threads (the big-stack VM thread, the memory watchdog)
/// and mimalloc's per-thread state; `fork` copies only the calling thread, so
/// any lock another thread held at that instant stayed held forever in the
/// child, an occasional hang at daemon start. Re-executing the binary gives
/// the daemon a fresh process instead. The child runs the same server as the
/// foreground mode, which is what `start` ran after the fork.
#[cfg(unix)]
fn embedded_start(pid_file: &str, port: u16, file_count: usize) {
    use std::io::Write;
    use std::os::unix::process::CommandExt;

    // Check if already running
    if let Ok(pid_str) = fs::read_to_string(pid_file) {
        if let Ok(pid) = pid_str.trim().parse::<i32>() {
            // Check if process is alive
            if unsafe { libc::kill(pid, 0) } == 0 {
                eprintln!("Already running (PID {})", pid);
                exit(1);
            }
        }
    }

    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Failed to start: cannot locate this binary: {e}");
            exit(1);
        }
    };
    // Every argument except the `start` command itself: without it the child
    // takes the foreground path with the same flags.
    let mut dropped = false;
    let args: Vec<std::ffi::OsString> = std::env::args_os()
        .skip(1)
        .filter(|a| {
            if !dropped && a == "start" {
                dropped = true;
                false
            } else {
                true
            }
        })
        .collect();

    let log_path = pid_file.replace(".pid", ".log");
    let (stdout, stderr) = match std::fs::File::create(&log_path)
        .and_then(|f| Ok((f.try_clone()?, f)))
    {
        Ok((out, err)) => (std::process::Stdio::from(out), std::process::Stdio::from(err)),
        Err(_) => (std::process::Stdio::null(), std::process::Stdio::null()),
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(stdout)
        .stderr(stderr);
    // SAFETY: `setsid` is async-signal-safe, which is all `pre_exec` allows.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Failed to start: {e}");
            exit(1);
        }
    };
    let pid = child.id();
    let mut f = std::fs::File::create(pid_file).expect("Cannot create PID file");
    write!(f, "{}", pid).expect("Cannot write PID file");

    println!("Started in background (PID {})", pid);
    println!("Listening on http://127.0.0.1:{} ({} embedded files)", port, file_count);
    println!("Stop with: {} stop", std::env::args().next().unwrap_or_default());
    exit(0);
}

#[cfg(not(unix))]
fn embedded_start(pid_file: &str, _port: u16, _file_count: usize) {
    // On non-Unix, just write PID and run in foreground
    let pid = std::process::id();
    let _ = fs::write(pid_file, format!("{}", pid));
}

/// Stop a daemonized instance by reading its PID file.
#[cfg(unix)]
fn embedded_stop(pid_file: &str) {
    match fs::read_to_string(pid_file) {
        Ok(pid_str) => {
            if let Ok(pid) = pid_str.trim().parse::<i32>() {
                if unsafe { libc::kill(pid, libc::SIGTERM) } == 0 {
                    println!("Stopped (PID {})", pid);
                    let _ = fs::remove_file(pid_file);
                } else {
                    eprintln!("Process {} not running", pid);
                    let _ = fs::remove_file(pid_file);
                }
            } else {
                eprintln!("Invalid PID file");
            }
        }
        Err(_) => {
            eprintln!("Not running (no PID file)");
        }
    }
    exit(0);
}

#[cfg(not(unix))]
fn embedded_stop(pid_file: &str) {
    eprintln!("Stop command not supported on this platform");
    eprintln!("PID file: {}", pid_file);
    exit(1);
}

/// Check status of a daemonized instance.
fn embedded_status(pid_file: &str) {
    match fs::read_to_string(pid_file) {
        Ok(pid_str) => {
            if let Ok(pid) = pid_str.trim().parse::<i32>() {
                #[cfg(unix)]
                {
                    if unsafe { libc::kill(pid, 0) } == 0 {
                        println!("Running (PID {})", pid);
                    } else {
                        println!("Not running (stale PID file, was PID {})", pid);
                    }
                }
                #[cfg(not(unix))]
                {
                    println!("PID file exists (PID {})", pid);
                }
            } else {
                println!("Invalid PID file");
            }
        }
        Err(_) => {
            println!("Not running (no PID file)");
        }
    }
    exit(0);
}


/// A response body as Java's UTF-8 encoder would write it: a lone surrogate
/// (a private-use marker inside the engine) becomes `?`.
fn lossy_body(s: String) -> String {
    let owned = match cfml_common::utf16::lossy_java(&s) {
        std::borrow::Cow::Borrowed(_) => None,
        std::borrow::Cow::Owned(o) => Some(o),
    };
    owned.unwrap_or(s)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod extension_sandbox_config_tests {
    use super::*;

    /// A sandbox decided by the `.cfconfig.json` beside the script being run must also decide whether
    /// extensions load: that is the file the run's own configuration is read from.
    #[test]
    fn a_script_folders_sandbox_config_reaches_the_extension_filter() {
        let dir = std::env::temp_dir().join(format!("rcfml-extcfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".cfconfig.json"), r#"{"security":{"sandbox":true}}"#).unwrap();
        let script = dir.join("a.cfm");
        std::fs::write(&script, "x").unwrap();
        let args = Args::parse_from(["rustcfml", script.to_str().unwrap()]);
        let cfg = server_extensions_cfg(&args);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(cfg.sandbox, "the script folder's sandbox setting was not seen by the extension loader");
    }
}
