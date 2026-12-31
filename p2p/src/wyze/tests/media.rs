//! Checks the MP4 output with ffmpeg, which is used by these tests only.

use super::super::*;
use super::super::{audio, nal};
use crate::transport::Error;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A complete one: it also makes the samples.
fn ffmpeg() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("RYZE_TEST_FFMPEG").unwrap_or("ffmpeg".into()));
    if Command::new(&path).arg("-version").output().is_err() {
        eprintln!("skipped: ffmpeg was not found");
        return None;
    }
    Some(path)
}

/// A folder that goes away with the test.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("wyze-p2p-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().into()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs ffmpeg and insists on no error or warning about the data.
fn run(ffmpeg: &Path, args: &[&str]) -> Vec<u8> {
    let out = Command::new(ffmpeg)
        .args(["-hide_banner", "-nostdin", "-v", "error", "-y"])
        .args(args)
        .output()
        .unwrap();
    let errors = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && errors.is_empty(), "ffmpeg {args:?}: {errors}");
    out.stdout
}

const FRAMES: usize = 45;

/// One Annex B access unit per picture, like the camera sends them.
fn clip(ffmpeg: &Path, dir: &Temp, h265: bool, size: &str) -> Vec<Vec<u8>> {
    let ext = if h265 { "h265" } else { "h264" };
    let path = dir.file(&format!("{size}.{ext}"));
    let source = format!("testsrc2=size={size}:rate=15");
    let count = FRAMES.to_string();
    let mut args = vec!["-f", "lavfi", "-i", &source, "-frames:v", &count, "-pix_fmt", "yuv420p"];
    if h265 {
        args.extend(["-c:v", "libx265", "-preset", "ultrafast", "-x265-params"]);
        args.push("bframes=0:keyint=20:min-keyint=20:aud=1:repeat-headers=1:log-level=none");
    } else {
        args.extend(["-c:v", "libx264", "-preset", "veryfast", "-profile:v", "high", "-x264-params"]);
        args.push("bframes=0:keyint=20:min-keyint=20:aud=1:repeat-headers=1");
    }
    args.push(&path);
    run(ffmpeg, &args);
    let data = std::fs::read(&path).unwrap();
    let mut pictures: Vec<Vec<u8>> = Vec::new();
    for unit in nal::units(&data) {
        if nal::kind(unit, h265) == nal::Kind::Delimiter {
            pictures.push(Vec::new());
        }
        let picture = pictures.last_mut().unwrap();
        picture.extend_from_slice(&[0, 0, 0, 1]);
        picture.extend_from_slice(unit);
    }
    assert_eq!(pictures.len(), FRAMES);
    pictures
}

fn picture(data: &[u8], h265: bool, pts_us: u64) -> Frame {
    Frame {
        kind: Kind::Video,
        codec: if h265 { Codec::H265 } else { Codec::H264 },
        data: data.to_vec(),
        keyframe: nal::summarize(data, h265).key,
        pts_us,
        captured_us: 0,
        sample_rate: 0,
        channels: 0,
    }
}

fn sound(codec: Codec, data: Vec<u8>, pts_us: u64, sample_rate: u32) -> Frame {
    Frame {
        kind: Kind::Audio,
        codec,
        data,
        keyframe: true,
        pts_us,
        captured_us: 0,
        sample_rate,
        channels: 1,
    }
}

/// Time in microseconds and checksum of every decoded picture or packet.
fn decoded(ffmpeg: &Path, path: &str, stream: &str) -> Vec<(i64, String)> {
    let out = run(
        ffmpeg,
        &[
            "-copyts", "-i", path, "-map", stream, "-fps_mode", "passthrough", "-enc_time_base",
            "1:1000000", "-f", "framemd5", "-",
        ],
    );
    let out = String::from_utf8(out).unwrap();
    out.lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| {
            let f: Vec<_> = l.split(',').map(str::trim).collect();
            (f[2].parse().unwrap(), f[5].to_string())
        })
        .collect()
}

/// The pictures as ffmpeg decodes them without our MP4 around them.
fn reference(ffmpeg: &Path, dir: &Temp, pictures: &[Vec<u8>], h265: bool) -> Vec<String> {
    let path = dir.file(if h265 { "ref.h265" } else { "ref.h264" });
    std::fs::write(&path, pictures.concat()).unwrap();
    decoded(ffmpeg, &path, "0:v").into_iter().map(|f| f.1).collect()
}

/// Uneven times: 15 fps with jitter, and a pause of 1.5 s.
fn times() -> Vec<u64> {
    let jitter = [0, 9000, 0, 21000, 4000];
    let pause = |i: usize| if i >= 30 { 1_500_000 } else { 0 };
    (0..FRAMES).map(|i| 5_000_000 + i as u64 * 66_667 + jitter[i % 5] + pause(i)).collect()
}

fn check_times(got: &[(i64, String)], want: &[u64], tolerance: i64) {
    assert_eq!(got.len(), want.len());
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        let w = (w - want[0]) as i64;
        assert!((g.0 - w).abs() <= tolerance, "picture {i} is at {} instead of {w}", g.0);
    }
}

#[test]
fn pictures_survive_with_their_times() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let dir = Temp::new("pictures");
    for h265 in [false, true] {
        let pictures = clip(&ffmpeg, &dir, h265, "320x184");
        let times = times();
        let want = reference(&ffmpeg, &dir, &pictures, h265);
        let frames: Vec<_> =
            pictures.iter().zip(&times).map(|(p, t)| picture(p, h265, *t)).collect();

        // As fragments with exact times.
        let mut muxer = Muxer::exact(false);
        let mut segments: Vec<_> = frames.iter().flat_map(|f| muxer.push(f).unwrap()).collect();
        segments.extend(muxer.flush());
        check_segments(&segments, h265);
        let path = dir.file("exact.mp4");
        std::fs::write(&path, segments.iter().flat_map(Segment::data).copied().collect::<Vec<_>>())
            .unwrap();
        let got = decoded(&ffmpeg, &path, "0:v");
        check_times(&got, &times, 12);
        assert!(got.iter().map(|g| &g.1).eq(&want));

        // Live: nothing is held back, and times are at most a jitter off,
        // apart from the picture after the pause.
        let mut muxer = Muxer::live(false);
        let mut live = Vec::new();
        for (i, f) in frames.iter().enumerate() {
            let out = muxer.push(f).unwrap();
            assert_eq!(out.len(), if i == 0 { 2 } else { 1 });
            live.extend(out);
        }
        check_segments(&live, h265);
        let path = dir.file("live.mp4");
        std::fs::write(&path, live.iter().flat_map(Segment::data).copied().collect::<Vec<_>>())
            .unwrap();
        let got = decoded(&ffmpeg, &path, "0:v");
        assert!(got.iter().map(|g| &g.1).eq(&want));
        let off = |i: usize| (got[i].0 - (times[i] - times[0]) as i64).abs();
        assert!((0..FRAMES).filter(|i| *i != 30).all(|i| off(i) <= 45_000));

        // As a file, once finished and once cut off while recording.
        let mut recorder = Recorder::new(Cursor::new(Vec::new()), false);
        for f in &frames {
            assert_eq!(recorder.push(f).unwrap(), Recorded::Yes);
        }
        let file = recorder.finish().unwrap().into_inner();
        let path = dir.file("file.mp4");
        std::fs::write(&path, &file).unwrap();
        let got = decoded(&ffmpeg, &path, "0:v");
        check_times(&got, &times, 12);
        assert!(got.iter().map(|g| &g.1).eq(&want));
        // The index is what makes seeking exact.
        let seek = run(&ffmpeg, &["-ss", "2.6", "-i", &path, "-frames:v", "1", "-f", "framemd5", "-"]);
        assert!(String::from_utf8(seek).unwrap().lines().last().unwrap().contains(','));

        let mut recorder = Recorder::new(Cursor::new(Vec::new()), false);
        for f in &frames {
            let _ = recorder.push(f).unwrap();
        }
        let path = dir.file("cut.mp4");
        std::fs::write(&path, recorder.into_unfinished().into_inner()).unwrap();
        // The last picture was still held back.
        assert_eq!(decoded(&ffmpeg, &path, "0:v").len(), FRAMES - 1);
    }
}

/// Fragments must join up exactly, or Media Source drops pictures.
fn check_segments(segments: &[Segment], h265: bool) {
    let Segment::Init { mime, width, height, .. } = &segments[0] else {
        panic!("no header");
    };
    let codec = if h265 { "hvc1.1.6." } else { "avc1.6400" };
    assert!(mime.starts_with(&format!("video/mp4; codecs=\"{codec}")), "{mime}");
    assert_eq!((*width, *height), (320, 184));
    let mut next = [0u64; 2];
    for s in &segments[1..] {
        let Segment::Media { kind, start_us, duration_us, .. } = s else {
            panic!("a second header");
        };
        let next = &mut next[usize::from(*kind == Kind::Audio)];
        assert!(start_us.abs_diff(*next) <= 1, "gap at {start_us}");
        assert!(*duration_us > 0);
        *next = start_us + duration_us;
    }
}

/// ADTS packets of a tone, without headers.
fn aac(ffmpeg: &Path, rate: &str) -> Vec<Vec<u8>> {
    let data = run(
        ffmpeg,
        &["-f", "lavfi", "-i", "sine=440:duration=3", "-ar", rate, "-ac", "1", "-c:a", "aac", "-f", "adts", "-"],
    );
    let mut rest = &data[..];
    let mut out = Vec::new();
    while rest.len() > 7 {
        let len = usize::from(rest[3] & 3) << 11 | usize::from(rest[4]) << 3 | usize::from(rest[5] >> 5);
        out.push(rest[audio::adts_header_len(rest)..len].to_vec());
        rest = &rest[len..];
    }
    out
}

/// Opus packets of a tone, taken out of an Ogg file.
fn opus(ffmpeg: &Path) -> Vec<Vec<u8>> {
    let data = run(
        ffmpeg,
        &["-f", "lavfi", "-i", "sine=440:duration=3", "-ar", "48000", "-ac", "1", "-c:a", "libopus", "-f", "ogg", "-"],
    );
    let mut packets = Vec::new();
    let (mut rest, mut partial) = (&data[..], Vec::new());
    while rest.len() >= 27 {
        let count = usize::from(rest[26]);
        let table = &rest[27..27 + count];
        let mut at = 27 + count;
        for &n in table {
            partial.extend_from_slice(&rest[at..at + usize::from(n)]);
            at += usize::from(n);
            if n < 255 {
                packets.push(std::mem::take(&mut partial));
            }
        }
        rest = &rest[at..];
    }
    packets.drain(..2); // OpusHead and OpusTags
    packets
}

#[test]
fn sound_of_every_kind() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let dir = Temp::new("sound");
    let pictures = clip(&ffmpeg, &dir, false, "320x184");
    let tone: Vec<i16> =
        (0..24000).map(|i| ((f64::from(i) * 0.3).sin() * 9000.0) as i16).collect();
    let pcm = |codec: Codec| -> Vec<Vec<u8>> {
        tone.chunks(320).map(|c| audio::from_pcm(codec, c).unwrap()).collect()
    };
    for (codec, rate, samples, packets, name) in [
        (Codec::PcmS16le, 8000, 320, pcm(Codec::PcmS16le), "flac"),
        (Codec::PcmMulaw, 8000, 320, pcm(Codec::PcmMulaw), "flac"),
        (Codec::PcmAlaw, 11025, 320, pcm(Codec::PcmAlaw), "flac"),
        (Codec::Aac, 16000, 1024, aac(&ffmpeg, "16000"), "mp4a.40.2"),
        (Codec::Opus, 48000, 960, opus(&ffmpeg), "opus"),
    ] {
        let mut frames: Vec<Frame> = pictures
            .iter()
            .enumerate()
            .map(|(i, p)| picture(p, false, 1_000_000 + i as u64 * 66_667))
            .collect();
        let count = packets.len();
        frames.extend(packets.into_iter().enumerate().map(|(i, p)| {
            // With a little jitter that must not reach the output.
            let jitter = [0, 7000, 3000][i % 3];
            sound(codec, p, 1_000_000 + i as u64 * samples * 1_000_000 / u64::from(rate) + jitter, rate)
        }));
        frames.sort_by_key(|f| f.pts_us);

        let mut muxer = Muxer::live(true);
        let segments: Vec<_> = frames.iter().flat_map(|f| muxer.push(f).unwrap()).collect();
        check_segments(&segments, false);
        let Segment::Init { mime, .. } = &segments[0] else { unreachable!() };
        assert!(mime.ends_with(&format!(",{name}\"")), "{mime}");
        let live = segments.iter().flat_map(Segment::data).copied().collect::<Vec<_>>();

        let mut recorder = Recorder::new(Cursor::new(Vec::new()), true);
        for f in &frames {
            assert_eq!(recorder.push(f).unwrap(), Recorded::Yes);
        }
        let file = recorder.finish().unwrap().into_inner();

        for data in [live, file] {
            let path = dir.file("sound.mp4");
            std::fs::write(&path, &data).unwrap();
            assert_eq!(decoded(&ffmpeg, &path, "0:v").len(), FRAMES);
            let raw = run(&ffmpeg, &["-i", &path, "-map", "0:a", "-f", "s16le", "-"]);
            let got: Vec<i16> =
                raw.as_chunks().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
            assert_eq!(got.len(), count * samples as usize, "{codec:?}");
            if codec == Codec::PcmS16le {
                assert_eq!(got, tone, "FLAC must not change a sample");
            }
        }
    }
}

/// Parameter sets that need no ffmpeg.
fn key(size: u8) -> Vec<u8> {
    // Two sizes; which ones does not matter.
    let sps: &[u8] = if size == 0 {
        &[0x67, 0x42, 0xc0, 0x1e, 0xd9, 0x00, 0xa0, 0x47, 0xfe, 0xc8]
    } else {
        &[0x67, 0x42, 0xc0, 0x1e, 0xd9, 0x00, 0x50, 0x1e, 0xc8]
    };
    [&[0, 0, 0, 1][..], sps, &[0, 0, 0, 1, 0x68, 0xce, 0x38, 0x80, 0, 0, 1, 0x65, 0x88, 0x80, 0x10]]
        .concat()
}

const DELTA: [u8; 8] = [0, 0, 0, 1, 0x41, 0x9a, 0x02, 0x10];

fn shape(segments: &[Segment]) -> String {
    segments
        .iter()
        .map(|s| match s {
            Segment::Init { .. } => 'I',
            Segment::Media { kind: Kind::Audio, .. } => 'a',
            Segment::Media { keyframe: true, .. } => 'K',
            Segment::Media { .. } => 'p',
        })
        .collect()
}

#[test]
fn waits_for_sound_but_not_forever() {
    let speech = |us| sound(Codec::PcmMulaw, vec![1; 160], us, 8000);
    let mut m = Muxer::live(true);
    let mut push = |f: Frame| shape(&m.push(&f).unwrap());
    assert_eq!(push(picture(&DELTA, false, 0)), "");
    assert_eq!(push(picture(&key(0), false, 50_000)), "");
    assert_eq!(push(picture(&DELTA, false, 100_000)), "");
    assert_eq!(push(speech(110_000)), "IKpa");
    assert_eq!(push(picture(&DELTA, false, 150_000)), "p");

    // Sound that came first starts the picture at once.
    let mut m = Muxer::live(true);
    assert_eq!(shape(&m.push(&speech(0)).unwrap()), "");
    assert_eq!(shape(&m.push(&picture(&key(0), false, 50_000)).unwrap()), "IK");
    // It can't be from before the start of the output.
    assert_eq!(shape(&m.push(&speech(40_000)).unwrap()), "");

    // No sound for two seconds: only the picture, for good.
    let mut m = Muxer::live(true);
    let mut out = String::new();
    for i in 0..=41u64 {
        let data = if i == 0 { key(0) } else { DELTA.to_vec() };
        out += &shape(&m.push(&picture(&data, false, i * 50_000)).unwrap());
    }
    assert_eq!(out, format!("IK{}", "p".repeat(41)));
    assert_eq!(shape(&m.push(&speech(2_100_000)).unwrap()), "");
}

#[test]
fn a_new_size_needs_a_new_header() {
    let mut m = Muxer::live(false);
    let mut push = |data: &[u8], us| shape(&m.push(&picture(data, false, us)).unwrap());
    assert_eq!(push(&key(0), 0), "IK");
    assert_eq!(push(&key(0), 50_000), "K");
    assert_eq!(push(&key(1), 100_000), "IK");
    assert_eq!(push(&DELTA, 150_000), "p");

    let mut r = Recorder::new(Cursor::new(Vec::new()), false);
    assert_eq!(r.push(&picture(&key(0), false, 0)), Ok(Recorded::Yes));
    assert_eq!(r.push(&picture(&DELTA, false, 50_000)), Ok(Recorded::Yes));
    assert_eq!(r.push(&picture(&key(1), false, 100_000)), Ok(Recorded::NewFileNeeded));
    assert_eq!(r.push(&picture(&DELTA, false, 150_000)), Ok(Recorded::NewFileNeeded));
    assert_eq!(r.duration_us(), 100_000);
    assert!(r.finish().is_ok());
}

#[test]
fn sound_follows_its_clock() {
    let mut m = Muxer::live(true);
    let mut starts = Vec::new();
    let _ = m.push(&sound(Codec::PcmMulaw, vec![1; 160], 0, 8000));
    let _ = m.push(&picture(&key(0), false, 0));
    // A gap of half a second after the third packet.
    for (i, gap) in [(0u64, 0), (1, 0), (2, 0), (3, 500_000), (4, 500_000), (5, 500_000)] {
        let f = sound(Codec::PcmMulaw, vec![1; 160], i * 20_000 + gap, 8000);
        for s in m.push(&f).unwrap() {
            if let Segment::Media { start_us, .. } = s {
                starts.push(start_us);
            }
        }
    }
    // The packet that finds the gap is stretched over it.
    assert_eq!(starts, [0, 20_000, 40_000, 60_000, 580_000, 600_000]);
}

#[test]
fn unusable_input() {
    let mut m = Muxer::live(true);
    let mut jpeg = picture(&key(0), false, 0);
    jpeg.codec = Codec::Mjpeg;
    assert!(matches!(m.push(&jpeg), Err(Error::Unsupported(_))));
    assert_eq!(shape(&m.flush()), "");
    m.push(&picture(&key(0), false, 100)).unwrap();
    assert!(matches!(m.push(&picture(&DELTA, false, 50)), Err(Error::Protocol(_))));
    assert_eq!(shape(&m.flush()), "IK");

    let r = Recorder::new(Cursor::new(Vec::new()), true);
    assert!(matches!(r.finish(), Err(Error::Protocol(_))));
}

/// Parameter sets may come on their own, before the picture.
#[test]
fn loose_parameter_sets() {
    let whole = key(0);
    let (sets, slice) = whole.split_at(whole.len() - 7);
    let mut m = Muxer::live(false);
    assert_eq!(shape(&m.push(&picture(sets, false, 0)).unwrap()), "");
    assert_eq!(shape(&m.push(&picture(slice, false, 50)).unwrap()), "IK");
}

/// Writes a page that plays the live output through Media Source and reports
/// what the browser made of it. Run by hand:
/// `WYZE_PAGE=out.html cargo test browser_page -- --ignored`, then
/// `msedge --headless=new --virtual-time-budget=20000 --dump-dom out.html`.
#[test]
#[ignore = "makes a page for a browser"]
fn browser_page() {
    let (Some(ffmpeg), Some(page)) = (ffmpeg(), std::env::var_os("WYZE_PAGE")) else { return };
    let dir = Temp::new("page");
    let times = times();
    let speech = |codec, rate: u32| -> Vec<Frame> {
        (0..180u64)
            .map(|i| {
                let samples = u64::from(rate) / 25;
                let pcm: Vec<i16> = (0..samples).map(|n| ((n * 997) % 5000) as i16).collect();
                sound(codec, audio::from_pcm(codec, &pcm).unwrap(), 5_000_000 + i * 40_000, rate)
            })
            .take_while(|f| f.pts_us < 9_400_000)
            .collect()
    };
    let packed = |codec, packets: Vec<Vec<u8>>, rate, us: u64| -> Vec<Frame> {
        let at = |i: usize| 5_000_000 + i as u64 * us;
        packets.into_iter().enumerate().map(|(i, p)| sound(codec, p, at(i), rate)).collect()
    };
    let h264 = clip(&ffmpeg, &dir, false, "320x184");
    let larger = clip(&ffmpeg, &dir, false, "640x360");
    let h265 = clip(&ffmpeg, &dir, true, "320x184");
    let cases = [
        ("h264", &h264, false, vec![]),
        ("h264 pcm", &h264, false, speech(Codec::PcmS16le, 8000)),
        ("h264 pcm 16k", &h264, false, speech(Codec::PcmS16le, 16000)),
        ("h264 mulaw", &h264, false, speech(Codec::PcmMulaw, 8000)),
        ("h264 alaw 11k", &h264, false, speech(Codec::PcmAlaw, 11025)),
        ("h264 aac", &h264, false, packed(Codec::Aac, aac(&ffmpeg, "16000"), 16000, 64_000)),
        ("h264 opus", &h264, false, packed(Codec::Opus, opus(&ffmpeg), 48000, 20_000)),
        ("h265", &h265, true, vec![]),
        ("h264 new size", &h264, false, vec![]),
    ];
    let mut script = String::from("const cases=[");
    for (name, pictures, is_h265, sounds) in cases {
        let mut muxer = Muxer::live(!sounds.is_empty());
        let mut frames: Vec<Frame> =
            pictures.iter().zip(&times).map(|(p, t)| picture(p, is_h265, *t)).collect();
        if name == "h264 new size" {
            // Starts again with a keyframe, now larger.
            let end = times[FRAMES - 1] + 66_667;
            frames.extend(
                larger.iter().zip(&times).map(|(p, t)| picture(p, false, end + t - times[0])),
            );
        }
        frames.extend(sounds);
        frames.sort_by_key(|f| f.pts_us);
        script += &format!("{{name:{name:?},segments:[");
        for s in frames.iter().flat_map(|f| muxer.push(f).unwrap()) {
            let mime = if let Segment::Init { mime, .. } = &s { mime.as_str() } else { "" };
            let hex: String = s.data().iter().map(|b| format!("{b:02x}")).collect();
            script += &format!("[{mime:?},'{hex}'],");
        }
        script += "]},";
    }
    script += "];";
    script += r#"
const once=(t,e)=>new Promise(r=>t.addEventListener(e,r,{once:true}));
(async()=>{for(const c of cases){let out=c.name+': ';try{
 const v=document.createElement('video');v.muted=true;document.body.append(v);
 const m=new MediaSource();v.src=URL.createObjectURL(m);await once(m,'sourceopen');
 const mime=c.segments[0][0];out+=mime+' supported='+MediaSource.isTypeSupported(mime);
 const b=m.addSourceBuffer(mime);
 for(const [,h] of c.segments){b.appendBuffer(Uint8Array.from(h.match(/../g),x=>parseInt(x,16)));
  await once(b,'updateend');if(v.error)throw Error(v.error.message);}
 m.endOfStream();v.playbackRate=4;await v.play();
 await Promise.race([once(v,'ended'),once(v,'error'),new Promise(r=>setTimeout(r,8000))]);
 const r=[];for(let i=0;i<v.buffered.length;i++)r.push(v.buffered.start(i).toFixed(3)+'-'+v.buffered.end(i).toFixed(3));
 const q=v.getVideoPlaybackQuality();
 out+=' buffered='+r+' ended='+v.ended+' frames='+q.totalVideoFrames+' size='+v.videoWidth+'x'+v.videoHeight+' audio='+v.webkitAudioDecodedByteCount+' error='+(v.error&&v.error.message);
}catch(e){out+=' FAILED '+e.message}
const p=document.createElement('p');p.textContent='RESULT '+out;document.body.append(p);}
const p=document.createElement('p');p.textContent='RESULT done';document.body.append(p);})();"#;
    std::fs::write(page, format!("<!doctype html><body><script>{script}</script>")).unwrap();
}
