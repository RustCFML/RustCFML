//! Which `<cftransaction>` tags have a body. Lucee's rule
//! (`transformer.cfml.attributes.impl.Transaction`): a cftransaction inside
//! another one is bodyless whenever it has an `action` attribute, whatever the
//! value; `/>` is bodyless for any tag. Every form here was probed on Lucee 7.1.

use cfml_compiler::tag_ast::program_from_source;

/// The tree of `source`, rendered: the calls it makes are read off the text
/// (`name: "__cftransaction_start"`), in statement order.
fn compile(source: &str) -> String {
    format!("{:?}", program_from_source(source, "t.cfm").unwrap())
}

fn calls(tree: &str, name: &str) -> usize {
    tree.matches(&format!("name: \"{name}\"")).count()
}

#[test]
fn commit_and_rollback_tags_inside_a_block_are_statements() {
    // Unclosed action tags, quoted either way and spaced around `=`.
    let script = compile(
        r#"<cftransaction isolation="serializable">
        <cftry>
            <cfset x = 1>
            <cftransaction action="commit">
            <cfcatch type="any">
                <cftransaction action = 'rollback'>
            </cfcatch>
        </cftry>
    </cftransaction>"#,
    );
    assert_eq!(calls(&script, "__cftransaction_start"), 1);
    // Self-closed.
    compile(
        r#"<cftransaction action="begin">
        <cfset x = 1>
        <cftransaction action="commit" />
    </cftransaction>"#,
    );
}

#[test]
fn an_unquoted_action_is_still_an_action() {
    compile("<cftransaction><cfset x = 1><cftransaction action=commit></cftransaction>");
}

#[test]
fn a_nested_begin_with_an_action_attribute_has_no_body() {
    // Lucee: one </cftransaction> closes the OUTER block.
    let script = compile(
        r#"<cftransaction><cftransaction action="begin"><cfset x = 1></cftransaction>"#,
    );
    assert_eq!(calls(&script, "__cftransaction_start"), 1);
}

#[test]
fn a_dynamic_nested_action_is_dispatched_at_run_time() {
    let script = compile(
        r##"<cfset act = "rollback"><cftransaction><cftransaction action="#act#"></cftransaction>"##,
    );
    assert_eq!(calls(&script, "__cftransaction_start"), 1);
    assert_eq!(calls(&script, "__cftransaction_action"), 1, "{script}");
    assert!(script.contains("name: \"act\""), "{script}");
}

#[test]
fn a_nested_block_without_an_action_still_nests() {
    let script = compile(
        r#"<cftransaction>
        <cftransaction><cfset x = 1></cftransaction>
        <cfset y = 2>
    </cftransaction>"#,
    );
    assert_eq!(calls(&script, "__cftransaction_start"), 2);
}

#[test]
fn savepoint_actions_compile_to_run_time_actions() {
    for (src, action, savepoint) in [
        (
            r#"<cftransaction><cftransaction action="setsavepoint" savepoint="sp1"></cftransaction>"#,
            "String(\"setsavepoint\")",
            "String(\"sp1\")",
        ),
        (
            r#"<cftransaction><cftransaction action="rollback" savepoint="sp1" /></cftransaction>"#,
            "String(\"rollback\")",
            "String(\"sp1\")",
        ),
        (
            r##"<cftransaction><cftransaction action="rollback" savepoint="#sp#" /></cftransaction>"##,
            "String(\"rollback\")",
            "name: \"sp\"",
        ),
    ] {
        let script = compile(src);
        assert_eq!(calls(&script, "__cftransaction_action"), 1, "{script}");
        let at = script.find("__cftransaction_action").unwrap();
        assert!(script[at..].contains(action) && script[at..].contains(savepoint), "{script}");
        assert_eq!(calls(&script, "__cftransaction_start"), 1);
    }
}

#[test]
fn a_top_level_action_tag_with_a_body_is_a_block_that_starts_with_the_action() {
    // Lucee 7.1: `<cftransaction action="commit">body</cftransaction>` with no
    // enclosing transaction runs the body as a transaction.
    let script = compile(r#"<cftransaction action="commit"><cfset x = 1></cftransaction>"#);
    assert_eq!(calls(&script, "__cftransaction_start"), 1, "{script}");
    let action = script.find("__cftransaction_action").expect(&script);
    assert!(action > script.find("__cftransaction_start").unwrap(), "{script}");
}

#[test]
fn an_unclosed_block_is_still_an_error() {
    assert!(program_from_source(r#"<cftransaction><cfset x = 1><cftransaction action="commit">"#, "t.cfm").is_err());
}
