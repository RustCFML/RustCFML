//! The whole-file tag-to-script conversion is gone: a tag template is built into
//! the tree by `tag_ast`, and what remains of the tag lowering is the scaffolding
//! of a few shell tags. Nothing may bring the entry points (`tags_to_script*`) or
//! the `text-lowering` feature back.

use std::path::Path;

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            if !matches!(p.file_name().and_then(|n| n.to_str()), Some("target" | "tests" | "examples" | "benches")) {
                rust_files(&p, out);
            }
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

const RETIRED: &str = "tags_to_script";

#[test]
fn the_whole_file_conversion_does_not_exist() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for c in std::fs::read_dir(&crates).unwrap().flatten() {
        let src = c.path().join("src");
        if src.is_dir() {
            rust_files(&src, &mut files);
        }
    }
    assert!(files.len() > 50, "found {} sources", files.len());
    let mut offenders = Vec::new();
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap();
        for (n, line) in text.lines().enumerate() {
            if !line.trim_start().starts_with("//") && line.contains(RETIRED) {
                offenders.push(format!("{}:{}", f.display(), n + 1));
            }
        }
    }
    assert!(offenders.is_empty(), "the retired whole-file conversion is used by: {offenders:?}");
}

#[test]
fn no_crate_declares_or_enables_text_lowering() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut offenders = Vec::new();
    for c in std::fs::read_dir(&crates).unwrap().flatten() {
        let Ok(toml) = std::fs::read_to_string(c.path().join("Cargo.toml")) else { continue };
        if toml.lines().any(|l| !l.trim_start().starts_with('#') && l.contains("text-lowering")) {
            offenders.push(c.path().display().to_string());
        }
    }
    assert!(offenders.is_empty(), "text-lowering named by: {offenders:?}");
}
