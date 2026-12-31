//! Live video: which cameras to connect to, and everything that is made of
//! their frames.

use crate::station::{self, Dial, Station, StreamHealth, dial_camera};
use crate::wyze::Camera;
use crate::platform::{self, Quiet};
use crate::{offline, settings};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use wyze_p2p::transport::{Error, Target};
use wyze_p2p::wyze::{self, Kind, Muxer, Recorder, Segment};
use crate::sdcard::Playing;

pub use crate::station::lock;

#[derive(Clone)]
pub struct Frame {
    pub id: u64,
    pub at: Instant,
    pub jpeg: Arc<Vec<u8>>,
}

/// Splits a run of JPEG files. Inside a JPEG every 0xFF data byte is escaped,
/// so the end marker FF D9 only appears at the end of an image.
#[derive(Default)]
struct JpegSplitter {
    buf: Vec<u8>,
    scanned: usize,
}

impl JpegSplitter {
    fn push(&mut self, data: &[u8], mut emit: impl FnMut(Vec<u8>)) {
        self.buf.extend_from_slice(data);
        while let Some(pos) = self.buf[self.scanned..]
            .windows(2)
            .position(|w| w == [0xFF, 0xD9])
        {
            let rest = self.buf.split_off(self.scanned + pos + 2);
            let jpeg = std::mem::replace(&mut self.buf, rest);
            self.scanned = 0;
            if jpeg.starts_with(&[0xFF, 0xD8]) {
                emit(jpeg);
            }
        }
        self.scanned = self.buf.len().saturating_sub(1);
    }
}

/// A JPEG picture for the interface, at most this fast and this wide.
struct Size {
    fps: u32,
    width: u32,
    quality: &'static str,
}

/// Turns one camera's video into JPEG pictures with ffmpeg. Only runs while
/// somebody asks for them.
struct Pictures {
    stop: AtomicBool,
    asked: Mutex<Instant>,
    frames: watch::Sender<Option<Frame>>,
}

/// How long the pictures go on after the last request.
const UNWATCHED: Duration = Duration::from_secs(8);

impl Pictures {
    fn start(ffmpeg: PathBuf, station: Arc<Station>, size: Size) -> Arc<Self> {
        let pictures = Arc::new(Self {
            stop: AtomicBool::new(false),
            asked: Mutex::new(Instant::now()),
            frames: watch::Sender::new(None),
        });
        let worker = pictures.clone();
        thread::spawn(move || {
            while !worker.done() {
                if let Err(err) = worker.run(&ffmpeg, &station, &size) {
                    eprintln!("decoding video: {err}");
                }
                // Also keeps a broken stream from starting ffmpeg nonstop.
                thread::sleep(Duration::from_millis(500));
            }
            worker.stop.store(true, Ordering::SeqCst);
        });
        pictures
    }

    fn done(&self) -> bool {
        self.stop.load(Ordering::SeqCst) || lock(&self.asked).elapsed() > UNWATCHED
    }

    fn run(&self, ffmpeg: &Path, station: &Station, size: &Size) -> Result<(), String> {
        let frames = station.tap();
        // Skips pictures instead of using the fps filter, which would repeat
        // the last one hundreds of times after a gap.
        let gap = 0.95 / f64::from(size.fps);
        let filter = format!(
            "select='isnan(prev_selected_t)+gte(t-prev_selected_t,{gap:.3})',scale=w='min({},iw)':h=-2",
            size.width
        );
        let mut child = Command::new(ffmpeg)
            .args(["-hide_banner", "-loglevel", "error"])
            .args(["-flags", "low_delay", "-threads", "1"])
            .args(["-probesize", "32", "-analyzeduration", "0", "-f", "mp4", "-i", "pipe:0"])
            .args(["-vf", &filter, "-fps_mode", "passthrough", "-an"])
            .args(["-c:v", "mjpeg", "-pix_fmt", "yuvj420p", "-q:v", size.quality])
            .args(["-flush_packets", "1", "-f", "image2pipe", "pipe:1"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .quiet()
            .spawn()
            .map_err(|e| format!("Could not start ffmpeg: {e}"))?;
        platform::adopt(&child);
        let (Some(mut to), Some(mut from)) = (child.stdin.take(), child.stdout.take()) else {
            return Err("ffmpeg has no pipes".to_string());
        };
        thread::scope(|scope| {
            scope.spawn(|| {
                let mut splitter = JpegSplitter::default();
                let mut chunk = vec![0u8; 64 * 1024];
                while let Ok(n @ 1..) = from.read(&mut chunk) {
                    splitter.push(&chunk[..n], |jpeg| self.publish(jpeg));
                }
            });
            self.feed(&frames, &mut to);
            // Ends ffmpeg, and with it the reader.
            drop(to);
            let _ = child.kill();
            let _ = child.wait();
        });
        Ok(())
    }

    /// Returns when ffmpeg has to be started anew, or is not needed any more.
    fn feed(&self, frames: &Receiver<Arc<wyze::Frame>>, to: &mut impl Write) {
        let mut muxer = Muxer::live(false);
        let mut started = false;
        while !self.done() {
            let frame = match frames.recv_timeout(Duration::from_millis(500)) {
                Ok(frame) => frame,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            for segment in muxer.push(&frame).unwrap_or_default() {
                let header = matches!(segment, Segment::Init { .. });
                if (header && started) || to.write_all(segment.data()).is_err() {
                    return;
                }
                started |= header;
            }
        }
    }

    fn publish(&self, jpeg: Vec<u8>) {
        let id = self.frames.borrow().as_ref().map_or(1, |f| f.id + 1);
        self.frames.send_replace(Some(Frame {
            id,
            at: Instant::now(),
            jpeg: Arc::new(jpeg),
        }));
    }
}

/// Video for one player in the interface, which asks for it piece by piece.
struct Viewer {
    from: Origin,
    muxer: Muxer,
    asked: Instant,
    told_end: bool,
}

enum Origin {
    Live(Receiver<Arc<wyze::Frame>>),
    SdCard(Playing),
}

impl Origin {
    fn frames(&self) -> &Receiver<Arc<wyze::Frame>> {
        match self {
            Origin::Live(frames) => frames,
            Origin::SdCard(playing) => &playing.frames,
        }
    }
}

/// Stops one answer from growing without end after a pause.
const MAX_CHUNK: usize = 4 << 20;

impl Viewer {
    /// Waits up to a second for video. Each piece is: length (u32), kind
    /// (u8: 0 header, 1 keyframe, 2 picture, 3 sound, 4 end of the footage), start (u64, µs), capture
    /// time (i64, µs), then the data. A header's data starts with the width
    /// and height (u32) and the MIME type (u16 length, text). Numbers are
    /// little-endian. `None` means the camera is gone.
    fn next(&mut self) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        self.asked = Instant::now();
        let deadline = Instant::now() + Duration::from_secs(1);
        while out.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.from.frames().recv_timeout(left) {
                Ok(frame) => self.add(&frame, &mut out),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    let Origin::SdCard(playing) = &self.from else { return None };
                    if !playing.has_ended() || std::mem::replace(&mut self.told_end, true) {
                        return None;
                    }
                    out.extend_from_slice(&17u32.to_le_bytes());
                    out.push(4);
                    out.extend_from_slice(&[0; 16]);
                }
            }
        }
        while out.len() < MAX_CHUNK
            && let Ok(frame) = self.from.frames().try_recv()
        {
            self.add(&frame, &mut out);
        }
        self.asked = Instant::now();
        Some(out)
    }

    fn add(&mut self, frame: &wyze::Frame, out: &mut Vec<u8>) {
        for segment in self.muxer.push(frame).unwrap_or_default() {
            let (kind, start, extra) = match &segment {
                Segment::Init { mime, width, height, .. } => {
                    let mut extra = Vec::with_capacity(10 + mime.len());
                    extra.extend_from_slice(&width.to_le_bytes());
                    extra.extend_from_slice(&height.to_le_bytes());
                    extra.extend_from_slice(&(mime.len() as u16).to_le_bytes());
                    extra.extend_from_slice(mime.as_bytes());
                    (0u8, 0, extra)
                }
                Segment::Media { kind: Kind::Audio, start_us, .. } => (3, *start_us, Vec::new()),
                Segment::Media { keyframe, start_us, .. } => {
                    (if *keyframe { 1 } else { 2 }, *start_us, Vec::new())
                }
            };
            let length = 1 + 8 + 8 + extra.len() + segment.data().len();
            out.extend_from_slice(&(length as u32).to_le_bytes());
            out.push(kind);
            out.extend_from_slice(&start.to_le_bytes());
            out.extend_from_slice(&frame.captured_us.to_le_bytes());
            out.extend_from_slice(&extra);
            out.extend_from_slice(segment.data());
        }
    }
}

/// A recording that is running. It goes on when the camera reconnects.
pub struct Capture {
    pub path: PathBuf,
    pub started: Instant,
    stop: Arc<AtomicBool>,
    worker: JoinHandle<Recorded>,
}

/// The finished files: usually one, more if the picture size changed. The
/// error tells why a recording ended early.
#[derive(Default)]
pub struct Recorded {
    pub files: Vec<PathBuf>,
    pub error: Option<String>,
}

impl Capture {
    pub fn start(frames: Receiver<Arc<wyze::Frame>>, path: PathBuf) -> Result<Self, String> {
        // Now, so that a bad folder is reported at once.
        let file = File::create_new(&path).map_err(|e| format!("Could not start recording: {e}"))?;
        let stop = Arc::new(AtomicBool::new(false));
        let (ended, first) = (stop.clone(), path.clone());
        let writing = Writing::start(&path);
        let worker = thread::spawn(move || record(&frames, file, first, writing, &ended));
        Ok(Self { path, started: Instant::now(), stop, worker })
    }

    pub fn is_over(&self) -> bool {
        self.worker.is_finished()
    }

    pub fn finish(self) -> Recorded {
        self.stop.store(true, Ordering::SeqCst);
        self.worker.join().unwrap_or_else(|_| Recorded {
            files: Vec::new(),
            error: Some("The recording failed".to_string()),
        })
    }
}

/// The files that recordings are being written to.
static WRITING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

#[cfg_attr(windows, allow(dead_code))] // Windows can tell by itself.
pub fn recording_to(path: &Path) -> bool {
    lock(&WRITING).iter().any(|other| other == path)
}

struct Writing(PathBuf);

impl Writing {
    fn start(path: &Path) -> Self {
        lock(&WRITING).push(path.to_path_buf());
        Self(path.to_path_buf())
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        lock(&WRITING).retain(|other| *other != self.0);
    }
}

fn record(
    frames: &Receiver<Arc<wyze::Frame>>,
    file: File,
    mut path: PathBuf,
    mut _writing: Writing,
    stop: &AtomicBool,
) -> Recorded {
    let mut done = Recorded::default();
    let mut recorder = Recorder::new(BufWriter::new(file), true);
    while !stop.load(Ordering::SeqCst) {
        let frame = match frames.recv_timeout(Duration::from_millis(200)) {
            Ok(frame) => frame,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                done.error = Some("The camera was disconnected".to_string());
                break;
            }
        };
        match recorder.push(&frame) {
            Ok(wyze::Recorded::Yes) => {}
            Ok(wyze::Recorded::NewFileNeeded) => {
                close(recorder, &path, &mut done);
                path = crate::media::unused_path(&path);
                let file = match File::create_new(&path) {
                    Ok(file) => file,
                    Err(err) => {
                        done.error = Some(err.to_string());
                        return done;
                    }
                };
                _writing = Writing::start(&path);
                recorder = Recorder::new(BufWriter::new(file), true);
                let _ = recorder.push(&frame);
            }
            // One damaged frame; the file is fine.
            Err(Error::Protocol(_)) => {}
            Err(err) => {
                done.error = Some(format!("Could not write the recording: {err}"));
                break;
            }
        }
    }
    close(recorder, &path, &mut done);
    done
}

fn close(recorder: Recorder<BufWriter<File>>, path: &Path, done: &mut Recorded) {
    let empty = recorder.bytes() == 0;
    match recorder.finish() {
        Ok(_) => done.files.push(path.to_path_buf()),
        Err(_) if empty => {
            let _ = std::fs::remove_file(path);
        }
        // Without its index the file still plays.
        Err(err) => {
            done.files.push(path.to_path_buf());
            done.error.get_or_insert(format!("Could not finish the recording: {err}"));
        }
    }
}

/// Writes frames to a file. If the picture size changes on the way, only what
/// came after the last change is kept.
fn write_clip(frames: &[Arc<wyze::Frame>], path: &Path) -> Result<(), String> {
    let mut start = 0;
    loop {
        let file = File::create(path).map_err(|e| e.to_string())?;
        let mut recorder = Recorder::new(BufWriter::new(file), true);
        let mut changed = None;
        for (i, frame) in frames.iter().enumerate().skip(start) {
            match recorder.push(frame) {
                Ok(wyze::Recorded::NewFileNeeded) if i > start => {
                    changed = Some(i);
                    break;
                }
                Ok(_) | Err(Error::Protocol(_)) => {}
                Err(err) => return Err(err.to_string()),
            }
        }
        if let Some(next) = changed {
            start = next;
            continue;
        }
        return recorder.finish().map(|_| ()).map_err(|err| {
            let _ = std::fs::remove_file(path);
            err.to_string()
        });
    }
}

const NO_VIDEO: &str = "This camera isn't sending video right now";

struct Wired {
    station: Arc<Station>,
    target: Target,
}

pub struct LiveRuntime {
    ffmpeg: PathBuf,
    stations: Mutex<HashMap<String, Wired>>,
    pictures: Mutex<HashMap<(String, bool), Arc<Pictures>>>,
    viewers: Mutex<HashMap<u32, Arc<Mutex<Viewer>>>>,
    next_viewer: AtomicU32,
}

fn quality_of(mac: &str) -> wyze::Quality {
    let video = settings::current().video;
    match video.quality_by_camera.get(mac).copied().unwrap_or(video.quality) {
        settings::Quality::Highest => wyze::Quality::Highest,
        settings::Quality::Balanced => wyze::Quality::Balanced,
        settings::Quality::Low => wyze::Quality::Low,
    }
}

pub fn target_of(camera: &Camera) -> Target {
    Target {
        host: camera.ip.clone(),
        uid: camera.p2p_id.clone(),
        enr: camera.enr.clone(),
        mac: camera.mac.clone(),
        model: camera.product_model.clone(),
        dtls: camera.dtls,
    }
}

impl LiveRuntime {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            ffmpeg: crate::ffmpeg::path()?,
            stations: Mutex::default(),
            pictures: Mutex::default(),
            viewers: Mutex::default(),
            next_viewer: AtomicU32::new(1),
        })
    }

    /// Connects to cameras that are new or have changed, and leaves the
    /// others alone.
    pub fn sync(&self, cameras: &[Camera]) {
        self.sync_with(cameras.iter().filter(|c| can_stream(c)).map(target_of), dial_camera);
    }

    fn sync_with(&self, targets: impl Iterator<Item = Target>, dial: impl Fn(Target) -> Dial) {
        let mut stations = lock(&self.stations);
        let mut old = std::mem::take(&mut *stations);
        for target in targets {
            let mac = target.mac.clone();
            if let Some(wired) = old.remove(&mac) {
                let was = &wired.target;
                let same_camera = (&was.uid, &was.enr, &was.model, was.dtls)
                    == (&target.uid, &target.enr, &target.model, target.dtls);
                // While video arrives, a new address in the list means little.
                if same_camera && (was.host == target.host || wired.station.is_live()) {
                    stations.insert(mac, wired);
                    continue;
                }
                wired.station.stop();
            }
            let station = Station::start(&mac, quality_of(&mac), dial(target.clone()), station::tuning());
            stations.insert(mac, Wired { station, target });
        }
        old.into_values().for_each(|wired| wired.station.stop());
        lock(&self.pictures).retain(|(mac, _), pictures| {
            let keep = stations.contains_key(mac);
            pictures.stop.fetch_or(!keep, Ordering::SeqCst);
            keep
        });
    }

    pub fn stop(&self) {
        self.sync(&[]);
        lock(&self.viewers).clear();
    }

    fn station(&self, mac: &str) -> Option<Arc<Station>> {
        lock(&self.stations).get(mac).map(|w| w.station.clone())
    }

    /// The camera's session, for its settings.
    pub fn camera(&self, mac: &str) -> Option<wyze::Camera> {
        self.station(mac)?.camera()
    }

    pub fn apply_quality(&self) {
        for (mac, wired) in lock(&self.stations).iter() {
            wired.station.set_quality(quality_of(mac));
        }
    }

    /// Ends the waits between tries, for when the user asks for a refresh.
    pub fn retry_now(&self) {
        for wired in lock(&self.stations).values() {
            wired.station.retry_now();
        }
    }

    pub fn health(&self) -> Vec<StreamHealth> {
        lock(&self.stations).values().map(|w| w.station.health()).collect()
    }

    pub fn is_live(&self, mac: &str) -> bool {
        self.station(mac).is_some_and(|s| s.is_live())
    }

    pub fn down_for(&self, mac: &str) -> Option<Duration> {
        self.station(mac)?.down_for()
    }

    /// JPEG pictures: small ones for the grid, large ones for an open camera.
    pub fn subscribe(&self, mac: &str, large: bool) -> Option<watch::Receiver<Option<Frame>>> {
        let station = self.station(mac)?;
        let mut all = lock(&self.pictures);
        let key = (mac.to_string(), large);
        if let Some(pictures) = all.get(&key) {
            *lock(&pictures.asked) = Instant::now();
            if !pictures.stop.load(Ordering::SeqCst) {
                return Some(pictures.frames.subscribe());
            }
        }
        let size = if large {
            Size { fps: 20, width: 1920, quality: "4" }
        } else {
            Size { fps: settings::current().performance.grid_fps, width: 640, quality: "5" }
        };
        let pictures = Pictures::start(self.ffmpeg.clone(), station, size);
        let receiver = pictures.frames.subscribe();
        all.insert(key, pictures);
        Some(receiver)
    }

    /// Opens video with sound for a player in the interface.
    pub fn open_viewer(&self, mac: &str) -> Result<u32, String> {
        let station = self.station(mac).ok_or(NO_VIDEO)?;
        Ok(self.add_viewer(Origin::Live(station.tap())))
    }

    /// The same for footage from an SD card.
    pub fn open_playback(&self, playing: Playing) -> u32 {
        self.add_viewer(Origin::SdCard(playing))
    }

    fn add_viewer(&self, from: Origin) -> u32 {
        let id = self.next_viewer.fetch_add(1, Ordering::SeqCst);
        let viewer = Viewer {
            from,
            muxer: Muxer::live(true),
            asked: Instant::now(),
            told_end: false,
        };
        let mut viewers = lock(&self.viewers);
        // Players that vanished without a word, as after a page reload.
        viewers.retain(|_, v| {
            v.try_lock().map_or(true, |v| v.asked.elapsed() < Duration::from_secs(60))
        });
        viewers.insert(id, Arc::new(Mutex::new(viewer)));
        id
    }

    pub fn read_viewer(&self, id: u32) -> Option<Vec<u8>> {
        let viewer = lock(&self.viewers).get(&id).cloned()?;
        let chunk = lock(&viewer).next();
        if chunk.is_none() {
            self.close_viewer(id);
        }
        chunk
    }

    pub fn close_viewer(&self, id: u32) {
        lock(&self.viewers).remove(&id);
    }

    pub fn record(&self, mac: &str, path: PathBuf) -> Result<Capture, String> {
        let station = self.station(mac).filter(|s| s.is_live()).ok_or(NO_VIDEO)?;
        Capture::start(station.tap(), path)
    }

    /// Saves at least the last `length` of a camera's original video.
    pub fn save_replay(&self, mac: &str, length: Duration, out: &Path) -> Result<(), String> {
        let frames = self.station(mac).ok_or(NO_VIDEO)?.replay(length);
        if frames.is_empty() {
            return Err("There is no recent video to save yet".to_string());
        }
        write_clip(&frames, out)
    }

    /// The newest picture in full size, as a PNG file.
    pub fn screenshot(&self, mac: &str, out: &Path) -> Result<(), String> {
        let frames = self.station(mac).and_then(|s| s.newest_group()).ok_or(NO_VIDEO)?;
        let mut muxer = Muxer::live(false);
        let mut video = Vec::new();
        let mut count = 0;
        for frame in frames {
            for segment in muxer.push(&frame).unwrap_or_default() {
                count += usize::from(matches!(segment, Segment::Media { .. }));
                video.extend_from_slice(segment.data());
            }
        }
        if count == 0 {
            return Err(NO_VIDEO.to_string());
        }
        let mut child = Command::new(&self.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-f", "mp4", "-i", "pipe:0"])
            .args(["-vf", &format!("select=eq(n\\,{})", count - 1)])
            .args(["-frames:v", "1", "-update", "1", "-y"])
            .arg(out)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .quiet()
            .spawn()
            .map_err(|e| format!("Could not start ffmpeg: {e}"))?;
        platform::adopt(&child);
        if let Some(mut to) = child.stdin.take() {
            // ffmpeg may stop reading early; the file is what counts.
            let _ = to.write_all(&video);
        }
        let _ = child.wait();
        if std::fs::metadata(out).is_ok_and(|m| m.len() > 0) {
            Ok(())
        } else {
            Err("The picture could not be read".to_string())
        }
    }
}

impl Drop for LiveRuntime {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn can_stream(camera: &Camera) -> bool {
    // Offline mode promises that nothing leaves the local network.
    let allowed = !offline::is_on() || camera.ip.parse().is_ok_and(offline::is_local);
    allowed && !camera.ip.is_empty() && !camera.p2p_id.is_empty() && !camera.enr.is_empty()
}

/// The stream lines ffmpeg prints about an input.
#[cfg(test)]
pub fn probe(url: &str) -> String {
    let out = Command::new(crate::ffmpeg::path().unwrap())
        .args(["-hide_banner", "-i", url])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stderr);
    let keep = |l: &&str| l.contains("Stream #") || l.contains("Duration") || l.contains("rror");
    text.lines().filter(keep).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn split(chunks: &[&[u8]]) -> Vec<Vec<u8>> {
        let mut splitter = JpegSplitter::default();
        let mut out = Vec::new();
        for chunk in chunks {
            splitter.push(chunk, |jpeg| out.push(jpeg));
        }
        out
    }

    #[test]
    fn splits_frames_across_any_chunk_boundary() {
        let stream = [0xFF, 0xD8, 1, 0xFF, 0x00, 0xFF, 0xD9, 0xFF, 0xD8, 2, 0xFF, 0xD9, 0xFF];
        let whole = split(&[&stream]);
        assert_eq!(whole, vec![stream[..7].to_vec(), stream[7..12].to_vec()]);
        for cut in 0..stream.len() {
            assert_eq!(split(&[&stream[..cut], &stream[cut..]]), whole);
        }
    }

    #[test]
    fn skips_a_partial_first_frame() {
        assert_eq!(
            split(&[&[9, 0xFF, 0xD9, 0xFF, 0xD8, 3, 0xFF, 0xD9]]),
            vec![vec![0xFF, 0xD8, 3, 0xFF, 0xD9]]
        );
    }

    /// Real ffmpeg output must split into decodable images of the right size.
    #[test]
    fn splits_real_ffmpeg_output() {
        let Some(ffmpeg) = crate::ffmpeg::complete() else {
            return;
        };
        let out = Command::new(ffmpeg)
            .args(["-loglevel", "error", "-f", "lavfi"])
            .args(["-i", "testsrc2=s=1920x1080:r=30:d=1", "-vf", "scale=w='min(640,iw)':h=-2"])
            .args(["-c:v", "mjpeg", "-pix_fmt", "yuvj420p", "-q:v", "5"])
            .args(["-f", "image2pipe", "pipe:1"])
            .output()
            .unwrap();
        let chunks: Vec<&[u8]> = out.stdout.chunks(1000).collect();
        let frames = split(&chunks);
        assert_eq!(frames.len(), 30);
        for jpeg in frames {
            let image = image::load_from_memory(&jpeg).unwrap();
            assert_eq!((image.width(), image.height()), (640, 360));
        }
    }

    /// A camera that plays a clip in real time, over and over.
    struct Clip {
        frames: Vec<wyze::Frame>,
        started: Instant,
        at: AtomicUsize,
        closed: AtomicBool,
    }

    impl crate::station::Source for Clip {
        fn next_frame(&self, _: Duration) -> wyze_p2p::transport::Result<wyze::Frame> {
            if self.closed.load(Ordering::SeqCst) {
                return Err(Error::Closed);
            }
            let at = self.at.fetch_add(1, Ordering::SeqCst);
            let frame = self.frames.get(at).ok_or(Error::Closed)?.clone();
            let due = self.started + Duration::from_micros(frame.pts_us);
            thread::sleep(due.saturating_duration_since(Instant::now()));
            Ok(frame)
        }
        fn set_quality(&self, _: wyze::Quality) -> wyze_p2p::transport::Result<()> {
            Ok(())
        }
        fn close(&self) {
            self.closed.store(true, Ordering::SeqCst);
        }
    }

    const FPS: u64 = 15;

    /// Real H.264 with G.711 sound, the way most Wyze cameras send it.
    fn clip(ffmpeg: &Path, seconds: u64) -> Vec<wyze::Frame> {
        let out = Command::new(ffmpeg)
            .args(["-v", "error", "-f", "lavfi"])
            .args(["-i", &format!("testsrc2=s=1280x720:r={FPS}:d={seconds}")])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-g", "30", "-bf", "0"])
            .args(["-x264-params", "aud=1:repeat-headers=1", "-f", "h264", "pipe:1"])
            .output()
            .unwrap();
        // Every picture starts with an access unit delimiter.
        let aud = [0, 0, 0, 1, 9];
        let starts: Vec<usize> =
            (0..out.stdout.len() - 5).filter(|&i| out.stdout[i..i + 5] == aud).collect();
        let mut frames = Vec::new();
        for (i, &start) in starts.iter().enumerate() {
            let end = starts.get(i + 1).copied().unwrap_or(out.stdout.len());
            let frame = wyze::Frame {
                kind: Kind::Video,
                codec: wyze::Codec::H264,
                data: out.stdout[start..end].to_vec(),
                keyframe: i % 30 == 0,
                pts_us: i as u64 * 1_000_000 / FPS,
                captured_us: 0,
                sample_rate: 0,
                channels: 0,
            };
            let sound = wyze::Frame {
                kind: Kind::Audio,
                codec: wyze::Codec::PcmMulaw,
                data: vec![0xFF; 8000 / FPS as usize],
                keyframe: true,
                sample_rate: 8000,
                channels: 1,
                ..frame.clone()
            };
            frames.extend([frame, sound]);
        }
        frames
    }

    fn pictures_in(ffmpeg: &Path, file: &Path) -> Vec<Vec<u8>> {
        let out = Command::new(ffmpeg)
            .args(["-v", "error", "-i"])
            .arg(file)
            .args(["-map", "0:v", "-f", "image2pipe", "-c:v", "mjpeg", "pipe:1"])
            .output()
            .unwrap();
        assert!(out.stderr.is_empty(), "{}", String::from_utf8_lossy(&out.stderr));
        split(&[&out.stdout])
    }

    /// The whole path without a camera: connect, watch, record, replay,
    /// take a picture.
    #[test]
    fn plays_records_and_replays() {
        let Some(ffmpeg) = crate::ffmpeg::complete() else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("ryze-live's 100% {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let frames = clip(&ffmpeg, 20);
        let runtime = LiveRuntime::new().unwrap();
        let target = Target {
            host: "192.0.2.1".into(),
            uid: "U".into(),
            enr: "E".into(),
            mac: "M".into(),
            model: "X".into(),
            dtls: true,
        };
        runtime.sync_with([target].into_iter(), |_| {
            let frames = frames.clone();
            Box::new(move |_| {
                Ok(Arc::new(Clip {
                    frames: frames.clone(),
                    started: Instant::now(),
                    at: AtomicUsize::new(0),
                    closed: AtomicBool::new(false),
                }))
            })
        });
        let small = runtime.subscribe("M", false).unwrap();
        let viewer = runtime.open_viewer("M").unwrap();
        thread::sleep(Duration::from_secs(1));
        let capture = runtime.record("M", dir.join("recording.mp4")).unwrap();
        let mut kinds = [0; 4];
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(4) {
            let chunk = runtime.read_viewer(viewer).unwrap();
            let mut rest = &chunk[..];
            while let Some((length, tail)) = rest.split_first_chunk::<4>() {
                let (piece, tail) = tail.split_at(u32::from_le_bytes(*length) as usize);
                kinds[usize::from(piece[0])] += 1;
                rest = tail;
            }
        }
        let recorded = capture.finish();
        assert_eq!(recorded.error, None);
        thread::sleep(Duration::from_secs(4));

        let [headers, keys, others, sounds] = kinds;
        assert_eq!(headers, 1);
        assert!(keys >= 2 && others >= 50 && sounds >= 50, "{kinds:?}");

        // Recording starts with the group of pictures that was under way.
        let pictures = pictures_in(&ffmpeg, &recorded.files[0]).len();
        assert!((55..=95).contains(&pictures), "{pictures} pictures in a 4 s recording");

        let replay = dir.join("replay.mp4");
        runtime.save_replay("M", Duration::from_secs(5), &replay).unwrap();
        let pictures = pictures_in(&ffmpeg, &replay);
        assert!((73..=108).contains(&pictures.len()), "{} pictures in 5 s", pictures.len());
        assert_eq!(image::load_from_memory(&pictures[0]).unwrap().width(), 1280);

        let shot = dir.join("shot.png");
        runtime.screenshot("M", &shot).unwrap();
        assert_eq!(image::image_dimensions(&shot).unwrap(), (1280, 720));

        // Nobody asked for small pictures lately, but they ran at first.
        let frame = small.borrow().clone().expect("no pictures");
        assert_eq!(image::load_from_memory(&frame.jpeg).unwrap().width(), 640);
        assert!((40..=100).contains(&frame.id), "{} pictures in 9 s at 10 fps", frame.id);

        let health = &runtime.health()[0];
        assert_eq!((health.width, health.height), (1280, 720));
        assert!((13.0..=17.0).contains(&health.fps), "{} fps", health.fps);
        runtime.stop();
        assert!(runtime.health().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Connects to every saved camera for a while and prints numbers only.
    /// Changes nothing on them except asking for the stream.
    #[test]
    #[ignore = "talks to the real cameras"]
    fn probe_cameras() {
        let saved = crate::session::load().expect("not signed in");
        let tokens = crate::wyze::Tokens {
            access_token: saved.access_token,
            refresh_token: String::new(), // never refresh: that would sign the app out
            user_id: saved.user_id,
        };
        let client = crate::wyze::make_client().unwrap();
        let Ok(cameras) = crate::wyze::fetch_cameras(&client, &tokens) else {
            panic!("no camera list");
        };
        let runtime = LiveRuntime::new().unwrap();
        let only: Option<usize> = std::env::var("PROBE_CAMERA").ok().and_then(|n| n.parse().ok());
        let chosen: Vec<Camera> = match only {
            Some(n) => cameras.into_iter().skip(n).take(1).collect(),
            None => cameras,
        };
        runtime.sync(&chosen);
        let started = Instant::now();
        let mut first = HashMap::new();
        while started.elapsed() < Duration::from_secs(45) {
            for (n, camera) in chosen.iter().enumerate() {
                if runtime.is_live(&camera.mac) {
                    first.entry(n).or_insert_with(|| started.elapsed().as_secs_f32());
                }
            }
            thread::sleep(Duration::from_millis(100));
        }
        for (n, camera) in chosen.iter().enumerate() {
            let health = runtime.health().into_iter().find(|h| h.mac == camera.mac);
            let formats: std::collections::BTreeSet<String> = runtime
                .station(&camera.mac)
                .and_then(|s| s.newest_group())
                .unwrap_or_default()
                .iter()
                .map(|f| format!("{:?} {} {}", f.codec, f.sample_rate, f.channels))
                .collect();
            let Some(h) = health else {
                println!("#{n} {} can't stream", camera.product_model);
                continue;
            };
            println!(
                "#{n} {} dtls {} wyze online {}: first video {:?} s, {}x{} {:.1} fps {:.0} kbps, reconnects {}, error {:?}, {formats:?}",
                camera.product_model, camera.dtls, camera.online, first.get(&n), h.width, h.height,
                h.fps, h.kbps, h.reconnects, h.last_error
            );
        }
        runtime.stop();
    }
}
