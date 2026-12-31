//! Fetches event pictures and clips, so they can be shown inside the app.

use crate::events::{CloudEvent, EventApi};
use crate::live::lock;
use crate::platform::{self, Quiet};
use crate::wyze::FetchError;
use reqwest::StatusCode;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

const MAX_PICTURE: u64 = 20 << 20;
const MAX_CLIP: u64 = 500 << 20;

/// One clip at a time: opening the same event twice must not write one file
/// from two threads.
static PREPARING: Mutex<()> = Mutex::new(());

fn explain(error: FetchError) -> String {
    match error {
        FetchError::TokenExpired(_) => "Your session expired. Refresh and try again".to_string(),
        FetchError::Other(message) => message,
    }
}

enum Got {
    Bytes(Vec<u8>),
    /// The link has expired.
    Expired,
    /// Wyze lists the file, but never received it.
    Missing,
}

fn download(api: &EventApi, url: &str, limit: u64) -> Result<Got, String> {
    let response = api
        .client
        .get(url)
        .header("User-Agent", crate::wyze::USER_AGENT)
        .send()
        .map_err(|e| format!("Network error: {}", e.without_url()))?;
    match response.status() {
        status if status.is_success() => {
            let mut bytes = Vec::new();
            response.take(limit + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            if bytes.len() as u64 > limit {
                return Err("That file is too large".to_string());
            }
            Ok(Got::Bytes(bytes))
        }
        StatusCode::NOT_FOUND => Ok(Got::Missing),
        StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED | StatusCode::BAD_REQUEST => Ok(Got::Expired),
        status => Err(format!("The cloud answered with HTTP {}", status.as_u16())),
    }
}

/// The picture, or nothing when Wyze doesn't have one for this event.
pub fn picture(api: &EventApi, event: &CloudEvent) -> Result<Option<Vec<u8>>, String> {
    if event.thumbnail_url.is_empty() {
        return Ok(None);
    }
    let mut got = download(api, &event.thumbnail_url, MAX_PICTURE)?;
    if matches!(got, Got::Expired) {
        let fresh = api.refresh(event).map_err(explain)?;
        got = download(api, &fresh.thumbnail_url, MAX_PICTURE)?;
    }
    Ok(match got {
        Got::Bytes(bytes) if image::guess_format(&bytes).is_ok() => Some(bytes),
        _ => None,
    })
}

fn clips_dir() -> PathBuf {
    std::env::temp_dir().join(if crate::platform::TEST_COPY { "ryze-test-events" } else { "ryze-events" })
}

/// Clips are only kept while the app runs.
pub fn clear() {
    let _ = std::fs::remove_dir_all(clips_dir());
}

/// The event's clip as a file the interface can play.
pub fn clip(api: &EventApi, event: &CloudEvent) -> Result<PathBuf, String> {
    let _one = lock(&PREPARING);
    let dir = clips_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = format!("{:x}", Sha256::digest(event.id.as_bytes()));
    let path = dir.join(format!("{name}.mp4"));
    if path.exists() {
        return Ok(path);
    }
    let fresh = api.refresh(event).map_err(explain)?;
    if !fresh.has_video() {
        return Err("There is no video for this event".to_string());
    }
    let partial = dir.join(format!("{name}.part.mp4"));
    let source = dir.join(format!("{name}.source"));
    let Got::Bytes(bytes) = download(api, &fresh.video_url, MAX_CLIP)? else {
        return Err("This video is no longer available".to_string());
    };
    let result = std::fs::write(&source, bytes)
        .map_err(|e| e.to_string())
        .and_then(|()| convert(&source, &partial));
    let _ = std::fs::remove_file(&source);
    if let Err(err) = result {
        let _ = std::fs::remove_file(&partial);
        return Err(err);
    }
    std::fs::rename(&partial, &path).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Wyze clips carry G.711 sound, which web views can't play in an MP4. The
/// picture is copied as it is.
fn convert(input: &Path, output: &Path) -> Result<(), String> {
    let mut child = Command::new(crate::ffmpeg::path()?)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(input)
        .args(["-map", "0:v:0", "-map", "0:a:0?", "-c:v", "copy", "-c:a", "aac", "-b:a", "64k"])
        .args(["-movflags", "+faststart"])
        .arg(output)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .quiet()
        .spawn()
        .map_err(|e| format!("Could not start ffmpeg: {e}"))?;
    platform::adopt(&child);
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err("That video could not be read".to_string()) }
}
