//! What Windows, macOS and Linux each do in their own way. Both files offer
//! the same functions.

#[cfg(unix)]
#[path = "unix.rs"]
mod system;
#[cfg(windows)]
#[path = "windows.rs"]
mod system;

pub use system::*;

use std::path::{Path, PathBuf};
use std::process::Child;

/// Built with RYZE_TEST_COPY set, the app runs beside the installed one, with
/// a sign-in and settings of its own.
pub const TEST_COPY: bool = option_env!("RYZE_TEST_COPY").is_some();

/// Where the app keeps its settings and history.
pub fn data_folder() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join(if TEST_COPY { "Ryze Test" } else { "Ryze" })
}

/// Starts a helper that nobody waits for.
fn launch(mut command: std::process::Command) -> Result<(), String> {
    let child = command.quiet().spawn().map_err(|e| e.to_string())?;
    // Otherwise it stays in the process list after it has ended.
    std::thread::spawn(move || wait(child));
    Ok(())
}

fn wait(mut child: Child) {
    let _ = child.wait();
}

/// Writes a file that only this user may read, beside the target first, so a
/// crash never leaves half of it.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let partial = path.with_extension("tmp");
    let _ = std::fs::remove_file(&partial);
    create_private(&partial, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&partial, path).map_err(|e| e.to_string())
}

/// The first start under the name Ryze takes over what the app kept under its
/// old name. Must run before the web view opens, which keeps the saved views.
pub fn take_over_old_data(identifier: &str) {
    let new = data_folder();
    let moved = !new.exists() && dirs::config_dir().is_some_and(|d| std::fs::rename(d.join("WyzeViewer"), &new).is_ok());
    if let Some(local) = dirs::data_local_dir() {
        let (old, new) = (local.join("local.wyze-viewer"), local.join(identifier));
        move_web_data(&old, &new);
    }
    if moved {
        let path = new.join("settings.json");
        if let Some(fresh) = std::fs::read(&path).ok().and_then(|bytes| without_old_look(&bytes)) {
            let _ = std::fs::write(path, fresh);
        }
    }
}

/// WebView2 keeps the saved views in a folder of this name. The new folder may
/// be there already, with other things in it.
fn move_web_data(old: &Path, new: &Path) {
    const NAME: &str = "EBWebView";
    if old.join(NAME).is_dir() && !new.join(NAME).exists() && std::fs::create_dir_all(new).is_ok() {
        let _ = std::fs::rename(old.join(NAME), new.join(NAME));
        // Only if nothing is left in it.
        let _ = std::fs::remove_dir(old);
    }
}

/// Whoever never chose a theme gets the new one, with the accent that belongs to it.
fn without_old_look(settings: &[u8]) -> Option<Vec<u8>> {
    let mut settings: serde_json::Value = serde_json::from_slice(settings).ok()?;
    let look = settings.get_mut("appearance")?.as_object_mut()?;
    if look.get("theme")? != "dark" {
        return None;
    }
    look.remove("theme");
    look.remove("accent");
    serde_json::to_vec_pretty(&settings).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_old_default_theme_is_replaced() {
        let old = br#"{"appearance":{"theme":"dark","accent":"rose","reduce_motion":true},"video":{}}"#;
        let new: serde_json::Value = serde_json::from_slice(&without_old_look(old).unwrap()).unwrap();
        assert_eq!(new, serde_json::json!({ "appearance": { "reduce_motion": true }, "video": {} }));
        assert!(without_old_look(br#"{"appearance":{"theme":"paper","accent":"lamp"}}"#).is_none());
        assert!(without_old_look(b"damaged").is_none());
    }

    #[test]
    fn saved_views_move_once() {
        let root = std::env::temp_dir().join(format!("ryze-move-{}", std::process::id()));
        let (old, new) = (root.join("old"), root.join("new"));
        std::fs::create_dir_all(old.join("EBWebView/x")).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(new.join("ffmpeg"), b"x").unwrap();
        move_web_data(&old, &new);
        assert!(new.join("EBWebView/x").is_dir() && new.join("ffmpeg").is_file() && !old.exists());
        std::fs::create_dir_all(old.join("EBWebView/y")).unwrap();
        move_web_data(&old, &new);
        assert!(!new.join("EBWebView/y").exists() && old.join("EBWebView/y").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn private_files_are_replaced_whole() {
        let path = std::env::temp_dir().join(format!("ryze-private-{}.dat", std::process::id()));
        write_private(&path, b"one").unwrap();
        write_private(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::remove_file(path).unwrap();
    }
}
