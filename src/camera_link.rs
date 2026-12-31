//! Joins the camera settings to the camera protocol.

use crate::controls::{
    CameraLink, Direction, LinkError, NightTrigger, NightVision, PtzPosition, VideoParam,
};
use serde_json::{Map, Value};
use wyze_p2p::transport::Error;
use wyze_p2p::wyze::{self, Camera, Control};

/// A signed-in camera. Clones of the `Camera` share one connection, so this can
/// use the one that shows live video.
pub struct Link(pub Camera);

type LinkResult<T = ()> = Result<T, LinkError>;

impl Link {
    /// Does `job` if the model may have `control`, and puts errors into words.
    fn with<T>(
        &self,
        control: Control,
        job: impl FnOnce(&Camera) -> wyze_p2p::transport::Result<T>,
    ) -> LinkResult<T> {
        if !control.supports(self.0.model()) {
            return Err(LinkError::NotSupported);
        }
        job(&self.0).map_err(|e| {
            if e == Error::Closed {
                // The connection doesn't come back. This makes the session
                // refuse the questions that are still to come.
                self.0.close();
            }
            in_words(e)
        })
    }
}

fn in_words(error: Error) -> LinkError {
    let text = match error {
        Error::Unsupported(_) => return LinkError::NotSupported,
        Error::Timeout => "The camera didn't answer in time".to_string(),
        Error::Closed => "The connection to the camera was lost".to_string(),
        other => {
            let text = other.to_string();
            let mut rest = text.chars();
            rest.next().map_or_else(String::new, |c| c.to_uppercase().chain(rest).collect())
        }
    };
    LinkError::Failed(text)
}

fn flipped(on: bool) -> u8 {
    if on { 2 } else { 1 }
}

impl CameraLink for Link {
    fn params(&self, ids: &[u8]) -> LinkResult<Map<String, Value>> {
        match self.with(Control::Params, |c| c.params(ids))? {
            Value::Object(params) => Ok(params),
            _ => Err(LinkError::Failed("The camera's settings aren't readable".to_string())),
        }
    }

    fn video_param(&self) -> LinkResult<VideoParam> {
        let video = self.with(Control::VideoParam, Camera::video_param)?;
        Ok(VideoParam {
            bitrate: video.bitrate,
            fps: video.fps,
            hor_flip: flipped(video.horizontal_flip),
            ver_flip: flipped(video.vertical_flip),
        })
    }

    fn night_trigger(&self) -> LinkResult<NightTrigger> {
        Ok(match self.with(Control::NightTrigger, Camera::night_trigger)? {
            wyze::NightTrigger::Dusk => NightTrigger::Dusk,
            wyze::NightTrigger::Dark => NightTrigger::Dark,
        })
    }

    fn ptz_position(&self) -> LinkResult<PtzPosition> {
        let position = self.with(Control::PanTilt, Camera::position)?;
        Ok(PtzPosition { vertical: position.vertical, horizontal: position.horizontal })
    }

    fn set_night_vision(&self, mode: NightVision) -> LinkResult {
        let mode = match mode {
            NightVision::On => wyze::NightVision::On,
            NightVision::Off => wyze::NightVision::Off,
            NightVision::Auto => wyze::NightVision::Auto,
        };
        self.with(Control::NightVision, |c| c.set_night_vision(mode))
    }

    fn set_ir_led(&self, on: bool) -> LinkResult {
        self.with(Control::IrLed, |c| c.set_ir_led(on))
    }

    fn set_night_trigger(&self, trigger: NightTrigger) -> LinkResult {
        let trigger = match trigger {
            NightTrigger::Dusk => wyze::NightTrigger::Dusk,
            NightTrigger::Dark => wyze::NightTrigger::Dark,
        };
        self.with(Control::NightTrigger, |c| c.set_night_trigger(trigger))
    }

    fn set_status_light(&self, on: bool) -> LinkResult {
        self.with(Control::StatusLight, |c| c.set_status_light(on))
    }

    fn set_spotlight(&self, on: bool) -> LinkResult {
        self.with(Control::Spotlight, |c| c.set_spotlight(on))
    }

    fn set_siren(&self, on: bool) -> LinkResult {
        self.with(Control::Siren, |c| c.set_siren(on))
    }

    fn set_horizontal_flip(&self, on: bool) -> LinkResult {
        self.with(Control::HorizontalFlip, |c| c.set_horizontal_flip(on))
    }

    fn set_vertical_flip(&self, on: bool) -> LinkResult {
        self.with(Control::VerticalFlip, |c| c.set_vertical_flip(on))
    }

    fn set_motion_tagging(&self, on: bool) -> LinkResult {
        self.with(Control::MotionTagging, |c| c.set_motion_tagging(on))
    }

    fn set_fps(&self, fps: u8) -> LinkResult {
        self.with(Control::Fps, |c| c.set_fps(fps))
    }

    fn set_bitrate(&self, kilobytes: u16) -> LinkResult {
        self.with(Control::Bitrate, |c| c.set_bitrate(kilobytes))
    }

    fn rotate(&self, direction: Direction, speed: u8) -> LinkResult {
        let direction = match direction {
            Direction::Left => wyze::Direction::Left,
            Direction::Right => wyze::Direction::Right,
            Direction::Up => wyze::Direction::Up,
            Direction::Down => wyze::Direction::Down,
        };
        self.with(Control::PanTilt, |c| c.rotate(direction, speed))
    }

    fn stop_rotation(&self) -> LinkResult {
        self.with(Control::PanTilt, |c| c.rotate(wyze::Direction::Stop, 0))
    }

    fn reset_rotation(&self) -> LinkResult {
        self.with(Control::PanTilt, Camera::reset_rotation)
    }

    fn set_ptz_position(&self, position: PtzPosition) -> LinkResult {
        let position =
            wyze::Position { vertical: position.vertical, horizontal: position.horizontal };
        self.with(Control::PanTilt, |c| c.set_position(position))
    }

    fn set_cruise(&self, on: bool) -> LinkResult {
        self.with(Control::Cruise, |c| c.set_cruise(on))
    }

    fn set_motion_tracking(&self, on: bool) -> LinkResult {
        self.with(Control::MotionTracking, |c| c.set_motion_tracking(on))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls;
    use crate::live::lock;
    use serde_json::json;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use wyze_p2p::transport::{Packet, Result, Target, Transport};

    type Script = dyn Fn(u16, &[u8]) -> Result<Vec<u8>> + Send + Sync;

    /// A camera that answers from a script. Clones share what was sent.
    #[derive(Clone)]
    struct Fake {
        script: Arc<Script>,
        sent: Arc<Mutex<Vec<(u16, Vec<u8>)>>>,
        closed: Arc<AtomicBool>,
    }

    fn frame(cmd: u16, payload: &[u8]) -> Vec<u8> {
        let mut frame = vec![0; 16];
        frame[..3].copy_from_slice(b"HL\x05");
        frame[4..6].copy_from_slice(&cmd.to_le_bytes());
        frame[6..8].copy_from_slice(&(payload.len() as u16).to_le_bytes());
        frame.extend_from_slice(payload);
        frame
    }

    impl Fake {
        fn log(&self, payload: &[u8]) -> (u16, Vec<u8>) {
            let sent = (u16::from_le_bytes([payload[4], payload[5]]), payload[16..].to_vec());
            lock(&self.sent).push(sent.clone());
            sent
        }

        fn sent(&self) -> Vec<(u16, Vec<u8>)> {
            std::mem::take(&mut lock(&self.sent))
        }
    }

    impl Transport for Fake {
        fn av_client_start(&self, _: Duration) -> Result<()> {
            Ok(())
        }
        fn request(
            &self,
            payload: &[u8],
            matches: &(dyn Fn(&[u8]) -> bool + Sync),
            _: Duration,
        ) -> Result<Vec<u8>> {
            let (cmd, body) = self.log(payload);
            let reply = frame(cmd + 1, &(self.script)(cmd, &body)?);
            if matches(&reply) { Ok(reply) } else { Err(Error::Timeout) }
        }
        fn send(&self, payload: &[u8]) -> Result<()> {
            self.log(payload);
            Ok(())
        }
        fn recv_frame(&self, _: Duration) -> Result<Packet> {
            Err(Error::Timeout)
        }
        fn send_audio(&self, _: u8, _: &[u8], _: u32, _: u32, _: u8) -> Result<()> {
            Ok(())
        }
        fn start_speaker(&self) -> Result<()> {
            Ok(())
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
        fn remote_addr(&self) -> std::net::SocketAddr {
            ([127, 0, 0, 1], 1).into()
        }
        fn close(&self) {
            self.closed.store(true, Ordering::SeqCst);
        }
    }

    fn open(
        model: &str,
        script: impl Fn(u16, &[u8]) -> Result<Vec<u8>> + Send + Sync + 'static,
    ) -> (Link, Fake) {
        let fake = Fake {
            script: Arc::new(move |cmd, body| match cmd {
                10000 => Ok(b"\x030123456789ABCDEF".to_vec()),
                10002 | 10008 => Ok(br#"{"connectionRes":"1"}"#.to_vec()),
                _ => script(cmd, body),
            }),
            sent: Arc::default(),
            closed: Arc::default(),
        };
        let target = Target {
            host: "127.0.0.1".into(),
            uid: "TESTUID0000000000000".into(),
            enr: "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345".into(),
            mac: "aabbccddee01".into(),
            model: model.into(),
            dtls: true,
        };
        let camera = Camera::open(Box::new(fake.clone()), &target).unwrap();
        fake.sent();
        (Link(camera), fake)
    }

    /// Says yes to everything.
    fn yes(_: u16, _: &[u8]) -> Result<Vec<u8>> {
        Ok(vec![1])
    }

    const PAN: &str = "HL_PAN3";

    #[test]
    fn reads_what_the_camera_says() {
        let (link, _) = open(PAN, |cmd, _| {
            Ok(match cmd {
                10020 => br#"{"1":1,"2":3}"#.to_vec(),
                10050 => vec![0x78, 0, 3, 20, 1, 2],
                10624 => vec![2],
                11006 => vec![0, 0, 0, 0, 40, 0x2C, 1],
                _ => return Err(Error::Timeout),
            })
        });
        assert_eq!(Value::Object(link.params(&[1, 2]).unwrap()), json!({ "1": 1, "2": 3 }));
        let video = VideoParam { bitrate: 120, fps: 20, hor_flip: 1, ver_flip: 2 };
        assert_eq!(link.video_param(), Ok(video));
        assert_eq!(link.night_trigger(), Ok(NightTrigger::Dark));
        assert_eq!(link.ptz_position(), Ok(PtzPosition { vertical: 40, horizontal: 300 }));
        assert_eq!(link.spotlight(), Err(LinkError::NotSupported));
    }

    #[test]
    fn sends_each_setting() {
        let (link, fake) = open(PAN, yes);
        let checks: Vec<(LinkResult, u16, Vec<u8>)> = vec![
            (link.set_night_vision(NightVision::On), 10042, vec![1]),
            (link.set_night_vision(NightVision::Off), 10042, vec![2]),
            (link.set_night_vision(NightVision::Auto), 10042, vec![3]),
            (link.set_ir_led(false), 10046, vec![2]),
            (link.set_night_trigger(NightTrigger::Dark), 10626, vec![2]),
            (link.set_status_light(true), 10032, vec![1]),
            (link.set_spotlight(true), 10646, vec![1]),
            (link.set_siren(false), 10630, vec![2, 2]),
            (link.set_horizontal_flip(true), 10052, vec![0, 0, 0, 0, 2, 0]),
            (link.set_vertical_flip(false), 10052, vec![0, 0, 0, 0, 0, 1]),
            (link.set_motion_tagging(false), 10292, vec![2]),
            (link.set_fps(15), 10052, vec![0, 0, 0, 15, 0, 0]),
            (link.set_bitrate(240), 10052, vec![240, 0, 0, 0, 0, 0]),
            (link.rotate(Direction::Left, 9), 11002, vec![1, 0, 9]),
            (link.rotate(Direction::Down, 1), 11002, vec![0, 2, 1]),
            (link.stop_rotation(), 11002, vec![0, 0, 5]),
            (link.reset_rotation(), 11004, vec![3]),
            (link.set_cruise(true), 11016, vec![1]),
            (link.set_motion_tracking(false), 11022, vec![2]),
        ];
        let sent = fake.sent();
        assert_eq!(sent.len(), checks.len());
        for ((result, cmd, payload), sent) in checks.into_iter().zip(sent) {
            assert_eq!((result, sent), (Ok(()), (cmd, payload)));
        }
        link.set_ptz_position(PtzPosition { vertical: 40, horizontal: 300 }).unwrap();
        // It starts with the time.
        assert_eq!(fake.sent()[0].1[4..], [40, 0x2C, 1]);
    }

    #[test]
    fn a_refusal_is_an_error() {
        let (link, _) = open(PAN, |_, _| Ok(vec![0]));
        let result = link.set_night_trigger(NightTrigger::Dusk);
        assert!(matches!(result, Err(LinkError::Failed(_))));
    }

    #[test]
    fn errors_are_sentences() {
        let failed = |text: &str| LinkError::Failed(text.to_string());
        assert_eq!(in_words(Error::Unsupported("x")), LinkError::NotSupported);
        assert_eq!(in_words(Error::Timeout), failed("The camera didn't answer in time"));
        assert_eq!(in_words(Error::Closed), failed("The connection to the camera was lost"));
        assert_eq!(in_words(Error::Io("no route".into())), failed("No route"));
        let LinkError::Failed(text) = in_words(Error::Protocol("x".into())) else { panic!() };
        assert!(text.starts_with("Unexpected reply"));
        let (link, _) = open(PAN, |_, _| Ok(b"[1]".to_vec()));
        assert!(matches!(link.params(&[1]), Err(LinkError::Failed(_))));
    }

    /// A lost connection must not be asked again, but a question without an
    /// answer must not stop the others.
    #[test]
    fn stops_asking_once_the_connection_is_lost() {
        let (link, fake) = open(PAN, |_, _| Err(Error::Closed));
        let lost = LinkError::Failed("The connection to the camera was lost".to_string());
        assert_eq!(link.night_trigger(), Err(lost.clone()));
        assert!(fake.closed.load(Ordering::SeqCst) && link.0.is_closed());
        assert_eq!(fake.sent().len(), 1);
        assert_eq!(link.video_param(), Err(lost.clone()));
        assert_eq!(link.set_status_light(true), Err(lost));
        assert!(controls::values(PAN, &link).is_empty());
        assert!(fake.sent().is_empty());

        let (link, fake) = open(PAN, |_, _| Err(Error::Timeout));
        assert!(link.night_trigger().is_err() && link.video_param().is_err());
        assert!(!link.0.is_closed());
        assert_eq!(fake.sent().len(), 2);
    }

    #[test]
    fn the_settings_page_works_through_it() {
        let (link, _) = open(PAN, |cmd, _| {
            Ok(match cmd {
                10020 => br#"{"1":1,"2":3,"21":1,"50":1}"#.to_vec(),
                10050 => vec![120, 0, 3, 20, 1, 2],
                _ => return Err(Error::Timeout),
            })
        });
        let values = controls::values(PAN, &link);
        for (id, value) in [
            ("night_vision", json!("auto")),
            ("motion_tagging", json!(true)),
            ("flip_vertical", json!(true)),
        ] {
            assert_eq!(values.get(id), Some(&value), "{id}");
        }
    }

    /// The page must not offer what the library knows a model lacks.
    #[test]
    fn both_sides_agree_on_the_models() {
        let library = |id: &str| match id {
            "night_vision" => vec![Control::NightVision, Control::Params],
            "night_trigger" => vec![Control::NightTrigger],
            "flip_horizontal" => vec![Control::HorizontalFlip, Control::VideoParam],
            "flip_vertical" => vec![Control::VerticalFlip, Control::VideoParam],
            "fps" => vec![Control::Fps, Control::VideoParam],
            "bitrate" => vec![Control::Bitrate, Control::VideoParam],
            "ir_lights" => vec![Control::IrLed, Control::Params],
            "status_light" => vec![Control::StatusLight, Control::Params],
            "spotlight" => vec![Control::Spotlight],
            "motion_tagging" => vec![Control::MotionTagging, Control::Params],
            "siren" | "siren_off" => vec![Control::Siren],
            "pan_tilt" => vec![Control::PanTilt, Control::Cruise, Control::MotionTracking],
            "privacy_mode" | "restart" => vec![], // through the cloud
            other => panic!("{other} is not checked"),
        };
        for model in [
            "WYZEC1", "WYZEC1-JZ", "WYZE_CAKP2JFUS", "WYZECP1_JEF", "WYZEDB3", "WVOD1", "WVODB1",
            "HL_WCO2", "HL_CAM3P", "HL_CAM4", "HL_CFL2", "HL_BC", "HL_DB2", "HL_PAN2", "HL_PAN3",
            "HL_PANP", "HL_PAN4", "GW_GC1", "",
        ] {
            for id in controls::offered(model) {
                for control in library(id) {
                    assert!(control.supports(model), "{model} {id}");
                }
            }
        }
    }
}
