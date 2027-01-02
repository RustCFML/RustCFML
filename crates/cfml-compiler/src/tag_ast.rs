//! The tag front end (`cfml_tags::tag_ast`) as the rest of the engine calls it.
//!
//! The front end reads no global: whether it builds the extra nodes and exact
//! extents a coverage recorder needs is a [`FrontendOptions`] its caller passes.
//! These entry points are the callers' spelling of "compile for this process":
//! they ask `cfml_coverage` (which cfml-tags cannot see; only with the `coverage` feature) and
//! pass the answer down. Everything else is re-exported as is.

pub use cfml_tags::tag_ast::*;

use crate::ast::Program;
pub use cfml_source::options::FrontendOptions;

/// Options for an ordinary compile in this process.
pub fn process_options() -> FrontendOptions {
    FrontendOptions {
        #[cfg(feature = "coverage")]
        coverage: cfml_coverage::enabled(),
    }
}

/// See [`cfml_tags::tag_ast::program_from_source`].
pub fn program_from_source(source: &str, path: &str) -> Result<Program, String> {
    cfml_tags::tag_ast::program_from_source_with(source, path, process_options())
}

/// See [`cfml_tags::tag_ast::parse_template`].
pub fn parse_template(source: &str, path: &str) -> Result<Program, Fallback> {
    cfml_tags::tag_ast::parse_template_with(source, path, process_options())
}

/// See [`cfml_tags::tag_ast::parse_script`].
pub fn parse_script(source: &str, path: &str) -> Result<Program, Fallback> {
    cfml_tags::tag_ast::parse_script_with(source, path, process_options())
}
