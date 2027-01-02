//! The lucee-coverage provider (`Coverage.start()` / `stop()` and the
//! `/luceecoverage` component) exists only when coverage is enabled by
//! configuration. `tests/stdlib/test_coverage_provider.cfm` checks the contract
//! in whichever state it finds the process; these runs put it in each state.

use std::process::Command;

fn run(dir: &str, envs: &[(&str, &str)]) -> String {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/coverage_provider").join(dir);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustcfml"));
    cmd.arg(root.join("driver.cfm")).env_remove("RUSTCFML_COVERAGE");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("run rustcfml");
    let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{text}");
    text
}

#[test]
fn disabled_the_class_is_unknown_and_the_mapping_absent() {
    let out = run("disabled", &[]);
    assert!(out.contains("PROVIDER=disabled"), "{out}");
    assert!(out.contains("ALL TESTS PASSED"), "{out}");
}

#[test]
fn enabled_by_cfconfig_the_contract_holds() {
    let out = run("enabled", &[]);
    assert!(out.contains("PROVIDER=enabled"), "{out}");
    assert!(out.contains("ALL TESTS PASSED"), "{out}");
    assert!(!out.contains("skipped:"), "{out}");
}

#[test]
fn the_sandbox_refuses_it_even_when_enabled() {
    // coverage.enabled AND security.sandbox: the analysis reads files by path and writes its
    // component to the temp directory, so the class does not exist.
    let out = run("sandboxed", &[]);
    assert!(out.contains("PROVIDER=disabled"), "{out}");
    assert!(out.contains("ALL TESTS PASSED"), "{out}");
}

#[test]
fn the_environment_variable_enables_it_too() {
    let report = std::env::temp_dir().join(format!("rustcfml-covprov-{}.json", std::process::id()));
    // A disabled-config directory: only RUSTCFML_COVERAGE turns it on. The suite skips itself
    // when a coverage run is in progress (start() would clear its counts), so it must say so.
    let out = run("disabled", &[("RUSTCFML_COVERAGE", report.to_str().unwrap())]);
    let _ = std::fs::remove_file(&report);
    assert!(out.contains("PROVIDER=enabled"), "{out}");
    // ...one assertion: the skip marker.
    assert!(out.contains("1/1 passed across 1 suites"), "{out}");
}

#[test]
fn cobertura_and_lcov_file_names_are_refused() {
    // Only JSON is written: a name that asks for another format is an error, not JSON in an .xml file.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/coverage_provider/disabled/driver.cfm");
    for name in ["coverage.xml", "coverage.info", "COVERAGE.LCOV"] {
        let report = std::env::temp_dir().join(format!("rustcfml-covref-{}-{name}", std::process::id()));
        let out = Command::new(env!("CARGO_BIN_EXE_rustcfml")).arg(&root).env("RUSTCFML_COVERAGE", &report).output().expect("run rustcfml");
        assert_eq!(out.status.code(), Some(2), "{name}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("only the JSON report is written"), "{name}");
        assert!(!report.exists(), "{name}: nothing is written");
    }
}
