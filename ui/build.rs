//! Finds the plug-ins: every folder in `src/screens` and `src/camera/panels`
//! with a `mod.rs` becomes a module, and its `SCREEN` or `PANEL` joins the
//! list. Adding one edits no shared file.

use std::{env, fmt::Write, fs, path::Path};

fn main() {
    // Set by `build.ps1 -Only`, so that someone else's half-finished work
    // can't break your build.
    println!("cargo:rerun-if-env-changed=WYZE_UI_ONLY");
    let only = env::var("WYZE_UI_ONLY").unwrap_or_default();
    find("src/screens", "SCREEN", "Screen", "screens.rs", &only);
    find("src/camera/panels", "PANEL", "CameraPanel", "panels.rs", &only);
}

fn find(folder: &str, item: &str, kind: &str, output: &str, only: &str) {
    println!("cargo:rerun-if-changed={folder}");
    let root = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join(folder);
    let mut names: Vec<String> = fs::read_dir(&root)
        .unwrap()
        .flatten()
        .filter(|entry| entry.path().join("mod.rs").is_file())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| only.is_empty() || only.split(',').any(|o| o == name))
        .collect();
    names.sort();

    let mut code = String::new();
    for name in &names {
        let path = root.join(name).join("mod.rs");
        writeln!(code, "#[path = {path:?}]\npub mod {name};").unwrap();
    }
    let list: Vec<String> = names.iter().map(|n| format!("{n}::{item}")).collect();
    writeln!(code, "static FOUND: &[{kind}] = &[{}];", list.join(", ")).unwrap();
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join(output), code).unwrap();
}
