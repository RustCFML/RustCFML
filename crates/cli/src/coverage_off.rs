//! Coverage in a build WITHOUT the `coverage` feature.
//!
//! Nothing here records anything, and nothing here pretends to: asking for coverage
//! (`RUSTCFML_COVERAGE`, or `coverage.enabled` in a configuration) stops the process with an
//! error that names the missing feature. The other entry points have nothing to do (there is no
//! recorder to tell about a request or a thread) and are empty.

/// The one message every refusal carries.
const MISSING: &str = "this RustCFML binary was built without the `coverage` cargo feature, so it cannot measure coverage \
(build it with `cargo build --release -p rustcfml-cli --features coverage`)";

pub(crate) fn remember(_out: &str) {}

pub(crate) fn write_pending() {}

pub(crate) fn write(_out: &str) {}

pub(crate) fn refuse_warm() {}

/// `RUSTCFML_COVERAGE` asks for a report this build cannot produce: refuse, do not ignore it.
pub(crate) fn start() -> Option<String> {
    if std::env::var("RUSTCFML_COVERAGE").ok().filter(|v| !v.is_empty()).is_some() {
        eprintln!("error: RUSTCFML_COVERAGE is set, but {MISSING}");
        std::process::exit(2);
    }
    None
}

/// `coverage.enabled` in a configuration asks for coverage this build cannot measure: refuse.
pub(crate) fn apply_config(cfconfig: &cfml_config::RustCfmlConfig) {
    if cfconfig.coverage.enabled {
        eprintln!("error: coverage.enabled is set in the configuration, but {MISSING}");
        std::process::exit(2);
    }
}

/// What the guard of a thread / request is without a recorder: nothing.
pub(crate) struct NoGuard;

pub(crate) fn adopt_thread(_seed: &cfml_vm::ThreadSeed) -> NoGuard {
    NoGuard
}

pub(crate) fn request_scope() -> NoGuard {
    NoGuard
}

pub(crate) fn compiler_for(_source_file: Option<&str>) -> cfml_codegen::compiler::CfmlCompiler {
    cfml_codegen::compiler::CfmlCompiler::new()
}
