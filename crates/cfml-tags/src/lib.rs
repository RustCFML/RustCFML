//! CFML tag front end. Builds the syntax tree of a tag template, and of script
//! that holds tag islands (``` fences), straight from its tags: `tag_ast` is the
//! entry point (`parse_template`, `parse_script`, `program_from_source`);
//! `tag_parser` holds what is shared under it: attribute reading, tag extents,
//! the taglib registry, source marks and the argument builders.
//!
//! # Tag and script islands
//!
//! This crate depends on `cfml-script` (it parses every script it meets: a
//! `<cfscript>` body, an attribute expression, `#...#`, the script around an
//! island). `cfml-script` does not depend on this crate. Islands nest to any
//! depth (template, script island, tag island, script island, ...) and the
//! recursion stays inside this crate: each level is read by the same
//! [`tag_ast`] walker, with one depth counter (bounded at 64 levels), the
//! offset base of the level (so positions stay the original file's, as code
//! points), and the file's name. No callback crosses the crate boundary, so there
//! is nothing to inject and no per-level context to rebuild.
//!
//! Whether the front end builds the extra nodes a coverage recorder reads is a
//! `cfml_source::options::FrontendOptions` the caller passes (`*_with` entry
//! points); it reads no global. The facade (`cfml-compiler`) supplies the process
//! setting.

pub mod tag_ast;
pub mod tag_parser;
