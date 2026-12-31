//! Talking through the camera.

use super::audio::{self, Codec};
use super::camera::{Camera, REPLY_TIMEOUT, lock, speaker_rate};
use super::control::{RETURN_AUDIO, media, media_frame};
use crate::transport::{Error, Result};

/// What the camera's speaker takes: the same as its microphone sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeakerFormat {
    pub codec: Codec,
    pub sample_rate: u32,
    pub channels: u8,
}

pub(super) struct Speaker {
    format: SpeakerFormat,
    codec_id: u8,
    /// Starts at zero and grows by the length of a frame.
    timestamp_us: u32,
    frame_us: u32,
    /// Bytes in one frame, or zero for codecs that come in frames already.
    frame_bytes: usize,
    /// Samples that didn't fill a frame yet.
    rest: Vec<u8>,
}

impl Speaker {
    fn new(codec_id: u8, heard_rate: u32, channels: u8) -> Option<Self> {
        let codec = Codec::from_id(codec_id).filter(|c| !c.is_video())?;
        let sample_rate = speaker_rate(codec_id, heard_rate);
        let channels = channels.max(1);
        let samples = audio::samples_per_frame(codec_id);
        Some(Self {
            format: SpeakerFormat { codec, sample_rate, channels },
            codec_id,
            timestamp_us: 0,
            frame_us: (samples * 1_000_000).checked_div(sample_rate)?,
            frame_bytes: codec.sample_bytes().map_or(0, |b| samples as usize * b * usize::from(channels)),
            rest: Vec::new(),
        })
    }

    /// The command that ends the speaker's channel.
    pub(super) fn off() -> Vec<u8> {
        media_frame(RETURN_AUDIO, false)
    }
}

impl Camera {
    /// Opens the speaker and says which format it takes. The format is the one
    /// of the camera's own sound, so live sound must have arrived before.
    /// Takes up to about ten seconds.
    pub fn start_speaker(&self) -> Result<SpeakerFormat> {
        if !self.has_speaker() {
            return Err(Error::Unsupported("talking through the camera"));
        }
        let (speaker, starting) = self.speaker();
        let _starting = lock(starting);
        let new = self
            .heard()
            .and_then(|(codec, rate, channels)| Speaker::new(codec, rate, channels))
            .ok_or_else(|| Error::Io("wait until sound from the camera has arrived".into()))?;
        if !self.link().speaker_ready() {
            let (cmd, payload) = media(RETURN_AUDIO, true);
            self.request(cmd, cmd + 1, &payload, REPLY_TIMEOUT)?;
            self.link().start_speaker()?;
        }
        let format = new.format;
        *lock(speaker) = Some(new);
        Ok(format)
    }

    /// Sends sound that is already in the speaker's format. Uncompressed sound
    /// may have any length: it is cut into frames, and what is left over is
    /// sent with the next call. For the other codecs give one frame; AAC may
    /// come with or without an ADTS header.
    ///
    /// Send no faster than it is played.
    pub fn send_speaker(&self, data: &[u8]) -> Result<()> {
        let mut guard = lock(self.speaker().0);
        let Some(s) = guard.as_mut().filter(|_| self.link().speaker_ready()) else {
            return Err(Error::Io("the speaker is not on".into()));
        };
        if data.is_empty() {
            return Ok(());
        }
        let SpeakerFormat { codec, sample_rate, channels } = s.format;
        let mut frames: Vec<Vec<u8>> = Vec::new();
        if codec.sample_bytes().is_some() {
            // The camera times playback by its idea of a frame's length, so a
            // longer one would play too fast.
            s.rest.extend_from_slice(data);
            let whole = s.rest.len() - s.rest.len() % s.frame_bytes.max(1);
            let rest = s.rest.split_off(whole);
            let ready = std::mem::replace(&mut s.rest, rest);
            frames.extend(ready.chunks(s.frame_bytes.max(1)).map(<[u8]>::to_vec));
        } else if codec == Codec::Aac && audio::adts_header_len(data) == 0 {
            let header = audio::adts_header(sample_rate, channels, data.len())
                .ok_or_else(|| Error::Io("this sound does not fit an AAC frame".into()))?;
            frames.push([&header[..], data].concat());
        } else {
            frames.push(data.to_vec());
        }
        let mut result = Ok(());
        for frame in frames {
            let sent =
                self.link().send_audio(s.codec_id, &frame, s.timestamp_us, sample_rate, channels);
            // A lost frame still takes its time.
            s.timestamp_us = s.timestamp_us.wrapping_add(s.frame_us);
            result = result.and(sent);
        }
        result
    }

    /// Sends 16-bit samples at the speaker's rate and channel count, encoded
    /// as it needs. Only for PCM and G.711 speakers.
    pub fn send_speaker_pcm(&self, samples: &[i16]) -> Result<()> {
        let codec = lock(self.speaker().0).as_ref().map(|s| s.format.codec);
        let codec = codec.ok_or_else(|| Error::Io("the speaker is not on".into()))?;
        let data = audio::from_pcm(codec, samples)
            .ok_or(Error::Unsupported("sending uncompressed sound"))?;
        self.send_speaker(&data)
    }

    pub fn stop_speaker(&self) -> Result<()> {
        if !self.link().speaker_ready() {
            return Ok(());
        }
        let _ = self.link().send(&Speaker::off());
        self.link().stop_speaker()
    }
}
