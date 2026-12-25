//! An extension that writes or removes files with its own I/O tells the engine
//! (`ctx.wrote` / `ctx.removed`, GH #615), so the existence and template caches
//! do not go on answering for the state before the change.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cfml_codegen::compiler::CfmlCompiler;
use cfml_common::dynamic::{CfmlStruct, CfmlValue, ValueMap};
use cfml_common::vfs::RealFs;
use cfml_compiler::parser::Parser;
use cfml_stdlib::builtins::{get_builtin_functions, get_builtins};
use cfml_vm::{foreign, CfmlVirtualMachine, ServerState};
use rustcfml_module::{module, Ctx, Error, Result, Value};

fn io<T>(r: std::io::Result<T>) -> Result<T> {
    r.map_err(|e| Error::new(e.to_string()))
}

/// `extWrite( path, text, tell )`
fn ext_write<'a>(ctx: &'a Ctx, args: &[Value<'a>]) -> Result<Value<'a>> {
    let path = args[0].to_string();
    io(std::fs::write(&path, args[1].to_string()))?;
    if args[2].as_bool()? {
        ctx.wrote(&path)?;
    }
    Ok(ctx.null())
}

/// `extTree( dir )` — creates `dir/a/b/c.txt` and reports only `dir`.
fn ext_tree<'a>(ctx: &'a Ctx, args: &[Value<'a>]) -> Result<Value<'a>> {
    let dir = PathBuf::from(args[0].to_string());
    io(std::fs::create_dir_all(dir.join("a/b")))?;
    io(std::fs::write(dir.join("a/b/c.txt"), "c"))?;
    ctx.wrote(&dir)?;
    Ok(ctx.null())
}

/// `extRemove( path )`
fn ext_remove<'a>(ctx: &'a Ctx, args: &[Value<'a>]) -> Result<Value<'a>> {
    let path = PathBuf::from(args[0].to_string());
    io(if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) })?;
    ctx.removed(&path)?;
    Ok(ctx.null())
}

/// `extRelative()` — a relative path is refused, not guessed at.
fn ext_relative<'a>(ctx: &'a Ctx, _args: &[Value<'a>]) -> Result<Value<'a>> {
    Ok(ctx.string(match ctx.wrote("some/file.txt") {
        Ok(()) => "accepted".to_string(),
        Err(e) => e.message,
    }))
}

module! {
    name: "filetest",
    version: "1.0.0",
    tier: rustcfml_module::abi::tier::EXECUTION,
    bifs: {
        "extWrite" => ext_write,
        "extTree" => ext_tree,
        "extRemove" => ext_remove,
        "extRelative" => ext_relative,
    },
}

/// Run `source` as `<dir>/index.cfm` with `dir` as a variable.
///
/// One at a time: remembered "absent" answers are retired process-wide, so a
/// neighbouring test's write could hide the stale answer a test looks for.
fn run(name: &str, production: bool, source: &str) -> String {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("rustcfml-615-{name}-{production}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let out = run_in(&dir, production, source);
    let _ = std::fs::remove_dir_all(&dir);
    out
}

fn run_in(dir: &Path, production: bool, source: &str) -> String {
    let m = unsafe { foreign::adopt(rustcfml_module_decl(), "filetest", CfmlValue::Null) }
        .expect("the module should adopt");
    let dir_text = dir.to_string_lossy().replace('\\', "/");
    let source = format!("dir = \"{dir_text}\";\n{source}");
    let page = dir.join("index.cfm").to_string_lossy().into_owned();
    std::fs::write(&page, format!("<cfscript>{source}</cfscript>")).unwrap();
    let ast = Parser::new(source).parse().unwrap();
    let mut vm = CfmlVirtualMachine::new(CfmlCompiler::new().compile(ast));
    vm.vfs = Arc::new(RealFs);
    vm.source_file = Some(Arc::from(page.as_str()));
    vm.base_template_path = Some(page);
    for (name, value) in get_builtins() {
        vm.globals.insert(name, value);
    }
    for (name, func) in get_builtin_functions() {
        vm.builtins.insert(name, func);
    }
    let cgi = CfmlStruct::empty();
    cgi.insert("script_name".to_string(), CfmlValue::string("/index.cfm"));
    vm.globals.insert("cgi".to_string(), CfmlValue::Struct(cgi));
    for scope in ["url", "form"] {
        vm.globals.insert(scope.to_string(), CfmlValue::strukt(ValueMap::default()));
    }
    vm.register_foreign_module(&m);
    vm.server_state = Some(ServerState::with_production(production));
    match vm.execute_with_lifecycle() {
        Ok(_) => vm.output_buffer.trim().to_string(),
        Err(e) => format!("ERROR: {} || {}", e.message, vm.output_buffer.trim()),
    }
}

fn both_modes(name: &str, source: &str, expected: &str) {
    for production in [false, true] {
        assert_eq!(run(name, production, source), expected, "production={production}");
    }
}

#[test]
fn a_file_the_extension_wrote_exists_once_reported() {
    both_modes(
        "write",
        r#"
        f = dir & "/out.pdf";
        writeOutput( fileExists( f ) );
        extWrite( f, "x", true );
        writeOutput( "|" & fileExists( f ) );
        "#,
        "false|true",
    );
}

#[test]
fn an_unreported_write_is_what_the_call_is_for() {
    // The remembered "absent" answer survives a write nobody mentioned. If this
    // starts to print true, the caching changed and `wrote` may not be needed.
    both_modes(
        "silent",
        r#"
        f = dir & "/out.pdf";
        fileExists( f );
        extWrite( f, "x", false );
        writeOutput( fileExists( f ) );
        "#,
        "false",
    );
}

#[test]
fn another_spelling_of_the_path_is_retired_too() {
    both_modes(
        "spelling",
        r#"
        writeOutput( fileExists( dir & "/./out.pdf" ) );
        extWrite( dir & "/out.pdf", "x", true );
        writeOutput( "|" & fileExists( dir & "/out.pdf" ) );
        "#,
        "false|true",
    );
}

#[test]
fn reporting_a_folder_covers_what_was_put_in_it() {
    both_modes(
        "tree",
        r#"
        t = dir & "/tree";
        writeOutput( directoryExists( t ) & fileExists( t & "/a/b/c.txt" ) );
        extTree( t );
        writeOutput( "|" & directoryExists( t ) & fileExists( t & "/a/b/c.txt" ) );
        "#,
        "falsefalse|truetrue",
    );
}

#[test]
fn a_removed_folder_takes_its_contents_with_it() {
    both_modes(
        "remove",
        r#"
        t = dir & "/tree";
        extTree( t );
        writeOutput( directoryExists( t ) & fileExists( t & "/a/b/c.txt" ) );
        extRemove( t );
        writeOutput( "|" & directoryExists( t ) & fileExists( t & "/a/b/c.txt" ) );
        "#,
        "truetrue|falsefalse",
    );
}

#[test]
fn a_rewritten_template_runs_its_new_code() {
    both_modes(
        "template",
        r#"
        extWrite( dir & "/part.cfm", "one", true );
        include "part.cfm";
        extWrite( dir & "/part.cfm", "two!", true );
        include "part.cfm";
        "#,
        "onetwo!",
    );
}

#[test]
fn a_relative_path_is_refused() {
    let out = run("relative", false, "writeOutput( extRelative() );");
    assert_eq!(out, "the path of a changed file must be absolute, not [some/file.txt]");
}
