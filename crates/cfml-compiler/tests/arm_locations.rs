//! Each arm of a decision carries the location of its own keyword (PR 4), so a
//! consumer can attribute execution to the arm and not just to the statement.

use cfml_compiler::ast::*;
use cfml_compiler::parser::Parser;

fn statements(src: &str) -> Vec<Statement> {
    Parser::new(src.to_string())
        .parse()
        .expect("parse")
        .statements
        .into_iter()
        .filter_map(|n| if let CfmlNode::Statement(s) = n { Some(s) } else { None })
        .collect()
}

#[test]
fn if_arms_have_their_own_lines() {
    let src = "if (a) {\n  x = 1;\n} else if (b) {\n  x = 2;\n} elseif (c) {\n  x = 3;\n}\nelse {\n  x = 4;\n}";
    let Statement::If(i) = &statements(src)[0] else { panic!("not an if") };
    let lines: Vec<u32> = i.else_if.iter().map(|e| e.location.start.line).collect();
    assert_eq!(lines, vec![3, 5]);
    assert_eq!(i.else_location.map(|l| l.start.line), Some(8));
}

#[test]
fn if_without_else_has_no_else_location() {
    let Statement::If(i) = &statements("if (a) { x = 1; }")[0] else { panic!() };
    assert!(i.else_location.is_none());
}

#[test]
fn switch_arms_have_their_own_lines() {
    let src = "switch (a) {\n  case 1:\n    x = 1;\n    break;\n  case 2:\n    x = 2;\n    break;\n  default:\n    x = 3;\n}";
    let Statement::Switch(s) = &statements(src)[0] else { panic!("not a switch") };
    let lines: Vec<u32> = s.cases.iter().map(|c| c.location.start.line).collect();
    assert_eq!(lines, vec![2, 5]);
    assert_eq!(s.default_location.map(|l| l.start.line), Some(8));
}

#[test]
fn try_arms_have_their_own_lines() {
    let src = "try {\n  a();\n} catch (any e) {\n  b();\n} catch (foo e2) {\n  c();\n} finally {\n  d();\n}";
    let Statement::Try(t) = &statements(src)[0] else { panic!("not a try") };
    let lines: Vec<u32> = t.catches.iter().map(|c| c.location.start.line).collect();
    assert_eq!(lines, vec![3, 5]);
    assert_eq!(t.finally_location.map(|l| l.start.line), Some(7));
}
