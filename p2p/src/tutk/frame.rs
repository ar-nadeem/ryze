//! Splits media packets into header, payload and trailer, and puts frames back
//! together. DTLS cameras send these packets; plain ones only the trailer.

use super::bytes::{le16, le32};
use super::codec;
use super::queue::Queue;
use crate::transport::Packet;
use std::time::Instant;

/// Extended start (36-byte header).
pub(crate) const TYPE_START: u8 = 0x08;
/// Extended end, including multi-packet frames (36-byte header).
pub(crate) const TYPE_START_ALT: u8 = 0x09;
/// Single-packet frame (28-byte header).
pub(crate) const TYPE_END_SINGLE: u8 = 0x01;
/// Last packet of several (28-byte header).
pub(crate) const TYPE_END_MULTI: u8 = 0x05;
/// Extended end (36-byte header).
pub(crate) const TYPE_END_EXT: u8 = 0x0d;

pub(crate) const CH_AUDIO: u8 = 0x03;
pub(crate) const CH_I_VIDEO: u8 = 0x05;
pub(crate) const CH_P_VIDEO: u8 = 0x07;

pub(crate) const FRAME_INFO_SIZE: usize = 40;

/// The trailer of the last packet of a frame.
///
/// ```text
/// 0-1    codec, 0x4E=H264 0x50=H265 0x90=AAC (only the low byte is used)
/// 2      video: 1=keyframe | audio: sample rate, bits, channels
/// 3      camera index
/// 4      online number; 1 marks a frame played from the SD card
/// 5      frame rate
/// 6      resolution: 1=360p 4=HD/2K | audio: 0
/// 7      bitrate: 30=360p 100=HD 200=2K | audio: 1
/// 8-11   microseconds of the second
/// 12-15  Unix seconds
/// 16-19  payload size
/// 20-23  frame number
/// 24-35  MAC address in ASCII, video only
/// 36-39  playback: the requested start second, or 0; video only
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FrameInfo {
    pub codec: u8,
    pub flags: u8,
    pub online: u8,
    pub timestamp: u32,
    pub seconds: u32,
    pub payload_size: u32,
    pub frame_no: u32,
}

impl FrameInfo {
    /// Reads the trailer in the last `size` bytes of `data`. The fields sit at
    /// its start, so the 48-byte doorbell trailer only begins earlier.
    pub fn parse(data: &[u8], size: usize) -> Option<FrameInfo> {
        let start = data.len().checked_sub(size.max(FRAME_INFO_SIZE))?;
        let fi = &data[start..];
        Some(FrameInfo {
            codec: fi[0],
            flags: fi[2],
            online: fi[4],
            timestamp: le32(fi, 8),
            seconds: le32(fi, 12),
            payload_size: le32(fi, 16),
            frame_no: le32(fi, 20),
        })
    }

    pub fn is_keyframe(&self) -> bool {
        self.flags == 1
    }

    pub fn is_playback(&self) -> bool {
        self.online == 1
    }

    pub fn unix_micro(&self) -> i64 {
        i64::from(self.seconds) * 1_000_000 + i64::from(self.timestamp)
    }

    pub fn sample_rate(&self) -> u32 {
        let index = usize::from((self.flags >> 2) & 0x0F);
        codec::SAMPLE_RATES.get(index).copied().unwrap_or(16000)
    }

    pub fn channels(&self) -> u8 {
        1 + (self.flags & 1)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PacketHeader {
    pub channel: u8,
    pub header_size: usize,
    pub frame_no: u32,
    pub index: u16,
    pub total: u16,
    /// Trailer size from the marker: 40, or 48 on doorbells.
    pub info_size: Option<usize>,
}

/// Reports whether the field that normally holds the packet index is instead a
/// trailer size: 0x28 (40 bytes), or 0x30 (48 bytes) on the Doorbell v1
/// (WYZEDB3). Known markers match even when below `total`: an end packet is
/// the frame's last, and doorbell keyframes run to 72 packets. A value past
/// `total` cannot be an index either.
fn is_info_marker(value: u16, total: u16, frame_type: u8) -> bool {
    if !is_end(frame_type) && total != 1 {
        return false;
    }
    value == 0x28 || value == 0x30 || (total > 0 && value >= total)
}

fn is_end(frame_type: u8) -> bool {
    matches!(
        frame_type,
        TYPE_END_SINGLE | TYPE_END_MULTI | TYPE_START_ALT | TYPE_END_EXT
    )
}

impl PacketHeader {
    pub fn parse(data: &[u8]) -> Option<PacketHeader> {
        let frame_type = *data.get(1)?;
        let header_size = match frame_type {
            TYPE_START | TYPE_START_ALT | TYPE_END_EXT => 36,
            _ => 28,
        };
        if data.len() < header_size {
            return None;
        }
        // Both header sizes end with the same 20 bytes.
        let inner = &data[header_size - 20..];
        let total = le16(inner, 4);
        let field = le16(inner, 6);
        let marker = is_info_marker(field, total, frame_type);
        Some(PacketHeader {
            channel: data[0],
            header_size,
            frame_no: le32(inner, 16),
            index: match marker {
                true => total.saturating_sub(1),
                false => field,
            },
            total,
            info_size: marker.then_some(if field == 0x30 { 48 } else { FRAME_INFO_SIZE }),
        })
    }
}

/// Bounds the packet table of a frame against corrupt headers.
const MAX_FRAME_PACKETS: u16 = 1024;

/// One video frame being assembled. UDP packets come in any order, so each is
/// kept by its index until every slot is filled and the trailer was seen.
struct Assembly {
    frame_no: u32,
    packets: Vec<Option<Vec<u8>>>,
    received: usize,
    info: Option<FrameInfo>,
}

#[derive(Default)]
struct ChannelState {
    current: Option<Assembly>,
    /// Last frame emitted or dropped; later packets of it are ignored.
    last_done: Option<u32>,
}

/// True when frame `a` is later than `b`, across the 32-bit wrap.
fn newer(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) > 0
}

const TS_WRAP: u32 = 1_000_000;

/// A longer step adds no time, so one bad timestamp cannot jump the clock by
/// minutes and break audio/video sync. Whether cameras wrap every second or
/// count freely up to 2^32 is not confirmed; the limit keeps both safe.
const TS_MAX_STEP: u32 = 5 * TS_WRAP;

/// Unchanged timestamps in a row after which the camera clock counts as dead.
/// WYZEDB3 4.25.1.333 never advances it.
const TS_DEAD: u8 = 3;

/// Microseconds from `last` to `raw` on a clock that wraps every second.
pub(crate) fn ts_step(last: u32, raw: u32) -> u32 {
    let step = if raw >= last {
        raw - last
    } else {
        TS_WRAP.wrapping_sub(last).wrapping_add(raw)
    };
    if step > TS_MAX_STEP { 0 } else { step }
}

/// Turns per-frame camera timestamps into a steady microsecond clock.
#[derive(Default)]
pub(crate) struct TsTracker {
    last: Option<(u32, Instant)>,
    total: u64,
    same: u8,
    /// The camera clock is dead; steps come from the local clock.
    synth: bool,
}

impl TsTracker {
    pub fn update(&mut self, raw: u32, now: Instant) -> u64 {
        let Some((last, wall)) = self.last.replace((raw, now)) else {
            return 0;
        };
        // Players pace by these timestamps and stall on a frozen clock.
        if !self.synth {
            if raw == last {
                self.same += 1;
                self.synth = self.same >= TS_DEAD;
            } else {
                self.same = 0;
            }
        }
        self.total += if self.synth {
            u64::from(now.saturating_duration_since(wall).as_micros() as u32)
        } else {
            u64::from(ts_step(last, raw))
        };
        self.total
    }
}

#[derive(Default)]
pub(crate) struct FrameHandler {
    i_video: ChannelState,
    p_video: ChannelState,
    video_ts: TsTracker,
    audio_ts: TsTracker,
    /// Video frames given up because a packet never came.
    #[cfg(test)]
    drops: u64,
}

impl FrameHandler {
    /// Takes one media packet and queues the frame it completes, if any.
    pub fn handle(&mut self, data: &[u8], now: Instant, out: &Queue<Packet>) {
        let Some(header) = PacketHeader::parse(data) else {
            return;
        };
        let (payload, info) = split_trailer(data, &header);
        let packet = match header.channel {
            CH_AUDIO => self.audio(payload, info, now),
            CH_I_VIDEO | CH_P_VIDEO => self.video(&header, payload, info, now),
            _ => None,
        };
        if let Some(packet) = packet {
            out.push(packet);
        }
    }

    fn video(
        &mut self,
        header: &PacketHeader,
        payload: &[u8],
        info: Option<FrameInfo>,
        now: Instant,
    ) -> Option<Packet> {
        let state = match header.channel {
            CH_I_VIDEO => &mut self.i_video,
            _ => &mut self.p_video,
        };
        if state.last_done.is_some_and(|d| !newer(header.frame_no, d)) {
            return None;
        }
        if let Some(current) = &state.current {
            if current.frame_no == 0 {
                // The reference client reads frame number 0 as "none active".
                state.current = None;
            } else if header.frame_no != current.frame_no {
                if !newer(header.frame_no, current.frame_no) {
                    return None; // an older, already abandoned frame
                }
                // The next frame began, so the missing packets will not come.
                state.last_done = Some(current.frame_no);
                state.current = None;
                #[cfg(test)]
                {
                    self.drops += 1;
                }
            }
        }
        if state.current.is_none() && !(1..=MAX_FRAME_PACKETS).contains(&header.total) {
            return None;
        }
        let current = state.current.get_or_insert_with(|| Assembly {
            frame_no: header.frame_no,
            packets: vec![None; header.total.into()],
            received: 0,
            info: None,
        });
        let slot = current.packets.get_mut(usize::from(header.index))?;
        if slot.is_none() {
            *slot = Some(payload.to_vec());
            current.received += 1;
        }
        if info.is_some() {
            current.info = info;
        }
        if current.received != current.packets.len() || current.info.is_none() {
            return None;
        }

        let done = state.current.take()?;
        state.last_done = Some(done.frame_no);
        let info = done.info?;
        let data: Vec<u8> = done.packets.into_iter().flatten().flatten().collect();
        if data.is_empty() || (info.payload_size > 0 && data.len() as u32 != info.payload_size) {
            return None;
        }
        let micros = self.video_ts.update(info.timestamp, now);
        Some(Packet {
            channel: header.channel,
            codec: info.codec,
            timestamp: (micros * 90000 / 1_000_000) as u32,
            is_keyframe: info.is_keyframe(),
            frame_no: info.frame_no,
            unix_micro: info.unix_micro(),
            playback: info.is_playback(),
            payload: data,
            ..Packet::default()
        })
    }

    fn audio(&mut self, payload: &[u8], info: Option<FrameInfo>, now: Instant) -> Option<Packet> {
        let info = info?;
        if payload.is_empty() {
            return None;
        }
        let adts = match info.codec {
            codec::AAC_RAW | codec::AAC_ADTS | codec::AAC_LATM | codec::AAC_ALT => {
                adts_params(payload)
            }
            _ => None,
        };
        let (sample_rate, channels) = adts.unwrap_or((info.sample_rate(), info.channels()));
        let micros = self.audio_ts.update(info.timestamp, now);
        Some(Packet {
            channel: CH_AUDIO,
            codec: info.codec,
            timestamp: (micros * u64::from(sample_rate) / 1_000_000) as u32,
            payload: payload.to_vec(),
            frame_no: info.frame_no,
            sample_rate,
            channels,
            unix_micro: info.unix_micro(),
            ..Packet::default()
        })
    }
}

/// Splits what follows the header into payload and trailer. A trailer with an
/// implausible codec is taken for payload.
fn split_trailer<'a>(data: &'a [u8], header: &PacketHeader) -> (&'a [u8], Option<FrameInfo>) {
    let body = &data[header.header_size..];
    // 0x09 also ends multi-packet frames; the marker says so.
    let has_info = match data[1] {
        TYPE_START_ALT => header.info_size.is_some() || header.total == 1,
        frame_type => is_end(frame_type),
    };
    let size = header.info_size.unwrap_or(FRAME_INFO_SIZE);
    if !has_info || body.len() < size {
        return (body, None);
    }
    let info = FrameInfo::parse(body, size).filter(|info| match header.channel {
        CH_AUDIO => codec::is_audio(info.codec),
        CH_I_VIDEO | CH_P_VIDEO => codec::is_video(info.codec),
        _ => false,
    });
    match info {
        Some(info) => (&body[..body.len() - size], Some(info)),
        None => (body, None),
    }
}

/// Sample rate and channel count from an AAC ADTS header.
fn adts_params(b: &[u8]) -> Option<(u32, u8)> {
    const RATES: [u32; 13] = [
        96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
    ];
    if b.len() < 7 || b[0] != 0xFF || b[1] & 0b1111_0110 != 0xF0 {
        return None;
    }
    let rate = RATES.get(usize::from((b[2] >> 2) & 0x0F)).copied();
    Some((rate.unwrap_or(0), ((b[2] & 1) << 2) | (b[3] >> 6)))
}

#[cfg(test)]
mod tests {
    use super::super::bytes::{put, put16, put32};
    use super::super::testing::{Vectors, hex, unhex};
    use super::*;
    use std::time::Duration;

    struct Rig {
        handler: FrameHandler,
        out: Queue<Packet>,
    }

    impl Rig {
        fn new() -> Self {
            Rig {
                handler: FrameHandler::default(),
                out: Queue::new(128),
            }
        }

        fn feed(&mut self, data: &[u8]) {
            self.handler.handle(data, Instant::now(), &self.out);
        }

        fn drain(&self) -> Vec<Packet> {
            let now = Some(Instant::now());
            std::iter::from_fn(|| self.out.pop(now).ok()).collect()
        }
    }

    /// A video packet whose trailer, if any, is `trailer`.
    fn packet(ft: u8, total: u16, field: u16, frame: u32, body: &[u8], trailer: &[u8]) -> Vec<u8> {
        let header = if ft & 8 != 0 { 36 } else { 28 };
        let mut b = vec![0; header];
        b[0] = CH_I_VIDEO;
        b[1] = ft;
        put16(&mut b, header - 16, total);
        put16(&mut b, header - 14, field);
        put16(&mut b, header - 12, body.len() as u16);
        put32(&mut b, header - 4, frame);
        b.extend_from_slice(body);
        b.extend_from_slice(trailer);
        b
    }

    fn trailer(len: usize, frame: u32, payload_size: u32) -> Vec<u8> {
        let mut fi = vec![0; len];
        fi[0] = codec::H264;
        fi[2] = 1;
        put32(&mut fi, 16, payload_size);
        put32(&mut fi, 20, frame);
        fi
    }

    fn start(frame: u32, total: u16, body: &[u8]) -> Vec<u8> {
        packet(TYPE_START, total, 0, frame, body, &[])
    }

    fn cont(frame: u32, total: u16, index: u16, body: &[u8]) -> Vec<u8> {
        packet(0, total, index, frame, body, &[])
    }

    fn end(frame: u32, total: u16, body: &[u8], size: u32) -> Vec<u8> {
        let fi = trailer(40, frame, size);
        packet(TYPE_END_MULTI, total, 0x28, frame, body, &fi)
    }

    #[test]
    fn marker_detection() {
        for (ft, value, total, want) in [
            (TYPE_END_MULTI, 0x28, 5, true),
            (TYPE_END_MULTI, 48, 16, true),
            (TYPE_START_ALT, 48, 2, true),
            (TYPE_END_MULTI, 48, 72, true), // doorbell keyframe longer than the marker
            (TYPE_END_MULTI, 4, 5, false),
            (0x00, 48, 72, false),
            (TYPE_START, 0x28, 100, false),
            (0x04, 0x30, 100, false),
        ] {
            let got = is_info_marker(value, total, ft);
            assert_eq!(got, want, "{ft} {value} {total}");
        }
    }

    // Captured from a WYZEDB3 on firmware 4.25.1.333.
    #[test]
    fn doorbell_v1_single_packet() {
        let head = unhex(
            "07050b0064001d7707015a0001003000e603000004000000030000000000000121f61b09edff001d",
        );
        let mut fi = unhex("4e000000000f030001000000b9eae76ab6030000072d0400");
        fi.resize(48, 0);
        let len = usize::from(le16(&head, 16)) - fi.len();
        let mut p = vec![0; 28 + len];
        put(&mut p, 0, &head);
        p.extend(fi);
        let mut rig = Rig::new();
        rig.feed(&p);
        let out = rig.drain();
        assert_eq!((out[0].codec, out[0].payload.len()), (codec::H264, len));
    }

    #[test]
    fn frame_longer_than_marker() {
        let mut rig = Rig::new();
        for i in 0..59 {
            rig.feed(&cont(7, 60, i, &[0; 100]));
        }
        let fi = trailer(48, 7, 5930);
        rig.feed(&packet(TYPE_END_MULTI, 60, 48, 7, &[0; 30], &fi));
        let out = rig.drain();
        assert_eq!((out[0].payload.len(), out[0].is_keyframe), (5930, true));
    }

    #[test]
    fn doorbell_trailer_is_stripped() {
        let mut rig = Rig::new();
        let fi = trailer(48, 9, 0);
        rig.feed(&packet(TYPE_END_MULTI, 1, 0x30, 9, b"PAYLOAD!", &fi));
        assert_eq!(rig.drain()[0].payload, b"PAYLOAD!");
    }

    #[test]
    fn timestamps_accumulate_and_clamp() {
        let mut t = TsTracker::default();
        let now = Instant::now();
        assert_eq!(t.update(1000, now), 0);
        assert_eq!(t.update(51000, now), 50000);
        assert_eq!(t.update(101_000, now), 100_000);
        assert_eq!(t.update(101_000 + 10 * TS_WRAP, now), 100_000);
    }

    #[test]
    fn dead_clock_moves_to_wall_time() {
        let mut t = TsTracker::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        t.update(1, at(0));
        assert_eq!(t.update(1, at(50)), 0);
        assert_eq!(t.update(1, at(100)), 0);
        assert_eq!(t.update(1, at(150)), 50000);
        assert_eq!(t.update(1, at(190)), 90000);
        assert_eq!(t.update(1, at(0)), 90000); // never backward
    }

    #[test]
    fn one_repeat_keeps_camera_clock() {
        let mut t = TsTracker::default();
        let now = Instant::now();
        t.update(1000, now);
        t.update(1000, now);
        assert_eq!(t.update(51000, now), 50000);
        assert!(!t.synth);
    }

    #[test]
    fn headers() {
        let h = |b: &[u8]| PacketHeader::parse(b).map(|h| (h.header_size, h.index, h.info_size));
        assert_eq!(h(&start(7, 4, b"AAAA")), Some((36, 0, None)));
        assert_eq!(h(&cont(7, 4, 2, b"BBBB")), Some((28, 2, None)));
        assert_eq!(h(&end(7, 4, b"CCCC", 16)), Some((28, 3, Some(40))));
        assert_eq!(h(&[0; 20]), None);
        let index_40 = packet(TYPE_START, 100, 40, 1, b"x", &[]);
        assert_eq!(h(&index_40), Some((36, 40, None)));
    }

    #[test]
    fn any_order_gives_the_frame() {
        let parts = [
            start(1, 3, b"AAAA"),
            cont(1, 3, 1, b"BBBB"),
            end(1, 3, b"CCCC", 12),
        ];
        for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0]] {
            let mut rig = Rig::new();
            order.iter().for_each(|&i: &usize| rig.feed(&parts[i]));
            let out = rig.drain();
            assert_eq!(out.len(), 1);
            assert_eq!(out[0].payload, b"AAAABBBBCCCC");
            assert_eq!((out[0].frame_no, out[0].is_keyframe), (1, true));
            assert_eq!(rig.handler.drops, 0);
        }
    }

    #[test]
    fn lost_packet_drops_once_then_recovers() {
        let mut rig = Rig::new();
        rig.feed(&start(1, 3, b"AAAA"));
        rig.feed(&end(1, 3, b"CCCC", 12));
        assert_eq!(rig.handler.drops, 0);
        rig.feed(&start(2, 2, b"EEEE"));
        rig.feed(&cont(1, 3, 1, b"BBBB")); // straggler
        assert_eq!(rig.handler.drops, 1);
        rig.feed(&end(2, 2, b"FFFF", 8));
        let out = rig.drain();
        assert_eq!(out.len(), 1);
        assert_eq!(
            (out[0].frame_no, &out[0].payload[..]),
            (2, &b"EEEEFFFF"[..])
        );
    }

    // HL_BC ends multi-packet P-frames with 0x09 too.
    #[test]
    fn every_end_type_completes() {
        for ft in [
            TYPE_END_SINGLE,
            TYPE_END_MULTI,
            TYPE_START_ALT,
            TYPE_END_EXT,
        ] {
            let mut rig = Rig::new();
            rig.feed(&cont(1, 3, 0, b"first"));
            rig.feed(&packet(TYPE_START, 3, 1, 1, b"second", &[]));
            rig.feed(&packet(ft, 3, 40, 1, b"last", &trailer(40, 123, 15)));
            let out = rig.drain();
            assert_eq!(out[0].payload, b"firstsecondlast", "{ft:#x}");
            assert_eq!(out[0].frame_no, 123);
        }
        let mut rig = Rig::new();
        rig.feed(&packet(
            TYPE_START_ALT,
            1,
            0,
            1,
            b"single",
            &trailer(40, 1, 6),
        ));
        assert_eq!(rig.drain()[0].payload, b"single");
    }

    #[test]
    fn matches_go() {
        let v = Vectors::load("frames.txt");
        let mut rig = Rig::new();
        let mut frames = 0;
        let mut lines = v.0.iter().filter(|r| r[0] != "dead").peekable();
        while let Some(r) = lines.next() {
            if r[0] == "new" {
                rig = Rig::new();
                continue;
            }
            rig.feed(&hex(&r[1]));
            assert_eq!(rig.handler.drops.to_string(), r[2]);
            for p in rig.drain() {
                frames += 1;
                let got = format!(
                    "{} {} {} {} {} {} {} {} {}",
                    p.channel,
                    p.codec,
                    p.timestamp,
                    p.is_keyframe,
                    p.frame_no,
                    p.sample_rate,
                    p.channels,
                    p.unix_micro,
                    p.playback
                );
                let mut want = lines.next().unwrap()[1..].to_vec();
                assert_eq!(p.payload, hex(&want.remove(3)));
                assert_eq!(got, want.join(" "));
            }
            assert!(lines.peek().is_none_or(|r| r[0] != "out"));
        }
        assert!(frames > 300, "{frames}");

        let mut t = TsTracker::default();
        let start = Instant::now();
        for r in v.rows("dead", 2) {
            let now = start + Duration::from_millis(r[0].parse().unwrap());
            assert_eq!(t.update(5, now).to_string(), r[1]);
        }
    }

    // Trailer bytes: online number 1, then the capture time at 8 and 12.
    #[test]
    fn sd_card_frames_are_marked() {
        let mut rig = Rig::new();
        let mut fi = trailer(40, 1, 0);
        fi[4] = 1;
        put32(&mut fi, 8, 250_000);
        put32(&mut fi, 12, 1_790_000_000);
        rig.feed(&packet(TYPE_END_MULTI, 1, 0x28, 1, b"x", &fi));
        let out = rig.drain();
        assert!(out[0].playback);
        assert_eq!(out[0].unix_micro, 1_790_000_000_250_000);
        // Audio carries the time but no mark.
        fi[0] = codec::PCML;
        let mut p = packet(TYPE_END_MULTI, 1, 0x28, 2, b"x", &fi);
        p[0] = CH_AUDIO;
        rig.feed(&p);
        let out = rig.drain();
        assert!(!out[0].playback && out[0].unix_micro > 0);
    }
}
