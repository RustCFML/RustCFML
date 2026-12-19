//! `nullSupport` changes behaviour, and the SERVER's `runtime.nullSupport` is the
//! default an application inherits (`this.nullSupport` wins when declared).
//!
//! The CFML suite covers `this.nullSupport` through a fixture application; the
//! server-level setting needs a cfconfig the shared runner cannot switch.

use cfml_codegen::{compiler::CfmlCompiler, BytecodeProgram};
use cfml_common::vfs::{EmbeddedFs, Vfs};
use cfml_compiler::{parser::Parser, tag_parser};
use cfml_config::RustCfmlConfig;
use cfml_stdlib::builtins::{get_builtin_functions, get_builtins};
use cfml_vm::{CfmlVirtualMachine, ServerState};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

const VROOT: &str = "/app";

const PAGE: &str = r##"<cfscript>
function nl() { return javaCast("null", ""); }
function probe() {
    var x = nl();
    var s = {};
    s.k = nl();
    return structKeyExists(local, "x") & "|" & isDefined("x") & "|" & structKeyExists(s, "k");
}
writeOutput(probe());
</cfscript>"##;

fn compile_page(vfs: &Arc<dyn Vfs>, path: &str) -> BytecodeProgram {
    let source = vfs.read_to_string(path).unwrap();
    let processed = if tag_parser::has_cfml_tags(&source) {
        tag_parser::tags_to_script(&source)
    } else {
        source
    };
    let ast = Parser::new(processed).parse().unwrap();
    CfmlCompiler::new().compile(ast)
}

/// Run the probe page beside `app_cfc` with `runtime.nullSupport` set to
/// `server_null_support` in the server's cfconfig.
fn run(app_cfc: &str, server_null_support: bool) -> String {
    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    files.insert("web/t.cfm".to_string(), PAGE.as_bytes().to_vec());
    files.insert(
        "web/Application.cfc".to_string(),
        app_cfc.as_bytes().to_vec(),
    );

    let vfs: Arc<dyn Vfs> = Arc::new(EmbeddedFs::new(files, VROOT.to_string()));
    let page_path = format!("{}/web/t.cfm", VROOT);
    let program = compile_page(&vfs, &page_path);

    let mut cfg = RustCfmlConfig::default();
    cfg.runtime.null_support = server_null_support;

    let mut server_state = ServerState::with_production(false);
    server_state.webroot = Some(PathBuf::from(VROOT));
    server_state.cfconfig = Arc::new(cfg.clone());

    let mut vm = CfmlVirtualMachine::new(program);
    // The CLI does this straight after construction; it is what seeds the VM's
    // runtime knobs from the config file.
    vm.apply_cfconfig(&cfg);
    vm.vfs = vfs;
    vm.source_file = Some(std::sync::Arc::from(page_path.as_str()));
    vm.base_template_path = Some(page_path);
    vm.server_state = Some(server_state);
    for (name, value) in get_builtins() {
        vm.globals.insert(name, value);
    }
    for (name, func) in get_builtin_functions() {
        vm.builtins.insert(name, func);
    }

    vm.execute_with_lifecycle().unwrap();
    vm.get_output().trim().to_string()
}

const APP_UNSET: &str = r#"component { this.name = "ns"; }"#;

#[test]
fn null_assignment_deletes_by_default() {
    assert_eq!("false|false|false", run(APP_UNSET, false));
}

#[test]
fn a_server_level_null_support_keeps_the_null() {
    assert_eq!("true|true|true", run(APP_UNSET, true));
}

#[test]
fn a_declared_flag_wins_over_the_server_setting() {
    assert_eq!(
        "false|false|false",
        run(r#"component { this.name = "ns"; this.nullSupport = false; }"#, true)
    );
    assert_eq!(
        "true|true|true",
        run(r#"component { this.name = "ns"; this.nullSupport = true; }"#, false)
    );
}
