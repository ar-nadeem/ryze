//! Layouts of the messages a DTLS camera exchanges: discovery and transport in
//! both outer protocols (IOTC and CC51), and AV messages inside DTLS.

use super::bytes::{le16, put, put16, put32};
use super::codec;
use super::frame::{CH_AUDIO, TYPE_END_SINGLE, TYPE_START_ALT};
use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use sha2::{Digest, Sha256};

pub(super) const MAGIC_CC51: &[u8] = b"\x51\xcc";
const SDK_42: &[u8] = b"\x01\x01\x02\x04"; // 4.2.1.1
const SDK_43: &[u8] = b"\x00\x08\x03\x04"; // 4.3.8.0

/// LAN search port. The session itself runs on another port.
pub(super) const PORT_LAN: u16 = 32761;
/// Some CC51 cameras accept discovery on their session port even when they
/// answer 32761 only for broadcasts.
pub(super) const PORT_CC51: u16 = 46656;

const CMD_DISCO_REQ: u16 = 0x0601;
pub(super) const CMD_DISCO_RES: u16 = 0x0602;
const CMD_SESSION_REQ: u16 = 0x0402;
pub(super) const CMD_SESSION_RES: u16 = 0x0404;
const CMD_DATA_TX: u16 = 0x0407;
pub(super) const CMD_DATA_RX: u16 = 0x0408;
const CMD_KEEPALIVE_REQ: u16 = 0x0427;
pub(super) const CMD_KEEPALIVE_RES: u16 = 0x0428;

pub(super) const CC51_DISCO: u16 = 0x1002;
pub(super) const CC51_KEEPALIVE: u16 = 0x1202;
const CC51_CLOSE: u16 = 0x1302;
pub(super) const CC51_DTLS: u16 = 0x1502;
pub(super) const CC51_PACKET: usize = 52;
pub(super) const CC51_HEADER: usize = 28;
pub(super) const CC51_AUTH: usize = 20;
pub(super) const CC51_KEEPALIVE_SIZE: usize = 48;

pub(super) const AV_LOGIN_RESP: u16 = 0x2100;
pub(super) const AV_IOCTRL: u16 = 0x7000;
pub(super) const AV_CHANNEL_MSG: u16 = 0x1000;
pub(super) const PROTO_VERSION: u16 = 0x000c;
const DEFAULT_CAPS: u32 = 0x001f_07fb;

/// Who we talk to: what discovery and the CC51 checksums need.
#[derive(Clone)]
pub(super) struct Identity {
    pub uid: String,
    pub auth_key: String,
}

impl Identity {
    pub fn new(uid: &str, enr: &str, mac: &str) -> Self {
        Identity {
            uid: uid.into(),
            auth_key: auth_key(enr, mac),
        }
    }

    fn uid20(&self) -> &[u8] {
        let uid = self.uid.as_bytes();
        &uid[..uid.len().min(20)]
    }

    pub fn checksum(&self, data: &[u8]) -> [u8; 20] {
        let key = [self.uid.as_bytes(), self.auth_key.as_bytes()].concat();
        let mut mac = Hmac::<Sha1>::new_from_slice(&key).expect("HMAC takes any key length");
        mac.update(data);
        mac.finalize().into_bytes().into()
    }

    /// Writes the checksum of `b[..n]` at `n`.
    fn sign(&self, b: &mut [u8], n: usize) {
        let sum = self.checksum(&b[..n]);
        put(b, n, &sum);
    }

    pub fn disco(&self, sid: &[u8; 8], stage: u8) -> Vec<u8> {
        let mut b = iotc(72, 0x02, CMD_DISCO_REQ, 0x0021);
        let body = &mut b[16..];
        put(body, 0, self.uid20());
        put(body, 36, SDK_42);
        put(body, 40, sid);
        body[48] = stage;
        if stage == 1 {
            put(body, 58, self.auth_key.as_bytes());
        }
        b
    }

    pub fn session(&self, sid: &[u8; 8], unix: u32) -> Vec<u8> {
        let mut b = iotc(36, 0x02, CMD_SESSION_REQ, 0x0033);
        let body = &mut b[16..];
        put(body, 0, self.uid20());
        put(body, 20, sid);
        put32(body, 32, unix);
        b
    }

    pub fn cc51_disco(&self, sid: &[u8; 8], seq: u16, ticket: u16) -> Vec<u8> {
        let mut b = cc51(CC51_PACKET, CC51_DISCO, 40);
        put16(&mut b, 12, seq);
        put16(&mut b, 14, ticket);
        put(&mut b, 16, sid);
        put(&mut b, 24, SDK_43);
        b[28] = 0x1d; // unknown, perhaps capabilities
        self.sign(&mut b, 32);
        b
    }

    pub fn cc51_keepalive(&self, sid: &[u8; 8], counter: u32) -> Vec<u8> {
        self.cc51_control(CC51_KEEPALIVE, sid, counter)
    }

    /// Tells the camera to drop the session.
    pub fn cc51_close(&self, sid: &[u8; 8], unix: u32) -> Vec<u8> {
        self.cc51_control(CC51_CLOSE, sid, unix)
    }

    fn cc51_control(&self, cmd: u16, sid: &[u8; 8], value: u32) -> Vec<u8> {
        let mut b = cc51(CC51_KEEPALIVE_SIZE, cmd, 36);
        put32(&mut b, 16, value);
        put(&mut b, 20, sid);
        self.sign(&mut b, 28);
        b
    }

    /// Wraps a DTLS datagram. The checksum covers only the header.
    pub fn cc51_data(&self, sid: &[u8; 8], ticket: u16, channel: u8, payload: &[u8]) -> Vec<u8> {
        let size = 16 + payload.len() + CC51_AUTH;
        let mut b = cc51(CC51_HEADER, CC51_DTLS, size as u16);
        put16(&mut b, 12, 0x0010 | (u16::from(channel) << 8));
        put16(&mut b, 14, ticket);
        put(&mut b, 16, sid);
        put32(&mut b, 24, 1);
        let sum = self.checksum(&b);
        b.extend_from_slice(payload);
        b.extend_from_slice(&sum);
        b
    }
}

fn iotc(body: usize, mode: u8, cmd: u16, flags: u16) -> Vec<u8> {
    let mut b = vec![0; 16 + body];
    put(&mut b, 0, b"\x04\x02\x1a");
    b[3] = mode;
    put16(&mut b, 4, body as u16);
    put16(&mut b, 8, cmd);
    put16(&mut b, 10, flags);
    b
}

fn cc51(len: usize, cmd: u16, size: u16) -> Vec<u8> {
    let mut b = vec![0; len];
    put(&mut b, 0, MAGIC_CC51);
    put16(&mut b, 4, cmd);
    put16(&mut b, 6, size);
    b
}

/// Wraps a DTLS datagram for an IOTC camera.
pub(super) fn iotc_data(sid: &[u8; 8], seq: u16, channel: u8, payload: &[u8]) -> Vec<u8> {
    let mut b = iotc(12 + payload.len(), 0x0b, CMD_DATA_TX, 0x0021);
    put16(&mut b, 6, seq);
    put(&mut b, 12, &sid[..2]);
    b[14] = channel;
    b[15] = 1;
    put32(&mut b, 16, 0x0c);
    put(&mut b, 20, sid);
    put(&mut b, 28, payload);
    b
}

/// Answers a keepalive with its own first 8 bytes.
pub(super) fn iotc_keepalive(incoming: &[u8]) -> Vec<u8> {
    let mut b = iotc(8, 0x0a, CMD_KEEPALIVE_REQ, 0x0021);
    if incoming.len() >= 8 {
        put(&mut b, 16, &incoming[..8]);
    }
    b
}

/// The two AV logins, sent one after the other. `resend` asks the camera to
/// repeat lost media packets.
pub(super) fn av_logins(enr: &str, random: &[u8; 8], resend: bool) -> [Vec<u8>; 2] {
    let login = |magic, size: usize, flags| {
        let mut b = vec![0; size];
        put16(&mut b, 0, magic);
        put16(&mut b, 2, PROTO_VERSION);
        put16(&mut b, 16, (size - 24) as u16);
        put16(&mut b, 18, flags);
        put(&mut b, 20, &random[..4]);
        put(&mut b, 24, b"admin");
        put(&mut b, 280, enr.as_bytes());
        put32(&mut b, 540, 4); // security mode?
        put32(&mut b, 552, DEFAULT_CAPS);
        if resend {
            b[538] = 1; // after the two 257-byte credential fields
        }
        b
    };
    let first = login(0x0000, 570, 0x0001);
    let mut second = login(0x2000, 572, 0x0000);
    second[20] = second[20].wrapping_add(1);
    [first, second]
}

/// Our answer when the camera logs in to the speaker channel.
pub(super) fn av_login_response(checksum: u32) -> Vec<u8> {
    let mut b = vec![0; 60];
    put16(&mut b, 0, AV_LOGIN_RESP);
    put16(&mut b, 2, PROTO_VERSION);
    b[4] = 0x10; // success
    put32(&mut b, 16, 0x24);
    put32(&mut b, 20, checksum);
    b[29] = 1; // enabled
    b[31] = 1; // two-way
    put32(&mut b, 36, 4); // buffer config
    put32(&mut b, 40, DEFAULT_CAPS);
    put16(&mut b, 54, 3); // channel info
    put16(&mut b, 56, 2);
    b
}

/// One speaker frame. `number` counts from 1 since the speaker was started.
pub(super) fn audio_frame(
    number: u32,
    payload: &[u8],
    timestamp_us: u32,
    codec: u8,
    sample_rate: u32,
    channels: u8,
) -> Vec<u8> {
    let previous = number.wrapping_sub(1);
    let total = payload.len() + 16;
    let mut b = vec![0; 36 + total];

    b[0] = CH_AUDIO;
    b[1] = TYPE_START_ALT;
    put16(&mut b, 2, PROTO_VERSION);
    put32(&mut b, 4, number);
    put32(&mut b, 8, timestamp_us);
    put32(&mut b, 12, if number == 1 { 1 } else { 0x0010_0001 });

    b[16] = CH_AUDIO;
    b[17] = TYPE_END_SINGLE;
    put16(&mut b, 18, previous as u16);
    put16(&mut b, 20, 1); // packets in this frame
    put16(&mut b, 22, 0x10); // trailer size
    put32(&mut b, 24, total as u32);
    put32(&mut b, 28, previous);
    put32(&mut b, 32, number);
    put(&mut b, 36, payload);

    let fi = &mut b[36 + payload.len()..];
    fi[0] = codec;
    // Sample rate, then 16-bit (always), then stereo.
    fi[2] = (codec::sample_rate_index(sample_rate) << 2) | 0x02 | u8::from(channels == 2);
    fi[4] = 1; // online
    let millis = previous
        .wrapping_mul(codec::samples_per_frame(codec))
        .wrapping_mul(1000)
        .checked_div(sample_rate);
    put32(fi, 12, millis.unwrap_or(0));
    b
}

pub(super) fn ioctrl(av_seq: u32, cmd_seq: u16, payload: &[u8]) -> Vec<u8> {
    let mut b = vec![0; 40 + payload.len()];
    put16(&mut b, 0, PROTO_VERSION);
    put16(&mut b, 2, PROTO_VERSION);
    put32(&mut b, 4, av_seq);
    put16(&mut b, 16, AV_IOCTRL);
    put16(&mut b, 18, cmd_seq);
    put32(&mut b, 20, 1);
    put32(&mut b, 24, payload.len() as u32 + 4);
    put32(&mut b, 28, cmd_seq.into());
    b[37] = 1;
    put(&mut b, 40, payload);
    b
}

/// State of the plain acknowledgement, used while resending is off.
pub(super) struct AckState {
    count: u16,
    /// Last command sequence acknowledged, then the highest one received.
    start: u16,
    end: u16,
    seen: bool,
}

impl AckState {
    pub fn new() -> Self {
        AckState {
            count: 0,
            start: 0xffff,
            end: 0xffff,
            seen: false,
        }
    }

    /// Notes a command message from the camera.
    pub fn received(&mut self, data: &[u8]) {
        if data.len() >= 8 {
            let seq = le16(data, 4);
            if !self.seen || super::bytes::newer16(seq, self.end) {
                self.end = seq;
            }
            self.seen = true;
        }
    }

    pub fn build(&mut self, av_seq: u32, now_ms: u32) -> Vec<u8> {
        self.count = self.count.wrapping_add(1);
        let mut b = vec![0; 24];
        put16(&mut b, 0, 0x0009);
        put16(&mut b, 2, PROTO_VERSION);
        put32(&mut b, 4, av_seq);
        put16(&mut b, 8, self.start);
        put16(&mut b, 10, self.end);
        if self.seen {
            self.start = self.end;
        }
        put16(&mut b, 12, self.count);
        put32(&mut b, 16, u32::from(self.count) << 16);
        put16(&mut b, 20, now_ms as u16);
        b
    }
}

/// Stages of the plain connection. The first is also the LAN search.
pub(super) const STAGE_SEARCH: u8 = 1;
pub(super) const STAGE_DIRECT: u8 = 2;

/// Asks the plain camera with this UID for a connection.
pub(super) fn connect_by_uid(stage: u8, uid: &str, sid: &[u8; 8]) -> Vec<u8> {
    let mut b = vec![0; 68];
    put(&mut b, 0, super::session::MAGIC);
    b[3] = 0x02; // connection stage
    put16(&mut b, 4, 52);
    put(&mut b, 8, b"\x01\x06\x21");
    put(&mut b, 52, super::session::SDK_VERSION);
    put(&mut b, 56, sid);
    b[64] = stage;
    let uid = uid.as_bytes();
    put(&mut b, 16, &uid[..uid.len().min(36)]);
    b
}

/// Turns a camera's ping into the answer.
pub(super) fn ack_ping(mut msg: Vec<u8>) -> Vec<u8> {
    // <- [24] 0402120a 08000000 28041200 000000005b0d4202070aa8c0
    // -> [24] 04021a0a 08000000 27042100 000000005b0d4202070aa8c0
    put(&mut msg, 8, &[0x27]);
    put(&mut msg, 10, &[0x21]);
    msg
}

/// Turns a message on channel 5 into the answer.
pub(super) fn ack_channel_5(mut msg: Vec<u8>) -> Vec<u8> {
    // <- [48] 0402190a 20000400 07042100 7ecc05000c0000007ecc93c456c2561f 5a97c2f101050000000000000000000000010000
    // -> [48] 0402190a 20000400 08041200 7ecc05000c0000007ecc93c456c2561f 5a97c2f141050000000000000000000000010000
    put(&mut msg, 8, &[0x07]);
    put(&mut msg, 10, &[0x21]);
    put(&mut msg, 32, &[0x41]);
    msg
}

/// Reports whether a decoded IOTC packet answers a discovery.
pub(super) fn is_disco_reply(data: &[u8]) -> bool {
    data.len() >= 16 && le16(data, 8) == CMD_DISCO_RES
}

/// Reports whether a packet belongs to a CC51 discovery.
pub(super) fn is_cc51_disco(data: &[u8]) -> bool {
    data.len() >= CC51_PACKET && data.starts_with(MAGIC_CC51) && le16(data, 4) == CC51_DISCO
}

/// The 8-character key a camera derives from its ENR and MAC address.
pub fn auth_key(enr: &str, mac: &str) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789Z9";
    let hash = Sha256::digest(format!("{enr}{}", mac.to_uppercase()));
    // Base64 with '+' and '/' replaced; 6 bytes need no padding.
    let bits = hash[..6].iter().fold(0u64, |n, &b| (n << 8) | u64::from(b));
    (0..8)
        .rev()
        .map(|i| ALPHABET[((bits >> (i * 6)) & 63) as usize] as char)
        .collect()
}

/// The DTLS key: SHA-256 of the ENR, cut at its first zero byte and filled up
/// with zeros, because the camera's SDK handles it as a C string.
pub fn derive_psk(enr: &str) -> [u8; 32] {
    let mut psk: [u8; 32] = Sha256::digest(enr).into();
    let end = psk.iter().position(|&b| b == 0).unwrap_or(32);
    psk[end..].fill(0);
    psk
}

#[cfg(test)]
mod tests {
    use super::super::bytes::le32;
    use super::super::testing::{Vectors, hex};
    use super::*;

    #[test]
    fn matches_go() {
        let v = Vectors::load("packets.txt");
        let mut id = Identity::new("", "", "");
        let (mut enr, mut sid, mut ticket, mut seq) = (String::new(), [0; 8], 0, 0);
        let mut ack = AckState::new();
        for r in &v.0 {
            let n = |i: usize| r[i].parse::<u32>().unwrap();
            let want = match r[0].as_str() {
                "session" => vec![],
                _ => hex(r.last().unwrap()),
            };
            let sid8 = |s: &str| -> [u8; 8] { hex(s).try_into().unwrap() };
            let got = match r[0].as_str() {
                "id" => {
                    enr = r[2].clone();
                    id = Identity::new(&r[1], &enr, &r[3]);
                    ack = AckState::new();
                    assert_eq!(id.auth_key, r[4]);
                    derive_psk(&enr).to_vec()
                }
                "session" => {
                    (sid, ticket, seq) = (sid8(&r[1]), n(2) as u16, n(3) as u16);
                    continue;
                }
                "disco1" => id.disco(&sid, 1),
                "disco2" => id.disco(&sid, 2),
                "sessreq" => id.session(&sid, le32(&want, 48)),
                "cc51disco0" => id.cc51_disco(&sid, 0, 0),
                "cc51disco2" => id.cc51_disco(&sid, 2, ticket),
                "cc51alive" => id.cc51_keepalive(&sid, 2),
                "cc51close" => id.cc51_close(&sid, 1_790_000_000),
                "data" => {
                    let (data, iotc) = (hex(&r[1]), hex(&r[2]));
                    let channel = iotc[14];
                    assert_eq!(iotc_data(&sid, seq, channel, &data), iotc);
                    id.cc51_data(&sid, ticket, channel, &data)
                }
                "alive" => iotc_keepalive(&hex(&r[1])),
                "login" => {
                    let logins = av_logins(&enr, &sid8(&r[1]), want[538] == 1);
                    assert_eq!(logins[0], hex(&r[2]));
                    logins[1].clone()
                }
                "loginresp" => av_login_response(n(1)),
                "audio" => audio_frame(n(1), &hex(&r[2]), n(3), n(4) as u8, n(5), n(6) as u8),
                "ioctrl" => ioctrl(n(1), n(2) as u16, &hex(&r[3])),
                "ack" => {
                    let mut msg = [0; 8];
                    put16(&mut msg, 4, n(1) as u16);
                    ack.received(&msg);
                    ack.build(n(2), le16(&want, 20).into())
                }
                "psk" => derive_psk(&r[1]).to_vec(),
                other => panic!("{other}"),
            };
            assert_eq!(got, want, "{}", r[0]);
        }

        let v = Vectors::load("tutk_crypto.txt");
        for r in v.rows("connect", 3) {
            let sid = hex(&r[1]).try_into().unwrap();
            let got = connect_by_uid(r[0].parse().unwrap(), "TESTUID0123456789AB", &sid);
            assert_eq!(got, hex(&r[2]));
        }
        for r in v.rows("ping", 2) {
            assert_eq!(ack_ping(hex(&r[0])), hex(&r[1]));
        }
        for r in v.rows("ch5", 2) {
            assert_eq!(ack_channel_5(hex(&r[0])), hex(&r[1]));
        }
    }
}
