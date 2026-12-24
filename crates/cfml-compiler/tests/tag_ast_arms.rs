//! The tag front-end builds `<cfif>` as a nested `If` with a location per arm.

use cfml_compiler::ast::*;
use cfml_compiler::tag_ast::parse_template;

fn first_if(src: &str) -> If {
    let program = parse_template(src, "t.cfm").expect("front-end handles it");
    for n in program.statements {
        if let CfmlNode::Statement(Statement::If(i)) = n {
            return *i;
        }
    }
    panic!("no if");
}

#[test]
fn cfif_arms_carry_their_tag_lines() {
    let src = "<cfset a = 1>\n<cfif a EQ 1>\n  one\n<cfelseif a EQ 2>\n  two\n<cfelseif a EQ 3>\n  three\n<cfelse>\n  other\n</cfif>\ndone";
    let i = first_if(src);
    assert_eq!(i.location.start.line, 2);
    assert_eq!(i.else_if.iter().map(|e| e.location.start.line).collect::<Vec<_>>(), vec![4, 6]);
    assert_eq!(i.else_location.map(|l| l.start.line), Some(8));
    assert_eq!(i.then_branch.len(), 1, "the text between the tags");
}

#[test]
fn text_and_comments() {
    let program = parse_template("a<!--- gone\n  nested <!--- too ---> --->b", "t.cfm").unwrap();
    // Two text nodes: the comment separates them and emits nothing.
    assert_eq!(program.statements.len(), 2);
}

#[test]
fn components_are_handled_and_imports_register_their_prefix() {
    // Text and code outside the component element are dropped; only the component remains.
    let p = parse_template("junk\n<cfcomponent></cfcomponent>\ntrailing", "t.cfc").expect("component handled");
    assert_eq!(p.statements.len(), 1);
    assert!(parse_template("<cfcomponent>never closed", "t.cfc").is_err());
    // A taglib import registers its prefix; `<y:tag>` then lowers to a custom-tag call.
    let p = parse_template("<cfimport taglib=\"x\" prefix=\"y\">\n<y:tag a=\"1\">body</y:tag>after", "t.cfm").expect("handled");
    let dump = format!("{:?}", p.statements).to_lowercase();
    assert!(dump.contains("__cfcustomtag_start"), "{dump}");
    // Without the import the prefix is plain text.
    let p = parse_template("<y:tag>", "t.cfm").unwrap();
    assert!(!format!("{:?}", p.statements).contains("cfcustomtag"));
}

#[test]
fn unbalanced_if_is_an_error_and_a_stray_closer_is_ignored() {
    assert!(parse_template("<cfif true>never closed", "t.cfm").is_err());
    // As the old conversion did: a closing tag nothing opened is skipped.
    let p = parse_template("stray </cfif> text", "t.cfm").expect("stray closer ignored");
    assert_eq!(p.statements.len(), 2);
    let e = parse_template("<cfif true>never closed", "t.cfm").unwrap_err();
    assert!(e.compile_message("t.cfm").contains("in 't.cfm'"), "{}", e.0);
}

fn statements_of(src: &str) -> Vec<Statement> {
    parse_template(src, "t.cfm")
        .expect("front-end handles it")
        .statements
        .into_iter()
        .filter_map(|n| if let CfmlNode::Statement(s) = n { Some(s) } else { None })
        .collect()
}

#[test]
fn cftry_arms_carry_their_tag_lines() {
    let src = "<cftry>\n a\n<cfcatch type=\"x\">\n b\n</cfcatch>\n<cffinally>\n c\n</cffinally>\n</cftry>\ntail";
    let stmts = statements_of(src);
    let Statement::Try(t) = &stmts[0] else { panic!("not a try") };
    assert_eq!(t.catches.len(), 1);
    assert_eq!(t.catches[0].var_type.as_deref(), Some("x"));
    assert_eq!(t.catches[0].location.start.line, 3);
    assert_eq!(t.finally_location.map(|l| l.start.line), Some(6));
    // The newline before </cftry> and the text after it both follow the try.
    assert_eq!(stmts.len(), 3);
}

#[test]
fn cfscript_statements_have_real_columns() {
    let stmts = statements_of("<cfscript>\n  x = 1;\n</cfscript>");
    let Statement::Expression(e) = &stmts[0] else { panic!("not a statement: {:?}", stmts[0]) };
    assert_eq!((e.location.start.line, e.location.start.column, e.location.start.offset), (2, 3, 13));
}

#[test]
fn cfoutput_writes_expressions_and_text() {
    let stmts = statements_of("<cfoutput>a #1+1# b ## c</cfoutput>");
    // text, expression, text, literal hash, text
    assert_eq!(stmts.len(), 5);
}

#[test]
fn catch_without_try_or_try_without_arms_falls_back() {
    assert!(parse_template("<cfcatch>x</cfcatch>", "t.cfm").is_err());
    assert!(parse_template("<cftry>x</cftry>", "t.cfm").is_err());
}

#[test]
fn wrapper_tags_keep_their_body_positions() {
    // The body statement sits inside the lock's generated try; it keeps its own line.
    let stmts = statements_of("<cflock name=\"n\" timeout=\"1\">\n<cfset x = 1>\n</cflock>");
    let Statement::If(f) = &stmts[0] else { panic!("lock is not an if: {:?}", stmts[0]) };
    let Statement::Try(t) = &f.then_branch[0] else { panic!("no try") };
    let lines: Vec<u32> = t.body.iter().filter_map(|s| match s {
        Statement::Expression(e) => Some(e.location.start.line as u32),
        _ => None,
    }).collect();
    assert!(lines.contains(&2), "body lines {lines:?}");
    // savecontent / silent have no body slot to lose
    assert_eq!(statements_of("<cfsilent><cfset x=1></cfsilent>").len(), 3);
}

fn temp_names(src: &str) -> Vec<String> {
    // Every `__cfloop*_<n>` identifier declared by the lowering, in order.
    let stmts = statements_of(src);
    let dbg = format!("{stmts:?}");
    let re_prefixes = ["__cfloopq_q_", "__cfloop_step_", "__cfloop_timesmax_"];
    let mut out = Vec::new();
    for p in re_prefixes {
        let mut rest = dbg.as_str();
        while let Some(at) = rest.find(p) {
            let tail = &rest[at..];
            let end = tail.find('"').unwrap_or(tail.len());
            let name = tail[..end].to_string();
            if !out.contains(&name) {
                out.push(name);
            }
            rest = &rest[at + p.len()..];
        }
    }
    out
}

#[test]
fn nested_loops_do_not_share_temporaries() {
    // Lowered as separate fragments, two loops must not both number their
    // temporaries from the start of their own text: the inner loop would
    // reset the outer loop's counter.
    let src = "<cfset q = queryNew('a')>\n<cfset queryAddRow(q)>\n<cfloop query=\"q\">\n<cfloop query=\"q\">x</cfloop>\n</cfloop>";
    let names = temp_names(src);
    let q_names: Vec<_> = names.iter().filter(|n| n.starts_with("__cfloopq_q_")).collect();
    assert_eq!(q_names.len(), 2, "outer and inner loop need their own query temp: {names:?}");
}

#[test]
fn deeply_nested_tags_are_refused_not_recursed_into() {
    let deep = "<cfif 1>".repeat(5000);
    assert!(parse_template(&deep, "t.cfm").is_err());
    let deep_out = "<cfoutput>".repeat(5000);
    assert!(parse_template(&deep_out, "t.cfm").is_err());
}

#[test]
fn delegated_tags_report_exact_offsets_and_columns() {
    // `<cfparam>` is lowered by the old path (it becomes an `if`); the statement
    // must start exactly where the tag does, not one char later.
    let src = "<cfset a = 1>\n<cfset b = 2>\n<cfparam name=\"x\" default=\"1\">";
    let stmts = statements_of(src);
    let Some(Statement::If(f)) = stmts.last() else { panic!("{:?}", stmts.last()) };
    assert_eq!(f.location.start.offset as usize, 28);
    assert_eq!((f.location.start.line, f.location.start.column), (3, 1));
}

#[test]
fn ast_functions_refuse_taglib_imports_and_huge_sources() {
    use cfml_compiler::ast_value::{ast_from_source, MAX_AST_SOURCE};
    let e = ast_from_source("<cfimport taglib=\"/etc\" prefix=\"x\"><cfset a=1>", "s.cfm", true).unwrap_err();
    assert!(e.contains("cfimport"), "{e}");
    let big = " ".repeat(MAX_AST_SOURCE + 1);
    assert!(ast_from_source(&big, "s.cfm", true).is_err());
    assert!(ast_from_source("<cfset a=1>", "s.cfm", true).is_ok());
}

#[test]
fn offsets_count_chars_across_crlf_and_non_bmp_text() {
    // 😀 is one char (two UTF-16 units); CRLF is two chars and one line break.
    let src = "😀<cfset a=1>\r\n<cfif a>x</cfif>";
    let stmts = statements_of(src);
    let f = stmts.iter().find_map(|s| if let Statement::If(f) = s { Some(f) } else { None }).expect("an if");
    assert_eq!(f.location.start.offset, 14);
    assert_eq!((f.location.start.line, f.location.start.column), (2, 1));
    // The cfset (after the emoji) starts at char 1, column 2.
    let set = stmts
        .iter()
        .find_map(|s| match s {
            Statement::Expression(e) if !format!("{:?}", e.expr).to_lowercase().contains("writetext") => Some(e.location),
            Statement::Assignment(a) => Some(a.location),
            _ => None,
        })
        .expect("the cfset");
    assert_eq!(set.start.offset, 1);
    assert_eq!((set.start.line, set.start.column), (1, 2));
}

#[test]
fn tag_mode_yields_cfmltag_nodes() {
    use cfml_compiler::ast_value::ast_from_source;
    let v = ast_from_source("<cfif a>b<cfelse>c</cfif>", "t.cfm", true).unwrap();
    let dump = format!("{v:?}");
    assert!(dump.contains("CFMLTag") && dump.contains("cfelse") && !dump.contains("IfStatement"), "{dump}");
    assert!(ast_from_source("<cfif a>", "t.cfm", true).is_err(), "an unclosed cfif is an error");
}

fn text(src: &str, e: &Expression) -> String {
    let l = e.location();
    src.chars().skip(l.start.offset as usize).take((l.end.offset - l.start.offset) as usize).collect()
}

/// The expression a tag tests has its true extent in the template (not the tag's): the
/// text of `<cfif>` / `<cfelseif>` without the grouping parentheses, a quoted attribute's
/// text for `<cfloop condition=>`; where it cannot be found verbatim in the tag (hashes),
/// it keeps the extent of the tag.
#[test]
fn a_tested_expression_has_its_own_extent() {
    let src = "<cfif a gt 1 and ( b lt 2 )>x<cfelseif ( c )>y<cfelseif (d) and (e)>z</cfif>\n<cfloop condition=\"j lt 2\">w</cfloop>\n<cfif #f# gt 1>v</cfif>\n";
    let program = parse_template(src, "t.cfm").expect("front-end handles it");
    let mut ifs = Vec::new();
    let mut loops = Vec::new();
    for n in program.statements {
        match n {
            CfmlNode::Statement(Statement::If(i)) => ifs.push(*i),
            CfmlNode::Statement(Statement::While(w)) => loops.push(w),
            _ => {}
        }
    }
    let first = &ifs[0];
    assert_eq!(text(src, &first.condition), "a gt 1 and ( b lt 2 )");
    assert_eq!(first.else_if.iter().map(|e| text(src, &e.condition)).collect::<Vec<_>>(), vec!["c", "(d) and (e)"]);
    assert_eq!(text(src, &loops[0].condition), "j lt 2");
    // `#f# gt 1` is not in the tag verbatim once its hashes are gone: the tag's own extent.
    assert!(text(src, &ifs[1].condition).starts_with("<cfif #f#"));
}
