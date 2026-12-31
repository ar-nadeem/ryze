//! Whole sessions against a scripted camera.

use super::super::audio::id;
use super::super::*;
use super::super::auth;
use super::{Fake, Link, Replies, challenge, friendly, open, target};
use crate::transport::{Error, Packet, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

/// The 1920x1080 SPS of a Wyze Cam v3, from the Go tests.
const SPS_HD: [u8; 40] = [0, 0, 0, 1, 0x27, 0x4D, 0x00, 0x29, 0xE7, 0x40, 0x3C, 0x01, 0x13, 0xF2, 0xCD, 0x40, 0x40, 0x40, 0x7C, 0x00, 0x00, 0x03, 0x00, 0x04, 0x00, 0x00, 0x03, 0x00, 0xA0, 0xC9, 0x00, 0x06, 0x97, 0x80, 0x02, 0x78, 0xD7, 0xFF, 0xF0, 0x28];
const PIC_KEY: [u8; 8] = [0, 0, 0, 1, 0x65, 0x88, 0x80, 0x10];
const PIC_DELTA: [u8; 8] = [0, 0, 0, 1, 0x41, 0x9a, 0x02, 0x10];

const MOMENT: Duration = Duration::from_millis(30);
const UNIX: i64 = 1_766_000_000;

fn video(ts: u32, data: &[&[u8]], key: bool) -> Packet {
    Packet {
        channel: 5,
        codec: id::H264,
        timestamp: ts,
        payload: data.concat(),
        is_keyframe: key,
        unix_micro: UNIX * 1_000_000 + i64::from(ts) * 100 / 9,
        ..Packet::default()
    }
}

fn sound(codec: u8, ts: u32, data: &[u8]) -> Packet {
    Packet {
        channel: 3,
        codec,
        timestamp: ts,
        payload: data.to_vec(),
        sample_rate: 8000,
        channels: 1,
        unix_micro: UNIX * 1_000_000 + i64::from(ts) * 125,
        ..Packet::default()
    }
}

fn frames(camera: &Camera) -> Vec<Frame> {
    std::iter::from_fn(|| camera.next_frame(MOMENT).ok()).collect()
}

#[test]
fn live_session() {
    let fake = Fake::new(
        friendly,
        vec![
            sound(id::PCM_S16LE, 0, &[1; 320]),
            video(0, &[&PIC_DELTA], false), // no parameter sets yet
            video(4500, &[&SPS_HD, &PIC_KEY], true),
            Packet { codec: id::G726, ..sound(0, 0, &[1; 40]) },
            Packet { payload: vec![], ..video(6000, &[], false) },
            video(9000, &[&PIC_DELTA], false),
            sound(id::PCM_S16LE, 160, &[2; 320]),
        ],
    );
    let camera = open(&fake, "HL_CAM4");
    assert!(camera.has_audio() && camera.has_speaker());
    assert_eq!(camera.sign_in_code(), Some("1"));
    assert_eq!(camera.info().unwrap()["basicInfo"]["firmware"], "4.52");
    camera.start_live(Quality::Highest).unwrap();

    let sent = fake.sent();
    assert_eq!(sent.iter().map(|s| s.0).collect::<Vec<_>>(), [10000, 10002, 10056]);
    assert_eq!(sent[2].1, [4, 0xF0, 0, 0, 0]);

    let got = frames(&camera);
    let kinds: Vec<_> = got.iter().map(|f| (f.kind, f.keyframe)).collect();
    assert_eq!(
        kinds,
        [(Kind::Audio, true), (Kind::Video, true), (Kind::Video, false), (Kind::Audio, true)]
    );
    assert_eq!(got[1].data, [&SPS_HD[..], &PIC_KEY].concat());
    let at: Vec<_> = got.iter().map(|f| f.pts_us - got[0].pts_us).collect();
    assert_eq!(at, [0, 50_000, 100_000, 20_000]);
    assert_eq!((got[0].codec, got[0].sample_rate, got[0].channels), (Codec::PcmS16le, 8000, 1));

    fake.forget();
    camera.set_quality(Quality::Low).unwrap();
    assert_eq!(fake.sent(), [(10056, vec![2, 0x3C, 0, 0, 0])]);
    // The running stream goes on, at any size.
    fake.push(video(13500, &[&small_sps(), &PIC_KEY], true));
    assert_eq!(frames(&camera).len(), 1);

    drop(camera);
    assert!(fake.closed.load(Ordering::SeqCst));
}

fn small_sps() -> Vec<u8> {
    // The Go test's 640x360 SPS, base64 J00AMudAUBf8s1AQEB8AAAMAAQAAAwAoMTADqYAFfl//wKA=
    let mut b = vec![0, 0, 0, 1];
    b.extend_from_slice(&[
        0x27, 0x4D, 0x00, 0x32, 0xE7, 0x40, 0x50, 0x17, 0xFC, 0xB3, 0x50, 0x10, 0x10, 0x1F, 0x00,
        0x00, 0x03, 0x00, 0x01, 0x00, 0x00, 0x03, 0x00, 0x28, 0x31, 0x30, 0x03, 0xA9, 0x80, 0x05,
        0x7E, 0x5F, 0xFF, 0xC0, 0xA0,
    ]);
    b
}

#[test]
fn skips_the_old_size_at_the_start() {
    let packets = || {
        vec![
            video(0, &[&small_sps(), &PIC_KEY], true),
            video(4500, &[&PIC_DELTA], false),
            video(9000, &[&SPS_HD, &PIC_KEY], true),
        ]
    };
    let fake = Fake::new(friendly, packets());
    let camera = open(&fake, "WYZE_CAKP2JFUS");
    camera.start_live(Quality::Highest).unwrap();
    let got = frames(&camera);
    assert_eq!(got.len(), 1);
    assert!(got[0].data.starts_with(&SPS_HD));

    let fake = Fake::new(friendly, packets());
    let camera = open(&fake, "WYZE_CAKP2JFUS");
    camera.start_live(Quality::Low).unwrap();
    assert_eq!(frames(&camera).len(), 3);
}

#[test]
fn live_without_an_answer_to_the_resolution() {
    let script = |cmd, p: &[u8]| if cmd < 10010 { friendly(cmd, p) } else { vec![] };
    let fake = Fake::new(script, vec![video(0, &[&SPS_HD, &PIC_KEY], true)]);
    let camera = open(&fake, "HL_CAM4");
    camera.start_live(Quality::Highest).unwrap();
    assert_eq!(camera.set_quality(Quality::Low), Err(Error::Timeout));
    assert_eq!(frames(&camera).len(), 1);

    // WYZEC1 is never asked.
    let camera = open(&fake, "WYZEC1");
    fake.forget();
    camera.start_live(Quality::Low).unwrap();
    assert!(fake.sent().is_empty());
}

#[test]
fn sign_in_failures() {
    let open_with = |script: fn(u16, &[u8]) -> Replies| {
        let fake = Fake::new(script, vec![]);
        let result = Camera::open(Box::new(Link(fake.clone())), &target("HL_CAM4"));
        (fake, result.map(|c| (c.has_audio(), c.sign_in_code().map(String::from))))
    };
    let (fake, result) = open_with(|_, _| vec![]);
    assert_eq!(result, Err(Error::Timeout));
    assert!(fake.closed.load(Ordering::SeqCst));

    let (fake, result) = open_with(|_, _| vec![(10001, vec![3; 16])]);
    assert!(matches!(result, Err(Error::Protocol(_))), "{result:?}");
    assert!(fake.closed.load(Ordering::SeqCst));

    // An unreadable result doesn't stop the session.
    for reply in [&b""[..], b"{", b"garbage", b"{\"connectionRes\":1}", b"\xff{}\0"] {
        let reply = reply.to_vec();
        let script = move |cmd, p: &[u8]| match cmd {
            10002 => vec![(10003, reply.clone())],
            _ => friendly(cmd, p),
        };
        let camera = open(&Fake::new(script, vec![]), "HL_CAM4");
        assert!(camera.has_audio() && camera.sign_in_code().is_none());
    }
}

#[test]
fn announced_audio() {
    for (info, want) in [
        (r#"{}"#, true),
        (r#"{"channelRequestResult":{"audio":"1"}}"#, true),
        (r#"{"channelRequestResult":{"audio":"0"}}"#, false),
        (r#"{"channelResquestResult":{"audio":"0"}}"#, false),
        (r#"{"channelRequestResult":{}}"#, true),
        (r#"{"channelRequestResult":3}"#, true),
    ] {
        let result = format!(r#"{{"connectionRes":"2","cameraInfo":{info}}}"#);
        let script = move |cmd, p: &[u8]| match cmd {
            10002 => vec![(10003, result.clone().into())],
            _ => friendly(cmd, p),
        };
        let camera = open(&Fake::new(script, vec![]), "HL_CAM4");
        assert_eq!(camera.has_audio(), want, "{info}");
        assert_eq!(camera.sign_in_code(), Some("2"));
    }
}

#[test]
fn base_station() {
    // The base answers with an empty challenge while the camera wakes up.
    let script = |cmd, p: &[u8]| match cmd {
        10000 => vec![(10001, vec![0]), (10001, challenge(0)), (10001, challenge(6))],
        _ => friendly(cmd, p),
    };
    let fake = Fake::new(script, vec![]);
    let base = BaseStation { enr: "QRSTUVWXYZ012345".into(), mac: "AABBCCDDEE00".into() };
    let options = Options { base: Some(base.clone()), ..Options::default() };
    let mut target = target("WVOD1");
    target.enr = "ABCDEFGHIJKLMNOP".into();
    Camera::open_with(Box::new(Link(fake.clone())), &target, options).unwrap();
    let sent = fake.sent();
    assert!(String::from_utf8_lossy(&sent[0].1).contains(r#""mac":"AABBCCDDEE01""#));
    let want = auth::challenge_response(b"0123456789ABCDEF", 6, &target.enr, Some(&base), [0; 4]);
    assert_eq!(sent[1].1[..16], want[16..32]);
}

#[test]
fn replies_inside_an_envelope() {
    let mut fake = Fake::new(friendly, vec![]);
    Arc::get_mut(&mut fake).unwrap().envelope = 36;
    open(&fake, "HL_CAM4").start_live(Quality::Low).unwrap();
}

#[test]
fn audio_option_and_formats() {
    let adts = [&[0xFF, 0xF1, 0x60, 0x40, 0x01, 0x7F, 0xFC][..], &[7, 8, 9]].concat();
    let adts_crc = [&[0xFF, 0xF0, 0x60, 0x40, 0x01, 0x7F, 0xFC, 1, 2][..], &[7, 8, 9]].concat();
    let packets = vec![
        sound(id::AAC_WYZE, 0, &adts),
        sound(id::AAC_ADTS, 0, &adts_crc),
        sound(id::AAC_RAW, 0, &[7, 8, 9]),
        sound(id::AAC_ADTS, 0, &adts[..7]), // only a header
        sound(id::OPUS, 0, &[1, 2]),
    ];
    let camera = open(&Fake::new(friendly, packets.clone()), "HL_CAM4");
    let got = frames(&camera);
    assert_eq!(got.len(), 4);
    assert!(got[..3].iter().all(|f| f.codec == Codec::Aac && f.data == [7, 8, 9]));
    assert_eq!((got[3].codec, got[3].sample_rate), (Codec::Opus, 48000));

    let options = Options { audio: false, ..Options::default() };
    let link = Box::new(Link(Fake::new(friendly, packets)));
    let camera = Camera::open_with(link, &target("HL_CAM4"), options).unwrap();
    assert!(!camera.has_audio() && !camera.has_speaker());
    assert!(frames(&camera).is_empty());
}

#[test]
fn time_never_goes_back() {
    let key = [&SPS_HD[..], &PIC_KEY].concat();
    let ts = [u32::MAX - 100, u32::MAX, 8999, 8999, 8000, 17999];
    let packets = ts.iter().map(|&t| Packet { unix_micro: 0, ..video(t, &[&key], true) }).collect();
    let camera = open(&Fake::new(friendly, packets), "HL_CAM4");
    let at: Vec<_> = frames(&camera).iter().map(|f| f.pts_us).collect();
    let at: Vec<_> = at.iter().map(|t| t - at[0]).collect();
    assert_eq!(at, [0, 1111, 101_111, 101_111, 101_111, 201_111]);
}

#[test]
fn tracks_share_one_timeline() {
    let start = |video_us: i64, audio_us: i64| {
        let camera = open(
            &Fake::new(
                friendly,
                vec![
                    Packet { unix_micro: video_us, ..video(0, &[&SPS_HD, &PIC_KEY], true) },
                    Packet { unix_micro: audio_us, ..sound(id::PCM_MULAW, 0, &[1; 160]) },
                ],
            ),
            "HL_CAM4",
        );
        let got = frames(&camera);
        got[1].pts_us.cast_signed() - got[0].pts_us.cast_signed()
    };
    let t = UNIX * 1_000_000;
    assert_eq!(start(t, t + 300_000), 300_000);
    assert_eq!(start(t, t - 300_000), -300_000);
    // Clocks that have nothing to do with each other are left alone.
    assert_eq!(start(t, t + 60_000_000), 0);
    assert_eq!(start(t, 0), 0);
    assert_eq!(start(0, i64::MIN), 0);
}

#[test]
fn close_wakes_a_waiting_reader() {
    let fake = Fake::new(friendly, vec![]);
    let camera = open(&fake, "HL_CAM4");
    let reader = camera.clone();
    let waiting = thread::spawn(move || reader.next_frame(Duration::from_secs(20)));
    thread::sleep(MOMENT);
    let started = Instant::now();
    camera.close();
    camera.close();
    assert_eq!(waiting.join().unwrap(), Err(Error::Closed));
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(camera.is_closed());
    assert_eq!(camera.set_siren(true), Err(Error::Closed));
    assert_eq!(camera.video_param(), Err(Error::Closed));
}

#[test]
fn same_command_waits_its_turn() {
    let fake = Fake::new(
        |cmd, p| match cmd {
            10050 => vec![(10051, vec![120, 0, 1, 20, 2, 1])],
            _ => friendly(cmd, p),
        },
        vec![],
    );
    let camera = open(&fake, "HL_CAM4");
    let (entered, inside) = mpsc::channel();
    *fake.during_request.lock().unwrap() = Some(Box::new(move |_| {
        entered.send(Instant::now()).unwrap();
        thread::sleep(MOMENT);
    }));
    let other = camera.clone();
    let first = thread::spawn(move || other.video_param());
    let begun = inside.recv().unwrap();
    let want = VideoParam {
        bitrate: 120,
        resolution: 1,
        fps: 20,
        horizontal_flip: true,
        vertical_flip: false,
    };
    assert_eq!(camera.video_param(), Ok(want));
    assert_eq!(first.join().unwrap(), Ok(want));
    assert!(inside.recv().unwrap() - begun >= MOMENT);
}

/// Answers command `cmd` with `reply` and gives the camera.
fn answering(cmd: u16, reply: &[u8]) -> Camera {
    let reply = reply.to_vec();
    let script = move |c, p: &[u8]| {
        if c == cmd { vec![(1, vec![]), (c + 1, reply.clone())] } else { friendly(c, p) }
    };
    open(&Fake::new(script, vec![]), "HL_CAM4")
}

#[test]
fn reading_settings() {
    assert_eq!(answering(10624, &[2]).night_trigger(), Ok(NightTrigger::Dark));
    assert!(matches!(answering(10624, &[0]).night_trigger(), Err(Error::Unsupported(_))));
    assert!(matches!(answering(10624, &[]).night_trigger(), Err(Error::Protocol(_))));
    assert_eq!(answering(10626, &[1]).set_night_trigger(NightTrigger::Dusk), Ok(()));
    assert!(answering(10626, &[2]).set_night_trigger(NightTrigger::Dusk).is_err());

    let at = answering(11006, &[1, 2, 3, 4, 20, 0x2c, 1]).position();
    assert_eq!(at, Ok(Position { vertical: 20, horizontal: 300 }));
    assert!(answering(11006, &[1, 2]).position().is_err());

    let points = answering(11010, &[2, 10, 90, 0, 10, 20, 0x0e, 1, 30]).cruise_points().unwrap();
    let points: Vec<_> =
        points.iter().map(|p| (p.position.vertical, p.position.horizontal, p.wait)).collect();
    assert_eq!(points, [(10, 90, 10), (20, 270, 30)]);
    assert!(answering(11010, &[2, 10, 90, 0]).cruise_points().is_err());

    let json = br#"{"1":1,"2":3,"5":20}"#;
    let padded = [&json[..], &[0, 0]].concat();
    assert_eq!(answering(10020, &padded).params(&[1, 2, 5]).unwrap()["5"], 20);
    assert!(answering(10020, b"not json").params(&[1]).is_err());
    assert!(answering(10020, b"").params(&[1]).is_err());
    assert!(answering(10050, &[1, 2]).video_param().is_err());
}

#[test]
fn refused_before_sending() {
    let fake = Fake::new(friendly, vec![]);
    let camera = open(&fake, "WYZEDB3");
    fake.forget();
    let far = Position { vertical: 181, horizontal: 0 };
    let round = Position { vertical: 0, horizontal: 360 };
    let point = |position| CruisePoint { position, wait: 0 };
    let results: Vec<Result<()>> = vec![
        camera.set_position(far),
        camera.set_position(round),
        camera.set_cruise_points(&[point(far)]),
        camera.set_cruise_points(&vec![point(Position { vertical: 0, horizontal: 0 }); 256]),
        camera.set_bitrate(0),
        camera.set_fps(0),
        camera.params(&[]).map(drop),
        camera.params(&[0; 256]).map(drop),
        camera.set_bitrate(120),
        camera.set_fps(20),
        camera.recordings(0, 10).map(drop),
        camera.recordings(10, 10).map(drop),
        camera.recordings(1, 1 << 33).map(drop),
        camera.recordings(1, 32 * 86400).map(drop),
        camera.start_playback(0, None),
        camera.start_playback(10, Some(10)),
    ];
    assert!(results.iter().all(Result::is_err), "{results:?}");
    assert!(matches!(results[8], Err(Error::Unsupported(_))));
    assert!(fake.sent().is_empty());
}

#[test]
fn position_is_sent_behind_a_time() {
    let fake = Fake::new(friendly, vec![]);
    let camera = open(&fake, "HL_PAN3");
    fake.forget();
    camera.set_position(Position { vertical: 20, horizontal: 300 }).unwrap();
    let (cmd, p) = &fake.sent()[0];
    assert_eq!((*cmd, &p[4..]), (11018, &[20, 0x2c, 1][..]));
    assert!(u32::from_le_bytes(p[..4].try_into().unwrap()) < 1_000_000_000);
}

#[test]
fn support_by_model() {
    use Support::{No, Unknown, Yes};
    for (control, model, want) in [
        (Control::Fps, "WYZEDB3", No),
        (Control::Bitrate, "WYZEC1", No),
        (Control::Quality, "WYZEC1", No),
        (Control::Quality, "HL_CAM4", Yes),
        (Control::PanTilt, "HL_PAN3", Yes),
        (Control::PanTilt, "HL_CAM4", No),
        (Control::PanTilt, "", Unknown),
        (Control::Spotlight, "HL_BC", No),
        (Control::Spotlight, "HL_CAM3P", Unknown),
        (Control::Siren, "WYZEC1-JZ", No),
        (Control::Playback, "HL_WCO2", No),
        (Control::Playback, "HL_CAM4", Yes),
    ] {
        assert_eq!(control.support(model), want, "{control:?} {model}");
        assert_eq!(control.supports(model), want != No);
    }
}

#[test]
fn speaker() {
    let fake = Fake::new(friendly, vec![sound(id::PCM_S16LE, 0, &[0; 320])]);
    let camera = open(&fake, "HL_PAN3");
    assert!(camera.send_speaker(&[0; 320]).is_err());
    assert!(camera.start_speaker().is_err(), "the format isn't known yet");
    frames(&camera);
    fake.forget();

    // 8 kHz cameras play at 16 kHz.
    let format = camera.start_speaker().unwrap();
    assert_eq!(format, SpeakerFormat { codec: Codec::PcmS16le, sample_rate: 16000, channels: 1 });
    assert_eq!(fake.sent(), [(10010, vec![3, 1])]);

    camera.send_speaker(&[1; 700]).unwrap(); // two frames and 60 bytes
    camera.send_speaker_pcm(&[2; 130]).unwrap(); // makes 320 bytes with the rest
    let audio = std::mem::take(&mut *fake.audio.lock().unwrap());
    let shape: Vec<_> = audio.iter().map(|a| (a.0, a.1.len(), a.2, a.3, a.4)).collect();
    let frame = |ts| (id::PCM_S16LE, 320, ts, 16000, 1);
    assert_eq!(shape, [frame(0), frame(10_000), frame(20_000)]);

    // Starting again starts time again, without a second handshake.
    fake.forget();
    camera.start_speaker().unwrap();
    assert!(fake.sent().is_empty());
    camera.send_speaker(&[1; 320]).unwrap();
    assert_eq!(fake.audio.lock().unwrap()[0].2, 0);

    camera.stop_speaker().unwrap();
    assert_eq!(fake.sent(), [(10010, vec![3, 2])]);
    camera.stop_speaker().unwrap();
    assert_eq!(fake.sent().len(), 1);
    assert!(camera.send_speaker(&[1; 320]).is_err());

    camera.start_speaker().unwrap();
    fake.forget();
    camera.close();
    assert_eq!(fake.sent(), [(10010, vec![3, 2])]);

    fake.two_way.store(false, Ordering::SeqCst);
    assert!(matches!(open(&fake, "HL_PAN3").start_speaker(), Err(Error::Closed | Error::Unsupported(_))));
}

#[test]
fn speaker_codecs() {
    for (codec, rate, len, expect, step) in [
        (id::PCM_MULAW, 8000, 320, vec![160, 160], 20_000),
        (id::AAC_WYZE, 16000, 100, vec![107], 64_000),
        (id::OPUS, 16000, 80, vec![80], 60_000),
    ] {
        let packet = Packet { sample_rate: rate, ..sound(codec, 0, &[0; 160]) };
        let fake = Fake::new(friendly, vec![packet]);
        let camera = open(&fake, "HL_CAM4");
        frames(&camera);
        camera.start_speaker().unwrap();
        camera.send_speaker(&vec![5; len]).unwrap();
        camera.send_speaker(&vec![5; len]).unwrap();
        let audio = fake.audio.lock().unwrap().clone();
        let lens: Vec<_> = audio.iter().map(|a| a.1.len()).collect();
        assert_eq!(lens, [&expect[..], &expect].concat());
        assert!(audio.windows(2).all(|w| w[1].2 - w[0].2 == step));
        assert_eq!(camera.send_speaker_pcm(&[0; 160]).is_ok(), codec == id::PCM_MULAW);
    }
}

fn footage(start: u32, minutes: usize, bitmap: &[u8]) -> Vec<u8> {
    let mut p = vec![1, 1, 1];
    p.extend_from_slice(&start.to_le_bytes());
    p.extend_from_slice(&(minutes as u16).to_le_bytes());
    p.extend_from_slice(&(bitmap.len() as u16).to_le_bytes());
    p.extend_from_slice(bitmap);
    p
}

#[test]
fn listing_recordings() {
    // Everything was recorded. A late answer comes before each right one.
    let script = |cmd, p: &[u8]| match cmd {
        10350 => {
            let start = u32::from_le_bytes(p[2..6].try_into().unwrap());
            let minutes = usize::from(u16::from_le_bytes([p[6], p[7]]));
            assert_eq!(start % 3600, 0);
            let all = vec![0xFF; minutes.div_ceil(8)];
            vec![
                (10351, footage(start - 720 * 60, 720, &[0; 90])),
                (10351, footage(start, minutes, &all)),
            ]
        }
        10352 => vec![(10353, vec![1, 1, 0, 0, 0, 2, 1, 0, 0])],
        _ => friendly(cmd, p),
    };
    let fake = Fake::new(script, vec![]);
    let camera = open(&fake, "HL_CAM4");
    fake.forget();
    let (start, end) = (UNIX, UNIX + 24 * 3600);
    assert_eq!(camera.recordings(start, end), Ok(vec![Recording { start, end }]));
    assert_eq!(fake.sent().len(), 3);
    assert_eq!(camera.recording_range(), Ok(Recording { start: 1, end: 258 }));
    assert!(answering(10352, &[1; 8]).recording_range().is_err());

    let refused = answering(10350, &[2, 1]).recordings(start, end);
    assert_eq!(refused, Err(Error::Io(NO_SD_CARD.into())));
    let battery = open(&fake, "HL_WCO2").recordings(start, end);
    assert!(matches!(battery, Err(Error::Unsupported(_))));
}

#[test]
fn playback() {
    const SEC: i64 = 1_000_000;
    const T0: i64 = UNIX * SEC;
    const LIVE: i64 = T0 + 86400 * SEC;
    let picture = |at: i64, key: bool, recorded: bool| Packet {
        unix_micro: at,
        playback: recorded,
        ..video(0, &[&SPS_HD, if key { &PIC_KEY } else { &PIC_DELTA }], key)
    };
    let noise = |at: i64| Packet { unix_micro: at, ..sound(id::PCM_MULAW, 0, &[1; 160]) };
    let packets = vec![
        picture(LIVE, true, false),               // live
        noise(T0),                                // before the picture
        picture(T0 - SEC, false, true),           // no keyframe yet
        picture(T0, true, true),                  // 0
        noise(T0 - SEC / 2),                      // before the start
        noise(LIVE),                              // live
        noise(T0 + SEC / 2),                      // 0.5 s
        picture(LIVE, false, false),              // live
        picture(T0 + SEC, false, true),           // 1 s
        picture(T0 + 601 * SEC, true, true),      // after a gap: 1.05 s
        noise(T0 + 601 * SEC + SEC / 10),         // 1.15 s
        picture(T0 + 3600 * SEC, false, true),    // the end
        picture(T0 + 3601 * SEC, false, true),
    ];
    let fake = Fake::new(friendly, packets);
    let camera = open(&fake, "HL_CAM4");
    fake.forget();
    camera.start_playback(UNIX, Some(UNIX + 3600)).unwrap();
    let got = frames(&camera);
    let at: Vec<_> = got.iter().map(|f| (f.pts_us - got[0].pts_us) / 1000).collect();
    assert_eq!(at, [0, 500, 1000, 1050, 1150]);
    assert_eq!(got[4].captured_us, T0 + 601 * SEC + SEC / 10);
    assert!(camera.playback_ended());
    assert_eq!(camera.next_frame(MOMENT), Err(Error::Closed));
    assert!(!camera.is_closed());

    let time = (UNIX as u32).to_le_bytes();
    let command = |action| (10150, [&[action, 1][..], &time].concat());
    camera.close();
    assert_eq!(fake.sent(), [command(1), command(2)]);

    // Back to live.
    let fake = Fake::new(friendly, vec![]);
    let camera = open(&fake, "HL_CAM4");
    camera.start_playback(UNIX, None).unwrap();
    fake.push(picture(LIVE, true, false));
    assert!(frames(&camera).is_empty());
    camera.start_live(Quality::Low).unwrap();
    fake.push(picture(LIVE, true, false));
    assert_eq!(frames(&camera).len(), 1);
    fake.forget();
    camera.close();
    assert!(fake.sent().is_empty());
}

/// The first frames come before the answer to the start, and more of them
/// than the link holds.
#[test]
fn frames_during_the_start_are_kept() {
    let fake = Fake::new(friendly, vec![]);
    let source = fake.clone();
    let started = AtomicBool::new(false);
    fake.on_request(move |cmd| {
        // The stop has the same number.
        if cmd != 10150 || started.swap(true, Ordering::SeqCst) {
            return;
        }
        for i in 0..150 {
            source.push(Packet {
                unix_micro: (UNIX * 1000 + i * 50) * 1000,
                playback: true,
                ..video(0, &[&SPS_HD, &PIC_KEY], true)
            });
            if i % 50 == 49 {
                thread::sleep(Duration::from_millis(200));
                assert!(source.packets.lock().unwrap().is_empty());
            }
        }
    });
    let camera = open(&fake, "HL_CAM4");
    camera.start_playback(UNIX, None).unwrap();
    let got = frames(&camera);
    assert_eq!((got.len(), got[0].captured_us), (150, UNIX * 1_000_000));
    assert!(got.windows(2).all(|w| w[0].pts_us < w[1].pts_us));
}

#[test]
fn jumping_and_going_back_to_live() {
    const SEC: i64 = 1_000_000;
    let picture = |at: i64, recorded: bool| Packet {
        unix_micro: at * SEC,
        playback: recorded,
        ..video(0, &[&SPS_HD, &PIC_KEY], true)
    };
    let fake = Fake::new(friendly, vec![picture(UNIX + 9000, true)]);
    let camera = open(&fake, "HL_CAM4");
    camera.start_playback(UNIX + 9000, None).unwrap();
    assert_eq!(frames(&camera).len(), 1);

    // Jump back. A picture from the old place is past the new end.
    fake.push(picture(UNIX + 9001, true));
    fake.push(picture(UNIX, true));
    camera.start_playback(UNIX, Some(UNIX + 60)).unwrap();
    let got = frames(&camera);
    assert_eq!((got.len(), got[0].captured_us), (1, UNIX * SEC));
    assert!(!camera.playback_ended());

    fake.push(picture(UNIX + 1, true));
    fake.push(picture(UNIX + 99999, false));
    camera.start_live(Quality::Highest).unwrap();
    let got = frames(&camera);
    assert_eq!((got.len(), got[0].captured_us), (1, (UNIX + 99999) * SEC));
}

#[test]
fn playback_refused() {
    for (reply, want) in [
        (2, Error::Io(PLAYBACK_BUSY.into())),
        (3, Error::Io(NO_SD_CARD.into())),
        (4, Error::Io(NO_RECORDING.into())),
        (9, Error::Protocol("playback was refused".into())),
    ] {
        assert_eq!(answering(10150, &[reply]).start_playback(UNIX, None), Err(want));
    }
    // The stop goes out even when the answer to the start was lost.
    let fake = Fake::new(|c, p| if c == 10150 { vec![] } else { friendly(c, p) }, vec![]);
    let camera = open(&fake, "HL_CAM4");
    assert_eq!(camera.start_playback(UNIX, None), Err(Error::Timeout));
    fake.forget();
    camera.close();
    assert_eq!(fake.sent()[0].1[0], 2);
}

#[test]
fn garbage_never_panics() {
    // A small generator is enough here and needs no dependency.
    let mut state = 0x1234_5678_9ABC_DEFFu64;
    let mut random = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let packets: Vec<Packet> = (0..3000)
        .map(|_| {
            let mut payload: Vec<u8> = (0..random() % 60).map(|_| random() as u8).collect();
            if random() % 2 == 0 {
                let kind = [0x67, 0x68, 0x65, 0x41, 0x40, 0x42, 0x44, 0x26][(random() % 8) as usize];
                payload.splice(0..0, [0, 0, 1, kind]);
            }
            Packet {
                codec: (random() % 0x50 + 0x48) as u8,
                timestamp: random() as u32,
                payload,
                is_keyframe: random() % 2 == 0,
                sample_rate: [0, 8000, 7, u32::MAX][(random() % 4) as usize],
                channels: random() as u8,
                unix_micro: random().cast_signed(),
                playback: random() % 2 == 0,
                ..Packet::default()
            }
        })
        .collect();
    let mut live = Muxer::live(true);
    let mut exact = Muxer::exact(true);
    for playback in [false, true] {
        let camera = open(&Fake::new(friendly, packets.clone()), "HL_CAM4");
        if playback {
            camera.start_playback(1, None).unwrap();
        }
        while let Ok(frame) = camera.next_frame(Duration::ZERO) {
            let _ = live.push(&frame);
            let _ = exact.push(&frame);
        }
    }
}

/// Cam v3 without DTLS sends A-law at 16 kHz under the wrong name.
#[test]
fn mislabelled_sound_of_cam_v3() {
    let fake = Fake::new(
        friendly,
        vec![
            video(0, &[&SPS_HD, &PIC_KEY], true),
            Packet { codec: id::G726, ..sound(0, 0, &[0xD5; 640]) },
            Packet { codec: id::G726, ..sound(0, 320, &[0xD5; 640]) },
        ],
    );
    let camera = open(&fake, "WYZE_CAKP2JFUS");
    camera.start_live(Quality::Highest).unwrap();
    let sounds: Vec<_> = frames(&camera).into_iter().filter(|f| f.kind == Kind::Audio).collect();
    assert_eq!(sounds.len(), 2);
    assert!(sounds.iter().all(|f| f.codec == Codec::PcmAlaw && f.sample_rate == 16000));
    // The announced rate still counts for the clock: 320 ticks are 40 ms.
    assert_eq!(sounds[1].pts_us - sounds[0].pts_us, 40_000);
}
