//! Regression sweep: boolean tag attributes must EVALUATE `#expr#` (Lucee
//! parity), not literal-match the raw attribute text at parse time.
//!
//! The cfcookie `secure`/`httponly` arm and the cfcontent `reset` arm both
//! special-cased the attribute, comparing the RAW string to "true"/"yes" at
//! parse time — so `secure="#myBool#"` was seen as the literal `#myBool#`,
//! never matched, and the flag was silently dropped (always `false`). Both now
//! route interpolated values through `format_attr_value` so the expression is
//! compiled in and evaluated at runtime.
//!
//! The remaining boolean-attr tags (cflocation, cfdirectory, cfzip, cfsetting,
//! cflock) already had an `else => format_attr_value(...)` fallback, so an
//! `#expr#` value never matched the literal true/yes/false/no arms and fell
//! through to interpolation. These tests lock that in.

use cfml_tags::tag_ast;

/// What follows `key` in the program the front-end builds for `src`: the first of
/// an identifier read or a boolean literal.
fn value_of(src: &str, key: &str) -> String {
    let program = tag_ast::program_from_source(src, "t.cfm").unwrap();
    let dbg = format!("{program:?}");
    let at = dbg.find(&format!("String(\"{key}\")")).unwrap_or_else(|| panic!("no key {key} in {dbg}"));
    let rest = &dbg[at..];
    let ident = rest.find("name: \"myBool\"");
    let boolean = rest.find("Bool(");
    match (ident, boolean) {
        (Some(i), Some(b)) if i < b => "myBool".into(),
        (Some(_), None) => "myBool".into(),
        (_, Some(b)) => rest[b..].split(')').next().unwrap().to_string() + ")",
        _ => "?".into(),
    }
}

/// A `#myBool#` value compiles to the bare expression `myBool`
/// (single_hash_expr preserves native type), never the literal `false`.
fn evaluates_expr(src: &str, key: &str) -> bool {
    value_of(src, key) == "myBool"
}

#[test]
fn cfcookie_secure_httponly_expr_compiles_to_expression() {
    let s = r##"<cfcookie name="c" value="v" secure="#myBool#" httponly="#myBool#">"##;
    assert!(evaluates_expr(s, "secure"), "cfcookie secure");
    assert!(evaluates_expr(s, "httponly"), "cfcookie httponly");
}

#[test]
fn cfcookie_secure_literal_still_boolean() {
    let s = r##"<cfcookie name="c" value="v" secure="true" httponly="false">"##;
    assert_eq!(value_of(s, "secure"), "Bool(true)");
    assert_eq!(value_of(s, "httponly"), "Bool(false)");
}

#[test]
fn cfcontent_reset_expr_compiles_to_expression() {
    let s = r##"<cfcontent reset="#myBool#" type="application/json">"##;
    assert!(evaluates_expr(s, "reset"), "cfcontent reset");
}

#[test]
fn cfcontent_reset_literal_still_boolean() {
    assert_eq!(value_of(r##"<cfcontent reset="true">"##, "reset"), "Bool(true)");
}

#[test]
fn cflocation_addtoken_expr_compiles_to_expression() {
    assert!(evaluates_expr(r##"<cflocation url="/x" addtoken="#myBool#">"##, "addtoken"), "cflocation addtoken");
}

#[test]
fn cfdirectory_recurse_expr_compiles_to_expression() {
    let s = r##"<cfdirectory action="list" directory="." name="q" recurse="#myBool#">"##;
    assert!(evaluates_expr(s, "recurse"), "cfdirectory recurse");
}

#[test]
fn cfsetting_enablecfoutputonly_expr_compiles_to_expression() {
    assert!(evaluates_expr(r##"<cfsetting enablecfoutputonly="#myBool#">"##, "enablecfoutputonly"), "cfsetting");
}

#[test]
fn cflock_expr_attr_compiles_to_expression() {
    let s = r##"<cflock name="l" timeout="5" throwontimeout="#myBool#">x</cflock>"##;
    let built = format!("{:?}", tag_ast::program_from_source(s, "t.cfm").unwrap());
    assert!(built.contains(r#"Identifier { name: "myBool""#), "cflock throwontimeout: {built}");
}
