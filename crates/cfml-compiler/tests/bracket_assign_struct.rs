//! `[a=1]` is an ORDERED struct literal, like `[a:1]` (Lucee: a bracket
//! element is a function argument, and a first named argument — `k:v` or
//! `k=v` — selects `_literalOrderedStruct`). It must not parse as an array
//! holding an assignment, which would also assign the variable `a`.

use cfml_compiler::parser::Parser;

fn dbg(src: &str) -> String {
    let mut p = Parser::new(src.to_string());
    format!("{:?}", p.parse().unwrap())
}

#[test]
fn bracket_equals_is_an_ordered_struct_not_an_assignment() {
    for src in ["x = [a=1];", "x = [a:1];"] {
        let d = dbg(src);
        assert!(d.contains("Struct("), "{src}: {d}");
        assert!(d.contains("ordered: true"), "{src}: {d}");
    }
}

#[test]
fn bracket_equals_has_no_inner_assignment() {
    // The only assignment is `x =`; `a=1` is a key/value pair.
    let d = dbg("x = [a=1, b=2];");
    assert!(d.contains("ordered: true"), "{d}");
    assert_eq!(d.matches("Assign").count(), dbg("x = [a:1, b:2];").matches("Assign").count(), "{d}");
}

#[test]
fn plain_array_is_still_an_array() {
    let d = dbg("x = [1, 2];");
    assert!(d.contains("Array("), "{d}");
    assert!(!d.contains("ordered: true"), "{d}");
}
