use std::path::Path;

fn main() {
    pack_ffmpeg();
    tauri_build::build()
}

/// Packs the ffmpeg made by tools/build-ffmpeg.sh into the program. Without
/// it, the app looks for one on the computer.
fn pack_ffmpeg() {
    println!("cargo:rustc-check-cfg=cfg(packed_ffmpeg)");
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    let (system, processor) = (var("CARGO_CFG_TARGET_OS"), var("CARGO_CFG_TARGET_ARCH"));
    let name = if system == "windows" { "ffmpeg.exe" } else { "ffmpeg" };
    let folder = Path::new(&var("CARGO_MANIFEST_DIR")).join("vendor/ffmpeg");
    let path = folder.join(format!("{system}-{processor}")).join(name);
    println!("cargo:rerun-if-changed={}", path.display());
    if path.is_file() {
        println!("cargo:rustc-cfg=packed_ffmpeg");
        println!("cargo:rustc-env=RYZE_PACKED_FFMPEG={}", path.display());
    } else {
        println!("cargo:warning=no ffmpeg to pack at {}; see tools/build-ffmpeg.sh", path.display());
    }
}
