//! Cameras without DTLS: scrambled TUTK packets over UDP, session types 16
//! and 25. Login and command wrapping follow wyzecam, which the reference
//! client copies; seen to work on WYZEC1 firmware 3.9.4.35.

use super::codec;
use super::crypto::{reverse_transcode_partial, transcode_partial};
use super::frame::{CH_AUDIO, CH_I_VIDEO, FrameInfo, ts_step};
use super::helpers::{gen_session_id, unix_millis};
use super::net::{Peer, Udp};
use super::packets::{
    STAGE_DIRECT, STAGE_SEARCH, ack_channel_5, ack_ping, connect_by_uid, is_disco_reply,
};
use super::queue::{PopError, Turn, lock, wait};
use super::session::{Inbox, Msg, Out, Session, Session16, Session25, use_session_25};
use crate::transport::{Error, Packet, Result, Transport};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Cameras without DTLS take these instead of the ENR.
const USER: &str = "admin";
const PASSWORD: &str = "888888";

/// Message type that wraps a Wyze "HL" command (IOTYPE_USER_DEFINED_START).
const HL_TYPE: u32 = 0x100;

const TRIES: u32 = 5;
const RETRY: Duration = Duration::from_secs(1);
const NO_SPEAKER: Error = Error::Unsupported("two-way audio");

/// Camera timestamps as a steady microsecond clock.
#[derive(Default)]
struct Clock {
    last: Option<u32>,
    total: u64,
}

impl Clock {
    fn update(&mut self, raw: u32) -> u64 {
        if let Some(last) = self.last.replace(raw) {
            self.total += u64::from(ts_step(last, raw));
        }
        self.total
    }
}

pub(super) struct Plain {
    shared: Arc<Shared>,
    reader: Mutex<Option<JoinHandle<()>>>,
    /// Video and audio clock.
    clocks: Mutex<(Clock, Clock)>,
}

struct Shared {
    peer: Peer,
    /// Also held while sending, so that sequence numbers leave in order.
    session: Mutex<Session>,
    inbox: Arc<Inbox>,
    /// The camera acknowledged the command being sent.
    acked: Mutex<bool>,
    ack: Condvar,
    sending: Turn,
    requests: Turn,
    closed: AtomicBool,
    error: Mutex<Option<Error>>,
}

impl Plain {
    /// Also searches through `broadcasts`: these cameras answer from another
    /// port than the one asked, which Windows Firewall only lets through as the
    /// reply to a broadcast. Only the camera at `addr` is listened to.
    pub fn dial(
        addr: SocketAddr,
        broadcasts: &[IpAddr],
        uid: &str,
        deadline: Instant,
    ) -> Result<Plain> {
        let udp = Udp::open(addr.ip())?;
        if !broadcasts.is_empty() {
            udp.allow_broadcast()?;
        }
        let also: Vec<_> = broadcasts
            .iter()
            .map(|&ip| SocketAddr::new(ip, addr.port()))
            .collect();
        let peer = Peer::new(udp, addr);
        let sid = gen_session_id();
        let send = |msg: &[u8]| peer.send(&transcode_partial(msg));

        let search = transcode_partial(&connect_by_uid(STAGE_SEARCH, uid, &sid));
        let version = peer.send_and_wait(&[search], &also, deadline, |data, from| {
            peer.set_addr(from);
            let msg = reverse_transcode_partial(data);
            is_disco_reply(&msg).then(|| msg[2])
        })?;
        send(&connect_by_uid(STAGE_DIRECT, uid, &sid))?;

        // Both session types send the same login.
        let inbox = Arc::new(Inbox::new());
        let session = Session16::new(&sid, inbox.clone());
        let logins = [false, true].map(|new| {
            transcode_partial(&session.client_start(new, USER, PASSWORD, unix_millis()))
        });
        let login = peer.send_and_wait(&logins, &[], deadline, |data, from| {
            peer.set_addr(from);
            let msg = reverse_transcode_partial(data);
            (msg.len() >= 84 && msg[28] == 0 && matches!(msg[29], 0x14 | 0x21)).then_some(msg)
        })?;
        let session = match use_session_25(version, &login) {
            true => Session::S25(Session25::new(&sid, inbox.clone())),
            false => Session::S16(session),
        };

        let shared = Arc::new(Shared {
            peer,
            session: Mutex::new(session),
            inbox,
            acked: Mutex::new(false),
            ack: Condvar::new(),
            sending: Turn::new(),
            requests: Turn::new(),
            closed: AtomicBool::new(false),
            error: Mutex::new(None),
        });
        let reader = std::thread::spawn({
            let shared = shared.clone();
            move || {
                if let Err(e) = shared.read_all() {
                    lock(&shared.error).get_or_insert(e);
                }
                shared.shut();
            }
        });
        Ok(Plain {
            shared,
            reader: Mutex::new(Some(reader)),
            clocks: Mutex::default(),
        })
    }

    /// Makes a packet of a frame, unless it has no usable trailer.
    fn packet(&self, info: &[u8], payload: Vec<u8>) -> Option<Packet> {
        let info = FrameInfo::parse(info, info.len())?;
        if payload.is_empty() {
            return None;
        }
        let mut clocks = lock(&self.clocks);
        let mut packet = Packet {
            codec: info.codec,
            payload,
            is_keyframe: info.is_keyframe(),
            frame_no: info.frame_no,
            unix_micro: info.unix_micro(),
            ..Packet::default()
        };
        let (micros, rate) = if codec::is_audio(info.codec) {
            packet.channel = CH_AUDIO;
            packet.sample_rate = info.sample_rate();
            packet.channels = info.channels();
            (clocks.1.update(info.timestamp), packet.sample_rate)
        } else {
            packet.channel = CH_I_VIDEO;
            packet.playback = info.is_playback();
            (clocks.0.update(info.timestamp), 90000)
        };
        packet.timestamp = (micros * u64::from(rate) / 1_000_000) as u32;
        Some(packet)
    }
}

impl Shared {
    fn read_all(&self) -> Result<()> {
        let mut out = Out::new();
        while !self.closed.load(Ordering::Acquire) {
            let until = Instant::now() + Duration::from_millis(100);
            let Some((data, from)) = self.peer.recv(until)? else {
                continue;
            };
            self.peer.set_addr(from);
            let msg = reverse_transcode_partial(&data);
            let mut session = lock(&self.session);
            let res = handle(&mut session, msg, &mut out);
            for reply in out.drain(..) {
                // The camera repeats what it gets no answer to.
                let _ = self.peer.send(&transcode_partial(&reply));
            }
            drop(session);
            if res == Msg::CommandAck {
                *lock(&self.acked) = true;
                self.ack.notify_all();
            }
        }
        Ok(())
    }

    fn shut(&self) {
        self.closed.store(true, Ordering::Release);
        self.inbox.commands.close();
        self.inbox.frames.close();
        self.sending.close();
        self.requests.close();
        // Taking the lock keeps a sender from missing this between its check
        // and its wait.
        drop(lock(&self.acked));
        self.ack.notify_all();
    }

    fn error(&self, e: PopError) -> Error {
        match e {
            PopError::Timeout => Error::Timeout,
            PopError::Closed => lock(&self.error).clone().unwrap_or(Error::Closed),
        }
    }

    /// Sends a command until the camera acknowledges it.
    fn command(&self, payload: &[u8], deadline: Option<Instant>) -> Result<()> {
        let _turn = self.sending.take(deadline).map_err(|e| self.error(e))?;
        *lock(&self.acked) = false;
        let msg = lock(&self.session).command(HL_TYPE, payload);
        for _ in 0..TRIES {
            {
                let mut session = lock(&self.session);
                let mut out = Out::new();
                session.write(0, msg.clone(), &mut out);
                for msg in out {
                    self.peer.send(&transcode_partial(&msg))?;
                }
            }
            let retry = Instant::now() + RETRY;
            let until = deadline.map_or(retry, |d| d.min(retry));
            let mut acked = lock(&self.acked);
            loop {
                if *acked {
                    return Ok(());
                }
                if self.closed.load(Ordering::Acquire) {
                    return Err(self.error(PopError::Closed));
                }
                let expired;
                (acked, expired) = wait(&self.ack, acked, Some(until));
                if expired {
                    break;
                }
            }
            if deadline.is_some_and(|d| Instant::now() >= d) {
                break;
            }
        }
        Err(Error::Timeout)
    }
}

/// ```text
/// 0   0402      TUTK magic
/// 2   120a      TUTK version (120a, 190a...)
/// 4   0800      size without this header
/// 6   0000      sequence of the channel
/// 8   28041200  message type
/// 14  0100      channel (not in all messages)
/// 28  0700      content (not in all messages)
/// ```
fn handle(session: &mut Session, msg: Vec<u8>, out: &mut Out) -> Msg {
    match (msg[8], msg[14], msg.len()) {
        (0x08, channel @ (0 | 1), 28..) => return session.read(channel, &msg[28..], out),
        (0x08, 5, 48) => out.push(ack_channel_5(msg)),
        (0x28, _, 24) => out.push(ack_ping(msg)),
        _ => return Msg::Unknown,
    }
    Msg::Other
}

impl Transport for Plain {
    /// `dial` has logged in already.
    fn av_client_start(&self, _: Duration) -> Result<()> {
        Ok(())
    }

    fn request(
        &self,
        payload: &[u8],
        matches: &(dyn Fn(&[u8]) -> bool + Sync),
        timeout: Duration,
    ) -> Result<Vec<u8>> {
        let shared = &self.shared;
        let deadline = Some(Instant::now() + timeout);
        let error = |e| shared.error(e);
        let _turn = shared.requests.take(deadline).map_err(error)?;
        // A late reply to an earlier request could match this one.
        shared.inbox.commands.clear();
        shared.command(payload, deadline)?;
        loop {
            let (_, data) = shared.inbox.commands.pop(deadline).map_err(error)?;
            if matches(&data) {
                return Ok(data);
            }
        }
    }

    fn send(&self, payload: &[u8]) -> Result<()> {
        self.shared.command(payload, None)
    }

    fn recv_frame(&self, timeout: Duration) -> Result<Packet> {
        let deadline = Some(Instant::now() + timeout);
        loop {
            let frame = self.shared.inbox.frames.pop(deadline);
            let (info, payload) = frame.map_err(|e| self.shared.error(e))?;
            if let Some(packet) = self.packet(&info, payload) {
                return Ok(packet);
            }
        }
    }

    fn send_audio(&self, _: u8, _: &[u8], _: u32, _: u32, _: u8) -> Result<()> {
        Err(NO_SPEAKER)
    }

    fn start_speaker(&self) -> Result<()> {
        Err(NO_SPEAKER)
    }

    fn stop_speaker(&self) -> Result<()> {
        Ok(())
    }

    fn speaker_ready(&self) -> bool {
        false
    }

    fn has_two_way_audio(&self) -> bool {
        false
    }

    fn remote_addr(&self) -> SocketAddr {
        self.shared.peer.addr()
    }

    fn close(&self) {
        self.shared.shut();
        if let Some(reader) = lock(&self.reader).take() {
            let _ = reader.join();
        }
    }
}

impl Drop for Plain {
    fn drop(&mut self) {
        self.close();
    }
}
