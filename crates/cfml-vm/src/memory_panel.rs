//! The debug footer's memory panel: what this request allocated and still
//! holds, the containers it created by kind, and where the process's memory
//! is. Only for a request whose memory is metered (allocation accounting on,
//! i.e. `debugging.enabled`); see `cfml_common::mem_account`.

use super::*;
use crate::debug_footer::{MemoryPanel, MemoryPart, MemoryPot};
use cfml_common::mem_account;

/// The process breakdown is a walk over the application scopes, the sessions,
/// the object cache and the compiled code: milliseconds on a large
/// application. It is computed at most this often and shared by every request.
const POTS_TTL: std::time::Duration = std::time::Duration::from_secs(30);

struct PotsSnapshot {
    at: std::time::Instant,
    pots: Vec<MemoryPot>,
}

static POTS: Mutex<Option<PotsSnapshot>> = Mutex::new(None);

impl CfmlVirtualMachine {
    /// Start metering this request's memory, when debugging is enabled for it
    /// (whether or not the footer will show). Switches allocation accounting on
    /// the first time, if the server did not already at startup.
    pub fn begin_memory_metering(&mut self) {
        if !self.debug_config.enabled {
            return;
        }
        mem_account::enable();
        self.mem_meter = mem_account::RequestMeter::start();
        self.tmpl_alloc_stack.clear();
        self.thread_mem_allocated = 0;
    }

    /// The memory panel for the footer, or `None` when the request isn't
    /// metered.
    pub(crate) fn build_memory_panel(&self) -> Option<MemoryPanel> {
        let meter = self.mem_meter.as_ref()?;
        let footprint = mem_account::footprint_bytes();
        let live_heap = mem_account::live_heap_bytes();
        let (pots, age) = self.memory_pots(live_heap);
        Some(MemoryPanel {
            request: meter.read(),
            threads_allocated: self.thread_mem_allocated,
            census: cfml_common::cycle_gc::is_armed()
                .then(cfml_common::cycle_gc::request_census),
            footprint,
            limit: mem_account::limit_bytes(),
            live_heap,
            pots,
            pots_age_secs: age,
        })
    }

    fn memory_pots(&self, live_heap: Option<u64>) -> (Vec<MemoryPot>, u64) {
        let Some(ss) = self.server_state.as_ref() else {
            return (Vec::new(), 0);
        };
        let mut guard = match POTS.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let fresh = guard.as_ref().map(|s| s.at.elapsed() < POTS_TTL).unwrap_or(false);
        if !fresh {
            *guard = Some(PotsSnapshot {
                at: std::time::Instant::now(),
                pots: estimate_pots(ss),
            });
        }
        let snap = guard.as_ref().expect("just filled");
        let mut pots = snap.pots.clone();
        let pools = cfml_common::container_size::db_pool_count();
        // The MySQL driver preallocates two 4 MiB packet buffers per connection
        // (`mysql_common::MySyncFramed::new`), so a pooled connection costs
        // 8 MiB of live heap before it has carried a byte. Exact count from
        // r2d2; the buffers are mostly never written, so little of this is
        // resident.
        let (_, conns, idle) = cfml_common::container_size::db_pool_connections();
        if conns > 0 {
            pots.push(MemoryPot {
                parts: Vec::new(),
                name: "Database driver buffers".to_string(),
                bytes: u64::from(conns) * 8 * 1024 * 1024,
                detail: format!(
                    "{} pooled MySQL connection{} ({} idle) x 8 MiB packet buffers the \
                     driver preallocates; mostly untouched, so largely not resident",
                    conns,
                    if conns == 1 { "" } else { "s" },
                    idle
                ),
            });
        }
        // "Other" is the rest of the live heap, recomputed against the current
        // total rather than the cached one.
        if let Some(live) = live_heap {
            let attributed: u64 = pots.iter().map(|p| p.bytes).sum();
            pots.push(MemoryPot {
                parts: Vec::new(),
                name: "Other".to_string(),
                bytes: live.saturating_sub(attributed),
                detail: format!(
                    "the REMAINDER, not a measurement: requests in flight, pooled \
                     frames and scopes kept for reuse, the collector's per-request \
                     logs, the regex match caches, the read buffers behind {} \
                     database connection pool{}, and whatever the rows above \
                     under-count",
                    pools,
                    if pools == 1 { "" } else { "s" }
                ),
            });
        }
        (pots, snap.at.elapsed().as_secs())
    }
}

fn kv_bytes(k: &str, v: &str) -> u64 {
    // A hash-map entry: the two strings plus table and allocation overhead.
    64 + k.len() as u64 + v.len() as u64
}

/// Estimate where the live heap is. One `seen` set across the data pots, so a
/// value reachable from several (an object in both the application scope and a
/// session) is counted once, under the first.
fn estimate_pots(ss: &ServerState) -> Vec<MemoryPot> {
    let mut out = Vec::new();
    let mut seen: HashSet<usize> = HashSet::new();

    let (files, bc, measured) = ss.bytecode_cache.approx_bytes();
    out.push(MemoryPot {
        parts: Vec::new(),
        name: "Compiled code".to_string(),
        bytes: bc,
        detail: if measured == files {
            format!("{} files, measured as each was compiled", files)
        } else if measured == 0 {
            format!("{} files, estimated", files)
        } else {
            format!("{} files, {} measured as compiled and the rest estimated", files, measured)
        },
    });

    // Engine-owned tables are walked BEFORE the data scopes. `seen` credits a
    // shared backing store to whichever pot reaches it first, and a class's
    // method tables and blueprint metadata are the ENGINE's, merely referenced
    // by the instances an application scope holds. Walking the application
    // scope first charged them to it and left "Component classes" reading a
    // fraction of what the class cache actually holds.
    // Component classes, from the cross-request class cache: each class's
    // method tables, its shared metadata (and cached getMetadata() result),
    // plus its static scope.
    let mut class_bytes = 0u64;
    let class_n;
    {
        let classes = ss.class_caches.read();
        class_n = classes.len();
        let map_bytes = |m: &cfml_common::dynamic::ValueMap, seen: &mut HashSet<usize>| -> u64 {
            m.iter()
                .map(|(k, v)| 40 + k.as_str().len() as u64 + v.approx_heap_bytes(seen) as u64)
                .sum::<u64>()
        };
        for e in classes.values() {
            if let Some((a, b)) = &e.method_tables {
                for t in [a, b] {
                    if seen.insert(Arc::as_ptr(t) as usize) {
                        class_bytes += map_bytes(t, &mut seen);
                    }
                }
            }
            if let Some(t) = &e.own_table {
                if seen.insert(Arc::as_ptr(t) as usize) {
                    class_bytes += map_bytes(t, &mut seen);
                }
            }
            if let Some(v) = &e.super_value {
                class_bytes += v.approx_heap_bytes(&mut seen) as u64;
            }
            for (k, v) in e.metadata_path.iter().chain(e.metadata_instance.iter()) {
                class_bytes += 40 + k.len() as u64 + v.approx_heap_bytes(&mut seen) as u64;
            }
            #[cfg(feature = "component-instance")]
            for (name, bp) in &e.blueprints {
                class_bytes += 40 + name.len() as u64;
                if seen.insert(Arc::as_ptr(bp) as usize) {
                    class_bytes += std::mem::size_of::<cfml_common::component::ClassBlueprint>() as u64
                        + bp.name.len() as u64
                        + bp.source_file.len() as u64
                        + bp.type_ids.iter().map(|t| 24 + t.len() as u64).sum::<u64>()
                        + bp.method_access.keys().map(|k| 48 + k.len() as u64).sum::<u64>();
                    // The class's methods: one shared function each, counted
                    // once however many classes inherit it.
                    for (k, f) in bp.methods.iter() {
                        class_bytes += 40 + k.len() as u64;
                        if seen.insert(Arc::as_ptr(f) as usize) {
                            class_bytes += std::mem::size_of::<cfml_common::dynamic::CfmlFunction>() as u64
                                + f.name.len() as u64
                                + f.params.len() as u64 * 64;
                        }
                    }
                    if seen.insert(Arc::as_ptr(&bp.method_values) as usize) {
                        class_bytes += map_bytes(&bp.method_values, &mut seen);
                    }
                    class_bytes += bp.metadata.approx_heap_bytes(&mut seen) as u64;
                    if let Some(m) = bp.metadata_cache.read().as_ref() {
                        class_bytes += m.approx_heap_bytes(&mut seen) as u64;
                    }
                    if let Some(st) = &bp.static_scope {
                        class_bytes += st.approx_heap_bytes(&mut seen) as u64;
                    }
                }
            }
        }
    }
    let statics = ss.static_scopes.read();
    for e in statics.values() {
        class_bytes += e.scope.with_read(|m| {
            m.iter()
                .map(|(k, v)| 40 + k.as_str().len() as u64 + v.approx_heap_bytes(&mut seen) as u64)
                .sum::<u64>()
        });
    }
    out.push(MemoryPot {
        parts: Vec::new(),
        name: "Component classes".to_string(),
        bytes: class_bytes,
        detail: format!("{} classes, {} static scopes", class_n, statics.len()),
    });
    drop(statics);

    let apps = ss.applications.probe_states();
    let mut app_bytes = 0u64;
    let mut app_keys = 0usize;
    let mut app_nodes: Vec<PartNode> = Vec::new();
    for (app, vars) in &apps {
        // Snapshot the top-level entries, then size each outside the lock.
        let entries: Vec<(String, CfmlValue)> =
            vars.with_read(|m| m.iter().map(|(k, v)| (k.as_str().to_string(), v.clone())).collect());
        app_keys += entries.len();
        for (k, v) in &entries {
            let name = if apps.len() > 1 { format!("{}: {}", app, k) } else { k.clone() };
            let mut node = part_node(v, PartName::Top(name), 0, &mut seen);
            node.bytes += 40 + k.len() as u64;
            app_bytes += node.bytes;
            app_nodes.push(node);
        }
    }
    out.push(MemoryPot {
        parts: flatten_parts(app_nodes, app_bytes),
        name: "Application scopes".to_string(),
        bytes: app_bytes,
        detail: format!(
            "{} application{}, {} keys; a value reachable from several places is counted under the first that reaches it",
            apps.len(),
            if apps.len() == 1 { "" } else { "s" },
            app_keys
        ),
    });

    let server_bytes = ss.server_scope.with_read(|m| {
        m.iter()
            .map(|(k, v)| 40 + k.as_str().len() as u64 + v.approx_heap_bytes(&mut seen) as u64)
            .sum::<u64>()
    });
    out.push(MemoryPot {
        parts: Vec::new(),
        name: "Server scope".to_string(),
        bytes: server_bytes,
        detail: String::new(),
    });

    let sessions = ss.sessions.probe_variables();
    let session_bytes: u64 = sessions
        .iter()
        .map(|(_, vars)| {
            64 + vars
                .iter()
                .map(|(k, v)| 40 + k.as_str().len() as u64 + v.approx_heap_bytes(&mut seen) as u64)
                .sum::<u64>()
        })
        .sum();
    let session_detail = if ss.sessions.persists_by_serialization() {
        "stored outside the process".to_string()
    } else {
        format!("{} session{}", sessions.len(), if sessions.len() == 1 { "" } else { "s" })
    };
    out.push(MemoryPot {
        parts: Vec::new(),
        name: "Sessions".to_string(),
        bytes: session_bytes,
        detail: session_detail,
    });

    let (cache_n, cache_bytes) = {
        let c = ss.object_cache.read();
        let b: u64 = c
            .iter()
            .map(|(k, (v, _))| 64 + k.len() as u64 + v.approx_heap_bytes(&mut seen) as u64)
            .sum();
        (c.len(), b)
    };
    out.push(MemoryPot {
        parts: Vec::new(),
        name: "Object cache (cachePut)".to_string(),
        bytes: cache_bytes,
        detail: format!("{} entries", cache_n),
    });


    // The engine's own lookup caches (paths it has resolved). Small per entry;
    // their sizes are the key and value strings plus table overhead.
    let mut lookups = 0u64;
    let mut lookup_n = 0usize;
    {
        let c = ss.canonicalize_cache.read();
        lookup_n += c.len();
        lookups += c.iter().map(|(k, v)| kv_bytes(k, v.as_deref().unwrap_or(""))).sum::<u64>();
    }
    {
        let c = ss.exists_cache.read();
        lookup_n += c.len();
        lookups += c.keys().map(|k| kv_bytes(k, "") + 16).sum::<u64>();
    }
    {
        let c = ss.custom_tag_path_cache.read();
        lookup_n += c.len();
        lookups += c.iter().map(|((a, b), v)| kv_bytes(a, v) + b.len() as u64).sum::<u64>();
    }
    {
        let c = ss.component_path_cache.read();
        lookup_n += c.len();
        lookups += c.len() as u64 * 192;
    }
    {
        let c = ss.dir_fold_cache.read();
        lookup_n += c.len();
        lookups += c.keys().map(|k| kv_bytes(k, "") + 128).sum::<u64>();
    }
    out.push(MemoryPot {
        parts: Vec::new(),
        name: "Engine lookup caches".to_string(),
        bytes: lookups,
        detail: format!("{} entries", lookup_n),
    });

    // Interned identifier names. Counted here rather than folded into the
    // lookup caches: the interner is never pruned, so it grows with the
    // distinct identifiers the application's code uses and is worth seeing on
    // its own.
    out.push(MemoryPot {
        parts: Vec::new(),
        name: "Interned names".to_string(),
        bytes: cfml_common::name::Name::interned_bytes(),
        detail: format!("{} names", cfml_common::name::Name::interned_count()),
    });

    // The collector's CROSS-REQUEST survivor table: weak handles to every
    // container that outlived the request that created it. Its own memory, not
    // the containers'. Per-request logs are thread-local and cannot be summed
    // from here, so they stay in the remainder below.
    let (gc_n, gc_bytes) = cfml_common::cycle_gc::persistent_set_bytes();
    out.push(MemoryPot {
        parts: Vec::new(),
        name: "Collector survivor table".to_string(),
        bytes: gc_bytes,
        detail: format!("{} tracked containers", gc_n),
    });

    // Compiled regular expressions: the pattern strings and each automaton as
    // measured when it was built. The lazy match caches are not in it. See
    // `cfml_stdlib::builtins` for the cache itself, which registers its census
    // through `container_size`.
    let (re_n, re_bytes) = cfml_common::container_size::regex_cache_census();
    out.push(MemoryPot {
        parts: Vec::new(),
        name: "Regex cache".to_string(),
        bytes: re_bytes,
        detail: format!(
            "{} patterns, each automaton measured as it was compiled; the match caches they grow in use are in Other",
            re_n
        ),
    });

    out
}

/// A pot's breakdown as a tree while it is being sized: an application-scope
/// key and the members that make it up.
struct PartNode {
    name: PartName,
    bytes: u64,
    /// Members of a struct, component instance or array; `0` for anything
    /// else, and for a container whose members were not kept.
    members: usize,
    /// The largest [`PART_ROWS`] members, largest first.
    kids: Vec<PartNode>,
    /// The members past those: how many, and their bytes together.
    rest: (usize, u64),
}

/// A part's name, kept as cheaply as it was found and only written out for
/// the rows that are shown: the walk names every member of the application
/// scope, and shows a few hundred.
enum PartName {
    Top(String),
    /// A struct key, or a component's `this.` / `variables.` member.
    Member(&'static str, cfml_common::key::Key),
    /// A 1-based array position.
    Index(usize),
}

impl PartName {
    fn render(&self) -> String {
        match self {
            PartName::Top(s) => s.clone(),
            PartName::Member(prefix, k) => format!("{}{}", prefix, k.as_str()),
            PartName::Index(i) => format!("[{}]", i),
        }
    }
}

/// A part's members are kept by the walk when it is this large. A DI
/// container holds nearly everything under one key (`wireBox`) and buries it
/// dozens of levels down (registry, mapping, constructor arguments, the
/// service, its dependencies), so the weight has to stay followable to
/// wherever it is.
const PART_KEEP_BYTES: u64 = 16 * 1024;
/// Members are always SHOWN this far below a key...
const PART_FULL_DEPTH: u8 = 2;
/// ...and below that for a part holding this share of the pot (a fiftieth).
/// The walk cannot apply it, not knowing the total until it ends, so it keeps
/// by [`PART_KEEP_BYTES`] and the rows are cut to this afterwards. Showing
/// every small service's members made thousands of rows and megabytes of
/// markup on a Preside application.
const PART_SHOW_SHARE: u64 = 50;
/// The walk stops naming members here; deeper is sized, not broken down.
const PART_MAX_DEPTH: u8 = 40;
/// Rows shown under any one parent, largest first; the rest are summed into
/// one closing row.
const PART_ROWS: usize = 20;
/// Rows a breakdown may emit in all, so a pathological graph cannot make the
/// footer enormous.
const PART_MAX_ROWS: usize = 1500;

/// Size `v` exactly as `CfmlValue::approx_heap_bytes` does (same `seen`, so a
/// shared store is still counted once, under whoever reaches it first), keeping
/// the per-member sizes. It is the same walk the pot already made; the
/// breakdown costs its bookkeeping, which is pruned on the way back up: each
/// container keeps its largest [`PART_ROWS`] members, and only a container of
/// [`PART_KEEP_BYTES`] keeps any.
fn part_node(v: &CfmlValue, name: PartName, depth: u8, seen: &mut HashSet<usize>) -> PartNode {
    use cfml_common::container_size::ARRAY_BASE;
    let leaf = |name: PartName, bytes: u64| PartNode { name, bytes, members: 0, kids: Vec::new(), rest: (0, 0) };
    if depth >= PART_MAX_DEPTH {
        return leaf(name, v.approx_heap_bytes(seen) as u64);
    }
    fn struct_members(
        st: &cfml_common::dynamic::CfmlStruct,
        prefix: &'static str,
        depth: u8,
        seen: &mut HashSet<usize>,
        kids: &mut Vec<PartNode>,
    ) -> u64 {
        use cfml_common::container_size::{STRUCT_BASE, STRUCT_ENTRY};
        if !seen.insert(st.backing_ptr()) {
            return 0;
        }
        let entries: Vec<(cfml_common::key::Key, CfmlValue)> =
            st.with_read(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
        let mut bytes = (STRUCT_BASE + entries.len() * STRUCT_ENTRY) as u64;
        for (k, child) in entries {
            let key_len = k.as_str().len() as u64;
            let kid = part_node(&child, PartName::Member(prefix, k), depth + 1, seen);
            bytes += key_len + kid.bytes;
            kids.push(kid);
        }
        bytes
    }
    let mut kids = Vec::new();
    let bytes = match v {
        CfmlValue::Struct(st) => struct_members(st, "", depth, seen, &mut kids),
        CfmlValue::Array(a) => {
            if !seen.insert(a.backing_ptr()) {
                0
            } else {
                let items: Vec<CfmlValue> = a.with_read(|v| v.to_vec());
                let mut bytes = cfml_common::container_size::array_bytes(items.len());
                for (i, child) in items.iter().enumerate() {
                    let kid = part_node(child, PartName::Index(i + 1), depth + 1, seen);
                    bytes += kid.bytes;
                    kids.push(kid);
                }
                bytes
            }
        }
        #[cfg(feature = "component-instance")]
        CfmlValue::Instance(inst) => {
            let p = Arc::as_ptr(inst) as *const () as usize;
            if !seen.insert(p) {
                0
            } else if let Some(g) = inst.try_read() {
                let (pub_m, priv_m) = (g.public_map_handle(), g.private_map_handle());
                drop(g);
                ARRAY_BASE as u64
                    + struct_members(&pub_m, "this.", depth, seen, &mut kids)
                    + struct_members(&priv_m, "variables.", depth, seen, &mut kids)
            } else {
                // Locked by a running request: sized as a bare handle, as
                // `approx_heap_bytes` does.
                ARRAY_BASE as u64
            }
        }
        other => other.approx_heap_bytes(seen) as u64,
    };
    if kids.is_empty() || bytes < PART_KEEP_BYTES {
        return leaf(name, bytes);
    }
    let members = kids.len();
    kids.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    let rest = if kids.len() > PART_ROWS {
        let cut = kids.split_off(PART_ROWS);
        (cut.len(), cut.iter().map(|n| n.bytes).sum())
    } else {
        (0, 0)
    };
    PartNode { name, bytes, members, kids, rest }
}

/// The tree as display rows, depth-first: every top-level key (up to
/// [`PART_ROWS`], so the rows agree with the key count beside the pot), each
/// followed by the members kept for it. A row says how many members it has
/// exactly when they follow it, so a count always comes with a `+`.
fn flatten_parts(mut top: Vec<PartNode>, pot_bytes: u64) -> Vec<MemoryPart> {
    fn push_all(
        nodes: Vec<PartNode>,
        rest: (usize, u64),
        depth: u8,
        floor: u64,
        what: &str,
        out: &mut Vec<MemoryPart>,
    ) {
        for n in nodes {
            let open = !n.kids.is_empty()
                && (depth < PART_FULL_DEPTH || n.bytes >= floor)
                && out.len() < PART_MAX_ROWS;
            out.push(MemoryPart {
                depth,
                name: n.name.render(),
                bytes: n.bytes,
                // A registry of 500 small entries reads very differently from
                // one large one.
                detail: if open { format!("{} members", n.members) } else { String::new() },
            });
            if open {
                push_all(n.kids, n.rest, depth + 1, floor, "members", out);
            }
        }
        if rest.0 > 0 {
            out.push(MemoryPart {
                depth,
                name: format!("{} more {}", rest.0, what),
                bytes: rest.1,
                detail: String::new(),
            });
        }
    }
    top.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    let rest = if top.len() > PART_ROWS {
        let cut = top.split_off(PART_ROWS);
        (cut.len(), cut.iter().map(|n| n.bytes).sum())
    } else {
        (0, 0)
    };
    let mut out = Vec::new();
    push_all(top, rest, 0, (pot_bytes / PART_SHOW_SHARE).max(1), "keys", &mut out);
    out
}
