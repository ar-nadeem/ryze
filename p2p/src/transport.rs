//! The seam between the byte-moving half (`tutk`) and the meaning half (`wyze`).

use std::net::SocketAddr;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Timeout,
    Closed,
    /// The camera refused the credentials.
    Auth(String),
    Unsupported(&'static str),
    Protocol(String),
    Io(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Timeout => f.write_str("the camera did not answer in time"),
            Error::Closed => f.write_str("the connection was closed"),
            Error::Auth(s) => write!(f, "the camera refused the sign-in: {s}"),
            Error::Unsupported(s) => write!(f, "{s} is not supported by this camera"),
            Error::Protocol(s) => write!(f, "unexpected reply from the camera: {s}"),
            Error::Io(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        match e.kind() {
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => Error::Timeout,
            _ => Error::Io(e.to_string()),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// One assembled audio or video frame. Mirrors `tutk.Packet` in go2rtc.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Packet {
    pub channel: u8,
    pub codec: u8,
    pub timestamp: u32,
    pub payload: Vec<u8>,
    pub is_keyframe: bool,
    pub frame_no: u32,
    pub sample_rate: u32,
    pub channels: u8,
    /// Capture time, microseconds since 1970.
    pub unix_micro: i64,
    /// Video from the SD card rather than live.
    pub playback: bool,
}

/// A connected camera link. All methods may be called from different threads:
/// one thread usually blocks in `recv_frame` while others send commands.
pub trait Transport: Send + Sync {
    fn av_client_start(&self, timeout: Duration) -> Result<()>;
    /// Sends a command and waits for the first reply that `matches` accepts.
    fn request(
        &self,
        payload: &[u8],
        matches: &(dyn Fn(&[u8]) -> bool + Sync),
        timeout: Duration,
    ) -> Result<Vec<u8>>;
    fn send(&self, payload: &[u8]) -> Result<()>;
    fn recv_frame(&self, timeout: Duration) -> Result<Packet>;
    fn send_audio(
        &self,
        codec: u8,
        payload: &[u8],
        timestamp_us: u32,
        sample_rate: u32,
        channels: u8,
    ) -> Result<()>;
    fn start_speaker(&self) -> Result<()>;
    fn stop_speaker(&self) -> Result<()>;
    fn speaker_ready(&self) -> bool;
    fn has_two_way_audio(&self) -> bool;
    fn remote_addr(&self) -> SocketAddr;
    /// Idempotent; wakes every blocked call with `Error::Closed`.
    fn close(&self);
}

/// What is needed to reach one camera on the local network.
#[derive(Clone)]
pub struct Target {
    pub host: String,
    pub uid: String,
    pub enr: String,
    pub mac: String,
    pub model: String,
    pub dtls: bool,
}
