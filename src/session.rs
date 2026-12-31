//! Saved sign-in, and how a second copy of the app finds the first.

use crate::platform::{data_folder, secret, write_private};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

/// Only the running copy listens here.
const COPY_PORT: u16 = if crate::platform::TEST_COPY { 47811 } else { 47810 };

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct SavedSession {
    pub access_token: String,
    pub refresh_token: String,
    pub user_id: String,
    pub email: String,
}

fn session_path() -> PathBuf {
    data_folder().join("session.json")
}

pub fn load() -> Option<SavedSession> {
    forget_old_log();
    load_from(&session_path())
}

pub fn save(session: &SavedSession) -> Result<(), String> {
    save_to(&session_path(), session)
}

fn load_from(path: &Path) -> Option<SavedSession> {
    let bytes = std::fs::read(path).ok()?;
    let read = |text: &[u8]| serde_json::from_slice::<SavedSession>(text).ok();
    let session = match secret::unprotect(&bytes).and_then(|text| read(&text)) {
        Some(session) => session,
        None => {
            // Until 0.3.0 it was plain text. No longer than now.
            let session = read(&bytes)?;
            if let Err(err) = save_to(path, &session) {
                eprintln!("failed to encrypt the session: {err}");
            }
            session
        }
    };
    (!session.access_token.is_empty()).then_some(session)
}

fn save_to(path: &Path, session: &SavedSession) -> Result<(), String> {
    let text = serde_json::to_vec(session).map_err(|e| e.to_string())?;
    let sealed = secret::protect(&text).ok_or("This computer could not encrypt the sign-in")?;
    write_private(path, &sealed)
}

/// Until 0.3.0 every sign-in was written to this file, tokens included.
fn forget_old_log() {
    if let Some(folder) = std::env::current_exe().ok().as_deref().and_then(Path::parent) {
        let _ = std::fs::remove_file(folder.join("oauth_debug.log"));
    }
}

pub fn clear() {
    let _ = std::fs::remove_file(session_path());
}

/// What a second copy of the app sends to the first, and the reply it expects.
const SHOW: &str = "show";
const SHOWN: &[u8] = b"ryze";

/// Claims the port that marks the running copy of the app.
pub fn claim() -> Option<TcpListener> {
    TcpListener::bind(("127.0.0.1", COPY_PORT)).ok()
}

/// Asks a running copy to come to the front. False if none answered, for
/// example because some other program holds the port.
pub fn show_running_copy() -> bool {
    let Ok(mut stream) = TcpStream::connect(("127.0.0.1", COPY_PORT)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut reply = Vec::new();
    stream.write_all(SHOW.as_bytes()).is_ok()
        && stream.shutdown(Shutdown::Write).is_ok()
        && stream.read_to_end(&mut reply).is_ok()
        && reply == SHOWN
}

/// Set while the app makes way for a new version of itself.
static LEAVING: AtomicBool = AtomicBool::new(false);

/// From now on another copy may take over.
pub fn leave() {
    LEAVING.store(true, Ordering::SeqCst);
}

/// Calls `on_show` when another copy was started and this one should come to
/// the front.
pub fn listen(listener: TcpListener, on_show: impl Fn() + Send + 'static) {
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                continue;
            };
            if LEAVING.load(Ordering::SeqCst) {
                return;
            }
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut buf = String::new();
            let _ = stream.read_to_string(&mut buf);
            if buf.trim() == SHOW {
                let _ = stream.write_all(SHOWN);
                on_show();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_in_is_kept_encrypted_also_from_older_versions() {
        let folder = std::env::temp_dir().join(format!("ryze-session-{}", std::process::id()));
        let path = folder.join("session.json");
        let session = SavedSession {
            access_token: "secret-access".into(),
            refresh_token: "secret-refresh".into(),
            ..Default::default()
        };
        // As 0.3.0 wrote it.
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&path, serde_json::to_vec_pretty(&session).unwrap()).unwrap();
        for _ in 0..2 {
            let back = load_from(&path).unwrap();
            assert_eq!((back.access_token, back.refresh_token), (session.access_token.clone(), session.refresh_token.clone()));
            let bytes = std::fs::read(&path).unwrap();
            let readable = bytes.windows(6).any(|w| w == b"secret");
            assert_eq!(readable, !cfg!(windows), "after the first read");
        }
        std::fs::write(&path, b"garbage").unwrap();
        assert!(load_from(&path).is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
