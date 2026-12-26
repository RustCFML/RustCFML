//! Source marks (PR 3): the tag preprocessor plants position marks so the lexer
//! reports positions in the template, not in the generated script.

use cfml_compiler::lexer::tokenize;
use cfml_compiler::tag_parser::{tags_to_script, tags_to_script_marked, MARK_END, MARK_START};
use cfml_compiler::token::Token;

fn ident_pos(src: &str, name: &str) -> (usize, usize, usize) {
    let script = tags_to_script_marked(src).expect("convert");
    let t = tokenize(script)
        .into_iter()
        .find(|t| matches!(&t.token, Token::Identifier(n) if n == name))
        .unwrap_or_else(|| panic!("no identifier {name}"));
    (t.location.start.line as usize, t.location.start.column as usize, t.location.start.offset as usize)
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
fn unmarked_conversion_is_unchanged() {
    let src = "<cfset a = 1>\n<cfif a>\n<cfset b = 2>\n</cfif>";
    let plain = tags_to_script(src);
    assert!(!plain.contains(MARK_START));
    let marked = tags_to_script_marked(src).unwrap();
    assert!(marked.contains(MARK_START));
    assert_eq!(cfml_compiler::tag_parser::strip_source_marks(&marked), plain);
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
    // The marked entry points neutralise the markers in template source.
    let marked = tags_to_script_marked(&format!("<cfset x = 1>{MARK_START}F9:1:50{MARK_END}")).unwrap();
    assert!(!marked.contains(&format!("{MARK_START}F9")), "{marked}");
}
