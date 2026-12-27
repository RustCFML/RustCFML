//! The whole-file tag-to-script conversion is retired: a tag template is built
//! into the tree by `tag_ast`. `tag_parser`'s `tags_to_script*` functions remain
//! only as the oracle the differential tests compare the front-end against and as
//! the leaf lowering `tag_ast` delegates single tags to. No product code may call
//! them.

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

#[test]
fn product_code_does_not_use_the_whole_file_conversion() {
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
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let in_compiler = f.to_string_lossy().contains("cfml-compiler/src/");
        if in_compiler && matches!(name.as_str(), "tag_parser.rs" | "tag_ast.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap();
        for (n, line) in text.lines().enumerate() {
            let t = line.trim_start();
            if !t.starts_with("//") && line.contains("tags_to_script") {
                offenders.push(format!("{}:{}", f.display(), n + 1));
            }
        }
    }
    assert!(offenders.is_empty(), "whole-file conversion used by: {offenders:?}");
}
