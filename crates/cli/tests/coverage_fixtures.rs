//! The coverage provider against lucee-coverage's own fixtures and listings.
//!
//! `fixtures/lucee_coverage` holds the sources of lucee-coverage's `test/branches` (`src/`) and
//! `test/branches/statements` (`extra/src/`), the two drivers that run them exactly as its `run.cfm`
//! files do, and Lucee's expected listings (`lucee-*.txt`, copied unchanged). The drivers print what
//! the provider API (`luceecoverage.Coverage`: `lines`, `branches`, `partialLines`, ...) answers, in
//! the format of those listings, so each is compared with Lucee's own figures:
//!
//! * the hits of every executable line (`lucee-branches-report.txt`, the report's per-line hits);
//! * every decision's `reached` and arm counts (`lucee-branches-decisions.txt`);
//! * the statement fixtures: decisions, partial lines, pseudo-constructor lines
//!   (`lucee-statements.txt`).
//!
//! Where this engine and Lucee differ, the difference is listed below with its reason; any other
//! difference fails the test.

use std::process::Command;

fn dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/lucee_coverage")
}

/// Run a driver (`.cfconfig.json` of the fixtures turns the provider on) and return what it printed.
fn run(driver: &str) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustcfml"));
    cmd.arg(dir().join(driver)).env_remove("RUSTCFML_COVERAGE");
    let o = cmd.output().expect("run rustcfml");
    assert!(o.status.success(), "{driver}: {}\n{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).to_string()
}

fn lucee(name: &str) -> String {
    std::fs::read_to_string(dir().join(name)).unwrap()
}

/// What each file's rows are: `(file, row)` pairs, in order.
type Rows = Vec<(String, String)>;

/// The `lines` rows of a driver listing, one `file: N=hits` entry per line.
fn our_lines(listing: &str) -> Rows {
    let mut out = Vec::new();
    let mut file = String::new();
    for l in listing.lines() {
        if let Some(f) = l.strip_prefix("== ") {
            file = f.to_string();
        } else if let Some(rest) = l.strip_prefix("lines") {
            out.extend(rest.split_whitespace().map(|p| (file.clone(), format!("line {}", p.replace('=', " hits ")))));
        }
    }
    out
}

/// Lucee's `expected-report.txt`: the `<line number= hits=>` of each class of its report.
fn lucee_lines() -> Rows {
    let text = lucee("lucee-branches-report.txt");
    let mut out = Vec::new();
    for class in text.split("<class ").skip(1) {
        let name = class.split('"').nth(1).unwrap().to_string();
        let body = class.split("<lines>").nth(1).unwrap().split("</lines>").next().unwrap();
        for l in body.split("<line ").skip(1) {
            let n = l.split("number=\"").nth(1).unwrap().split('"').next().unwrap();
            let h = l.split("hits=\"").nth(1).unwrap().split('"').next().unwrap();
            out.push((name.clone(), format!("line {n} hits {h}")));
        }
    }
    out
}

/// Lucee's `expected.txt` of test/branches in the shape the driver prints: `kind line L reached=R arm=hits ... covered c/t`.
fn lucee_decisions() -> Rows {
    let mut out: Rows = Vec::new();
    let mut file = String::new();
    for l in lucee("lucee-branches-decisions.txt").lines() {
        if let Some(f) = l.strip_prefix("== ") {
            file = f.to_string();
        } else if l.starts_with("  reached=") {
            let row = &mut out.last_mut().unwrap().1;
            row.push(' ');
            row.push_str(l.trim());
        } else if !l.is_empty() {
            // "if line 4 offset=65 parent=0 then@92 | else@-(implicit)" -> "if line 4 "
            let mut w = l.split_whitespace();
            out.push((file.clone(), format!("{} line {}", w.next().unwrap(), w.nth(1).unwrap())));
        }
    }
    out
}

fn our_decisions(listing: &str) -> Rows {
    let mut out: Rows = Vec::new();
    let mut file = String::new();
    let mut skip = false;
    for l in listing.lines() {
        if let Some(f) = l.strip_prefix("== ") {
            file = f.to_string();
        } else if l.starts_with("  reached=") {
            if !skip {
                let row = &mut out.last_mut().unwrap().1;
                row.push(' ');
                row.push_str(l.trim());
            }
        } else if !l.starts_with("lines") && !l.is_empty() {
            // Lucee's statement listings were recorded without the jump counters: no expression
            // decisions in them (those are compared against test/branches/expressions below).
            skip = ["and ", "or ", "ternary ", "elvis "].iter().any(|k| l.trim().starts_with(k));
            if !skip {
                out.push((file.clone(), l.trim().to_string()));
            }
        }
    }
    out
}

/// Everything in `ours` that `theirs` does not have, and the reverse, as `+`/`-` rows of a file.
fn diff_rows(ours: &Rows, theirs: &Rows) -> Vec<String> {
    let mut out = Vec::new();
    for (f, r) in ours {
        if !theirs.contains(&(f.clone(), r.clone())) {
            out.push(format!("+ {f}: {r}"));
        }
    }
    for (f, r) in theirs {
        if !ours.contains(&(f.clone(), r.clone())) {
            out.push(format!("- {f}: {r}"));
        }
    }
    out
}

/// Every difference must be listed here with its reason, and every listed one must still occur.
/// `+` is a row only this engine has, `-` a row only Lucee's listing has.
fn check(what: &str, found: Vec<String>, known: &[(&str, &str)]) {
    let unexpected: Vec<&String> = found.iter().filter(|f| !known.iter().any(|(k, _)| k == f)).collect();
    let stale: Vec<&&str> = known.iter().map(|(k, _)| k).filter(|k| !found.iter().any(|f| f == **k)).collect();
    assert!(unexpected.is_empty(), "{what}: differences from Lucee's listing that are not known:\n{}", unexpected.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n"));
    assert!(stale.is_empty(), "{what}: known differences that no longer occur (remove them): {stale:?}");
}

#[test]
fn line_hits_match_lucees_listing() {
    let ours = our_lines(&run("run_branches.cfm"));
    check(
        "lines",
        diff_rows(&ours, &lucee_lines()),
        &[
            // `<cfimport>` is resolved when the page is compiled: no statement runs for it.
            ("- src/imported.cfm: line 1 hits 0", "<cfimport> is a compile-time directive here, not a statement"),
        ],
    );
}

#[test]
fn decisions_match_lucees_listing() {
    let ours = our_decisions(&run("run_branches.cfm"));
    check(
        "decisions",
        diff_rows(&ours, &lucee_decisions()),
        &[
            // A script do / while is a loop decision on Lucee (line of its first body statement, reached -1).
            // Here it is not a decision: its body always runs once (docs/coverage.md, "What is not measured").
            ("- src/DoWhile.cfc: loop line 7 reached=n/a body=4 covered 1/1", "do/while is not a decision here"),
            ("- src/DoWhile.cfc: loop line 17 reached=n/a body=0 covered 0/1", "do/while is not a decision here"),
            ("- src/Edge.cfc: loop line 8 reached=n/a body=2 covered 1/1", "do/while is not a decision here"),
            // An `if` whose first statement is a do/while: Lucee cannot count its arms (7.1 and later);
            // here they are exact, and equal to Lucee 7.0's own listing (expected-7.0.txt).
            ("- src/DoWhile.cfc: if line 15 reached=1 then=0 else=n/a covered 0/1", "Lucee cannot count the else arm after a do/while"),
            ("+ src/DoWhile.cfc: if line 15 reached=1 then=0 else=1 covered 1/2", "exact"),
            ("- src/Edge.cfc: if line 6 reached=2 then=2 else=n/a covered 1/1", "Lucee cannot count the else arm after a do/while"),
            ("+ src/Edge.cfc: if line 6 reached=2 then=1 else=1 covered 2/2", "exact"),
        ],
    );
}

/// Every row of Lucee's statements listing (decisions with `reached`, partial lines, the lines of the
/// pseudo-constructor files, what is not measured), run the way its own run.cfm runs it.
#[test]
fn statement_listing_matches_lucees() {
    // Lucee's statement listings were recorded without the jump counters: leave out the expression
    // decisions (they are compared against test/branches/expressions, below).
    let expression = |l: &str| ["and line ", "or line ", "ternary line ", "elvis line "].iter().any(|k| l.trim_start().starts_with(k));
    let ours: Rows = run("run_statements.cfm").lines().filter(|l| !l.is_empty() && !expression(l)).map(|l| (String::new(), l.to_string())).collect();
    let theirs: Rows = lucee("lucee-statements.txt").lines().filter(|l| !l.is_empty()).map(|l| (String::new(), l.to_string())).collect();
    let mut found = Vec::new();
    // Rows repeat across files ("== src/..." headers keep them apart in order); compare the file blocks one by one.
    let blocks = |rows: &Rows| -> Vec<(String, Vec<String>)> {
        let mut out: Vec<(String, Vec<String>)> = Vec::new();
        for (_, r) in rows {
            if let Some(f) = r.strip_prefix("== ") {
                out.push((f.to_string(), vec![]));
            } else {
                out.last_mut().unwrap().1.push(r.clone());
            }
        }
        out
    };
    let (ours, theirs) = (blocks(&ours), blocks(&theirs));
    assert_eq!(ours.iter().map(|b| &b.0).collect::<Vec<_>>(), theirs.iter().map(|b| &b.0).collect::<Vec<_>>(), "the same files, in the same order");
    for ((file, o), (_, t)) in ours.iter().zip(&theirs) {
        let o: Rows = o.iter().map(|r| (file.clone(), r.clone())).collect();
        let t: Rows = t.iter().map(|r| (file.clone(), r.clone())).collect();
        found.extend(diff_rows(&o, &t));
    }
    check(
        "statements",
        found,
        &[
            ("- src/DoWhile.cfc: loop line 7 reached=-1 body:4 covered 1/1", "do/while is not a decision here"),
            ("- src/DoWhile.cfc: loop line 17 reached=-1 body:0 covered 0/1", "do/while is not a decision here"),
            ("- src/Edge.cfc: loop line 8 reached=-1 body:2 covered 1/1", "do/while is not a decision here"),
            ("- src/DoWhile.cfc: if line 15 reached=1 then:0,else:0 covered 0/1", "Lucee cannot count the else arm after a do/while"),
            ("+ src/DoWhile.cfc: if line 15 reached=1 then:0,else:1 covered 1/2", "exact"),
            ("- src/Edge.cfc: if line 6 reached=2 then:2,else:0 covered 1/1", "Lucee cannot count the else arm after a do/while"),
            ("+ src/Edge.cfc: if line 6 reached=2 then:1,else:1 covered 2/2", "exact"),
            // The statements of a `thread { }` body of a function see its `arguments` on Lucee; here the
            // body fails on `arguments.n` (the thread ends in error), so its `if` is reached and never decided.
            ("- src/Engine.cfc: if line 25 reached=2 then:0,else:2 covered 1/2", "engine: arguments scope is not visible in a thread body"),
            ("+ src/Engine.cfc: if line 25 reached=2 then:0,else:0 covered 0/2", "engine: arguments scope is not visible in a thread body"),
        ],
    );
}

/// The property fixtures (`PseudoProp*`, pinned by lucee-coverage's `expected-offsets.txt`): the key of every
/// counted statement (`fileHits` offset), its hits and the text that starts there. `+` rows are ours, `-` Lucee's.
#[test]
fn property_statement_keys_match_lucees() {
    let rows = |text: &str| -> Rows {
        let mut file = String::new();
        let mut out = Vec::new();
        for l in text.lines().filter(|l| !l.is_empty()) {
            match l.strip_prefix("== ") {
                Some(f) => file = f.to_string(),
                None => out.push((file.clone(), l.trim().to_string())),
            }
        }
        out
    };
    let ours = rows(&run("run_property_offsets.cfm"));
    assert!(ours.len() > 30, "the driver listed the property fixtures: {ours:?}");
    // Every property key and hit count is Lucee's. What differs is not a property: the key of a `return`
    // (Lucee: after the keyword, here: the keyword).
    let ret = "key of a return statement: here its keyword, on Lucee the position after it";
    check(
        "property keys",
        diff_rows(&ours, &rows(&lucee("lucee-property-offsets.txt"))),
        &[
            ("+ src/PseudoPropAbstract.cfc: @200 hits=0 [return 1; }⏎}⏎]", ret),
            ("- src/PseudoPropAbstract.cfc: @206 hits=0 [ 1; }⏎}⏎]", ret),
            ("+ src/PseudoPropChild.cfc: @292 hits=0 [return \"child\"; }⏎}⏎]", ret),
            ("- src/PseudoPropChild.cfc: @298 hits=0 [ \"child\"; }⏎}⏎]", ret),
            ("+ src/PseudoPropConcrete.cfc: @117 hits=0 [return 2; }⏎}⏎]", ret),
            ("- src/PseudoPropConcrete.cfc: @123 hits=0 [ 2; }⏎}⏎]", ret),
            ("+ src/PseudoPropGetter.cfc: @203 hits=2 [return \"explicit\"; }⏎}⏎]", ret),
            ("- src/PseudoPropGetter.cfc: @209 hits=2 [ \"explicit\"; }⏎}⏎]", ret),
            ("+ src/PseudoPropImpl.cfc: @175 hits=0 [return \"impl\"; }⏎}⏎]", ret),
            ("- src/PseudoPropImpl.cfc: @181 hits=0 [ \"impl\"; }⏎}⏎]", ret),
            ("+ src/PseudoPropParent.cfc: @258 hits=0 [return \"parent\"; }⏎}⏎]", ret),
            ("- src/PseudoPropParent.cfc: @264 hits=0 [ \"parent\"; }⏎}⏎]", ret),
            ("+ src/PseudoPropScript.cfc: @268 hits=0 [return 1; }⏎}⏎]", ret),
            ("- src/PseudoPropScript.cfc: @274 hits=0 [ 1; }⏎}⏎]", ret),
        ],
    );
}

/// The branch figures of each decision line, read through the provider API (`branches()`): the
/// covered / total arms of every decision that starts on the line, added up.
#[test]
fn branch_figures_per_line_match_lucees() {
    let listing = run("run_branches.cfm");
    // file -> line -> (covered, total)
    let mut figures: std::collections::BTreeMap<String, std::collections::BTreeMap<u32, (u32, u32)>> = Default::default();
    let (mut file, mut line) = (String::new(), 0u32);
    for l in listing.lines() {
        if let Some(f) = l.strip_prefix("== ") {
            file = f.to_string();
        } else if l.starts_with("  reached=") {
            let c = l.rsplit("covered ").next().unwrap();
            let (c, t) = c.split_once('/').unwrap();
            let e = figures.entry(file.clone()).or_default().entry(line).or_default();
            e.0 += c.trim().parse::<u32>().unwrap();
            e.1 += t.trim().parse::<u32>().unwrap();
        } else if !l.starts_with("lines") && !l.is_empty() {
            line = l.split_whitespace().nth(2).unwrap().parse().unwrap();
        }
    }
    let decisions = |file: &str| -> Vec<(u32, String)> {
        figures
            .iter()
            .find(|(f, _)| f.ends_with(file))
            .unwrap_or_else(|| panic!("{file} not in the listing:\n{listing}"))
            .1
            .iter()
            .filter(|(_, (_, t))| *t > 0)
            .map(|(l, (c, t))| (*l, format!("{c}/{t}")))
            .collect()
    };
    let want = |rows: &[(u32, &str)]| rows.iter().map(|(l, c)| (*l, c.to_string())).collect::<Vec<_>>();
    assert_eq!(decisions("src/Calc.cfc"), want(&[(4, "2/2"), (6, "1/2")]));
    // Edge.cfc line 6: exact here (2/2), 1/1 on Lucee 7.1 (see the listing tests).
    assert_eq!(decisions("src/Edge.cfc"), want(&[(5, "1/2"), (6, "2/2"), (11, "2/2"), (19, "1/1"), (20, "0/1")]));
    assert_eq!(decisions("src/edge.cfm"), want(&[(1, "0/1"), (2, "0/1"), (3, "1/1"), (4, "1/1")]));
}

// ---- expression decisions: lucee-coverage's test/branches/expressions ----

fn expr_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/lucee_expressions")
}

/// A listing of expression decisions as rows: one row per decision, its `condition` and `span`
/// lines joined with ` | `. Everything else Lucee's `expected.txt` prints (offset checks, the
/// statement decisions' conditions, jump-count diagnostics) is not about expression decisions.
fn expression_rows(listing: &str) -> Rows {
    let mut out: Rows = Vec::new();
    let mut file = String::new();
    for l in listing.lines() {
        if let Some(f) = l.strip_prefix("== ") {
            file = f.to_string();
        } else if l.starts_with("  condition ") || l.starts_with("  span ") {
            let row = &mut out.last_mut().unwrap().1;
            row.push_str(" |");
            row.push_str(l.trim_end());
        } else if ["ternary line ", "and line ", "or line ", "elvis line "].iter().any(|k| l.starts_with(k)) {
            out.push((file.clone(), l.trim_end().to_string()));
        }
    }
    out
}

fn run_expressions() -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustcfml"));
    cmd.arg(expr_dir().join("run_expressions.cfm")).env_remove("RUSTCFML_COVERAGE");
    let o = cmd.output().expect("run rustcfml");
    assert!(o.status.success(), "run_expressions: {}\n{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).to_string()
}

/// The expression decisions (kind, line, `reached`, arm counts, condition, every span with its
/// hits, `arm` and the text under it) against Lucee 7.1's own `expected.txt` for the same sources
/// and calls. A difference is allowed only for a decision listed below, with its reason; a listed
/// one that no longer differs fails (remove it).
#[test]
fn expression_decisions_match_lucees_listing() {
    let ours = expression_rows(&run_expressions());
    let theirs = expression_rows(&std::fs::read_to_string(expr_dir().join("lucee-expressions.txt")).unwrap());
    assert!(theirs.len() > 300, "the reference listing has its decisions: {}", theirs.len());
    // `file: kind line N` of a differing row.
    let site = |row: &str| row.split(" reached=").next().unwrap().to_string();
    let found: Vec<String> = diff_rows(&ours, &theirs).iter().map(|d| format!("{} {}", &d[..1], site(&d[2..]))).collect();
    let known: &[(&str, &str)] = &[
        // Lucee counts columns and offsets in UTF-16 units, this engine in code points (`offsetUnit`): after the emoji they differ.
        ("src/Astral.cfc: ternary line 2", "offsetUnit: UTF-16 on Lucee, code points here"),
        ("src/Astral.cfc: and line 3", "offsetUnit"),
        ("src/Astral.cfc: elvis line 4", "offsetUnit"),
        // Lucee withholds the decisions of a try / finally whose jump count it cannot match (`jump-count-mismatch`); an AST needs no jumps.
        ("src/Fin.cfc: ternary line 8", "Lucee: jump-count-mismatch; measured here"),
        ("src/Fin.cfc: ternary line 15", "Lucee: jump-count-mismatch; measured here"),
        ("src/Fin.cfc: ternary line 51", "Lucee: jump-count-mismatch; measured here"),
        ("src/Try.cfc: ternary line 90", "Lucee: jump-count-mismatch; measured here"),
        // The `null` literal has no position on Lucee: its span (and the condition that runs to it) is left out. Here it has its extent.
        ("src/Lit.cfc: elvis line 4", "null has no extent on Lucee"),
        ("src/Lit.cfc: ternary line 7", "null has no extent on Lucee"),
        ("src/StaticAccess.cfc: elvis line 52", "null has no extent on Lucee"),
        ("src/StaticAccess.cfc: elvis line 55", "null has no extent on Lucee"),
        // `a::b` (a static access) is not supported here: the left raises and `?:` takes the default; the function is withheld on Lucee.
        ("src/StaticAccess.cfc: elvis line 8", "static access `::` raises here"),
        ("src/StaticAccess.cfc: elvis line 13", "static access `::` raises here"),
        // Lucee has no extent for a string with interpolation: that span and the condition are left out.
        ("src/Odd.cfc: ternary line 21", "interpolated string has no extent on Lucee"),
        // The fixture's function that reaches a static access is run here and not on Lucee (reached=0 there).
        ("src/Odd.cfc: and line 3", "Lucee does not run it (static access)"),
        // Lucee 7.1's tree gives a ternary the position of its `?`: the line of the else-if it is in moves to the next one (P7 of 10.8).
        ("src/Spread.cfc: ternary line 10", "Lucee's AST quirk: its line is 11"),
        ("src/Spread.cfc: ternary line 11", "Lucee's AST quirk: its line is 11"),
        // `<cfloop condition="a and b">` is a string Lucee evaluates (`string-expression`: not measured). Here the condition is parsed
        // like any expression and its operands have their extents inside the quotes.
        ("src/Str.cfc: and line 4", "Lucee: string-expression"),
        ("src/hard.cfm: and line 13", "Lucee: string-expression"),
        ("src/str.cfm: and line 2", "Lucee: string-expression"),
        ("src/str.cfm: or line 3", "Lucee: string-expression"),
        ("src/str.cfm: and line 6", "Lucee: string-expression"),
        ("src/str.cfm: and line 8", "Lucee: string-expression"),
        // A ternary in `#...#` of a numeric `<cfloop from= to=>` body: Lucee withholds it.
        ("src/loops.cfm: ternary line 7", "Lucee withholds it"),
    ];
    let unexpected: Vec<&String> = found.iter().filter(|f| !known.iter().any(|(k, _)| f[2..] == **k)).collect();
    let stale: Vec<&&str> = known.iter().map(|(k, _)| k).filter(|k| !found.iter().any(|f| f[2..] == ***k)).collect();
    assert!(unexpected.is_empty(), "expression decisions that differ from Lucee's listing and are not known:\n{}", unexpected.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n"));
    assert!(stale.is_empty(), "known differences that no longer occur (remove them): {stale:?}");
}
