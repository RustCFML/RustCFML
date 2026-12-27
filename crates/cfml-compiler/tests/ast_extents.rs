//! Every node `astFromString` / `astFromPath` return has its construct's TRUE extent, in code points.
//!
//! The rules (see `cfml_compiler::ast`): `start` is the first character of the construct's first token,
//! `end` is just past its last; an expression statement ends BEFORE its trailing `;` (as Lucee's does), a keyword
//! statement (`return`, `throw`, `include`, ...) includes it; `#...#` delimiters and grouping
//! parentheses are NOT part of the expression inside them; offsets count Unicode scalar values (the
//! unit of `mid()` / `len()`), never UTF-16 units.
//!
//! The first group of tests pins the rules on small sources. The corpus test then walks EVERY node of
//! the tree of every template and component of the repository's own tests and of the lucee-coverage
//! fixtures, slices the source by code points, and checks that the slice starts and ends on the node's
//! own tokens (an `if` starts with `if` and ends with its `}`, a binary expression starts with its
//! left operand, a statement ends with `;`, ...). Nodes that cannot satisfy a rule yet are listed in
//! `KNOWN`, with the reason; a listed rule that no longer fails is an error too, so the list cannot rot.

use cfml_common::dynamic::CfmlValue;
use cfml_compiler::ast_value::ast_from_source;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A struct value as its (key, value) pairs.
type M = Vec<(String, CfmlValue)>;

fn st(v: &CfmlValue) -> Option<M> {
    v.as_struct().map(|m| m.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn get<'a>(m: &'a M, k: &str) -> Option<&'a CfmlValue> {
    m.iter().find(|(key, _)| key == k).map(|(_, v)| v)
}

fn offset(v: &CfmlValue, which: &str) -> Option<(usize, i64, i64)> {
    let m = st(v)?;
    let p = st(get(&m, which)?)?;
    let int = |k: &str| match get(&p, k) {
        Some(CfmlValue::Int(i)) => Some(*i),
        _ => None,
    };
    Some((int("offset")? as usize, int("line")?, int("column")?))
}

/// One node with an extent.
struct Node {
    ty: String,
    start: usize,
    end: usize,
    /// The nodes directly below it (with or without an extent).
    kids: Vec<CfmlValue>,
    raw: M,
}

fn node(v: &CfmlValue) -> Option<Node> {
    let m = st(v)?;
    let ty = get(&m, "type")?.as_string();
    let (start, end) = match (offset(v, "start"), offset(v, "end")) {
        (Some(s), Some(e)) => (s.0, e.0),
        _ => (usize::MAX, usize::MAX),
    };
    let mut kids = Vec::new();
    for (k, val) in m.iter() {
        if k == "start" || k == "end" {
            continue;
        }
        match val {
            CfmlValue::Array(_) => kids.extend(val.as_array().unwrap_or_default()),
            CfmlValue::Struct(_) => kids.push(val.clone()),
            _ => {}
        }
    }
    Some(Node { ty, start, end, kids, raw: m })
}

fn text(chars: &[char], a: usize, b: usize) -> String {
    chars[a.min(chars.len())..b.min(chars.len())].iter().collect()
}

fn script(src: &str) -> CfmlValue {
    ast_from_source(src, "", false).unwrap()
}

/// `(type, text)` of every node with an extent, outermost first.
fn all(v: &CfmlValue, chars: &[char], out: &mut Vec<(String, String)>) {
    if let Some(n) = node(v) {
        if n.start != usize::MAX {
            out.push((n.ty.clone(), text(chars, n.start, n.end)));
        }
        for k in &n.kids {
            all(k, chars, out);
        }
    }
}

fn slices(src: &str) -> Vec<(String, String)> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    all(&script(src), &chars, &mut out);
    out
}

fn first<'a>(v: &'a [(String, String)], ty: &str) -> &'a str {
    &v.iter().find(|(t, _)| t == ty).unwrap_or_else(|| panic!("no {ty} in {v:?}")).1
}

#[test]
fn an_expression_statement_ends_before_its_semicolon() {
    let v = slices("x = 1 + 2;\n");
    assert_eq!(first(&v, "ExpressionStatement"), "x = 1 + 2");
    assert_eq!(first(&v, "AssignmentExpression"), "x = 1 + 2");
    assert_eq!(first(&v, "BinaryExpression"), "1 + 2");
    assert_eq!(first(&v, "Program"), "x = 1 + 2;\n");
}

/// The `;` rule per statement kind, as Lucee 7.1's `astFromString` has it (probed, not guessed):
/// expression statements end before the `;`, keyword statements keep it, blocks end at `}`.
#[test]
fn the_semicolon_rule_is_per_statement_kind() {
    // (source, node type, expected slice)
    let cases: &[(&str, &str, &str)] = &[
        // expression statements: before the `;`
        ("save( a ); z();", "ExpressionStatement", "save( a )"),
        ("x = 1; z();", "ExpressionStatement", "x = 1"),
        ("x++; z();", "ExpressionStatement", "x++"),
        ("a.b().c(); z();", "ExpressionStatement", "a.b().c()"),
        ("x += 2; z();", "AssignmentExpression", "x += 2"),
        ("var x = 1; z();", "VariableDeclaration", "var x = 1"),
        ("x = 1 /* c */ ; z();", "ExpressionStatement", "x = 1"),
        // keyword statements: the `;` is part of them
        ("var x; z();", "VariableDeclaration", "var x;"),
        ("return x; z();", "ReturnStatement", "return x;"),
        ("return; z();", "ReturnStatement", "return;"),
        ("break; z();", "BreakStatement", "break;"),
        ("continue; z();", "ContinueStatement", "continue;"),
        ("throw \"x\"; z();", "ThrowStatement", "throw \"x\";"),
        ("include \"f\"; z();", "IncludeStatement", "include \"f\";"),
        ("rethrow; z();", "RethrowStatement", "rethrow;"),
        ("do { a(); } while (x); z();", "DoWhileStatement", "do { a(); } while (x);"),
        // script-form tags keep it too (Lucee's CFMLTag does)
        ("abort; z();", "ExpressionStatement", "abort;"),
        ("exit; z();", "ExpressionStatement", "exit;"),
        ("location url=\"x\"; z();", "ExpressionStatement", "location url=\"x\";"),
        ("param name=\"x\" default=1; z();", "IfStatement", "param name=\"x\" default=1;"),
        // blocks end at their `}`; a `;` after one is not theirs
        ("if (a) { b(); }; z();", "IfStatement", "if (a) { b(); }"),
        ("while (a) { b(); }; z();", "WhileStatement", "while (a) { b(); }"),
        ("function f() { return 1; }; z();", "FunctionDeclaration", "function f() { return 1; }"),
        ("try { a(); } catch (any e) { b(); }; z();", "TryStatement", "try { a(); } catch (any e) { b(); }"),
        // no `;` at all (end of line, end of file): nothing to strip
        ("save( a )\nz();", "ExpressionStatement", "save( a )"),
        ("return x", "ReturnStatement", "return x"),
        ("x = 1 // c", "ExpressionStatement", "x = 1"),
    ];
    for (src, ty, want) in cases {
        let v = slices(src);
        let got = v.iter().find(|(t, _)| t == ty).map(|(_, s)| s.as_str());
        assert_eq!(got, Some(*want), "{src:?}: {ty} in {v:?}");
    }
}

#[test]
fn blocks_end_at_their_brace_and_start_at_their_keyword() {
    let src = "if (a) {\n  b();\n} else if (c) { d(); } else { e(); }\nfor (var i = 0; i < 3; i++) { f(); }\nswitch (x) { case 1: y(); break; default: z(); }\n";
    let v = slices(src);
    assert!(v.contains(&("IfStatement".into(), "if (a) {\n  b();\n} else if (c) { d(); } else { e(); }".into())));
    assert!(v.contains(&("IfStatement".into(), "else if (c) { d(); } else { e(); }".into())));
    assert_eq!(first(&v, "ForStatement"), "for (var i = 0; i < 3; i++) { f(); }");
    assert_eq!(first(&v, "SwitchStatement"), "switch (x) { case 1: y(); break; default: z(); }");
    assert!(v.contains(&("SwitchCase".into(), "case 1: y(); break;".into())));
    assert!(v.contains(&("SwitchCase".into(), "default: z();".into())));
}

#[test]
fn operators_start_at_their_left_operand_and_parentheses_stay_outside() {
    let v = slices("r = (a + b) * c ? f(x).y[1] : -z;\n");
    assert!(v.contains(&("BinaryExpression".into(), "a + b".into())));
    assert!(v.contains(&("BinaryExpression".into(), "(a + b) * c".into())));
    assert!(v.contains(&("ConditionalExpression".into(), "(a + b) * c ? f(x).y[1] : -z".into())));
    assert!(v.contains(&("CallExpression".into(), "f(x)".into())));
    assert!(v.contains(&("MemberExpression".into(), "f(x).y".into())));
    assert!(v.contains(&("MemberExpression".into(), "f(x).y[1]".into())));
    assert!(v.contains(&("UnaryExpression".into(), "-z".into())));
}

#[test]
fn a_component_spans_its_keyword_through_its_closing_brace() {
    let src = "component accessors=true {\n  property name=\"a\";\n  public string function f(required x = 1) { return x; }\n}\n";
    let v = slices(src);
    assert_eq!(first(&v, "ComponentDeclaration"), src.trim_end());
    assert_eq!(first(&v, "PropertyDeclaration"), "property name=\"a\";");
    assert_eq!(first(&v, "FunctionDeclaration"), "public string function f(required x = 1) { return x; }");
    assert_eq!(first(&v, "Parameter"), "required x = 1");
}

#[test]
fn interpolation_hashes_are_outside_the_expression_inside() {
    let v = slices("s = \"a #b + 1# c\";\n");
    assert_eq!(first(&v, "TemplateLiteral"), "\"a #b + 1# c\"");
    assert_eq!(first(&v, "BinaryExpression"), "b + 1");
}

#[test]
fn offsets_count_code_points_not_utf16_units() {
    // U+1F600 is one code point and two UTF-16 units: `y` is code point 9, not 10.
    let src = "x = \"😀\"; y = 1;";
    let v = script(src);
    let body = get(&st(&v).unwrap(), "body").unwrap().as_array().unwrap();
    let second = &body[1];
    assert_eq!(offset(second, "start").unwrap().0, 9);
    assert_eq!(text(&src.chars().collect::<Vec<_>>(), 9, 15), "y = 1;");
}

#[test]
fn a_leading_bom_is_not_counted() {
    let v = script("\u{feff}x = 1;");
    let body = get(&st(&v).unwrap(), "body").unwrap().as_array().unwrap();
    assert_eq!(offset(&body[0], "start").unwrap().0, 0);
}

#[test]
fn the_parser_does_not_count_a_bom_either() {
    // What the compiler (and so coverage) reads: a script file that starts with a BOM.
    let program = cfml_compiler::parser::Parser::new("\u{feff}x = 1;".to_string()).parse().unwrap();
    let loc = match &program.statements[0] {
        cfml_compiler::ast::CfmlNode::Statement(s) => s.location(),
        other => panic!("{other:?}"),
    };
    // `x = 1` without its `;`: an expression statement ends before it.
    assert_eq!((loc.start.offset, loc.end.offset), (0, 5));
}

// ---- the corpus -------------------------------------------------------------------------------

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect(&p, out);
        } else if matches!(p.extension().and_then(|x| x.to_str()), Some("cfm" | "cfc")) {
            out.push(p);
        }
    }
}

type Violations = BTreeMap<(String, &'static str), (usize, String)>;

fn note(v: &mut Violations, ty: &str, rule: &'static str, example: impl FnOnce() -> String) {
    let e = v.entry((ty.to_string(), rule)).or_insert((0, String::new()));
    e.0 += 1;
    if e.1.is_empty() {
        e.1 = example();
    }
}

fn is_blank_or(chars: &[char], a: usize, b: usize, extra: char) -> bool {
    a <= b && chars[a.min(chars.len())..b.min(chars.len())].iter().all(|c| c.is_whitespace() || *c == extra)
}

struct Ctx<'a> {
    chars: &'a [char],
    file: &'a str,
}

impl Ctx<'_> {
    fn at(&self, start: usize) -> String {
        let line = self.chars[..start.min(self.chars.len())].iter().filter(|&&c| c == '\n').count() + 1;
        format!("{}:{line}", self.file)
    }
    fn slice(&self, n: &Node) -> String {
        text(self.chars, n.start, n.end)
    }
}

fn starts_with_word(s: &str, words: &[&str]) -> bool {
    let l = s.to_lowercase();
    words.iter().any(|w| l.starts_with(w) && !l[w.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_'))
}

fn check(v: &CfmlValue, parent_ty: &str, parent: Option<(usize, usize)>, scaffold_of: &mut Vec<(usize, usize)>, cx: &Ctx, out: &mut Violations) {
    let Some(n) = node(v) else { return };
    let has = n.start != usize::MAX;
    let ty = n.ty.as_str();
    // A node with exactly the extent of one of its ancestors is scaffolding the
    // lowering of a script-form tag (`lock ... { }`, `loop ... { }`) made around the
    // statement: it spans the construct it stands for, whatever its type says.
    let scaffold = has
        && (scaffold_of.contains(&(n.start, n.end)) || matches!(get(&n.raw, "generated"), Some(CfmlValue::Bool(true))));
    if has && !scaffold {
        let s = cx.slice(&n);
        let at = || format!("{} {:?}", cx.at(n.start), s.chars().take(60).collect::<String>());
        if n.end < n.start || n.end > cx.chars.len() {
            note(out, ty, "bad range", at);
        } else if n.end == n.start && ty != "Program" {
            note(out, ty, "empty", at);
        }
        if let Some((ps, pe)) = parent {
            if n.start < ps || n.end > pe {
                note(out, ty, "inside its parent", || format!("{} child {:?}", cx.at(n.start), s.chars().take(40).collect::<String>()));
            }
        }
        let last = s.chars().last().unwrap_or(' ');
        let followed_by_semi = cx.chars[n.end.min(cx.chars.len())..].iter().find(|c| !c.is_whitespace()) == Some(&';');
        match ty {
            "Program" if n.start != 0 || n.end != cx.chars.len() => note(out, ty, "whole source", at),
            "IfStatement" => {
                if !starts_with_word(&s, &["if", "else", "elseif"]) {
                    note(out, ty, "starts with if/else", at);
                }
                if last != '}' && last != ';' {
                    note(out, ty, "ends with } or ;", at);
                }
            }
            "ForStatement" | "ForInStatement" if !starts_with_word(&s, &["for", "loop", "cfloop"]) => {
                note(out, ty, "starts with for/loop", at)
            }
            "WhileStatement" if !starts_with_word(&s, &["while", "loop", "cfloop"]) => note(out, ty, "starts with while/loop", at),
            "DoWhileStatement" if !starts_with_word(&s, &["do"]) => note(out, ty, "starts with do", at),
            "SwitchStatement" if !starts_with_word(&s, &["switch"]) => note(out, ty, "starts with switch", at),
            "TryStatement" if !starts_with_word(&s, &["try"]) => note(out, ty, "starts with try", at),
            "CatchClause" if !starts_with_word(&s, &["catch"]) => note(out, ty, "starts with catch", at),
            "SwitchCase" if !starts_with_word(&s, &["case", "default"]) => note(out, ty, "starts with case/default", at),
            "ReturnStatement" if !starts_with_word(&s, &["return"]) && !starts_with_word(&s, &["<cfreturn"]) => {
                note(out, ty, "starts with return", at)
            }
            "BreakStatement" if !starts_with_word(&s, &["break"]) => note(out, ty, "starts with break", at),
            "ContinueStatement" if !starts_with_word(&s, &["continue"]) => note(out, ty, "starts with continue", at),
            "ThrowStatement" if !starts_with_word(&s, &["throw"]) => note(out, ty, "starts with throw", at),
            "VariableDeclaration" if !starts_with_word(&s, &["var"]) => note(out, ty, "starts with var", at),
            "ComponentDeclaration" => {
                if !starts_with_word(&s, &["component", "class", "abstract", "final", "interface"]) {
                    note(out, ty, "starts with component", at);
                }
                if last != '}' {
                    note(out, ty, "ends with }", at);
                }
            }
            "FunctionDeclaration" if !s.contains("function") => note(out, ty, "contains function", at),
            "ClosureExpression" => {
                // `function (...) {}` or the block-bodied arrow `(...) => {}`.
                if !starts_with_word(&s, &["function"]) && !s.starts_with('(') {
                    note(out, ty, "starts with function or (", at);
                }
                if last != '}' {
                    note(out, ty, "ends with }", at);
                }
            }
            // The literal pieces of an interpolated string sit between its quotes and `#`s.
            // A struct key written as a bare word (`{ package = 1 }`) is a string without quotes.
            "StringLiteral" if parent_ty != "TemplateLiteral" && parent_ty != "Property" => {
                let f = s.chars().next().unwrap_or(' ');
                if !(f == '"' || f == '\'') || last != f {
                    note(out, ty, "quoted", at);
                }
            }
            "TemplateLiteral" => {
                let f = s.chars().next().unwrap_or(' ');
                if !(f == '"' || f == '\'') || last != f {
                    note(out, ty, "quoted", at);
                }
            }
            // A script-form tag (`setting requestTimeout=1;`) lowers to a call whose callee and
            // arguments are scaffolding with the statement's own extent: not a call as written.
            "CallExpression" | "StaticCallExpression"
                if last != ')' && get(&n.raw, "callee").and_then(node).is_none_or(|c| (c.start, c.end) != (n.start, n.end)) =>
            {
                note(out, ty, "ends with )", at)
            }
            "ArrayExpression" if !(s.starts_with('[') && last == ']') => note(out, ty, "[ ... ]", at),
            // A struct literal is `{ ... }` or `[ ... ]`. Scaffolding that lowers to one (the folded
            // `argumentCollection` of `f(a = 1, "#k#" = 2)`, the attributes of a script-form tag) has
            // no braces and starts with whatever it stands for.
            "StructExpression" if s.starts_with(['{', '[']) && !((s.starts_with('{') && last == '}') || (s.starts_with('[') && last == ']')) => {
                note(out, ty, "{ ... }", at)
            }
            "Identifier" => {
                if let Some(name) = get(&n.raw, "name") {
                    let compact: String = s.chars().filter(|c| !c.is_whitespace()).collect();
                    if !compact.eq_ignore_ascii_case(&name.as_string()) {
                        note(out, ty, "is its name", || format!("{} name {:?}", at(), name.as_string()));
                    }
                }
            }
            // A keyword statement includes the `;` written after it (as Lucee's do) ...
            "ReturnStatement" | "BreakStatement" | "ContinueStatement" | "ThrowStatement" | "IncludeStatement"
            | "ImportStatement" | "RethrowStatement"
                if followed_by_semi && last != ';' && parent_ty != "ForStatement" && !s.starts_with(['#', '<']) =>
            {
                note(out, ty, "includes its ;", at);
            }
            // ... and so does `var x;`, which holds no expression to end before it.
            "VariableDeclaration"
                if followed_by_semi
                    && last != ';'
                    && get(&n.raw, "init").is_none_or(|i| matches!(i, CfmlValue::Null))
                    && parent_ty != "ForStatement"
                    && !s.starts_with(['#', '<']) =>
            {
                note(out, ty, "includes its ;", at);
            }
            // An expression statement (`save( a );`, `x = 1;`, `x++;`, `var x = 1;`) ends where the
            // expression it holds ends, BEFORE the `;`, as Lucee's expression does. (A script-form tag,
            // `location url="x";`, lowers to a call spanning the whole statement: also equal.)
            "ExpressionStatement" | "VariableDeclaration" => {
                let key = if ty == "ExpressionStatement" { "expression" } else { "init" };
                if let Some(e) = get(&n.raw, key).and_then(node).filter(|e| e.start != usize::MAX) {
                    // Only the parentheses around the expression may sit between its end and the statement's.
                    if !is_blank_or(cx.chars, e.end, n.end, ')') {
                        note(out, ty, "ends where its expression ends", at);
                    }
                }
            }
            _ => {}
        }
        // Operators start at their left operand and end with their right one; only
        // parentheses and blanks may sit between.
        let kid = |k: &str| get(&n.raw, k).and_then(node).filter(|c| c.start != usize::MAX);
        let (l, r) = match ty {
            "BinaryExpression" | "AssignmentExpression" => (kid("left"), kid("right")),
            "ConditionalExpression" => (kid("test"), kid("alternate")),
            "UpdateExpression" => (kid("argument"), None),
            _ => (None, None),
        };
        // A lowered `invoke ... returnvariable="x" {}` assigns the call to `x`: the assignment spans
        // the statement and `x` sits inside an attribute of it.
        let r_spans_all = r.as_ref().is_some_and(|r| (r.start, r.end) == (n.start, n.end));
        if let Some(l) = l.filter(|_| !r_spans_all) {
            if !is_blank_or(cx.chars, n.start, l.start, '(') {
                note(out, ty, "starts at its left operand", at);
            }
        }
        if let Some(r) = r {
            // A statement-level compound assignment (`x += 1;`) is one node and keeps its `;`.
            let tail_ok = |c: char| c == ')' || (ty == "AssignmentExpression" && c == ';');
            if !cx.chars[r.end.min(cx.chars.len())..n.end.min(cx.chars.len())].iter().all(|&c| c.is_whitespace() || tail_ok(c)) {
                note(out, ty, "ends with its right operand", at);
            }
        }
    }
    let here = if has { Some((n.start, n.end)) } else { parent };
    if has {
        scaffold_of.push((n.start, n.end));
    }
    for k in &n.kids {
        check(k, ty, here, scaffold_of, cx, out);
    }
    if has {
        scaffold_of.pop();
    }
}

/// Rule failures the front-ends cannot satisfy yet: `(node type, rule)` and why.
const KNOWN: &[((&str, &str), &str)] = &[(
    ("BinaryExpression", "starts at its left operand"),
    "a unary plus (`+\"7\" + 1`) is dropped by the parser and has no node: the enclosing node starts at the `+`",
)];

#[test]
fn every_node_of_the_repository_corpus_has_its_true_extent() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    collect(&repo.join("tests"), &mut files);
    collect(&repo.join("crates/cli/tests/fixtures/lucee_coverage"), &mut files);
    // `EXTENT_EXTRA=<file>`: walk one more file (a way to look at a case by hand).
    if let Ok(extra) = std::env::var("EXTENT_EXTRA") {
        files.push(PathBuf::from(extra));
    }
    files.sort();
    assert!(files.len() > 200, "corpus not found under {repo:?}");

    let mut out = Violations::new();
    let (mut parsed, mut failed) = (0usize, 0usize);
    let only = std::env::var("EXTENT_ONLY").ok();
    for f in &files {
        let Ok(src) = std::fs::read_to_string(f) else { continue };
        let rel = f.strip_prefix(&repo).unwrap_or(f).to_string_lossy().to_string();
        if only.as_ref().is_some_and(|o| !rel.contains(o.as_str())) {
            continue;
        }
        let src = src.strip_prefix('\u{feff}').unwrap_or(&src).to_string();
        let tag = rel.ends_with(".cfm") || cfml_compiler::tag_parser::has_cfml_tags(&src);
        let Ok(tree) = ast_from_source(&src, &rel, tag) else {
            failed += 1;
            continue;
        };
        parsed += 1;
        let chars: Vec<char> = src.chars().collect();
        // `EXTENT_DUMP=1 EXTENT_ONLY=<path part>`: print every node of a file's tree.
        if std::env::var("EXTENT_DUMP").is_ok() {
            let mut all_nodes = Vec::new();
            all(&tree, &chars, &mut all_nodes);
            for (ty, s) in all_nodes {
                println!("{rel}: {ty}: {:?}", s.chars().take(160).collect::<String>());
            }
        }
        check(&tree, "", None, &mut Vec::new(), &Ctx { chars: &chars, file: &rel }, &mut out);
    }
    println!("{parsed} sources walked, {failed} the AST functions reject");

    let mut unexpected = Vec::new();
    for ((ty, rule), (n, example)) in &out {
        let known = KNOWN.iter().any(|((t, r), _)| t == ty && r == rule);
        println!("{} {ty}: {rule} x{n}  e.g. {example}", if known { "known  " } else { "FAILING" });
        if !known {
            unexpected.push(format!("{ty}: {rule} x{n}, e.g. {example}"));
        }
    }
    for ((t, r), why) in KNOWN {
        assert!(out.keys().any(|(ty, rule)| ty == t && rule == r), "KNOWN entry no longer fails, remove it: {t}: {r} ({why})");
    }
    assert!(unexpected.is_empty(), "{} rules failed:\n{}", unexpected.len(), unexpected.join("\n"));
    assert!(parsed > 150, "only {parsed} sources parsed");
}
