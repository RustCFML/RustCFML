//! Source marks (PR 3): the tag preprocessor plants position marks so the lexer
//! reports positions in the template, not in the generated script.

use cfml_compiler::lexer::tokenize;
use cfml_compiler::tag_ast::parse_template;
use cfml_compiler::tag_parser::{MARK_END, MARK_START};
use cfml_compiler::token::Token;

/// (line, column, offset) of the identifier `name` in the tree of `src`, read off
/// its rendering: `Identifier { name: "yy", location: SourceLocation { start:
/// Position { line: 3, column: 9, offset: 40 }, ..`.
fn ident_pos(src: &str, name: &str) -> (usize, usize, usize) {
    let tree = format!("{:?}", parse_template(src, "t.cfm").expect("convert"));
    let at = tree.find(&format!("name: \"{name}\"")).unwrap_or_else(|| panic!("no identifier {name}"));
    let num = |key: &str| -> usize {
        let from = at + tree[at..].find(key).unwrap() + key.len();
        tree[from..].chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap()
    };
    (num("line: "), num("column: "), num("offset: "))
}

#[test]
fn identifier_after_tags_reports_template_line() {
    let src = "<cfset a = 1>\n<cfif a>\n  <cfset yy = 2>\n</cfif>\n<cfset zz = 3>";
    assert_eq!(ident_pos(src, "yy").0, 3);
    assert_eq!(ident_pos(src, "zz").0, 5);
}

#[test]
fn offsets_point_into_the_template() {
    let src = "<cfset a = 1>\n<cfloop from=\"1\" to=\"2\" index=\"i\">\n  <cfset needle = 2>\n</cfloop>";
    let (_, _, off) = ident_pos(src, "needle");
    // The tag that holds the statement starts at `<cfset needle`.
    assert!(src[off..].starts_with("<cfset needle"), "offset {off} -> {:?}", &src[off..]);
}

#[test]
fn cfscript_body_counts_from_its_own_start() {
    let src = "<cfset a = 1>\n<cfscript>\n  x = 1;\n\n  zz = 2;\n</cfscript>";
    assert_eq!(ident_pos(src, "zz").0, 5);
}

#[test]
fn a_mark_inside_a_string_literal_vanishes() {
    let src = format!("x = \"a{MARK_START}F9:1:50{MARK_END}b\"; y = 1;");
    let toks = tokenize(src);
    assert!(toks.iter().any(|t| matches!(&t.token, Token::String(s) if s == "ab")), "{toks:?}");
}

#[test]
fn crlf_template_lines() {
    let src = "<cfset a = 1>\r\n<cfif a>\r\n  <cfset yy = 2>\r\n</cfif>";
    assert_eq!(ident_pos(src, "yy").0, 3);
}

#[test]
fn stray_or_forged_marker_characters_neither_swallow_source_nor_forge_positions() {
    use cfml_compiler::parser::Parser;
    // An unterminated marker char stays text; the statements after it survive.
    let stray = format!("a = \"x{MARK_START}y\"; b = 2;");
    let ast = Parser::new(stray).parse().expect("parses");
    assert_eq!(ast.statements.len(), 2);
    // A mark that is not well formed (line 0, column 0) is text, not a position; no panic.
    let forged = format!("{MARK_START}R0:0:0{MARK_END}a = 1;");
    let _ = Parser::new(forged).parse();
    // The front-end neutralises the markers in template source: a forged mark
    // does not move a position.
    let tree = format!("{:?}", parse_template(&format!("<cfset x = 1>{MARK_START}F9:1:50{MARK_END}"), "t.cfm").unwrap());
    assert!(!tree.contains("fdd0") && !tree.contains("FDD0"), "{tree}");
}
