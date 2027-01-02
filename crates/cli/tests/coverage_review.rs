//! What a run with coverage on must not get wrong: the program behaves as without it, every
//! construct of the source counts once, and a process with nothing to report leaves the report
//! alone.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A fresh directory for one test.
fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rustcfml-covreview-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn run(d: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rustcfml"))
        .args(args)
        .current_dir(d)
        .env("RUSTCFML_COVERAGE", "report.json")
        .output()
        .expect("run rustcfml")
}

/// The report's entry for `file`.
fn measured(d: &Path, file: &str) -> serde_json::Value {
    let text = std::fs::read_to_string(d.join("report.json")).expect("a report");
    let report: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    let files = report["files"].as_array().expect("files");
    let entry = files.iter().find(|f| f["path"].as_str().is_some_and(|p| p.ends_with(file)));
    entry.unwrap_or_else(|| panic!("{file} in {text}")).clone()
}

/// Per source line, the hits of the statement that starts first on it.
fn first_hits(entry: &serde_json::Value) -> Vec<(u64, u64)> {
    let mut by_line = std::collections::BTreeMap::new();
    for s in entry["statements"].as_array().unwrap() {
        let (line, column) = (s["start"]["line"].as_u64().unwrap(), s["start"]["column"].as_u64().unwrap());
        let first = by_line.entry(line).or_insert((column, 0));
        if column <= first.0 {
            *first = (column, s["hits"].as_u64().unwrap());
        }
    }
    by_line.into_iter().map(|(line, (_, hits))| (line, hits)).collect()
}

/// The entries of each loop's body, per source line of the loop.
fn loop_entries(entry: &serde_json::Value) -> Vec<(u64, u64)> {
    entry["branches"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["decision"] == "loop")
        .map(|b| (b["start"]["line"].as_u64().unwrap(), b["arms"][0]["hits"].as_u64().unwrap()))
        .collect()
}

#[test]
fn each_construct_of_the_source_counts_once() {
    let d = dir("once");
    std::fs::write(
        d.join("page.cfm"),
        r#"<cfscript>
q = queryNew("a", "integer", [[1],[2]]);
fileWrite(expandPath("two.txt"), "x#chr(10)#y");
savecontent variable="s" { writeOutput("x"); }
lock name="x" timeout="1" { y = 1; }
silent { z = 2; }
param name="p" default="1";
processingdirective suppressWhiteSpace=true { w = 1; }
cfquery(name="q2", dbtype="query") { writeOutput("select a from q"); }
loop query="q" { r = 1; }
loop file=expandPath("two.txt") index="line" { r = 1; }
</cfscript>
"#,
    )
    .unwrap();
    let out = run(&d, &["page.cfm"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let entry = measured(&d, "page.cfm");
    for (line, hits) in first_hits(&entry) {
        assert_eq!(hits, 1, "line {line}: {entry}");
    }
    assert_eq!(loop_entries(&entry), vec![(10, 2), (11, 2)], "{entry}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_template_class_is_measured_with_the_file_it_stands_in() {
    let d = dir("class");
    std::fs::write(
        d.join("page.cfm"),
        "<cfscript>\nclass Dog {\n    function bark() {\n        return \"woof\";\n    }\n}\nwriteOutput(new Dog().bark());\n</cfscript>\n",
    )
    .unwrap();
    let out = run(&d, &["page.cfm"]);
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "woof");
    let entry = measured(&d, "page.cfm");
    assert!(first_hits(&entry).contains(&(4, 1)), "{entry}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_component_keeps_its_bare_attribute() {
    let d = dir("singleton");
    std::fs::write(d.join("S.cfc"), "<cfscript>\ncomponent singleton {}\n</cfscript>\n").unwrap();
    std::fs::write(d.join("page.cfm"), "<cfscript>writeOutput(structKeyExists(getMetadata(new S()), \"singleton\"));</cfscript>").unwrap();
    let out = run(&d, &["page.cfm"]);
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "true", "{}", String::from_utf8_lossy(&out.stderr));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_capture_started_inside_a_request_counts_what_follows() {
    let d = dir("restart");
    std::fs::write(
        d.join("page.cfm"),
        r#"<cfscript>
rec = createObject("java", "io.github.xdecock.luceecoverage.Coverage");
an = createObject("component", "luceecoverage.Coverage").init();
an.beginRequest("one");
rec.start();
a = 1;
an.endRequest("one");
</cfscript>
"#,
    )
    .unwrap();
    let out = run(&d, &["page.cfm"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let entry = measured(&d, "page.cfm");
    assert!(first_hits(&entry).contains(&(6, 1)), "{entry}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_run_with_nothing_compiled_leaves_the_report_alone() {
    let d = dir("keep");
    std::fs::write(d.join("report.json"), "earlier").unwrap();
    assert!(run(&d, &["--version"]).status.success());
    assert_eq!(std::fs::read_to_string(d.join("report.json")).unwrap(), "earlier");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn warm_is_refused_while_coverage_is_on() {
    let d = dir("warm");
    std::fs::create_dir_all(d.join("site")).unwrap();
    std::fs::write(d.join("site/a.cfm"), "<cfset a = 1>").unwrap();
    let out = run(&d, &["--warm", "site", "--bytecode-cache", "cache"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--warm cannot run with coverage on"));
    let _ = std::fs::remove_dir_all(&d);
}
