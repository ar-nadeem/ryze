//! Footage on the camera's SD card. The commands were worked out from the Wyze
//! app.

use super::audio::is_audio_id;
use super::camera::{Camera, REPLY_TIMEOUT};
use super::control::{Control, OPTIONAL_TIMEOUT};
use crate::transport::{Error, Packet, Result};
use std::time::Duration;

/// `[1 = start, 2 = stop] [1 = video] [Unix seconds: 4]`
const REPLAY: u16 = 10150;
/// `[1] [1 = by minute] [Unix seconds: 4] [minutes: 2]`
const GET_MINUTES: u16 = 10350;
const GET_RANGE: u16 = 10352;

/// Texts of the `Error::Io` errors that the camera's answers turn into.
pub const NO_SD_CARD: &str = "The camera has no SD card";
pub const PLAYBACK_BUSY: &str = "This camera's SD card is in use by another viewer";
pub const NO_RECORDING: &str = "Nothing was recorded at this time";

/// The longest window the app asks for at once.
const WINDOW_MINUTES: i64 = 720;
/// Keeps one listing to 62 requests.
const MAX_SPAN: i64 = 31 * 24 * 3600;
/// The camera may need a while to find the recording.
const FIRST_FRAME_WAIT: Duration = Duration::from_secs(15);
/// A recording is over when nothing of it has come for this long.
const IDLE_WAIT: Duration = Duration::from_secs(10);

/// A stretch of footage in Unix seconds. Cameras report it by the minute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recording {
    pub start: i64,
    pub end: i64,
}

impl Camera {
    /// Lists the footage between two times (Unix seconds, 31 days at most).
    pub fn recordings(&self, start: i64, end: i64) -> Result<Vec<Recording>> {
        self.check_playback()?;
        if start <= 0 || end <= start || end > i64::from(u32::MAX) || end - start > MAX_SPAN {
            return Err(Error::Io("the time range is not valid".into()));
        }
        let mut all = Vec::new();
        // The app asks for windows that start on the hour.
        let mut from = start - start % 3600;
        while from < end {
            let minutes = WINDOW_MINUTES.min((end - from + 59) / 60);
            // Requests are resent, so a late answer about the window before
            // can arrive now. Its start time tells it apart.
            let accept = |p: &[u8]| {
                p.len() < 11 || p[0] != 1 || {
                    let got = le32(p, 3);
                    got > from - 3600 && got < from + minutes * 60
                }
            };
            let payload = minutes_payload(from, minutes);
            let reply =
                self.request_matching(GET_MINUTES, GET_MINUTES + 1, &payload, &accept, REPLY_TIMEOUT)?;
            for r in parse_minutes(&reply)? {
                let r = Recording { start: r.start.max(start), end: r.end.min(end) };
                if r.start < r.end {
                    append(&mut all, r);
                }
            }
            from += WINDOW_MINUTES * 60;
        }
        Ok(all)
    }

    /// First and last moment on the card.
    pub fn recording_range(&self) -> Result<Recording> {
        self.check_playback()?;
        parse_range(&self.request(GET_RANGE, GET_RANGE + 1, &[], OPTIONAL_TIMEOUT)?)
    }

    /// Plays footage from `start`, and until `end` if there is one (Unix
    /// seconds). [`next_frame`](Self::next_frame) then returns recorded frames,
    /// with time starting over and pauses in the footage cut out, until it
    /// returns `Error::Closed` with [`playback_ended`](Self::playback_ended) true.
    ///
    /// Use a separate connection for this: the camera keeps sending live video
    /// too, and going back to live on the same one is untested. Calling it
    /// again jumps to another time. The app stays 70 s behind the present.
    pub fn start_playback(&self, start: i64, end: Option<i64>) -> Result<()> {
        self.check_playback()?;
        let valid = 1..=i64::from(u32::MAX);
        if !valid.contains(&start) || end.is_some_and(|e| e <= start) {
            return Err(Error::Io("the time range is not valid".into()));
        }
        // Set first: closing must send the stop even when the reply is lost.
        let left_at = self.with_playback(|p| p.and_then(|p| p.position()));
        self.set_playback(Some(Playback::new(start, end, left_at)));
        let payload = replay_payload(true, start);
        let reply = self
            .keeping_frames(|| self.request(REPLAY, REPLAY + 1, &payload, REPLY_TIMEOUT))?;
        parse_replay(&reply)
    }

    /// Frees the SD card for other viewers. Does nothing without a playback.
    pub fn stop_playback(&self) -> Result<()> {
        let Some((cmd, payload)) = self.with_playback(|p| p.map(|p| p.stop_command())) else {
            return Ok(());
        };
        let result = self.request(cmd, cmd + 1, &payload, Playback::STOP_TIMEOUT);
        self.set_playback(None);
        match result {
            Ok(_) | Err(Error::Timeout) => Ok(()),
            Err(e) => Err(e),
        }
    }


    /// True once the recording has been played to its end.
    pub fn playback_ended(&self) -> bool {
        self.with_playback(|p| p.is_some_and(|p| p.ended))
    }

    fn check_playback(&self) -> Result<()> {
        if Control::Playback.supports(self.model()) {
            Ok(())
        } else {
            Err(Error::Unsupported("playing from the SD card"))
        }
    }
}

fn le32(p: &[u8], at: usize) -> i64 {
    p.get(at..at + 4)
        .and_then(|b| b.try_into().ok())
        .map_or(0, |b| i64::from(u32::from_le_bytes(b)))
}

fn le16(p: &[u8], at: usize) -> usize {
    p.get(at..at + 2)
        .and_then(|b| b.try_into().ok())
        .map_or(0, |b| usize::from(u16::from_le_bytes(b)))
}

fn minutes_payload(start: i64, minutes: i64) -> Vec<u8> {
    let mut p = vec![1, 1];
    p.extend_from_slice(&(start as u32).to_le_bytes());
    p.extend_from_slice(&(minutes as u16).to_le_bytes());
    p
}

/// `[status] [1 = by minute] [has card] [start: 4] [minutes: 2] [size: 2]`
/// and a bitmap whose lowest bit is the first minute.
fn parse_minutes(p: &[u8]) -> Result<Vec<Recording>> {
    match p.first() {
        Some(1) => {}
        Some(2) => return Err(Error::Io(NO_SD_CARD.into())),
        _ => return Err(Error::Protocol("the list of recordings was refused".into())),
    }
    // Seen on a Cam v4, most likely one without a card.
    if p == [1, 1, 2] {
        return Err(Error::Io(NO_SD_CARD.into()));
    }
    if p.len() < 11 || p[1] != 1 {
        let head = &p[..p.len().min(11)];
        return Err(Error::Protocol(format!(
            "the list of recordings is not readable ({} bytes: {head:02x?})",
            p.len()
        )));
    }
    let start = le32(p, 3);
    let minutes = le16(p, 7);
    let bitmap = p
        .get(11..11 + le16(p, 9))
        .ok_or_else(|| Error::Protocol("the list of recordings is cut short".into()))?;
    let mut all = Vec::new();
    for i in 0..minutes.min(bitmap.len() * 8) {
        if bitmap[i / 8] >> (i % 8) & 1 == 1 {
            let t = start + i as i64 * 60;
            append(&mut all, Recording { start: t, end: t + 60 });
        }
    }
    Ok(all)
}

/// Joins `r` to the last stretch when they touch.
fn append(all: &mut Vec<Recording>, r: Recording) {
    match all.last_mut() {
        Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
        _ => all.push(r),
    }
}

fn parse_range(p: &[u8]) -> Result<Recording> {
    if p.len() < 9 {
        return Err(Error::Protocol(format!("recording range reply has {} bytes", p.len())));
    }
    Ok(Recording { start: le32(p, 1), end: le32(p, 5) })
}

fn replay_payload(start: bool, at: i64) -> Vec<u8> {
    let mut p = vec![if start { 1 } else { 2 }, 1];
    p.extend_from_slice(&(at as u32).to_le_bytes());
    p
}

fn parse_replay(p: &[u8]) -> Result<()> {
    let problem = match p.first() {
        Some(1) => return Ok(()),
        Some(2) => PLAYBACK_BUSY,
        Some(3) => NO_SD_CARD,
        Some(4) => NO_RECORDING,
        _ => return Err(Error::Protocol("playback was refused".into())),
    };
    Err(Error::Io(problem.into()))
}

/// Picks the recorded frames out of everything the camera sends.
pub(super) struct Playback {
    start: i64,
    end: Option<i64>,
    clock: Clock,
    /// Where the playback before this one was, in microseconds.
    left_at: Option<i64>,
    /// The first recorded keyframe has arrived.
    running: bool,
    /// Time spent waiting since the last recorded frame.
    idle: Duration,
    ended: bool,
}

impl Playback {
    /// Short, because closing the session may be all that is left to do.
    pub(super) const STOP_TIMEOUT: Duration = Duration::from_secs(1);

    fn new(start: i64, end: Option<i64>, left_at: Option<i64>) -> Self {
        Self {
            start,
            end,
            left_at,
            clock: Clock::default(),
            running: false,
            idle: Duration::ZERO,
            ended: false,
        }
    }

    pub(super) fn stop_command(&self) -> (u16, Vec<u8>) {
        (REPLAY, replay_payload(false, self.start))
    }

    fn position(&self) -> Option<i64> {
        self.clock.started.then_some(self.clock.last).or(self.left_at)
    }

    /// After a jump, frames from the old place may still arrive.
    fn is_left_over(&self, at: i64) -> bool {
        let near = |place: i64| at.abs_diff(place) <= MAX_GAP_US.unsigned_abs();
        !self.running
            && self.left_at.is_some_and(near)
            && !near(self.start.saturating_mul(1_000_000))
    }

    /// Counts time in which no recorded frame came.
    pub(super) fn waited(&mut self, time: Duration) {
        self.idle += time;
        self.ended |= self.idle >= if self.running { IDLE_WAIT } else { FIRST_FRAME_WAIT };
    }

    /// Whether the packet belongs to the recording. Sets its timestamp to the
    /// recording's own timeline.
    pub(super) fn accept(&mut self, packet: &mut Packet) -> bool {
        let accepted = self.place(packet);
        if accepted {
            self.idle = Duration::ZERO;
        }
        accepted
    }

    fn place(&mut self, packet: &mut Packet) -> bool {
        let at = packet.unix_micro;
        // Only video is marked as recorded. Sound is matched by its time.
        if is_audio_id(packet.codec) {
            let Some(us) = self.clock.audio(at).filter(|_| self.running) else {
                return false;
            };
            packet.timestamp = (us * i64::from(packet.sample_rate) / 1_000_000) as u32;
            return true;
        }
        if !packet.playback || !(self.running || packet.is_keyframe) {
            return false;
        }
        if self.is_left_over(at) {
            return false;
        }
        if self.end.is_some_and(|end| at >= end.saturating_mul(1_000_000)) {
            self.ended = true;
            return false;
        }
        self.running = true;
        packet.timestamp = (self.clock.video(at) * 90000 / 1_000_000) as u32;
        true
    }
}

/// A longer pause between frames is a gap in the footage.
const MAX_GAP_US: i64 = 5_000_000;
/// What is left of a gap.
const GAP_FRAME_US: i64 = 50_000;
/// Sound further away from the picture is not of this recording.
const MAX_DRIFT_US: i64 = 2_000_000;

/// Turns recording times into one timeline that starts at zero, without gaps.
#[derive(Default)]
struct Clock {
    started: bool,
    /// Recording time of zero.
    base: i64,
    /// Recording time of the last picture.
    last: i64,
}

impl Clock {
    fn video(&mut self, us: i64) -> i64 {
        if self.started {
            let step = us - self.last;
            if !(0..=MAX_GAP_US).contains(&step) {
                self.base += step - GAP_FRAME_US;
            }
        } else {
            self.started = true;
            self.base = us;
        }
        self.last = us;
        us - self.base
    }

    fn audio(&self, us: i64) -> Option<i64> {
        let near = (us - self.last).abs() <= MAX_DRIFT_US;
        (near && us >= self.base).then(|| us - self.base)
    }
}

#[cfg(test)]
pub(super) mod testing {
    use super::super::hl;
    use super::*;

    pub fn start_frame(at: i64) -> Vec<u8> {
        hl::build(REPLAY, &replay_payload(true, at))
    }

    pub fn stop_frame(at: i64) -> Vec<u8> {
        hl::build(REPLAY, &replay_payload(false, at))
    }

    pub fn minutes_frame(at: i64, minutes: i64) -> Vec<u8> {
        hl::build(GET_MINUTES, &minutes_payload(at, minutes))
    }

    pub fn parse_minutes(p: &[u8]) -> Result<Vec<Recording>> {
        super::parse_minutes(p)
    }
}
