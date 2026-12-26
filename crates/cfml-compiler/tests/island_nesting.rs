//! Tag islands nest to any depth: a script file holds a ``` island of tag source,
//! whose `<cfscript>` holds a script, which holds another island, and so on.
//!
//! The two directions of that nesting live in ONE crate (`cfml-tags`): the tag
//! front end parses the script pieces around each island with the script parser
//! (`cfml-script`), and builds each island itself, so the script parser never
//! calls back into the tag front end and the recursion is ordinary function
//! calls on one shared context (one depth counter, one offset base per level).
//! These tests drive that through the facade at 1, 2, 3, 5 and 20 levels,
//! alternating script and tag, with multi-byte characters before every island
//! (offsets count code points) and tag-looking text in strings, and slice the
//! SOURCE by the innermost node's offsets. Past the bound the nesting is a clean
//! error, not a stack overflow.

use cfml_common::dynamic::CfmlValue;
use cfml_compiler::ast_value::ast_from_source;
use cfml_compiler::tag_ast::program_from_source;

/// The text the innermost level writes: multi-byte, a `#` expression, tag-like text.
const LEAF: &str = "\"é-leaf #1+1# <cfif> ```x\"";

/// Tag source (the inside of an island) that is `n` levels deep: each level is a
/// `<cfscript>` whose script has a string full of tag-looking text and a nested island.
fn tag_level(n: usize) -> String {
    if n == 0 {
        return format!("<cfset leaf = {LEAF}>");
    }
    format!("<cfscript> /* é{n} */ s{n} = \"é <cfif> ``` </cfscript>\"; ```{}``` e{n} = {n}; </cfscript>", tag_level(n - 1))
}

/// A script file whose island nests `depth` levels (depth 1 = one island).
fn source(depth: usize) -> String {
    format!("/* é */ top = \"é\"; ```{}``` after = 1;", tag_level(depth - 1))
}

type M = Vec<(String, CfmlValue)>;

fn st(v: &CfmlValue) -> Option<M> {
    v.as_struct().map(|m| m.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn nodes(v: &CfmlValue, out: &mut Vec<(String, usize, usize)>) {
    let Some(m) = st(v) else { return };
    let get = |k: &str| m.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
    let off = |p: &CfmlValue| match st(p).and_then(|s| s.into_iter().find(|(k, _)| k == "offset")) {
        Some((_, CfmlValue::Int(i))) => Some(i as usize),
        _ => None,
    };
    if let (Some(s), Some(e), Some(t)) = (get("start"), get("end"), get("type")) {
        if let (Some(s), Some(e)) = (off(&s), off(&e)) {
            out.push((t.as_string(), s, e));
        }
    }
    for (k, val) in m.iter() {
        if k == "start" || k == "end" {
            continue;
        }
        match val {
            CfmlValue::Array(_) => val.as_array().unwrap_or_default().iter().for_each(|c| nodes(c, out)),
            CfmlValue::Struct(_) => nodes(val, out),
            _ => {}
        }
    }
}

fn slices(src: &str, tree: &CfmlValue) -> Vec<(String, String)> {
    let chars: Vec<char> = src.chars().collect();
    let mut found = Vec::new();
    nodes(tree, &mut found);
    found
        .into_iter()
        .map(|(t, s, e)| {
            assert!(s <= e && e <= chars.len(), "{t} extent {s}..{e} is outside the source ({} chars)", chars.len());
            (t, chars[s..e].iter().collect())
        })
        .collect()
}

/// Run on a roomy stack, so the test cannot fail for a debug build's large frames.
fn big_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> std::thread::Result<T> {
    std::thread::Builder::new().stack_size(64 * 1024 * 1024).spawn(f).unwrap().join()
}

#[test]
fn the_innermost_node_slices_to_its_text_at_every_depth() {
    for depth in [1usize, 2, 3, 5, 20] {
        let src = source(depth);
        let tree = ast_from_source(&src, "t.cfm", false).unwrap_or_else(|e| panic!("depth {depth}: {e}"));
        let all = slices(&src, &tree);
        // A node built from a tag shares the tag's extent (`ast-lowered-tag-shares-extent`), so the
        // innermost `<cfset>` is found as the whole tag, at the right code-point offsets however
        // many multi-byte characters and levels sit in front of it.
        let leaf_tag = format!("<cfset leaf = {LEAF}>");
        assert!(
            all.iter().any(|(_, text)| *text == leaf_tag),
            "depth {depth}: no node slices to the leaf tag; got {:?}",
            all.iter().filter(|(_, t)| t.contains("leaf")).collect::<Vec<_>>()
        );
        // Every level's own string is found by offset too, whatever sits in front of it.
        for n in 1..depth.min(5) {
            let want = format!("\"é <cfif> ``` </cfscript>\"");
            assert!(all.iter().any(|(_, text)| *text == want), "depth {depth}, level {n}: {want} not found");
        }
        // The statements around the outermost island keep their offsets too.
        assert!(all.iter().any(|(_, t)| t == "top = \"é\""), "depth {depth}: `top` statement");
        assert!(all.iter().any(|(_, t)| t == "after = 1"), "depth {depth}: `after` statement");
    }
}

#[test]
fn every_depth_compiles_to_a_program() {
    for depth in [1usize, 2, 3, 5, 20] {
        let src = source(depth);
        program_from_source(&src, "t.cfm").unwrap_or_else(|e| panic!("depth {depth}: {e}"));
    }
}

#[test]
fn a_tag_template_with_a_script_island_holding_tag_looking_text() {
    let src = "<cfset e = \"é\"><cfscript> s = \"<cfset bad = true> ```\"; ```<cfset ok = \"é2\">``` </cfscript><cfoutput>#e#</cfoutput>";
    // The compile path builds it: the tag-looking strings stay strings, the island is a tag.
    program_from_source(src, "t.cfm").expect("template with a nested script island compiles");
    // astFromString in tag mode reads the same island.
    let found = slices(src, &ast_from_source(src, "t.cfm", true).expect("tag mode reads the island"));
    assert!(found.iter().any(|(t, x)| t == "AssignmentExpression" && x.contains("ok = \"é2\"")), "{found:?}");
    // Without the island the same template is read, and its offsets slice back to the source.
    let plain = "<cfset e = \"é\"><cfscript> s = \"<cfset bad = true> ```\"; t = 2; </cfscript><cfoutput>#e#</cfoutput>";
    let all = slices(plain, &ast_from_source(plain, "t.cfm", true).unwrap());
    assert!(all.iter().any(|(_, t)| t == "s = \"<cfset bad = true> ```\""), "script before the island: {all:?}");
}

#[test]
fn an_island_in_a_function_body_keeps_its_offsets() {
    let src = "component { function f() { var é = \"é\"; ```<cfset local.x = \"é2\">``` return é; } }";
    let tree = ast_from_source(src, "t.cfc", false).unwrap();
    let all = slices(src, &tree);
    assert!(all.iter().any(|(_, t)| t == "<cfset local.x = \"é2\">"), "{all:?}");
    assert!(all.iter().any(|(_, t)| t == "return é;"), "{all:?}");
}

#[test]
fn nesting_past_the_bound_is_an_error_not_a_stack_overflow() {
    // The stack is generous so a debug build's big frames cannot be what fails;
    // what is under test is that the bound turns into an error first.
    let outcome = big_stack(|| {
        let src = source(200);
        program_from_source(&src, "t.cfm").err()
    })
    .expect("compiling very deep nesting must not abort the thread");
    // The refusal is an ordinary compile error (today worded as an unclosed `<cfscript>`: the
    // scanner that bounds the nesting reports "no end found" past 64 levels).
    outcome.expect("200 levels is past the bound and must be refused");
}

/// Tag mode (`astFromPath` on a template): a `<cfscript>` body with an island is
/// read by the front end, not misread as script text.
#[test]
fn a_tag_mode_cfscript_body_reads_its_island() {
    let src = "<cfset e = \"é\">\n<cfscript>\n  x = 1;\n  ```<cfset y = 2>```\n  z = 3;\n</cfscript>\n";
    let tree = ast_from_source(src, "t.cfm", true).expect("parse");
    let found = slices(src, &tree);
    let has = |ty: &str, text: &str| found.iter().any(|(t, s)| t == ty && s == text);
    assert!(has("Identifier", "x") && has("Identifier", "z"), "{found:?}");
    assert!(found.iter().any(|(t, s)| t == "AssignmentExpression" && s.contains("y = 2")), "{found:?}");
    assert!(!found.iter().any(|(t, s)| t == "Identifier" && s.eq_ignore_ascii_case("cfset")), "{found:?}");
}

/// The other starting point: a TEMPLATE, five `<cfscript>` / island alternations
/// deep, read by the compile path and by the tag-mode AST.
#[test]
fn a_template_five_alternations_deep_keeps_every_offset() {
    const LEVELS: usize = 5;
    let src = format!("<cfset top = \"é\">\n{}\n<cfset after = 1>", tag_level(LEVELS));
    assert_eq!(src.matches("<cfscript>").count(), LEVELS);
    program_from_source(&src, "t.cfm").expect("compiles");
    let all = slices(&src, &ast_from_source(&src, "t.cfm", true).expect("tag mode"));
    let sliced: Vec<&str> = all.iter().map(|(_, t)| t.as_str()).collect();
    let leaf_tag = format!("<cfset leaf = {LEAF}>");
    assert!(sliced.contains(&leaf_tag.as_str()), "leaf tag: {:?}", sliced.iter().filter(|t| t.contains("leaf")).collect::<Vec<_>>());
    // The script statement after each level's island is where the source says it is.
    for n in 1..=LEVELS {
        let want = format!("e{n} = {n}");
        assert!(sliced.contains(&want.as_str()), "level {n}: `{want}` not found");
    }
}

/// What a tag island is in the tree: Lucee's `TagIsland` (see known-issues §134), one per island
/// written, whose extent runs from just after the opening fence to just after the closing one,
/// holding the tags as `CFMLTag` nodes, never the runtime calls the island lowers to.
#[test]
fn every_island_at_every_depth_is_a_tag_island_holding_tags() {
    for depth in [1usize, 2, 3, 5, 20] {
        let src = source(depth);
        let tree = ast_from_source(&src, "t.cfm", false).unwrap_or_else(|e| panic!("depth {depth}: {e}"));
        let all = slices(&src, &tree);
        let islands: Vec<&String> = all.iter().filter(|(t, _)| t == "TagIsland").map(|(_, x)| x).collect();
        assert_eq!(islands.len(), depth, "depth {depth}: one TagIsland per island written: {islands:?}");
        for text in &islands {
            assert!(text.ends_with("```"), "depth {depth}: an island ends after its closing fence: {text:?}");
            assert!(!text.starts_with("```"), "depth {depth}: an island starts after its opening fence: {text:?}");
        }
        assert!(all.iter().any(|(t, x)| t == "CFMLTag" && *x == format!("<cfset leaf = {LEAF}>")), "depth {depth}: the leaf is a CFMLTag");
        let rendered = format!("{tree:?}");
        for lowered in ["__WRITETEXT", "__CFTAG_START", "__tag_island", "__writetext"] {
            assert!(!rendered.contains(lowered), "depth {depth}: `{lowered}` leaks into the tree");
        }
    }
}

#[test]
fn a_tag_mode_cfscript_island_is_a_tag_island_too() {
    let src = "<cfset e = \"é\"><cfscript> x = 1; ```<cfset y = \"é2\">``` z = 3; </cfscript>";
    let all = slices(src, &ast_from_source(src, "t.cfm", true).unwrap());
    let has = |ty: &str, text: &str| all.iter().any(|(t, s)| t == ty && s == text);
    assert!(has("TagIsland", "<cfset y = \"é2\">```"), "{all:?}");
    assert!(has("CFMLTag", "<cfset y = \"é2\">"), "{all:?}");
    assert!(has("AssignmentExpression", "z = 3"), "{all:?}");
}

#[test]
fn an_island_declaring_a_function_in_a_component_is_a_tag_island_in_its_body() {
    let src = "component { ```<cffunction name=\"f\"><cfreturn 1></cffunction>``` function g() {} }";
    let tree = ast_from_source(src, "t.cfc", false).unwrap();
    let all = slices(src, &tree);
    let count = |ty: &str| all.iter().filter(|(t, _)| t == ty).count();
    assert_eq!(count("TagIsland"), 1, "{all:?}");
    // The island's function is the island's CFMLTag, not also a FunctionDeclaration of the component.
    assert_eq!(count("FunctionDeclaration"), 1, "{all:?}");
    assert!(all.iter().any(|(t, x)| t == "CFMLTag" && x.starts_with("<cffunction")), "{all:?}");
}
