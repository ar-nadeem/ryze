//! Whole connections to fake cameras on loopback. The fakes are checked with
//! the reference client as well: see `go_client_accepts_the_fakes`.

use super::bytes::{le16, le32, put, put16, put32};
use super::crypto::*;
use super::dtls::TestEngine as Engine;
use super::dtls::tests::go_peer;
use super::dtls::{Config, Role, SUITE_CBC, SUITE_CHACHA};
use super::packets as pk;
use super::queue::lock;
use super::testing::test_ip;
use super::*;
use crate::transport::{Error, Packet};
use std::net::UdpSocket;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

const UID: &str = "TESTUID0123456789AB";
const ENR: &str = "testenr123456789";
const MAC: &str = "aabbccddeeff";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// DTLS in the IOTC protocol, with this suite.
    Iotc(u16),
    /// DTLS in the CC51 protocol, with this suite.
    Cc51(u16),
    S16,
    S25,
}

const KINDS: [Kind; 6] = [
    Kind::Iotc(SUITE_CHACHA),
    Kind::Iotc(SUITE_CBC),
    Kind::Cc51(SUITE_CHACHA),
    Kind::Cc51(SUITE_CBC),
    Kind::S16,
    Kind::S25,
];

impl Kind {
    fn is_dtls(self) -> bool {
        matches!(self, Kind::Iotc(_) | Kind::Cc51(_))
    }
}

/// What the camera saw.
#[derive(Default)]
struct Seen {
    client: Option<SocketAddr>,
    keepalives: u32,
    acks: u32,
    repeated: u32,
    goodbyes: u32,
    dtls_closed: bool,
    commands: Vec<Vec<u8>>,
    audio: Vec<Vec<u8>>,
}

struct Camera {
    ip: IpAddr,
    port: u16,
    seen: Arc<Mutex<Seen>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let res = self.thread.take().unwrap().join();
        if !std::thread::panicking() {
            res.unwrap();
        }
    }
}

/// The camera's side of a connection. It takes these commands:
/// `echo`, `late` (answers the second try only), `frames` and `talk`.
struct Fake {
    kind: Kind,
    id: Identity,
    seen: Arc<Mutex<Seen>>,
    /// Sends from the session port.
    session: UdpSocket,
    peer: SocketAddr,
    sid: [u8; 8],
    main: Option<Engine>,
    speaker: Option<Engine>,
    /// Logins sent on the speaker channel.
    logins: u8,
    /// Sent once more when an acknowledgement asks for it. Only used when the
    /// client turned that on in its login.
    media: Vec<Vec<u8>>,
    repeats: bool,
    seq: u16,
}

impl Camera {
    /// With `lan` it also answers on the LAN search port.
    fn start(kind: Kind, lan: bool) -> Camera {
        Self::start_at(test_ip(), kind, lan)
    }

    fn start_at(ip: IpAddr, kind: Kind, lan: bool) -> Camera {
        let session = UdpSocket::bind((ip, 0)).unwrap();
        let port = session.local_addr().unwrap().port();
        session.set_nonblocking(true).unwrap();
        let lan = lan.then(|| UdpSocket::bind((ip, PORT_LAN)).unwrap());
        if let Some(lan) = &lan {
            lan.set_nonblocking(true).unwrap();
        }
        let seen = Arc::new(Mutex::new(Seen::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let mut fake = Fake {
            kind,
            id: Identity::new(UID, ENR, MAC),
            seen: seen.clone(),
            session,
            peer: (ip, 1).into(),
            sid: [0; 8],
            main: None,
            speaker: None,
            logins: 0,
            media: vec![],
            repeats: false,
            seq: 0,
        };
        let thread = std::thread::spawn({
            let stop = stop.clone();
            move || {
                let mut buf = vec![0; 65536];
                while !stop.load(Ordering::Acquire) {
                    let mut idle = true;
                    for i in 0..2 {
                        let socket = if i == 0 {
                            Some(&fake.session)
                        } else {
                            lan.as_ref()
                        };
                        let Some(Ok((n, from))) = socket.map(|s| s.recv_from(&mut buf)) else {
                            continue;
                        };
                        idle = false;
                        fake.peer = from;
                        lock(&fake.seen).client = Some(from);
                        fake.input(&buf[..n]);
                    }
                    fake.timers();
                    if idle {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
            }
        });
        Camera {
            ip,
            port,
            seen,
            stop,
            thread: Some(thread),
        }
    }
}

impl Fake {
    fn out(&self, b: &[u8]) {
        let _ = self.session.send_to(b, self.peer);
    }

    fn input(&mut self, b: &[u8]) {
        match self.kind {
            Kind::Iotc(_) => self.iotc(&reverse_transcode_blob(b)),
            Kind::Cc51(_) => self.cc51(b),
            _ => self.plain(reverse_transcode_partial(b)),
        }
    }

    // --- DTLS cameras ---

    fn iotc(&mut self, b: &[u8]) {
        let reply = |cmd: u16, size: usize| {
            let mut r = vec![0; size];
            put(&mut r, 0, b"\x04\x02\x1a\x02");
            put16(&mut r, 4, size as u16 - 16);
            put16(&mut r, 8, cmd);
            r
        };
        match le16(b, 8) {
            0x0601 if b[16..].starts_with(UID.as_bytes()) && b[64] == 1 => {
                self.sid.copy_from_slice(&b[56..64]);
                let mut r = reply(0x0602, 88);
                put(&mut r, 16, UID.as_bytes());
                self.out(&transcode_blob(&r));
            }
            0x0402 => self.out(&transcode_blob(&reply(0x0404, 52))),
            0x0407 => self.dtls(b[14], &b[28..]),
            0x0427 => {
                assert_eq!(&b[16..24], b"keepaliv");
                lock(&self.seen).keepalives += 1;
            }
            _ => {}
        }
    }

    fn cc51(&mut self, b: &[u8]) {
        if !b.starts_with(pk::MAGIC_CC51) {
            return; // the IOTC probe
        }
        let signed = if le16(b, 4) == 0x1002 { 32 } else { 28 };
        assert_eq!(self.id.checksum(&b[..signed]), b[b.len() - 20..]);
        match le16(b, 4) {
            0x1002 => {
                self.sid.copy_from_slice(&b[16..24]);
                let mut r = b.to_vec();
                put16(&mut r, 8, 0xffff);
                put16(&mut r, 12, le16(b, 12) + 1);
                put16(&mut r, 14, 0x4321);
                let sum = self.id.checksum(&r[..32]);
                put(&mut r, 32, &sum);
                self.out(&r);
            }
            0x1202 => lock(&self.seen).keepalives += 1,
            0x1302 => lock(&self.seen).goodbyes += 1,
            0x1502 => {
                assert_eq!(le16(b, 14), 0x4321);
                self.dtls(b[13], &b[28..b.len() - 20]);
            }
            _ => {}
        }
    }

    fn engine(&self, role: Role, suites: &'static [u16]) -> Engine {
        let config = Config {
            role,
            psk: pk::derive_psk(ENR),
            identity: b"AUTHPWD_admin",
            suites,
        };
        Engine::new(config, 1, Instant::now()).unwrap()
    }

    fn dtls(&mut self, channel: u8, datagram: &[u8]) {
        let now = Instant::now();
        if channel == 1 {
            let Some(mut engine) = self.speaker.take() else {
                return;
            };
            engine.on_datagram(datagram, now);
            for m in engine.take_received() {
                if le16(&m, 0) == pk::AV_LOGIN_RESP {
                    assert_eq!(le32(&m, 20), 0x1234_5678);
                    if self.logins == 1 {
                        engine.send(&speaker_login()).unwrap(); // once more
                        self.logins = 2;
                    }
                } else {
                    lock(&self.seen).audio.push(m);
                }
            }
            self.speaker = Some(engine);
            return;
        }
        // A new hello after an earlier connection starts over.
        if self.main.as_ref().is_none_or(|e| e.failure().is_some()) {
            let suites: &[u16] = match self.kind {
                Kind::Iotc(SUITE_CHACHA) | Kind::Cc51(SUITE_CHACHA) => &[SUITE_CHACHA],
                _ => &[SUITE_CBC],
            };
            self.main = Some(self.engine(Role::Server, suites));
        }
        let mut engine = self.main.take().unwrap();
        engine.on_datagram(datagram, now);
        for m in engine.take_received() {
            self.message(&mut engine, &m);
        }
        lock(&self.seen).dtls_closed |= engine.failure().is_some();
        self.main = Some(engine);
    }

    fn message(&mut self, engine: &mut Engine, m: &[u8]) {
        let mut send = |b: &[u8]| engine.send(b).unwrap();
        match (le16(m, 0), le16(m, 16)) {
            (0x2000, _) => {
                assert!(m[24..].starts_with(b"admin\0") && m[280..].starts_with(ENR.as_bytes()));
                self.repeats = m[538] == 1;
                send(&pk::av_login_response(0));
            }
            (9, _) => {
                lock(&self.seen).acks += 1;
                for i in 0..usize::from(le16(m, 14)) {
                    let seq = le16(m, 8).wrapping_add(le16(m, 22 + 2 * i));
                    let mut again = self.media[usize::from(seq)].clone();
                    again[16] += 1;
                    send(&again);
                    lock(&self.seen).repeated += 1;
                }
            }
            (0x000c, 0x7000) => {
                let command = &m[40..];
                lock(&self.seen).commands.push(command.to_vec());
                let tries = lock(&self.seen)
                    .commands
                    .iter()
                    .filter(|c| *c == command)
                    .count();
                if command == b"silent" || command == b"late" && tries == 1 {
                    return;
                }
                let answer = pk::ioctrl(0, self.seq, &[b"re:", command].concat());
                send(&answer);
                if command == b"twice" {
                    send(&answer);
                }
                self.seq += 1;
                if command == b"frames" {
                    let video = video(200);
                    if self.repeats {
                        self.media = video.iter().enumerate().map(numbered).collect();
                        for (i, p) in self.media.iter().enumerate() {
                            if i != 1 && i != 4 {
                                send(p);
                            }
                        }
                    } else {
                        video.iter().for_each(|p| send(p));
                    }
                    // Ask for a sign of life in between.
                    if let Kind::Iotc(_) = self.kind {
                        let mut r = vec![0; 32];
                        put(&mut r, 0, b"\x04\x02\x1a\x02");
                        put16(&mut r, 8, 0x0428);
                        put(&mut r, 16, b"keepalive");
                        self.out(&transcode_blob(&r));
                    } else {
                        self.out(&self.id.cc51_keepalive(&self.sid, 1));
                    }
                }
                if command == b"talk" {
                    self.speaker = Some(self.engine(Role::Client, &[SUITE_CHACHA, SUITE_CBC]));
                    self.logins = 0;
                }
            }
            _ => {}
        }
    }

    fn timers(&mut self) {
        let now = Instant::now();
        for channel in 0..2 {
            let engine = if channel == 0 {
                &mut self.main
            } else {
                &mut self.speaker
            };
            let Some(engine) = engine else { continue };
            engine.on_timeout(now);
            if channel == 1 && engine.is_done() && self.logins == 0 {
                engine.send(&speaker_login()).unwrap();
                self.logins = 1;
            }
            for d in engine.take_datagrams() {
                let msg = match self.kind {
                    Kind::Cc51(_) => self.id.cc51_data(&self.sid, 0x4321, channel, &d),
                    _ => {
                        let mut b = pk::iotc_data(&self.sid, 0, channel, &d);
                        put16(&mut b, 8, 0x0408);
                        transcode_blob(&b)
                    }
                };
                self.out(&msg);
            }
        }
    }

    // --- Plain cameras ---

    /// A message on a channel. Content starts at 28.
    fn say(&self, channel: u8, content: &[u8]) {
        let mut b = vec![0; 28];
        put(&mut b, 0, b"\x04\x02\x12\x0a");
        put16(&mut b, 4, content.len() as u16 + 12);
        put(&mut b, 8, b"\x08\x04\x12");
        b[14] = channel;
        b.extend_from_slice(content);
        self.out(&transcode_partial(&b));
    }

    fn plain(&mut self, b: Vec<u8>) {
        let new = self.kind == Kind::S25;
        if le16(&b, 8) == 0x0601 {
            if b[16..].starts_with(UID.as_bytes()) && b[64] == 1 {
                let mut r = vec![0; 200];
                put(&mut r, 0, b"\x04\x02\x12\x02");
                put(&mut r, 8, b"\x02\x06\x12\x00");
                put(&mut r, 16, UID.as_bytes());
                self.out(&transcode_partial(&r));
            }
            return;
        }
        if b.len() == 24 && b[8] == 0x27 || b.len() == 48 && b[8] == 7 && b[32] == 0x41 {
            lock(&self.seen).keepalives += 1;
            return;
        }
        let Some(cmd) = b.get(28..) else { return };
        match (cmd[0], cmd[1]) {
            (0, 0) | (0, 0x20) if (cmd[1] == 0x20) == new => {
                assert!(cmd[24..].starts_with(b"admin\0") && cmd[281..].starts_with(b"888888"));
                let mut r = vec![0; 60];
                r[1] = if new { 0x21 } else { 0x14 };
                put(&mut r, 20, &cmd[20..24]);
                self.say(0, &r);
            }
            (0, 0x70) => {
                let (head, seq) = if new {
                    (28, le16(cmd, 10))
                } else {
                    (24, le16(cmd, 4))
                };
                assert_eq!(le32(cmd, head), 0x100);
                let command = cmd[head + 4..].to_vec();
                lock(&self.seen).commands.push(command.clone());
                let tries = lock(&self.seen)
                    .commands
                    .iter()
                    .filter(|c| **c == command)
                    .count();
                if command == b"silent" || command == b"late" && tries == 1 {
                    return;
                }
                let mut ack = vec![0; 24];
                ack[1] = 0x71;
                put16(&mut ack, 4, seq);
                self.say(0, &ack);
                let mut r = vec![0; head];
                r[1] = 0x70;
                put32(&mut r, 20, 77);
                r.extend(0x100u32.to_le_bytes());
                r.extend(b"re:");
                r.extend(&command);
                self.say(0, &r);
                if command == b"twice" {
                    self.say(0, &r);
                }
                if command == b"frames" {
                    self.plain_frames(new);
                }
            }
            (0, 0x71) | (9, 0) => lock(&self.seen).acks += 1,
            _ => {}
        }
    }

    fn plain_frames(&self, new: bool) {
        for (i, (body, info)) in frames(200).into_iter().enumerate() {
            let whole = [&body[..], &info].concat();
            let parts: Vec<_> = whole.chunks(1000).collect();
            for (n, part) in parts.iter().enumerate() {
                let last = n + 1 == parts.len();
                let mut c = vec![0; if new { 28 } else { 24 }];
                if new {
                    c[0] = 7;
                    c[1] = u8::from(last);
                    put16(&mut c, 10, (i * parts.len() + n) as u16);
                    put16(&mut c, 12, parts.len() as u16);
                    put16(&mut c, 14, if last { 0x28 } else { n as u16 });
                } else {
                    put(&mut c, 0, &[1, 3, 8]);
                    put16(&mut c, 4, i as u16);
                    put32(&mut c, 8, body.len() as u32);
                    put16(&mut c, 12, n as u16);
                    put16(&mut c, 14, info.len() as u16);
                }
                c.extend_from_slice(part);
                self.say(0, &c);
            }
        }
        let mut ping = vec![0; 24];
        put(
            &mut ping,
            0,
            b"\x04\x02\x12\x0a\x08\x00\x00\x00\x28\x04\x12\x00",
        );
        self.out(&transcode_partial(&ping));
        let mut five = vec![0; 48];
        put(
            &mut five,
            0,
            b"\x04\x02\x19\x0a\x20\x00\x04\x00\x08\x04\x12\x00",
        );
        five[14] = 5;
        self.out(&transcode_partial(&five));
    }
}

fn speaker_login() -> Vec<u8> {
    let mut b = vec![0; 570];
    put32(&mut b, 20, 0x1234_5678);
    b
}

/// Three H.264 frames: content and trailer. The second and third come from the
/// SD card.
fn frames(size: usize) -> Vec<(Vec<u8>, Vec<u8>)> {
    let frame = |i: u8| {
        let body = vec![i; size * 10 + 500];
        let mut info = vec![0; 40];
        info[0] = codec::H264;
        info[2] = u8::from(i == 1);
        info[4] = u8::from(i > 1);
        put32(&mut info, 8, u32::from(i) * 50_000);
        put32(&mut info, 12, 1_790_000_000);
        put32(&mut info, 16, body.len() as u32);
        put32(&mut info, 20, i.into());
        (body, info)
    };
    (1..=3).map(frame).collect()
}

fn video(size: usize) -> Vec<Vec<u8>> {
    let mut out = vec![];
    for (i, (body, info)) in frames(size).into_iter().enumerate() {
        let parts: Vec<_> = body.chunks(1000).collect();
        for (n, part) in parts.iter().enumerate() {
            let last = n + 1 == parts.len();
            let mut b = vec![0; 28];
            b[0] = if i == 0 { 5 } else { 7 };
            b[1] = if last { 5 } else { 0 };
            put16(&mut b, 12, parts.len() as u16);
            put16(&mut b, 14, if last { 0x28 } else { n as u16 });
            put32(&mut b, 24, i as u32 + 1);
            b.extend_from_slice(part);
            if last {
                b.extend(&info);
            }
            out.push(b);
        }
    }
    out
}

/// A video packet in the form that can be repeated.
fn numbered((seq, packet): (usize, &Vec<u8>)) -> Vec<u8> {
    let mut b = vec![0; 16];
    put(&mut b, 0, &[0x0c, packet[1], 0x0c, 0]);
    put16(&mut b, 4, seq as u16);
    b.extend_from_slice(&packet[8..]);
    b[16] = packet[0];
    b[17] = packet[1];
    put16(&mut b, 18, seq as u16);
    put16(&mut b, 24, packet.len() as u16 - 28);
    b
}

fn target(camera_ip: IpAddr, kind: Kind) -> Target {
    Target {
        host: camera_ip.to_string(),
        uid: UID.into(),
        enr: ENR.into(),
        mac: MAC.into(),
        model: "WYZE_CAKP2JFUS".into(),
        dtls: kind.is_dtls(),
    }
}

fn dial(target: &Target, lan: &[IpAddr], sweeper: &Arc<Sweeper>, secs: u64) -> Dialed {
    let dialer = Dialer {
        target,
        id: identity(target),
        lan: &|| Lan::of(lan),
        sweeper,
    };
    dialer.connect(Instant::now() + Duration::from_secs(secs))
}

type Dialed = Result<Box<dyn Transport>>;

fn no_sweep() -> Arc<Sweeper> {
    Sweeper::new(1..2, Duration::from_millis(1), Duration::ZERO)
}

const SECS: fn(u64) -> Duration = Duration::from_secs;

fn ask(link: &dyn Transport, command: &str) -> Result<Vec<u8>> {
    let want = format!("re:{command}").into_bytes();
    let has = |r: &[u8]| r.windows(want.len()).any(|w| w == want);
    link.request(command.as_bytes(), &has, SECS(5))
}

/// Discovery, login, commands, frames, speaker and goodbye.
fn use_camera(kind: Kind) {
    let camera = Camera::start(kind, true);
    let target = target(camera.ip, kind);
    let link = dial(&target, &[], &no_sweep(), 10).unwrap();
    // The session goes on at the port that the camera answered from.
    assert_eq!(link.remote_addr(), (camera.ip, camera.port).into());
    link.av_client_start(SECS(5)).unwrap();
    assert_eq!(link.has_two_way_audio(), kind.is_dtls());

    ask(&*link, "echo").unwrap();
    ask(&*link, "late").unwrap();
    // Several callers at once, each with its own answer.
    std::thread::scope(|s| {
        for i in 0..4 {
            let link = &link;
            s.spawn(move || ask(&**link, &format!("echo{i}")).unwrap());
        }
    });

    // A reply left over from one request must not answer the next.
    ask(&*link, "twice").unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let stale = link.request(b"silent", &|_| true, Duration::from_millis(300));
    assert_eq!(stale, Err(Error::Timeout));

    assert_eq!(
        link.recv_frame(Duration::from_millis(10)),
        Err(Error::Timeout)
    );
    link.send(b"frames").unwrap();
    let got: Vec<Packet> = (0..3).map(|_| link.recv_frame(SECS(5)).unwrap()).collect();
    for (i, p) in got.iter().enumerate() {
        assert_eq!(p.payload, vec![i as u8 + 1; 2500]);
        assert_eq!((p.codec, p.frame_no), (codec::H264, i as u32 + 1));
        assert_eq!((p.is_keyframe, p.playback), (i == 0, i > 0));
        assert_eq!(p.timestamp, i as u32 * 4500);
        assert_eq!(p.unix_micro, 1_790_000_000_050_000 + i as i64 * 50_000);
    }

    if kind.is_dtls() {
        for round in 1..=2 {
            assert!(link.send_audio(codec::PCML, b"x", 0, 16000, 1).is_err());
            link.send(b"talk").unwrap();
            link.start_speaker().unwrap();
            assert!(link.speaker_ready());
            link.send_audio(codec::PCML, b"hello", 7, 16000, 1).unwrap();
            let audio = || lock(&camera.seen).audio.clone();
            wait_for(|| audio().len() == round);
            let want = pk::audio_frame(1, b"hello", 7, codec::PCML, 16000, 1);
            assert_eq!(audio()[round - 1], want);
            link.stop_speaker().unwrap();
            assert!(!link.speaker_ready());
        }
    } else {
        assert!(matches!(link.start_speaker(), Err(Error::Unsupported(_))));
    }

    let seen = || lock(&camera.seen);
    wait_for(|| seen().keepalives > u32::from(!kind.is_dtls()) && seen().acks > 0);

    // Closing wakes whoever waits.
    std::thread::scope(|s| {
        let frame = s.spawn(|| link.recv_frame(SECS(20)));
        let reply = s.spawn(|| link.request(b"echo", &|_| false, SECS(20)));
        std::thread::sleep(Duration::from_millis(100));
        link.close();
        assert_eq!(frame.join().unwrap(), Err(Error::Closed));
        assert_eq!(reply.join().unwrap(), Err(Error::Closed));
    });
    link.close();
    assert_eq!(ask(&*link, "echo"), Err(Error::Closed));
    if kind.is_dtls() {
        wait_for(|| seen().dtls_closed);
    }
    if let Kind::Cc51(_) = kind {
        wait_for(|| seen().goodbyes == 3);
    }
}

#[track_caller]
fn wait_for(mut done: impl FnMut() -> bool) {
    let end = Instant::now() + SECS(5);
    while !done() {
        assert!(Instant::now() < end, "it did not happen in time");
        std::thread::sleep(Duration::from_millis(5));
    }
}

// HL_BC: the camera repeats the two packets that got lost.
#[test]
fn lost_packets_are_repeated() {
    let kind = Kind::Cc51(SUITE_CHACHA);
    let camera = Camera::start(kind, true);
    let mut target = target(camera.ip, kind);
    target.model = "HL_BC".into();
    let link = dial(&target, &[], &no_sweep(), 10).unwrap();
    link.av_client_start(SECS(5)).unwrap();
    ask(&*link, "frames").unwrap();
    for i in 1..=3 {
        assert_eq!(link.recv_frame(SECS(2)).unwrap().payload, vec![i; 2500]);
    }
    assert!(lock(&camera.seen).repeated >= 2);
}

#[test]
fn discovery_replies() {
    let id = Identity::new(UID, ENR, MAC);
    let mut iotc = vec![0; 24];
    put16(&mut iotc, 8, 0x0602);
    assert!(is_disco_reply(&transcode_blob(&iotc)));
    assert!(is_disco_reply(&id.cc51_disco(&[0; 8], 1, 0)));
    assert!(!is_disco_reply(&transcode_blob(&id.disco(&[0; 8], 1))));
    assert!(!is_disco_reply(&id.cc51_keepalive(&[0; 8], 1)));
    assert!(!is_disco_reply(b"not a reply"));
    assert!(!is_disco_reply(b""));
}

#[test]
fn iotc_cameras() {
    use_camera(Kind::Iotc(SUITE_CHACHA));
    use_camera(Kind::Iotc(SUITE_CBC));
}

#[test]
fn cc51_cameras() {
    use_camera(Kind::Cc51(SUITE_CHACHA));
    use_camera(Kind::Cc51(SUITE_CBC));
}

#[test]
fn session16_camera() {
    use_camera(Kind::S16);
}

#[test]
fn session25_camera() {
    use_camera(Kind::S25);
}

// The original client, go2rtc, gets the same from the fakes as ours does.
#[test]
#[ignore = "needs TUTK_GO_PEER"]
fn go_client_accepts_the_fakes() {
    for kind in KINDS {
        let camera = Camera::start(kind, true);
        let ip = camera.ip.to_string();
        let mode = if kind.is_dtls() { "dtls" } else { "plain" };
        let mut go = go_peer(&[&ip, "dial", mode, UID, ENR, MAC]);
        assert_eq!(go.line(), "done", "{kind:?}");
    }
}

#[test]
fn stale_address_is_found_by_uid() {
    std::thread::scope(|s| {
        for kind in KINDS {
            s.spawn(move || {
                let camera = Camera::start(kind, true);
                let nobody = test_ip();
                let mut target = target(nobody, kind);
                let link = dial(&target, &[nobody, camera.ip], &no_sweep(), 12).unwrap();
                assert_eq!(link.remote_addr().ip(), camera.ip, "{kind:?}");
                link.av_client_start(SECS(5)).unwrap();
                ask(&*link, "echo").unwrap();

                let find = |target: &Target, hosts: &[IpAddr]| {
                    let end = Instant::now() + SECS(1);
                    lan::find(&identity(target), target.dtls, &Lan::of(hosts), end)
                };
                let addr = (camera.ip, camera.port).into();
                assert_eq!(find(&target, &[camera.ip]), Ok(addr));
                assert_eq!(find(&target, &[nobody]), Err(Error::Timeout));
                target.uid = "OTHERUID0123456789AB".into();
                if !matches!(kind, Kind::Cc51(_)) {
                    assert_eq!(find(&target, &[camera.ip]), Err(Error::Timeout));
                }
            });
        }
    });
}

// Like the Floodlight V2: silent on 32761.
#[test]
fn camera_on_its_own_port_only() {
    let kind = Kind::Iotc(SUITE_CHACHA);
    let camera = Camera::start(kind, false);
    let port = u32::from(camera.port);
    let target = target(camera.ip, kind);
    let ports = port - 100..(port + 100).min(65536);
    let sweeper = Sweeper::new(ports, SECS(5), SECS(60));
    let link = dial(&target, &[], &sweeper, 20).unwrap();
    assert_eq!(link.remote_addr(), (camera.ip, camera.port).into());
    link.close();
    // The port is known now.
    let start = Instant::now();
    dial(&target, &[], &sweeper, 20).unwrap();
    assert!(start.elapsed() < SECS(3));
    // A port in the address is used as it is.
    let mut target = target;
    target.host = format!("{}:{port}", camera.ip);
    dial(&target, &[], &no_sweep(), 5).unwrap();
}

#[test]
fn only_local_addresses() {
    let start = Instant::now();
    for host in [
        "8.8.8.8",
        "1.1.1.1:32761",
        "[2606:4700::1111]:9",
        "100.64.1.1",
    ] {
        for kind in [Kind::S16, Kind::Iotc(SUITE_CBC)] {
            let mut target = target(test_ip(), kind);
            target.host = host.into();
            let res = connect(&target, SECS(10));
            let Err(Error::Io(text)) = res.map(|_| ()) else {
                panic!("{host}")
            };
            assert!(text.contains("not on the local network"), "{text}");
        }
    }
    assert!(start.elapsed() < SECS(1));
}

// Another device on the network sends well-formed replies.
#[test]
fn replies_from_other_addresses_are_ignored() {
    for kind in [Kind::S16, Kind::Iotc(SUITE_CBC), Kind::Cc51(SUITE_CBC)] {
        let camera = Camera::start(kind, true);
        let link = dial(&target(camera.ip, kind), &[], &no_sweep(), 10).unwrap();
        link.av_client_start(SECS(5)).unwrap();
        let before = link.remote_addr();
        let stranger = UdpSocket::bind((test_ip(), 0)).unwrap();
        let client = lock(&camera.seen).client.unwrap();
        for _ in 0..20 {
            stranger.send_to(&[0; 60], client).unwrap();
        }
        ask(&*link, "echo").unwrap();
        assert_eq!(link.remote_addr(), before);
    }
}

#[test]
fn silent_and_wrong_cameras() {
    std::thread::scope(|s| {
        s.spawn(|| {
            for kind in [Kind::S16, Kind::Cc51(SUITE_CBC)] {
                let start = Instant::now();
                let res = dial(&target(test_ip(), kind), &[], &no_sweep(), 2);
                assert_eq!(res.map(|_| ()), Err(Error::Timeout));
                assert!(start.elapsed() < SECS(3));
            }
        });
        s.spawn(|| {
            // The right address, but keys of another camera.
            let kind = Kind::Iotc(SUITE_CHACHA);
            let camera = Camera::start(kind, true);
            let mut target = target(camera.ip, kind);
            target.enr = "another".into();
            let res = dial(&target, &[], &no_sweep(), 8).map(|_| ());
            assert!(
                matches!(res, Err(Error::Timeout | Error::Auth(_))),
                "{res:?}"
            );
        });
    });
}
