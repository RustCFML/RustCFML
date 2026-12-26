//! Review findings against `astFromString` / `astFromPath` (tag mode's Lucee-shaped tree and
//! script `throw`): each test failed before its fix. Lucee 7.1.2.191 is the reference.

use cfml_common::dynamic::CfmlValue;
use cfml_compiler::ast_value::ast_from_source;

/// A compact rendering of a value; `start`/`end` positions are left out unless `pos` is set.
fn show(v: &CfmlValue, pos: bool) -> String {
    if let Some(a) = v.as_array() {
        return format!("[{}]", a.iter().map(|x| show(x, pos)).collect::<Vec<_>>().join(","));
    }
    if let Some(m) = v.as_struct() {
        let items: Vec<String> = m
            .iter()
            .filter(|(k, _)| pos || (k.as_ref() != "start" && k.as_ref() != "end"))
            .map(|(k, x)| format!("{k}:{}", show(x, pos)))
            .collect();
        return format!("{{{}}}", items.join(","));
    }
    v.as_string()
}

fn tag(src: &str) -> Result<CfmlValue, String> {
    ast_from_source(src, "t.cfm", true)
}

fn script(src: &str) -> Result<CfmlValue, String> {
    ast_from_source(src, "t.cfm", false)
}

/// Every struct in `v` (depth first) whose `type` is `ty`.
fn nodes_of(v: &CfmlValue, ty: &str, out: &mut Vec<CfmlValue>) {
    if let Some(a) = v.as_array() {
        a.iter().for_each(|x| nodes_of(x, ty, out));
    } else if let Some(m) = v.as_struct() {
        if m.get("type").map(|t| t.as_string()).as_deref() == Some(ty) {
            out.push(v.clone());
        }
        m.values().for_each(|x| nodes_of(x, ty, out));
    }
}

fn field(v: &CfmlValue, k: &str) -> CfmlValue {
    v.as_struct().and_then(|m| m.get(k).cloned()).unwrap_or(CfmlValue::Null)
}

fn offset(v: &CfmlValue, which: &str) -> i64 {
    match field(&field(v, which), "offset") {
        CfmlValue::Int(i) => i,
        other => panic!("no offset in {}: {other:?}", show(v, true)),
    }
}

// ---- finding 72: a bare <cfreturn> ----

#[test]
fn bare_cfreturn_is_a_return_without_a_value() {
    let v = tag("<cffunction name='f'><cfreturn></cffunction>").unwrap_or_else(|e| panic!("astFromString failed: {e}"));
    let mut rets = Vec::new();
    nodes_of(&v, "CFMLTag", &mut rets);
    let ret = rets.iter().find(|n| field(n, "fullname").as_string() == "cfreturn").expect("the cfreturn tag");
    // Lucee: the one attribute holds a NullLiteral.
    assert!(show(&ret, false).contains("NullLiteral"), "{}", show(&ret, false));
}

// ---- finding 74: where #...# is interpolated ----

#[test]
fn cfquery_body_interpolates_hashes() {
    let v = tag("<cfquery name='q'>select #x# ##y</cfquery>").unwrap();
    let s = show(&v, false);
    assert!(s.contains("CastExpression") && s.contains("name:X"), "{s}");
    assert!(s.contains("value:select ") && s.contains("value: #y"), "{s}");
    assert!(!s.contains("#x#"), "{s}");
}

#[test]
fn cfmail_body_interpolates_hashes() {
    let v = tag("<cfmail to='a' from='b' subject='s'>hi #x#</cfmail>").unwrap();
    let s = show(&v, false);
    assert!(s.contains("CastExpression"), "{s}");
}

#[test]
fn function_output_true_interpolates_and_false_does_not() {
    let on = show(&tag("<cffunction name='f' output='true'>a #x# b</cffunction>").unwrap(), false);
    assert!(on.contains("CastExpression"), "{on}");
    let off = show(&tag("<cffunction name='f' output='false'>a #x# b</cffunction>").unwrap(), false);
    assert!(!off.contains("CastExpression") && off.contains("value:a #x# b"), "{off}");
    let none = show(&tag("<cffunction name='f'>a #x# b</cffunction>").unwrap(), false);
    assert!(!none.contains("CastExpression"), "{none}");
    let comp = show(&tag("<cfcomponent output='true'>a #x#</cfcomponent>").unwrap(), false);
    assert!(comp.contains("CastExpression"), "{comp}");
}

#[test]
fn doubled_hash_in_a_quoted_attribute_is_one_hash() {
    let v = tag("<cfdump var=\"a##b\">").unwrap();
    let mut lits = Vec::new();
    nodes_of(&v, "StringLiteral", &mut lits);
    assert_eq!(field(&lits[0], "value").as_string(), "a#b", "{}", show(&v, false));
}

// ---- finding 75: positions of #expr# attribute values ----

#[test]
fn attribute_expression_positions_are_inside_the_value() {
    // 0         1
    // 0123456789012345678
    // <cfdump var='#var#'>   the expression `var` is at 14..17
    let v = tag("<cfdump var='#var#'>").unwrap();
    let mut ids = Vec::new();
    nodes_of(&v, "Identifier", &mut ids);
    assert_eq!(offset(&ids[0], "start"), 14, "{}", show(&v, true));
    assert_eq!(offset(&ids[0], "end"), 17);
    // Two attributes, the name repeated in an earlier one.
    let v = tag("<cfdump label=\"#label#\" var=\"#var#\">").unwrap();
    let mut ids = Vec::new();
    nodes_of(&v, "Identifier", &mut ids);
    assert_eq!((offset(&ids[0], "start"), offset(&ids[1], "start")), (16, 30), "{}", show(&v, true));
}

// ---- finding 76: end tags ----

#[test]
fn an_end_tag_inside_a_string_closes_nothing() {
    let v = tag("<cfif true><cfset s='</cfif>'></cfif>").unwrap_or_else(|e| panic!("astFromString failed: {e}"));
    assert!(show(&v, false).contains("value:</cfif>"));
}

#[test]
fn unclosed_loop_and_transaction_are_refused_as_lucee_does() {
    for src in ["<cfloop from=1 to=2 index=i>x", "<cftransaction>x", "<cfmail to='a' from='b' subject='s'>x"] {
        let e = tag(src).expect_err(src);
        assert!(e.contains("No matching end tag"), "{src}: {e}");
    }
}

#[test]
fn a_nested_transaction_with_an_action_is_bodyless() {
    let v = tag("<cftransaction><cfset a=1><cftransaction action='rollback'><cfset b=2></cftransaction>").unwrap_or_else(|e| panic!("astFromString failed: {e}"));
    let s = show(&v, false);
    assert!(s.contains("name:A") && s.contains("name:B"), "{s}");
    assert!(tag("<cftransaction action='commit'>x").is_err());
}

// ---- finding 77: <cfimport> only as a tag ----

#[test]
fn cfimport_in_a_comment_or_a_string_is_not_an_import() {
    for src in ["<!--- <cfimport> --->x", "<cfset s='<cfimport>'>"] {
        assert!(tag(src).is_ok(), "{src}: {:?}", tag(src).err());
    }
    assert!(tag("<cfimport taglib='/x' prefix='y'>").is_err());
    assert!(tag("<CFIMPORT taglib='/x' prefix='y'>").is_err());
    assert!(tag("<cfif true><cfimport taglib='/x' prefix='y'></cfif>").is_err());
}

// ---- finding 78: script throw keeps its named arguments ----

#[test]
fn script_throw_shows_the_arguments_as_written() {
    let v = script("throw(message='m', type='t');").unwrap();
    let mut named = Vec::new();
    nodes_of(&v, "NamedArgument", &mut named);
    assert_eq!(named.len(), 2, "{}", show(&v, false));
    let mut calls = Vec::new();
    nodes_of(&v, "CallExpression", &mut calls);
    assert_eq!(field(&calls[0], "arguments").as_array().unwrap().len(), 2, "{}", show(&v, false));
}

// ---- finding 24, the AST's own comment scanner ----

#[test]
fn a_dash_dash_gt_inside_a_comment_does_not_end_it() {
    let v = tag("<!--- <!-- old --> <cfset leaked=1> --->").unwrap();
    assert!(!show(&v, false).contains("leaked"), "{}", show(&v, false));
    let v = tag("<cffunction name='f'><!--- <!-- c --> </cffunction> ---><cfreturn 1></cffunction>").unwrap_or_else(|e| panic!("astFromString failed: {e}"));
    assert!(show(&v, false).contains("cfreturn"));
}
