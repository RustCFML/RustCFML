//! Regression for GH #545: `<cfinvokeargument name="#expr#">` must evaluate
//! `name` like any other interpolated attribute. Previously `strip_hashes`
//! turned the expression text into a quoted literal key — so `#n#` became the
//! key `"n"`, `x#n#` became `"xn"`, and nested double quotes inside `#...#`
//! produced unparseable script (`"listFirst( key, "=" )"`).
//!
//! Keys are built as `("" & <expr>)` so a bare identifier from `#n#` is a
//! computed key, not a literal struct-key name. The front-end builds the call
//! into the tree directly, so the tests read the tree, rendered back to a
//! compact expression text.

use cfml_ast::ast::*;
use cfml_tags::tag_ast::parse_template;

fn render(e: &Expression) -> String {
    match e {
        Expression::Literal(l) => match &l.value {
            LiteralValue::String(s) => format!("\"{s}\""),
            other => format!("{other:?}"),
        },
        Expression::Identifier(i) => i.name.clone(),
        Expression::BinaryOp(b) if matches!(b.operator, BinaryOpType::Concat) => {
            format!("({} & {})", render(&b.left), render(&b.right))
        }
        Expression::FunctionCall(c) => {
            format!("{}({})", render(&c.name), c.arguments.iter().map(render).collect::<Vec<_>>().join(", "))
        }
        other => format!("?{other:?}"),
    }
}

/// The (key, value) pairs of the argument struct `<cfinvoke>` is called with.
fn arguments(src: &str) -> Vec<(String, String)> {
    let program = parse_template(src, "t.cfm").expect("front-end handles it");
    let Some(CfmlNode::Statement(Statement::Expression(stmt))) = program.statements.into_iter().next() else {
        panic!("no statement");
    };
    let Expression::BinaryOp(assign) = stmt.expr else { panic!("not an assignment") };
    let Expression::FunctionCall(call) = *assign.right else { panic!("not a call") };
    let Some(Expression::Struct(s)) = call.arguments.get(2) else { panic!("no argument struct") };
    s.pairs.iter().map(|(k, v)| (render(k), render(v))).collect()
}

fn one(name: &str, value: &str) -> (String, String) {
    let src = format!(r##"<cfinvoke method="f" returnvariable="r"><cfinvokeargument name="{name}" value="{value}"></cfinvoke>"##);
    let mut pairs = arguments(&src);
    assert_eq!(pairs.len(), 1, "{src}");
    pairs.remove(0)
}

#[test]
fn static_name_still_string_key() {
    assert_eq!(one("a", "1"), (r#"("" & "a")"#.into(), r#""1""#.into()));
}

#[test]
fn dollar_name_still_string_key() {
    assert_eq!(one("$", "#scope#"), (r#"("" & "$")"#.into(), "scope".into()));
}

#[test]
fn name_hash_variable_evaluates() {
    // The key is the variable `n`, not the literal key "n".
    assert_eq!(one("#n#", "1"), (r#"("" & n)"#.into(), r#""1""#.into()));
}

#[test]
fn name_prefix_plus_interpolation_evaluates() {
    // `x#n#` concatenates the literal x with the evaluated n, not the key "xn".
    assert_eq!(one("x#n#", "1"), (r#"(("" & "x") & n)"#.into(), r#""1""#.into()));
}

#[test]
fn name_listfirst_single_quoted_delimiter_evaluates() {
    assert_eq!(one("#listFirst( key, '=' )#", "1").0, r#"("" & listFirst(key, "="))"#);
}

#[test]
fn name_listfirst_double_quoted_delimiter_evaluates() {
    // Nested double quotes inside `#...#` survive as expression text.
    assert_eq!(one(r#"#listFirst( key, "=" )#"#, "1").0, r#"("" & listFirst(key, "="))"#);
}

#[test]
fn value_with_nested_double_quotes_still_evaluates() {
    assert_eq!(one("b", r#"#listLast( key, "=" )#"#), (r#"("" & "b")"#.into(), r#"listLast(key, "=")"#.into()));
}
