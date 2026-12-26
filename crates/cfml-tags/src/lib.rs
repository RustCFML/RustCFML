//! CFML tag front end. Lowers `<cf...>` tag source, and the tag islands
//! (``` fences) inside script, to CFScript text.

pub mod tag_ast;
pub mod tag_parser;
