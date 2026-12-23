//! CFML Compiler - Parser and AST

// The syntax tree lives in `cfml-ast`; re-exported at its old path.
pub use cfml_ast::ast;
pub mod lexer;
pub mod param_meta;
pub mod parser;
pub mod tag_parser;
pub mod token;

pub use param_meta::param_metadata_default;
