//! DTLS 1.2 records and handshake messages. Parsers return `None` for anything
//! malformed.

use super::crypto::{RecordId, SUITE_CHACHA};
use std::collections::HashMap;

pub(super) const DTLS_1_0: [u8; 2] = [0xfe, 0xff];
pub(super) const DTLS_1_2: [u8; 2] = [0xfe, 0xfd];

/// Record content types.
pub(super) mod kind {
    pub const CHANGE_CIPHER_SPEC: u8 = 20;
    pub const ALERT: u8 = 21;
    pub const HANDSHAKE: u8 = 22;
    pub const DATA: u8 = 23;
}

/// Handshake message types.
pub(super) mod msg {
    pub const HELLO_REQUEST: u8 = 0;
    pub const CLIENT_HELLO: u8 = 1;
    pub const SERVER_HELLO: u8 = 2;
    pub const HELLO_VERIFY_REQUEST: u8 = 3;
    pub const SERVER_KEY_EXCHANGE: u8 = 12;
    pub const SERVER_HELLO_DONE: u8 = 14;
    pub const CLIENT_KEY_EXCHANGE: u8 = 16;
    pub const FINISHED: u8 = 20;
}

pub(super) const WARNING: u8 = 1;
pub(super) const FATAL: u8 = 2;
pub(super) const CLOSE_NOTIFY: u8 = 0;
pub(super) const HANDSHAKE_FAILURE: u8 = 40;
pub(super) const NAMED_CURVE: u8 = 3;

pub(super) const RECORD_HEADER: usize = 13;
pub(super) const HANDSHAKE_HEADER: usize = 12;

/// Reads fields off the front of a message.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        self.array().map(|[b]| b)
    }

    fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_be_bytes)
    }

    fn u24(&mut self) -> Option<usize> {
        self.array()
            .map(|[a, b, c]| u32::from_be_bytes([0, a, b, c]) as usize)
    }

    fn vec8(&mut self) -> Option<&'a [u8]> {
        let n = self.u8()?;
        self.take(n.into())
    }

    fn vec16(&mut self) -> Option<&'a [u8]> {
        let n = self.u16()?;
        self.take(n.into())
    }
}

fn u16s(b: &[u8]) -> Vec<u16> {
    let (pairs, _) = b.as_chunks();
    pairs.iter().map(|b| u16::from_be_bytes(*b)).collect()
}

/// `b` after its 16-bit length.
pub(super) fn vec16(b: &[u8]) -> Vec<u8> {
    [&(b.len() as u16).to_be_bytes(), b].concat()
}

pub(super) fn parse_record_header(record: &[u8]) -> Option<RecordId> {
    let mut r = Reader(record);
    let kind = r.u8()?;
    let version = r.array()?;
    let number = u64::from_be_bytes(r.array()?);
    let known = version == DTLS_1_0 || version == DTLS_1_2;
    known.then_some(RecordId {
        kind,
        version,
        epoch: (number >> 48) as u16,
        seq: number & 0xffff_ffff_ffff,
    })
}

pub(super) fn record(id: RecordId, content: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(RECORD_HEADER + content.len());
    b.push(id.kind);
    b.extend(id.version);
    b.extend(id.number());
    b.extend(vec16(content));
    b
}

/// The records of a datagram, or `None` if one of the lengths is wrong.
pub(super) fn split_records(datagram: &[u8]) -> Option<Vec<&[u8]>> {
    let mut rest = datagram;
    let mut out = Vec::new();
    while !rest.is_empty() {
        let len = u16::from_be_bytes([*rest.get(11)?, *rest.get(12)?]);
        let (record, tail) = rest.split_at_checked(RECORD_HEADER + usize::from(len))?;
        out.push(record);
        rest = tail;
    }
    Some(out)
}

/// Sliding window over the last 64 record numbers.
#[derive(Default)]
pub(super) struct Replay {
    latest: u64,
    seen: u64,
}

impl Replay {
    pub fn is_new(&self, seq: u64) -> bool {
        match self.latest.checked_sub(seq) {
            None => true,
            Some(age) => age < 64 && self.seen & (1 << age) == 0,
        }
    }

    pub fn mark(&mut self, seq: u64) {
        if seq > self.latest {
            let shift = seq - self.latest;
            self.seen = if shift < 64 { self.seen << shift } else { 0 };
            self.latest = seq;
        }
        let age = self.latest - seq;
        if age < 64 {
            self.seen |= 1 << age;
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct HandshakeHeader {
    pub kind: u8,
    len: usize,
    seq: u16,
    offset: usize,
    part: usize,
}

impl HandshakeHeader {
    pub fn whole(kind: u8, seq: u16, len: usize) -> Self {
        HandshakeHeader {
            kind,
            len,
            seq,
            offset: 0,
            part: len,
        }
    }

    pub fn parse(b: &[u8]) -> Option<HandshakeHeader> {
        let mut r = Reader(b);
        Some(HandshakeHeader {
            kind: r.u8()?,
            len: r.u24()?,
            seq: r.u16()?,
            offset: r.u24()?,
            part: r.u24()?,
        })
    }

    pub fn bytes(&self) -> [u8; HANDSHAKE_HEADER] {
        let [_, a, b, c] = (self.len as u32).to_be_bytes();
        let [d, e] = self.seq.to_be_bytes();
        let [_, f, g, h] = (self.offset as u32).to_be_bytes();
        let [_, i, j, k] = (self.part as u32).to_be_bytes();
        [self.kind, a, b, c, d, e, f, g, h, i, j, k]
    }

    /// Cuts a message into pieces of at most `max` bytes, at least one.
    pub fn split(self, body: &[u8], max: usize) -> Vec<(HandshakeHeader, &[u8])> {
        let piece = |offset: usize| {
            let part = &body[offset..body.len().min(offset + max)];
            let header = HandshakeHeader {
                offset,
                part: part.len(),
                ..self
            };
            (header, part)
        };
        (0..body.len().max(1)).step_by(max).map(piece).collect()
    }
}

/// No message of these suites comes near this size.
const MAX_MESSAGE: usize = 16384;
/// How many messages may be collected ahead of the next one.
const MAX_AHEAD: u16 = 16;

struct Partial {
    kind: u8,
    body: Vec<u8>,
    have: Vec<bool>,
}

/// Puts handshake messages together and in order. Pieces may overlap, since a
/// repeated message may be cut differently.
#[derive(Default)]
pub(super) struct Reassembler {
    next: u16,
    partial: HashMap<u16, Partial>,
}

impl Reassembler {
    /// Takes the content of a handshake record.
    pub fn push(&mut self, content: &[u8]) {
        let mut rest = content;
        while let Some(header) = HandshakeHeader::parse(rest) {
            let end = HANDSHAKE_HEADER + header.part;
            let Some(part) = rest.get(HANDSHAKE_HEADER..end) else {
                break;
            };
            rest = &rest[end..];
            let ahead = header.seq.wrapping_sub(self.next);
            if ahead >= MAX_AHEAD
                || header.len > MAX_MESSAGE
                || header.offset + header.part > header.len
            {
                continue;
            }
            let p = self.partial.entry(header.seq).or_insert_with(|| Partial {
                kind: header.kind,
                body: vec![0; header.len],
                have: vec![false; header.len],
            });
            if p.kind == header.kind && p.body.len() == header.len {
                let range = header.offset..header.offset + header.part;
                p.body[range.clone()].copy_from_slice(part);
                p.have[range].fill(true);
            }
        }
    }

    /// Type of the next message, and the whole of it with a header as if it
    /// had come in one piece.
    pub fn pop(&mut self) -> Option<(u8, Vec<u8>)> {
        let ready = |p: &&Partial| p.have.iter().all(|&h| h);
        self.partial.get(&self.next).filter(ready)?;
        let p = self.partial.remove(&self.next)?;
        let header = HandshakeHeader::whole(p.kind, self.next, p.body.len());
        self.next = self.next.wrapping_add(1);
        Some((p.kind, [&header.bytes()[..], &p.body].concat()))
    }
}

const EXT_GROUPS: u16 = 0x000a;
const EXT_RENEGOTIATION: u16 = 0xff01;
/// Stands for the renegotiation extension in the list of suites.
const RENEGOTIATION_SCSV: u16 = 0x00ff;

/// Signature algorithms and secure renegotiation, exactly as the reference
/// client sends them.
const EXTENSIONS: [u8; 31] = [
    0x00, 0x0d, 0x00, 0x16, 0x00, 0x14, 0x04, 0x03, 0x05, 0x03, 0x06, 0x03, 0x08, 0x07, 0x08, 0x04,
    0x08, 0x05, 0x08, 0x06, 0x04, 0x01, 0x05, 0x01, 0x06, 0x01, 0xff, 0x01, 0x00, 0x01, 0x00,
];
/// Curves X25519, P-256 and P-384, and uncompressed points.
const CURVE_EXTENSIONS: [u8; 18] = [
    0x00, 0x0a, 0x00, 0x08, 0x00, 0x06, 0x00, 0x1d, 0x00, 0x17, 0x00, 0x18, 0x00, 0x0b, 0x00, 0x02,
    0x01, 0x00,
];

pub(super) struct ClientHello {
    pub random: [u8; 32],
    pub suites: Vec<u16>,
    /// Offered curves, or `None` without that extension.
    pub groups: Option<Vec<u16>>,
    /// The client supports secure renegotiation and expects to hear it back.
    pub renegotiation: bool,
}

impl ClientHello {
    pub fn build(random: &[u8; 32], cookie: &[u8], suites: &[u16]) -> Vec<u8> {
        let mut b = DTLS_1_2.to_vec();
        b.extend(random);
        b.push(0); // session ID
        b.push(cookie.len() as u8);
        b.extend(cookie);
        let ids: Vec<u8> = suites.iter().flat_map(|s| s.to_be_bytes()).collect();
        b.extend(vec16(&ids));
        b.extend([1, 0]); // no compression
        let mut ext = EXTENSIONS.to_vec();
        if suites.contains(&SUITE_CHACHA) {
            ext.extend(CURVE_EXTENSIONS);
        }
        b.extend(vec16(&ext));
        b
    }

    pub fn parse(body: &[u8]) -> Option<ClientHello> {
        let mut r = Reader(body);
        if r.array()? != DTLS_1_2 {
            return None;
        }
        let random = r.array()?;
        r.vec8()?; // session ID
        r.vec8()?; // cookie
        let suites = u16s(r.vec16()?);
        r.vec8()?; // compression methods
        let mut groups = None;
        let mut renegotiation = suites.contains(&RENEGOTIATION_SCSV);
        if !r.0.is_empty() {
            let mut ext = Reader(r.vec16()?);
            while !ext.0.is_empty() {
                let id = ext.u16()?;
                let mut data = Reader(ext.vec16()?);
                match id {
                    EXT_GROUPS => groups = Some(u16s(data.vec16()?)),
                    EXT_RENEGOTIATION => renegotiation = true,
                    _ => {}
                }
            }
        }
        Some(ClientHello {
            random,
            suites,
            groups,
            renegotiation,
        })
    }
}

pub(super) struct ServerHello {
    pub random: [u8; 32],
    pub suite: u16,
}

impl ServerHello {
    pub fn build(random: &[u8; 32], suite: u16, renegotiation: bool) -> Vec<u8> {
        let mut b = DTLS_1_2.to_vec();
        b.extend(random);
        b.push(0); // session ID
        b.extend(suite.to_be_bytes());
        b.push(0); // no compression
        let ext: &[u8] = match renegotiation {
            true => &[0xff, 0x01, 0, 1, 0],
            false => &[],
        };
        b.extend(vec16(ext));
        b
    }

    /// We offer nothing that a server's extensions could change, so they are
    /// not read.
    pub fn parse(body: &[u8]) -> Option<ServerHello> {
        let mut r = Reader(body);
        if r.array()? != DTLS_1_2 {
            return None;
        }
        let random = r.array()?;
        r.vec8()?; // session ID
        let suite = r.u16()?;
        (r.u8()? == 0).then_some(ServerHello { random, suite })
    }
}

/// The cookie of a HelloVerifyRequest. Its version says nothing about the one
/// the server will pick.
pub(super) fn parse_hello_verify(body: &[u8]) -> Option<&[u8]> {
    let mut r = Reader(body);
    let version = r.array()?;
    if version != DTLS_1_0 && version != DTLS_1_2 {
        return None;
    }
    r.vec8()
}

/// Curve and public key of an ECDHE-PSK ServerKeyExchange.
pub(super) fn parse_server_key_exchange(body: &[u8]) -> Option<(u16, &[u8])> {
    let mut r = Reader(body);
    // Without the identity hint the curve comes first, which then reads as an
    // impossibly long hint.
    if r.vec16().is_none() {
        r = Reader(body);
    }
    if r.u8()? != NAMED_CURVE {
        return None;
    }
    Some((r.u16()?, r.vec8()?))
}

/// Public key of a ClientKeyExchange, empty without ECDHE. Any identity is
/// taken: there is only one key.
pub(super) fn parse_client_key_exchange(body: &[u8]) -> Option<&[u8]> {
    let mut r = Reader(body);
    r.vec16()?;
    match r.0 {
        [] => Some(&[]),
        _ => r.vec8(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::testing::Vectors;
    use super::super::crypto::SUITE_CBC;
    use super::*;

    #[test]
    fn hello_matches_go() {
        let v = Vectors::load("dtls_crypto.txt");
        let go = v.rows("hello", 1).next().unwrap()[0].clone();
        let go = super::super::super::testing::hex(&go);
        let random = go[27..59].try_into().unwrap();
        let body = ClientHello::build(&random, &[], &[SUITE_CHACHA, SUITE_CBC]);
        let header = HandshakeHeader::whole(msg::CLIENT_HELLO, 0, body.len());
        let id = RecordId {
            kind: kind::HANDSHAKE,
            version: DTLS_1_2,
            epoch: 0,
            seq: 0,
        };
        assert_eq!(record(id, &[&header.bytes()[..], &body].concat()), go);

        let hello = ClientHello::parse(&body).unwrap();
        assert_eq!(hello.suites, [SUITE_CHACHA, SUITE_CBC]);
        assert_eq!(hello.groups, Some(vec![0x1d, 0x17, 0x18]));
        assert!(hello.renegotiation);
    }

    #[test]
    fn replay_window() {
        let mut r = Replay::default();
        for seq in [0, 5, 3, 100, 37] {
            assert!(r.is_new(seq), "{seq}");
            r.mark(seq);
            assert!(!r.is_new(seq), "{seq}");
        }
        assert!(!r.is_new(36)); // 64 behind
        assert!(r.is_new(99));
        r.mark(u64::MAX >> 16);
        assert!(!r.is_new(100));
    }

    #[test]
    fn pieces_in_any_order() {
        let body: Vec<u8> = (0..100).collect();
        let header = HandshakeHeader::whole(11, 0, body.len());
        let first = header.split(&body, 30);
        let again = header.split(&body, 45); // a repeat, cut differently
        assert_eq!((first.len(), again.len()), (4, 3));
        let mut r = Reassembler::default();
        for (h, part) in [again[2], again[1], first[0], first[1]] {
            assert!(r.pop().is_none());
            r.push(&[&h.bytes()[..], part].concat());
        }
        let (kind, message) = r.pop().unwrap();
        assert_eq!((kind, &message[12..]), (header.kind, &body[..]));
        assert_eq!(message[..12], header.bytes());
        assert!(r.pop().is_none());
    }

    #[test]
    fn reassembly_is_bounded() {
        let mut r = Reassembler::default();
        for h in [
            HandshakeHeader::whole(1, MAX_AHEAD, 0),
            HandshakeHeader {
                len: MAX_MESSAGE + 1,
                part: 0,
                ..HandshakeHeader::whole(1, 0, 0)
            },
            HandshakeHeader {
                offset: 1,
                ..HandshakeHeader::whole(1, 0, 0)
            },
        ] {
            r.push(&h.bytes());
            assert!(r.partial.is_empty());
        }
    }

    // Every cut of valid messages must be refused quietly.
    #[test]
    fn cut_messages() {
        let hello = ClientHello::build(&[1; 32], &[2; 20], &[SUITE_CHACHA]);
        let server = ServerHello::build(&[1; 32], SUITE_CBC, true);
        for n in 0..hello.len() {
            // A hello may end before its extensions.
            let whole = n == hello.len() - 2 - EXTENSIONS.len() - CURVE_EXTENSIONS.len();
            assert_eq!(ClientHello::parse(&hello[..n]).is_some(), whole, "{n}");
        }
        assert!(ServerHello::parse(&server[..37]).is_none());
        for n in 0..40 {
            let _ = parse_server_key_exchange(&hello[..n]);
            let _ = parse_client_key_exchange(&hello[..n]);
            let _ = parse_hello_verify(&hello[..n]);
            let _ = split_records(&hello[..n]);
            let _ = parse_record_header(&hello[..n]);
        }
        assert_eq!(
            parse_server_key_exchange(&[0, 1, 9, 3, 0, 29, 1, 7]),
            Some((29, &[7][..]))
        );
        assert_eq!(
            parse_server_key_exchange(&[3, 0, 29, 1, 7]),
            Some((29, &[7][..]))
        );
    }
}
