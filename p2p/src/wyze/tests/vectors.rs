//! Checks against the output of go2rtc, the reference.

use super::super::audio::{self, Codec, flac};
use super::super::auth::{self, BaseStation};
use super::super::control::{self, media_frame, resolution_command};
use super::super::{
    Camera, CruisePoint, Direction, NightTrigger, NightVision, Position, hl, nal, param,
};
use super::{Fake, friendly, open};
use crate::transport::Result;
use serde_json::Value;
use std::sync::OnceLock;

fn vectors() -> &'static Value {
    static V: OnceLock<Value> = OnceLock::new();
    V.get_or_init(|| {
        serde_json::from_str(include_str!("../../../tests/vectors/wyze.json")).unwrap()
    })
}

fn list(name: &str) -> &'static [Value] {
    let list = vectors()[name].as_array().unwrap();
    assert!(!list.is_empty());
    list
}

fn unhex(v: &Value) -> Vec<u8> {
    let s = v.as_str().unwrap();
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn num(v: &Value) -> u64 {
    v.as_u64().unwrap()
}

#[test]
fn resolution() {
    for v in list("resolution") {
        let got = resolution_command(v["model"].as_str().unwrap(), num(&v["quality"]) as u8);
        let got = got.map(|(cmd, p)| hl::build(cmd, &p)).unwrap_or_default();
        assert_eq!(got, unhex(&v["sent"]), "{v}");
    }
}

#[test]
fn controls() {
    type Call = fn(&Camera) -> Result<()>;
    let calls: Vec<(&str, Call)> = vec![
        ("night_vision_1", |c| c.set_night_vision(NightVision::On)),
        ("night_vision_3", |c| c.set_night_vision(NightVision::Auto)),
        ("ir_led_on", |c| c.set_ir_led(true)),
        ("ir_led_off", |c| c.set_ir_led(false)),
        ("get_night_trigger", |c| c.night_trigger().map(drop)),
        ("set_night_trigger_dark", |c| c.set_night_trigger(NightTrigger::Dark)),
        ("spotlight_on", |c| c.set_spotlight(true)),
        ("spotlight_off", |c| c.set_spotlight(false)),
        ("siren_on", |c| c.set_siren(true)),
        ("siren_off", |c| c.set_siren(false)),
        ("hflip_on", |c| c.set_horizontal_flip(true)),
        ("hflip_off", |c| c.set_horizontal_flip(false)),
        ("vflip_on", |c| c.set_vertical_flip(true)),
        ("vflip_off", |c| c.set_vertical_flip(false)),
        ("take_photo", |c| c.take_photo()),
        ("rotate_stop", |c| c.rotate(Direction::Stop, 5)),
        ("rotate_left", |c| c.rotate(Direction::Left, 9)),
        ("rotate_right", |c| c.rotate(Direction::Right, 0)),
        ("rotate_up", |c| c.rotate(Direction::Up, 1)),
        ("rotate_down", |c| c.rotate(Direction::Down, 10)),
        ("rotate_degree", |c| c.rotate_by(-300, 127, 3)),
        ("reset_rotation", |c| c.reset_rotation()),
        ("cruise_on", |c| c.set_cruise(true)),
        ("get_cruise_points", |c| c.cruise_points().map(drop)),
        ("set_cruise_points", |c| {
            c.set_cruise_points(&[
                CruisePoint { position: Position { vertical: 10, horizontal: 270 }, wait: 0 },
                CruisePoint { position: Position { vertical: 180, horizontal: 359 }, wait: 30 },
            ])
        }),
        ("motion_tracking_on", |c| c.set_motion_tracking(true)),
        ("status_light_off", |c| c.set_status_light(false)),
        ("motion_tagging_off", |c| c.set_motion_tagging(false)),
        ("bitrate", |c| c.set_bitrate(0x1234)),
        ("fps", |c| c.set_fps(20)),
        ("get_params", |c| c.params(&param::DEFAULT).map(drop)),
        ("get_video_param", |c| c.video_param().map(drop)),
        ("get_recording_range", |c| c.recording_range().map(drop)),
    ];
    let mut checked = 0;
    for v in list("controls") {
        let (model, name) = (v["model"].as_str().unwrap(), v["name"].as_str().unwrap());
        let expected: Vec<Vec<u8>> = v["sent"].as_array().unwrap().iter().map(unhex).collect();
        match name {
            "start_speaker" => assert_eq!(expected, [media_frame(3, true)]),
            // Left out on purpose.
            "motion_detection_on" | "get_ir_groups" | "set_ir_groups_near" => continue,
            "stop_speaker" => assert_eq!(expected, [media_frame(3, false)]),
            _ => {
                let fake = Fake::new(friendly, vec![]);
                let camera = open(&fake, model);
                fake.forget();
                let call = calls.iter().find(|c| c.0 == name).unwrap().1;
                let result = call(&camera);
                let sent = fake.sent.lock().unwrap().clone();
                if name.starts_with("spotlight") && !control::Control::Spotlight.supports(model) {
                    assert!(result.is_err() && sent.is_empty());
                    continue;
                }
                // go2rtc lets these through, and WYZEC1 then drops
                // the link.
                if model == "WYZEC1" && matches!(name, "bitrate" | "fps" | "hflip_on" | "hflip_off" | "vflip_on" | "vflip_off") {
                    assert!(result.is_err() && sent.is_empty());
                    continue;
                }
                assert_eq!(sent, expected, "{model} {name}");
                assert!(!v["error"].as_bool().unwrap() || result.is_err(), "{model} {name}");
            }
        }
        checked += 1;
    }
    assert_eq!(checked, 474);
}

#[test]
fn sign_in() {
    for v in list("challenge") {
        let challenge: [u8; 16] = unhex(&v["challenge"]).try_into().unwrap();
        let mut got = auth::challenge_response(
            &challenge,
            num(&v["status"]) as u8,
            v["enr"].as_str().unwrap(),
            None,
            [9, 8, 7, 6],
        );
        assert_eq!(got[16..32], unhex(&v["response"])[..], "{v}");
        assert_eq!(got.drain(32..36).collect::<Vec<_>>(), [9, 8, 7, 6]);
        assert_eq!(got, unhex(&v["k10002_without_session"]), "{v}");
    }
    let base = BaseStation { enr: "QRSTUVWXYZ012345".into(), mac: "AABBCCDDEE00".into() };
    assert_eq!(auth::auth_request("aabbccddee01", None), unhex(&vectors()["k10000"]));
    assert_eq!(auth::auth_request("aabbccddee01", Some(&base)), unhex(&vectors()["k10000_base"]));
    let got =
        auth::challenge_response(b"0123456789ABCDEF", 6, "ABCDEFGHIJKLMNOP", Some(&base), [0; 4]);
    assert_eq!(got[..32], unhex(&vectors()["k10002_base_prefix"])[..]);
    for v in list("k10010") {
        let kind = num(&v["type"]) as u8;
        assert_eq!(media_frame(kind, true), unhex(&v["on"]));
        assert_eq!(media_frame(kind, false), unhex(&v["off"]));
    }
}

#[test]
fn envelope() {
    for v in list("envelope") {
        let data = unhex(&v["data"]);
        let found = v["found"].as_bool().unwrap();
        assert_eq!(hl::extract(&data).is_some(), found, "{v}");
        assert_eq!(hl::extract(&data).unwrap_or_default(), unhex(&v["hl"]));
        assert_eq!(hl::is_reply(&data, 10001), v["match"].as_bool().unwrap());
        for cut in 0..data.len() {
            let _ = hl::payload(&data[..cut]);
        }
    }
}

/// `isAUD` in go2rtc, which doesn't know the codec.
fn go_delimiter(u: &[u8]) -> bool {
    u[0] & 0x1F == 9
        || (u.len() == 3 && u[0] & 0x7E == 70 && u[1] & 7 != 0 && matches!(u[2], 0x10 | 0x30 | 0x50))
}

#[test]
fn annexb() {
    for v in list("annexb") {
        let data = unhex(&v["annexb"]);
        let mut avcc = Vec::new();
        for unit in nal::units(&data).filter(|u| !go_delimiter(u)) {
            avcc.extend_from_slice(&(unit.len() as u32).to_be_bytes());
            avcc.extend_from_slice(unit);
        }
        assert_eq!(avcc, unhex(&v["avcc"]), "{v}");
        nal::summarize(&data, false);
        nal::summarize(&data, true);
    }
}

#[test]
fn sps_size() {
    for (name, h265) in [("h264_sps", false), ("h265_sps", true)] {
        let mut readable = 0;
        for v in list(name) {
            let got = nal::Sps::parse(&unhex(&v["sps"]), h265);
            // A cut-off SPS may still be read here if the size came through.
            if v["ok"].as_bool().unwrap() {
                let got = got.unwrap();
                assert_eq!((u64::from(got.width), u64::from(got.height)), (num(&v["w"]), num(&v["h"])));
                readable += 1;
            }
        }
        assert!(readable >= 2, "{name}");
    }
}

#[test]
fn g711() {
    let ints = |name| list(name).iter().map(|v| v.as_i64().unwrap()).collect::<Vec<_>>();
    for (i, (u, a)) in ints("ulaw_decode").into_iter().zip(ints("alaw_decode")).enumerate() {
        assert_eq!(i64::from(audio::mulaw_to_pcm(i as u8)), u);
        assert_eq!(i64::from(audio::alaw_to_pcm(i as u8)), a);
    }
    let samples = (-32768..=32767).step_by(97);
    for ((s, u), a) in samples.zip(ints("ulaw_encode")).zip(ints("alaw_encode")) {
        assert_eq!(i64::from(audio::pcm_to_mulaw(s as i16)), u, "{s}");
        assert_eq!(i64::from(audio::pcm_to_alaw(s as i16)), a, "{s}");
    }
}

#[test]
fn aac() {
    for v in list("aac") {
        let (rate, channels) = (num(&v["rate"]) as u32, num(&v["channels"]) as u8);
        assert_eq!(audio::aac_config(rate, channels), unhex(&v["config"]), "{v}");
        let header = audio::adts_header(rate, channels, 300).map(|h| h.to_vec());
        match v.get("adts_300") {
            Some(want) => {
                let header = header.unwrap();
                assert_eq!(header, unhex(want), "{v}");
                assert_eq!(audio::adts_header_len(&header), 7);
            }
            None => assert_eq!(header, None),
        }
    }
}

#[test]
fn flac_frames() {
    for v in list("flac") {
        let codec = match v["codec"].as_str().unwrap() {
            "PCMU" => Codec::PcmMulaw,
            "PCMA" => Codec::PcmAlaw,
            _ => Codec::PcmS16le,
        };
        let channels = num(&v["channels"]) as u8;
        let pcm = audio::to_pcm(codec, &unhex(&v["src"])).unwrap();
        let first = num(&v["index"]) * (pcm.len() / usize::from(channels)) as u64;
        assert_eq!(flac::frame(&pcm, channels, 8000, first).unwrap(), unhex(&v["flac"]), "{v}");
    }
    // The Go header has four bytes in front for the "fLaC" mark.
    assert_eq!(flac::stream_info(16000, 1)[..], unhex(&vectors()["flac_header"])[4..]);

    for (n, want) in [
        (0u64, "00"),
        (0x7f, "7f"),
        (0x80, "c280"),
        (0x7ff, "dfbf"),
        (0x800, "e0a080"),
        (0xffff, "efbfbf"),
        (0x10000, "f0908080"),
        (0x1fffff, "f7bfbfbf"),
        (0x200000, "f888808080"),
        (0x3ffffff, "fbbfbfbfbf"),
        (0x4000000, "fc8480808080"),
        (0x7fffffff, "fdbfbfbfbfbf"),
        (0x80000000, "fe828080808080"),
        (0xfffffffff, "febfbfbfbfbfbf"),
        (0x1000000000, "00"),
    ] {
        let mut b = Vec::new();
        flac::write_number(&mut b, n);
        assert_eq!(b, unhex(&want.into()), "{n:x}");
    }
}

#[test]
fn playback() {
    use super::super::playback::testing::*;
    for v in list("playback") {
        let unix = v["unix"].as_i64().unwrap();
        assert_eq!(start_frame(unix), unhex(&v["start"]));
        assert_eq!(stop_frame(unix), unhex(&v["stop"]));
        assert_eq!(minutes_frame(unix, 61), unhex(&v["minutes_61"]));
    }
    for v in list("record_info") {
        let got = parse_minutes(&unhex(&v["payload"]));
        assert_eq!(got.is_err(), v["error"].as_bool().unwrap(), "{v}");
        let got: Vec<_> = got.unwrap_or_default().iter().map(|r| (r.start, r.end)).collect();
        let want = v["recordings"].as_array().unwrap();
        let want: Vec<_> = want
            .iter()
            .map(|r| (r["start"].as_i64().unwrap(), r["end"].as_i64().unwrap()))
            .collect();
        assert_eq!(got, want, "{v}");
    }
}

#[test]
fn quality_names() {
    use super::super::Quality;
    for (quality, n) in [(Quality::Highest, 0), (Quality::Low, 1), (Quality::Balanced, 2)] {
        assert_eq!(control::resolution("HL_CAM4", quality), resolution_command("HL_CAM4", n));
    }
}
