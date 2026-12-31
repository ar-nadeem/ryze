//! Plays and saves footage from the SD cards in the cameras.
//!
//! This uses a connection of its own next to the live one, and a camera plays
//! one recording at a time.

use crate::live::{Capture, LiveRuntime, can_stream, target_of};
use crate::library::{self, NewFile, Source};
use crate::wyze::Camera;
use crate::sdsave::{self, Card, Sink, Stop};
use crate::{Shared, capture_path_at, lock};
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, channel, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};
use wyze_p2p::transport::Error;
use wyze_p2p::wyze::{self, Frame, Recording};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// Moving along the timeline should not sign in to the camera every time.
const KEEP_OPEN: Duration = Duration::from_secs(30);
/// How long to wait for the playback before to end.
const BUSY_WAIT: Duration = Duration::from_secs(10);
/// Cameras begin to play two to four seconds after the time they are asked for.
const LEAD: i64 = 3;
/// About a minute and a half of video with sound.
const QUEUE: usize = 3000;

/// An open connection and when it was last used. Whoever uses it holds the lock.
#[derive(Default)]
struct Link(Option<(wyze::Camera, Instant)>);

type Slot = Arc<Mutex<Link>>;

#[derive(Default)]
pub struct SdCards {
    slots: Mutex<HashMap<String, Slot>>,
    /// Everything that runs, to end it when the app closes.
    running: Mutex<Vec<Weak<AtomicBool>>>,
    jobs: Mutex<HashMap<u32, Job>>,
    next_job: AtomicU32,
}

struct Job {
    cancel: Arc<AtomicBool>,
    path: PathBuf,
    worker: Option<JoinHandle<()>>,
}

/// Footage that is being played. Dropping it stops the camera.
pub struct Playing {
    pub frames: Receiver<Arc<Frame>>,
    /// Played to the end, and not broken off.
    ended: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl Playing {
    pub fn has_ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }
}

impl Drop for Playing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

pub fn explain(err: Error) -> String {
    match err {
        Error::Unsupported(_) => "This camera can't play from its SD card".to_string(),
        Error::Closed => "The connection to the camera was lost".to_string(),
        Error::Timeout => {
            "The camera didn't answer. Its SD card may be missing, or in use by another app".to_string()
        }
        // Already a sentence, such as that there is no card.
        Error::Io(text) if text.is_ascii() && !text.is_empty() => {
            text[..1].to_uppercase() + &text[1..]
        }
        err => format!("The SD card could not be read: {err}"),
    }
}

/// Takes the connection's lock, unless `stop` is set or the time is up.
fn take<'a>(
    slot: &'a Slot,
    wait: Option<Duration>,
    stop: &AtomicBool,
) -> Result<MutexGuard<'a, Link>, String> {
    let from = Instant::now();
    loop {
        match slot.try_lock() {
            Ok(link) => return Ok(link),
            Err(TryLockError::Poisoned(link)) => return Ok(link.into_inner()),
            Err(TryLockError::WouldBlock) => {}
        }
        if stop.load(Ordering::SeqCst) {
            return Err("Cancelled".to_string());
        }
        if wait.is_some_and(|w| from.elapsed() > w) {
            return Err("This camera's SD card is busy playing or saving something else".to_string());
        }
        thread::sleep(Duration::from_millis(25));
    }
}

/// Runs `work` on the open connection, or on a new one if that is broken.
fn with_link<T>(
    link: &mut Link,
    camera: &Camera,
    work: impl Fn(&wyze::Camera) -> wyze_p2p::transport::Result<T>,
) -> Result<(wyze::Camera, T), String> {
    if let Some((open, _)) = link.0.take() {
        match work(&open) {
            Ok(value) => return Ok((open, value)),
            Err(_) => open.close(),
        }
    }
    let target = target_of(camera);
    let transport = wyze_p2p::tutk::connect(&target, CONNECT_TIMEOUT)
        .map_err(|err| format!("Could not connect to the camera: {err}"))?;
    let open = wyze::Camera::open(transport, &target)
        .map_err(|err| format!("Could not connect to the camera: {err}"))?;
    match work(&open) {
        Ok(value) => Ok((open, value)),
        Err(err) => {
            open.close();
            Err(explain(err))
        }
    }
}

/// Keeps a connection for a while.
fn give_back(slot: &Slot, mut link: MutexGuard<'_, Link>, open: wyze::Camera) {
    if open.is_closed() {
        return;
    }
    link.0 = Some((open, Instant::now()));
    let slot = Arc::downgrade(slot);
    thread::spawn(move || {
        thread::sleep(KEEP_OPEN + Duration::from_millis(100));
        let Some(slot) = slot.upgrade() else { return };
        // Somebody using it right now will come by here later.
        if let Ok(mut link) = slot.try_lock()
            && let Some((open, _)) = link.0.take_if(|(_, used)| used.elapsed() > KEEP_OPEN)
        {
            open.close();
        }
    });
}

/// Passes frames on until the footage ends. True if it was played to its end.
fn pump(open: &wyze::Camera, to: &SyncSender<Arc<Frame>>, stop: &AtomicBool) -> bool {
    while !stop.load(Ordering::SeqCst) {
        let mut frame = match open.next_frame(Duration::from_millis(500)) {
            Ok(frame) => Arc::new(frame),
            Err(Error::Timeout) => continue,
            Err(_) => return open.playback_ended(),
        };
        // A paused player stops reading; the camera then has to wait.
        while let Err(err) = to.try_send(frame) {
            match err {
                TrySendError::Full(back) if !stop.load(Ordering::SeqCst) => frame = back,
                _ => return false,
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
    false
}

/// Moves the range by the whole quarter hours that `newest` is off.
fn shift_range(range: Recording, newest: i64) -> Recording {
    let quarters = (newest - range.end + 450).div_euclid(900) * 900;
    Recording { start: range.start + quarters, end: range.end + quarters }
}

impl SdCards {
    fn slot(&self, mac: &str) -> Slot {
        lock(&self.slots).entry(mac.to_string()).or_default().clone()
    }

    fn new_stop(&self) -> Arc<AtomicBool> {
        let stop = Arc::new(AtomicBool::new(false));
        let mut running = lock(&self.running);
        running.retain(|s| s.strong_count() > 0);
        running.push(Arc::downgrade(&stop));
        stop
    }

    /// Earliest and latest moment on the card, and the footage between two
    /// times. All in Unix seconds.
    pub fn list(&self, camera: &Camera, from: i64, to: i64) -> Result<(Recording, Vec<Recording>), String> {
        let slot = self.slot(&camera.mac);
        let mut link = take(&slot, Some(BUSY_WAIT), &AtomicBool::new(false))?;
        let (open, found) = with_link(&mut link, camera, |c| {
            let clips = c.recordings(from, to)?;
            let range = c.recording_range()?;
            // Cam v3 gives the range, but not the list, off by its time zone.
            // Footage of the last minutes shows by how much.
            let now = chrono::Utc::now().timestamp();
            let recent = match now - range.end {
                900.. => c.recordings(now - 1800, now)?.last().map_or(range.end, |r| r.end),
                _ => range.end,
            };
            Ok((shift_range(range, recent), clips))
        })?;
        give_back(&slot, link, open);
        Ok(found)
    }

    /// Starts playing. `wait` limits how long another playback may hold it up.
    pub fn play(
        &self,
        camera: &Camera,
        start: i64,
        end: Option<i64>,
        wait: Option<Duration>,
        stop: Arc<AtomicBool>,
    ) -> Result<Playing, String> {
        let (to, frames) = sync_channel(QUEUE);
        let (ready, started) = channel();
        let ended = Arc::new(AtomicBool::new(false));
        let playing = Playing { frames, ended: ended.clone(), stop: stop.clone() };
        let (slot, camera) = (self.slot(&camera.mac), camera.clone());
        thread::spawn(move || {
            let begun = take(&slot, wait, &stop).and_then(|mut link| {
                let (open, ()) = with_link(&mut link, &camera, |c| c.start_playback(start, end))?;
                Ok((link, open))
            });
            let (link, open) = match begun {
                Ok(begun) => begun,
                Err(err) => {
                    let _ = ready.send(Err(err));
                    return;
                }
            };
            let _ = ready.send(Ok(()));
            let done = pump(&open, &to, &stop);
            ended.store(done, Ordering::SeqCst);
            // Tells the listener. It must see `ended` first.
            drop(to);
            let _ = open.stop_playback();
            give_back(&slot, link, open);
        });
        let begun = started.recv().map_err(|_| "The SD card could not be read".to_string())?;
        begun.map(|()| playing)
    }

    /// Files that are being written.
    pub fn open_files(&self) -> Vec<PathBuf> {
        lock(&self.jobs).values().map(|job| job.path.clone()).collect()
    }

    /// Ends everything and waits for unfinished files to be closed.
    pub fn stop(&self) {
        for stop in lock(&self.running).drain(..).filter_map(|s| s.upgrade()) {
            stop.store(true, Ordering::SeqCst);
        }
        let workers: Vec<_> = lock(&self.jobs).values_mut().filter_map(|j| j.worker.take()).collect();
        for worker in workers {
            let _ = worker.join();
        }
        for slot in lock(&self.slots).drain().map(|(_, slot)| slot) {
            if let Ok(mut link) = slot.try_lock()
                && let Some((open, _)) = link.0.take()
            {
                open.close();
            }
        }
    }
}

// ---- Commands --------------------------------------------------------------

#[derive(Serialize)]
pub struct Clip {
    start: i64,
    end: i64,
}

#[derive(Serialize)]
pub struct Recordings {
    earliest: Option<i64>,
    latest: Option<i64>,
    clips: Vec<Clip>,
}

#[derive(Clone, Serialize)]
struct SdSave {
    id: u32,
    mac: String,
    start: i64,
    end: i64,
    done_ms: i64,
    total_ms: i64,
    /// About how long the rest takes, once that is known.
    left_ms: Option<i64>,
    state: &'static str,
    detail: String,
}

fn find_camera(state: &Shared, mac: &str) -> Result<(Camera, Option<Arc<LiveRuntime>>), String> {
    let inner = lock(state);
    let camera = inner.cameras.iter().find(|c| c.mac == mac).ok_or("Camera not found")?;
    if !can_stream(camera) {
        return Err("This camera can't be reached on your network".to_string());
    }
    Ok((camera.clone(), inner.runtime.clone()))
}

#[tauri::command(async)]
pub fn sd_recordings(
    state: State<'_, Shared>,
    cards: State<'_, SdCards>,
    mac: String,
    from: i64,
    to: i64,
) -> Result<Recordings, String> {
    let (camera, _) = find_camera(&state, &mac)?;
    let (range, clips) = cards.list(&camera, from / 1000, to / 1000)?;
    let ms = |s: i64| (s > 0).then_some(s * 1000);
    Ok(Recordings {
        earliest: ms(range.start),
        latest: ms(range.end),
        clips: clips.iter().map(|c| Clip { start: c.start * 1000, end: c.end * 1000 }).collect(),
    })
}

#[tauri::command(async)]
pub fn open_sd(
    state: State<'_, Shared>,
    cards: State<'_, SdCards>,
    mac: String,
    start: i64,
) -> Result<u32, String> {
    let (camera, runtime) = find_camera(&state, &mac)?;
    let runtime = runtime.ok_or("Live video is not running")?;
    let playing = cards.play(&camera, start / 1000 - LEAD, None, Some(BUSY_WAIT), cards.new_stop())?;
    Ok(runtime.open_playback(playing))
}

#[tauri::command(async)]
pub fn save_sd(
    app: AppHandle,
    state: State<'_, Shared>,
    cards: State<'_, SdCards>,
    mac: String,
    start: i64,
    end: i64,
) -> Result<u32, String> {
    let (camera, _) = find_camera(&state, &mac)?;
    if end - start < 1000 {
        return Err("Choose a longer part to save".to_string());
    }
    let path = capture_path_at("videos", &camera.nickname, "mp4", start)?;
    let id = cards.next_job.fetch_add(1, Ordering::SeqCst) + 1;
    let cancel = cards.new_stop();
    let job = SdSave {
        id,
        mac,
        start,
        end,
        done_ms: 0,
        total_ms: end - start,
        left_ms: None,
        state: "running",
        detail: String::new(),
    };
    // Held until the job is listed, so that it can't finish before.
    let mut jobs = lock(&cards.jobs);
    let worker = thread::spawn({
        let (cancel, path) = (cancel.clone(), path.clone());
        move || {
            let mut job = job;
            let result = save(&app, &camera, &mut job, path, &cancel);
            (job.state, job.detail) = match result {
                _ if cancel.load(Ordering::SeqCst) => ("cancelled", String::new()),
                Ok(note) => ("done", note),
                Err(err) => ("failed", err),
            };
            let _ = app.emit("sd_save", &job);
            lock(&app.state::<SdCards>().jobs).remove(&job.id);
        }
    });
    jobs.insert(id, Job { cancel, path, worker: Some(worker) });
    Ok(id)
}

/// One connection, for saving.
struct OpenCard(wyze::Camera);

impl Card for OpenCard {
    fn recordings(&self, from: i64, to: i64) -> wyze_p2p::transport::Result<Vec<Recording>> {
        self.0.recordings(from, to)
    }
    fn start_playback(&self, from: i64, to: i64) -> wyze_p2p::transport::Result<()> {
        self.0.start_playback(from, Some(to))
    }
    fn next_frame(&self, timeout: Duration) -> wyze_p2p::transport::Result<Frame> {
        self.0.next_frame(timeout)
    }
    fn playback_ended(&self) -> bool {
        self.0.playback_ended()
    }
    fn stop_playback(&self) {
        let _ = self.0.stop_playback();
    }
    fn close(&self) {
        self.0.close();
    }
}

/// Writes what comes to the file, and tells how far it is.
struct Writer<'a> {
    to: SyncSender<Arc<Frame>>,
    job: &'a mut SdSave,
    tell: &'a dyn Fn(&SdSave),
    told: Instant,
    /// When the first footage came, and how much of the part was done then.
    began: Option<(Instant, i64)>,
}

impl Sink for Writer<'_> {
    fn frame(&mut self, frame: Frame) -> bool {
        self.to.send(Arc::new(frame)).is_ok()
    }

    fn reached(&mut self, at: i64) {
        let job = &mut *self.job;
        job.done_ms = (at / 1000 - job.start).clamp(job.done_ms, job.total_ms);
        let (began, first) = *self.began.get_or_insert((Instant::now(), job.done_ms));
        if self.told.elapsed() > Duration::from_millis(500) {
            self.told = Instant::now();
            let (took, done) = (began.elapsed().as_millis() as i64, job.done_ms - first);
            job.left_ms = (took > 2000 && done > 0).then(|| took * (job.total_ms - job.done_ms) / done);
            (self.tell)(job);
        }
    }
}

/// Saves the part of `job` and returns the files, also when it failed, and
/// what there is to say about them.
fn save_to(
    cards: &SdCards,
    camera: &Camera,
    job: &mut SdSave,
    path: PathBuf,
    cancel: &AtomicBool,
    tell: &dyn Fn(&SdSave),
) -> (Vec<PathBuf>, Result<String, String>) {
    let slot = cards.slot(&camera.mac);
    let mut link = match take(&slot, None, cancel) {
        Ok(link) => link,
        Err(err) => return (Vec::new(), Err(err)),
    };
    let (to, frames) = sync_channel(QUEUE);
    let capture = match Capture::start(frames, path) {
        Ok(capture) => capture,
        Err(err) => return (Vec::new(), Err(err)),
    };
    let mut kept = link.0.take().map(|(open, _)| open).filter(|open| !open.is_closed());
    let mut newest = None;
    let mut connect = || {
        let open = match kept.take() {
            Some(open) => open,
            None => {
                let target = target_of(camera);
                wyze::Camera::open(wyze_p2p::tutk::connect(&target, CONNECT_TIMEOUT)?, &target)?
            }
        };
        newest = Some(open.clone());
        Ok(Box::new(OpenCard(open)) as Box<dyn Card>)
    };
    let (from, until) = (job.start * 1000, job.end * 1000);
    let mut writer = Writer { to, job, tell, told: Instant::now(), began: None };
    let done = sdsave::run(sdsave::Job {
        connect: &mut connect,
        cancel,
        sink: &mut writer,
        from,
        to: until,
        pause: Duration::from_secs(2),
    });
    drop(writer);
    if let Some(open) = newest {
        give_back(&slot, link, open);
    }
    // The rest of the queue still has to be written.
    while !capture.is_over() {
        thread::sleep(Duration::from_millis(20));
    }
    let written = capture.finish();
    let result = match done {
        Ok(_) if written.files.is_empty() => Err("The camera sent no video for this part".to_string()),
        Ok(0) => Ok(String::new()),
        Ok(1) => Ok("1 minute could not be read from the card".to_string()),
        Ok(n) => Ok(format!("{n} minutes could not be read from the card")),
        Err(Stop::Cancelled) => Err("Cancelled".to_string()),
        Err(Stop::SinkClosed) => Err(written.error.unwrap_or_else(|| "The file could not be written".to_string())),
        Err(Stop::Failed(why)) if written.files.is_empty() => Err(why),
        Err(Stop::Failed(why)) => Err(format!("{why}. What had arrived until then is in the library")),
    };
    (written.files, result)
}

fn save(
    app: &AppHandle,
    camera: &Camera,
    job: &mut SdSave,
    path: PathBuf,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let tell = |job: &SdSave| drop(app.emit("sd_save", job));
    tell(job);
    let (files, result) = save_to(&app.state::<SdCards>(), camera, job, path, cancel, &tell);
    if cancel.load(Ordering::SeqCst) {
        // Only the part this job has written.
        for file in &files {
            let _ = std::fs::remove_file(file);
        }
        return Ok(String::new());
    }
    for file in &files {
        library::add_video(app, &NewFile {
            path: file,
            mac: &camera.mac,
            camera: &camera.nickname,
            source: Source::Sd,
            ts: Some(job.start),
        });
    }
    if result.is_ok() {
        (job.done_ms, job.left_ms) = (job.total_ms, None);
    }
    result
}

#[tauri::command]
pub fn cancel_sd(cards: State<'_, SdCards>, id: u32) {
    if let Some(job) = lock(&cards.jobs).get(&id) {
        job.cancel.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_follows_the_time_zone_error_only() {
        let range = Recording { start: 1_000_000, end: 2_000_000 };
        assert_eq!(shift_range(range, 2_000_000 + 60), range);
        let moved = shift_range(range, 2_000_000 + 5 * 3600 + 40);
        assert_eq!((moved.start, moved.end), (1_018_000, 2_018_000));
        assert_eq!(shift_range(range, 2_000_000 - 19_790).end, 2_000_000 - 19_800);
    }

    /// Saves a part from every card at once, `RYZE_PROBE_SECS` long. Prints
    /// numbers only, and removes what it saved.
    #[test]
    #[ignore = "talks to the real cameras"]
    fn probe_cards() {
        let length = std::env::var("RYZE_PROBE_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(40);
        let saved = crate::session::load().expect("not signed in");
        let tokens = crate::wyze::Tokens {
            access_token: saved.access_token,
            refresh_token: String::new(),
            user_id: saved.user_id,
        };
        let client = crate::wyze::make_client().unwrap();
        let cameras = crate::wyze::fetch_cameras(&client, &tokens).ok().unwrap();
        let cards = SdCards::default();
        thread::scope(|scope| {
            for (n, camera) in cameras.iter().enumerate() {
                let cards = &cards;
                scope.spawn(move || {
                    let name = format!("s{n} {}", camera.product_model);
                    let (now, at) = (chrono::Utc::now().timestamp(), Instant::now());
                    let clips = match cards.list(camera, now - 86_400, now - 300) {
                        Ok((_, clips)) => clips,
                        Err(err) => return println!("{name} list: {err} {:.1?}", at.elapsed()),
                    };
                    let Some(clip) = clips.iter().rev().find(|c| c.end - c.start >= length + 120) else {
                        return println!("{name} has nothing long enough");
                    };
                    // Begins within a minute.
                    let start = clip.start + 50;
                    let mut job = SdSave {
                        id: 1,
                        mac: String::new(),
                        start: start * 1000,
                        end: (start + length) * 1000,
                        done_ms: 0,
                        total_ms: length * 1000,
                        left_ms: None,
                        state: "",
                        detail: String::new(),
                    };
                    let path = std::env::temp_dir().join(format!("ryze-sd-probe-{n}-{}.mp4", std::process::id()));
                    let told = AtomicU32::new(0);
                    let tell = |_: &SdSave| { told.fetch_add(1, Ordering::SeqCst); };
                    let at = Instant::now();
                    let (files, result) =
                        save_to(cards, camera, &mut job, path, &AtomicBool::new(false), &tell);
                    let took = at.elapsed();
                    let about: Vec<_> = files.iter().map(|f| crate::live::probe(&f.display().to_string())).collect();
                    files.iter().for_each(|f| drop(std::fs::remove_file(f)));
                    println!(
                        "{name} {length} s in {took:.1?}, {result:?}, told {} times, files {}: {}",
                        told.load(Ordering::SeqCst), files.len(), about.join(" ").replace('\n', " ")
                    );
                });
            }
        });
        cards.stop();
    }
}
