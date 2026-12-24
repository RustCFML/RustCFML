//! Every tag is ONE counted statement, at the tag's position, hit once per execution of
//! the tag. The builders of the tag front-end lower several tags to many statements (a
//! `<cfloop>` to a step variable, a counter, the loop, a cursor move per row; a lock to
//! an acquire call and a `try`; ...), all given the tag's location; before they were
//! marked generated, each was a counted statement at that position and the report summed
//! them: a `<cfloop>` line read 3 hits for one entry.
//!
//! Registered statements per tag fixture, BEFORE -> AFTER (statements the recorder
//! registered at the tag's position):
//!
//! | tag | before | after |
//! |---|---|---|
//! | `<cfloop from= to=>` | 3 | 1 |
//! | `<cfloop query=>` | 21 | 1 |
//! | `<cfoutput query=>` | 20 | 1 (+ the row text) |
//! | `<cfoutput query= group=>` | 26 | 1 (+ one per nested tag) |
//! | `<cflock>` | 5 | 1 |
//! | `<cftransaction>` | 7 | 1 |
//! | `<cfsilent>`, `<cfsavecontent>` | 2 | 1 |
//! | `<cfparam>` | 2 | 1 |
//! | `<cfargument default=>` | 2 | 1 |
//! | `<cfcase>` | 2 (body text + its `break`) | 1 |
//! | whitespace inside `<cfoutput>` | 1 each | 0 |
//!
//! Coverage is process-global, so this is its own test binary and one test.

use cfml_codegen::compiler::CfmlCompiler;
use cfml_coverage as coverage;
use cfml_compiler::tag_ast;
use cfml_stdlib::builtins::{get_builtin_functions, get_builtins};
use cfml_vm::CfmlVirtualMachine;
use std::collections::BTreeMap;

/// Compile (and, if `run`, execute) a template; the figures of its statements by line:
/// `line -> hits` of every statement that starts there, in column order, merged by
/// position exactly as the report does, and the number of sites the compiler registered.
fn statements(path: &str, src: &str, run: bool) -> (BTreeMap<u32, Vec<u64>>, usize) {
    coverage::enable();
    let (p, s) = (path.to_string(), src.to_string());
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            let program = tag_ast::parse_template(&s, &p).expect("front-end handles it");
            let program = CfmlCompiler::new().with_coverage_path(Some(&p)).compile(program);
            if run {
                let mut vm = CfmlVirtualMachine::new(program);
                for (name, value) in get_builtins() {
                    vm.globals.insert(name, value);
                }
                for (name, func) in get_builtin_functions() {
                    vm.builtins.insert(name, func);
                }
                let _ = vm.execute();
            }
        })
        .unwrap()
        .join()
        .unwrap();
    let raw = coverage::raw_statements(path).len();
    let report = coverage::snapshot();
    let file = report.iter().find(|f| f.path == path).expect("file reported");
    let mut by_line: BTreeMap<u32, Vec<u64>> = BTreeMap::new();
    for st in &file.statements {
        by_line.entry(st.start.line).or_default().push(st.hits);
    }
    (by_line, raw)
}

struct Case {
    name: &'static str,
    src: &'static str,
    run: bool,
    /// `(line, hits of the statements that start on it)`; lines not listed hold none.
    lines: &'static [(u32, &'static [u64])],
}


#[test]
fn a_tag_is_one_counted_statement() {
    let cases: Vec<Case> = vec![
        Case { name: "cfset", src: "<cfset a = 1>\n<cfset b = a + 1><cfset c = 2>\n<cfreturn>\n", run: true, lines: &[(1, &[1]), (2, &[1, 1]), (3, &[1])] },
        Case {
            name: "cfloop from/to",
            src: "<cfloop from=\"1\" to=\"3\" index=\"i\">\n<cfset s = i>\n</cfloop>\n",
            run: true,
            lines: &[(1, &[1]), (2, &[3])],
        },
        Case {
            name: "cfloop from/to with a step",
            src: "<cfloop from=\"3\" to=\"1\" step=\"-1\" index=\"i\">\n<cfset s = i>\n</cfloop>\n",
            run: true,
            lines: &[(1, &[1]), (2, &[3])],
        },
        Case { name: "cfloop times", src: "<cfloop times=\"3\">\n<cfset s = 1>\n</cfloop>\n", run: true, lines: &[(1, &[1]), (2, &[3])] },
        Case {
            name: "cfloop condition",
            src: "<cfset k = 0>\n<cfloop condition=\"k lt 3\">\n<cfset k = k + 1>\n</cfloop>\n",
            run: true,
            lines: &[(1, &[1]), (2, &[1]), (3, &[3])],
        },
        Case { name: "cfloop list", src: "<cfloop list=\"a,b,c\" index=\"x\">\n<cfset s = x>\n</cfloop>\n", run: true, lines: &[(1, &[1]), (2, &[3])] },
        Case {
            name: "cfloop array item+index",
            src: "<cfset arr = [1,2]>\n<cfloop array=\"#arr#\" item=\"x\" index=\"i\">\n<cfset s = x>\n</cfloop>\n",
            run: true,
            lines: &[(1, &[1]), (2, &[1]), (3, &[2])],
        },
        Case {
            name: "cfloop array item",
            src: "<cfset arr = [1,2]>\n<cfloop array=\"#arr#\" index=\"x\">\n<cfset s = x>\n</cfloop>\n",
            run: true,
            lines: &[(1, &[1]), (2, &[1]), (3, &[2])],
        },
        Case {
            name: "cfloop collection",
            src: "<cfset st = {a:1,b:2}>\n<cfloop collection=\"#st#\" item=\"k\">\n<cfset s = k>\n</cfloop>\n",
            run: true,
            lines: &[(1, &[1]), (2, &[1]), (3, &[2])],
        },
        Case {
            name: "cfloop query",
            src: "<cfset q = queryNew(\"a\",\"varchar\",[[\"x\"],[\"y\"]])>\n<cfloop query=\"q\">\n<cfset s = q.a>\n</cfloop>\n",
            run: true,
            lines: &[(1, &[1]), (2, &[1]), (3, &[2])],
        },
        Case {
            name: "cfloop query with a window",
            src: "<cfset q = queryNew(\"a\",\"varchar\",[[\"x\"],[\"y\"],[\"z\"]])>\n<cfloop query=\"q\" startrow=\"2\" maxrows=\"1\">\n<cfset s = q.a>\n</cfloop>\n",
            run: true,
            lines: &[(1, &[1]), (2, &[1]), (3, &[1])],
        },
        Case {
            name: "cfloop nested",
            src: "<cfloop from=\"1\" to=\"2\" index=\"i\">\n<cfloop from=\"1\" to=\"2\" index=\"j\">\n<cfset s = i * j>\n</cfloop>\n</cfloop>\n",
            run: true,
            lines: &[(1, &[1]), (2, &[2]), (3, &[4])],
        },
        Case {
            name: "cfloop query group (outer and nested tag)",
            src: "<cfset q = queryNew(\"a,b\",\"varchar,varchar\",[[\"x\",\"1\"],[\"x\",\"2\"],[\"y\",\"3\"]])>\n<cfloop query=\"q\" group=\"a\">\n<cfset g = q.a>\n<cfloop group=\"a\"></cfloop>\n</cfloop>\n",
            run: true,
            lines: &[(1, &[1]), (2, &[1]), (3, &[2]), (4, &[2])],
        },
        Case {
            name: "cfoutput query",
            src: "<cfset q = queryNew(\"a\",\"varchar\",[[\"x\"],[\"y\"]])>\n<cfoutput query=\"q\">\n#q.a#\n</cfoutput>\n",
            run: true,
            lines: &[(1, &[1]), (2, &[1]), (3, &[2])],
        },
        Case {
            name: "cfoutput query group",
            src: concat!(
                "<cfset q = queryNew(\"a,b\",\"varchar,varchar\",[[\"x\",\"1\"],[\"x\",\"2\"],[\"y\",\"3\"]])>\n",
                "<cfoutput query=\"q\" group=\"a\">\n#q.a#\n<cfoutput>#q.b#</cfoutput>\n</cfoutput>\n"
            ),
            run: true,
            lines: &[(1, &[1]), (2, &[1]), (3, &[2]), (4, &[2, 3])],
        },
        Case {
            // The opening tag is a statement (as on Lucee); whitespace alone is not one inside it,
            // and the closing tag is not.
            name: "cfoutput plain",
            src: "<cfset a = 1>\n<cfoutput>\n#a#\n</cfoutput>\n",
            run: true,
            lines: &[(1, &[1]), (2, &[1]), (3, &[1])],
        },
        Case {
            name: "cfif / cfelseif / cfelse",
            src: "<cfset a = 2>\n<cfif a gt 5>\nx\n<cfelseif a gt 1>\ny\n<cfelse>\nz\n</cfif>\n",
            run: true,
            lines: &[(1, &[1]), (2, &[1]), (3, &[0]), (5, &[1]), (7, &[0])],
        },
        Case {
            name: "one line with text",
            src: "<cfset a = 1><cfif a>yes<cfelse>no</cfif>\n<cfif a><cfset b = 1><cfelse><cfset b = 2></cfif>\n",
            run: true,
            lines: &[(1, &[1, 1, 1, 0]), (2, &[1, 1, 0])],
        },
        Case {
            name: "cfswitch (a case's break is not a statement)",
            src: "<cfset a = 2>\n<cfswitch expression=\"#a#\">\n<cfcase value=\"1\">\none\n</cfcase>\n<cfcase value=\"2\">\ntwo\n</cfcase>\n<cfdefaultcase>\nother\n</cfdefaultcase>\n</cfswitch>\n",
            run: true,
            lines: &[(1, &[1]), (2, &[1]), (4, &[0]), (7, &[1]), (10, &[0])],
        },
        Case {
            name: "cftry",
            src: "<cftry>\n<cfset a = 1>\n<cfthrow message=\"m\">\n<cfcatch type=\"any\">\n<cfset b = 2>\n</cfcatch>\n</cftry>\n",
            run: true,
            lines: &[(1, &[1]), (2, &[1]), (3, &[1]), (5, &[1])],
        },
        Case { name: "cflock", src: "<cflock name=\"l\" timeout=\"1\">\n<cfset a = 1>\n</cflock>\n", run: true, lines: &[(1, &[1]), (2, &[1])] },
        Case { name: "cfsilent", src: "<cfsilent>\n<cfset a = 1>\n</cfsilent>\n", run: true, lines: &[(1, &[1]), (2, &[1])] },
        Case { name: "cfsavecontent", src: "<cfsavecontent variable=\"v\">\n<cfset a = 1>\nx\n</cfsavecontent>\n", run: true, lines: &[(1, &[1]), (2, &[1]), (3, &[1])] },
        Case { name: "cftransaction", src: "<cftransaction>\n<cfset a = 1>\n</cftransaction>\n", run: true, lines: &[(1, &[1]), (2, &[1])] },
        Case { name: "cfparam", src: "<cfparam name=\"a\" default=\"1\">\n<cfparam name=\"b\" default=\"2\" type=\"numeric\">\n", run: true, lines: &[(1, &[1]), (2, &[1])] },
        Case {
            // An argument's default is never a statement (Lucee); a cfparam is.
            name: "cfargument / cfparam in a function (declared, never called)",
            src: "<cfcomponent>\n<cffunction name=\"f\" returntype=\"any\">\n<cfargument name=\"a\" default=\"1\">\n<cfparam name=\"local.z\" default=\"0\">\n<cfreturn a>\n</cffunction>\n</cfcomponent>\n",
            run: false,
            lines: &[(4, &[0]), (5, &[0])],
        },
        Case {
            name: "tags with one call each",
            src: "<cfheader name=\"X-A\" value=\"1\">\n<cfsetting enablecfoutputonly=\"false\">\n<cfinclude template=\"no-such-file.cfm\">\n",
            run: true,
            lines: &[(1, &[1]), (2, &[1]), (3, &[1])],
        },
    ];
    let mut bad = Vec::new();
    for (i, c) in cases.iter().enumerate() {
        let path = format!("tag_statements_{i}.cfm");
        let (got, raw) = statements(&path, c.src, c.run);
        let want: BTreeMap<u32, Vec<u64>> = c.lines.iter().map(|(l, h)| (*l, h.to_vec())).collect();
        if got != want {
            bad.push(format!("{}: per line {got:?}, expected {want:?}", c.name));
        }
        let merged: usize = got.values().map(|v| v.len()).sum();
        if raw != merged {
            bad.push(format!("{}: {raw} statements registered, {merged} positions: the extra ones share a position and are summed", c.name));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
