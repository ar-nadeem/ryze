//! Turns frames into MP4 without re-encoding: [`Muxer`] for a browser's Media
//! Source, [`Recorder`] for files.
//!
//! Browsers can't play G.711 or raw PCM through Media Source, so those are
//! stored as FLAC, which keeps every sample and which Chromium (WebView2)
//! plays. H.264, H.265, AAC, MP3 and Opus are stored as they are. The cameras
//! send no B-frames, so decoding order is display order throughout.

use super::audio::{Codec, flac, to_pcm};
use super::frame::{Frame, Kind};
use super::mp4::{self, AUDIO_TRACK, AudioConfig, Sample, VIDEO_TIMESCALE, VIDEO_TRACK, VideoConfig};
use super::nal;
use crate::transport::{Error, Result};
use std::io::{Seek, SeekFrom, Write};

/// How long to wait for the first sound after the first picture. Some cameras
/// announce sound and never send it.
const AUDIO_WAIT_US: u64 = 2_000_000;
/// The wait also ends here, should timestamps stand still.
const MAX_WAITING: usize = 1000;
/// Sound may drift this far from its timestamps before it is moved.
const AUDIO_DRIFT_MS: i64 = 80;
/// Frame interval assumed until two frames have arrived (20 fps).
const FIRST_INTERVAL: u32 = VIDEO_TIMESCALE / 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    /// Comes first. Comes again when the picture size or codec changes: append
    /// it to the same SourceBuffer (after `changeType` if `mime` differs), but
    /// start a new file when recording.
    Init { mime: String, width: u32, height: u32, data: Vec<u8> },
    /// One frame.
    Media { kind: Kind, keyframe: bool, start_us: u64, duration_us: u64, data: Vec<u8> },
}

impl Segment {
    pub fn data(&self) -> &[u8] {
        match self {
            Self::Init { data, .. } | Self::Media { data, .. } => data,
        }
    }
}

struct Pending {
    kind: Kind,
    pts_us: u64,
    key: bool,
    payload: Vec<u8>,
    /// Audio only: length in samples.
    samples: u32,
    /// New parameter sets, on the keyframe that brings them.
    video: Option<VideoConfig>,
    /// Audio only.
    audio: Option<AudioConfig>,
}

/// A piece of output with what [`Recorder`] needs to index it.
struct Out {
    segment: Segment,
    index: Index,
}

enum Index {
    Header(Box<Header>),
    Sample(Sample),
}

type Header = (VideoConfig, Option<AudioConfig>);

/// Writes fragmented MP4, one fragment per frame. Time starts at zero with the
/// first picture.
///
/// Fragments always join up without gaps, because Media Source throws video
/// away until the next keyframe when one appears.
pub struct Muxer {
    want_audio: bool,
    exact: bool,

    /// Parameter sets that arrived apart from a picture.
    loose: Vec<Vec<u8>>,
    /// Formats of the newest frames that came in.
    video: Option<VideoConfig>,
    audio: Option<AudioConfig>,

    started: bool,
    waiting: Vec<Pending>,
    base_us: u64,
    last_video_us: Option<u64>,

    /// Formats that the last header announced.
    out_video: Option<VideoConfig>,
    out_audio: Option<AudioConfig>,
    sequence: u32,
    video_next: u64,
    last_ticks: u64,
    interval: u32,
    audio_next: u64,
    audio_samples: u64,
    /// `exact` only: the picture whose duration isn't known yet.
    held: Option<(Pending, u64)>,
}

impl Muxer {
    /// For live viewing: every frame comes out at once, and its duration is an
    /// estimate that the next one corrects. Without `audio` only the picture
    /// is stored.
    pub fn live(audio: bool) -> Self {
        Self::new(audio, false)
    }

    /// For storage: exact durations, at the price of one frame of delay.
    /// Call [`flush`](Self::flush) at the end.
    pub fn exact(audio: bool) -> Self {
        Self::new(audio, true)
    }

    fn new(want_audio: bool, exact: bool) -> Self {
        Self {
            want_audio,
            exact,
            loose: Vec::new(),
            video: None,
            audio: None,
            started: false,
            waiting: Vec::new(),
            base_us: 0,
            last_video_us: None,
            out_video: None,
            out_audio: None,
            sequence: 0,
            video_next: 0,
            last_ticks: 0,
            interval: FIRST_INTERVAL,
            audio_next: 0,
            audio_samples: 0,
            held: None,
        }
    }

    /// Adds a frame and returns what is ready. Nothing comes out before the
    /// first keyframe and, with audio, before the first sound (or 2 seconds).
    /// After an error the frame is skipped and the muxer can go on, except
    /// when time went back: that is a new session and needs a new muxer.
    pub fn push(&mut self, frame: &Frame) -> Result<Vec<Segment>> {
        Ok(self.add(frame)?.into_iter().map(|o| o.segment).collect())
    }

    /// Returns what is still held back.
    pub fn flush(&mut self) -> Vec<Segment> {
        self.finish().into_iter().map(|o| o.segment).collect()
    }

    fn add(&mut self, frame: &Frame) -> Result<Vec<Out>> {
        let pending = match frame.kind {
            Kind::Video => self.read_video(frame)?,
            Kind::Audio => self.read_audio(frame),
        };
        let Some(pending) = pending else {
            return Ok(Vec::new());
        };
        if self.started {
            let mut out = Vec::new();
            self.write(pending, &mut out);
            return Ok(out);
        }
        self.waiting.push(pending);
        let waited = self.last_video_us.unwrap_or(0).saturating_sub(self.waiting[0].pts_us);
        let ready = !self.want_audio
            || self.audio.is_some()
            || waited >= AUDIO_WAIT_US
            || self.waiting.len() >= MAX_WAITING;
        Ok(if ready { self.start() } else { Vec::new() })
    }

    fn start(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        self.started = true;
        // Sound may have come before the picture, or change while waiting.
        self.out_audio = self.waiting.iter().find_map(|p| p.audio).or(self.audio);
        for p in std::mem::take(&mut self.waiting) {
            self.write(p, &mut out);
        }
        out
    }

    fn finish(&mut self) -> Vec<Out> {
        let mut out = if self.waiting.is_empty() { Vec::new() } else { self.start() };
        self.release(None, &mut out);
        out
    }

    fn read_video(&mut self, frame: &Frame) -> Result<Option<Pending>> {
        let h265 = match frame.codec {
            Codec::H264 => false,
            Codec::H265 => true,
            _ => return Err(Error::Unsupported("storing this kind of video")),
        };
        if self.last_video_us.is_some_and(|last| frame.pts_us < last) {
            return Err(Error::Protocol("video time went back".into()));
        }

        let mut sets = std::mem::take(&mut self.loose);
        let mut payload = Vec::with_capacity(frame.data.len() + 16);
        let (mut key, mut picture) = (false, false);
        for unit in nal::units(&frame.data) {
            match nal::kind(unit, h265) {
                nal::Kind::Vps | nal::Kind::Sps | nal::Kind::Pps => {
                    if !sets.iter().any(|s| s == unit) {
                        sets.push(unit.to_vec());
                    }
                    continue;
                }
                nal::Kind::Delimiter => continue,
                nal::Kind::Key => (key, picture) = (true, true),
                nal::Kind::Delta => picture = true,
                nal::Kind::Other => {}
            }
            push_unit(&mut payload, unit);
        }
        if !picture {
            self.loose = sets;
            self.loose.truncate(32);
            return Ok(None);
        }

        let mut changed = None;
        if key {
            let of = |kind| -> Vec<Vec<u8>> {
                sets.iter().filter(|u| nal::kind(u, h265) == kind).cloned().collect()
            };
            let config =
                VideoConfig::new(h265, of(nal::Kind::Vps), of(nal::Kind::Sps), of(nal::Kind::Pps));
            if config.is_some() && config != self.video {
                self.video.clone_from(&config);
                changed = config;
            }
        }
        // Nothing can be shown before the first complete keyframe.
        let Some(current) = self.video.as_ref().filter(|v| v.h265 == h265) else {
            return Ok(None);
        };
        // Sets the header doesn't have stay in the stream.
        let mut unknown = Vec::new();
        for unit in sets.iter().filter(|u| !current.contains(u)) {
            push_unit(&mut unknown, unit);
        }
        if !unknown.is_empty() {
            unknown.append(&mut payload);
            payload = unknown;
        }

        self.last_video_us = Some(frame.pts_us);
        Ok(Some(Pending {
            kind: Kind::Video,
            pts_us: frame.pts_us,
            key,
            payload,
            samples: 0,
            video: changed,
            audio: None,
        }))
    }

    fn read_audio(&mut self, frame: &Frame) -> Option<Pending> {
        // A track can't be added once the header is out.
        if !self.want_audio || (self.started && self.out_audio.is_none()) {
            return None;
        }
        if frame.data.is_empty() || frame.sample_rate == 0 {
            return None;
        }
        let mut config = AudioConfig {
            source: frame.codec,
            rate: frame.sample_rate,
            channels: frame.channels.clamp(1, 2),
        };
        let samples = match frame.codec {
            Codec::Aac => 1024,
            Codec::Mp3 if frame.sample_rate < 32000 => 576,
            Codec::Mp3 => 1152,
            Codec::Opus => {
                config.rate = 48000;
                config.channels = 1 + (frame.data[0] >> 2 & 1);
                opus_samples(&frame.data)?
            }
            codec => {
                let bytes = codec.sample_bytes()? * usize::from(config.channels);
                let samples = frame.data.len() / bytes;
                if samples == 0 || samples > flac::MAX_SAMPLES || config.rate > 65535 {
                    return None;
                }
                samples as u32
            }
        };
        self.audio = Some(config);
        // Sound from before the first picture only tells us its format.
        self.video.as_ref()?;
        Some(Pending {
            kind: Kind::Audio,
            pts_us: frame.pts_us,
            key: true,
            payload: frame.data.clone(),
            samples,
            video: None,
            audio: Some(config),
        })
    }

    fn write(&mut self, mut p: Pending, out: &mut Vec<Out>) {
        if let Some(config) = p.video.take() {
            if self.out_video.is_none() {
                self.base_us = p.pts_us;
            }
            self.release(Some(p.pts_us), out);
            self.out_video = Some(config);
            out.extend(self.header());
        }
        match p.kind {
            Kind::Video if self.exact => {
                self.release(Some(p.pts_us), out);
                let start = self.video_next;
                self.held = Some((p, start));
            }
            Kind::Video => {
                let now = self.video_ticks(p.pts_us);
                self.learn_interval(now);
                let start = self.video_next;
                // Ends where the next picture is expected.
                let duration = clamp_duration(now + u64::from(self.interval), start);
                self.video_next = start + u64::from(duration);
                out.push(self.media(p, start, duration, VIDEO_TIMESCALE));
            }
            Kind::Audio => self.write_audio(p, out),
        }
    }

    fn write_audio(&mut self, mut p: Pending, out: &mut Vec<Out>) {
        let (Some(config), Some(since)) = (p.audio, p.pts_us.checked_sub(self.base_us)) else {
            return;
        };
        if let Some(old) = self.out_audio.filter(|old| *old != config) {
            self.audio_next = self.audio_next * u64::from(config.rate) / u64::from(old.rate);
            self.out_audio = Some(config);
            out.extend(self.header());
        }
        if let Some(pcm) = to_pcm(config.source, &p.payload) {
            let whole = p.samples as usize * usize::from(config.channels);
            let frame = pcm
                .get(..whole)
                .and_then(|pcm| flac::frame(pcm, config.channels, config.rate, self.audio_samples));
            let Some(frame) = frame else {
                return;
            };
            p.payload = frame;
        }
        let now = since * u64::from(config.rate) / 1_000_000;
        let start = self.audio_next;
        let drift = now.cast_signed() - start.cast_signed();
        let duration = if drift.abs() * 1000 <= AUDIO_DRIFT_MS * i64::from(config.rate) {
            p.samples
        } else {
            clamp_duration(now + u64::from(p.samples), start)
        };
        self.audio_samples += u64::from(p.samples);
        self.audio_next = start + u64::from(duration);
        out.push(self.media(p, start, duration, config.rate));
    }

    /// Writes the held picture, which lasts until `next_us`.
    fn release(&mut self, next_us: Option<u64>, out: &mut Vec<Out>) {
        let Some((p, start)) = self.held.take() else {
            return;
        };
        let end = match next_us {
            Some(us) => {
                let end = self.video_ticks(us);
                self.learn_interval(end);
                end
            }
            None => start + u64::from(self.interval),
        };
        let duration = clamp_duration(end, start);
        self.video_next = start + u64::from(duration);
        out.push(self.media(p, start, duration, VIDEO_TIMESCALE));
    }

    fn video_ticks(&self, pts_us: u64) -> u64 {
        let us = pts_us.saturating_sub(self.base_us);
        (us * u64::from(VIDEO_TIMESCALE) + 500_000) / 1_000_000
    }

    /// Follows the frame rate without being thrown off by a single late frame.
    fn learn_interval(&mut self, now: u64) {
        let last = std::mem::replace(&mut self.last_ticks, now);
        let interval = i64::from(self.interval);
        let delta = now.saturating_sub(last).cast_signed().min(2 * interval);
        if delta > 0 {
            let next = interval + (delta - interval) / 4;
            self.interval = next.clamp(1, i64::from(VIDEO_TIMESCALE)) as u32;
        }
    }

    fn header(&self) -> Option<Out> {
        let video = self.out_video.as_ref()?;
        let mut codecs = video.codec_string();
        if let Some(audio) = self.out_audio {
            codecs.push(',');
            codecs.push_str(audio.codec_string());
        }
        let mut data = mp4::FILE_TYPE.to_vec();
        data.extend_from_slice(&mp4::movie(video, self.out_audio, None));
        Some(Out {
            segment: Segment::Init {
                mime: format!("video/mp4; codecs=\"{codecs}\""),
                width: video.info.width,
                height: video.info.height,
                data,
            },
            index: Index::Header(Box::new((video.clone(), self.out_audio))),
        })
    }

    fn media(&mut self, p: Pending, start: u64, duration: u32, timescale: u32) -> Out {
        self.sequence = self.sequence.wrapping_add(1);
        let track = match p.kind {
            Kind::Video => VIDEO_TRACK,
            Kind::Audio => AUDIO_TRACK,
        };
        let (data, offset) = mp4::fragment(self.sequence, track, start, duration, p.key, &p.payload);
        let us = |ticks: u64| ticks * 1_000_000 / u64::from(timescale);
        Out {
            segment: Segment::Media {
                kind: p.kind,
                keyframe: p.key,
                start_us: us(start),
                duration_us: us(u64::from(duration)),
                data,
            },
            index: Index::Sample(Sample {
                offset: offset as u64,
                size: p.payload.len() as u32,
                duration,
                key: p.key,
            }),
        }
    }
}

fn push_unit(out: &mut Vec<u8>, unit: &[u8]) {
    out.extend_from_slice(&(unit.len() as u32).to_be_bytes());
    out.extend_from_slice(unit);
}

/// Media Source needs durations above zero.
fn clamp_duration(end: u64, start: u64) -> u32 {
    end.saturating_sub(start).clamp(1, u64::from(u32::MAX)) as u32
}

/// Length of an Opus packet in 48 kHz samples (RFC 6716, section 3.1).
fn opus_samples(packet: &[u8]) -> Option<u32> {
    let toc = *packet.first()?;
    let config = toc >> 3;
    let frame = match config {
        0..=11 => [480, 960, 1920, 2880][usize::from(config & 3)],
        12..=15 => [480, 960][usize::from(config & 1)],
        _ => 120 << (config & 3),
    };
    let count = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => u32::from(packet.get(1)? & 0x3F),
    };
    Some(frame * count).filter(|n| (1..=5760).contains(n))
}

/// What became of a frame given to a [`Recorder`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Recorded {
    Yes,
    /// The picture size or a codec changed, which one file can't hold. Finish
    /// this recording and give the same frame to a new one.
    NewFileNeeded,
}

/// Records to an MP4 file.
///
/// While it runs the file is made of fragments, so it stays playable if the
/// app or the computer stops. [`finish`](Self::finish) adds an index, which
/// makes it an ordinary MP4 that any player can seek in. Nothing is copied or
/// rewritten for that except a 16-byte placeholder.
pub struct Recorder<W: Write + Seek> {
    out: W,
    muxer: Muxer,
    position: u64,
    samples: [Vec<Sample>; 2],
    header: Option<Box<Header>>,
    ended: bool,
}

/// Room for a 64-bit `mdat` header that will swallow the fragments.
const PLACEHOLDER: [u8; 16] = *b"\0\0\0\x10free\0\0\0\0\0\0\0\0";

impl<W: Write + Seek> Recorder<W> {
    /// `out` must be empty and positioned at its start.
    pub fn new(out: W, audio: bool) -> Self {
        Self {
            out,
            muxer: Muxer::exact(audio),
            position: 0,
            samples: [Vec::new(), Vec::new()],
            header: None,
            ended: false,
        }
    }

    pub fn push(&mut self, frame: &Frame) -> Result<Recorded> {
        if self.ended {
            return Ok(Recorded::NewFileNeeded);
        }
        let pieces = self.muxer.add(frame)?;
        self.store(pieces)?;
        Ok(if self.ended { Recorded::NewFileNeeded } else { Recorded::Yes })
    }

    /// Length of the picture track so far.
    pub fn duration_us(&self) -> u64 {
        self.muxer.video_next * 1_000_000 / u64::from(VIDEO_TIMESCALE)
    }

    pub fn bytes(&self) -> u64 {
        self.position
    }

    fn store(&mut self, pieces: Vec<Out>) -> Result<()> {
        for piece in pieces {
            let data = piece.segment.data();
            match piece.index {
                Index::Header(_) if self.header.is_some() => {
                    self.ended = true;
                    return Ok(());
                }
                Index::Header(header) => {
                    let (file_type, movie) = data.split_at(mp4::FILE_TYPE.len());
                    self.append(file_type)?;
                    self.append(&PLACEHOLDER)?;
                    self.append(movie)?;
                    self.header = Some(header);
                }
                Index::Sample(mut sample) => {
                    sample.offset += self.position;
                    self.append(data)?;
                    let sound = matches!(piece.segment, Segment::Media { kind: Kind::Audio, .. });
                    self.samples[usize::from(sound)].push(sample);
                }
            }
        }
        Ok(())
    }

    fn append(&mut self, data: &[u8]) -> Result<()> {
        self.out.write_all(data)?;
        self.position += data.len() as u64;
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn into_unfinished(self) -> W {
        self.out
    }

    /// Completes the file and returns it. An error of kind `Protocol` means
    /// that there was no picture to record.
    pub fn finish(mut self) -> Result<W> {
        if !self.ended {
            let rest = self.muxer.finish();
            self.store(rest)?;
        }
        let Some((video, audio)) = self.header.take().map(|h| *h) else {
            return Err(Error::Protocol("no picture arrived".into()));
        };
        let [pictures, sounds] = &self.samples;
        let audio = audio.filter(|_| !sounds.is_empty());
        let index = mp4::movie(&video, audio, Some((pictures, sounds)));
        let end = self.position;
        self.append(&index)?;
        // The index must be on disk before the header points past the data.
        self.out.flush()?;
        let start = mp4::FILE_TYPE.len() as u64;
        let mut header = *b"\0\0\0\x01mdat\0\0\0\0\0\0\0\0";
        header[8..].copy_from_slice(&(end - start).to_be_bytes());
        self.out.seek(SeekFrom::Start(start))?;
        self.out.write_all(&header)?;
        self.out.seek(SeekFrom::End(0))?;
        self.out.flush()?;
        Ok(self.out)
    }
}
