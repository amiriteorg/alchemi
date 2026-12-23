//! Digest the sources that decide what a finding is. A decision carries it, so
//! a later one can tell a changed rule from a changed project, and a server
//! answers only clients with the same one. Unlike a hash of the binary it is
//! the same on every platform. Whole crates, so that no new file is forgotten.
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

const SOURCES: [&str; 6] = [
    "Cargo.lock",
    "crates/alchemi-adapters/src",
    "crates/alchemi-cli/src",
    "crates/alchemi-compiler/src",
    "crates/alchemi-core/src",
    "crates/alchemi-graph/src",
];

fn collect(path: PathBuf, files: &mut Vec<PathBuf>) {
    if path.is_dir() {
        for entry in fs::read_dir(&path).expect("readable source directory") {
            collect(entry.expect("readable source entry").path(), files);
        }
    } else {
        files.push(path);
    }
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root");
    let mut files = Vec::new();
    for source in SOURCES {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        collect(path, &mut files);
    }
    files.sort();
    let mut digest = Sha256::new();
    for path in files {
        let name = path.strip_prefix(root).expect("workspace path");
        let body = fs::read(&path).expect("readable source file");
        for part in [name.to_string_lossy().as_bytes(), &body] {
            digest.update((part.len() as u64).to_be_bytes());
            digest.update(part);
        }
    }
    println!("cargo:rustc-env=ALCHEMI_SCANNER={:x}", digest.finalize());
}
