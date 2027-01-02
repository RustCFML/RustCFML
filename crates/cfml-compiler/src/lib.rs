//! CFML Compiler - Parser and AST
//!
//! A facade over the front-end crates (`cfml-source`, `cfml-ast`,
//! `cfml-script`, the tag preprocessor), keeping the module paths the
//! downstream crates already use.

// The syntax tree lives in `cfml-ast`, the script front end in `cfml-script`;
// re-exported at their old paths.
pub use cfml_ast::{ast, decl, tag_build};
pub use cfml_script::{lexer, parser, script_tag, token};
pub mod ast_value;
pub mod param_meta;
pub mod tag_ast;
pub use cfml_tags::tag_parser;

pub use cfml_source::ext_tags;
pub use param_meta::param_metadata_default;
