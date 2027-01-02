//! Coverage in the CLI (the `coverage` feature): `RUSTCFML_COVERAGE`, the report file,
//! `coverage.enabled`, and the hooks that tie a request or a thread to the recorder.
//!
//! `coverage_off.rs` has the same functions for a build without the feature.

use std::sync::OnceLock;

/// Where the report goes, remembered for [`write_pending`] (`exit` writes it before leaving).
static COVERAGE_OUT: OnceLock<String> = OnceLock::new();

pub(crate) fn remember(out: &str) {
    let _ = COVERAGE_OUT.set(out.to_string());
}

/// Write the report if one was asked for.
pub(crate) fn write_pending() {
    if let Some(out) = COVERAGE_OUT.get() {
        write(out);
    }
}

/// `coverage.enabled` in the configuration switches coverage on for the process
/// (as `RUSTCFML_COVERAGE` does, without a report file): files compiled from now
/// on carry probes, and the lucee-coverage provider API exists. Called wherever a
/// configuration is applied, before any CFML is compiled.
pub(crate) fn apply_config(cfconfig: &cfml_config::RustCfmlConfig) {
    if cfconfig.coverage.enabled {
        cfml_coverage::enable();
    }
}

/// `RUSTCFML_COVERAGE=<file>` turns coverage recording on and names the report
/// file. The report is JSON, whatever the file name: a name that asks for another
/// format (`.xml`, `.info`, `.lcov`: Cobertura and LCOV are not written) is
/// refused at start rather than filled with JSON. The report is
/// written when the process ends and, for a server that never ends, once a
/// second while the counts are changing.
pub(crate) fn start() -> Option<String> {
    let out = std::env::var("RUSTCFML_COVERAGE").ok().filter(|v| !v.is_empty())?;
    let lower = out.to_ascii_lowercase();
    if [".xml", ".info", ".lcov"].iter().any(|e| lower.ends_with(e)) {
        eprintln!(
            "RUSTCFML_COVERAGE={out}: only the JSON report is written (Cobertura and LCOV are not); \
             name the file with another extension (e.g. coverage.json) and convert it if a tool needs XML or LCOV"
        );
        std::process::exit(2);
    }
    cfml_coverage::enable();
    let background = out.clone();
    std::thread::spawn(move || {
        let mut last = String::new();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            if let Some(now) = render() {
                if now != last {
                    let _ = replace(&background, &now);
                    last = now;
                }
            }
        }
    });
    Some(out)
}

/// The report, or `None` while nothing has been compiled: a process that only printed its
/// version must not replace an earlier report with an empty one.
fn render() -> Option<String> {
    (!cfml_coverage::is_empty()).then(cfml_coverage::report_json)
}

/// Write `contents` so that a reader sees the old report or the new one, never a part: to a
/// sibling file, then renamed over `out`. A name that is not a plain file (`/dev/stdout`, a
/// pipe, a link) is written through, since a rename would replace it.
fn replace(out: &str, contents: &str) -> std::io::Result<()> {
    if std::fs::symlink_metadata(out).is_ok_and(|m| !m.is_file()) {
        return std::fs::write(out, contents);
    }
    let next = format!("{out}.{}.tmp", std::process::id());
    std::fs::write(&next, contents)?;
    std::fs::rename(&next, out).inspect_err(|_| {
        let _ = std::fs::remove_file(&next);
    })
}

pub(crate) fn write(out: &str) {
    if let Some(report) = render() {
        if let Err(e) = replace(out, &report) {
            eprintln!("coverage: cannot write {out}: {e}");
        }
    }
}

/// `--warm` fills the bytecode cache, which never holds code compiled for coverage: refuse
/// rather than report a success that wrote nothing.
pub(crate) fn refuse_warm() {
    if cfml_coverage::enabled() {
        eprintln!("error: --warm cannot run with coverage on (code compiled for coverage is not cached); unset RUSTCFML_COVERAGE");
        std::process::exit(2);
    }
}


/// What a thread started by `cfthread` / a schedule runs is counted for the request that started
/// it (if one is open).
pub(crate) fn adopt_thread(seed: &cfml_vm::ThreadSeed) -> Option<cfml_coverage::TaskGuard> {
    seed.cov_request.clone().and_then(cfml_coverage::adopt_request)
}

/// Per-request coverage: a request of its own in the automatic mode, and a `beginRequest` left
/// open ends with the request (free when coverage is not enabled).
pub(crate) fn request_scope() -> Option<cfml_coverage::RequestScope> {
    cfml_coverage::request_scope()
}

/// A compiler that registers the sites of `source_file` (with the CRC of the bytes it reads).
pub(crate) fn compiler_for(source_file: Option<&str>) -> cfml_codegen::compiler::CfmlCompiler {
    if let Some(f) = source_file {
        if cfml_coverage::enabled() {
            cfml_coverage::set_compile_crc_if_unset(|| std::fs::read(f).ok().map(|b| cfml_coverage::crc32(&b)));
        }
    }
    cfml_codegen::compiler::CfmlCompiler::new().with_coverage_path(source_file)
}
