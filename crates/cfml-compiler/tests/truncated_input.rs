//! Source cut off at any point must produce a parse error (or a parse), never a
//! panic or a stack overflow: the compiler runs on untrusted text, and a panic
//! or an overflow takes the whole host process with it.
//!
//! Each sample below is truncated at every character boundary and fed to both
//! the tag preprocessor and the parser, on an 8 MiB stack (the main-thread
//! default). A stack overflow aborts the test process; a panic is collected
//! and listed.

use cfml_compiler::parser::Parser;
use cfml_compiler::tag_ast::program_from_source;
use std::panic::{catch_unwind, AssertUnwindSafe};

const SAMPLES: &[&str] = &[
    // script openers and brackets
    "<cfscript>x = {a: 1, b: [1, 2, (3 + 4)], c: function(a) { return a; }};</cfscript>",
    "<cfscript>if (a) { b(); } else if (c) { d(); } else { e(); }</cfscript>",
    "<cfscript>for (i = 1; i <= 3; i++) { x[i] = \"s#i#t\" & 'q'; }</cfscript>",
    "<cfscript>try { f(); } catch (any e) { throw(e); } finally { g(); }</cfscript>",
    "<cfscript>switch (x) { case 1: y(); break; default: z(); }</cfscript>",
    "<cfscript>f = (a, b) => a + b; g = x ? y : z; h = a?.b.c[1]();</cfscript>",
    "<cfscript>component extends=\"a.b\" { property name=\"p\"; function init() { return this; } }</cfscript>",
    "<cfscript>q = queryExecute(\"select 1\", {id: {value: 1, cfsqltype: 'cf_sql_integer'}});</cfscript>",
    "<cfscript>transaction { x = 1; } lock name=\"n\" timeout=\"5\" { y(); } thread name=\"t\" { z(); }</cfscript>",
    "<cfscript>var s = \"a ## b #x[1]# c\"; /* block */ // line\n</cfscript>",
    // tags
    "<cfset prénom = 'Jean'><cfset ẞ = \"x#y#z\"><cfoutput>#prénom# #ẞ#</cfoutput>",
    "<cfif a EQ 1><cfset b = 2><cfelseif c><cfelse><cfset d = 3></cfif>",
    "<cfloop from=\"1\" to=\"3\" index=\"i\"><cfoutput>#i#</cfoutput></cfloop>",
    "<cfquery name=\"q\" datasource=\"ds\">select * from t where id = <cfqueryparam value=\"#id#\" cfsqltype=\"cf_sql_integer\"></cfquery>",
    "<cftransaction><cfquery name='q' datasource='d'>select 1</cfquery></cftransaction>",
    "<cftransaction>İİİİ<cfquery name='q' datasource='d'>select 1</cfquery></cftransaction>",
    "<cftry><cfthrow message=\"m\"><cfcatch type=\"any\"><cfrethrow></cfcatch><cffinally>x</cffinally></cftry>",
    "<cffunction name=\"f\" returntype=\"string\"><cfargument name=\"a\" default=#{ \"a\": 1 }#><cfreturn \"x\"></cffunction>",
    "<cfcomponent><cfproperty name=\"p\" type=\"string\"><cffunction name=\"f\"><cfreturn 1></cffunction></cfcomponent>",
    "<cfswitch expression=\"#x#\"><cfcase value=\"1\">a</cfcase><cfdefaultcase>b</cfdefaultcase></cfswitch>",
    "<cfhttp url=\"http://x\" method=\"post\"><cfhttpparam type=\"form\" name=\"a\" value=\"b\"></cfhttp>",
    "<cfmail to=\"a@b\" from=\"c@d\" subject=\"s\"><cfmailpart type=\"text\">t</cfmailpart><cfmailparam name=\"h\" value=\"v\"></cfmail>",
    "<cfsavecontent variable=\"v\">x</cfsavecontent><cfsilent><cfset a=1></cfsilent><cflock name=\"n\" timeout=\"1\">y</cflock>",
    "<cfinvoke component=\"c\" method=\"m\"><cfinvokeargument name=\"a\" value=\"b\"></cfinvoke>",
    "<cfparam name=\"x\" default=\"1\" type=\"numeric\"><cfinclude template=\"a.cfm\"><cfdump var=\"#x#\">",
    "<cffile action=\"write\" file=\"f\" output=\"o\"><cfdirectory action=\"list\" directory=\".\" name=\"d\">",
    "<cfset x = \"un'closed><!--- comment ---><!-- html --><cfset y = 1>",
    "<cf_custom a=\"1\" b=#x#><cfmodule template=\"t.cfm\" a=\"b\"></cf_custom>",
    "<cfset x = {a: [1, 2, {b: (1 + 2)}]}><cfset f = function(a) { return a; }>",
    "<cfoutput query=\"q\" group=\"g\">#q.a#<cfoutput>#q.b#</cfoutput></cfoutput>",
    "<cfdocument format=\"pdf\"><cfdocumentitem type=\"header\">h</cfdocumentitem></cfdocument>",
    "<cfstoredproc procedure=\"p\" datasource=\"d\"><cfprocparam value=\"1\"><cfprocresult name=\"r\"></cfstoredproc>",
    "``` <cfset a = 1> ```<cfscript>b = `` `x` ``;</cfscript>",
];

fn run(src: &str) -> Result<(), String> {
    catch_unwind(AssertUnwindSafe(|| {
        let _ = program_from_source(src, "t.cfm");
        let _ = Parser::new(src.to_string()).parse();
    }))
    .map_err(|e| {
        e.downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default()
    })
}

#[test]
fn truncated_sources_never_panic_or_overflow() {
    std::panic::set_hook(Box::new(|_| {}));
    let failures = std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let mut failures: Vec<String> = Vec::new();
            for sample in SAMPLES {
                let ends: Vec<usize> = sample
                    .char_indices()
                    .map(|(i, _)| i)
                    .chain(std::iter::once(sample.len()))
                    .collect();
                for end in ends {
                    let cut = &sample[..end];
                    if let Err(msg) = run(cut) {
                        failures.push(format!("{cut:?}: {msg}"));
                    }
                }
            }
            failures
        })
        .expect("spawn")
        .join()
        .expect("a stack overflow or an uncaught panic escaped");
    let _ = std::panic::take_hook();
    assert!(failures.is_empty(), "{} truncations panic:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn script_ending_after_open_brace_is_an_error() {
    // Parse in a thread: before the fix this overflowed the stack and aborted.
    for src in ["<cfscript>x = {</cfscript>", "<cfscript>x = {"] {
        let src = src.to_string();
        let r = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(move || Parser::new(src).parse().is_err())
            .unwrap()
            .join();
        assert_eq!(r.ok(), Some(true));
    }
}

#[test]
fn tag_cut_off_after_attribute_equals_does_not_panic() {
    for src in ["<cfquery name =", "<cfquery name=", "<cfset x =", "<cfoutput query ="] {
        assert!(run(src).is_ok(), "{src:?}");
    }
}

/// Broader sweep over real files: `TRUNCATION_FUZZ_DIR=tests cargo test -p
/// cfml-compiler --test truncated_input -- --ignored`. Every `STEP`th boundary.
#[test]
#[ignore]
fn truncation_sweep_over_a_directory() {
    let Ok(dir) = std::env::var("TRUNCATION_FUZZ_DIR") else { return };
    let step: usize = std::env::var("TRUNCATION_FUZZ_STEP").ok().and_then(|s| s.parse().ok()).unwrap_or(13);
    fn walk(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() { walk(&p, out) } else if matches!(p.extension().and_then(|x| x.to_str()), Some("cfm" | "cfc" | "cfs")) { out.push(p) }
        }
    }
    let mut files = Vec::new();
    walk(std::path::Path::new(&dir), &mut files);
    std::panic::set_hook(Box::new(|_| {}));
    let failures = std::thread::Builder::new().stack_size(8 * 1024 * 1024).spawn(move || {
        let mut f: Vec<String> = Vec::new();
        for p in files {
            let Ok(src) = std::fs::read_to_string(&p) else { continue };
            if src.len() > 40_000 { continue; } // prefixes of a big file cost O(n^2)
            if std::env::var("TRUNCATION_FUZZ_VERBOSE").is_ok() { eprintln!("{}", p.display()); }
            let ends: Vec<usize> = src.char_indices().map(|(i, _)| i).step_by(step).collect();
            for end in ends {
                if let Err(m) = run(&src[..end]) {
                    f.push(format!("{} @{end}: {m}", p.display()));
                    break;
                }
            }
        }
        f
    }).unwrap().join().expect("overflow or escaped panic");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A cftransaction with no datasource takes the first cfquery's. Lowering the
/// body changes its byte length for some characters (`İ` grows, `ẞ` shrinks),
/// so the offset found in the lowered copy must not be applied to the original:
/// it used to land inside a character and panic.
#[test]
fn transaction_datasource_found_after_characters_that_change_length_when_lowered() {
    let many = "İ".repeat(60);
    for lead in ["", many.as_str(), "ẞẞẞ ẞ", "ẞ", "é", "İ"] {
        let src = format!(
            "<cftransaction>{lead}<cfquery name=\"q\" datasource=\"thedsn\">select 1</cfquery></cftransaction>"
        );
        let prog = program_from_source(&src, "t.cfm").expect("converts");
        assert!(format!("{prog:?}").contains("thedsn"), "lead {lead:?}");
    }
}
