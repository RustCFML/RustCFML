//! `astFromString` / `astFromPath` describe a source; they must not read the file system for it.
//! A `<cfimport taglib=...>` in a tag island of a script or component used to open the taglib's
//! directory and read its `.tld` files with `std::fs`, outside the sandbox and the virtual file system.

use cfml_compiler::ast_value::ast_from_source;
use cfml_compiler::tag_ast::program_from_source;

fn dump(v: &cfml_common::dynamic::CfmlValue) -> String {
    format!("{v:?}")
}

/// A taglib whose `.tld` maps the tag `thing` to `mapped_file.cfm`.
fn taglib() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("rcfml-astlib-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("lib.tld"), "<taglib><tag><name>thing</name><tag-file>mapped_file.cfm</tag-file></tag></taglib>").unwrap();
    dir
}

#[test]
fn describing_a_script_with_a_cfimport_island_does_not_read_the_taglib() {
    let dir = taglib();
    let lib = dir.to_string_lossy().replace('\\', "/");
    let src = format!("component {{ function f() {{ ```<cfimport taglib=\"{lib}\" prefix=\"ui\"><ui:thing a=\"1\"/>``` }} }}");
    // Control: compiling for execution does read the taglib, so the fixture is meaningful.
    let compiled = format!("{:?}", program_from_source(&src, "t.cfc").expect("compiles"));
    // The AST must not have consulted the `.tld`.
    let ast = dump(&ast_from_source(&src, "t.cfc", false).expect("parses"));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(compiled.contains("mapped_file.cfm"), "fixture: the compile path should read the .tld");
    assert!(!ast.contains("mapped_file.cfm"), "astFromString read the taglib's .tld from disk");
}
