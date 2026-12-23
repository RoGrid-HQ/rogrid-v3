use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let plugin_root = manifest_dir.join("../../plugin");
    println!("cargo:rerun-if-changed={}", plugin_root.display());

    let mut files = Vec::new();
    collect_luau_files(&plugin_root, &plugin_root, &mut files);
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let dest = out_dir.join("plugin_sources.rs");

    let mut generated = String::from("pub const PLUGIN_FILES: &[(&str, &str)] = &[\n");
    for (rel_posix, abs_path) in files {
        let abs_str = abs_path
            .canonicalize()
            .unwrap_or(abs_path)
            .to_string_lossy()
            .replace('\\', "/");
        generated.push_str(&format!(
            "    ({rel_posix:?}, include_str!({abs_str:?})),\n"
        ));
    }
    generated.push_str("];\n");

    fs::write(&dest, generated).expect("write plugin_sources.rs");
}

fn collect_luau_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();

    for path in paths {
        if path.is_dir() {
            println!("cargo:rerun-if-changed={}", path.display());
            collect_luau_files(root, &path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("luau") {
            println!("cargo:rerun-if-changed={}", path.display());
            if let Ok(rel) = path.strip_prefix(root) {
                let rel_posix = rel.to_string_lossy().replace('\\', "/");
                out.push((rel_posix, path));
            }
        }
    }
}
