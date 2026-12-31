//! A signed-in camera session.

use super::audio::{self, Codec, id};
use super::auth::{self, BaseStation};
use super::control::{self, Support};
use super::frame::{Frame, Kind};
use super::playback::Playback;
use super::speaker::Speaker;
use super::{hl, nal};
use crate::transport::{Error, Packet, Result, Target, Transport};
use serde_json::Value;
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub(super) const REPLY_TIMEOUT: Duration = Duration::from_secs(5);
/// A camera behind a base station first has to wake up.
const WAKE_TIMEOUT: Duration = Duration::from_secs(20);
/// Frames already on their way when the resolution is set still have the old,
/// small size. They are skipped for this long.
const STALE_SIZE: Duration = Duration::from_secs(3);
/// Frames kept while a stream starts, some 15 seconds of them.
const MAX_EARLY: usize = 1000;


#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Quality {
    /// The best the model has, up to 2K.
    Highest,
    /// 720p.
    Balanced,
    /// 360p.
    Low,
}

/// Settings for [`Camera::open_with`].
#[derive(Clone)]
pub struct Options {
    /// Off: sound from the camera is dropped, and there is no speaker.
    pub audio: bool,
    /// For battery cameras behind a base station.
    pub base: Option<BaseStation>,
}

impl Default for Options {
    fn default() -> Self {
        Self { audio: true, base: None }
    }
}

/// A connection to one camera. Clones share it, and it closes when the last
/// one is dropped or when [`close`](Self::close) is called.
#[derive(Clone)]
pub struct Camera(Arc<Session>);

struct Session {
    link: Box<dyn Transport>,
    model: String,
    options: Options,
    sign_in: Option<Value>,
    has_audio: bool,
    closed: AtomicBool,
    /// Commands that wait for a reply. Replies are told apart by command id
    /// only, so each id can be in use once.
    in_flight: Mutex<HashSet<u16>>,
    landed: Condvar,
    stream: Mutex<Stream>,
    /// Frames that came while a start was being answered. Held while reading
    /// from the link, so that frames stay in order.
    early: Mutex<VecDeque<Packet>>,
    speaker: Mutex<Option<Speaker>>,
    /// Held while the speaker connects, so that only one thread does it.
    speaker_start: Mutex<()>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

pub(super) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// State of the picture and sound that come in.
struct Stream {
    /// `None` until a keyframe with parameter sets has arrived.
    running: bool,
    skip_small_until: Option<Instant>,
    clock: Clock,
    playback: Option<Playback>,
    /// Recorded pictures may still be on their way after a playback.
    replayed: bool,
    /// Sound format of the camera, which its speaker takes as well.
    heard: Option<(u8, u32, u8)>,
}

impl Camera {
    /// Signs in over a connected link. The link is closed if that fails.
    pub fn open(link: Box<dyn Transport>, target: &Target) -> Result<Self> {
        Self::open_with(link, target, Options::default())
    }

    /// With [`Options::base`], `target` is still the camera; the link must have
    /// been dialled with the base station's address, `enr` and `mac`.
    pub fn open_with(link: Box<dyn Transport>, target: &Target, options: Options) -> Result<Self> {
        let base = options.base.as_ref();
        let sign_in = link
            .av_client_start(REPLY_TIMEOUT)
            .and_then(|()| sign_in(link.as_ref(), target, base))
            .inspect_err(|_| link.close())?;
        Ok(Self(Arc::new(Session {
            has_audio: options.audio && auth::advertises_audio(sign_in.as_ref()),
            link,
            model: target.model.clone(),
            options,
            sign_in,
            closed: AtomicBool::new(false),
            in_flight: Mutex::default(),
            landed: Condvar::new(),
            stream: Mutex::new(Stream {
                running: false,
                skip_small_until: None,
                clock: Clock::default(),
                playback: None,
                replayed: false,
                heard: None,
            }),
            early: Mutex::default(),
            speaker: Mutex::default(),
            speaker_start: Mutex::default(),
        })))
    }

    pub fn model(&self) -> &str {
        &self.0.model
    }

    /// The camera announces sound. Some do and never send any.
    pub fn has_audio(&self) -> bool {
        self.0.has_audio
    }

    /// The camera can play sound sent to it.
    pub fn has_speaker(&self) -> bool {
        self.0.options.audio && self.0.link.has_two_way_audio()
    }

    /// What the camera said about itself when signing in (`cameraInfo`), such
    /// as firmware and network details. Holds the camera's MAC address.
    pub fn info(&self) -> Option<&Value> {
        self.0.sign_in.as_ref()?.get("cameraInfo")
    }

    /// The camera's own verdict on the sign-in. "1" is success. Other values
    /// don't stop the session, because their meaning isn't certain; they help
    /// to explain why no picture arrives.
    pub fn sign_in_code(&self) -> Option<&str> {
        self.0.sign_in.as_ref()?.get("connectionRes")?.as_str()
    }

    pub fn remote_addr(&self) -> std::net::SocketAddr {
        self.0.link.remote_addr()
    }

    pub fn is_closed(&self) -> bool {
        self.0.closed.load(Ordering::SeqCst)
    }

    /// Ends the session and wakes every waiting call. Takes up to a second
    /// when the speaker or SD card playback has to be released.
    pub fn close(&self) {
        self.0.close();
    }

    /// Asks for live video. Frames then come from [`next_frame`](Self::next_frame).
    ///
    /// The camera streams from the moment it is signed in to, so a missing
    /// answer here is not an error, and some models never give one.
    pub fn start_live(&self, quality: Quality) -> Result<()> {
        self.stop_playback()?;
        {
            let mut s = lock(&self.0.stream);
            s.running = false;
            s.skip_small_until =
                (quality != Quality::Low).then(|| Instant::now() + REPLY_TIMEOUT + STALE_SIZE);
        }
        let result = match self.keeping_frames(|| self.set_quality(quality)) {
            Err(Error::Timeout) => Ok(()),
            other => other,
        };
        let mut s = lock(&self.0.stream);
        if s.skip_small_until.is_some() {
            s.skip_small_until = Some(Instant::now() + STALE_SIZE);
        }
        result
    }

    /// Runs `start` while collecting the frames that arrive. The link only
    /// holds the last hundred, and the first one matters most.
    pub(super) fn keeping_frames<T>(&self, start: impl FnOnce() -> T) -> T {
        const PAUSE: Duration = Duration::from_millis(20);
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    // When it is taken, another thread is reading the frames.
                    let kept = self.0.early.try_lock().is_ok_and(|mut early| {
                        early.len() < MAX_EARLY
                            && match self.0.link.recv_frame(PAUSE) {
                                Ok(packet) => {
                                    early.push_back(packet);
                                    true
                                }
                                Err(e) => e == Error::Timeout,
                            }
                    });
                    if !kept {
                        std::thread::sleep(PAUSE);
                    }
                }
            });
            let _done = SetOnDrop(&done);
            start()
        })
    }

    fn recv(&self, timeout: Duration) -> Result<Packet> {
        let mut early = lock(&self.0.early);
        match early.pop_front() {
            Some(packet) => Ok(packet),
            None => self.0.link.recv_frame(timeout),
        }
    }

    /// Changes the quality of a running stream. The picture goes on; the new
    /// size starts with a keyframe.
    pub fn set_quality(&self, quality: Quality) -> Result<()> {
        // WYZEC1 never answers and drops the link about 2 s later. It has one
        // size anyway.
        if let Some(command) = control::resolution(&self.0.model, quality) {
            self.request(command.0, command.0 + 1, &command.1, REPLY_TIMEOUT)?;
        }
        Ok(())
    }

    /// The next picture or piece of sound. Video starts with a keyframe that
    /// carries its parameter sets. Read from one thread only.
    ///
    /// `Error::Timeout` leaves the session usable. `Error::Closed` ends it, or
    /// ends the recording if [`playback_ended`](Self::playback_ended) is true.
    pub fn next_frame(&self, timeout: Duration) -> Result<Frame> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.is_closed() || self.playback_ended() {
                return Err(Error::Closed);
            }
            let asked = Instant::now();
            let left = deadline.saturating_duration_since(asked);
            let frame = match self.recv(left) {
                Ok(packet) => self.read(packet),
                Err(Error::Timeout) => None,
                Err(e) => return Err(e),
            };
            if let Some(frame) = frame {
                return Ok(frame);
            }
            // A recording ends without a word from the camera.
            self.with_playback(|p| p.map(|p| p.waited(asked.elapsed())));
            if left.is_zero() && !self.playback_ended() {
                return Err(Error::Timeout);
            }
        }
    }

    fn read(&self, mut packet: Packet) -> Option<Frame> {
        let mut guard = lock(&self.0.stream);
        let s = &mut *guard;
        if let Some(playback) = &mut s.playback
            && !playback.accept(&mut packet)
        {
            return None;
        }
        if s.playback.is_none() && s.replayed && packet.playback {
            return None;
        }
        // Cam v3 without DTLS calls its sound G.726 at 8 kHz, but sends A-law at
        // 16 kHz: 640 bytes every 40 ms.
        let mislabelled = packet.codec == audio::id::G726 && self.0.model == "WYZE_CAKP2JFUS";
        if mislabelled {
            packet.codec = audio::id::PCM_ALAW;
        }
        let codec = Codec::from_id(packet.codec)?;
        if packet.payload.is_empty() || (!codec.is_video() && !self.0.options.audio) {
            return None;
        }

        let recorded = s.playback.is_some();
        let pts_us = s.clock.update(&packet, codec.is_video(), recorded);
        if !codec.is_video() {
            // Only now, because the clock counts in the announced rate.
            let rate = if mislabelled { 16000 } else { packet.sample_rate };
            if !recorded {
                s.heard = Some((packet.codec, rate, packet.channels));
            }
            let header = if codec == Codec::Aac { audio::adts_header_len(&packet.payload) } else { 0 };
            packet.payload.drain(..header);
            if packet.payload.is_empty() {
                return None;
            }
            return Some(Frame {
                kind: Kind::Audio,
                codec,
                data: packet.payload,
                keyframe: true,
                pts_us,
                captured_us: packet.unix_micro,
                sample_rate: if codec == Codec::Opus { 48000 } else { rate },
                channels: packet.channels,
            });
        }

        let keyframe = if codec == Codec::Mjpeg {
            s.running = true;
            true
        } else {
            let summary = nal::summarize(&packet.payload, codec == Codec::H265);
            if !s.running {
                if !summary.starts_stream {
                    return None;
                }
                let small = summary.height.is_some_and(|h| h <= 360);
                if small && !recorded && s.skip_small_until.is_some_and(|t| Instant::now() < t) {
                    return None;
                }
                s.running = true;
            }
            summary.key
        };
        Some(Frame {
            kind: Kind::Video,
            codec,
            data: packet.payload,
            keyframe,
            pts_us,
            captured_us: packet.unix_micro,
            sample_rate: 0,
            channels: 0,
        })
    }

    /// Whether this model takes a command. See [`Support`].
    pub fn support(&self, control: control::Control) -> Support {
        control.support(&self.0.model)
    }

    /// Sends a command without waiting for an answer.
    pub fn send_command(&self, cmd: u16, payload: &[u8]) -> Result<()> {
        if self.is_closed() {
            return Err(Error::Closed);
        }
        self.0.link.send(&hl::build(cmd, payload))
    }

    /// Sends a command and returns the payload of the `reply` command. A
    /// second request with the same id waits for the first to end.
    pub fn request(&self, cmd: u16, reply: u16, payload: &[u8], timeout: Duration) -> Result<Vec<u8>> {
        if self.is_closed() {
            return Err(Error::Closed);
        }
        self.0.request(cmd, reply, payload, &|_| true, timeout)
    }

    /// Like [`request`](Self::request), but only takes a reply whose payload
    /// `accept` likes.
    pub(super) fn request_matching(
        &self,
        cmd: u16,
        reply: u16,
        payload: &[u8],
        accept: &(dyn Fn(&[u8]) -> bool + Sync),
        timeout: Duration,
    ) -> Result<Vec<u8>> {
        if self.is_closed() {
            return Err(Error::Closed);
        }
        self.0.request(cmd, reply, payload, accept, timeout)
    }

    pub(super) fn link(&self) -> &dyn Transport {
        self.0.link.as_ref()
    }

    pub(super) fn speaker(&self) -> (&Mutex<Option<Speaker>>, &Mutex<()>) {
        (&self.0.speaker, &self.0.speaker_start)
    }

    /// Codec id, sample rate and channels of the camera's sound.
    pub(super) fn heard(&self) -> Option<(u8, u32, u8)> {
        lock(&self.0.stream).heard
    }

    /// Switches between live video and a recording. Time starts again.
    pub(super) fn set_playback(&self, playback: Option<Playback>) {
        let mut s = lock(&self.0.stream);
        s.replayed |= s.playback.is_some();
        s.playback = playback;
        s.running = false;
        s.skip_small_until = None;
        s.clock = Clock::default();
    }

    pub(super) fn with_playback<T>(&self, f: impl FnOnce(Option<&mut Playback>) -> T) -> T {
        f(lock(&self.0.stream).playback.as_mut())
    }
}

impl Session {
    fn request(
        &self,
        cmd: u16,
        reply: u16,
        payload: &[u8],
        accept: &(dyn Fn(&[u8]) -> bool + Sync),
        timeout: Duration,
    ) -> Result<Vec<u8>> {
        let mut busy = lock(&self.in_flight);
        let deadline = Instant::now() + timeout;
        while busy.contains(&cmd) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout);
            }
            busy = self.landed.wait_timeout(busy, left).unwrap_or_else(PoisonError::into_inner).0;
        }
        busy.insert(cmd);
        drop(busy);

        let matches = |data: &[u8]| {
            hl::extract(data).and_then(hl::parse).is_some_and(|(c, p)| c == reply && accept(p))
        };
        let result = self.link.request(&hl::build(cmd, payload), &matches, timeout);

        lock(&self.in_flight).remove(&cmd);
        self.landed.notify_all();
        let data = result?;
        hl::payload(&data)
            .map(<[u8]>::to_vec)
            .ok_or_else(|| Error::Protocol(format!("reply to command {cmd} is not readable")))
    }

    fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        if self.link.speaker_ready() {
            let _ = self.link.send(&Speaker::off());
            let _ = self.link.stop_speaker();
        }
        // The camera serves its SD card to one viewer at a time.
        let playing = lock(&self.stream).playback.as_ref().map(Playback::stop_command);
        if let Some((cmd, payload)) = playing {
            let _ = self.request(cmd, cmd + 1, &payload, &|_| true, Playback::STOP_TIMEOUT);
        }
        self.link.close();
    }
}

fn sign_in(link: &dyn Transport, target: &Target, base: Option<&BaseStation>) -> Result<Option<Value>> {
    let challenge = |data: &[u8]| hl::extract(data).and_then(auth::parse_challenge);
    let asleep = |data: &[u8]| challenge(data).is_none_or(|(status, _)| status == 0);
    // The base station answers with an empty challenge until the camera is up.
    let matches = |data: &[u8]| {
        hl::is_reply(data, auth::K_CHALLENGE) && (base.is_none() || !asleep(data))
    };
    let timeout = if base.is_some() { WAKE_TIMEOUT } else { REPLY_TIMEOUT };
    let reply = link.request(&auth::auth_request(&target.mac, base), &matches, timeout)?;
    let (status, challenge) =
        challenge(&reply).ok_or_else(|| Error::Protocol("the sign-in challenge is too short".into()))?;

    let mut session = [0; 4];
    getrandom::fill(&mut session).map_err(|e| Error::Io(e.to_string()))?;
    let response = auth::challenge_response(&challenge, status, &target.enr, base, session);
    let matches = |data: &[u8]| hl::is_reply(data, auth::K_AUTH_RESULT);
    let reply = link.request(&response, &matches, REPLY_TIMEOUT)?;
    Ok(hl::extract(&reply).and_then(auth::parse_auth_result))
}

/// Ends the collecting even when the start panics.
struct SetOnDrop<'a>(&'a AtomicBool);

impl Drop for SetOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Puts video and sound on one timeline that never goes back.
#[derive(Default)]
struct Clock {
    video: Track,
    audio: Track,
    /// Capture time of the first packet of either kind.
    first_us: i64,
}

#[derive(Default)]
struct Track {
    started: bool,
    rate: u32,
    /// Position at `ticks` zero, in microseconds.
    base_us: u64,
    ticks: u64,
    last: u32,
}

/// Leaves room for a track that turns out to start before the other one.
const CLOCK_START_US: u64 = 2_000_000;

impl Clock {
    fn update(&mut self, packet: &Packet, video: bool, recorded: bool) -> u64 {
        let rate = if video { 90000 } else { packet.sample_rate.max(1) };
        if self.first_us == 0 {
            self.first_us = packet.unix_micro;
        }
        // Timestamps of a live track start at zero with its first packet, so
        // the capture times tell how far apart the two tracks started. Those
        // of a recording already share a timeline.
        let offset = if recorded { 0 } else { packet.unix_micro.saturating_sub(self.first_us) };
        let track = if video { &mut self.video } else { &mut self.audio };
        if !track.started {
            let start = CLOCK_START_US.checked_add_signed(offset);
            let start = start.filter(|s| *s <= 2 * CLOCK_START_US).unwrap_or(CLOCK_START_US);
            *track = Track { started: true, rate, base_us: start, ticks: 0, last: 0 };
            // Frames before this one may have been read by an earlier stream.
            if recorded {
                track.ticks = u64::from(packet.timestamp);
            }
            track.last = packet.timestamp;
        } else if track.rate != rate {
            track.base_us = track.position();
            track.ticks = 0;
            track.rate = rate;
            track.last = packet.timestamp;
        }
        // The camera's own clock is already straightened out by the transport.
        // What is left is the 32-bit counter, which wraps after 13 hours.
        let delta = packet.timestamp.wrapping_sub(track.last);
        if delta.cast_signed() > 0 {
            track.ticks += u64::from(delta);
            track.last = packet.timestamp;
        }
        track.position()
    }
}

impl Track {
    fn position(&self) -> u64 {
        self.base_us + self.ticks * 1_000_000 / u64::from(self.rate)
    }
}

/// Sample rate of the camera's speaker. Cameras that record 8 kHz PCM play the
/// speaker channel at 16 kHz whatever the frame header says: 8 kHz sound plays
/// at twice the speed. Verified on HL_PAN3 firmware 4.50.17.25.
pub(super) fn speaker_rate(codec: u8, heard: u32) -> u32 {
    if codec == id::PCM_S16LE && heard == 8000 { 16000 } else { heard }
}
