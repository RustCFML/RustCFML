//! CFScript front end: tokens, lexer and recursive-descent parser. Tag islands
//! (a ``` fence inside script) are lowered by a caller-supplied expander, so
//! this crate does not depend on the tag front end.

pub mod lexer;
pub mod parser;
pub mod token;
