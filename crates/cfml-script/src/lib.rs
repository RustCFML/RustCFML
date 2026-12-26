//! CFScript front end: tokens, lexer and recursive-descent parser.
//!
//! # Tag islands
//!
//! Tag source and script source nest in both directions: a tag template holds
//! script (`<cfscript>`, attribute expressions, `#...#` interpolation) and a
//! script holds tag source (a ``` fence, a *tag island*), to any depth. The
//! crate graph keeps one direction only: `cfml-tags` depends on this crate, and
//! this crate does not know the tag front end. The tag front end drives the
//! nesting. It splits a script around each island, parses the script pieces with
//! [`parser::Parser`] (a placeholder statement stands where an island sits),
//! builds each island itself, and splices the result in, so the recursion is
//! ordinary function calls inside `cfml-tags` on one shared context (the nesting
//! counter, the offset base of the level, the file). There is no callback from
//! here into it.
//!
//! A `Parser` that is handed an island anyway fails loudly: it plants an error
//! token at the fence that names `cfml_tags::tag_ast::parse_script`. It never
//! skips the island or reads its tags as script text.

pub mod lexer;
pub mod parser;
pub mod script_tag;
pub mod token;
