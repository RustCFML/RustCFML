//! The script parser, with tag islands lowered by the tag front end.

use crate::tag_parser;
use cfml_ast::ast::Program;

pub use cfml_script::parser::*;

/// Parser over CFML script that may contain tag islands (``` fences). Same
/// surface as the script crate's parser; it differs in `new`, which lowers
/// islands through [`tag_parser::script_islands_checked`].
pub struct Parser(cfml_script::parser::Parser);

impl Parser {
    pub fn new(source: String) -> Self {
        Self(cfml_script::parser::Parser::with_island_expander(
            source,
            tag_parser::script_islands_checked,
        ))
    }

    pub fn parse(&mut self) -> Result<Program, ParseError> {
        self.0.parse()
    }
}
