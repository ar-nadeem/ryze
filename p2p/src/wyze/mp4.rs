//! Writes the MP4 boxes for one H.264 or H.265 track and one audio track.

use super::audio::{Codec, aac_config, flac};
use super::nal::Sps;
use std::fmt::Write as _;

pub const VIDEO_TIMESCALE: u32 = 90000;
pub const VIDEO_TRACK: u32 = 1;
pub const AUDIO_TRACK: u32 = 2;

/// Everything a decoder must know before the first picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoConfig {
    pub h265: bool,
    pub vps: Vec<Vec<u8>>,
    pub sps: Vec<Vec<u8>>,
    pub pps: Vec<Vec<u8>>,
    pub info: Sps,
}

impl VideoConfig {
    pub fn contains(&self, unit: &[u8]) -> bool {
        [&self.vps, &self.sps, &self.pps].iter().any(|l| l.iter().any(|u| u == unit))
    }

    /// The codec name for a `codecs="..."` parameter (RFC 6381).
    pub fn codec_string(&self) -> String {
        let p = &self.info.profile;
        if !self.h265 {
            return format!("avc1.{:02X}{:02X}{:02X}", p[0], p[1], p[2]);
        }
        let space = ["", "A", "B", "C"][usize::from(p[0] >> 6)];
        let tier = if p[0] & 0x20 == 0 { 'L' } else { 'H' };
        let compatibility = u32::from_be_bytes([p[1], p[2], p[3], p[4]]).reverse_bits();
        let mut s = format!("hvc1.{space}{}.{compatibility:X}.{tier}{}", p[0] & 0x1F, p[11]);
        let constraints = &p[5..11];
        let used = constraints.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
        for b in &constraints[..used] {
            let _ = write!(s, ".{b:X}");
        }
        s
    }

    fn write(&self, b: &mut Boxes) {
        let (width, height) = (self.info.width as u16, self.info.height as u16);
        b.open(if self.h265 { b"hvc1" } else { b"avc1" });
        b.zeros(6);
        b.u16(1); // data reference
        b.zeros(16);
        b.u16(width);
        b.u16(height);
        b.u32(72 << 16);
        b.u32(72 << 16);
        b.zeros(4);
        b.u16(1); // frames per sample
        b.zeros(32);
        b.u16(24); // depth
        b.u16(0xFFFF);
        b.open(if self.h265 { b"hvcC" } else { b"avcC" });
        if self.h265 { self.write_hvcc(b) } else { self.write_avcc(b) }
        b.close();
        b.open(b"pasp");
        b.u32(1);
        b.u32(1);
        b.close();
        b.close();
    }

    fn write_avcc(&self, b: &mut Boxes) {
        b.bytes(&[1]);
        b.bytes(&self.info.profile);
        b.bytes(&[0xFC | 3, 0xE0 | self.sps.len() as u8]); // 4-byte lengths
        for unit in &self.sps {
            b.unit(unit);
        }
        b.bytes(&[self.pps.len() as u8]);
        for unit in &self.pps {
            b.unit(unit);
        }
        if matches!(self.info.profile[0], 100 | 110 | 122 | 144) {
            b.bytes(&[
                0xFC | self.info.chroma,
                0xF8 | self.info.luma_bits_minus8,
                0xF8 | self.info.chroma_bits_minus8,
                0,
            ]);
        }
    }

    fn write_hvcc(&self, b: &mut Boxes) {
        let i = &self.info;
        b.bytes(&[1]);
        b.bytes(&i.profile);
        b.u16(0xF000);
        b.bytes(&[0xFC, 0xFC | i.chroma, 0xF8 | i.luma_bits_minus8, 0xF8 | i.chroma_bits_minus8]);
        b.u16(0); // average frame rate unknown
        b.bytes(&[i.temporal_layers << 3 | u8::from(i.temporal_nested) << 2 | 3, 3]);
        for (kind, units) in [(32, &self.vps), (33, &self.sps), (34, &self.pps)] {
            b.bytes(&[0x80 | kind]); // all of them are here, none in the stream
            b.u16(units.len() as u16);
            for unit in units {
                b.unit(unit);
            }
        }
    }

    /// Limits that the fields above rely on.
    pub fn fits(&self) -> bool {
        let lists = [&self.vps, &self.sps, &self.pps];
        lists.iter().all(|l| l.len() <= 31 && l.iter().all(|u| u.len() <= 0xFFFF))
            && self.info.luma_bits_minus8 <= 7
            && self.info.chroma_bits_minus8 <= 7
    }

    /// Reads a config from the parameter sets in front of a keyframe.
    pub fn new(h265: bool, vps: Vec<Vec<u8>>, sps: Vec<Vec<u8>>, pps: Vec<Vec<u8>>) -> Option<Self> {
        if pps.is_empty() || (h265 && vps.is_empty()) {
            return None;
        }
        let mut info = Sps::parse(sps.first()?, h265)?;
        if info.width == 0 || info.height == 0 {
            (info.width, info.height) = (1920, 1080);
        }
        Some(Self { h265, vps, sps, pps, info }).filter(Self::fits)
    }
}

/// Sound as it is stored, which for G.711 and PCM is not as it was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioConfig {
    pub source: Codec,
    pub rate: u32,
    pub channels: u8,
}

impl AudioConfig {
    pub fn codec_string(self) -> &'static str {
        match self.source {
            Codec::Aac => "mp4a.40.2",
            Codec::Mp3 => "mp4a.6B",
            Codec::Opus => "opus",
            _ => "flac",
        }
    }

    fn write(self, b: &mut Boxes) {
        b.open(match self.codec_string() {
            "opus" => b"Opus",
            "flac" => b"fLaC",
            _ => b"mp4a",
        });
        b.zeros(6);
        b.u16(1); // data reference
        b.zeros(8);
        b.u16(u16::from(self.channels));
        b.u16(16); // bits per sample
        b.zeros(4);
        // 16.16 fixed point can't hold more; the real rate is in the config.
        b.u32(if self.rate > 0xFFFF { 48000 } else { self.rate } << 16);
        match self.source {
            Codec::Aac => self.write_esds(b, 0x40, &aac_config(self.rate, self.channels)),
            Codec::Mp3 => self.write_esds(b, 0x6B, &[]),
            Codec::Opus => {
                b.open(b"dOps");
                b.bytes(&[0, self.channels]);
                b.u16(0); // samples to skip
                b.u32(self.rate);
                b.zeros(3);
                b.close();
            }
            _ => {
                b.open(b"dfLa");
                b.u32(0);
                b.bytes(&flac::stream_info(self.rate, self.channels));
                b.close();
            }
        }
        b.close();
    }

    fn write_esds(self, b: &mut Boxes, object: u8, config: &[u8]) {
        let specific = if config.is_empty() { 0 } else { 5 + config.len() as u8 };
        b.open(b"esds");
        b.u32(0);
        b.bytes(&[3, 0x80, 0x80, 0x80, 3 + 5 + 13 + specific + 5 + 1]);
        b.zeros(3);
        b.bytes(&[4, 0x80, 0x80, 0x80, 13 + specific, object, 0x15]);
        b.zeros(11);
        if specific != 0 {
            b.bytes(&[5, 0x80, 0x80, 0x80, config.len() as u8]);
            b.bytes(config);
        }
        b.bytes(&[6, 0x80, 0x80, 0x80, 1, 2]);
        b.close();
    }
}

/// Where one sample ended up in a finished file.
#[derive(Debug, Clone, Copy)]
pub struct Sample {
    pub offset: u64,
    pub size: u32,
    pub duration: u32,
    pub key: bool,
}

pub const FILE_TYPE: [u8; 28] = *b"\0\0\0\x1Cftypiso5\0\0\x02\0iso5iso6mp41";

/// The movie header. Without samples it announces fragments; with them it is
/// the index of an ordinary file.
pub fn movie(
    video: &VideoConfig,
    audio: Option<AudioConfig>,
    samples: Option<(&[Sample], &[Sample])>,
) -> Vec<u8> {
    let mut b = Boxes::default();
    let video_samples = samples.map(|s| s.0);
    let audio_samples = samples.map(|s| s.1);
    let ms = |list: Option<&[Sample]>, scale: u32| ticks(list) * 1000 / u64::from(scale);
    let video_ms = ms(video_samples, VIDEO_TIMESCALE);
    let audio_ms = audio.map_or(0, |a| ms(audio_samples, a.rate));

    b.open(b"moov");
    b.full(b"mvhd", 1, 0);
    b.zeros(16);
    b.u32(1000);
    b.u64(video_ms.max(audio_ms));
    b.u32(1 << 16); // speed
    b.u16(1 << 8); // volume
    b.zeros(10);
    b.matrix();
    b.zeros(24);
    b.u32(u32::MAX);
    b.close();

    let size = Some((video.info.width, video.info.height));
    b.track(VIDEO_TRACK, size, VIDEO_TIMESCALE, video_ms, video_samples, |b| video.write(b));
    if let Some(audio) = audio {
        b.track(AUDIO_TRACK, None, audio.rate, audio_ms, audio_samples, |b| audio.write(b));
    }

    if samples.is_none() {
        b.open(b"mvex");
        for id in [Some(VIDEO_TRACK), audio.map(|_| AUDIO_TRACK)].into_iter().flatten() {
            b.full(b"trex", 0, 0);
            b.u32(id);
            b.u32(1);
            b.zeros(12);
            b.close();
        }
        b.close();
    }
    b.close();
    b.data
}

fn ticks(samples: Option<&[Sample]>) -> u64 {
    samples.unwrap_or_default().iter().map(|s| u64::from(s.duration)).sum()
}

/// A fragment with one sample, and the position of the sample in it.
pub fn fragment(
    sequence: u32,
    track: u32,
    start: u64,
    duration: u32,
    key: bool,
    payload: &[u8],
) -> (Vec<u8>, usize) {
    /// moof is always this long, so the data offset is known up front.
    const MOOF: usize = 100;
    let mut b = Boxes { data: Vec::with_capacity(MOOF + 8 + payload.len()), open: Vec::new() };
    b.open(b"moof");
    b.full(b"mfhd", 0, 0);
    b.u32(sequence);
    b.close();
    b.open(b"traf");
    // Default duration, size and flags; offsets count from the moof.
    b.full(b"tfhd", 0, 0x02_0038);
    b.u32(track);
    b.u32(duration);
    b.u32(payload.len() as u32);
    b.u32(if key { 0x0200_0000 } else { 0x0101_0000 });
    b.close();
    b.full(b"tfdt", 1, 0);
    b.u64(start);
    b.close();
    b.full(b"trun", 0, 1);
    b.u32(1);
    b.u32(MOOF as u32 + 8);
    b.close();
    b.close();
    b.close();
    debug_assert_eq!(b.data.len(), MOOF);
    b.open(b"mdat");
    b.bytes(payload);
    b.close();
    (b.data, MOOF + 8)
}

#[derive(Default)]
struct Boxes {
    data: Vec<u8>,
    open: Vec<usize>,
}

impl Boxes {
    fn open(&mut self, name: &[u8; 4]) {
        self.open.push(self.data.len());
        self.u32(0);
        self.bytes(name);
    }

    fn full(&mut self, name: &[u8; 4], version: u8, flags: u32) {
        self.open(name);
        self.u32(u32::from(version) << 24 | flags);
    }

    fn close(&mut self) {
        if let Some(start) = self.open.pop() {
            let size = (self.data.len() - start) as u32;
            self.data[start..start + 4].copy_from_slice(&size.to_be_bytes());
        }
    }

    fn bytes(&mut self, b: &[u8]) {
        self.data.extend_from_slice(b);
    }

    fn zeros(&mut self, n: usize) {
        self.data.resize(self.data.len() + n, 0);
    }

    fn u16(&mut self, v: u16) {
        self.bytes(&v.to_be_bytes());
    }

    fn u32(&mut self, v: u32) {
        self.bytes(&v.to_be_bytes());
    }

    fn u64(&mut self, v: u64) {
        self.bytes(&v.to_be_bytes());
    }

    /// A parameter set behind its 16-bit length.
    fn unit(&mut self, unit: &[u8]) {
        self.u16(unit.len() as u16);
        self.bytes(unit);
    }

    fn matrix(&mut self) {
        for v in [1 << 16, 0, 0, 0, 1 << 16, 0, 0, 0, 1 << 30] {
            self.u32(v);
        }
    }

    fn track(
        &mut self,
        id: u32,
        size: Option<(u32, u32)>,
        timescale: u32,
        ms: u64,
        samples: Option<&[Sample]>,
        description: impl FnOnce(&mut Self),
    ) {
        self.open(b"trak");
        self.full(b"tkhd", 1, 3); // enabled, in movie
        self.zeros(16);
        self.u32(id);
        self.zeros(4);
        self.u64(ms);
        self.zeros(10);
        let sound = size.is_none();
        self.u16(u16::from(sound)); // alternate group
        self.u16(u16::from(sound) << 8); // volume
        self.zeros(2);
        self.matrix();
        let (width, height) = size.unwrap_or((0, 0));
        self.u32(width << 16);
        self.u32(height << 16);
        self.close();

        self.open(b"mdia");
        self.full(b"mdhd", 1, 0);
        self.zeros(16);
        self.u32(timescale);
        self.u64(ticks(samples));
        self.u16(0x55C4); // language: undetermined
        self.zeros(2);
        self.close();
        self.full(b"hdlr", 0, 0);
        self.zeros(4);
        self.bytes(if sound { b"soun" } else { b"vide" });
        self.zeros(12);
        self.bytes(if sound { b"Sound\0" } else { b"Video\0" });
        self.close();

        self.open(b"minf");
        if sound {
            self.full(b"smhd", 0, 0);
            self.zeros(4);
        } else {
            self.full(b"vmhd", 0, 1);
            self.zeros(8);
        }
        self.close();
        self.open(b"dinf");
        self.full(b"dref", 0, 0);
        self.u32(1);
        self.full(b"url ", 0, 1); // in this file
        self.close();
        self.close();
        self.close();
        self.open(b"stbl");
        self.full(b"stsd", 0, 0);
        self.u32(1);
        description(self);
        self.close();
        self.sample_tables(samples.unwrap_or_default(), !sound);
        self.close();
        self.close();
        self.close();
        self.close();
    }

    fn sample_tables(&mut self, samples: &[Sample], keys: bool) {
        self.full(b"stts", 0, 0);
        let count_at = self.data.len();
        self.u32(0);
        let mut runs = 0u32;
        for run in samples.chunk_by(|a, b| a.duration == b.duration) {
            self.u32(run.len() as u32);
            self.u32(run[0].duration);
            runs += 1;
        }
        self.data[count_at..count_at + 4].copy_from_slice(&runs.to_be_bytes());
        self.close();

        if keys && !samples.is_empty() {
            self.full(b"stss", 0, 0);
            let numbers: Vec<u32> = (1..).zip(samples).filter(|(_, s)| s.key).map(|(n, _)| n).collect();
            self.u32(numbers.len() as u32);
            for n in numbers {
                self.u32(n);
            }
            self.close();
        }

        self.full(b"stsc", 0, 0);
        if samples.is_empty() {
            self.u32(0);
        } else {
            // Every chunk holds one sample.
            for v in [1, 1, 1, 1] {
                self.u32(v);
            }
        }
        self.close();

        self.full(b"stsz", 0, 0);
        self.u32(0);
        self.u32(samples.len() as u32);
        for s in samples {
            self.u32(s.size);
        }
        self.close();

        if samples.is_empty() {
            self.full(b"stco", 0, 0);
            self.u32(0);
        } else {
            self.full(b"co64", 0, 0);
            self.u32(samples.len() as u32);
            for s in samples {
                self.u64(s.offset);
            }
        }
        self.close();
    }
}
