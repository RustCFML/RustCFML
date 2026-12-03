//! GH #558 — `getApplicationSettings().nullSupport` is always present, and its
//! default is the SERVER's `runtime.nullSupport`, not a constant `false`.
//!
//! Lucee's application context falls back to the config value when the
//! application does not set `this.nullSupport` (`ClassicApplicationContext` /
//! `ModernApplicationContext`: `fullNullSupport = config.getFullNullSupport()`),
//! and `GetApplicationSettings` reports that effective value. An application
//! that does declare the flag keeps what it declared.
//!
//! The CFML suite covers the config-off default; this covers the config-on arm,
//! which needs a cfconfig the shared runner cannot switch per test.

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
s = getApplicationSettings();
m = getApplicationMetadata();
writeOutput(structKeyExists(s, "nullSupport") & "|" & s.nullSupport & "|" & m.nullSupport);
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

const APP_UNSET: &str = r#"component { this.name = "gh558"; }"#;

#[test]
fn unset_flag_defaults_to_false_when_the_server_has_it_off() {
    assert_eq!("true|false|false", run(APP_UNSET, false));
}

#[test]
fn unset_flag_reports_the_server_setting_when_it_is_on() {
    assert_eq!("true|true|true", run(APP_UNSET, true));
}

#[test]
fn a_declared_flag_wins_over_the_server_setting() {
    assert_eq!(
        "true|false|false",
        run(
            r#"component { this.name = "gh558"; this.nullSupport = false; }"#,
            true
        )
    );
    assert_eq!(
        "true|true|true",
        run(
            r#"component { this.name = "gh558"; this.nullSupport = true; }"#,
            false
        )
    );
}
