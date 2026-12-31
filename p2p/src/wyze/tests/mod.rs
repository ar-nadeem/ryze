mod media;
mod session;
mod vectors;

use crate::transport::{Error, Packet, Result, Target, Transport};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Commands and payloads.
pub type Replies = Vec<(u16, Vec<u8>)>;

/// Answers a command (id, payload) with replies (id, payload).
type Script = dyn Fn(u16, &[u8]) -> Replies + Send + Sync;

/// Codec, data, time, sample rate and channels.
type Sound = (u8, Vec<u8>, u32, u32, u8);
type Hook = dyn Fn(u16) + Send;

/// A camera made of a script and a list of packets.
pub struct Fake {
    script: Box<Script>,
    /// Every command as it went out, HL header included.
    pub sent: Mutex<Vec<Vec<u8>>>,
    pub packets: Mutex<VecDeque<Packet>>,
    arrived: Condvar,
    pub audio: Mutex<Vec<Sound>>,
    pub closed: AtomicBool,
    pub speaker: AtomicBool,
    pub two_way: AtomicBool,
    pub starts: AtomicUsize,
    /// Bytes in front of the HL frame of every reply.
    pub envelope: usize,
    /// Called while a request is being answered.
    pub during_request: Mutex<Option<Box<Hook>>>,
}

pub fn hl_parts(frame: &[u8]) -> (u16, Vec<u8>) {
    let (cmd, payload) = super::hl::parse(frame).expect("an HL frame");
    (cmd, payload.to_vec())
}

pub fn challenge(status: u8) -> Vec<u8> {
    let mut p = vec![status];
    p.extend_from_slice(b"0123456789ABCDEF");
    p
}

const SIGNED_IN: &str = r#"{"connectionRes":"1","cameraInfo":{"basicInfo":{"firmware":"4.52"},"channelRequestResult":{"audio":"1","video":"1"}}}"#;

/// Signs in, and answers every other command with "1".
pub fn friendly(cmd: u16, _: &[u8]) -> Vec<(u16, Vec<u8>)> {
    match cmd {
        10000 => vec![(10001, challenge(3))],
        10002 => vec![(10003, SIGNED_IN.into())],
        other => vec![(other + 1, vec![1])],
    }
}

impl Fake {
    pub fn new(
        script: impl Fn(u16, &[u8]) -> Vec<(u16, Vec<u8>)> + Send + Sync + 'static,
        packets: Vec<Packet>,
    ) -> Arc<Self> {
        Arc::new(Self {
            script: Box::new(script),
            sent: Mutex::default(),
            packets: Mutex::new(packets.into()),
            arrived: Condvar::new(),
            audio: Mutex::default(),
            closed: AtomicBool::new(false),
            speaker: AtomicBool::new(false),
            two_way: AtomicBool::new(true),
            starts: AtomicUsize::new(0),
            envelope: 0,
            during_request: Mutex::default(),
        })
    }

    /// Runs `hook` while a request is being answered.
    pub fn on_request(&self, hook: impl Fn(u16) + Send + 'static) {
        *self.during_request.lock().unwrap() = Some(Box::new(hook));
    }

    pub fn sent(&self) -> Vec<(u16, Vec<u8>)> {
        self.sent.lock().unwrap().iter().map(|f| hl_parts(f)).collect()
    }

    pub fn forget(&self) {
        self.sent.lock().unwrap().clear();
    }

    pub fn push(&self, packet: Packet) {
        self.packets.lock().unwrap().push_back(packet);
        self.arrived.notify_all();
    }
}

pub struct Link(pub Arc<Fake>);

impl Transport for Link {
    fn av_client_start(&self, _: Duration) -> Result<()> {
        self.0.starts.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn request(
        &self,
        payload: &[u8],
        matches: &(dyn Fn(&[u8]) -> bool + Sync),
        _: Duration,
    ) -> Result<Vec<u8>> {
        if self.0.closed.load(Ordering::SeqCst) {
            return Err(Error::Closed);
        }
        self.0.sent.lock().unwrap().push(payload.to_vec());
        let (cmd, body) = hl_parts(payload);
        if let Some(f) = &*self.0.during_request.lock().unwrap() {
            f(cmd);
        }
        (self.0.script)(cmd, &body)
            .into_iter()
            .map(|(id, p)| {
                let mut data = vec![0; self.0.envelope];
                data.extend(super::hl::build(id, &p));
                data
            })
            .find(|data| matches(data))
            .ok_or(Error::Timeout)
    }

    fn send(&self, payload: &[u8]) -> Result<()> {
        self.0.sent.lock().unwrap().push(payload.to_vec());
        Ok(())
    }

    fn recv_frame(&self, timeout: Duration) -> Result<Packet> {
        let deadline = Instant::now() + timeout;
        let mut packets = self.0.packets.lock().unwrap();
        loop {
            if self.0.closed.load(Ordering::SeqCst) {
                return Err(Error::Closed);
            }
            if let Some(p) = packets.pop_front() {
                return Ok(p);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout);
            }
            packets = self.0.arrived.wait_timeout(packets, left).unwrap().0;
        }
    }

    fn send_audio(&self, codec: u8, payload: &[u8], ts: u32, rate: u32, channels: u8) -> Result<()> {
        self.0.audio.lock().unwrap().push((codec, payload.to_vec(), ts, rate, channels));
        Ok(())
    }

    fn start_speaker(&self) -> Result<()> {
        self.0.speaker.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn stop_speaker(&self) -> Result<()> {
        self.0.speaker.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn speaker_ready(&self) -> bool {
        self.0.speaker.load(Ordering::SeqCst)
    }

    fn has_two_way_audio(&self) -> bool {
        self.0.two_way.load(Ordering::SeqCst)
    }

    fn remote_addr(&self) -> std::net::SocketAddr {
        ([127, 0, 0, 1], 1).into()
    }

    fn close(&self) {
        self.0.closed.store(true, Ordering::SeqCst);
        self.0.arrived.notify_all();
    }
}

pub fn target(model: &str) -> Target {
    Target {
        host: "127.0.0.1".into(),
        uid: "TESTUID0000000000000".into(),
        enr: "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345".into(),
        mac: "aabbccddee01".into(),
        model: model.into(),
        dtls: true,
    }
}

pub fn open(fake: &Arc<Fake>, model: &str) -> super::Camera {
    // A fake can be used again after an earlier camera closed it.
    fake.closed.store(false, Ordering::SeqCst);
    super::Camera::open(Box::new(Link(fake.clone())), &target(model)).expect("signs in")
}
