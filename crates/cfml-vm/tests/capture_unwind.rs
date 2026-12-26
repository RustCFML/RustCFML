//! An output capture (`<cfsavecontent>`, `<cfsilent>`) that its body leaves early.
//!
//! `break`/`continue` are covered cross-engine by
//! `tests/tags/test_capture_break_continue.cfm`; what cannot run inside the CFML
//! runner is here: `cfabort` inside a capture, which ends the request. Lucee keeps
//! the page text and flushes what every open capture had written, outermost
//! first (probed on 7.1.2.191), and every capture is closed afterwards.

use std::sync::Arc;

use cfml_codegen::compiler::CfmlCompiler;
use cfml_common::dynamic::{CfmlStruct, CfmlValue, ValueMap};
use cfml_common::vfs::{EmbeddedFs, Vfs};
use cfml_compiler::tag_ast;
use cfml_stdlib::builtins::{get_builtin_functions, get_builtins};
use cfml_vm::{CfmlVirtualMachine, ServerState};
use std::collections::HashMap;

const ROOT: &str = "/app";

/// Run `source` as `/app/index.cfm`: its page output and the capture depth left.
fn run(source: &str) -> (String, usize) {
    let ast = tag_ast::program_from_source(source, "index.cfm").unwrap();
    let program = CfmlCompiler::new().compile(ast);
    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    files.insert("index.cfm".into(), source.as_bytes().to_vec());
    let vfs: Arc<dyn Vfs> = Arc::new(EmbeddedFs::new(files, ROOT.to_string()));
    let page_path = format!("{ROOT}/index.cfm");
    let mut vm = CfmlVirtualMachine::new(program);
    vm.vfs = vfs;
    vm.source_file = Some(Arc::from(page_path.as_str()));
    vm.base_template_path = Some(page_path);
    for (name, value) in get_builtins() {
        vm.globals.insert(name, value);
    }
    for (name, func) in get_builtin_functions() {
        vm.builtins.insert(name, func);
    }
    let cgi = CfmlStruct::empty();
    cgi.insert("script_name".to_string(), CfmlValue::string("/index.cfm"));
    vm.globals.insert("url".to_string(), CfmlValue::strukt(ValueMap::default()));
    vm.globals.insert("cgi".to_string(), CfmlValue::Struct(cgi));
    vm.globals.insert("form".to_string(), CfmlValue::strukt(ValueMap::default()));
    vm.server_state = Some(ServerState::with_production(false));
    let result = vm.execute_with_lifecycle();
    // A page that aborts ends with the abort signal; the CLI and the server both
    // treat that as the request's normal end.
    if let Err(e) = &result {
        assert_eq!(e.message, "__cfabort", "the request failed: {}", e.message);
    }
    (vm.output_buffer.trim().to_string(), vm.saved_output_buffers.len())
}

#[test]
fn abort_in_a_capture_keeps_the_page_text_and_flushes_the_capture() {
    let (out, depth) = run(r#"before|<cfsavecontent variable="x">a<cfabort>b</cfsavecontent>|after"#);
    assert_eq!(out, "before|a");
    assert_eq!(depth, 0);
}

#[test]
fn abort_in_nested_captures_flushes_each_outermost_first() {
    let (out, depth) = run(
        r#"before|<cfsavecontent variable="o">o1|<cfsavecontent variable="i">i1|<cfabort></cfsavecontent>o2</cfsavecontent>|after"#,
    );
    assert_eq!(out, "before|o1|i1|");
    assert_eq!(depth, 0);
}

#[test]
fn abort_in_a_function_called_from_a_capture() {
    let (out, depth) = run(
        r#"<cfscript>
        function f() { writeOutput( "in-f|" ); abort; }
        writeOutput( "before|" );
        savecontent variable="x" { writeOutput( "a|" ); f(); }
        writeOutput( "|after" );
        </cfscript>"#,
    );
    assert_eq!(out, "before|a|in-f|");
    assert_eq!(depth, 0);
}

#[test]
fn abort_in_a_silent_body_drops_the_body_but_keeps_the_page_text() {
    // Unlike a savecontent body, a silent body's text is dropped (Lucee: `before|`).
    let (out, depth) = run(r#"before|<cfsilent>dropped<cfabort></cfsilent>|after"#);
    assert_eq!(out, "before|");
    assert_eq!(depth, 0);
}

#[test]
fn abort_in_a_savecontent_inside_a_silent_body_drops_it_all() {
    let (out, depth) = run(r#"before|<cfsilent><cfsavecontent variable="x">kept?<cfabort></cfsavecontent></cfsilent>|after"#);
    assert_eq!(out, "before|");
    assert_eq!(depth, 0);
}

#[test]
fn abort_outside_any_capture_is_unchanged() {
    let (out, depth) = run(r#"before|<cfabort>|after"#);
    assert_eq!(out, "before|");
    assert_eq!(depth, 0);
}

#[test]
fn a_break_out_of_a_capture_leaves_no_buffer_open() {
    let (out, depth) = run(
        r#"<cfloop from="1" to="3" index="i"><cfsavecontent variable="x"><cfif i EQ 2><cfbreak></cfif>a</cfsavecontent></cfloop>after"#,
    );
    assert_eq!(out, "after");
    assert_eq!(depth, 0);
}

#[test]
fn many_iterations_of_continue_do_not_grow_the_capture_stack() {
    // Every abandoned capture must pop its own buffer, not stack up.
    let (out, depth) = run(
        r#"<cfloop from="1" to="500" index="i"><cfsavecontent variable="x"><cfcontinue></cfsavecontent></cfloop>done"#,
    );
    assert_eq!(out, "done");
    assert_eq!(depth, 0);
}

#[test]
fn abort_in_an_output_false_function_drops_what_the_function_wrote() {
    // The body of an `output="false"` function is a throwaway capture: Lucee
    // (7.1.2) keeps the page text and drops everything written inside it,
    // including what a function it called wrote before it aborted.
    let (out, depth) = run(
        r#"<cffunction name="inner"><cfoutput>{"ok":1}</cfoutput><cfabort></cffunction><cffunction name="outer" output="false"><cfset writeOutput("SUPPRESSED")><cfset inner()></cffunction>BEFORE|<cfset outer()>"#,
    );
    assert_eq!(out, "BEFORE|");
    assert_eq!(depth, 0);
}

#[test]
fn abort_after_an_output_false_function_returned_is_unaffected_by_it() {
    // The function's suppression ends with the call: a later savecontent at the
    // same depth is not mistaken for it.
    let (out, depth) = run(
        r#"<cffunction name="quiet" output="false"><cfset writeOutput("SUPPRESSED")></cffunction>before|<cfset quiet()><cfsavecontent variable="x">kept|<cfabort></cfsavecontent>"#,
    );
    assert_eq!(out, "before|kept|");
    assert_eq!(depth, 0);
}

#[test]
fn abort_after_an_output_false_function_threw_is_unaffected_by_it() {
    let (out, depth) = run(
        r#"<cffunction name="bad" output="false"><cfthrow message="x"></cffunction>before|<cftry><cfset bad()><cfcatch>caught|</cfcatch></cftry><cfsavecontent variable="x">kept|<cfabort></cfsavecontent>"#,
    );
    assert_eq!(out, "before|caught|kept|");
    assert_eq!(depth, 0);
}
