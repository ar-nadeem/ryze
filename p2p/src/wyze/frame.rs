pub use super::audio::Codec;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Video,
    Audio,
}

/// One picture or one piece of sound from a camera.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub kind: Kind,
    pub codec: Codec,
    /// Video: Annex B, as the camera sent it (a whole JPEG for MJPEG).
    /// Audio: one raw access unit, without an ADTS header.
    pub data: Vec<u8>,
    /// Always true for audio.
    pub keyframe: bool,
    /// Never goes back within one session. Zero has no meaning of its own;
    /// video and audio share it.
    pub pts_us: u64,
    /// Capture time by the camera's clock, microseconds since 1970. Zero or
    /// frozen on some cameras.
    pub captured_us: i64,
    /// Zero for video.
    pub sample_rate: u32,
    /// Zero for video.
    pub channels: u8,
}
