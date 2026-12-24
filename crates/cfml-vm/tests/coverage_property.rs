//! A `property` declaration is a statement of a component's pseudo-constructor, as
//! lucee-coverage's agent counts it (`test/branches/statements`, `PseudoScript.cfc`
//! line 5: 3 hits for 3 instances): registered at the position of the `property` text
//! (script) or of the `<cfproperty` tag, in source order with the statements around it.
//! The run-time side (one hit per instance, parent properties once per child instance)
//! is `crates/cli/tests/coverage_fixtures.rs` and `tests/stdlib/test_coverage_provider.cfm`.
//!
//! Coverage is process-global, so this is its own test binary and one test.

use cfml_codegen::compiler::CfmlCompiler;
use cfml_coverage as coverage;
use cfml_compiler::tag_ast;

/// `(line, offset)` of the first occurrence of each needle.
fn at(src: &str, needles: &[&str]) -> Vec<String> {
    needles
        .iter()
        .map(|n| {
            let byte = src.find(n).unwrap_or_else(|| panic!("{n} not in source"));
            let offset = src[..byte].chars().count();
            let line = src[..byte].matches('\n').count() + 1;
            format!("{line}:{offset}")
        })
        .collect()
}

fn keys(path: &str, src: &str) -> Vec<String> {
    let program = tag_ast::program_from_source(src, path).expect("parses");
    let _ = CfmlCompiler::new().with_coverage_path(Some(path)).compile(program);
    let mut v: Vec<_> = coverage::raw_statements(path).iter().map(|s| (s.start.offset, format!("{}:{}", s.start.line, s.start.offset))).collect();
    v.sort();
    v.into_iter().map(|(_, k)| k).collect()
}

#[test]
fn a_property_is_a_counted_statement_of_the_pseudo_constructor() {
    coverage::enable();
    // Script: keyed where lucee-coverage's agent keys it (Lucee 7.1 observation, not pinned by a
    // fixture): the first token AFTER the `property` keyword. Between the body statements, in source order.
    let script = "component accessors=\"true\" {\n\tproperty name=\"a\" type=\"string\";\n\tthis.n = 1;\n\tproperty string b;\n\tproperty name=\"c\" default=\"3\";\n\tfunction f() {\n\t\treturn 1;\n\t}\n}\n";
    assert_eq!(
        keys("prop_script.cfc", script),
        at(script, &["name=\"a\"", "this.n = 1", "string b", "name=\"c\"", "return 1;"]),
        "property statements sit between the body statements, in source order"
    );
    // A tag: at its `<`.
    let tag = "<cfcomponent output=\"false\">\n\t<cfproperty name=\"p\" type=\"string\">\n\t<cfset this.n = 1>\n\t<cfproperty name=\"q\">\n</cfcomponent>\n";
    assert_eq!(
        keys("prop_tag.cfc", tag),
        at(tag, &["<cfproperty name=\"p\"", "<cfset this.n", "<cfproperty name=\"q\""]),
        "a <cfproperty> is counted at its tag"
    );
    // Only properties: no body statement at all.
    let only = "component {\n\tproperty name=\"a\";\n\tproperty name=\"b\";\n}\n";
    assert_eq!(keys("prop_only.cfc", only), at(only, &["name=\"a\"", "name=\"b\""]));
    // The extent is the whole declaration.
    let ext = coverage::raw_statements("prop_only.cfc");
    assert_eq!(ext[0].end.line, 2);
    // An interface has no pseudo-constructor.
    assert!(keys("prop_iface.cfc", "interface {\n\tfunction f();\n}\n").is_empty());
    // Coverage off: nothing is registered for the file.
    let program = tag_ast::program_from_source(script, "prop_off.cfc").expect("parses");
    let _ = CfmlCompiler::new().compile(program);
    assert!(coverage::raw_statements("prop_off.cfc").is_empty(), "coverage off registers nothing");
}
