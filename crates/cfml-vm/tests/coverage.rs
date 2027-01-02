//! Code and branch coverage, end to end: compile with coverage on, run, read the
//! report. Coverage is process-global, so this is its own test binary and one
//! test.

use cfml_codegen::compiler::CfmlCompiler;
use cfml_coverage as coverage;
use cfml_compiler::tag_ast;
use cfml_stdlib::builtins::{get_builtin_functions, get_builtins};
use cfml_vm::CfmlVirtualMachine;

fn run_template(path: &str, src: &str) {
    let program = tag_ast::parse_template(src, path).expect("front-end handles it");
    let program = CfmlCompiler::new().with_coverage_path(Some(path)).compile(program);
    let mut vm = CfmlVirtualMachine::new(program);
    for (name, value) in get_builtins() {
        vm.globals.insert(name, value);
    }
    for (name, func) in get_builtin_functions() {
        vm.builtins.insert(name, func);
    }
    vm.execute().expect("execute");
}

#[test]
fn statements_and_arms_are_counted_against_their_source_positions() {
    coverage::enable();
    let src = "<cfset x = 5>\n<cfif x GT 10>big<cfelseif x GT 3>mid<cfelse>small</cfif>\n<cfswitch expression=\"#x#\"><cfcase value=\"1\">one</cfcase><cfdefaultcase>other</cfdefaultcase></cfswitch>\n<cftry><cfthrow message=\"m\"><cfcatch type=\"any\">caught</cfcatch></cftry>\n<cfloop from=\"1\" to=\"3\" index=\"i\">x</cfloop>\n<cfloop from=\"1\" to=\"0\" index=\"j\">y</cfloop>\n";
    let path = "cov_template.cfm";
    // A thread with the production stack size, like the other VM tests.
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || run_template(path, src))
        .unwrap()
        .join()
        .unwrap();

    let report = coverage::snapshot();
    let file = report.iter().find(|f| f.path == path).expect("file reported");

    // The cfset on line 1 ran once, at column 0.
    let set = file.statements.iter().find(|s| s.start.line == 1).expect("cfset statement");
    assert_eq!((set.start.column, set.hits), (0, 1));

    // `x = 5`: not > 10, > 3: the elseif arm ran, the other two did not.
    let iff = file.branches.iter().find(|b| b.decision == "if").expect("if decision");
    assert_eq!(iff.start.line, 2);
    let arm = |label: &str| iff.arms.iter().find(|a| a.label == label).map(|a| a.hits);
    assert_eq!((arm("then"), arm("elseif"), arm("else")), (Some(0), Some(1), Some(0)));

    // The text inside the untaken <cfelse> is an unexecuted statement on line 2.
    assert!(file.statements.iter().any(|s| s.start.line == 2 && s.hits == 0));

    // The switch took its default arm; the catch ran.
    let sw = file.branches.iter().find(|b| b.decision == "switch").expect("switch decision");
    assert_eq!(sw.arms.iter().find(|a| a.label == "default").map(|a| a.hits), Some(1));
    let tr = file.branches.iter().find(|b| b.decision == "try").expect("try decision");
    assert_eq!(tr.arms.iter().find(|a| a.label == "catch").map(|a| a.hits), Some(1));

    // A loop is a decision with one arm, "body entered": three iterations, and a loop that never ran.
    let loops: Vec<_> = file.branches.iter().filter(|b| b.decision == "loop").collect();
    assert_eq!(loops.len(), 2, "both loops are decisions");
    assert_eq!(loops[0].arms[0].hits, 3);
    assert_eq!(loops[1].arms[0].hits, 0);

    // The reports render.
    let json = coverage::report_json();
    assert!(json.contains("\"path\":\"cov_template.cfm\"") && json.contains("\"branches\""));
}

/// Scaffolding the tag lowering makes up (a cfparam's default test, a lock's
/// acquire test) must not show up as decisions of the template; a real cfif
/// inside a delegated tag still does. Sites register at compile time, so this
/// needs no run.
#[test]
fn lowering_scaffolding_is_not_a_decision() {
    coverage::enable();
    let path = "scaffolding_template.cfm";
    let src = "<cfparam name=\"url.a\" default=\"1\">\n<cflock name=\"l\" timeout=\"1\"><cfif url.a>x</cfif></cflock>\n<cfthread name=\"t\"><cfif url.a>y</cfif></cfthread>\n";
    let program = tag_ast::parse_template(src, path).expect("front-end handles it");
    let _ = CfmlCompiler::new().with_coverage_path(Some(path)).compile(program);
    let report = coverage::snapshot();
    let file = report.iter().find(|f| f.path == path).expect("file reported");
    let ifs: Vec<u32> = file.branches.iter().filter(|b| b.decision == "if").map(|b| b.start.line).collect();
    assert_eq!(ifs, vec![2, 3], "only the two <cfif> are decisions: {:?}", file.branches);
    assert!(file.branches.iter().all(|b| b.decision != "try"), "a lock's try is scaffolding");
}

#[test]
fn last_case_falling_out_does_not_count_the_implicit_default() {
    coverage::enable();
    let path = "switch_fall.cfm";
    let src = "<cfset x = 2>\n<cfswitch expression=\"#x#\"><cfcase value=\"1\">a<cfbreak></cfcase><cfcase value=\"2\">b</cfcase></cfswitch>\n";
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || run_template(path, src))
        .unwrap()
        .join()
        .unwrap();
    let report = coverage::snapshot();
    let file = report.iter().find(|f| f.path == path).unwrap();
    let sw = file.branches.iter().find(|b| b.decision == "switch").unwrap();
    let default = sw.arms.iter().find(|a| a.label == "default").unwrap();
    assert_eq!(default.hits, 0, "{:?}", sw.arms);
}

#[test]
fn tag_component_decisions_are_only_the_users() {
    coverage::enable();
    let path = "tag_comp.cfc";
    let src = "<cfcomponent output=\"false\">\n<cfproperty name=\"p\" type=\"string\">\n<cffunction name=\"f\" returntype=\"any\">\n<cfargument name=\"a\" default=\"1\">\n<cfargument name=\"b\" required=\"true\">\n<cfparam name=\"local.z\" default=\"0\">\n<cfif a GT 1><cfset b = 1><cfelse><cfset b = 2></cfif>\n<cfloop from=\"1\" to=\"3\" index=\"i\"><cfset b = b + i></cfloop>\n<cflock name=\"l\" timeout=\"1\"><cfset b = 3></cflock>\n<cftry><cfset b = 4><cfcatch><cfset b = 5></cfcatch></cftry>\n<cfreturn b>\n</cffunction>\n</cfcomponent>\n";
    let program = tag_ast::parse_template(src, path).expect("handled");
    let _ = CfmlCompiler::new().with_coverage_path(Some(path)).compile(program);
    let report = coverage::snapshot();
    let file = report.iter().find(|f| f.path == path).unwrap();
    let seen: Vec<(String, u32)> = file.branches.iter().map(|b| (b.decision.to_string(), b.start.line)).collect();
    // cfargument default (4), cfparam (6) and cflock (9) are scaffolding inside a
    // function inside a component; only the user's cfif, cfloop and cftry count.
    assert_eq!(
        seen,
        vec![("if".to_string(), 7), ("loop".to_string(), 8), ("try".to_string(), 10)],
        "{seen:?}"
    );
}

/// A transaction's try/catch/finally, a thread's closure and the accumulators a
/// run-time-built query or mail declares are scaffolding: only the `cfif`s and
/// `cfloop`s the user wrote count as decisions, each at its own line.
#[test]
fn runtime_tag_scaffolding_is_not_a_decision() {
    coverage::enable();
    let path = "runtime_tags.cfm";
    let src = concat!(
        "<cfset ds = \"d\">\n",
        "<cftransaction>\n",
        "<cfif ds EQ \"d\"><cfset a = 1></cfif>\n",
        "</cftransaction>\n",
        "<cfthread name=\"t\">\n",
        "<cfif ds EQ \"d\"><cfset thread.v = 1></cfif>\n",
        "</cfthread>\n",
        "<cfquery name=\"q\" datasource=\"d\">\n",
        "SELECT 1<cfif ds EQ \"d\"> WHERE 1 = 1</cfif>\n",
        "</cfquery>\n",
        "<cfmail to=\"a@b.c\" from=\"a@b.c\" subject=\"s\">\n",
        "<cfloop from=\"1\" to=\"2\" index=\"i\">x</cfloop>\n",
        "</cfmail>\n",
        "<cfprocessingdirective suppresswhitespace=\"true\">\n",
        "<cfif ds EQ \"d\">y</cfif>\n",
        "</cfprocessingdirective>\n",
    );
    let program = tag_ast::parse_template(src, path).expect("handled");
    let _ = CfmlCompiler::new().with_coverage_path(Some(path)).compile(program);
    let report = coverage::snapshot();
    let file = report.iter().find(|f| f.path == path).unwrap();
    let seen: Vec<(String, u32)> = file.branches.iter().map(|b| (b.decision.to_string(), b.start.line)).collect();
    assert_eq!(
        seen,
        vec![
            ("if".to_string(), 3),
            ("if".to_string(), 6),
            ("if".to_string(), 9),
            ("loop".to_string(), 12),
            ("if".to_string(), 15),
        ],
        "{seen:?}"
    );
}

/// Grouped and plain query loops, an imported-taglib call and a static block are
/// built in place: a `cfif` inside them is the user's decision, at its own line,
/// and nothing the loop machinery adds to walk the rows is.
#[test]
fn query_loop_bodies_hold_only_the_users_decisions() {
    coverage::enable();
    let path = "query_loops.cfm";
    let src = concat!(
        "<cfset q = queryNew(\"dept,name\", \"varchar,varchar\", [[\"a\",\"x\"],[\"a\",\"y\"],[\"b\",\"z\"]])>\n",
        "<cfoutput query=\"q\" group=\"dept\">\n",
        "<cfif dept EQ \"a\">A</cfif>\n",
        "<cfoutput>\n",
        "<cfif name EQ \"x\">X</cfif>\n",
        "</cfoutput>\n",
        "</cfoutput>\n",
        "<cfoutput query=\"q\">\n",
        "<cfif name EQ \"y\">Y</cfif>\n",
        "</cfoutput>\n",
    );
    let program = tag_ast::parse_template(src, path).expect("handled");
    let _ = CfmlCompiler::new().with_coverage_path(Some(path)).compile(program);
    let report = coverage::snapshot();
    let file = report.iter().find(|f| f.path == path).unwrap();
    let seen: Vec<(String, u32)> = file.branches.iter().map(|b| (b.decision.to_string(), b.start.line)).collect();
    let ifs: Vec<u32> = seen.iter().filter(|(d, _)| d == "if").map(|(_, l)| *l).collect();
    assert_eq!(ifs, vec![3, 5, 9], "{seen:?}");
}

/// Running a grouped query loop attributes hits to the user's own source lines:
/// the outer `cfif` is reached once per group, the inner one once per row.
#[test]
fn grouped_query_loop_hits_land_on_the_users_lines() {
    coverage::enable();
    let path = "query_loops_run.cfm";
    let src = concat!(
        "<cfset q = queryNew(\"dept,name\", \"varchar,varchar\", [[\"a\",\"x\"],[\"a\",\"y\"],[\"b\",\"z\"]])>\n",
        "<cfoutput query=\"q\" group=\"dept\">\n",
        "<cfif dept EQ \"a\">A</cfif>\n",
        "<cfoutput>\n",
        "<cfif name EQ \"x\">X</cfif>\n",
        "</cfoutput>\n",
        "</cfoutput>\n",
    );
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || run_template(path, src))
        .unwrap()
        .join()
        .unwrap();
    let report = coverage::snapshot();
    let file = report.iter().find(|f| f.path == path).unwrap();
    let then_hits = |line: u32| {
        let d = file.branches.iter().find(|b| b.decision == "if" && b.start.line == line).unwrap();
        d.arms.iter().find(|a| a.label == "then").map(|a| a.hits)
    };
    // Group "a" is the only one whose department is "a"; "x" is one row of three.
    assert_eq!((then_hits(3), then_hits(5)), (Some(1), Some(1)));
    // The text of both bodies ran, on their own lines.
    assert!(file.statements.iter().any(|s| s.start.line == 3 && s.hits > 0));
    assert!(file.statements.iter().any(|s| s.start.line == 5 && s.hits > 0));
}

/// The text of `src` between two code-point offsets.
fn cut(src: &str, from: u32, to: u32) -> String {
    src.chars().skip(from as usize).take((to - from) as usize).collect()
}

/// Every decision's condition is the extent of the tested expression: slicing the source
/// by it gives that expression, in a script (with emoji and CRLF before it) and in a tag
/// template (where the front-end locates it inside the tag). Where the test is generated
/// (`<cfloop from= to=>`) or cannot be placed (`<cfif #x# gt 1>`) there is none.
#[test]
fn a_decision_records_the_extent_of_its_tested_expression() {
    coverage::enable();
    // Script, CRLF line ends, an emoji (one code point, four bytes) before the conditions.
    let script = "x = \"\u{1F600}\";\r\nif ( x == \"a\" && ( x != \"b\" ) ) { y = 1; } else if ( ( x == \"c\" ) ) { y = 2; }\r\nwhile ( y < 3 ) { y++; }\r\nfor ( i = 0; i < 2; i++ ) { z = i; }\r\nfor ( k in [ 1 ] ) { z = k; }\r\nswitch ( y + 0 ) { case 1: z = 1; break; default: z = 2; }\r\ndo { z--; } while ( z > 9 );\r\n";
    let path = "cond_script.cfm";
    let ast = cfml_compiler::parser::Parser::new(script.to_string()).parse().expect("parses");
    let _ = CfmlCompiler::new().with_coverage_path(Some(path)).compile(ast);
    let report = coverage::snapshot();
    let file = report.iter().find(|f| f.path == path).unwrap();
    let mut seen = Vec::new();
    for b in &file.branches {
        for a in &b.arms {
            if let Some((from, to)) = a.condition {
                // (the recorder's columns are 0-based; the provider adds 1)
                seen.push((b.decision, a.label, cut(script, from.offset, to.offset), from.line, from.column));
            }
        }
    }
    // One condition per `if` / `else if` arm, one per loop, the switch expression on every arm
    // of the switch; a `for ... in` and a `do ... while` have none.
    assert_eq!(
        seen,
        vec![
            ("if", "then", "x == \"a\" && ( x != \"b\" )".to_string(), 2, 5),
            ("if", "elseif", "x == \"c\"".to_string(), 2, 55),
            ("loop", "body", "y < 3".to_string(), 3, 8),
            ("loop", "body", "i < 2".to_string(), 4, 13),
            ("switch", "case", "y + 0".to_string(), 6, 9),
            ("switch", "default", "y + 0".to_string(), 6, 9),
        ],
        "{seen:?}"
    );
    // `decisions_of` hands each decision its own condition.
    let decisions = coverage::file_decisions(file);
    let conds: Vec<(&str, String)> = decisions
        .iter()
        .filter(|d| !coverage::is_expression_decision(d.kind))
        .filter_map(|d| d.condition.map(|(f, t)| (d.kind, cut(script, f.offset, t.offset))))
        .collect();
    assert_eq!(conds.len(), 5, "if, else if, while, for, switch: {conds:?}");
    assert_eq!(conds[1], ("if", "x == \"c\"".to_string()));

    // Tag template.
    let tpl = "<cfset t = 3>\n<cfif t gt 5 and t lt 9>a<cfelseif ( t gt 2 )>b<cfelse>c</cfif>\n<cfloop from=\"1\" to=\"#t#\" index=\"i\">x</cfloop>\n<cfloop condition=\"j lt 2\"><cfset j++></cfloop>\n<cfswitch expression=\"#t#\"><cfcase value=\"3\">d</cfcase></cfswitch>\n<cfif #t# gt 1>e</cfif>\n";
    let path = "cond_tags.cfm";
    let program = tag_ast::parse_template(tpl, path).expect("front-end handles it");
    let _ = CfmlCompiler::new().with_coverage_path(Some(path)).compile(program);
    let report = coverage::snapshot();
    let file = report.iter().find(|f| f.path == path).unwrap();
    let conds: Vec<(&str, u32, Option<String>)> = coverage::file_decisions(file)
        .iter()
        .filter(|d| !coverage::is_expression_decision(d.kind))
        .map(|d| (d.kind, d.line, d.condition.map(|(f, t)| cut(tpl, f.offset, t.offset))))
        .collect();
    assert_eq!(
        conds,
        vec![
            ("if", 2, Some("t gt 5 and t lt 9".to_string())),
            ("if", 2, Some("t gt 2".to_string())),
            ("loop", 3, None),
            ("loop", 4, Some("j lt 2".to_string())),
            ("switch", 5, Some("t".to_string())),
            ("if", 6, None),
        ],
        "{conds:?}"
    );
}

/// `file_hits` keys the counted statements by START offset; `forget_file` drops the sites of a
/// file and a hit that arrives later (compiled code still running) is ignored.
#[test]
fn file_hits_and_forget_file() {
    coverage::enable();
    let path = "forget_me.cfm";
    let src = "<cfset a = 1>\n<cfif a>x<cfelse>y</cfif>\n";
    let program = tag_ast::parse_template(src, path).expect("handled");
    let _ = CfmlCompiler::new().with_coverage_path(Some(path)).compile(program);
    let report = coverage::snapshot();
    let file = report.iter().find(|f| f.path == path).unwrap();
    let hits = coverage::file_hits(file);
    // The cfset at 0, the cfif at 14, the text in each arm.
    assert_eq!(hits.keys().copied().collect::<Vec<_>>(), vec![0, 14, 22, 31], "{hits:?}");
    assert!(coverage::unmeasured_files().iter().all(|p| p != path));

    let file_id = 0u32; // a hit on an id that exists or not is harmless either way
    assert_eq!(coverage::forget_file(path), 1);
    assert_eq!(coverage::forget_file(path), 0, "nothing left to forget");
    coverage::hit(file_id, 0);
    assert!(coverage::snapshot().iter().all(|f| f.path != path), "the file is gone from the report");
    // An empty file compiled for coverage is listed as unmeasured.
    let empty = "empty_file.cfm";
    let program = tag_ast::parse_template("", empty).expect("handled");
    let _ = CfmlCompiler::new().with_coverage_path(Some(empty)).compile(program);
    assert!(coverage::unmeasured_files().iter().any(|p| p == empty), "{:?}", coverage::unmeasured_files());
}

/// `a && b && c && ...` parses left-deep. With coverage on, each operator is its own
/// decision, which used to compile by recursion (one native frame per operand: an abort
/// past ~3,900 terms on a debug build). The probes are now emitted bottom-up over the
/// spine; the sites, their numbering and the counts are those of the nested emission.
#[test]
fn a_long_and_or_chain_compiles_for_coverage_without_recursion() {
    coverage::enable();
    // Counts: `a && b && c` with b false is `(a && b) && c`: the inner `&&` runs both
    // operands once, the outer one sees only its left (false) and never runs `c`.
    let path = "and_chain_counts.cfm";
    let src = "<cfscript>a = true; b = false; c = true; r = a && b && c; s = b || a || c;</cfscript>";
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || run_template(path, src))
        .unwrap()
        .join()
        .unwrap();
    let report = coverage::snapshot();
    let file = report.iter().find(|f| f.path == path).expect("file reported");
    let arms: Vec<(String, String, u64)> = file
        .branches
        .iter()
        .flat_map(|b| b.arms.iter().map(move |a| (b.decision.to_string(), a.label.to_string(), a.hits)))
        .collect();
    let arms: Vec<(&str, &str, u64)> = arms.iter().map(|(d, l, h)| (d.as_str(), l.as_str(), *h)).collect();
    assert_eq!(arms, EXPECTED_ARMS, "{arms:?}");

    // Depth: far past what the recursive emission survived.
    for op in ["&&", "||"] {
        let n = 8_000;
        let deep = format!("<cfscript>a = true; r = {};</cfscript>", vec!["a"; n].join(&format!(" {op} ")));
        let path: &'static str = if op == "&&" { "deep_and.cfm" } else { "deep_or.cfm" };
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(move || {
                let program = tag_ast::parse_template(&deep, path).expect("front-end handles it");
                let _ = CfmlCompiler::new().with_coverage_path(Some(path)).compile(program);
            })
            .unwrap()
            .join()
            .expect("compiling a long chain for coverage must not overflow the stack");
        let report = coverage::snapshot();
        let file = report.iter().find(|f| f.path == path).expect("file reported");
        let decisions = file.branches.iter().filter(|b| b.decision == if op == "&&" { "and" } else { "or" }).count();
        assert_eq!(decisions, 2 * (n - 1), "two decisions (left, right operand) per operator");
    }
}

/// Recorded from the nested (recursive) emission this replaces.
const EXPECTED_ARMS: &[(&str, &str, u64)] = &[
    ("and", "left true", 1), ("and", "left false", 0), ("and", "left true", 0), ("and", "left false", 1),
    ("and", "right true", 0), ("and", "right false", 1), ("and", "right true", 0), ("and", "right false", 0),
    ("or", "left true", 0), ("or", "left false", 1), ("or", "left true", 1), ("or", "left false", 0),
    ("or", "right true", 1), ("or", "right false", 0), ("or", "right true", 0), ("or", "right false", 0),
];
