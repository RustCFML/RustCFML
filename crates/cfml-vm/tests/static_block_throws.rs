//! A `static { }` block that throws, across requests (serve mode).
//!
//! Lucee raises the block's own error from the FIRST load of the class and then
//! treats the class as initialised: the block never runs again, and what it
//! assigned before it threw stays in the static scope. The CFML suite
//! (`tests/oop/test_static_block_throws.cfm`) pins the in-request behaviour; a
//! static scope outlives its request, so "the next request does not re-raise,
//! does not re-run the block, and sees the partial scope" needs a shared
//! `ServerState` to observe.

use cfml_codegen::{compiler::CfmlCompiler, BytecodeProgram};
use cfml_common::dynamic::{CfmlValue, ValueMap};
use cfml_compiler::{parser::Parser, tag_parser};
use cfml_stdlib::builtins::{get_builtin_functions, get_builtins};
use cfml_vm::{CfmlVirtualMachine, ServerState};

fn compile_page(source: &str) -> BytecodeProgram {
    let processed = if tag_parser::has_cfml_tags(source) {
        tag_parser::tags_to_script(source)
    } else {
        source.to_string()
    };
    let ast = Parser::new(processed).parse().expect("parse");
    CfmlCompiler::new().compile(ast)
}

/// One "request": a fresh VM sharing `ss`, exactly as the serve loop builds one.
fn run_request(ss: &ServerState, page_path: &str, source: &str) -> String {
    let mut vm = CfmlVirtualMachine::new(compile_page(source));
    vm.source_file = Some(std::sync::Arc::from(page_path));
    vm.base_template_path = Some(page_path.to_string());
    for (name, value) in get_builtins() {
        vm.globals.insert(name, value);
    }
    for (name, func) in get_builtin_functions() {
        vm.builtins.insert(name, func);
    }
    for scope in ["url", "cgi", "form"] {
        vm.globals
            .entry(scope.to_string())
            .or_insert_with(|| CfmlValue::strukt(ValueMap::default()));
    }
    vm.server_state = Some(ss.clone());
    vm.execute().expect("execute");
    vm.get_output().trim().to_string()
}

#[test]
fn a_failed_static_block_is_not_retried_by_the_next_request() {
    let dir = std::env::temp_dir().join(format!("rustcfml_static_throws_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(
        dir.join("Boom.cfc"),
        r#"component {
    static {
        before = 1;
        throw( type = "probe.boom", message = "static block failed" );
        after = 2;
    }
    function peek() {
        return ( structKeyExists( static, "before" ) ? "B" : "-" ) & ( structKeyExists( static, "after" ) ? "A" : "-" );
    }
}"#,
    )
    .expect("write fixture");
    let page = dir.join("page.cfm").to_string_lossy().into_owned();

    let ss = ServerState::with_production(false);
    let first = run_request(
        &ss,
        &page,
        r#"try { new Boom(); writeOutput( "no error" ); }
catch ( any e ) { writeOutput( e.type & "|" & e.message ); }"#,
    );
    assert_eq!(first, "probe.boom|static block failed");

    // A later request: same class, fresh VM. The class is initialised.
    let second = run_request(&ss, &page, r#"writeOutput( new Boom().peek() );"#);
    assert_eq!(second, "B-", "no re-raise; the pre-throw assignment is kept");

    let _ = std::fs::remove_dir_all(&dir);
}
