//! The ffmpeg that is packed into the program. A program inside a program
//! can't be started, so it is unpacked once, into the app's own folder.

use crate::live::lock;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[cfg(packed_ffmpeg)]
const PACKED: Option<&[u8]> = Some(include_bytes!(env!("RYZE_PACKED_FFMPEG")));
#[cfg(not(packed_ffmpeg))]
const PACKED: Option<&[u8]> = None;

/// Where ffmpeg can be started. Unpacks it if it isn't there.
pub fn path() -> Result<PathBuf, String> {
    static READY: Mutex<Option<PathBuf>> = Mutex::new(None);
    let mut ready = lock(&READY);
    if let Some(path) = ready.as_ref().filter(|path| path.is_file()) {
        return Ok(path.clone());
    }
    let path = match PACKED {
        Some(bytes) => {
            let folder = dirs::data_local_dir().ok_or("There is no folder for the video helper")?;
            // The installed app may be running its own, which can't be replaced then.
            let own = if crate::platform::TEST_COPY { "io.github.ar-nadeem.ryze-test" } else { crate::IDENTIFIER };
            unpack(bytes, &folder.join(own))
                .map_err(|e| format!("The video helper could not be unpacked: {e}"))?
        }
        None => installed().ok_or("ffmpeg was not found")?,
    };
    Ok(ready.insert(path).clone())
}

fn file_name() -> String {
    format!("ffmpeg{}", std::env::consts::EXE_SUFFIX)
}

/// One beside the app or on the search path.
fn installed() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let folders = std::env::var_os("PATH").unwrap_or_default();
    let mut all = std::iter::once(beside).chain(std::env::split_paths(&folders));
    all.find_map(|folder| Some(folder.join(file_name())).filter(|path| path.is_file()))
}

fn unpack(bytes: &[u8], folder: &Path) -> std::io::Result<PathBuf> {
    let path = folder.join(file_name());
    // Compared in full: it is about to be run.
    if std::fs::read(&path).is_ok_and(|there| there == bytes) {
        return Ok(path);
    }
    std::fs::create_dir_all(folder)?;
    let fresh = folder.join(format!("{}.{}.new", file_name(), std::process::id()));
    std::fs::write(&fresh, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fresh, std::fs::Permissions::from_mode(0o755))?;
    }
    let moved = std::fs::rename(&fresh, &path);
    if moved.is_err() {
        let _ = std::fs::remove_file(&fresh);
    }
    moved.map(|()| path)
}

/// A complete ffmpeg, which makes the videos that tests work on.
#[cfg(test)]
pub fn complete() -> Option<PathBuf> {
    std::env::var_os("RYZE_TEST_FFMPEG").map(PathBuf::from).or_else(installed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacks_once_and_repairs() {
        let folder = std::env::temp_dir().join(format!("ryze-unpack-{}", std::process::id()));
        let path = unpack(b"one", &folder).unwrap();
        let first = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(unpack(b"one", &folder).unwrap(), path);
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), first);
        std::fs::write(&path, b"damaged").unwrap();
        unpack(b"one", &folder).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"one");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
