//! Gets a part of an SD card out of a camera, without gaps and in one piece.
//!
//! Cameras play their card as fast as it was recorded. A lost connection is
//! opened again, and the part goes on where it was.
//!
//! The times that cameras give are not good enough to go by: with each file
//! that is played the time goes back a little. So playbacks are joined where
//! they have the same picture.

use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use wyze_p2p::transport::{Error, Result};
use wyze_p2p::wyze::{Frame, Kind, NO_RECORDING, NO_SD_CARD, Recording};

const SECOND: i64 = 1_000_000;
const MINUTE: i64 = 60 * SECOND;
/// Cameras begin to play up to four seconds after the time they are asked for.
const LEAD: i64 = 5;
/// Tries without any progress. A camera can take a minute to notice that a
/// connection is gone, and says until then that its card is in use.
const TRIES: usize = 10;
/// So often a camera may send nothing before that is taken for a pause.
const SILENT: usize = 2;
/// A longer pause in the footage is cut out.
const MAX_GAP: i64 = 5 * SECOND;
const SHORT_GAP: i64 = SECOND / 20;
/// A pause this long is footage that got lost on the way, unless it is there
/// again the second time. Longer ones than `MAX_LOST` are real.
const MIN_LOST: i64 = 3 * SECOND / 10;
const MAX_LOST: i64 = 10 * SECOND;
/// Pictures to find the place again by, half a minute of them.
const HISTORY: usize = 600;
/// Kept while looking for the picture to start with.
const MAX_BEFORE: usize = 4000;

/// What saving needs from a camera.
pub trait Card {
    fn recordings(&self, from: i64, to: i64) -> Result<Vec<Recording>>;
    fn start_playback(&self, from: i64, to: i64) -> Result<()>;
    fn next_frame(&self, timeout: Duration) -> Result<Frame>;
    fn playback_ended(&self) -> bool;
    fn stop_playback(&self);
    fn close(&self);
}

/// Where the footage goes.
pub trait Sink {
    /// False if no more can be taken.
    fn frame(&mut self, frame: Frame) -> bool;
    /// Everything up to this time, in Unix microseconds, has arrived.
    fn reached(&mut self, at: i64);
}

#[derive(Debug, PartialEq)]
pub enum Stop {
    Cancelled,
    /// The writer has a reason of its own.
    SinkClosed,
    Failed(String),
}

type Done<T = ()> = std::result::Result<T, Stop>;

pub struct Job<'a> {
    pub connect: &'a mut dyn FnMut() -> Result<Box<dyn Card>>,
    pub cancel: &'a AtomicBool,
    pub sink: &'a mut dyn Sink,
    /// Unix microseconds.
    pub from: i64,
    pub to: i64,
    /// Multiplied with every pause. Zero in tests.
    pub pause: Duration,
}

/// Saves the part. Pauses in which nothing was recorded are left out. Returns
/// how many minutes the camera lists and doesn't play.
pub fn run(job: Job) -> Done<usize> {
    let mut saver = Saver { stitch: Stitch::new(), card: None, fails: 0, accepted: None, unread: 0, job };
    let result = saver.all().map(|()| saver.unread);
    if let Some(card) = saver.card.take() {
        card.stop_playback();
    }
    result
}

struct Saver<'a> {
    job: Job<'a>,
    card: Option<Box<dyn Card>>,
    stitch: Stitch,
    /// In a row, without progress between them.
    fails: usize,
    /// The picture before a pause that was there again.
    accepted: Option<u64>,
    unread: usize,
}

impl Saver<'_> {
    fn all(&mut self) -> Done {
        let (from, to) = (self.job.from, self.job.to);
        let span = (from.div_euclid(MINUTE) * 60, (to + MINUTE - 1).div_euclid(MINUTE) * 60);
        let parts = loop {
            match self.card()?.recordings(span.0, span.1) {
                Ok(parts) => break parts,
                Err(err) => self.broken(err)?,
            }
        };
        self.fails = 0;
        let minutes: Vec<i64> = parts
            .iter()
            .flat_map(|p| (p.start.div_euclid(60)..(p.end + 59).div_euclid(60)).map(|n| n * MINUTE))
            .collect();
        if !minutes.iter().any(|m| m + MINUTE > from && *m < to) {
            return Err(Stop::Failed(NO_RECORDING.to_string()));
        }
        self.play(from, to, &minutes)?;
        if !self.stitch.started {
            return Err(Stop::Failed("The camera sent no video for this part".to_string()));
        }
        Ok(())
    }

    fn check(&self) -> Done {
        if self.job.cancel.load(Ordering::SeqCst) { Err(Stop::Cancelled) } else { Ok(()) }
    }

    /// The open connection, or a new one.
    fn card(&mut self) -> Done<&dyn Card> {
        while self.card.is_none() {
            self.check()?;
            match (self.job.connect)() {
                Ok(card) => self.card = Some(card),
                Err(err) => self.broken(err)?,
            }
        }
        self.check()?;
        self.card.as_deref().ok_or(Stop::Cancelled)
    }

    /// Hangs up and waits a little, or gives up.
    fn broken(&mut self, err: Error) -> Done {
        if let Some(card) = self.card.take() {
            card.close();
        }
        self.check()?;
        self.fails += 1;
        let hopeless = matches!(&err, Error::Unsupported(_)) || matches!(&err, Error::Io(why) if why == NO_SD_CARD);
        if hopeless || self.fails >= TRIES {
            return Err(Stop::Failed(crate::sdcard::explain(err)));
        }
        let until = Instant::now() + self.job.pause * [1, 2, 4, 8][(self.fails - 1).min(3)];
        while Instant::now() < until {
            self.check()?;
            thread::sleep(Duration::from_millis(50).min(self.job.pause));
        }
        Ok(())
    }

    fn give(&mut self, frame: Frame) -> Done {
        for frame in self.stitch.add(frame) {
            if !self.job.sink.frame(frame) {
                return Err(Stop::SinkClosed);
            }
        }
        Ok(())
    }

    /// Plays from a time on until `to`, as often as it takes.
    fn play(&mut self, from: i64, to: i64, minutes: &[i64]) -> Done {
        let mut from = from.max(self.job.from);
        let (mut silent, mut lead) = (0, LEAD);
        while from < to {
            let (before, given) = (self.stitch.last_video, self.stitch.given);
            let start = from.max(before) / SECOND - lead;
            let end = (to + SECOND - 1) / SECOND;
            self.stitch.next_source(self.job.from, to);
            let played = match self.card()?.start_playback(start, end) {
                Ok(()) => self.listen(to)?,
                // Nothing more from here on.
                Err(Error::Io(why)) if why == NO_RECORDING => {
                    silent = SILENT;
                    Ok(Heard::End)
                }
                Err(err) => Err(err),
            };
            let progress = self.stitch.given > given;
            if progress {
                self.fails = 0;
            }
            match played {
                Ok(Heard::All) => return Ok(()),
                Ok(Heard::Lost) => continue,
                Ok(Heard::End) => {}
                Err(err) => {
                    self.broken(err)?;
                    continue;
                }
            }
            // Cameras also fall silent before the end, so this may not be all.
            let reached = from.max(self.stitch.last_video);
            if reached + 2 * SECOND >= to {
                return Ok(());
            }
            (silent, lead) = if progress { (0, LEAD) } else { (silent + 1, lead) };
            if progress {
                from = reached;
            } else if silent < SILENT {
                self.broken(Error::Timeout)?;
                continue;
            } else {
                let minute = reached.div_euclid(MINUTE) * MINUTE;
                // Something of this minute came if it was only recorded in part.
                if minutes.contains(&minute) && self.stitch.last_video < minute {
                    self.unread += 1;
                }
                // Not from within what the camera stays silent about.
                (from, silent, lead, self.fails) = (minute + MINUTE, 0, 0, 0);
            }
            let Some(next) = minutes.iter().find(|m| **m + MINUTE > from && **m < to) else { return Ok(()) };
            from = from.max(*next);
        }
        Ok(())
    }

    /// Takes frames until the footage ends, or the connection does.
    fn listen(&mut self, to: i64) -> Done<Result<Heard>> {
        loop {
            self.check()?;
            let Some(card) = self.card.as_deref() else { return Ok(Err(Error::Closed)) };
            match card.next_frame(Duration::from_millis(500)) {
                Ok(frame) => {
                    if frame.kind == Kind::Video {
                        if frame.captured_us >= to {
                            return Ok(Ok(Heard::All));
                        }
                        if let Some(before) = self.stitch.pause_before(&frame)
                            && self.accepted != Some(before)
                        {
                            self.accepted = Some(before);
                            return Ok(Ok(Heard::Lost));
                        }
                        self.job.sink.reached(frame.captured_us);
                    }
                    self.give(frame)?;
                }
                Err(Error::Timeout) => {}
                Err(err) => return Ok(if card.playback_ended() { Ok(Heard::End) } else { Err(err) }),
            }
        }
    }
}

enum Heard {
    All,
    /// Some of it is missing.
    Lost,
    /// The camera sends nothing more.
    End,
}

/// Puts footage from several playbacks onto one timeline.
struct Stitch {
    to: i64,
    from: i64,
    /// The last keyframe before `from` and what follows it.
    before: VecDeque<Frame>,
    started: bool,
    /// The newest pictures.
    history: VecDeque<u64>,
    given: u64,
    /// Recording time of the newest picture.
    last_video: i64,
    /// Where the newest picture and sound are on the new timeline.
    placed: i64,
    placed_audio: i64,
    offset: i64,
    /// Not yet joined to what is there already.
    fresh: bool,
}

fn last_unit(annexb: &[u8]) -> &[u8] {
    let at = annexb.windows(4).rposition(|w| w == [0, 0, 0, 1]).map_or(0, |at| at + 4);
    &annexb[at..]
}

fn mark(annexb: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    last_unit(annexb).hash(&mut hasher);
    hasher.finish()
}

impl Stitch {
    fn new() -> Self {
        Self {
            to: 0,
            from: 0,
            before: VecDeque::new(),
            started: false,
            history: VecDeque::new(),
            given: 0,
            last_video: 0,
            placed: 0,
            placed_audio: -1,
            offset: 0,
            fresh: true,
        }
    }

    /// `from` counts until the first picture is written.
    fn next_source(&mut self, from: i64, to: i64) {
        (self.from, self.to, self.fresh) = (from, to, true);
        // Not joined to anything yet, so it can as well begin anew.
        if !self.started {
            *self = Self { from, to, ..Self::new() };
        }
    }

    /// If there is a pause before this picture: the picture before the pause.
    fn pause_before(&self, frame: &Frame) -> Option<u64> {
        let pause = frame.captured_us - self.last_video;
        let lost = !self.fresh && self.started && (MIN_LOST..=MAX_LOST).contains(&pause);
        self.history.back().copied().filter(|_| lost)
    }

    fn place(&mut self, frame: &mut Frame) -> bool {
        let (at, pts) = (frame.captured_us, frame.pts_us as i64);
        if at >= self.to {
            return false;
        }
        if frame.kind == Kind::Audio {
            let placed = pts + self.offset;
            if self.fresh || placed <= self.placed_audio || placed < 0 {
                return false;
            }
            self.placed_audio = placed;
            frame.pts_us = placed as u64;
            return true;
        }
        let mark = mark(&frame.data);
        if self.fresh {
            if self.history.back() == Some(&mark) {
                self.fresh = false;
                self.offset = self.placed - pts;
                return false;
            }
            if !frame.keyframe || at <= self.last_video || self.history.contains(&mark) {
                return false;
            }
            let step = match at - self.last_video {
                _ if self.history.is_empty() => 0,
                step if (1..=MAX_GAP).contains(&step) => step,
                _ => SHORT_GAP,
            };
            self.fresh = false;
            self.offset = self.placed + step - pts;
        }
        self.last_video = at;
        self.placed = (pts + self.offset).max(self.placed);
        frame.pts_us = self.placed as u64;
        self.given += 1;
        self.history.push_back(mark);
        if self.history.len() > HISTORY {
            self.history.pop_front();
        }
        true
    }

    /// Returns what can be written now.
    fn add(&mut self, mut frame: Frame) -> Vec<Frame> {
        if !self.place(&mut frame) {
            return Vec::new();
        }
        if self.started {
            return vec![frame];
        }
        let video = frame.kind == Kind::Video;
        if video && frame.keyframe && frame.captured_us <= self.from || self.before.len() >= MAX_BEFORE {
            self.before.clear();
        }
        self.started = video && frame.captured_us >= self.from;
        self.before.push_back(frame);
        if self.started { self.before.drain(..).collect() } else { Vec::new() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use wyze_p2p::wyze::{Codec, PLAYBACK_BUSY};

    /// 2026-01-02 03:00:00 UTC.
    const T: i64 = 1_767_322_800;

    /// A camera with four pictures a second, a keyframe every two seconds.
    #[derive(Default)]
    struct World {
        minutes: Vec<i64>,
        /// Frames until the connection breaks, by connection.
        breaks: VecDeque<usize>,
        busy: usize,
        /// Quarters of a second by which files begin late, or early.
        late: i64,
        /// Pictures that get lost the first time they are played.
        lost: Vec<i64>,
        /// Minutes that are listed and never played.
        unread: Vec<i64>,
        /// Before this picture the camera falls silent once.
        silent_at: Option<i64>,
        connections: usize,
        plays: Vec<i64>,
    }

    struct Fake {
        world: Rc<RefCell<World>>,
        left: RefCell<usize>,
        /// Next time in quarters of a second, and the end. The time it began.
        playing: RefCell<Option<(i64, i64, i64)>>,
        ended: RefCell<bool>,
    }

    /// Without zeros, which would look like the start of a unit.
    fn number(id: u32) -> [u8; 4] {
        [21, 14, 7, 0].map(|shift| (id >> shift) as u8 | 0x80)
    }

    /// Every picture has its number in it, and a size of its own.
    fn unit(id: u32) -> Vec<u8> {
        [&[0x41][..], &number(id), &vec![1; (id.wrapping_mul(2_654_435_761) >> 25) as usize]].concat()
    }

    /// The time runs a little fast within a file, as on the real cameras.
    fn picture(quarter: i64, start: i64, late: i64) -> Frame {
        let id = quarter - T * 4;
        let fast = if late != 0 { (id - late).rem_euclid(240) * 8_000 } else { 0 };
        Frame {
            kind: Kind::Video,
            codec: Codec::H264,
            data: [&[0, 0, 0, 1][..], &unit(id as u32)].concat(),
            keyframe: quarter % 8 == 0,
            pts_us: ((quarter - start) * SECOND / 4) as u64,
            captured_us: quarter * SECOND / 4 + fast,
            sample_rate: 0,
            channels: 0,
        }
    }

    impl Fake {
        fn wear(&self) -> Result<()> {
            let mut left = self.left.borrow_mut();
            if *left == 0 {
                return Err(Error::Closed);
            }
            *left -= 1;
            Ok(())
        }
    }

    impl Card for Fake {
        fn recordings(&self, from: i64, to: i64) -> Result<Vec<Recording>> {
            let world = self.world.borrow();
            let part = |m: &i64| Recording { start: m * 60 + T, end: m * 60 + T + 60 };
            Ok(world.minutes.iter().map(part).filter(|r| r.start < to && r.end > from).collect())
        }
        fn start_playback(&self, from: i64, to: i64) -> Result<()> {
            let mut world = self.world.borrow_mut();
            if world.busy > 0 {
                world.busy -= 1;
                return Err(Error::Io(PLAYBACK_BUSY.into()));
            }
            *self.ended.borrow_mut() = false;
            world.plays.push(from - T);
            // Starts late, with a keyframe.
            let start = (from + 3) / 2 * 8;
            *self.playing.borrow_mut() = Some((start, to * 4, start));
            Ok(())
        }
        fn next_frame(&self, _: Duration) -> Result<Frame> {
            self.wear()?;
            let mut playing = self.playing.borrow_mut();
            let Some((next, to, start)) = playing.as_mut() else { return Err(Error::Closed) };
            let world = self.world.borrow();
            let minute = |quarter: i64| (quarter.div_euclid(4) - T).div_euclid(60);
            while *next < *to && !world.minutes.contains(&minute(*next)) {
                *next += 1;
            }
            let silent = world.unread.contains(&minute(*next)) || world.silent_at == Some(*next - T * 4);
            if *next >= *to || silent {
                *self.ended.borrow_mut() = true;
                drop(world);
                if silent {
                    self.world.borrow_mut().silent_at = None;
                }
                return Err(Error::Closed);
            }
            *next += 1;
            let id = *next - 1 - T * 4;
            drop(world);
            let mut world = self.world.borrow_mut();
            if let Some(at) = world.lost.iter().position(|l| *l == id) {
                world.lost.remove(at);
                drop((world, playing));
                return self.next_frame(Duration::ZERO);
            }
            Ok(picture(*next - 1, *start, world.late))
        }
        fn playback_ended(&self) -> bool {
            *self.ended.borrow()
        }
        fn stop_playback(&self) {}
        fn close(&self) {}
    }

    #[derive(Default)]
    struct Kept {
        frames: Vec<Frame>,
        reached: i64,
        cancel_at: Option<(usize, Rc<AtomicBool>)>,
    }

    impl Sink for Kept {
        fn frame(&mut self, frame: Frame) -> bool {
            self.frames.push(frame);
            if let Some((_, cancel)) = self.cancel_at.as_ref().filter(|(n, _)| *n <= self.frames.len()) {
                cancel.store(true, Ordering::SeqCst);
            }
            true
        }
        fn reached(&mut self, at: i64) {
            self.reached = at;
        }
    }

    impl Kept {
        fn ids(&self) -> Vec<i64> {
            let id = |f: &Frame| last_unit(&f.data)[1..5].iter().fold(0, |n, b| n << 7 | i64::from(b & 0x7f));
            self.frames.iter().map(id).collect()
        }

        /// The first and last picture, in seconds after T.
        fn span(&self) -> (f64, f64) {
            let ids = self.ids();
            (ids[0] as f64 / 4.0, *ids.last().unwrap() as f64 / 4.0)
        }

        /// Every picture once, and time goes on evenly.
        fn is_seamless(&self) -> bool {
            self.frames[0].keyframe
                && self.ids().windows(2).all(|w| w[1] == w[0] + 1)
                && self.frames.windows(2).all(|w| (200_000..=300_000).contains(&(w[1].pts_us - w[0].pts_us)))
        }
    }

    fn save(world: World, from: f64, to: f64) -> (Done<usize>, Kept, World) {
        save_with(world, from, to, Kept::default(), &AtomicBool::new(false))
    }

    fn save_with(world: World, from: f64, to: f64, mut kept: Kept, cancel: &AtomicBool) -> (Done<usize>, Kept, World) {
        let world = Rc::new(RefCell::new(world));
        let mut connect = || -> Result<Box<dyn Card>> {
            let mut now = world.borrow_mut();
            now.connections += 1;
            let left = now.breaks.pop_front().unwrap_or(usize::MAX);
            Ok(Box::new(Fake {
                world: world.clone(),
                left: left.into(),
                playing: None.into(),
                ended: false.into(),
            }))
        };
        let us = |s: f64| T * SECOND + (s * 1e6) as i64;
        let pause = Duration::ZERO;
        let done = run(Job { connect: &mut connect, cancel, sink: &mut kept, from: us(from), to: us(to), pause });
        let world = world.take();
        (done, kept, world)
    }

    #[test]
    fn playback_goes_on_after_every_break() {
        let world = World { minutes: vec![0, 1, 2], breaks: [9, 9, 9, 100, 1, 150, 70, 5].into(), busy: 3, ..World::default() };
        let (done, kept, world) = save(world, 21.0, 160.0);
        assert_eq!((done, kept.span()), (Ok(0), (20.0, 159.75)));
        assert!(kept.is_seamless());
        assert_eq!(world.connections, 9);
    }

    /// As on the real cameras: files begin late, and time goes back with each.
    #[test]
    fn joins_by_picture_and_not_by_time() {
        for late in [8, 16, -208] {
            let world = World {
                minutes: vec![0, 1, 2, 3],
                breaks: [300, 41, 260, 90].into(),
                late,
                ..World::default()
            };
            let (done, kept, _) = save(world, 30.0, 200.0);
            assert_eq!(done, Ok(0));
            assert!(kept.is_seamless(), "{late}");
            let (first, last) = kept.span();
            assert!((24.0..=30.0).contains(&first) && last >= 197.0, "{late} {first} {last}");
        }
    }

    #[test]
    fn lost_footage_is_fetched_again() {
        let world = World { minutes: vec![0, 1], lost: vec![101, 102, 103, 300, 301], ..World::default() };
        let (done, kept, world) = save(world, 0.0, 110.0);
        assert_eq!((done, kept.span()), (Ok(0), (0.0, 109.75)));
        assert!(kept.is_seamless());
        assert_eq!(world.plays.len(), 3);
        // What isn't there the second time either is a pause.
        let world = World { minutes: vec![0], lost: vec![100, 101, 102, 100, 101, 102], ..World::default() };
        let (done, kept, _) = save(world, 0.0, 50.0);
        assert_eq!((done, kept.ids().len()), (Ok(0), 197));
    }

    #[test]
    fn silence_is_not_the_end() {
        let world = World { minutes: vec![0, 1], silent_at: Some(170), ..World::default() };
        let (done, kept, _) = save(world, 0.0, 110.0);
        assert_eq!((done, kept.span()), (Ok(0), (0.0, 109.75)));
        assert!(kept.is_seamless());
        // A minute that never comes is left out, and said so.
        let world = World { minutes: vec![0, 1, 2], unread: vec![1], ..World::default() };
        let (done, kept, _) = save(world, 0.0, 170.0);
        assert_eq!((done, kept.span()), (Ok(1), (0.0, 169.75)));
    }

    #[test]
    fn pauses_in_the_footage_are_cut_out() {
        let world = World { minutes: vec![0, 5], ..World::default() };
        let (done, kept, _) = save(world, 0.0, 360.0);
        assert_eq!((done, kept.span()), (Ok(0), (0.0, 359.75)));
        assert_eq!(kept.frames.len(), 480);
    }

    #[test]
    fn gives_up_when_nothing_comes_any_more() {
        let world = World { minutes: vec![0, 1], breaks: [vec![50], vec![0; 40]].concat().into(), ..World::default() };
        let (done, kept, world) = save(world, 0.0, 100.0);
        assert!(matches!(done, Err(Stop::Failed(_))));
        assert!(!kept.frames.is_empty());
        assert_eq!(world.connections, TRIES);
    }

    #[test]
    fn stops_when_told_to() {
        let cancel = Rc::new(AtomicBool::new(false));
        let kept = Kept { cancel_at: Some((30, cancel.clone())), ..Kept::default() };
        let world = World { minutes: vec![0, 1], ..World::default() };
        let (done, kept, _) = save_with(world, 0.0, 100.0, kept, &cancel);
        assert_eq!((done, kept.frames.len()), (Err(Stop::Cancelled), 30));
    }

    #[test]
    fn nothing_recorded_is_said_so() {
        let (done, _, _) = save(World { minutes: vec![9], ..World::default() }, 0.0, 100.0);
        assert_eq!(done, Err(Stop::Failed(NO_RECORDING.to_string())));
    }
}
