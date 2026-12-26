//! `astFromString` runs on a string a request supplies: whatever the string
//! holds (non-ASCII names, source cut off anywhere) it must answer with a
//! value or an error, not panic. A panic cannot be caught by CFML code.

use cfml_compiler::ast_value::ast_from_source;
use std::panic::{catch_unwind, AssertUnwindSafe};

const SAMPLES: &[&str] = &[
    "<cfset prénom = 'Jean'><cfset var ẞ = 1><cfset ñ = {a: [1, (2 + 3)]}>",
    "<cfif prénom EQ 'é'><cfset ü = 1><cfelseif ö><cfelse><cfset ß = 2></cfif>",
    "<cfloop from=\"1\" to=\"3\" index=\"é\"><cfoutput>#é#</cfoutput></cfloop>",
    "<cffunction name=\"fé\"><cfargument name=\"à\" default=#{ \"a\": 1 }#><cfreturn à></cffunction>",
    "<cfquery name=\"q\" datasource=\"d\">select <cfqueryparam value=\"#ä#\"></cfquery>",
    "<cftransaction>İİ<cfquery name=\"q\" datasource=\"d\">x</cfquery></cftransaction>",
    "<cfscript>x = {a: 1, b: [1, 2], c: function(é) { return é; }};</cfscript>",
    "component { function f() { ```<cfset ẞ = 1><cfoutput>#ẞ#</cfoutput>``` } }",
    "<cftry><cfthrow message=\"é\"><cfcatch type=\"any\"><cfrethrow></cfcatch></cftry>",
];

fn run(src: &str, tag: bool) -> Result<(), String> {
    catch_unwind(AssertUnwindSafe(|| {
        let _ = ast_from_source(src, "t.cfm", tag);
    }))
    .map_err(|e| {
        e.downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default()
    })
}

#[test]
fn ast_of_tag_code_with_non_ascii_names_does_not_panic() {
    for src in ["<cfset prénom = 'Jean'>", "<cfset é = 1>", "<cfset var é = 1>", "<cfset ẞẞ = 1>"] {
        assert!(run(src, true).is_ok(), "{src:?}");
    }
    // The value is still read: `var` is a declaration only when whitespace follows it.
    let v = ast_from_source("<cfset var x = 1>", "t.cfm", true).expect("parses");
    assert!(format!("{v:?}").contains("var"));
}

#[test]
fn ast_of_truncated_sources_does_not_panic() {
    std::panic::set_hook(Box::new(|_| {}));
    let mut failures = Vec::new();
    for sample in SAMPLES {
        let ends = sample.char_indices().map(|(i, _)| i).chain(std::iter::once(sample.len()));
        for end in ends.collect::<Vec<_>>() {
            for tag in [true, false] {
                if let Err(m) = run(&sample[..end], tag) {
                    failures.push(format!("tag={tag} {:?}: {m}", &sample[..end]));
                }
            }
        }
    }
    let _ = std::panic::take_hook();
    assert!(failures.is_empty(), "{} truncations panic:\n{}", failures.len(), failures.join("\n"));
}
