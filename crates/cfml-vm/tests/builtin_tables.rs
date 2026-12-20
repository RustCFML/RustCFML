//! `BuiltinTables` is built once per process and copied into every VM
//! (`install_builtin_tables`). A VM must still behave as if it had registered
//! the builtins itself: builtins resolve, and nothing one VM does to its copy
//! reaches another.

use cfml_codegen::compiler::CfmlCompiler;
use cfml_compiler::parser::Parser;
use cfml_stdlib::builtins::{get_builtin_functions, get_builtins};
use cfml_vm::{BuiltinTables, CfmlVirtualMachine};

fn run(tables: &BuiltinTables, src: &str) -> String {
    let program = CfmlCompiler::new().compile(Parser::new(src.to_string()).parse().unwrap());
    let mut vm = CfmlVirtualMachine::new(program);
    vm.install_builtin_tables(tables);
    vm.execute().unwrap();
    vm.get_output()
}

#[test]
fn builtins_resolve_from_installed_tables() {
    let tables = BuiltinTables::new(get_builtins(), get_builtin_functions());
    assert_eq!(run(&tables, r#"writeOutput(len("abc") & uCase("x"));"#), "3X");
    // Mixed-case and dynamic calls go through the lowercased index.
    assert_eq!(run(&tables, r#"writeOutput(LEN("abcd")); writeOutput(evaluate("lcase('Q')"));"#), "4q");
}

#[test]
fn vms_sharing_tables_are_independent() {
    let tables = BuiltinTables::new(get_builtins(), get_builtin_functions());
    // One VM shadows a builtin name with a variable; the next VM from the same
    // tables must not see it.
    run(&tables, r#"len = 5; uCase = "shadowed"; writeOutput(len);"#);
    assert_eq!(run(&tables, r#"writeOutput(len("ab") & uCase("y"));"#), "2Y");
}

#[test]
fn installing_into_a_vm_with_globals_keeps_them() {
    let tables = BuiltinTables::new(get_builtins(), get_builtin_functions());
    let program = CfmlCompiler::new().compile(Parser::new(r#"writeOutput(len("xyz"));"#.to_string()).parse().unwrap());
    let mut vm = CfmlVirtualMachine::new(program);
    vm.globals.insert("preexisting".to_string(), cfml_common::dynamic::CfmlValue::Int(1));
    vm.install_builtin_tables(&tables);
    assert!(vm.globals.get("preexisting").is_some());
    vm.execute().unwrap();
    assert_eq!(vm.get_output(), "3");
}

fn vm_with(tables: &BuiltinTables, src: &str) -> CfmlVirtualMachine {
    let program = CfmlCompiler::new().compile(Parser::new(src.to_string()).parse().unwrap());
    let mut vm = CfmlVirtualMachine::new(program);
    vm.install_builtin_tables(tables);
    vm
}

fn native_probe(_: Vec<cfml_common::dynamic::CfmlValue>) -> cfml_common::vm::CfmlResult {
    Ok(cfml_common::dynamic::CfmlValue::string("native".to_string()))
}

#[test]
fn vms_share_the_builtin_map_until_one_writes() {
    let tables = BuiltinTables::new(get_builtins(), get_builtin_functions());
    let mut a = vm_with(&tables, r#"writeOutput(len("a"));"#);
    let b = vm_with(&tables, r#"writeOutput(len("bb"));"#);
    let c = vm_with(&tables, r#"writeOutput(len("ccc"));"#);
    assert!(a.builtins.shares_storage_with(&b.builtins), "a fresh VM must not copy the map");
    assert!(b.builtins.shares_storage_with(&c.builtins));
    // A writes: it gets its own copy; B and C are untouched and still share.
    a.register_native_fn("pocNativeProbe", native_probe);
    assert!(!a.builtins.shares_storage_with(&b.builtins));
    assert!(b.builtins.shares_storage_with(&c.builtins));
    assert!(a.builtins.contains_key("pocNativeProbe"));
    assert!(!b.builtins.contains_key("pocNativeProbe"), "a registration leaked into another VM");
    assert!(!c.builtins.contains_key("pocNativeProbe"));
}

#[test]
fn a_native_function_registered_in_one_vm_is_not_callable_in_another() {
    let tables = BuiltinTables::new(get_builtins(), get_builtin_functions());
    let mut a = vm_with(&tables, r#"writeOutput(pocNativeProbe());"#);
    a.register_native_fn("pocNativeProbe", native_probe);
    a.execute().unwrap();
    assert_eq!(a.get_output(), "native");
    let mut b = vm_with(&tables, r#"writeOutput(pocNativeProbe());"#);
    assert!(b.execute().is_err(), "the second VM must not see the first VM's native function");
    // and the lowercased name index of a fresh VM does not know it either
    assert_eq!(run(&tables, r#"writeOutput(isDefined("pocNativeProbe") ? "yes" : "no");"#), "no");
}

#[test]
fn page_globals_and_removals_in_one_vm_do_not_reach_another() {
    use cfml_common::dynamic::CfmlValue;
    let tables = BuiltinTables::new(get_builtins(), get_builtin_functions());
    let mut a = vm_with(&tables, "");
    let b = vm_with(&tables, "");
    assert!(a.globals.is_shared() && b.globals.is_shared(), "a fresh VM must share the builtin values");
    a.globals.insert("pagevar".to_string(), CfmlValue::Int(7));
    a.globals.shift_remove("len"); // a builtin's function value: takes a private copy
    a.globals.insert("uCase".to_string(), CfmlValue::string("shadowed".to_string()));
    assert!(a.globals.get("len").is_none());
    assert_eq!(a.globals.get("ucase").map(|v| v.as_string()), Some("shadowed".to_string()));
    // B is untouched.
    assert!(b.globals.get("pagevar").is_none());
    assert!(matches!(b.globals.get("len"), Some(CfmlValue::Function(_))));
    assert!(matches!(b.globals.get("uCase"), Some(CfmlValue::Function(_))));
    assert!(b.globals.is_shared());
}

#[test]
fn an_ordinary_page_leaves_the_builtin_map_and_globals_shared() {
    // Guards the per-request win: a page that sets variables, defines and calls
    // functions, uses structs/arrays and builtins must not make its VM copy the
    // ~730-entry builtin map or the globals base. If a later change reaches
    // `vm.builtins` / `vm.globals` through a `&mut` path on a hot route, this
    // fails instead of silently becoming a per-request clone.
    let tables = BuiltinTables::new(get_builtins(), get_builtin_functions());
    let src = r#"
        x = 1; s = { a: 1, b: [1,2,3] }; s.c = "z"; arrayAppend(s.b, 4);
        function twice(n) { return n * 2; }
        writeOutput(twice(x) & len("abc") & structKeyExists(s, "a") & arrayLen(s.b));
        for (i = 1; i <= 3; i++) { x += i; }
        writeOutput(uCase("done") & isDefined("x"));
    "#;
    let mut a = vm_with(&tables, src);
    let fresh = vm_with(&tables, "");
    a.execute().unwrap();
    assert!(a.globals.is_shared(), "running an ordinary page copied the globals base");
    assert!(a.builtins.shares_storage_with(&fresh.builtins), "running an ordinary page copied the builtin map");
    assert!(a.get_output().starts_with("2"), "unexpected page output: {}", a.get_output());
}
