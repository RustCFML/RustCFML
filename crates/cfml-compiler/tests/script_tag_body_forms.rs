//! Script forms of tags that Lucee accepts and that used to be parse errors:
//! a tag with a body and no attributes (`documentsection { … }`), the
//! function form with a body (`cfdocument( format="pdf" ) { … }`), and a tag
//! call whose attributes are separated by spaces (`cfloop( from="1" to="2" )`).
//! Found running Lucee's PDF extension specs on RustCFML.

use cfml_compiler::parser::Parser;

fn parses(source: &str) -> bool {
    Parser::new(source.to_string()).parse().is_ok()
}

#[test]
fn a_body_with_no_attributes() {
    assert!(parses(
        r#"document format="pdf" name="x" { documentsection { echo( "a" ); } documentSection name="two" { echo( "b" ); } }"#
    ));
    assert!(parses(r#"cfdocumentsection { echo( "a" ); }"#));
}

#[test]
fn the_function_form_with_a_body() {
    assert!(parses(r#"cfdocument( format = "PDF" filename = f ) { echo( "z" ); }"#));
    assert!(parses(r#"cfdocument( format="PDF", name="local.v" ) { defaultDocumentSection(); }"#));
}

#[test]
fn tag_call_attributes_without_commas() {
    assert!(parses(r#"cfloop( from = "1" to = "2" index = "i" ) { echo( i ); }"#));
    assert!(parses(r#"cfloop( from="1", to="2" index="j" ) { echo( j ); }"#));
}

#[test]
fn ordinary_code_is_unchanged() {
    // A variable named like a tag, and a UDF whose name starts "cf".
    assert!(parses(r#"document = { a: 1 }; x = document.a;"#));
    assert!(parses(r#"function cfdoc( a ) { return a; } y = cfdoc( 2 );"#));
    // The function form without a body stays an ordinary call.
    assert!(parses(r#"cfdocument( format="PDF", name="v" );"#));
    // A UDF call still needs its commas, as on Lucee.
    assert!(!parses(r#"y = f( a = 1 b = 2 );"#));
}
