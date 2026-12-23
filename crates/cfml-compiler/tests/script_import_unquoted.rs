//! The unquoted script `import java.lang.String;` is the same statement as the
//! quoted `import "java.lang.String";` (Lucee accepts both). It used to parse
//! `import java` and then read `.lang.String` as an expression, failing at
//! runtime with "variable [LANG] doesn't exist".

use cfml_compiler::ast::{CfmlNode, Statement};
use cfml_compiler::parser::Parser;

/// (path, alias) of every top-level import, plus the number of other statements.
fn imports(src: &str) -> (Vec<(String, Option<String>)>, usize) {
    let program = Parser::new(src.to_string()).parse().expect("parses");
    let mut imps = Vec::new();
    let mut other = 0;
    for node in &program.statements {
        match node {
            CfmlNode::Statement(Statement::Import(i)) => imps.push((i.path.clone(), i.alias.clone())),
            _ => other += 1,
        }
    }
    (imps, other)
}

#[test]
fn unquoted_equals_quoted() {
    let (q, _) = imports("import \"java.lang.String\";\n");
    let (u, _) = imports("import java.lang.String;\n");
    assert_eq!(q, u);
    assert_eq!(u, vec![("java.lang.String".to_string(), None)]);
}

#[test]
fn unquoted_forms() {
    let (u, other) = imports("import com.foo.*;\nimport java:java.util.List;\nimport a.b.C\nx = 1;\n");
    assert_eq!(
        u.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(),
        vec!["com.foo.*", "java:java.util.List", "a.b.C"]
    );
    assert_eq!(other, 1, "the statement after a semicolon-less import is its own statement");
}

#[test]
fn import_stays_usable_as_an_identifier() {
    let (u, other) = imports("import = 5;\nimport.x = 1;\ny = import(2);\n");
    assert!(u.is_empty());
    assert_eq!(other, 3);
}

#[test]
fn alias_is_only_taken_after_as() {
    let (u, other) = imports("import a.b.C as D;\nimport e.F\ny = 2;\n");
    assert_eq!(u[0], ("a.b.C".to_string(), Some("D".to_string())));
    assert_eq!(u[1], ("e.F".to_string(), None));
    assert_eq!(other, 1);
}
