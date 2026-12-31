//! One camera's connection. It reconnects by itself and hands every frame to
//! whoever is listening: viewers, recordings and the replay buffer.

use crate::transport::{Error, Result, Target};
use crate::wyze::{Camera, Frame, Kind, Muxer, Quality, Segment};
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// Enough for the frame rate and for starting new viewers.
pub const RECENT: Duration = Duration::from_secs(5);
const MAX_BYTES: usize = 96 << 20;
/// Finding a camera's port can take most of a minute.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);
/// The least to wait for the first picture.
const FIRST: Duration = Duration::from_secs(20);
/// A connection that lasted this long was a good one.
const STABLE: Duration = Duration::from_secs(30);
/// Frames a slow listener may fall behind before it loses some.
const BACKLOG: usize = 1024;

/// A panic elsewhere must not take the video down with it.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How patient a station is and how much it keeps.
#[derive(Clone, Copy)]
pub struct Limits {
    /// Longest pause between two tries.
    pub longest_pause: Duration,
    /// Silence after which the connection counts as lost.
    pub stall: Duration,
    /// Video to keep for [`Station::replay`].
    pub keep: Duration,
}

/// Asked again each time, so that changed settings apply at once.
pub type Tuning = Box<dyn Fn() -> Limits + Send + Sync>;

/// Where frames come from. A trait, so tests need no camera.
pub trait Source: Send + Sync {
    fn next_frame(&self, timeout: Duration) -> Result<Frame>;
    fn set_quality(&self, quality: Quality) -> Result<()>;
    fn close(&self);
    fn camera(&self) -> Option<Camera> {
        None
    }
}

impl Source for Camera {
    fn next_frame(&self, timeout: Duration) -> Result<Frame> {
        Camera::next_frame(self, timeout)
    }
    fn set_quality(&self, quality: Quality) -> Result<()> {
        Camera::set_quality(self, quality)
    }
    fn close(&self) {
        Camera::close(self);
    }
    fn camera(&self) -> Option<Camera> {
        Some(self.clone())
    }
}

pub type Dial = Box<dyn Fn(Quality) -> Result<Arc<dyn Source>> + Send + Sync>;

pub fn dial_camera(target: Target) -> Dial {
    Box::new(move |quality| {
        let link = crate::tutk::connect(&target, CONNECT_TIMEOUT)?;
        let camera = Camera::open(link, &target)?;
        if let Err(err) = camera.start_live(quality) {
            camera.close();
            return Err(err);
        }
        Ok(Arc::new(camera))
    })
}

#[derive(Clone)]
pub struct Entry {
    at: Instant,
    pub frame: Arc<Frame>,
}

struct Tap {
    to: SyncSender<Arc<Frame>>,
    /// It fell behind, and can only go on from a keyframe.
    lost: bool,
}

#[derive(Default)]
struct Hub {
    ring: VecDeque<Entry>,
    bytes: usize,
    /// How many entries at the front come before the newest keyframe.
    before_key: usize,
    taps: Vec<Tap>,
}

impl Hub {
    fn publish(&mut self, frame: Frame, keep: Duration) {
        let frame = Arc::new(frame);
        let key = frame.kind == Kind::Video && frame.keyframe;
        if key {
            self.before_key = self.ring.len();
        }
        self.bytes += frame.data.len();
        let at = Instant::now();
        self.ring.push_back(Entry { at, frame: frame.clone() });
        // The newest group of pictures always stays: new listeners need it.
        while self.before_key > 0
            && (self.bytes > MAX_BYTES || self.ring[0].at + keep < at)
        {
            if let Some(old) = self.ring.pop_front() {
                self.bytes -= old.frame.data.len();
            }
            self.before_key -= 1;
        }
        self.taps.retain_mut(|tap| {
            if tap.lost && !key {
                return true;
            }
            match tap.to.try_send(frame.clone()) {
                Ok(()) => tap.lost = false,
                Err(TrySendError::Full(_)) => tap.lost = true,
                Err(TrySendError::Disconnected(_)) => return false,
            }
            true
        });
    }

    /// Everything since the newest keyframe.
    fn group(&self) -> impl Iterator<Item = &Entry> {
        self.ring.iter().skip(self.before_key)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Connecting,
    Live,
    Retrying,
}

struct Status {
    state: State,
    since: Instant,
    /// When it was last live, or when it was started.
    down_since: Instant,
    reconnects: u32,
    retry_at: Option<Instant>,
    error: Option<String>,
    size: (u32, u32),
}

#[derive(Clone, Serialize)]
pub struct StreamHealth {
    pub mac: String,
    pub state: State,
    pub fps: f64,
    pub kbps: f64,
    pub width: u32,
    pub height: u32,
    pub frame_age_ms: Option<u64>,
    pub reconnects: u32,
    pub retry_in_ms: Option<u64>,
    pub uptime_ms: u64,
    pub last_error: Option<String>,
}

pub struct Station {
    mac: String,
    limits: Tuning,
    stop: AtomicBool,
    hub: Mutex<Hub>,
    status: Mutex<Status>,
    source: Mutex<Option<Arc<dyn Source>>>,
    quality: Mutex<Quality>,
    /// Set to end the wait between two tries.
    hurry: Mutex<bool>,
    bell: Condvar,
}

/// Waits 1, 2, 4… seconds between tries, up to `longest`.
fn backoff(failures: u32, longest: Duration) -> Duration {
    Duration::from_secs(1 << failures.min(16)).min(longest)
}

impl Station {
    pub fn start(mac: &str, quality: Quality, dial: Dial, limits: Tuning) -> Arc<Self> {
        let now = Instant::now();
        let station = Arc::new(Self {
            mac: mac.to_string(),
            limits,
            stop: AtomicBool::new(false),
            hub: Mutex::default(),
            status: Mutex::new(Status {
                state: State::Connecting,
                since: now,
                down_since: now,
                reconnects: 0,
                retry_at: None,
                error: None,
                size: (0, 0),
            }),
            source: Mutex::new(None),
            quality: Mutex::new(quality),
            hurry: Mutex::new(false),
            bell: Condvar::new(),
        });
        let worker = station.clone();
        thread::spawn(move || worker.run(&dial));
        station
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(source) = lock(&self.source).take() {
            source.close();
        }
        lock(&self.hub).taps.clear();
        self.retry_now();
    }

    pub fn retry_now(&self) {
        *lock(&self.hurry) = true;
        self.bell.notify_all();
    }

    fn run(&self, dial: &Dial) {
        let mut failures = 0u32;
        let started = Instant::now();
        while !self.stopped() {
            self.set_state(State::Connecting);
            let quality = *lock(&self.quality);
            let result = dial(quality).and_then(|source| {
                {
                    // stop() sets its flag before it takes this lock.
                    let mut current = lock(&self.source);
                    if self.stopped() {
                        source.close();
                        return Err(Error::Closed);
                    }
                    *current = Some(source.clone());
                }
                let result = self.receive(&*source, started);
                source.close();
                *lock(&self.source) = None;
                result
            });
            if self.stopped() {
                return;
            }
            let lasted = matches!(result, Ok(t) if t >= STABLE);
            failures = if lasted { 0 } else { failures.saturating_add(1) };
            let pause = backoff(failures.saturating_sub(1), (self.limits)().longest_pause);
            {
                let mut status = lock(&self.status);
                if status.state == State::Live {
                    status.down_since = Instant::now();
                }
                status.state = State::Retrying;
                status.since = Instant::now();
                status.reconnects += 1;
                status.retry_at = Some(Instant::now() + pause);
                if let Err(err) = result {
                    status.error = Some(err.to_string());
                }
            }
            let hurry = lock(&self.hurry);
            let waited = self.bell.wait_timeout_while(hurry, pause, |hurry| !*hurry);
            *waited.unwrap_or_else(std::sync::PoisonError::into_inner).0 = false;
        }
    }

    fn set_state(&self, state: State) {
        let mut status = lock(&self.status);
        status.state = state;
        status.since = Instant::now();
        status.retry_at = None;
    }

    /// Passes frames on until the connection ends. Returns how long it lasted
    /// after the first frame, or why there never was one.
    fn receive(&self, source: &dyn Source, started: Instant) -> Result<Duration> {
        let mut heard = Instant::now();
        let mut first: Option<Instant> = None;
        // Every connection counts from zero; listeners need one timeline.
        let mut shift = 0;
        let mut sizer = Muxer::live(false);
        let ended = |first: Option<Instant>, err: Error| match first {
            Some(at) => Ok(at.elapsed()),
            None => Err(err),
        };
        loop {
            let mut frame = match source.next_frame(Duration::from_secs(1)) {
                Ok(frame) => frame,
                Err(Error::Timeout) => {
                    let limit = (self.limits)().stall;
                    // The first picture takes longer than the next ones.
                    let limit = if first.is_none() { limit.max(FIRST) } else { limit };
                    if heard.elapsed() < limit && !self.stopped() {
                        continue;
                    }
                    lock(&self.status).error = Some("The video stopped arriving".to_string());
                    return ended(first, Error::Timeout);
                }
                Err(err) => {
                    lock(&self.status).error = Some(err.to_string());
                    return ended(first, err);
                }
            };
            heard = Instant::now();
            if first.is_none() {
                first = Some(heard);
                shift = started.elapsed().as_micros() as u64;
                shift = shift.saturating_sub(frame.pts_us);
                self.set_state(State::Live);
                lock(&self.status).error = None;
            }
            frame.pts_us += shift;
            if frame.kind == Kind::Video && frame.keyframe {
                for segment in sizer.push(&frame).unwrap_or_default() {
                    if let Segment::Init { width, height, .. } = segment {
                        lock(&self.status).size = (width, height);
                    }
                }
            }
            lock(&self.hub).publish(frame, (self.limits)().keep);
        }
    }

    /// A stream of frames that starts at the newest keyframe.
    pub fn tap(&self) -> Receiver<Arc<Frame>> {
        let (to, from) = sync_channel(BACKLOG);
        let mut hub = lock(&self.hub);
        let mut lost = hub.group().next().is_none();
        for entry in hub.group() {
            lost |= to.try_send(entry.frame.clone()).is_err();
        }
        if !self.stopped() {
            hub.taps.push(Tap { to, lost });
        }
        from
    }

    /// The newest keyframe and what followed it, if the video is current.
    pub fn newest_group(&self) -> Option<Vec<Arc<Frame>>> {
        let hub = lock(&self.hub);
        let fresh = hub.ring.back()?.at.elapsed() < Duration::from_secs(5);
        fresh.then(|| hub.group().map(|e| e.frame.clone()).collect())
    }

    /// At least the last `length` of video, starting on a keyframe.
    pub fn replay(&self, length: Duration) -> Vec<Arc<Frame>> {
        let hub = lock(&self.hub);
        let recent = |e: &Entry| e.at.elapsed() <= length;
        if !hub.ring.back().is_some_and(recent) {
            return Vec::new();
        }
        let first = hub.ring.iter().position(recent).unwrap_or(0);
        let is_key = |e: &Entry| e.frame.kind == Kind::Video && e.frame.keyframe;
        let before = hub.ring.iter().take(first + 1).rposition(is_key);
        let start = before.or_else(|| hub.ring.iter().position(is_key));
        let Some(start) = start else {
            return Vec::new();
        };
        hub.ring.iter().skip(start).map(|e| e.frame.clone()).collect()
    }

    pub fn camera(&self) -> Option<Camera> {
        lock(&self.source).as_ref()?.camera()
    }

    /// Returns at once; the picture changes at the next keyframe.
    pub fn set_quality(&self, quality: Quality) {
        if std::mem::replace(&mut *lock(&self.quality), quality) == quality {
            return;
        }
        if let Some(source) = lock(&self.source).clone() {
            thread::spawn(move || {
                // Some models never answer this, but do change.
                if let Err(err) = source.set_quality(quality) {
                    eprintln!("changing the video quality: {err}");
                }
            });
        }
    }

    /// How long ago the newest picture came. None before the first one.
    pub fn picture_age(&self) -> Option<Duration> {
        let hub = lock(&self.hub);
        let newest = hub.ring.iter().rev().find(|e| e.frame.kind == Kind::Video);
        newest.map(|e| e.at.elapsed())
    }

    pub fn is_live(&self) -> bool {
        lock(&self.status).state == State::Live
    }

    /// How long there has been no video, if there is none.
    pub fn down_for(&self) -> Option<Duration> {
        let status = lock(&self.status);
        (status.state != State::Live).then(|| status.down_since.elapsed())
    }

    pub fn health(&self) -> StreamHealth {
        const WINDOW: Duration = Duration::from_secs(3);
        let (fps, kbps, age) = {
            let hub = lock(&self.hub);
            let recent = hub.ring.iter().rev().take_while(|e| e.at.elapsed() < WINDOW);
            let (mut pictures, mut bytes) = (0u32, 0usize);
            for entry in recent {
                pictures += u32::from(entry.frame.kind == Kind::Video);
                bytes += entry.frame.data.len();
            }
            let seconds = WINDOW.as_secs_f64();
            let newest = hub.ring.iter().rev().find(|e| e.frame.kind == Kind::Video);
            let age = newest.map(|e| e.at.elapsed().as_millis() as u64);
            (f64::from(pictures) / seconds, bytes as f64 * 8.0 / 1000.0 / seconds, age)
        };
        let status = lock(&self.status);
        let until = |at: Instant| at.saturating_duration_since(Instant::now()).as_millis() as u64;
        StreamHealth {
            mac: self.mac.clone(),
            state: status.state,
            fps,
            kbps,
            width: status.size.0,
            height: status.size.1,
            frame_age_ms: age,
            reconnects: status.reconnects,
            retry_in_ms: status.retry_at.map(until),
            uptime_ms: match status.state {
                State::Live => status.since.elapsed().as_millis() as u64,
                _ => 0,
            },
            last_error: status.error.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use crate::wyze::Codec;

    const KEEP: Duration = Duration::from_secs(75);

    fn picture(pts_us: u64, keyframe: bool) -> Frame {
        Frame {
            kind: Kind::Video,
            codec: Codec::H264,
            data: vec![0; 100],
            keyframe,
            pts_us,
            captured_us: 0,
            sample_rate: 0,
            channels: 0,
        }
    }

    /// Plays its frames in order, then behaves as `end` says.
    pub struct Script {
        pub frames: Mutex<VecDeque<Frame>>,
        pub pace: Duration,
        pub end: Error,
    }

    impl Source for Script {
        fn next_frame(&self, timeout: Duration) -> Result<Frame> {
            if let Some(frame) = lock(&self.frames).pop_front() {
                thread::sleep(self.pace);
                return Ok(frame);
            }
            if self.end == Error::Timeout {
                thread::sleep(timeout.min(Duration::from_millis(50)));
            }
            Err(self.end.clone())
        }
        fn set_quality(&self, _: Quality) -> Result<()> {
            Ok(())
        }
        fn close(&self) {}
    }

    #[test]
    fn waits_longer_after_each_failure() {
        let waits = [0, 1, 2, 3, 10, 40].map(|n| backoff(n, Duration::from_secs(30)).as_secs());
        assert_eq!(waits, [1, 2, 4, 8, 30, 30]);
    }

    #[test]
    fn new_listeners_start_at_a_keyframe() {
        let mut hub = Hub::default();
        for i in 0..25 {
            hub.publish(picture(i, i % 10 == 0), KEEP);
        }
        let group: Vec<u64> = hub.group().map(|e| e.frame.pts_us).collect();
        assert_eq!(group, [20, 21, 22, 23, 24]);
    }

    #[test]
    fn old_frames_go_but_the_newest_group_stays() {
        let mut hub = Hub::default();
        for i in 0..25 {
            hub.publish(picture(i, i % 10 == 0), Duration::ZERO);
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(hub.ring.front().unwrap().frame.pts_us, 20);
        assert_eq!(hub.bytes, 500);
    }

    #[test]
    fn a_slow_listener_resumes_at_a_keyframe() {
        let mut hub = Hub::default();
        let (to, from) = sync_channel(2);
        hub.taps.push(Tap { to, lost: false });
        for i in 0..5 {
            hub.publish(picture(i, i == 0), KEEP);
        }
        assert_eq!(from.try_iter().map(|f| f.pts_us).collect::<Vec<_>>(), [0, 1]);
        for i in 5..8 {
            hub.publish(picture(i, i == 6), KEEP);
        }
        assert_eq!(from.try_iter().map(|f| f.pts_us).collect::<Vec<_>>(), [6, 7]);
    }

    #[test]
    fn reconnects_and_keeps_one_timeline() {
        let dials = Arc::new(AtomicUsize::new(0));
        let count = dials.clone();
        let station = Station::start("M", Quality::Highest, Box::new(move |_| {
            // The second try fails, the others bring three frames each.
            if count.fetch_add(1, Ordering::SeqCst) == 1 {
                return Err(Error::Timeout);
            }
            Ok(Arc::new(Script {
                frames: Mutex::new((0..3).map(|i| picture(i * 1000, i == 0)).collect()),
                pace: Duration::from_millis(5),
                end: Error::Closed,
            }))
        }), Box::new(|| Limits {
            longest_pause: Duration::from_secs(30),
            stall: Duration::from_secs(8),
            keep: KEEP,
        }));
        let from = station.tap();
        let mut times = Vec::new();
        while times.len() < 6 {
            times.push(from.recv_timeout(Duration::from_secs(6)).unwrap().pts_us);
        }
        assert!(times.is_sorted(), "{times:?}");
        assert!(dials.load(Ordering::SeqCst) >= 3);
        assert!(station.health().reconnects >= 2);
        station.stop();
        assert!(from.recv_timeout(Duration::from_secs(1)).is_err());
    }
}
