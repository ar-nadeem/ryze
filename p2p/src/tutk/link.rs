//! Cameras with DTLS. Datagrams travel in one of two outer protocols, IOTC or
//! CC51. On channel 0 we are the DTLS client and receive pictures; on channel
//! 1 the camera is the client and receives what its speaker plays.

use super::bytes::{le16, le32, put32};
use super::crypto::{reverse_transcode_blob, transcode_blob};
use super::dtls::{Config, DtlsConn, Role, SUITE_CBC, SUITE_CHACHA};
use super::frame::{CH_AUDIO, CH_I_VIDEO, CH_P_VIDEO, FrameHandler};
use super::helpers::{gen_session_id, unix_millis, unix_seconds};
use super::net::{Peer, Udp};
use super::packets::{self as pk, Identity};
use super::queue::{PopError, Queue, Turn, lock};
use super::reliable::{MediaGap, ReliableMedia};
use crate::transport::{Error, Packet, Result, Transport};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const DTLS_IDENTITY: &[u8] = b"AUTHPWD_admin";
/// Older firmware (Doorbell v1, WYZEDB3 4.25) has only the CBC suite. Newer
/// cameras take the first one.
const CLIENT_SUITES: &[u16] = &[SUITE_CHACHA, SUITE_CBC];
const SPEAKER_SUITES: &[u16] = &[SUITE_CBC];

const MAIN: u8 = 0;
const SPEAKER: u8 = 1;

/// Limit of each step while connecting.
const STEP: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(1);

/// What discovery agreed on with the camera.
pub(super) struct Found {
    peer: Peer,
    sid: [u8; 8],
    /// Set by CC51 cameras; the others speak IOTC.
    ticket: Option<u16>,
}

/// The probes of a discovery: for IOTC and for CC51 cameras.
pub(super) fn probes(id: &Identity, sid: &[u8; 8]) -> [Vec<u8>; 2] {
    [transcode_blob(&id.disco(sid, 1)), id.cc51_disco(sid, 0, 0)]
}

/// Looks for the camera on the given ports of `ip` until `deadline`.
pub(super) fn discover(
    id: &Identity,
    ip: IpAddr,
    ports: &[u16],
    deadline: Instant,
) -> Result<Found> {
    let udp = Udp::open(ip)?;
    let mut sid = gen_session_id();
    let [iotc, cc51] = probes(id, &sid);
    while Instant::now() < deadline {
        for &port in ports {
            let _ = udp.send(&iotc, (ip, port).into());
            let _ = udp.send(&cc51, (ip, port).into());
        }
        if !ports.contains(&pk::PORT_CC51) {
            let _ = udp.send(&cc51, (ip, pk::PORT_CC51).into());
        }
        let until = deadline.min(Instant::now() + Duration::from_millis(100));
        while let Some((data, from)) = udp.recv(until)? {
            if from.ip() != ip {
                continue;
            }
            let ticket = if pk::is_cc51_disco(&data) {
                sid.copy_from_slice(&data[16..24]);
                Some(le16(&data, 14))
            } else if !data.starts_with(pk::MAGIC_CC51)
                && pk::is_disco_reply(&reverse_transcode_blob(&data))
            {
                None
            } else {
                continue;
            };
            let peer = Peer::new(udp, from);
            return Ok(Found { peer, sid, ticket });
        }
    }
    Err(Error::Timeout)
}

/// Finishes the exchange that `discover` began.
fn open_session(found: &Found, id: &Identity, deadline: Instant) -> Result<()> {
    let Found { peer, sid, ticket } = found;
    let request = match ticket {
        Some(ticket) => id.cc51_disco(sid, 2, *ticket),
        None => {
            peer.send(&transcode_blob(&id.disco(sid, 2)))?;
            std::thread::sleep(Duration::from_millis(100));
            transcode_blob(&id.session(sid, unix_seconds()))
        }
    };
    peer.send_and_wait(&[request], &[], deadline, |data, from| {
        let done = match ticket {
            Some(_) => pk::is_cc51_disco(data) && le16(data, 8) == 0xffff && le16(data, 12) == 3,
            None => le16(&reverse_transcode_blob(data), 8) == pk::CMD_SESSION_RES,
        };
        done.then(|| peer.set_addr(from))
    })
}

/// The outer protocol: wraps and sends datagrams of both channels.
struct Wire {
    peer: Peer,
    id: Identity,
    sid: [u8; 8],
    ticket: Option<u16>,
    /// Shared by both channels. Held while sending, so numbers leave in order.
    seq: Mutex<u16>,
}

/// What a packet from the camera holds.
enum Incoming {
    Dtls(u8, Vec<u8>),
    Keepalive(Vec<u8>),
    Nothing,
}

impl Wire {
    fn send_dtls(&self, channel: u8, datagram: &[u8]) -> Result<()> {
        let mut seq = lock(&self.seq);
        if let Some(ticket) = self.ticket {
            let msg = self.id.cc51_data(&self.sid, ticket, channel, datagram);
            return self.peer.send(&msg);
        }
        let msg = pk::iotc_data(&self.sid, *seq, channel, datagram);
        *seq = seq.wrapping_add(1);
        self.peer.send(&transcode_blob(&msg))
    }

    fn parse(&self, data: &[u8]) -> Incoming {
        if self.ticket.is_some() && data.starts_with(pk::MAGIC_CC51) {
            return match le16(data, 4) {
                pk::CC51_KEEPALIVE if data.len() >= pk::CC51_KEEPALIVE_SIZE => {
                    Incoming::Keepalive(vec![])
                }
                pk::CC51_DTLS if data.len() >= pk::CC51_HEADER + pk::CC51_AUTH => {
                    let end = data.len() - pk::CC51_AUTH;
                    Incoming::Dtls(data[13], data[pk::CC51_HEADER..end].to_vec())
                }
                _ => Incoming::Nothing,
            };
        }
        let data = reverse_transcode_blob(data);
        match le16(&data, 8) {
            pk::CMD_KEEPALIVE_RES if data.len() > 24 => Incoming::Keepalive(data[16..].to_vec()),
            pk::CMD_DATA_RX if data.len() > 28 => Incoming::Dtls(data[14], data[28..].to_vec()),
            _ => Incoming::Nothing,
        }
    }
}

/// Counters of the AV messages we send on channel 0.
struct Outgoing {
    av_seq: u32,
    cmd_seq: u16,
    ack: pk::AckState,
}

impl Outgoing {
    fn next(&mut self) -> u32 {
        let seq = self.av_seq;
        self.av_seq = seq.wrapping_add(1);
        seq
    }
}

#[derive(Default)]
struct Speaker {
    conn: Option<Arc<DtlsConn>>,
    /// The camera logged in and takes sound.
    ready: bool,
    frames: u32,
}

struct Shared {
    wire: Arc<Wire>,
    client: DtlsConn,
    psk: [u8; 32],
    enr: String,
    replies: Queue<Vec<u8>>,
    frames: Queue<Packet>,
    requests: Turn,
    outgoing: Mutex<Outgoing>,
    /// Only for models that need repeats of lost packets.
    reliable: Option<Mutex<ReliableMedia>>,
    /// Held while an acknowledgement is built and sent, so they stay in order.
    acking: Mutex<()>,
    speaker: Mutex<Speaker>,
    /// The camera may begin its handshake before we are ready for it.
    early: Queue<Vec<u8>>,
    speaker_start: Mutex<()>,
    two_way: AtomicBool,
    closed: AtomicBool,
    error: Mutex<Option<Error>>,
}

pub(super) struct Link {
    shared: Arc<Shared>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl Link {
    /// Opens the session at a discovered camera. `resend` is for models whose
    /// keyframes span hundreds of packets.
    pub fn start(
        found: Found,
        id: Identity,
        enr: &str,
        resend: bool,
        deadline: Instant,
    ) -> Result<Link> {
        let step = || deadline.min(Instant::now() + STEP);
        open_session(&found, &id, step()).inspect_err(|_| {
            if found.ticket.is_some() {
                say_goodbye(&found.peer, &id, &found.sid);
            }
        })?;

        let psk = pk::derive_psk(enr);
        let wire = Arc::new(Wire {
            peer: found.peer,
            id,
            sid: found.sid,
            ticket: found.ticket,
            seq: Mutex::new(0),
        });
        let config = Config {
            role: Role::Client,
            psk,
            identity: DTLS_IDENTITY,
            suites: CLIENT_SUITES,
        };
        let shared = Arc::new(Shared {
            client: open_dtls(&wire, config, MAIN)?,
            wire,
            psk,
            enr: enr.into(),
            replies: Queue::new(16),
            frames: Queue::new(128),
            requests: Turn::new(),
            outgoing: Mutex::new(Outgoing {
                av_seq: 0,
                cmd_seq: 0,
                ack: pk::AckState::new(),
            }),
            reliable: resend.then(|| Mutex::new(ReliableMedia::new())),
            acking: Mutex::new(()),
            speaker: Mutex::default(),
            early: Queue::new(64),
            speaker_start: Mutex::new(()),
            two_way: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            error: Mutex::new(None),
        });
        // Dropping the link on an error below ends the reader again.
        let link = Link {
            shared,
            threads: Mutex::default(),
        };
        link.spawn(Shared::read_packets);
        link.shared.client.handshake(step())?;
        link.spawn(Shared::read_messages);
        Ok(link)
    }

    fn spawn(&self, run: impl FnOnce(&Shared) -> Result<()> + Send + 'static) {
        let shared = self.shared.clone();
        let thread = std::thread::spawn(move || {
            if let Err(e) = run(&shared) {
                shared.fail(e);
            }
        });
        lock(&self.threads).push(thread);
    }
}

/// Ends the session at a CC51 camera, which else keeps it until it times out.
fn say_goodbye(peer: &Peer, id: &Identity, sid: &[u8; 8]) {
    let goodbye = id.cc51_close(sid, unix_seconds());
    for _ in 0..3 {
        let _ = peer.send(&goodbye);
    }
}

fn open_dtls(wire: &Arc<Wire>, config: Config, channel: u8) -> Result<DtlsConn> {
    let wire = wire.clone();
    DtlsConn::new(config, unix_seconds(), move |datagram| {
        wire.send_dtls(channel, datagram)
    })
}

impl From<MediaGap> for Error {
    fn from(_: MediaGap) -> Self {
        Error::Protocol("a lost video packet was not repeated in time".into())
    }
}

impl Shared {
    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// Ends the session, keeping the first error for whoever asks.
    fn fail(&self, error: Error) {
        if !self.is_closed() {
            lock(&self.error).get_or_insert(error);
        }
        self.shut();
    }

    fn shut(&self) {
        self.closed.store(true, Ordering::Release);
        self.replies.close();
        self.frames.close();
        self.requests.close();
    }

    fn error(&self, e: PopError) -> Error {
        match e {
            PopError::Timeout => Error::Timeout,
            PopError::Closed => lock(&self.error).clone().unwrap_or(Error::Closed),
        }
    }

    /// Thread: takes packets off the socket and passes DTLS on.
    fn read_packets(&self) -> Result<()> {
        let mut keepalives = 0u32;
        while !self.is_closed() {
            let until = Instant::now() + Duration::from_millis(100);
            let peer = &self.wire.peer;
            let Some((data, from)) = peer.recv(until)? else {
                continue;
            };
            peer.set_addr(from);
            match self.wire.parse(&data) {
                Incoming::Dtls(MAIN, datagram) => self.client.input(&datagram),
                Incoming::Dtls(SPEAKER, datagram) => {
                    let speaker = lock(&self.speaker);
                    match speaker.conn.clone() {
                        Some(conn) => {
                            drop(speaker);
                            conn.input(&datagram);
                        }
                        None => self.early.push(datagram),
                    }
                }
                Incoming::Keepalive(data) => {
                    let answer = if self.wire.ticket.is_some() {
                        keepalives = keepalives.wrapping_add(2);
                        self.wire.id.cc51_keepalive(&self.wire.sid, keepalives)
                    } else {
                        transcode_blob(&pk::iotc_keepalive(&data))
                    };
                    let _ = peer.send(&answer);
                }
                Incoming::Dtls(..) | Incoming::Nothing => {}
            }
        }
        Ok(())
    }

    /// Thread: sorts the decrypted messages of channel 0.
    fn read_messages(&self) -> Result<()> {
        let mut handler = FrameHandler::default();
        loop {
            let data = self.client.recv(None)?;
            if data.len() < 2 {
                continue;
            }
            let now = Instant::now();
            if let Some(reliable) = &self.reliable {
                let handled = lock(reliable).handle(&data, now)?;
                if let Some(stats) = handled.stats {
                    self.client.send(&stats)?;
                }
                for packet in &handled.packets {
                    handler.handle(packet, now, &self.frames);
                }
                if handled.consumed {
                    // Answer repeat requests and frame ends at once.
                    if data[0] == 0x0c && data[1] & 5 != 0 {
                        self.send_ack()?;
                    }
                    continue;
                }
            }
            match le16(&data, 0) {
                pk::AV_LOGIN_RESP | pk::AV_IOCTRL | pk::AV_CHANNEL_MSG => self.replies.push(data),
                pk::PROTO_VERSION => {
                    lock(&self.outgoing).ack.received(&data);
                    self.replies.push(data);
                }
                _ if matches!(data[0], CH_AUDIO | CH_I_VIDEO | CH_P_VIDEO) => {
                    handler.handle(&data, now, &self.frames);
                }
                _ => {}
            }
        }
    }

    /// Thread: acknowledges regularly, or the camera stops sending.
    fn send_acks(&self) -> Result<()> {
        // At 100 ms repeats arrive in time, but under pressure the camera
        // still skips groups of frames.
        let interval = match self.reliable {
            Some(_) => Duration::from_millis(20),
            None => Duration::from_millis(100),
        };
        let mut next = Instant::now() + interval;
        loop {
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
            if self.is_closed() {
                return Ok(());
            }
            self.send_ack()?;
            // After a stall, go on from now instead of catching up in a burst.
            next = (next + interval).max(Instant::now());
        }
    }

    fn send_ack(&self) -> Result<()> {
        let _order = lock(&self.acking);
        let now_ms = unix_millis();
        let ack = if let Some(reliable) = &self.reliable {
            let mut ack = lock(reliable).ack(Instant::now(), now_ms)?;
            put32(&mut ack, 4, lock(&self.outgoing).next());
            ack
        } else {
            let mut out = lock(&self.outgoing);
            let seq = out.next();
            out.ack.build(seq, now_ms)
        };
        self.client.send(&ack)
    }

    fn command(&self, payload: &[u8]) -> Vec<u8> {
        let mut out = lock(&self.outgoing);
        let (seq, cmd) = (out.next(), out.cmd_seq);
        out.cmd_seq = cmd.wrapping_add(1);
        pk::ioctrl(seq, cmd, payload)
    }

    /// Waits for the camera's handshake on the speaker channel and for its
    /// login there.
    fn open_speaker(&self, conn: &DtlsConn) -> Result<()> {
        conn.handshake(Instant::now() + STEP)?;
        let login = conn.recv(Some(Instant::now() + STEP))?;
        if login.len() < 24 {
            return Err(Error::Protocol("the speaker login is too short".into()));
        }
        let answer = pk::av_login_response(le32(&login, 20));
        conn.send(&answer)?;
        // The camera may repeat its login.
        if conn
            .recv(Some(Instant::now() + Duration::from_millis(500)))
            .is_ok()
        {
            conn.send(&answer)?;
        }
        Ok(())
    }
}

impl Transport for Link {
    fn av_client_start(&self, timeout: Duration) -> Result<()> {
        let shared = &self.shared;
        let deadline = Some(Instant::now() + timeout);
        let error = |e| shared.error(e);
        let _turn = shared.requests.take(deadline).map_err(error)?;
        let [first, second] =
            pk::av_logins(&shared.enr, &gen_session_id(), shared.reliable.is_some());
        shared.client.send(&first)?;
        std::thread::sleep(Duration::from_millis(10));
        shared.client.send(&second)?;
        loop {
            let data = shared.replies.pop(deadline).map_err(error)?;
            if data.len() >= 32 && le16(&data, 0) == pk::AV_LOGIN_RESP {
                shared.two_way.store(data[31] == 1, Ordering::Release);
                shared.send_ack()?;
                self.spawn(Shared::send_acks);
                return Ok(());
            }
        }
    }

    fn request(
        &self,
        payload: &[u8],
        matches: &(dyn Fn(&[u8]) -> bool + Sync),
        timeout: Duration,
    ) -> Result<Vec<u8>> {
        let shared = &self.shared;
        let deadline = Instant::now() + timeout;
        let _turn = shared
            .requests
            .take(Some(deadline))
            .map_err(|e| shared.error(e))?;
        // A late reply to an earlier request could match this one.
        shared.replies.clear();
        let command = shared.command(payload);
        let mut resend = Instant::now();
        loop {
            if Instant::now() >= resend {
                shared.client.send(&command)?;
                resend += RETRY;
            }
            match shared.replies.pop(Some(resend.min(deadline))) {
                Ok(data) => {
                    shared.send_ack()?;
                    if matches(&data) {
                        return Ok(data);
                    }
                }
                Err(PopError::Timeout) if Instant::now() < deadline => {}
                Err(e) => return Err(shared.error(e)),
            }
        }
    }

    fn send(&self, payload: &[u8]) -> Result<()> {
        self.shared.client.send(&self.shared.command(payload))
    }

    fn recv_frame(&self, timeout: Duration) -> Result<Packet> {
        let frame = self.shared.frames.pop(Some(Instant::now() + timeout));
        frame.map_err(|e| self.shared.error(e))
    }

    fn send_audio(
        &self,
        codec: u8,
        payload: &[u8],
        timestamp_us: u32,
        sample_rate: u32,
        channels: u8,
    ) -> Result<()> {
        let mut speaker = lock(&self.shared.speaker);
        let Some(conn) = speaker.conn.clone().filter(|_| speaker.ready) else {
            return Err(Error::Protocol("the speaker is not started".into()));
        };
        speaker.frames = speaker.frames.wrapping_add(1);
        let frame = pk::audio_frame(
            speaker.frames,
            payload,
            timestamp_us,
            codec,
            sample_rate,
            channels,
        );
        drop(speaker);
        conn.send(&frame)
    }

    fn start_speaker(&self) -> Result<()> {
        let shared = &self.shared;
        let _one = lock(&shared.speaker_start);
        if self.speaker_ready() {
            return Ok(());
        }
        let config = Config {
            role: Role::Server,
            psk: shared.psk,
            identity: DTLS_IDENTITY,
            suites: SPEAKER_SUITES,
        };
        let conn = Arc::new(open_dtls(&shared.wire, config, SPEAKER)?);
        lock(&shared.speaker).conn = Some(conn.clone());
        if shared.is_closed() {
            // `close` may have come before it could see the new connection.
            self.stop_speaker()?;
            return Err(Error::Closed);
        }
        while let Ok(datagram) = shared.early.pop(Some(Instant::now())) {
            conn.input(&datagram);
        }
        let res = shared.open_speaker(&conn);
        let mut speaker = lock(&shared.speaker);
        match res {
            // `stop_speaker` or `close` may have come meanwhile.
            Ok(()) if speaker.conn.is_none() => Err(Error::Closed),
            Ok(()) => {
                speaker.ready = true;
                Ok(())
            }
            Err(e) => {
                *speaker = Speaker::default();
                drop(speaker);
                conn.close();
                Err(e)
            }
        }
    }

    fn stop_speaker(&self) -> Result<()> {
        let speaker = std::mem::take(&mut *lock(&self.shared.speaker));
        if let Some(conn) = speaker.conn {
            conn.close();
        }
        Ok(())
    }

    fn speaker_ready(&self) -> bool {
        lock(&self.shared.speaker).ready
    }

    fn has_two_way_audio(&self) -> bool {
        self.shared.two_way.load(Ordering::Acquire)
    }

    fn remote_addr(&self) -> SocketAddr {
        self.shared.wire.peer.addr()
    }

    fn close(&self) {
        let shared = &self.shared;
        shared.shut();
        let mut threads = lock(&self.threads);
        if threads.is_empty() {
            return; // closed already
        }
        let wire = &shared.wire;
        if wire.ticket.is_some() {
            say_goodbye(&wire.peer, &wire.id, &wire.sid);
        }
        let _ = self.stop_speaker();
        shared.client.close();
        for thread in threads.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junk_is_no_packet() {
        let ip = super::super::testing::test_ip();
        for ticket in [None, Some(1)] {
            let wire = Wire {
                peer: Peer::new(Udp::open(ip).unwrap(), (ip, 9).into()),
                id: Identity::new("uid", "enr", "mac"),
                sid: [0; 8],
                ticket,
                seq: Mutex::new(0),
            };
            for n in 0..100 {
                for cmd in [pk::CC51_DTLS, pk::CC51_KEEPALIVE, 7] {
                    let mut cc51 = [pk::MAGIC_CC51, &[0; 100]].concat();
                    super::super::bytes::put16(&mut cc51, 4, cmd);
                    let got = wire.parse(&cc51[..n]);
                    let whole = ticket.is_some() && cmd != 7 && n >= 48;
                    assert_eq!(!matches!(got, Incoming::Nothing), whole, "{n}");
                }
                for cmd in [pk::CMD_DATA_RX, pk::CMD_KEEPALIVE_RES] {
                    let mut iotc = vec![0; n];
                    super::super::bytes::put16(&mut iotc, 8, cmd);
                    wire.parse(&transcode_blob(&iotc));
                }
            }
        }
    }
}
