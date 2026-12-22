use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    steam_dll();
    tauri_build::build()
}

/// steam_api64.dll gehört Valve und liegt deshalb nicht im Repository. Sie kommt
/// aus dem Paket steamworks-sys, passend zur Version in Cargo.lock.
fn steam_dll() {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let to = here.join("steam_api64.dll");
    println!("cargo:rerun-if-changed=Cargo.lock");
    println!("cargo:rerun-if-changed=steam_api64.dll");
    let out = Command::new(std::env::var("CARGO").unwrap())
        .args(["metadata", "--format-version", "1", "--offline", "--filter-platform"])
        .arg(std::env::var("TARGET").unwrap())
        .current_dir(&here)
        .output()
        .expect("cargo metadata");
    assert!(out.status.success(), "cargo metadata: {}", String::from_utf8_lossy(&out.stderr));
    let meta: serde_json::Value = serde_json::from_slice(&out.stdout).expect("cargo metadata");
    let manifest = meta["packages"]
        .as_array()
        .and_then(|p| p.iter().find(|p| p["name"] == "steamworks-sys"))
        .and_then(|p| p["manifest_path"].as_str())
        .expect("steamworks-sys fehlt");
    let from = Path::new(manifest).with_file_name("lib/steam/redistributable_bin/win64/steam_api64.dll");
    let new = std::fs::read(&from).unwrap_or_else(|e| panic!("{}: {e}", from.display()));
    // Nur bei Änderung schreiben, sonst baut cargo jedes Mal neu
    if std::fs::read(&to).ok().as_ref() != Some(&new) {
        std::fs::write(&to, new).expect("steam_api64.dll schreiben");
    }
}
