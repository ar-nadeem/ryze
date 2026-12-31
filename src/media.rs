//! Everything that turns recordings into something the interface can show: the
//! `media` protocol, thumbnails, and the conversion from Matroska, which
//! WebView2 does not play, to MP4.

use crate::library::{Found, Kind, Library};
use crate::live::lock;
use crate::platform::{self, APP_ORIGIN, Quiet};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::UNIX_EPOCH;
use tauri::http::{Method, Request, Response, StatusCode, header};
use tauri::{Manager, Runtime, UriSchemeContext, UriSchemeResponder};

/// The most one reply to a range request holds. The player asks for more.
const CHUNK: u64 = 2 * 1024 * 1024;
/// The most a reply holds when the request names no range, as for pictures.
const WHOLE: u64 = 64 * 1024 * 1024;
/// A page of thumbnails should not take over the processor.
const THUMBS_AT_ONCE: usize = 3;

// ---- ffmpeg ----------------------------------------------------------------

/// Runs ffmpeg to its end. It is stopped if the app goes away.
fn ffmpeg<A: AsRef<OsStr>>(args: impl IntoIterator<Item = A>) -> Result<Output, String> {
    run(crate::ffmpeg::path()?, args)
}

fn run<A: AsRef<OsStr>>(ffmpeg: PathBuf, args: impl IntoIterator<Item = A>) -> Result<Output, String> {
    let child = Command::new(ffmpeg)
        .args(["-hide_banner", "-nostdin"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .in_background()
        .spawn()
        .map_err(|e| format!("Could not start ffmpeg: {e}"))?;
    platform::adopt(&child);
    child.wait_with_output().map_err(|e| e.to_string())
}

fn last_line(output: &Output) -> String {
    let text = String::from_utf8_lossy(&output.stderr);
    let line = text.lines().rev().find(|line| !line.trim().is_empty());
    line.unwrap_or("ffmpeg gave no reason").trim().to_string()
}

/// What a file holds. A value that ffmpeg does not report is `None`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Probe {
    pub seconds: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub video: Option<String>,
    pub audio: Option<String>,
}

/// Reads a video with `ffmpeg -i`. A damaged file gives an empty `Probe`; an
/// error means ffmpeg itself could not run.
pub fn probe(path: &Path) -> Result<Probe, String> {
    let output = ffmpeg([OsStr::new("-i"), path.as_os_str()])?;
    let mut probe = parse_probe(&String::from_utf8_lossy(&output.stderr));
    if probe.video.is_some() && probe.seconds.is_none() {
        // A recording that was cut off has no length in its header, so read it.
        let copy = ["-map", "0:v:0", "-c", "copy", "-f", "null", "-"].map(OsStr::new);
        let input = [OsStr::new("-i"), path.as_os_str()];
        let output = ffmpeg(input.into_iter().chain(copy))?;
        probe.seconds = String::from_utf8_lossy(&output.stderr)
            .rsplit("time=")
            .next()
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(parse_clock);
    }
    Ok(probe)
}

fn parse_probe(text: &str) -> Probe {
    let mut probe = Probe::default();
    // Only the input: the same words describe an output further down.
    for line in text.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("Duration: ") {
            probe.seconds = rest.split(',').next().and_then(parse_clock);
        } else if !line.starts_with("Stream #") {
            continue;
        } else if let Some((_, rest)) = line.split_once(": Video: ")
            && probe.video.is_none()
        {
            probe.video = codec_name(rest);
            let size = rest.split(", ").find_map(parse_size);
            probe.width = size.map(|(width, _)| width);
            probe.height = size.map(|(_, height)| height);
        } else if let Some((_, rest)) = line.split_once(": Audio: ")
            && probe.audio.is_none()
        {
            probe.audio = codec_name(rest);
        }
    }
    probe
}

fn codec_name(text: &str) -> Option<String> {
    let name = text.split([' ', ',']).next()?;
    (!name.is_empty()).then(|| name.to_string())
}

/// "1920x1080 [SAR 1:1 DAR 16:9]"
fn parse_size(text: &str) -> Option<(u32, u32)> {
    let (width, height) = text.split(' ').next()?.split_once('x')?;
    let size = (width.parse().ok()?, height.parse().ok()?);
    (size.0 > 0 && size.1 > 0).then_some(size)
}

/// "00:01:02.50", or nothing for "N/A".
fn parse_clock(text: &str) -> Option<f64> {
    let mut parts = text.trim().split(':');
    let hours: f64 = parts.next()?.parse().ok()?;
    let minutes: f64 = parts.next()?.parse().ok()?;
    let seconds: f64 = parts.next()?.parse().ok()?;
    let total = hours * 3600.0 + minutes * 60.0 + seconds;
    (parts.next().is_none() && total > 0.0).then_some(total)
}

// ---- MP4 -------------------------------------------------------------------

/// Copies the video into an MP4, whole or only from one second to another. The
/// sound is copied if it is AAC and converted if it is not, since MP4 can't
/// hold what most cameras send. Nothing is left at `out` when this fails.
pub fn to_mp4(input: &Path, out: &Path, part: Option<(f64, f64)>) -> Result<(), String> {
    let source = probe(input)?;
    let tag: &[&str] = match source.video.as_deref() {
        Some("h264") => &[],
        // The tag that players other than ffmpeg expect.
        Some("hevc") => &["-tag:v", "hvc1"],
        Some(other) => return Err(format!("MP4 can't hold {other} video")),
        None => return Err("There is no video in this file".to_string()),
    };
    let sound: &[&str] = match source.audio.as_deref() {
        Some("aac") => &["-c:a", "copy"],
        // Fill the gaps of a poor connection, or the sound would run ahead.
        Some(_) => &["-c:a", "aac", "-af", "aresample=async=1"],
        None => &[],
    };
    let mut command: Vec<&OsStr> = ["-loglevel", "error", "-y"].map(OsStr::new).to_vec();
    let cut = part.map(|(from, to)| (from.to_string(), (to - from).to_string()));
    if let Some((from, length)) = &cut {
        command.extend(["-ss", from, "-t", length].map(OsStr::new));
    }
    command.extend([OsStr::new("-i"), input.as_os_str()]);
    command.extend(["-map", "0:v:0", "-map", "0:a:0?", "-c:v", "copy"].map(OsStr::new));
    command.extend(tag.iter().chain(sound).map(OsStr::new));
    command.extend(["-movflags", "+faststart", "-f", "mp4"].map(OsStr::new));
    // The name of an unfinished file, so that nothing lists or plays it.
    let partial = out.with_extension("part");
    command.push(partial.as_os_str());

    let result = ffmpeg(command).and_then(|output| {
        if !output.status.success() {
            return Err(last_line(&output));
        }
        let made = probe(&partial)?;
        let length = made.seconds.filter(|_| made.video.is_some());
        let length = length.ok_or("ffmpeg wrote no video")?;
        if part.is_none()
            && let Some(expected) = source.seconds
            && length < expected * 0.95 - 1.0
        {
            return Err(format!("Only {length} of {expected} seconds were converted"));
        }
        std::fs::rename(&partial, out).map_err(|e| e.to_string())
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    result
}

/// Turns a finished .mkv recording into an .mp4 next to it, without encoding
/// the video again, and returns the new path. The .mkv is removed only once the
/// .mp4 has been checked; on an error it is still there and still complete.
pub fn finalize(path: &Path) -> Result<PathBuf, String> {
    if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("mkv")) {
        return Ok(path.to_path_buf());
    }
    let out = unused_path(&path.with_extension("mp4"));
    to_mp4(path, &out, None)?;
    // If this fails there are two copies, which is better than none.
    let _ = std::fs::remove_file(path);
    Ok(out)
}

/// `path`, or the same name with -2, -3 and so on if it is taken.
pub fn unused_path(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    let numbered = (2..).map(|n| path.with_file_name(format!("{stem}-{n}.{extension}")));
    std::iter::once(path.to_path_buf())
        .chain(numbered)
        .find(|candidate| !candidate.exists())
        .expect("there is always a free number")
}

// ---- Cache -----------------------------------------------------------------

/// Thumbnails, and playable copies of older .mkv files, in the temp folder.
pub struct Cache {
    dir: PathBuf,
    /// One lock per file being made, so that two requests don't both make it.
    making: Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>,
    thumbs: Mutex<usize>,
    thumb_done: Condvar,
}

impl Cache {
    /// Starts with the thumbnails of earlier runs, but not with the videos,
    /// which are as large as the recordings.
    pub fn new(dir: PathBuf) -> Self {
        let _ = std::fs::remove_dir_all(dir.join("videos"));
        Self {
            dir,
            making: Mutex::default(),
            thumbs: Mutex::new(0),
            thumb_done: Condvar::new(),
        }
    }

    pub fn in_temp() -> Self {
        Self::new(std::env::temp_dir().join(if crate::platform::TEST_COPY { "ryze-test-media" } else { "ryze-media" }))
    }

    /// The size and time are part of the name, so a changed file is redone.
    fn path(&self, folder: &str, file: &Found, extension: &str) -> PathBuf {
        let key = format!("{}|{}|{}", file.path.display(), file.bytes, file.modified);
        let name = hex(&Sha256::digest(key)[..16]);
        self.dir.join(folder).join(format!("{name}.{extension}"))
    }

    fn get_or_make(
        &self,
        path: PathBuf,
        make: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<PathBuf, String> {
        let making = lock(&self.making).entry(path.clone()).or_default().clone();
        let _making = lock(&making);
        if !path.is_file() {
            let folder = path.parent().ok_or("The cache folder is unavailable")?;
            std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
            make(&path)?;
        }
        Ok(path)
    }

    /// A JPEG at most 480 px wide.
    pub fn thumb(&self, file: &Found) -> Result<PathBuf, String> {
        self.get_or_make(self.path("thumbs", file, "jpg"), |out| {
            let mut running = lock(&self.thumbs);
            while *running >= THUMBS_AT_ONCE {
                let woken = self.thumb_done.wait(running);
                running = woken.unwrap_or_else(PoisonError::into_inner);
            }
            *running += 1;
            drop(running);
            let result = make_thumb(file, out);
            *lock(&self.thumbs) -= 1;
            self.thumb_done.notify_one();
            result
        })
    }

    /// The file to play: itself, or an MP4 copy if it is a .mkv.
    pub fn playable(&self, file: &Found) -> PathBuf {
        if file.kind != Kind::Video || !has_extension(&file.path, "mkv") {
            return file.path.clone();
        }
        let copy = self.path("videos", file, "mp4");
        // The player may still manage the original if it can't be converted.
        self.get_or_make(copy, |out| to_mp4(&file.path, out, None))
            .unwrap_or_else(|_| file.path.clone())
    }
}

fn make_thumb(file: &Found, out: &Path) -> Result<(), String> {
    // The first second is often grey while the camera waits for a key frame.
    let starts: &[&str] = if file.kind == Kind::Video { &["1", "0"] } else { &["0"] };
    let mut problem = String::new();
    for start in starts {
        let mut command = ["-loglevel", "error"].map(OsStr::new).to_vec();
        if file.kind == Kind::Video {
            command.extend(["-ss", start].map(OsStr::new));
        }
        command.extend([OsStr::new("-i"), file.path.as_os_str()]);
        command.extend(["-map", "0:v:0", "-frames:v", "1"].map(OsStr::new));
        command.extend(["-vf", "scale=w='min(480,iw)':h=-2", "-c:v", "mjpeg"].map(OsStr::new));
        command.extend(["-pix_fmt", "yuvj420p", "-q:v", "4", "-f", "mjpeg"].map(OsStr::new));
        command.push(OsStr::new("pipe:1"));
        let output = ffmpeg(command)?;
        if output.stdout.starts_with(&[0xFF, 0xD8]) {
            let partial = out.with_extension("part");
            return std::fs::write(&partial, &output.stdout)
                .and_then(|()| std::fs::rename(&partial, out))
                .map_err(|e| e.to_string());
        }
        problem = last_line(&output);
    }
    Err(problem)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(extension))
}

// ---- Protocol --------------------------------------------------------------

#[derive(Debug, PartialEq)]
enum Wanted {
    Whole,
    /// First and last byte, both included.
    Bytes(u64, u64),
    Impossible,
}

/// Reads a Range header (RFC 9110). One that is malformed, or that asks for
/// several parts at once, counts as no range at all, which the RFC allows.
fn parse_range(value: Option<&str>, size: u64) -> Wanted {
    let Some(spec) = value.and_then(|v| v.trim().split_once('=')) else {
        return Wanted::Whole;
    };
    let number = |text: &str| -> Option<u64> {
        let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        // Too large for a u64 is past the end of any file.
        digits.then(|| text.parse().unwrap_or(u64::MAX))
    };
    let Some((first, last)) = spec.1.trim().split_once('-') else {
        return Wanted::Whole;
    };
    if !spec.0.trim().eq_ignore_ascii_case("bytes") {
        return Wanted::Whole;
    }
    let (first, last) = match (number(first), number(last)) {
        // The last n bytes.
        (None, Some(length)) if first.is_empty() => {
            if length == 0 {
                return Wanted::Impossible;
            }
            (size.saturating_sub(length), u64::MAX)
        }
        (Some(first), None) if last.is_empty() => (first, u64::MAX),
        (Some(first), Some(last)) if first <= last => (first, last),
        _ => return Wanted::Whole,
    };
    if first >= size {
        return Wanted::Impossible;
    }
    Wanted::Bytes(first, last.min(size - 1))
}

type Reply = Response<Vec<u8>>;

fn plain(status: StatusCode, text: &str) -> Reply {
    let mut reply = Response::new(text.as_bytes().to_vec());
    *reply.status_mut() = status;
    let headers = reply.headers_mut();
    headers.insert(header::CONTENT_TYPE, header::HeaderValue::from_static("text/plain"));
    headers.insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    reply
}

/// Answers `/file/<id>` and `/thumb/<id>`.
pub fn respond<B>(library: &Library, cache: &Cache, request: &Request<B>) -> Reply {
    let origin = request.headers().get(header::ORIGIN);
    if origin.is_some_and(|origin| origin != APP_ORIGIN) {
        return plain(StatusCode::FORBIDDEN, "Not allowed");
    }
    let mut reply = answer(library, cache, request);
    let headers = reply.headers_mut();
    let fixed = [
        (header::VARY, "Origin"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    for (name, value) in fixed {
        headers.insert(name, header::HeaderValue::from_static(value));
    }
    if origin.is_some() {
        let allowed = [
            (header::ACCESS_CONTROL_ALLOW_ORIGIN, APP_ORIGIN),
            (
                header::ACCESS_CONTROL_EXPOSE_HEADERS,
                "Accept-Ranges, Content-Length, Content-Range",
            ),
        ];
        for (name, value) in allowed {
            headers.insert(name, header::HeaderValue::from_static(value));
        }
    }
    reply
}

fn answer<B>(library: &Library, cache: &Cache, request: &Request<B>) -> Reply {
    if request.method() != Method::GET && request.method() != Method::HEAD {
        let mut reply = plain(StatusCode::METHOD_NOT_ALLOWED, "Use GET or HEAD");
        let allow = header::HeaderValue::from_static("GET, HEAD");
        reply.headers_mut().insert(header::ALLOW, allow);
        return reply;
    }
    let missing = || plain(StatusCode::NOT_FOUND, "That file is no longer there");
    let path = request.uri().path();
    let (path, caching) = if let Some(id) = path.strip_prefix("/file/") {
        match library.find(id) {
            Some(file) => (cache.playable(&file), "no-cache"),
            None => return missing(),
        }
    } else if let Some(id) = path.strip_prefix("/thumb/") {
        match library.find(id).map(|file| cache.thumb(&file)) {
            Some(Ok(thumb)) => (thumb, "private, max-age=3600"),
            Some(Err(problem)) => return plain(StatusCode::INTERNAL_SERVER_ERROR, &problem),
            None => return missing(),
        }
    } else {
        return missing();
    };
    send_file(&path, caching, request).unwrap_or_else(|_| missing())
}

fn send_file<B>(path: &Path, caching: &str, request: &Request<B>) -> std::io::Result<Reply> {
    let mut file = File::open(path)?;
    let about = file.metadata()?;
    let size = about.len();
    let modified = about.modified()?.duration_since(UNIX_EPOCH).unwrap_or_default();
    let tag = format!("\"{size:x}-{:x}\"", modified.as_millis());
    let text = |name| request.headers().get(name).and_then(|v| v.to_str().ok());

    // HEAD has no ranges, and a range of an older version is of no use.
    let current = text(header::IF_RANGE).is_none_or(|t| t == tag);
    let head = request.method() == Method::HEAD;
    let range = text(header::RANGE).filter(|_| current && !head);
    let reply = Response::builder()
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, content_type(path))
        .header(header::CACHE_CONTROL, caching)
        .header(header::ETAG, tag);
    let (reply, first, length) = match parse_range(range, size) {
        Wanted::Impossible => {
            let mut reply = plain(StatusCode::RANGE_NOT_SATISFIABLE, "Past the end of the file");
            if let Ok(value) = format!("bytes */{size}").parse() {
                reply.headers_mut().insert(header::CONTENT_RANGE, value);
            }
            return Ok(reply);
        }
        Wanted::Whole if head => (reply.header(header::CONTENT_LENGTH, size), 0, 0),
        Wanted::Whole if size > WHOLE => {
            return Ok(plain(StatusCode::PAYLOAD_TOO_LARGE, "Ask for a range of this file"));
        }
        Wanted::Whole => (reply.header(header::CONTENT_LENGTH, size), 0, size),
        Wanted::Bytes(first, last) => {
            // A shorter part than asked for is allowed; the player goes on
            // from where it ends.
            let length = (last - first + 1).min(CHUNK);
            let part = format!("bytes {first}-{}/{size}", first + length - 1);
            let reply = reply
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_RANGE, part)
                .header(header::CONTENT_LENGTH, length);
            (reply, first, length)
        }
    };
    let mut body = vec![0; length as usize];
    file.seek(SeekFrom::Start(first))?;
    file.read_exact(&mut body)?;
    reply.body(body).map_err(std::io::Error::other)
}

fn content_type(path: &Path) -> &'static str {
    let extension = path.extension().unwrap_or_default().to_ascii_lowercase();
    match extension.to_str() {
        Some("mp4") => "video/mp4",
        Some("mkv") => "video/x-matroska",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        _ => "application/octet-stream",
    }
}

/// The handler for `register_asynchronous_uri_scheme_protocol("media", ...)`.
pub fn protocol<R: Runtime>(
    context: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let app = context.app_handle().clone();
    // Making a thumbnail or a playable copy takes a while.
    tauri::async_runtime::spawn_blocking(move || {
        let reply = respond(&app.state::<Library>(), &app.state::<Cache>(), &request);
        responder.respond(reply);
    });
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::sync::OnceLock;

    /// A folder of its own for one test, removed at the end.
    pub struct TempFolder(pub PathBuf);

    impl TempFolder {
        pub fn new() -> Self {
            let name = format!("ryze-test it's 100% {}", uuid::Uuid::new_v4());
            let dir = std::env::temp_dir().join(name);
            std::fs::create_dir_all(dir.join("videos")).unwrap();
            std::fs::create_dir_all(dir.join("screenshots")).unwrap();
            Self(dir)
        }

        pub fn write(&self, name: &str, data: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, data).unwrap();
            path
        }
    }

    impl Drop for TempFolder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const NEEDS: &str = "these tests need a complete ffmpeg, on the path or as RYZE_TEST_FFMPEG";

    fn complete<A: AsRef<OsStr>>(args: impl IntoIterator<Item = A>) -> Result<Output, String> {
        run(crate::ffmpeg::complete().expect(NEEDS), args)
    }

    /// Writes 12 seconds of 320x180 video at 10 fps, a key frame every 2 s.
    pub fn make_clip(path: &Path, video: &str, audio: &str) {
        let output = complete(
            ["-loglevel", "error", "-y", "-f", "lavfi"]
                .into_iter()
                .chain(["-i", "testsrc2=s=320x180:r=10:d=12", "-f", "lavfi"])
                .chain(["-i", "sine=d=12:r=8000", "-c:v", video, "-g", "20"])
                .chain(["-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a", audio])
                .map(OsStr::new)
                .chain([path.as_os_str()]),
        )
        .unwrap();
        assert!(output.status.success(), "{}", last_line(&output));
    }

    /// The same clip for every test that only needs one: H.264 with G.711.
    pub fn sample_mkv() -> &'static [u8] {
        static CLIP: OnceLock<Vec<u8>> = OnceLock::new();
        CLIP.get_or_init(|| {
            let folder = TempFolder::new();
            let path = folder.0.join("clip.mkv");
            make_clip(&path, "libx264", "pcm_alaw");
            std::fs::read(path).unwrap()
        })
    }

    /// Decodes a video and counts its pictures.
    pub fn count_frames(path: &Path) -> usize {
        let input = [OsStr::new("-i"), path.as_os_str()];
        let rest = ["-map", "0:v", "-f", "framemd5", "-"].map(OsStr::new);
        let output = complete(input.into_iter().chain(rest)).unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        text.lines().filter(|line| line.starts_with('0')).count()
    }

    #[test]
    fn reads_what_ffmpeg_reports() {
        let text = "\
Input #0, matroska,webm, from 'a.mkv':
  Duration: 01:02:03.50, start: 0.000000, bitrate: 900 kb/s
  Stream #0:0(eng): Video: hevc (Main) (hev1 / 0x31766568), yuv420p(tv, bt709), 2560x1440 [SAR 1:1 DAR 16:9], 20 fps
  Stream #0:1: Audio: pcm_alaw, 8000 Hz, mono, s16, 64 kb/s
At least one output file must be specified";
        let probe = parse_probe(text);
        assert_eq!(probe.seconds, Some(3723.5));
        assert_eq!((probe.width, probe.height), (Some(2560), Some(1440)));
        assert_eq!(probe.video.as_deref(), Some("hevc"));
        assert_eq!(probe.audio.as_deref(), Some("pcm_alaw"));
        assert_eq!(parse_probe("  Duration: N/A, start: 0").seconds, None);
        assert_eq!(parse_probe("No such file"), Probe::default());
    }

    #[test]
    fn reads_ranges() {
        use Wanted::*;
        for (value, wanted) in [
            ("bytes=0-", Bytes(0, 99)),
            ("bytes=10-19", Bytes(10, 19)),
            ("bytes=99-", Bytes(99, 99)),
            ("bytes=50-5000", Bytes(50, 99)),
            ("bytes=-10", Bytes(90, 99)),
            ("bytes=-5000", Bytes(0, 99)),
            ("Bytes = 1-2", Bytes(1, 2)),
            ("bytes=0-99999999999999999999999", Bytes(0, 99)),
            ("bytes=100-", Impossible),
            ("bytes=99999999999999999999999-", Impossible),
            ("bytes=-0", Impossible),
            ("bytes=20-10", Whole),
            ("bytes=0-1,5-6", Whole),
            ("bytes=-", Whole),
            ("bytes=+1-2", Whole),
            ("bytes=a-b", Whole),
            ("bytes=--5", Whole),
            ("pages=1-2", Whole),
            ("bytes", Whole),
            ("", Whole),
        ] {
            assert_eq!(parse_range(Some(value), 100), wanted, "{value}");
        }
        assert_eq!(parse_range(None, 100), Whole);
        assert_eq!(parse_range(Some("bytes=0-"), 0), Impossible);
        assert_eq!(parse_range(Some("bytes=-5"), 0), Impossible);
    }

    struct Server {
        folder: TempFolder,
        library: Library,
        cache: Cache,
    }

    impl Server {
        fn new() -> Self {
            let folder = TempFolder::new();
            let library = Library::new(folder.0.clone());
            let cache = Cache::new(folder.0.join("cache"));
            Self {
                folder,
                library,
                cache,
            }
        }

        fn id(&self, name: &str) -> String {
            let items = self.library.list(None);
            items.into_iter().find(|item| item.name == name).unwrap().id
        }

        fn ask(&self, method: Method, path: &str, headers: &[(&str, &str)]) -> Reply {
            let uri = format!("media://localhost{path}");
            let mut request = Request::builder().method(method).uri(uri);
            for (name, value) in headers {
                request = request.header(*name, *value);
            }
            respond(&self.library, &self.cache, &request.body(()).unwrap())
        }
    }

    fn text(reply: &Reply, name: header::HeaderName) -> &str {
        reply.headers().get(name).map_or("", |v| v.to_str().unwrap())
    }

    #[test]
    fn serves_files_in_parts() {
        let server = Server::new();
        let data: Vec<u8> = (0..CHUNK as usize + 1000).map(|i| (i % 251) as u8).collect();
        server.folder.write("videos/Porch_20260102_030405.mp4", &data);
        let url = format!("/file/{}", server.id("Porch_20260102_030405.mp4"));
        let size = data.len();

        let whole = server.ask(Method::GET, &url, &[]);
        assert_eq!(whole.status(), 200);
        assert_eq!(whole.body(), &data);
        assert_eq!(text(&whole, header::CONTENT_TYPE), "video/mp4");
        assert_eq!(text(&whole, header::ACCEPT_RANGES), "bytes");
        assert_eq!(text(&whole, header::ACCESS_CONTROL_ALLOW_ORIGIN), "");

        // Following the ranges, as a player does, gives the whole file.
        let mut joined = Vec::new();
        while joined.len() < size {
            let range = format!("bytes={}-", joined.len());
            let part = server.ask(Method::GET, &url, &[("range", &range)]);
            assert_eq!(part.status(), 206);
            assert!(part.body().len() as u64 <= CHUNK);
            let end = joined.len() + part.body().len() - 1;
            let expected = format!("bytes {}-{end}/{size}", joined.len());
            assert_eq!(text(&part, header::CONTENT_RANGE), expected);
            assert_eq!(text(&part, header::CONTENT_LENGTH), part.body().len().to_string());
            joined.extend_from_slice(part.body());
        }
        assert!(joined == data);

        let past = server.ask(Method::GET, &url, &[("range", "bytes=99999999-")]);
        assert_eq!(past.status(), 416);
        assert_eq!(text(&past, header::CONTENT_RANGE), format!("bytes */{size}"));

        let head = server.ask(Method::HEAD, &url, &[("range", "bytes=0-9")]);
        assert_eq!((head.status().as_u16(), head.body().len()), (200, 0));
        assert_eq!(text(&head, header::CONTENT_LENGTH), size.to_string());

        let tag = text(&whole, header::ETAG);
        for (tag, status) in [(tag, 206), ("\"old\"", 200)] {
            let headers = [("range", "bytes=0-9"), ("if-range", tag)];
            assert_eq!(server.ask(Method::GET, &url, &headers).status(), status);
        }
        assert_eq!(server.ask(Method::POST, &url, &[]).status(), 405);
    }

    #[test]
    fn answers_only_the_app() {
        let server = Server::new();
        server.folder.write("screenshots/ABC_20260102_030405.png", b"png");
        let url = format!("/file/{}", server.id("ABC_20260102_030405.png"));
        let own = server.ask(Method::GET, &url, &[("origin", APP_ORIGIN)]);
        assert_eq!(own.status(), 200);
        assert_eq!(text(&own, header::ACCESS_CONTROL_ALLOW_ORIGIN), APP_ORIGIN);
        for other in ["https://example.com", "null", "http://media.localhost"] {
            let reply = server.ask(Method::GET, &url, &[("origin", other)]);
            assert_eq!(reply.status(), 403);
            assert_eq!(text(&reply, header::ACCESS_CONTROL_ALLOW_ORIGIN), "");
        }
    }

    #[test]
    fn never_leaves_the_recordings_folder() {
        let server = Server::new();
        server.folder.write("secret.mp4", b"secret");
        server.folder.write("videos/notes.txt", b"secret");
        for path in [
            "/file/",
            "/file/secret.mp4",
            "/file/../secret.mp4",
            "/file/..%2Fsecret.mp4",
            "/file/..%5Csecret.mp4",
            "/file/C:%5CWindows%5Cwin.ini",
            "/file/C:/Windows/win.ini",
            "/file//etc/hosts",
            "/thumb/%5C%5Cserver%5Cshare",
            "/library.json",
            "/",
        ] {
            assert_eq!(server.ask(Method::GET, path, &[]).status(), 404, "{path}");
        }
    }

    #[test]
    fn plays_and_pictures_an_older_mkv() {
        let server = Server::new();
        let name = "Porch_20260102_030405.mkv";
        let original = server.folder.write(&format!("videos/{name}"), sample_mkv());
        let id = server.id(name);

        let video = server.ask(Method::GET, &format!("/file/{id}"), &[("range", "bytes=0-")]);
        assert_eq!(video.status(), 206);
        assert_eq!(text(&video, header::CONTENT_TYPE), "video/mp4");
        assert_eq!(&video.body()[4..8], b"ftyp");
        // The original stays as it is, and the copy is used again.
        assert_eq!(std::fs::read(&original).unwrap(), sample_mkv());
        let file = server.library.find(&id).unwrap();
        let copy = server.cache.playable(&file);
        let made = std::fs::metadata(&copy).unwrap().modified().unwrap();
        assert_eq!(server.cache.playable(&file), copy);
        assert_eq!(std::fs::metadata(&copy).unwrap().modified().unwrap(), made);

        let thumb = server.ask(Method::GET, &format!("/thumb/{id}"), &[]);
        assert_eq!(text(&thumb, header::CONTENT_TYPE), "image/jpeg");
        // Small pictures are not blown up.
        let picture = image::load_from_memory(thumb.body()).unwrap();
        assert_eq!((picture.width(), picture.height()), (320, 180));
    }

    #[test]
    fn makes_small_pictures_side_by_side() {
        let server = Server::new();
        for n in 0..8 {
            let name = format!("screenshots/ABC_20260102_03040{n}.png");
            let picture = image::RgbImage::from_pixel(1920, 1080, image::Rgb([n * 20, 90, 200]));
            picture.save(server.folder.0.join(name)).unwrap();
        }
        let broken = "ABC_20260102_040000.png";
        server.folder.write(&format!("screenshots/{broken}"), b"broken");
        std::thread::scope(|scope| {
            for item in server.library.list(None) {
                let server = &server;
                scope.spawn(move || {
                    let reply = server.ask(Method::GET, &format!("/thumb/{}", item.id), &[]);
                    if item.name == broken {
                        assert_eq!(reply.status(), 500);
                        return;
                    }
                    let picture = image::load_from_memory(reply.body()).unwrap();
                    assert_eq!((picture.width(), picture.height()), (480, 270));
                });
            }
        });
    }

    #[test]
    fn finalize_makes_a_playable_mp4() {
        let folder = TempFolder::new();
        for (video, audio, codec) in [
            ("libx264", "pcm_mulaw", "h264"),
            ("libx264", "aac", "h264"),
            ("libx265", "pcm_s16le", "hevc"),
        ] {
            let path = folder.0.join(format!("videos/{codec}-{audio}.mkv"));
            make_clip(&path, video, audio);
            let done = finalize(&path).unwrap();
            assert_eq!(done, path.with_extension("mp4"));
            assert!(!path.exists());
            let made = probe(&done).unwrap();
            assert_eq!(made.video.as_deref(), Some(codec));
            assert_eq!(made.audio.as_deref(), Some("aac"));
            assert!((made.seconds.unwrap() - 12.0).abs() < 0.3);
            assert_eq!(count_frames(&done), 120);
            // The index comes first, so playback can start at once.
            let data = std::fs::read(&done).unwrap();
            let at = |name: &[u8]| data.windows(4).position(|w| w == name).unwrap();
            assert!(at(b"moov") < at(b"mdat"));
        }
    }

    #[test]
    fn finalize_never_loses_a_recording() {
        let folder = TempFolder::new();
        // A name that is taken stays taken.
        let taken = folder.write("videos/a.mp4", b"other");
        let path = folder.write("videos/a.mkv", sample_mkv());
        assert_eq!(finalize(&path).unwrap(), folder.0.join("videos/a-2.mp4"));
        assert_eq!(std::fs::read(&taken).unwrap(), b"other");

        // MP4 can't be made from these, so they are left alone.
        let broken = folder.write("videos/broken.mkv", b"not a video");
        assert!(finalize(&broken).is_err());
        let strange = folder.0.join("videos/strange.mkv");
        let output = complete(
            ["-f", "lavfi", "-i", "testsrc2=s=64x64:d=1", "-c:v", "ffv1"]
                .map(OsStr::new)
                .into_iter()
                .chain([strange.as_os_str()]),
        );
        assert!(output.unwrap().status.success());
        assert!(finalize(&strange).unwrap_err().contains("ffv1"));
        assert!(broken.exists() && strange.exists());

        // Half of a file that says it is longer is not a complete copy.
        let data = sample_mkv();
        let half = folder.write("videos/half.mkv", &data[..data.len() / 2]);
        assert!(finalize(&half).unwrap_err().contains("of 12 seconds"));
        assert!(half.exists());

        let left: Vec<_> = std::fs::read_dir(folder.0.join("videos"))
            .unwrap()
            .flatten()
            .filter(|entry| has_extension(&entry.path(), "part"))
            .collect();
        assert!(left.is_empty(), "unfinished files are left behind");
        assert_eq!(finalize(&taken).unwrap(), taken);
    }

    /// A recorder that is ended by force never writes how long the file is.
    #[test]
    fn finalize_saves_a_recording_that_was_cut_off() {
        let folder = TempFolder::new();
        let path = folder.0.join("videos/cut.mkv");
        let mut recorder = Command::new(crate::ffmpeg::complete().expect(NEEDS))
            .args(["-loglevel", "error", "-readrate", "4", "-f", "lavfi"])
            .args(["-i", "testsrc2=s=320x180:r=10", "-c:v", "libx264", "-g", "20"])
            .args(["-preset", "ultrafast", "-tune", "zerolatency", "-f", "matroska"])
            .arg(&path)
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        // Until several seconds are on the disk, however busy the computer is.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while std::fs::metadata(&path).map_or(0, |m| m.len()) < 400_000 {
            assert!(std::time::Instant::now() < deadline, "nothing was recorded");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        recorder.kill().unwrap();
        recorder.wait().unwrap();

        let seconds = probe(&path).unwrap().seconds.unwrap();
        assert!(seconds > 1.0, "{seconds} seconds");
        let done = finalize(&path).unwrap();
        assert!(!path.exists());
        assert!(count_frames(&done) as f64 > seconds * 9.0);
    }
}
