//! Compiles `page/` into the server. The list of its files, and `features.js`, which imports every
//! module in `page/features/`, are read from the folder, so that adding a file is the whole change.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

fn main() {
    let page = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("page");
    let mut files = Vec::new();
    walk(&page, &page, &mut files);
    files.sort();
    let features: String = files
        .iter()
        .filter(|(name, _)| name.starts_with("features/") && name.ends_with(".js"))
        .map(|(name, _)| format!("import \"./{name}\";\n"))
        .collect();
    let mut out = String::from("pub const FILES: &[(&str, &str)] = &[\n");
    for (name, path) in &files {
        writeln!(out, "    ({name:?}, include_str!({path:?})),").unwrap();
    }
    writeln!(out, "    (\"features.js\", {features:?}),\n];").unwrap();
    let to = PathBuf::from(env::var("OUT_DIR").unwrap()).join("page.rs");
    fs::write(to, out).unwrap();
}

fn walk(root: &Path, dir: &Path, found: &mut Vec<(String, PathBuf)>) {
    let rel = dir.strip_prefix(root).unwrap();
    let watched = if rel.as_os_str().is_empty() {
        PathBuf::from("page")
    } else {
        Path::new("page").join(rel)
    };
    println!("cargo:rerun-if-changed={}", watched.display());
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            walk(root, &path, found);
        } else {
            let name = path.strip_prefix(root).unwrap();
            found.push((name.to_string_lossy().into_owned(), path));
        }
    }
}
