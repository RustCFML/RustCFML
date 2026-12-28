//! What a malformed tag reports. The tag front-end builds every tag itself, so
//! these messages are its own: each names the tag (or the attribute) and, for an
//! expression that does not parse, the line and column in the template.

use cfml_compiler::tag_ast::program_from_source;

fn err(src: &str) -> String {
    match program_from_source(src, "t.cfm") {
        Ok(_) => panic!("expected an error for: {src}"),
        Err(e) => e,
    }
}

/// `src` fails with a message that contains every one of `needles`.
fn fails_with(src: &str, needles: &[&str]) {
    let e = err(src);
    for n in needles {
        assert!(e.contains(n), "`{src}` reported `{e}`, which lacks `{n}`");
    }
}

#[test]
fn a_result_attribute_that_is_not_a_variable_names_tag_and_attribute() {
    fails_with(r#"<cfhttp url="http://x" result="f()"></cfhttp>"#, &["<cfhttp>", "result=\"f()\"", "not a variable", "line 1"]);
    fails_with("\n<cfdirectory action=\"list\" directory=\".\" name=\"f()\">", &["<cfdirectory>", "name=\"f()\"", "not a variable", "line 2"]);
    fails_with(r#"<cfimage action="read" source="a.png" name="f()">"#, &["<cfimage>", "name=\"f()\"", "not a variable"]);
    fails_with(r#"<cffile action="read" file="a.txt" variable="f()">"#, &["<cffile>", "variable=\"f()\"", "not a variable"]);
    fails_with(r#"<cfinvoke component="c" method="m" returnvariable="f()">"#, &["<cfinvoke>", "returnvariable=\"f()\"", "not a variable"]);
    fails_with(r#"<cfzip action="list" file="a.zip" name="f()">"#, &["<cfzip>", "name=\"f()\"", "not a variable"]);
    fails_with(r#"<cfexecute name="ls" variable="f()"></cfexecute>"#, &["<cfexecute>", "variable=\"f()\"", "not a variable"]);
    fails_with(r#"<cfparam name="f()" default="1">"#, &["<cfparam>", "name=\"f()\"", "not a variable"]);
}

#[test]
fn an_attribute_expression_that_does_not_parse_reports_its_position() {
    for src in [
        "<cfheader name=\"x\" value=\"#f(1#\">",
        "\n<cfdump var=\"#f(1#\">",
        "<cfthrow message=\"#f(1#\">",
        "<cfsleep time=\"#f(1#\">",
        "<cfhttp url=\"#f(1#\" result=\"r\"></cfhttp>",
        "<cfdirectory action=\"list\" directory=\"#f(1#\" name=\"q\">",
        "<cfswitch expression=\"f(1\"><cfcase value=\"1\">a</cfcase></cfswitch>",
        "<cfset x = f(1>",
    ] {
        let e = err(src);
        // The position is the tag's: the line (and column) it starts at in the template.
        let line = if src.starts_with('\n') { 2 } else { 1 };
        assert!(e.contains(&format!("[line {line}, col ")), "`{src}` reported `{e}`");
    }
}

#[test]
fn a_body_tag_without_its_closer_uses_the_engine_wording() {
    for tag in ["cfmail", "cfswitch", "cfsavecontent", "cfsilent", "cflock", "cfmarkdown", "cfquery"] {
        let src = if tag == "cfquery" { "<cfquery name=\"q\">select 1".to_string() } else { format!("<{tag} expression=\"1\" name=\"n\">x") };
        if tag == "cfquery" {
            // No SQL at all is a run-time error in Lucee, not a compile-time one.
            assert!(program_from_source(&src, "t.cfm").is_ok());
            continue;
        }
        fails_with(&src, &[&format!("No matching end tag found for tag [{tag}]")]);
    }
}

#[test]
fn declaration_tags_name_what_is_wrong() {
    fails_with("<cfproperty name=\"x\">", &["<cfproperty>", "only allowed inside <cfcomponent>", "line 1"]);
    fails_with("<cfcomponent>\n<cffunction access=\"public\"></cffunction></cfcomponent>", &["<cffunction>", "needs a name", "line 2"]);
    // A body tag with no closer.
    fails_with("<cfcomponent><cffunction name=\"f\"></cfcomponent>", &["No matching end tag found for tag [cffunction]"]);
    fails_with("<cfcomponent>", &["No matching end tag found for tag [cfcomponent]"]);
    fails_with("<cfinterface>", &["No matching end tag found for tag [cfinterface]"]);
}

#[test]
fn a_loop_variable_that_is_not_a_variable_names_tag_and_attribute() {
    for (src, attr) in [
        (r##"<cfloop from="1" to="3" index="a b">x</cfloop>"##, "index=\"a b\""),
        (r##"<cfloop array="#a#" item="f()">x</cfloop>"##, "item=\"f()\""),
        (r##"<cfloop array="#a#" item="it" index="1x">x</cfloop>"##, "index=\"1x\""),
        (r##"<cfloop list="a,b" index="f()">x</cfloop>"##, "index=\"f()\""),
        (r##"<cfloop collection="#s#" item="v" key="k k">x</cfloop>"##, "key=\"k k\""),
        (r##"<cfloop query="q" item="r r">x</cfloop>"##, "index=\"r r\""),
        (r##"<cfloop file="#p#" index="l l">x</cfloop>"##, "index=\"l l\""),
    ] {
        fails_with(src, &["<cfloop>", attr, "not a variable", "line 1"]);
    }
}

#[test]
fn a_loop_attribute_that_does_not_parse_reports_the_tags_position() {
    for src in [
        "<cfloop from=\"f(1\" to=\"3\" index=\"i\">x</cfloop>",
        "\n<cfloop times=\"#f(1#\">x</cfloop>",
        "\n<cfloop condition=\"f(1\">x</cfloop>",
        "\n<cfloop array=\"#f(1#\" item=\"a\">x</cfloop>",
        "\n<cfloop query=\"f(1\">x</cfloop>",
        "\n<cfloop query=\"q\" startrow=\"f(1\">x</cfloop>",
        "\n<cfoutput query=\"q\" maxrows=\"f(1\">x</cfoutput>",
        "\n<cfoutput query=\"f(1\" group=\"a\">x</cfoutput>",
    ] {
        let e = err(src);
        let line = if src.starts_with('\n') { 2 } else { 1 };
        assert!(e.contains(&format!("[line {line}, col ")), "`{src}` reported `{e}`");
    }
}

#[test]
fn a_form_that_cannot_work_is_refused() {
    // A bare `<cfloop>` is not an error: Lucee runs its body once (tests/tags/test_loop_group_mixed.cfm).
    fails_with(r##"<cfloop wibble="1">x</cfloop>"##, &["no recognised loop form", "wibble"]);
    fails_with(r##"<cfloop times="2" index="i">x</cfloop>"##, &["no other attributes are allowed", "index"]);
    fails_with(r##"<cfloop array="#a#">x</cfloop>"##, &["<cfloop> array requires an item or index attribute"]);
}

#[test]
fn a_loop_or_output_without_its_closer_uses_the_engine_wording() {
    fails_with(r##"<cfloop from="1" to="2" index="i">x"##, &["No matching end tag found for tag [cfloop]"]);
    fails_with(r##"<cfloop query="q">x"##, &["No matching end tag found for tag [cfloop]"]);
    fails_with(r##"<cfoutput query="q">x"##, &["No matching end tag found for tag [cfoutput]"]);
    fails_with(r##"<cfoutput query="q" group="a">x"##, &["No matching end tag found for tag [cfoutput]"]);
}
