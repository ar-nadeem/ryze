//! Talking through a camera: microphone, conversion, encoder, speaker.

use crate::live::lock;
use crate::platform::{self, Quiet};
use crate::{Shared, settings};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde::Serialize;
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};
use wyze_p2p::wyze::Camera;
use wyze_p2p::wyze::audio::{Codec, adts_header_len};


#[derive(Default)]
pub struct Talk(Mutex<Option<Session>>);

struct Session {
    stop: Arc<AtomicBool>,
    worker: JoinHandle<()>,
}

impl Talk {
    /// Waits until the camera's speaker is off.
    pub fn stop(&self) {
        let session = lock(&self.0).take();
        if let Some(session) = session {
            session.stop.store(true, Ordering::SeqCst);
            let _ = session.worker.join();
        }
    }
}

#[derive(Serialize)]
pub struct AudioDevice {
    id: String,
    name: String,
}

#[derive(Serialize)]
pub struct AudioDevices {
    microphones: Vec<AudioDevice>,
    speakers: Vec<AudioDevice>,
}

fn describe(device: cpal::Device) -> Option<AudioDevice> {
    let id = device.id().ok()?.to_string();
    let name = device.description().ok()?.name().to_string();
    Some(AudioDevice { id, name })
}

#[tauri::command(async)]
pub fn audio_devices() -> Result<AudioDevices, String> {
    let host = cpal::default_host();
    let fail = |_| "Windows did not list the sound devices".to_string();
    Ok(AudioDevices {
        microphones: host.input_devices().map_err(fail)?.filter_map(describe).collect(),
        speakers: host.output_devices().map_err(fail)?.filter_map(describe).collect(),
    })
}

/// The chosen microphone, or the standard one if it is not plugged in.
fn microphone() -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    let chosen = settings::current().audio.mic_id;
    let chosen = chosen.parse().ok().and_then(|id| host.device_by_id(&id));
    chosen.or_else(|| host.default_input_device()).ok_or_else(|| "No microphone was found".to_string())
}

/// Brings sound to one channel at another rate. Averages when going down,
/// which is enough of a filter for speech.
struct Resampler {
    channels: usize,
    step: f64,
    /// Position of the next output sample, in input samples.
    at: f64,
    held: Vec<f32>,
}

impl Resampler {
    fn new(channels: u16, from: u32, to: u32) -> Self {
        Self {
            channels: usize::from(channels.max(1)),
            step: f64::from(from) / f64::from(to.max(1)),
            at: 0.0,
            held: Vec::new(),
        }
    }

    fn push(&mut self, input: &[f32], out: &mut Vec<i16>) {
        let mono = input.chunks_exact(self.channels);
        self.held.extend(mono.map(|c| c.iter().sum::<f32>() / self.channels as f32));
        let width = self.step.max(1.0);
        while self.at + width + 1.0 < self.held.len() as f64 {
            let sample = if self.step > 1.0 {
                let range = self.at as usize..(self.at + width).ceil() as usize;
                let part = &self.held[range];
                part.iter().sum::<f32>() / part.len() as f32
            } else {
                let (i, part) = (self.at as usize, self.at.fract() as f32);
                self.held[i] * (1.0 - part) + self.held[i + 1] * part
            };
            out.push((sample.clamp(-1.0, 1.0) * 32767.0) as i16);
            self.at += self.step;
        }
        let used = (self.at as usize).min(self.held.len());
        self.held.drain(..used);
        self.at -= used as f64;
    }
}

/// Cuts a run of ADTS audio into its frames.
#[derive(Default)]
struct AdtsSplitter(Vec<u8>);

impl AdtsSplitter {
    fn push(&mut self, data: &[u8], mut emit: impl FnMut(&[u8])) {
        self.0.extend_from_slice(data);
        let mut at = 0;
        while let Some(head) = self.0.get(at..at + 7) {
            if adts_header_len(head) == 0 {
                at += 1;
                continue;
            }
            let length = usize::from(head[3] & 3) << 11 | usize::from(head[4]) << 3 | usize::from(head[5] >> 5);
            let Some(frame) = self.0.get(at..at + length.max(7)) else { break };
            emit(frame);
            at += length.max(7);
        }
        self.0.drain(..at);
    }
}

/// ffmpeg turning samples into AAC, which some cameras want.
struct Encoder {
    child: Child,
    reader: Option<JoinHandle<()>>,
}

impl Encoder {
    fn start(rate: u32, mut emit: impl FnMut(&[u8]) + Send + 'static) -> Result<Self, String> {
        let rate = rate.to_string();
        let mut child = Command::new(crate::ffmpeg::path()?)
            .args(["-hide_banner", "-loglevel", "error", "-probesize", "32", "-analyzeduration", "0"])
            .args(["-f", "s16le", "-ar", &rate, "-ac", "1", "-i", "pipe:0"])
            .args(["-c:a", "aac", "-b:a", "32k", "-flush_packets", "1", "-f", "adts", "pipe:1"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .quiet()
            .spawn()
            .map_err(|e| format!("Could not start ffmpeg: {e}"))?;
        platform::adopt(&child);
        let from = child.stdout.take();
        let reader = thread::spawn(move || {
            let (Some(mut from), mut splitter) = (from, AdtsSplitter::default()) else { return };
            let mut chunk = [0u8; 4096];
            while let Ok(n @ 1..) = from.read(&mut chunk) {
                splitter.push(&chunk[..n], &mut emit);
            }
        });
        Ok(Self { child, reader: Some(reader) })
    }

    fn push(&mut self, samples: &[i16]) -> Result<(), String> {
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let to = self.child.stdin.as_mut().ok_or("The sound encoder has ended")?;
        to.write_all(&bytes).map_err(|_| "The sound encoder has ended".to_string())
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // Closing its input lets ffmpeg finish the last words.
        drop(self.child.stdin.take());
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        let _ = self.child.wait();
    }
}

#[derive(Clone, Serialize)]
struct Level<'a> {
    mac: &'a str,
    level: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// Loudness from 0 to 1, with speech around the middle.
fn loudness(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let power = samples.iter().map(|&s| (f64::from(s) / 32768.0).powi(2)).sum::<f64>();
    let decibels = 10.0 * (power / samples.len() as f64).max(1e-9).log10();
    ((decibels + 60.0) / 60.0).clamp(0.0, 1.0) as f32
}

type Samples = Receiver<Result<Vec<f32>, String>>;

/// Opens the microphone. It records until the returned stream is dropped.
fn listen() -> Result<(cpal::Stream, Samples, u16, u32), String> {
    let blocked = |e: cpal::Error| {
        format!("The microphone can't be used. Check the microphone's privacy setting on this computer ({e})")
    };
    let device = microphone()?;
    let config = device.default_input_config().map_err(blocked)?;
    let (channels, rate) = (config.channels(), config.sample_rate());
    let (to, from) = sync_channel(64);
    let failed = to.clone();
    let stream = device
        .build_input_stream(
            config.config(),
            // Rather a gap than a growing delay.
            move |data: &[f32], _: &_| drop(to.try_send(Ok(data.to_vec()))),
            move |err: cpal::Error| {
                use cpal::ErrorKind::{DeviceChanged, RealtimeDenied, Xrun};
                if !matches!(err.kind(), DeviceChanged | RealtimeDenied | Xrun) {
                    let _ = failed.try_send(Err(format!("The microphone stopped: {err}")));
                }
            },
            None,
        )
        .map_err(blocked)?;
    stream.play().map_err(blocked)?;
    Ok((stream, from, channels, rate))
}

fn run(
    app: &AppHandle,
    mac: &str,
    camera: &Camera,
    stop: &AtomicBool,
    ready: impl FnOnce(),
) -> Result<(), String> {
    // First, so that a missing microphone doesn't switch the camera to talking.
    let (stream, heard, channels, rate) = listen()?;
    let format = camera.start_speaker().map_err(|err| format!("The camera's speaker did not start: {err}"))?;
    let result = (|| {
        let mut encoder = match format.codec {
            Codec::Aac if format.channels == 1 => {
                let camera = camera.clone();
                Some(Encoder::start(format.sample_rate, move |frame| {
                    let _ = camera.send_speaker(frame);
                })?)
            }
            codec if codec.sample_bytes().is_some() && format.channels == 1 => None,
            _ => return Err("This camera's speaker uses a sound format the app can't make yet".to_string()),
        };
        // What was said while the speaker was starting is too old.
        while heard.try_recv().is_ok() {}
        ready();
        let mut resampler = Resampler::new(channels, rate, format.sample_rate);
        let (mut samples, mut meter, mut told) = (Vec::new(), Vec::new(), Instant::now());
        while !stop.load(Ordering::SeqCst) {
            match heard.recv_timeout(Duration::from_millis(200)) {
                Ok(data) => resampler.push(&data?, &mut samples),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err("The microphone stopped".to_string()),
            }
            if camera.is_closed() {
                return Err("The camera was disconnected".to_string());
            }
            match &mut encoder {
                Some(encoder) => encoder.push(&samples)?,
                None => camera.send_speaker_pcm(&samples).map_err(|e| e.to_string())?,
            }
            meter.append(&mut samples);
            if told.elapsed() >= Duration::from_millis(100) {
                told = Instant::now();
                let level = Some(loudness(&meter));
                meter.clear();
                let _ = app.emit("talk", Level { mac, level, error: None });
            }
        }
        Ok(())
    })();
    drop(stream);
    let _ = camera.stop_speaker();
    result
}

#[tauri::command(async)]
pub fn start_talk(
    app: AppHandle,
    state: State<'_, Shared>,
    talk: State<'_, Talk>,
    mac: String,
) -> Result<(), String> {
    talk.stop();
    let runtime = lock(&state).runtime.clone().ok_or("Live video is not running")?;
    let camera = runtime.camera(&mac).ok_or("This camera isn't connected right now")?;
    if !camera.has_speaker() {
        return Err("Talking isn't possible with this camera yet".to_string());
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (tell, told) = channel();
    let worker = thread::spawn({
        let stop = stop.clone();
        move || {
            let ready = tell.clone();
            let result = run(&app, &mac, &camera, &stop, move || drop(ready.send(Ok(()))));
            let error = result.err();
            // Ignored once the command has returned; the event says it then.
            let _ = tell.send(Err(error.clone().unwrap_or_else(|| "Cancelled".to_string())));
            let _ = app.emit("talk", Level { mac: &mac, level: None, error });
        }
    });
    // Stored before waiting, so that letting go of the button early works.
    *lock(&talk.0) = Some(Session { stop, worker });
    told.recv().map_err(|_| "Talking did not start".to_string())?
}

#[tauri::command(async)]
pub fn stop_talk(talk: State<'_, Talk>) {
    talk.stop();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_a_tone_in_uneven_pieces() {
        for (from, to) in [(48000, 16000), (44100, 8000), (8000, 16000), (16000, 16000)] {
            let tone = |i: u32| (f64::from(i) / f64::from(from) * 440.0 * std::f64::consts::TAU).sin() as f32 * 0.5;
            let stereo: Vec<f32> = (0..from).flat_map(|i| [tone(i), tone(i)]).collect();
            let mut resampler = Resampler::new(2, from, to);
            let mut out = Vec::new();
            for piece in stereo.chunks(998) {
                resampler.push(piece, &mut out);
            }
            assert!((out.len() as i64 - i64::from(to)).abs() < 12, "{from} to {to}: {}", out.len());
            let crossings = out.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
            assert!((438..=441).contains(&crossings), "{from} to {to}: {crossings}");
            let peak = out.iter().map(|s| s.unsigned_abs()).max().unwrap();
            assert!((15000..16800).contains(&peak), "{from} to {to}: {peak}");
        }
    }

    #[test]
    fn encodes_aac_frames() {
        let (to, frames) = channel();
        let mut encoder = Encoder::start(16000, move |f| to.send(f.to_vec()).unwrap()).unwrap();
        for i in 0..50i32 {
            let part: Vec<i16> = (0..320).map(|j| ((i * 320 + j) % 50 * 300) as i16).collect();
            encoder.push(&part).unwrap();
        }
        drop(encoder);
        let frames: Vec<_> = frames.iter().collect();
        assert!((15..=19).contains(&frames.len()), "{}", frames.len());
        assert!(frames.iter().all(|f| adts_header_len(f) == 7));
    }

    #[test]
    fn loudness_has_a_useful_range() {
        assert_eq!(loudness(&[0; 100]), 0.0);
        assert!((0.4..0.7).contains(&loudness(&[1000; 100])));
        assert!(loudness(&[32767; 100]) > 0.99);
    }
}
