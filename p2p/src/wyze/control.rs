//! Typed camera settings.
//!
//! The commands follow the list in docker-wyze-bridge. A setter only sends:
//! cameras answer too unevenly to wait for them. Read the value back to be sure.

use super::camera::{Camera, Quality, REPLY_TIMEOUT};
use super::hl;
use crate::transport::{Error, Result};
use serde_json::Value;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Command ids. A reply has the id of its command plus one.
pub mod cmd {
    pub const GET_PARAMS: u16 = 10020;
    pub const SET_STATUS_LIGHT: u16 = 10032;
    pub const SET_NIGHT_VISION: u16 = 10042;
    pub const SET_IR_LED: u16 = 10046;
    pub const GET_VIDEO_PARAM: u16 = 10050;
    /// Frame rate, bitrate and flips on all models; also the resolution on some.
    pub const SET_VIDEO_PARAM: u16 = 10052;
    pub const SET_RESOLUTION: u16 = 10056;
    pub const TAKE_PHOTO: u16 = 10058;
    pub const SET_MOTION_TAGGING: u16 = 10292;
    pub const GET_NIGHT_TRIGGER: u16 = 10624;
    pub const SET_NIGHT_TRIGGER: u16 = 10626;
    pub const SET_SIREN: u16 = 10630;
    pub const SET_SPOTLIGHT: u16 = 10646;
    pub const ROTATE_BY_DEGREE: u16 = 11000;
    pub const ROTATE_BY_ACTION: u16 = 11002;
    pub const RESET_ROTATION: u16 = 11004;
    pub const GET_POSITION: u16 = 11006;
    pub const GET_CRUISE_POINTS: u16 = 11010;
    pub const SET_CRUISE_POINTS: u16 = 11012;
    pub const SET_CRUISE: u16 = 11016;
    pub const SET_POSITION: u16 = 11018;
    pub const SET_MOTION_TRACKING: u16 = 11022;
}

/// Setting ids for [`Camera::params`].
pub mod param {
    pub const STATUS_LIGHT: u8 = 1;
    pub const NIGHT_VISION: u8 = 2;
    /// Firmware 4.50.4 and 4.51 to 4.53 leaves bitrate and resolution out; use
    /// [`Camera::video_param`](super::Camera::video_param) for those.
    pub const BITRATE: u8 = 3;
    pub const RESOLUTION: u8 = 4;
    pub const FPS: u8 = 5;
    pub const HORIZONTAL_FLIP: u8 = 6;
    pub const VERTICAL_FLIP: u8 = 7;
    pub const MOTION_DETECTION: u8 = 13;
    pub const MOTION_TAGGING: u8 = 21;
    pub const IR_LED: u8 = 50;

    pub const DEFAULT: [u8; 10] = [
        STATUS_LIGHT,
        NIGHT_VISION,
        BITRATE,
        RESOLUTION,
        FPS,
        HORIZONTAL_FLIP,
        VERTICAL_FLIP,
        MOTION_DETECTION,
        MOTION_TAGGING,
        IR_LED,
    ];
}

/// A camera without an optional setting doesn't answer, so don't wait long.
pub(super) const OPTIONAL_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Control {
    Quality,
    Bitrate,
    Fps,
    HorizontalFlip,
    VerticalFlip,
    VideoParam,
    Params,
    NightVision,
    NightTrigger,
    IrLed,
    Spotlight,
    Siren,
    StatusLight,
    MotionTagging,
    TakePhoto,
    /// Turning, reading and setting the position, and going home.
    PanTilt,
    Cruise,
    MotionTracking,
    Speaker,
    Playback,
}

/// What is known about a model without asking the camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Support {
    Yes,
    No,
    /// Try it. The camera may ignore it.
    Unknown,
}

impl Control {
    pub const ALL: [Self; 20] = [
        Self::Quality,
        Self::Bitrate,
        Self::Fps,
        Self::HorizontalFlip,
        Self::VerticalFlip,
        Self::VideoParam,
        Self::Params,
        Self::NightVision,
        Self::NightTrigger,
        Self::IrLed,
        Self::Spotlight,
        Self::Siren,
        Self::StatusLight,
        Self::MotionTagging,
        Self::TakePhoto,
        Self::PanTilt,
        Self::Cruise,
        Self::MotionTracking,
        Self::Speaker,
        Self::Playback,
    ];

    /// False only when the model is known not to have it.
    pub fn supports(self, model: &str) -> bool {
        self.support(model) != Support::No
    }

    pub fn support(self, model: &str) -> Support {
        use Support::{No, Unknown, Yes};
        let pan = matches!(model, "WYZECP1_JEF" | "HL_PAN2" | "HL_PAN3" | "HL_PANP");
        // Hardware without the light or siren that later models got.
        let first_generation = matches!(model, "WYZEC1" | "WYZEC1-JZ" | "WYZECP1_JEF");
        match self {
            // K10052 makes WYZEC1 drop the link.
            Self::Quality | Self::HorizontalFlip | Self::VerticalFlip if model == "WYZEC1" => No,
            Self::Bitrate | Self::Fps if matches!(model, "WYZEC1" | "WYZEDB3") => No,
            Self::PanTilt | Self::Cruise | Self::MotionTracking if pan => Yes,
            Self::PanTilt | Self::Cruise | Self::MotionTracking if !model.is_empty() => No,
            // Their built-in lights ignore the common command.
            Self::Spotlight if model == "HL_CAM4" || integrated_light(model) => No,
            Self::Spotlight | Self::Siren if first_generation => No,
            Self::Playback if on_battery(model) => No,
            // The app plays from the SD card of these.
            Self::Playback
                if matches!(
                    model,
                    "WYZEC1" | "WYZEC1-JZ" | "WYZECP1_JEF" | "HL_PAN2" | "HL_PAN3" | "HL_PANP"
                        | "HL_CAM3P" | "HL_CAM4" | "HL_DB2" | "WYZE_CAKP2JFUS" | "WYZE_CAKP1JFUS"
                        | "HL_CFL2" | "HL_BC"
                ) => Yes,
            Self::Quality if !model.is_empty() => Yes,
            _ => Unknown,
        }
    }
}

/// Battery cameras and their base station keep their files another way.
fn on_battery(model: &str) -> bool {
    matches!(model, "WVOD1" | "HL_WCO2" | "WVODB1")
}

fn integrated_light(model: &str) -> bool {
    matches!(model, "HL_CFL2" | "HL_BC")
}

/// Models that set the resolution with K10052.
pub(super) fn old_commands(model: &str) -> bool {
    matches!(model, "WYZEDB3" | "WVOD1" | "HL_WCO2" | "WYZEC1")
}

pub(super) fn resolution(model: &str, quality: Quality) -> Option<(u16, Vec<u8>)> {
    resolution_command(
        model,
        match quality {
            Quality::Highest => 0,
            Quality::Low => 1,
            Quality::Balanced => 2,
        },
    )
}

/// `quality`: 0 = best, 1 = 360p, 2 = 720p, 3 = 2K, 4 = floodlight, and any
/// other value goes to the camera as it is.
pub(super) fn resolution_command(model: &str, quality: u8) -> Option<(u16, Vec<u8>)> {
    const BITRATE_MAX: u16 = 0xF0;
    const BITRATE_LOW: u16 = 0x3C;

    if model == "WYZEC1" {
        return None;
    }
    let is_2k = matches!(model, "HL_CAM3P" | "HL_PANP" | "HL_CAM4" | "HL_DB2" | "HL_CFL2");
    // HL_BC needs the floodlight's value for its 2304x1296 stream; the usual
    // 2K value leaves it at 360p.
    let best = match () {
        () if integrated_light(model) => 4,
        () if is_2k => 3,
        () => 0,
    };
    let (mut size, mut bitrate) = match quality {
        0 | 4 => (best, BITRATE_MAX),
        1 => (1, BITRATE_LOW),
        3 if !is_2k => (best, BITRATE_MAX),
        other => (other, BITRATE_MAX),
    };
    if !old_commands(model) {
        let [low, high] = bitrate.to_le_bytes();
        return Some((cmd::SET_RESOLUTION, vec![size.wrapping_add(1), low, high, 0, 0]));
    }
    // The only pair seen to make WYZEDB3 stream.
    if model == "WYZEDB3" && quality == 0 {
        (size, bitrate) = (3, 0xB4);
    }
    let [low, high] = bitrate.to_le_bytes();
    Some((cmd::SET_VIDEO_PARAM, vec![low, high, size.wrapping_add(1), 0, 0, 0]))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NightVision {
    On,
    Off,
    Auto,
}

/// When automatic night vision switches on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NightTrigger {
    Dusk,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Stop,
    Left,
    Right,
    Up,
    Down,
}

/// Where a pan camera looks. The range depends on the model: tilt is 0-40 on
/// Pan v1 and v2 and 0-180 (0 = straight up) on Pan v3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub vertical: u8,
    pub horizontal: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CruisePoint {
    pub position: Position,
    /// Seconds to stay. Zero means the app's default of 10.
    pub wait: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoParam {
    pub bitrate: u16,
    pub resolution: u8,
    pub fps: u8,
    pub horizontal_flip: bool,
    pub vertical_flip: bool,
}

pub(super) fn on_off(on: bool) -> u8 {
    if on { 1 } else { 2 }
}

/// Unlike the switches, 1 is the normal picture and 2 is flipped.
fn flip(on: bool) -> u8 {
    if on { 2 } else { 1 }
}

fn speed_or_default(speed: u8) -> u8 {
    if (1..=9).contains(&speed) { speed } else { 5 }
}

pub(super) fn invalid(what: impl Into<String>) -> Error {
    Error::Io(what.into())
}

pub(super) fn short(what: &str, len: usize) -> Error {
    Error::Protocol(format!("{what} reply has {len} bytes"))
}

fn check_position(p: Position) -> Result<()> {
    // The widest physical range. The firmware clamps the rest.
    if p.vertical > 180 || p.horizontal > 359 {
        return Err(invalid("the position is outside 0-180 by 0-359 degrees"));
    }
    Ok(())
}

impl Camera {
    pub fn set_night_vision(&self, mode: NightVision) -> Result<()> {
        let mode = match mode {
            NightVision::On => 1,
            NightVision::Off => 2,
            NightVision::Auto => 3,
        };
        self.send_command(cmd::SET_NIGHT_VISION, &[mode])
    }

    /// Switches the infrared LEDs. On a camera with far and near ones this
    /// changes the far ones only.
    pub fn set_ir_led(&self, on: bool) -> Result<()> {
        self.send_command(cmd::SET_IR_LED, &[on_off(on)])
    }

    pub fn night_trigger(&self) -> Result<NightTrigger> {
        parse_night_trigger(&self.optional(cmd::GET_NIGHT_TRIGGER, &[])?)
    }

    /// Waits until the camera confirms.
    pub fn set_night_trigger(&self, trigger: NightTrigger) -> Result<()> {
        let value = match trigger {
            NightTrigger::Dusk => 1,
            NightTrigger::Dark => 2,
        };
        match self.optional(cmd::SET_NIGHT_TRIGGER, &[value])?.first() {
            Some(1) => Ok(()),
            _ => Err(Error::Protocol("the night vision trigger was not set".into())),
        }
    }

    /// Only the kind that is sold separately.
    pub fn set_spotlight(&self, on: bool) -> Result<()> {
        if !Control::Spotlight.supports(self.model()) {
            return Err(Error::Unsupported("switching this light"));
        }
        self.send_command(cmd::SET_SPOTLIGHT, &[on_off(on)])
    }

    /// Siren and flashing LED together.
    pub fn set_siren(&self, on: bool) -> Result<()> {
        self.send_command(cmd::SET_SIREN, &[on_off(on); 2])
    }

    pub fn set_horizontal_flip(&self, on: bool) -> Result<()> {
        self.set_video_param(Control::HorizontalFlip, [0, 0, 0, 0, flip(on), 0])
    }

    pub fn set_vertical_flip(&self, on: bool) -> Result<()> {
        self.set_video_param(Control::VerticalFlip, [0, 0, 0, 0, 0, flip(on)])
    }

    /// Bitrate of the encoder in kilobytes per second.
    pub fn set_bitrate(&self, kbytes: u16) -> Result<()> {
        if kbytes == 0 {
            return Err(invalid("the bitrate can't be zero"));
        }
        let [low, high] = kbytes.to_le_bytes();
        self.set_video_param(Control::Bitrate, [low, high, 0, 0, 0, 0])
    }

    pub fn set_fps(&self, fps: u8) -> Result<()> {
        if fps == 0 {
            return Err(invalid("the frame rate can't be zero"));
        }
        self.set_video_param(Control::Fps, [0, 0, 0, fps, 0, 0])
    }

    /// Zero bytes mean "no change".
    fn set_video_param(&self, control: Control, payload: [u8; 6]) -> Result<()> {
        // Refused here, because these models lose the link or the picture.
        if !control.supports(self.model()) {
            return Err(Error::Unsupported("changing this video setting"));
        }
        self.send_command(cmd::SET_VIDEO_PARAM, &payload)
    }

    pub fn video_param(&self) -> Result<VideoParam> {
        parse_video_param(&self.request(
            cmd::GET_VIDEO_PARAM,
            cmd::GET_VIDEO_PARAM + 1,
            &[],
            REPLY_TIMEOUT,
        )?)
    }

    /// Reads settings by id (see [`param`]). The answer is a JSON object with
    /// one key per id; ids the firmware doesn't know are missing.
    pub fn params(&self, ids: &[u8]) -> Result<Value> {
        let count = u8::try_from(ids.len()).ok().filter(|n| *n > 0);
        let count = count.ok_or_else(|| invalid("ask for 1 to 255 settings"))?;
        let mut payload = vec![count];
        payload.extend_from_slice(ids);
        let reply = self.request(cmd::GET_PARAMS, cmd::GET_PARAMS + 1, &payload, REPLY_TIMEOUT)?;
        parse_params(&reply)
    }

    /// Saves a photo to the SD card in the camera.
    pub fn take_photo(&self) -> Result<()> {
        self.send_command(cmd::TAKE_PHOTO, &[1])
    }

    /// One step in a direction. `speed` is 1 to 9; anything else means 5.
    pub fn rotate(&self, direction: Direction, speed: u8) -> Result<()> {
        // One byte per axis.
        let [h, v] = match direction {
            Direction::Stop => [0, 0],
            Direction::Left => [1, 0],
            Direction::Right => [2, 0],
            Direction::Up => [0, 1],
            Direction::Down => [0, 2],
        };
        self.send_command(cmd::ROTATE_BY_ACTION, &[h, v, speed_or_default(speed)])
    }

    /// Turns by a number of degrees. The firmware only takes vertical values
    /// that fit in 8 bits.
    pub fn rotate_by(&self, horizontal: i16, vertical: i8, speed: u8) -> Result<()> {
        let mut p = horizontal.to_le_bytes().to_vec();
        p.extend_from_slice(&i16::from(vertical).to_le_bytes());
        p.push(speed_or_default(speed));
        self.send_command(cmd::ROTATE_BY_DEGREE, &p)
    }

    pub fn set_position(&self, position: Position) -> Result<()> {
        check_position(position)?;
        // The camera orders these commands by time.
        let ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        self.send_command(cmd::SET_POSITION, &position_payload((ms % 1_000_000_000) as u32, position))
    }

    pub fn position(&self) -> Result<Position> {
        let seconds = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        parse_position(&self.request(
            cmd::GET_POSITION,
            cmd::GET_POSITION + 1,
            &(seconds as u32).to_le_bytes(),
            REPLY_TIMEOUT,
        )?)
    }

    /// Turns to the stored home position.
    pub fn reset_rotation(&self) -> Result<()> {
        self.send_command(cmd::RESET_ROTATION, &[3])
    }

    /// Going round the stored points.
    pub fn set_cruise(&self, on: bool) -> Result<()> {
        self.send_command(cmd::SET_CRUISE, &[on_off(on)])
    }

    pub fn cruise_points(&self) -> Result<Vec<CruisePoint>> {
        parse_cruise_points(&self.request(
            cmd::GET_CRUISE_POINTS,
            cmd::GET_CRUISE_POINTS + 1,
            &[],
            REPLY_TIMEOUT,
        )?)
    }

    pub fn set_cruise_points(&self, points: &[CruisePoint]) -> Result<()> {
        let count = u8::try_from(points.len()).map_err(|_| invalid("too many points, 255 at most"))?;
        let mut p = vec![count];
        for point in points {
            check_position(point.position)?;
            p.push(point.position.vertical);
            p.extend_from_slice(&point.position.horizontal.to_le_bytes());
            p.push(if point.wait == 0 { 10 } else { point.wait });
        }
        self.send_command(cmd::SET_CRUISE_POINTS, &p)
    }

    /// Following whatever moves.
    pub fn set_motion_tracking(&self, on: bool) -> Result<()> {
        self.send_command(cmd::SET_MOTION_TRACKING, &[on_off(on)])
    }

    pub fn set_status_light(&self, on: bool) -> Result<()> {
        self.send_command(cmd::SET_STATUS_LIGHT, &[on_off(on)])
    }

    /// The box drawn around motion.
    pub fn set_motion_tagging(&self, on: bool) -> Result<()> {
        self.send_command(cmd::SET_MOTION_TAGGING, &[on_off(on)])
    }

    pub(super) fn optional(&self, cmd: u16, payload: &[u8]) -> Result<Vec<u8>> {
        self.request(cmd, cmd + 1, payload, OPTIONAL_TIMEOUT)
    }
}

fn parse_night_trigger(p: &[u8]) -> Result<NightTrigger> {
    match p.first() {
        Some(1) => Ok(NightTrigger::Dusk),
        Some(2) => Ok(NightTrigger::Dark),
        Some(_) => Err(Error::Unsupported("choosing when night vision starts")),
        None => Err(short("night vision trigger", 0)),
    }
}

/// `[time: 4] + position`.
fn position_payload(time: u32, position: Position) -> Vec<u8> {
    let mut p = time.to_le_bytes().to_vec();
    p.push(position.vertical);
    p.extend_from_slice(&position.horizontal.to_le_bytes());
    p
}

fn parse_position(p: &[u8]) -> Result<Position> {
    match p {
        [_, _, _, _, vertical, low, high, ..] => Ok(Position {
            vertical: *vertical,
            horizontal: u16::from_le_bytes([*low, *high]),
        }),
        _ => Err(short("position", p.len())),
    }
}

fn parse_cruise_points(p: &[u8]) -> Result<Vec<CruisePoint>> {
    let points = p.first().and_then(|&n| p.get(1..1 + 4 * usize::from(n)));
    let points = points.ok_or_else(|| short("cruise points", p.len()))?;
    Ok(points
        .as_chunks()
        .0
        .iter()
        .map(|&[vertical, a, b, wait]| CruisePoint {
            position: Position { vertical, horizontal: u16::from_le_bytes([a, b]) },
            wait,
        })
        .collect())
}

fn parse_params(p: &[u8]) -> Result<Value> {
    let end = p.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
    serde_json::from_slice(&p[..end])
        .map_err(|_| Error::Protocol("the settings reply is not JSON".into()))
}

fn parse_video_param(p: &[u8]) -> Result<VideoParam> {
    match p {
        [low, high, resolution, fps, h, v, ..] => Ok(VideoParam {
            bitrate: u16::from_le_bytes([*low, *high]),
            resolution: *resolution,
            fps: *fps,
            horizontal_flip: *h == 2,
            vertical_flip: *v == 2,
        }),
        _ => Err(short("video settings", p.len())),
    }
}

/// Media types of [`media`].
pub(super) const RETURN_AUDIO: u8 = 3;

/// K10010, which turns one kind of media on or off.
pub(super) fn media(kind: u8, on: bool) -> (u16, [u8; 2]) {
    (10010, [kind, on_off(on)])
}

pub(super) fn media_frame(kind: u8, on: bool) -> Vec<u8> {
    let (cmd, payload) = media(kind, on);
    hl::build(cmd, &payload)
}
