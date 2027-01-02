//! The branch-coverage provider contract of lucee-coverage, served by this
//! engine's own recorder (`cfml_coverage`).
//!
//! Two halves, as on Lucee:
//!
//! * the RUN-TIME surface, `createObject("java", "io.github.xdecock.luceecoverage.Coverage")`
//!   with `start()` / `stop()`: this shim;
//! * the ANALYSIS surface, the component `luceecoverage.Coverage` (`init`,
//!   `capabilities`, `lines`, `branches`, `getBranchesNotMeasured`,
//!   `partialLines`, and the engine recorder profile: `fileHits`, `recompile`,
//!   `unmeasuredFiles`): `cfml/luceecoverage/Coverage.cfc`, embedded in the
//!   binary and mapped at `/luceecoverage` (see [`builtin_mapping_dir`]), which
//!   forwards to the same shim's analysis methods.
//!
//! Decisions: `if` / `else if` / `else`, `switch`, loops, `catch`, and the decisions inside
//! expressions (`&&` / `and`, `||` / `or`, `?:` ternary, `?:` / `??` elvis), with spans.
//! See docs/coverage.md.

use super::*;
use crate::shim_util::shim;
use cfml_coverage::{self as coverage, FileReport, FileView};

pub(crate) const COVERAGE_CLASS: &str = "io.github.xdecock.luceecoverage.coverage";
pub(crate) const PAGE_ERROR: &str = "lucee.coverage.page";

/// The analysis component, shipped in the binary.
const COVERAGE_CFC: &str = include_str!("../../../cfml/luceecoverage/Coverage.cfc");

/// The provider exists only when coverage was enabled by configuration
/// (`coverage.enabled`, `RUSTCFML_COVERAGE`), and never in sandbox mode: its
/// analysis reads source files by path and the component is written to the
/// temp directory, neither of which a sandbox allows. Otherwise the class is as
/// unknown as any other Java class and `/luceecoverage` does not resolve.
pub(crate) fn available(sandboxed: bool) -> bool {
    coverage::provider_enabled() && !sandboxed && !cfml_common::host_policy::is_sandboxed()
}

pub(crate) fn handles(class_lower: &str) -> bool {
    class_lower == COVERAGE_CLASS
}

pub(crate) fn make_static() -> CfmlValue {
    ensure_files();
    CfmlValue::strukt(shim("io.github.xdecock.luceecoverage.Coverage"))
}

/// The directory `/luceecoverage` is mapped at: private to this process, under the temp dir.
///
/// The component in it is executed as CFML, and the temp directory is shared with every other user
/// of the machine. A name derived only from the version and the content (what this used to be) can
/// be created beforehand by someone else, who then owns the directory and can swap `Coverage.cfc`
/// between the write and the load. So the name carries the process id and a per-process nonce, and
/// [`ensure_files`] creates the directory itself (failing if the name exists) with mode 0700.
/// Pure: nothing is written until [`ensure_files`]; the same path is returned for the whole process.
pub(crate) fn builtin_mapping_dir() -> String {
    static DIR: OnceLock<String> = OnceLock::new();
    DIR.get_or_init(|| {
        let tag = coverage::crc32(COVERAGE_CFC.as_bytes());
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir()
            .join(format!(
                "rustcfml-builtin-{}-{:08x}-{}-{:x}",
                env!("CARGO_PKG_VERSION"),
                tag,
                std::process::id(),
                nonce
            ))
            .join("luceecoverage")
            .to_string_lossy()
            .to_string()
    })
    .clone()
}

/// Create `dir` and its missing parents, each new one private to the owner (0700 on Unix). The
/// first component that exists already is an error for the LAST one: the leaf must be ours.
fn create_private_dirs(dir: &std::path::Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    if let Some(parent) = dir.parent() {
        // The parent carries the unique name: it must not exist either.
        builder.create(parent)?;
    }
    builder.create(dir)
}

/// Write `Coverage.cfc` into [`builtin_mapping_dir`], once per process, the first
/// time something asks for the coverage provider (the Java class, or a component
/// path under `luceecoverage.`). When it cannot be written (a read-only file
/// system, wasm) the component does not resolve, and an application can map the
/// `cfml/` folder of the source tree itself.
pub(crate) fn ensure_files() {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        let dir = std::path::PathBuf::from(builtin_mapping_dir());
        let _ = (|| -> std::io::Result<()> {
            create_private_dirs(&dir)?;
            // `create_new`: never follows or replaces something already at that name.
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join("Coverage.cfc"))?;
            f.write_all(COVERAGE_CFC.as_bytes())
        })();
    });
}

fn s(v: impl Into<String>) -> CfmlValue {
    CfmlValue::string(v.into())
}

fn map(entries: Vec<(&str, CfmlValue)>) -> CfmlValue {
    let mut m = ValueMap::default();
    for (k, v) in entries {
        m.insert(k.to_string(), v);
    }
    CfmlValue::strukt(m)
}

/// What the provider can answer, and what it cannot. Every value is true of this
/// engine; see docs/coverage.md for why each one is what it is.
fn capabilities() -> CfmlValue {
    map(vec![
        ("apiVersion", CfmlValue::Int(1)),
        // The engine parses sources (it is its own front-end): branches(path) is meaningful.
        ("branches", CfmlValue::Bool(true)),
        // And / or / ternary / elvis are decisions: probes at the short-circuit and conditional
        // points of every compiled expression (see docs/coverage.md, "Expression decisions").
        ("expressions", CfmlValue::Bool(true)),
        // Expression decisions carry spans (operands, results), completed against the source.
        ("spans", CfmlValue::Bool(true)),
        // The engine recorder profile: fileHits() keys statements by START offset, in code
        // points; recompile() drops a file's recording and its cached compilation.
        ("offsets", CfmlValue::Bool(true)),
        ("offsetUnit", s("codepoint")),
        ("recorderProfile", s("engine")),
        ("fileHits", CfmlValue::Bool(true)),
        ("recompile", CfmlValue::Bool(true)),
        // partialLines() is computed from the statement counts (see `coverage::partial_lines`).
        ("partialLines", CfmlValue::Bool(true)),
        // Statement probes count every execution (a mutex per hit), never approximately.
        ("exactCounts", CfmlValue::Bool(true)),
        ("recorder", s("ok")),
        // Per-request coverage: beginRequest / endRequest / releaseRequest (explicit) and
        // perRequestAuto (every request of the server or the CLI is one), see docs/coverage.md.
        ("perRequest", CfmlValue::Bool(true)),
        ("perRequestAuto", CfmlValue::Bool(true)),
        ("limits", CfmlValue::array(vec![])),
        // How this engine behaves (contract 10.7 / 10.8 P4), sorted: no argument default is a
        // statement, constant or expression (`= []` / `= {}` included: Lucee's newer agent logs the
        // expression ones, this engine none); a script do / while is not a loop decision; `import`
        // and `property` are not statements the recorder counts.
        ("quirks", CfmlValue::array(vec![s("default-arguments-unlogged"), s("do-while-not-a-decision"), s("import-unlogged")])),
        // The position quirks of THIS engine's AST (contract v2 3.7), present because `branches` is true
        // (our AST is always available; the field is omitted only when `branches` is false), stated directly because the
        // engine owns its parser: only the words that are true of the tree astFromString /
        // astFromPath return (probes and evidence in docs/coverage.md, "AST quirks"), sorted:
        //  - ast-else-if-spans-chain: the nested IfStatement of an `else if` starts at its `else` (kept);
        //  - ast-lowered-tag-shares-extent: a script-form tag that is still lowered (transaction, mail, query,
        //    http, zip, invoke, storedproc, loop; param, lock, savecontent, setting, thread, abort, exit and the
        //    other call-shaped tag statements are `CFMLTag` nodes now) reads as synthetic nodes with the tag's extent;
        //  - ast-node-without-position: a BlockStatement, a callee MemberExpression and its property
        //    Identifier, a catch parameter, a tag-mode Attribute and the value of a bare attribute carry no
        //    start / end;
        //  - ast-update-expression-node: `x++`, `x--`, `++x` and `--x` are an `UpdateExpression` node
        //    (`operator`, `prefix`); Lucee 7.0 reports a `UnaryExpression`, 7.1 / 8.0 an `UpdateExpression`.
        // False here: the nine others, `ast-unary-plus-without-node` since a unary plus is a positioned node.
        (
            "astQuirks",
            CfmlValue::array(vec![
                s("ast-else-if-spans-chain"),
                s("ast-lowered-tag-shares-extent"),
                s("ast-node-without-position"),
                s("ast-update-expression-node"),
            ]),
        ),
        ("parser", s("engine")),
        ("analysis", s("native")),
        // The engine has astFromPath() (the analysis itself reads the compiler's own sites).
        ("astFromPath", CfmlValue::Bool(true)),
        ("version", s(env!("CARGO_PKG_VERSION"))),
        ("engine", s("rustcfml")),
        ("lucee", s("")),
    ])
}

fn page_error(path: &str, why: &str) -> CfmlError {
    CfmlError::new(
        format!("Page [{path}] cannot be loaded for coverage: {why}"),
        CfmlErrorType::Custom(PAGE_ERROR.to_string()),
    )
}

/// What a path resolves to for the analysis.
enum Resolved {
    Report(FileReport),
    /// Changed since it was measured.
    Stale,
    /// Does not compile; the message says why.
    CompileError(String),
    /// No such file.
    Missing,
}

impl CfmlVirtualMachine {
    /// The recorded figures of `path`, compiling the page first when nothing
    /// ran it (so a file that never ran still lists its executable lines).
    fn coverage_resolve(&self, path: &str) -> Resolved {
        self.coverage_resolve_as(path, false, None).0
    }

    /// [`Self::coverage_resolve`] for the request `id` (the figures that request recorded), or
    /// the global ones when `id` is empty.
    fn coverage_resolve_for(&self, path: &str, id: &str) -> Resolved {
        self.coverage_resolve_as(path, false, (!id.is_empty()).then_some(id)).0
    }

    /// [`Self::coverage_resolve`], and the CRC-32 of the raw bytes read. `current`: a file
    /// that ran as other source is answered from the current source's own compile instead of
    /// `Stale` (what `fileHits` wants).
    fn coverage_resolve_as(&self, path: &str, current: bool, request: Option<&str>) -> (Resolved, u32) {
        let Ok(bytes) = self.vfs.read(path) else { return (Resolved::Missing, 0) };
        let crc = coverage::crc32(&bytes);
        let view = |p: &str| match request {
            Some(id) => coverage::view_of_request(p, crc, id),
            None if current => coverage::view_current(p, crc),
            None => coverage::view_of(p, crc),
        };
        let r = match view(path) {
            FileView::Measured(r) => Resolved::Report(r),
            FileView::Stale => Resolved::Stale,
            FileView::Unseen => {
                // No cache and no disk cache: the program is built to be read, not run.
                let compiled = coverage::with_analysis_compile(crc, || compile_file_cached_flagged(path, None, &*self.vfs, None));
                if let Err(e) = compiled {
                    return (Resolved::CompileError(e.message.clone()), crc);
                }
                match view(path) {
                    FileView::Measured(r) => Resolved::Report(r),
                    // A file with nothing executable registers nothing: still a page.
                    _ => Resolved::Report(FileReport { path: path.to_string(), ..Default::default() }),
                }
            }
        };
        (r, crc)
    }

    /// `recompile( path )`: forget what was recorded for the file and make the next load read
    /// it from disk. Returns whether anything was dropped.
    fn coverage_recompile_one(&mut self, path: &str) -> bool {
        let canon = self.vfs.canonicalize(path).ok();
        let mut dropped = coverage::forget_file(path) > 0;
        if let Some(c) = &canon {
            dropped |= coverage::forget_file(c) > 0;
        }
        // The caches a load goes through: this request's freshness memo and canonical-path
        // memos, the shared bytecode cache (by exact spelling, then by canonical identity,
        // which is what a `--production` server trusts without an mtime check).
        self.invalidate_written_file_caches(path, canon.as_deref());
        if let Some(ss) = self.server_state.as_ref() {
            let target = canon.as_deref().unwrap_or(path);
            dropped |= ss.bytecode_cache.invalidate_file(target, &*self.vfs) > 0;
            dropped |= ss.bytecode_cache.invalidate_file(path, &*self.vfs) > 0;
        }
        // The CLI's stand-in for the class cache (a served VM generation-checks its own).
        self.local_class_metadata.retain(|(src, _), _| src != path && Some(src.as_str()) != canon.as_deref());
        dropped
    }

    pub(crate) fn dispatch_coverage_provider(&mut self, method: &str, args: Vec<CfmlValue>) -> CfmlResult {
        let path = || args.first().map(|v| v.as_string()).unwrap_or_default();
        // The four per-file calls take the id of a request as an optional last argument.
        let request = || args.get(1).map(|v| v.as_string()).unwrap_or_default();
        match method {
            "start" => {
                coverage::start();
                Ok(CfmlValue::Null)
            }
            "stop" => {
                coverage::stop();
                Ok(CfmlValue::Null)
            }
            // Clear the counts, keep recording as it was.
            "reset" => {
                coverage::reset();
                Ok(CfmlValue::Null)
            }
            // The expression probes always count (they are part of the compiled code).
            "countsjumps" => Ok(CfmlValue::Bool(true)),
            "capabilities" => Ok(capabilities()),
            "filehits" => {
                let p = path();
                let (resolved, crc) = self.coverage_resolve_as(&p, true, None);
                match resolved {
                    Resolved::Report(r) => {
                        let mut offsets = ValueMap::default();
                        for (offset, hits) in coverage::file_hits(&r) {
                            offsets.insert(offset.to_string(), CfmlValue::Int(hits as i64));
                        }
                        // `lines` (contract 6, additive): the engine's own per-line figures, from the SAME
                        // report as `offsets`, so the two always agree; `{}` when nothing is instrumented.
                        let mut lines = ValueMap::default();
                        if !r.statements.is_empty() {
                            for (line, hits) in coverage::file_lines(&r) {
                                lines.insert(line.to_string(), CfmlValue::Int(hits as i64));
                            }
                        }
                        Ok(map(vec![
                            ("offsets", CfmlValue::strukt(offsets)),
                            ("lines", CfmlValue::strukt(lines)),
                            ("crc32", s(format!("{crc:08x}"))),
                            ("instrumented", CfmlValue::Bool(!r.statements.is_empty())),
                        ]))
                    }
                    Resolved::Stale => Err(page_error(&p, "the file changed while it was read")),
                    Resolved::CompileError(why) => Err(page_error(&p, &why)),
                    Resolved::Missing => Err(page_error(&p, "no such file")),
                }
            }
            // Drop the recording and the cached compilation of one file or several, so the
            // next load reads the disk. How many files had anything to drop.
            "recompile" => {
                let paths: Vec<String> = match args.first() {
                    Some(CfmlValue::Array(a)) => a.iter().map(|v| v.as_string()).collect(),
                    Some(v) => vec![v.as_string()],
                    None => vec![],
                };
                let mut n = 0;
                let mut seen: Vec<String> = Vec::new();
                for p in paths {
                    let key = self.vfs.canonicalize(&p).unwrap_or_else(|_| p.clone());
                    if seen.contains(&key) {
                        continue;
                    }
                    seen.push(key);
                    if self.coverage_recompile_one(&p) {
                        n += 1;
                    }
                }
                Ok(CfmlValue::Int(n))
            }
            "unmeasuredfiles" => Ok(CfmlValue::array(coverage::unmeasured_files().into_iter().map(CfmlValue::string).collect())),
            "lines" => {
                let p = path();
                match self.coverage_resolve_for(&p, &request()) {
                    Resolved::Report(r) => {
                        let mut m = ValueMap::default();
                        for (line, hits) in coverage::file_lines(&r) {
                            m.insert(line.to_string(), CfmlValue::Int(hits as i64));
                        }
                        Ok(CfmlValue::strukt(m))
                    }
                    // Counts of other source: zeros here would be invented, and the
                    // page "cannot be loaded" as it was measured.
                    Resolved::Stale => Err(page_error(&p, "the file changed since it was measured")),
                    Resolved::CompileError(why) => Err(page_error(&p, &why)),
                    Resolved::Missing => Err(page_error(&p, "no such file")),
                }
            }
            "branches" => {
                let p = path();
                let Resolved::Report(r) = self.coverage_resolve_for(&p, &request()) else {
                    return Ok(CfmlValue::array(vec![]));
                };
                let mut decisions = coverage::file_decisions(&r);
                if decisions.iter().any(|d| coverage::is_expression_decision(d.kind)) {
                    // The spans and conditions of expression decisions are completed against the
                    // source (enclosing brackets, blanks): code points, BOM not counted.
                    if let Ok(bytes) = self.vfs.read(&p) {
                        let text = String::from_utf8_lossy(&bytes);
                        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
                        let chars: Vec<char> = text.chars().collect();
                        coverage::complete_decisions(&mut decisions, &chars);
                    }
                }
                let at = |p: coverage::Pos| {
                    map(vec![
                        ("line", CfmlValue::Int(p.line as i64)),
                        ("column", CfmlValue::Int(p.column as i64 + 1)),
                        ("offset", CfmlValue::Int(p.offset as i64)),
                    ])
                };
                let out = decisions
                    .into_iter()
                    .map(|d| {
                        let arms = d
                            .arms
                            .iter()
                            .map(|a| {
                                map(vec![
                                    ("label", s(a.label)),
                                    ("hits", CfmlValue::Int(a.hits as i64)),
                                    ("measurable", CfmlValue::Bool(a.measurable)),
                                ])
                            })
                            .collect();
                        let spans = d
                            .spans
                            .iter()
                            .map(|sp| {
                                let mut e = vec![("from", at(sp.from)), ("to", at(sp.to)), ("hits", CfmlValue::Int(sp.hits as i64))];
                                if let Some(arm) = sp.arm {
                                    e.push(("arm", s(arm)));
                                }
                                map(e)
                            })
                            .collect();
                        let mut entries = vec![
                            ("kind", s(d.kind)),
                            ("line", CfmlValue::Int(d.line as i64)),
                            ("reached", CfmlValue::Int(d.reached)),
                            ("arms", CfmlValue::array(arms)),
                            ("spans", CfmlValue::array(spans)),
                        ];
                        if let Some((from, to)) = d.condition {
                            // Lines and columns 1-based, offsets 0-based code points, `to` exclusive
                            // (the recorder keeps columns 0-based).
                            entries.push(("condition", map(vec![("from", at(from)), ("to", at(to))])));
                        }
                        map(entries)
                    })
                    .collect();
                Ok(CfmlValue::array(out))
            }
            // What the analysis dropped. This engine drops nothing silently: it
            // measures every statement decision it has a site for, and says so
            // when a whole file cannot be read.
            "getbranchesnotmeasured" => {
                let reason = match self.coverage_resolve_for(&path(), &request()) {
                    Resolved::CompileError(_) => Some("compile-error"),
                    // Counts of other source (contract 10.8 P1): the file is listed, line 1
                    // standing for the file; branches() and partialLines() answer [].
                    Resolved::Stale => Some("stale-source"),
                    _ => None,
                };
                let v = reason.map(|r| vec![map(vec![("line", CfmlValue::Int(1)), ("reason", s(r))])]).unwrap_or_default();
                Ok(CfmlValue::array(v))
            }
            // Lines with two or more statements, some run and some never. `[]` for a file that
            // cannot be analysed or changed since it was measured: nothing is claimed.
            "partiallines" => {
                let Resolved::Report(r) = self.coverage_resolve_for(&path(), &request()) else {
                    return Ok(CfmlValue::array(vec![]));
                };
                let out = coverage::partial_lines(&r)
                    .into_iter()
                    .map(|p| {
                        map(vec![
                            ("line", CfmlValue::Int(p.line as i64)),
                            ("reason", s("statements-not-run")),
                            ("statements", CfmlValue::Int(p.statements as i64)),
                            ("notRun", CfmlValue::Int(p.not_run as i64)),
                        ])
                    })
                    .collect();
                Ok(CfmlValue::array(out))
            }
            // ---- per-request coverage (contract 10.6) ----
            // Open the request `id` on this thread; what it runs is counted for it until `endRequest`.
            "beginrequest" => match coverage::begin_request(&path()) {
                Ok(()) => Ok(CfmlValue::Null),
                Err(why) => Err(CfmlError::runtime(format!("Coverage.beginRequest(): {why}"))),
            },
            // Folds the request into the global counts and keeps its report. false: unknown id.
            "endrequest" => Ok(CfmlValue::Bool(coverage::end_request(&path()))),
            // Frees the report of a finished request. Idempotent; an unknown id is a no-op.
            "releaserequest" => {
                coverage::release_request(&path());
                Ok(CfmlValue::Null)
            }
            "currentrequest" => Ok(s(coverage::current_request())),
            "requests" | "requestids" => Ok(CfmlValue::array(coverage::request_ids().into_iter().map(CfmlValue::string).collect())),
            "requestrunning" => Ok(CfmlValue::Bool(coverage::request_running(&path()))),
            "requestsrunning" => Ok(CfmlValue::Int(coverage::requests_running() as i64)),
            "perrequestauto" => {
                coverage::set_per_request_auto(args.first().map(|v| v.is_true()).unwrap_or(false));
                Ok(CfmlValue::Null)
            }
            "liveglobalread" => {
                coverage::set_live_global_read(args.first().map(|v| v.is_true()).unwrap_or(false));
                Ok(CfmlValue::Null)
            }
            other => Err(CfmlError::runtime(format!("io.github.xdecock.luceecoverage.Coverage.{other}() is not supported by RustCFML"))),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// The directory the component is loaded from must be one this process created, private to it:
    /// a directory someone else prepared under the old, predictable name must neither be used nor
    /// have its contents replaced.
    #[test]
    fn the_component_is_written_to_a_private_directory_not_a_predictable_one() {
        let tag = coverage::crc32(COVERAGE_CFC.as_bytes());
        let predictable = std::env::temp_dir()
            .join(format!("rustcfml-builtin-{}-{:08x}", env!("CARGO_PKG_VERSION"), tag))
            .join("luceecoverage");
        std::fs::create_dir_all(&predictable).unwrap();
        let planted = predictable.join("Coverage.cfc");
        std::fs::write(&planted, "component { /* planted by someone else */ }").unwrap();

        ensure_files();
        let used = std::path::PathBuf::from(builtin_mapping_dir());
        assert_ne!(used, predictable, "the mapping uses the predictable directory");
        assert_eq!(std::fs::read_to_string(used.join("Coverage.cfc")).unwrap(), COVERAGE_CFC);
        assert_eq!(std::fs::metadata(&used).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(
            std::fs::metadata(used.parent().unwrap()).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::read_to_string(&planted).unwrap(),
            "component { /* planted by someone else */ }",
            "a file that is not ours was touched"
        );
        let _ = std::fs::remove_dir_all(predictable.parent().unwrap());
        let _ = std::fs::remove_dir_all(used.parent().unwrap());
    }
}
