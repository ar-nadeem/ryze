//! Repeats of lost media packets, for cameras whose keyframes span hundreds of
//! packets (HL_BC): there, one lost packet would cost everything up to the
//! next keyframe.

use super::bytes::{le16, newer16, put, put16};
use super::packets::PROTO_VERSION;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Keeps an acknowledgement within one DTLS record and bounds what is held.
const WINDOW: u16 = 512;
const GAP_TIMEOUT: Duration = Duration::from_secs(2);

/// A missing packet did not come within the window.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct MediaGap;

#[derive(Default)]
pub(super) struct Handled {
    /// Media packets now in order, in the layout `FrameHandler` reads.
    pub packets: Vec<Vec<u8>>,
    /// Answer to a statistics request, to be sent at once: the camera
    /// estimates the round trip from it.
    pub stats: Option<Vec<u8>>,
    /// The message needs nothing else.
    pub consumed: bool,
}

/// Puts the shared audio and video packet counter back in order. A repeat has
/// a new DTLS record number but keeps its inner counter, with channels 4, 6
/// and 8 in place of 3, 5 and 7.
pub(super) struct ReliableMedia {
    pending: HashMap<u16, Vec<u8>>,
    next: u16,
    highest: u16,
    ack_base: u16,
    io_seq: u16,
    ack_count: u16,
    started: bool,
    gap_since: Option<Instant>,
    stats_seq: u16,
    stats_count: u16,
}

impl ReliableMedia {
    pub fn new() -> Self {
        ReliableMedia {
            pending: HashMap::new(),
            next: 0,
            highest: 0xffff,
            ack_base: 0xffff,
            io_seq: 0xffff,
            ack_count: 0,
            started: false,
            gap_since: None,
            stats_seq: 0,
            stats_count: 0,
        }
    }

    pub fn handle(&mut self, data: &[u8], now: Instant) -> Result<Handled, MediaGap> {
        let mut res = Handled::default();
        if data.len() < 8 {
            return Ok(res);
        }
        self.stats_count = self.stats_count.wrapping_add(1);
        let extended = data[1] & 8 != 0;
        // Extended media packets carry the same request as 0x080a.
        if matches!(data[0], 0x0c | 0x0a) && extended && data.len() >= 16 {
            res.stats = Some(self.statistics(data));
        }
        if data[0] != 0x0c {
            res.consumed = data[0] == 0x0a;
            return Ok(res);
        }
        // Outer header, parity header, and 8 more bytes when extended.
        let start = if extended { 24 } else { 16 };
        let Some(inner) = data.get(start..).filter(|b| b.len() >= 20) else {
            res.consumed = true;
            return Ok(res);
        };
        match inner[0] {
            0 => {
                let seq = le16(inner, 2);
                if self.io_seq == 0xffff || newer16(seq, self.io_seq) {
                    self.io_seq = seq;
                }
                return Ok(res);
            }
            // Parity is not needed when losses are repeated.
            0x0c => {
                res.consumed = true;
                return Ok(res);
            }
            3..=8 => res.consumed = true,
            _ => return Ok(res),
        }
        if usize::from(le16(inner, 8)) != inner.len() - 20 {
            return Ok(res);
        }
        let seq = le16(inner, 2);
        let ahead = seq.wrapping_sub(self.next);
        if (ahead as i16) < 0 {
            return Ok(res); // passed on already
        }
        if ahead >= WINDOW {
            return Err(MediaGap);
        }
        if self.pending.contains_key(&seq) {
            return Ok(res);
        }

        let mut packet = [&data[..8], inner].concat();
        packet[0] = inner[0];
        packet[1] = inner[1];
        if inner[0] & 1 == 0 {
            packet[0] -= 1;
            packet[8] -= 1;
        }
        self.pending.insert(seq, packet);
        if !self.started || newer16(seq, self.highest) {
            self.highest = seq;
            self.started = true;
        }
        while let Some(packet) = self.pending.remove(&self.next) {
            res.packets.push(packet);
            self.next = self.next.wrapping_add(1);
        }
        if self.pending.is_empty() {
            self.gap_since = None;
        } else if self.gap_since.is_none() || !res.packets.is_empty() {
            self.gap_since = Some(now);
        }
        Ok(res)
    }

    /// Lists the missing packets as offsets from the last base. The base stays
    /// before an open gap, or the camera would drop what is missing. The
    /// caller fills in the message number at offset 4.
    pub fn ack(&mut self, now: Instant, now_ms: u32) -> Result<Vec<u8>, MediaGap> {
        if self
            .gap_since
            .is_some_and(|t| now.saturating_duration_since(t) >= GAP_TIMEOUT)
        {
            return Err(MediaGap);
        }
        let mut missing = Vec::new();
        if self.started {
            let mut seq = self.next;
            while seq != self.highest.wrapping_add(1) {
                if !self.pending.contains_key(&seq) {
                    missing.push(seq.wrapping_sub(self.ack_base));
                }
                seq = seq.wrapping_add(1);
            }
        }
        let mut b = vec![0; (22 + 2 * missing.len()).max(24)];
        b[0] = 9;
        put16(&mut b, 2, PROTO_VERSION);
        put16(&mut b, 8, self.ack_base);
        put16(&mut b, 10, self.highest);
        put16(&mut b, 12, self.io_seq);
        put16(&mut b, 14, missing.len() as u16);
        put16(&mut b, 18, self.ack_count);
        put16(&mut b, 20, now_ms as u16);
        for (i, offset) in missing.iter().enumerate() {
            put16(&mut b, 22 + 2 * i, *offset);
        }
        self.ack_count = self.ack_count.wrapping_add(1);
        self.ack_base = self.next.wrapping_sub(1);
        Ok(b)
    }

    fn statistics(&mut self, data: &[u8]) -> Vec<u8> {
        let seq = le16(data, 4);
        let expected = seq.wrapping_sub(self.stats_seq);
        let mut b = vec![0; 20];
        b[0] = 11;
        put16(&mut b, 2, PROTO_VERSION);
        put(&mut b, 8, &data[8..10]);
        put16(&mut b, 10, expected);
        put16(&mut b, 12, self.stats_count);
        if expected > self.stats_count {
            let lost = u32::from(expected - self.stats_count);
            put16(&mut b, 14, (lost * 100 / u32::from(expected)) as u16);
        }
        self.stats_seq = seq;
        self.stats_count = 0;
        b
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Vectors, hex, hexes};
    use super::*;

    fn media(seq: u16, channel: u8, flags: u8, payload: &[u8]) -> Vec<u8> {
        let start = if flags & 8 != 0 { 24 } else { 16 };
        let mut b = vec![0; start + 20];
        b[0] = 12;
        b[1] = flags;
        put16(&mut b, 2, PROTO_VERSION);
        put16(&mut b, 4, seq);
        b[start] = channel;
        b[start + 1] = flags & 1;
        put16(&mut b, start + 2, seq);
        put16(&mut b, start + 4, 1);
        put16(&mut b, start + 8, payload.len() as u16);
        b.extend_from_slice(payload);
        b
    }

    fn packets(r: &mut ReliableMedia, data: Vec<u8>, now: Instant) -> Vec<Vec<u8>> {
        r.handle(&data, now).unwrap().packets
    }

    #[test]
    fn repeat_fills_the_gap() {
        let mut r = ReliableMedia::new();
        let now = Instant::now();
        assert_eq!(packets(&mut r, media(0, 5, 0, b"first"), now).len(), 1);
        assert!(packets(&mut r, media(2, 7, 1, b"last"), now).is_empty());

        let ack = r.ack(now, 0).unwrap();
        let field = |b: &[u8], off| le16(b, off);
        assert_eq!(
            [8, 10, 14, 22].map(|off| field(&ack, off)),
            [0xffff, 2, 1, 2]
        );
        let ack = r.ack(now, 0).unwrap();
        assert_eq!([8, 22].map(|off| field(&ack, off)), [0, 1]);

        let got = packets(&mut r, media(1, 6, 4, b"resent"), now);
        assert_eq!((got[0][0], got[0][8]), (5, 5)); // channel 6 repeats 5
        assert_eq!(
            (&got[0][28..], &got[1][28..]),
            (&b"resent"[..], &b"last"[..])
        );
        assert!(packets(&mut r, media(1, 6, 4, b"again"), now).is_empty());
        assert_eq!(field(&r.ack(now, 0).unwrap(), 14), 0);
    }

    #[test]
    fn several_losses_across_the_wrap() {
        let mut r = ReliableMedia::new();
        (r.next, r.highest, r.ack_base, r.started) = (65534, 65533, 65533, true);
        let now = Instant::now();
        assert!(packets(&mut r, media(1, 3, 0, b"one"), now).is_empty());
        let ack = r.ack(now, 0).unwrap();
        assert_eq!([14, 22, 24, 26].map(|off| le16(&ack, off)), [3, 1, 2, 3]);
        for seq in [65535, 0] {
            assert!(packets(&mut r, media(seq, 4, 4, b"audio"), now).is_empty());
        }
        let got = packets(&mut r, media(65534, 4, 4, b"first"), now);
        assert_eq!(got.iter().map(|p| p[0]).collect::<Vec<_>>(), [3; 4]);
    }

    #[test]
    fn loss_is_bounded() {
        let mut r = ReliableMedia::new();
        let now = Instant::now();
        assert!(r.handle(&media(WINDOW, 5, 0, b"far"), now).is_err());
        assert!(r.pending.is_empty());
        r.handle(&media(WINDOW - 1, 5, 0, b"near"), now)
            .ok()
            .unwrap();
        assert!(r.ack(now, 0).unwrap().len() <= 1200);
        assert_eq!(r.ack(now + GAP_TIMEOUT, 0), Err(MediaGap));
    }

    #[test]
    fn statistics_commands_and_parity() {
        let mut r = ReliableMedia::new();
        let now = Instant::now();
        let mut p = media(0, 5, 8, b"video");
        put(&mut p, 8, &[0x34, 0x12]);
        let got = r.handle(&p, now).ok().unwrap();
        assert!(got.consumed);
        assert_eq!(&got.packets[0][28..], b"video");
        let stats = got.stats.unwrap();
        assert_eq!((stats[0], &stats[8..10]), (11, &[0x34, 0x12][..]));

        let mut p = media(3, 0, 0, b"command");
        p[17] = 0x70;
        assert!(!r.handle(&p, now).ok().unwrap().consumed);
        assert_eq!(le16(&r.ack(now, 0).unwrap(), 12), 3);
        assert!(
            r.handle(&media(0, 12, 0, b"parity"), now)
                .ok()
                .unwrap()
                .consumed
        );
    }

    #[test]
    fn cut_packets_are_ignored() {
        let mut r = ReliableMedia::new();
        let now = Instant::now();
        let p = media(0, 5, 8, b"complete payload");
        for n in [0, 1, 7, 15, 23, 43, p.len() - 1] {
            assert!(packets(&mut r, p[..n].to_vec(), now).is_empty());
        }
        assert_eq!(packets(&mut r, p, now).len(), 1);
    }

    #[test]
    fn matches_go() {
        let v = Vectors::load("reliable.txt");
        let mut r = ReliableMedia::new();
        let start = Instant::now();
        for (line, f) in v.0.iter().enumerate() {
            if f[0] == "new" {
                r = ReliableMedia::new();
                continue;
            }
            let now = start + Duration::from_millis(f[1].parse().unwrap());
            if f[0] == "ack" {
                let want = hex(&f[2]);
                let got = r.ack(now, le16(&want, 20).into());
                assert_eq!(got.is_err(), f[3] == "true", "{line}");
                assert_eq!(got.unwrap_or_default(), want, "{line}");
                continue;
            }
            let got = r.handle(&hex(&f[2]), now);
            assert_eq!(got.is_err(), f[6] == "true", "{line}");
            if let Ok(got) = got {
                assert_eq!(got.packets, hexes(&f[3]), "{line}");
                assert_eq!(got.stats.unwrap_or_default(), hex(&f[4]), "{line}");
                assert_eq!(got.consumed, f[5] == "true", "{line}");
            }
        }
    }
}
