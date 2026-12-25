//! abstract/final enforcement must not depend on whether the class was compiled
//! in this process or loaded from the bytecode cache. The class-link checks are
//! gated by a process-wide "any abstract/final function exists" flag that the
//! compiler arms; a cache load bypasses the compiler, so a warm run used to
//! enforce nothing (the cold run threw, the warm run silently succeeded).

use std::path::PathBuf;
use std::process::Command;

fn run(cache: &std::path::Path) -> String {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/abstract_final_warm");
    let out = Command::new(env!("CARGO_BIN_EXE_rustcfml"))
        .arg("--bytecode-cache")
        .arg(cache)
        .arg(dir.join("run.cfm"))
        .output()
        .expect("spawn rustcfml");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn warm_run_enforces_abstract_and_final_like_cold_run() {
    let cache = std::env::temp_dir().join(format!("rustcfml-abs-warm-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cache);
    std::fs::create_dir_all(&cache).unwrap();

    let cold = run(&cache);
    assert!(
        std::fs::read_dir(&cache).unwrap().next().is_some(),
        "the cold run wrote nothing to the bytecode cache, so the warm run proves nothing"
    );
    let warm = run(&cache);
    let _ = std::fs::remove_dir_all(&cache);

    for (label, out) in [("cold", &cold), ("warm", &warm)] {
        assert!(!out.contains("abstract=OK"), "{label}: abstract not enforced:\n{out}");
        assert!(!out.contains("final=OK"), "{label}: final not enforced:\n{out}");
        assert!(!out.contains("invokeAbstract=OK"), "{label}: invoke() skipped the abstract check:\n{out}");
        assert!(!out.contains("not found"), "{label}: a load failure was reported as not-found:\n{out}");
    }
    assert_eq!(cold, warm, "warm output differs from cold");
}
