//! A binary built WITHOUT the `coverage` feature must not silently ignore a request for coverage
//! (only compiled in such a build; the default build has the feature and runs the
//! `coverage_*` modules instead).

use std::path::PathBuf;
use std::process::Command;

fn driver(dir: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/coverage_provider").join(dir).join("driver.cfm")
}

fn rustcfml(dir: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustcfml"));
    cmd.arg(driver(dir)).env_remove("RUSTCFML_COVERAGE");
    cmd
}

#[test]
fn the_environment_variable_is_refused_not_ignored() {
    let report = std::env::temp_dir().join(format!("rustcfml-covabsent-{}.json", std::process::id()));
    let out = rustcfml("disabled").env("RUSTCFML_COVERAGE", &report).output().expect("run rustcfml");
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{err}");
    assert!(err.contains("RUSTCFML_COVERAGE is set") && err.contains("`coverage` cargo feature"), "{err}");
    assert!(!report.exists(), "no report is written");
}

#[test]
fn coverage_enabled_in_the_configuration_is_refused_not_ignored() {
    // tests/coverage_provider/enabled has `{"coverage": {"enabled": true}}` in its .cfconfig.json
    let out = rustcfml("enabled").output().expect("run rustcfml");
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{err}");
    assert!(err.contains("coverage.enabled") && err.contains("`coverage` cargo feature"), "{err}");
}

#[test]
fn the_provider_is_absent_when_nobody_asked_for_coverage() {
    let out = rustcfml("disabled").output().expect("run rustcfml");
    let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("PROVIDER=disabled"), "{text}");
}

#[test]
fn the_provider_class_names_the_missing_feature() {
    let dir = std::env::temp_dir().join(format!("rustcfml-covabsent-cls-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let page = dir.join("probe.cfm");
    std::fs::write(
        &page,
        "<cfscript>try { createObject( \"java\", \"io.github.xdecock.luceecoverage.Coverage\" ); writeOutput( \"CREATED\" ); } catch ( any e ) { writeOutput( e.message ); }</cfscript>",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_rustcfml")).arg(&page).env_remove("RUSTCFML_COVERAGE").output().expect("run rustcfml");
    let _ = std::fs::remove_dir_all(&dir);
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(text.contains("built without the `coverage` cargo feature"), "{text}");
}
