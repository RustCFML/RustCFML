//! A tag island (a ``` fence around tag source, inside script) is not the script
//! parser's: the tag front end (`cfml_tags::tag_ast`) splits the script around
//! each island, parses the script pieces with this parser and builds the island
//! itself. `cfml-script` has no way to build one, so a parser that is handed a
//! fence outside a string or comment must fail with a message that says what to
//! use, never skip the island or read it as text.

use cfml_script::parser::Parser;

fn parse_error(source: &str) -> String {
    match Parser::new(source.to_string()).parse() {
        Ok(program) => panic!("parsed without error: {program:?}"),
        Err(e) => e.message,
    }
}

#[test]
fn a_tag_island_in_plain_script_is_an_error_naming_the_tag_front_end() {
    let message = parse_error("x = 1;\n```<cfset y = 2>```\nz = 3;");
    assert!(message.contains("tag island"), "message was: {message}");
    assert!(message.contains("tag_ast::parse_script"), "message was: {message}");
}

#[test]
fn an_island_inside_a_function_body_is_an_error_too() {
    let message = parse_error("component { function f() { ```<cfset local.x = 1>``` return 1; } }");
    assert!(message.contains("tag island"), "message was: {message}");
}

#[test]
fn a_fence_inside_a_string_or_a_comment_is_not_an_island() {
    let src = "// ``` not an island\n/* ``` neither */\nx = \"``` nor this\";\ny = '```';";
    Parser::new(src.to_string()).parse().expect("fences in strings and comments are text");
}
