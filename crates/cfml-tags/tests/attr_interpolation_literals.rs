//! Tag attributes that the lowering used to write as double-quoted string literals must still evaluate
//! `#expr#`: `<cfloginuser name="#user#">`, `<cfexit method="#m#">`, and the `type` and `pattern` of
//! `<cfparam>`. Passing them as plain text made `getAuthUser()` return the text `#user#`, and a
//! `type="#t#"` skip validation.

use cfml_tags::tag_ast;

fn dump(src: &str) -> String {
    format!("{:?}", tag_ast::program_from_source(src, "t.cfm").expect("the front-end builds it"))
}

fn assert_evaluated(src: &str, variable: &str) {
    let d = dump(src);
    assert!(d.contains(variable), "`{variable}` is not read at run time in: {d}");
    assert!(!d.contains(&format!("String(\"#{variable}#\")")), "`#{variable}#` passed as text in: {d}");
}

#[test]
fn cfloginuser_values_are_evaluated() {
    assert_evaluated(r##"<cfloginuser name="#theUser#" password="#thePass#" roles="#theRoles#">"##, "theUser");
    assert_evaluated(r##"<cfloginuser name="#theUser#" password="#thePass#" roles="#theRoles#">"##, "theRoles");
}

#[test]
fn cfexit_method_is_evaluated() {
    assert_evaluated(r##"<cfexit method="#themethod#">"##, "themethod");
}

#[test]
fn cfparam_type_and_pattern_are_evaluated() {
    assert_evaluated(r##"<cfparam name="x" default="1" type="#thetype#">"##, "thetype");
    assert_evaluated(r##"<cfparam name="x" default="1" type="regex" pattern="^#thePat#$">"##, "thePat");
}

#[test]
fn plain_values_stay_text() {
    let d = dump(r#"<cfloginuser name="bob" password="pw" roles="admin">"#);
    assert!(d.contains("String(\"bob\")") && d.contains("String(\"admin\")"), "{d}");
    // A quote in a value is data, not the end of the string.
    let d = dump(r#"<cfparam name="x" default="1" type="regex" pattern='a"b'>"#);
    assert!(d.contains("a\\\"b") || d.contains("a\"b"), "{d}");
}
