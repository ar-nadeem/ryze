//! Camera settings: which ones a model has, how they look in the interface,
//! and what the camera's values mean. The link to the camera is a trait, so
//! this knows nothing about the protocol.

use crate::offline;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::fmt;
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tauri::State;

// ---- The link to a camera --------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum LinkError {
    /// The camera or its model does not have this.
    NotSupported,
    /// Anything else, in words for a person.
    Failed(String),
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::NotSupported => f.write_str("This camera doesn't have that setting"),
            Self::Failed(why) => f.write_str(why),
        }
    }
}

type LinkResult<T = ()> = Result<T, LinkError>;

/// The number is the camera's own value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NightVision {
    On = 1,
    Off = 2,
    Auto = 3,
}

/// When automatic night vision switches on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NightTrigger {
    Dusk = 1,
    Dark = 2,
}

/// The answer to K10050.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoParam {
    /// In kilobytes per second.
    pub bitrate: u16,
    pub fps: u8,
    /// 1 is the normal picture, 2 is flipped.
    pub hor_flip: u8,
    pub ver_flip: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Left = 1,
    Right = 2,
    Up = 3,
    Down = 4,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct PtzPosition {
    pub vertical: u8,
    pub horizontal: u16,
}

/// A command session with one camera. The number at a method is the
/// command it sends; `p2p/src/wyze` has the contents. They block until it is
/// sent, or until the answer is there for those that read. Different reads are
/// made at the same time; a link that can't do that has to queue them itself.
pub trait CameraLink: Send + Sync {
    /// K10020: the camera's JSON object, one key per id.
    fn params(&self, ids: &[u8]) -> LinkResult<Map<String, Value>>;
    /// K10050.
    fn video_param(&self) -> LinkResult<VideoParam>;
    /// K10624. A camera without the setting gives an error.
    fn night_trigger(&self) -> LinkResult<NightTrigger>;
    /// Not every link can read this.
    fn spotlight(&self) -> LinkResult<bool> {
        Err(LinkError::NotSupported)
    }
    /// K11006.
    fn ptz_position(&self) -> LinkResult<PtzPosition>;

    fn set_night_vision(&self, mode: NightVision) -> LinkResult;
    fn set_ir_led(&self, on: bool) -> LinkResult;
    fn set_night_trigger(&self, trigger: NightTrigger) -> LinkResult;
    fn set_status_light(&self, on: bool) -> LinkResult;
    fn set_spotlight(&self, on: bool) -> LinkResult;
    fn set_siren(&self, on: bool) -> LinkResult;
    fn set_horizontal_flip(&self, on: bool) -> LinkResult;
    fn set_vertical_flip(&self, on: bool) -> LinkResult;
    fn set_motion_tagging(&self, on: bool) -> LinkResult;
    fn set_fps(&self, fps: u8) -> LinkResult;
    fn set_bitrate(&self, kilobytes: u16) -> LinkResult;

    /// One step. Speed is 1 to 9.
    fn rotate(&self, direction: Direction, speed: u8) -> LinkResult;
    fn stop_rotation(&self) -> LinkResult;
    fn reset_rotation(&self) -> LinkResult;
    fn set_ptz_position(&self, position: PtzPosition) -> LinkResult;
    fn set_cruise(&self, on: bool) -> LinkResult;
    fn set_motion_tracking(&self, on: bool) -> LinkResult;
}

/// What the rest of the app knows about a camera.
#[derive(Clone, Default)]
pub struct CameraFacts {
    pub mac: String,
    pub model: String,
    pub firmware: String,
    pub ip: String,
}

/// Finds cameras for the commands below.
pub trait LinkSource: Send + Sync {
    fn facts(&self, mac: &str) -> Option<CameraFacts>;
    /// Connects to the camera, or uses the connection there already is.
    fn open(&self, mac: &str) -> LinkResult<Arc<dyn CameraLink>>;
}

/// What goes through the cloud, because the cameras have no command for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CloudAction {
    PowerOff,
    PowerOn,
    Restart,
}

impl CloudAction {
    /// The name that the cloud takes.
    pub fn name(self) -> &'static str {
        match self {
            Self::PowerOff => "power_off",
            Self::PowerOn => "power_on",
            Self::Restart => "restart",
        }
    }
}

pub trait CloudActions: Send + Sync {
    /// Must refuse when the app is in offline mode, whatever was checked before.
    fn run(&self, camera: &CameraFacts, action: CloudAction) -> Result<(), String>;
    /// Whether the camera is switched off, if the cloud has said so.
    fn is_off(&self, _camera: &CameraFacts) -> Option<bool> {
        None
    }
}

/// Managed by Tauri.
pub struct Controls {
    pub links: Box<dyn LinkSource>,
    pub cloud: Box<dyn CloudActions>,
}

// ---- Models ----------------------------------------------------------------

/// What differs between the cameras that take these commands.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Features {
    /// Flipping the picture.
    flip: bool,
    /// Frame rate and bitrate.
    encoder: bool,
    /// One can be attached. The model does not tell whether it is there.
    spotlight: bool,
    pan_tilt: bool,
    siren: bool,
}

/// `None` for a model that does not speak this protocol, or is not known.
fn features(model: &str) -> Option<Features> {
    let usual = Features {
        flip: true,
        encoder: true,
        siren: true,
        ..Default::default()
    };
    let pan = Features {
        pan_tilt: true,
        ..usual
    };
    Some(match model {
        // All four settings are K10052. The v1 drops the connection after it,
        // and on the first doorbell it has another layout.
        "WYZEC1" => Features::default(),
        "WYZEDB3" => Features {
            siren: true,
            ..Default::default()
        },
        // The first generation has no siren.
        "WYZEC1-JZ" => Features {
            siren: false,
            ..usual
        },
        "HL_CAM3P" | "HL_CAM4" | "HL_CFL2" | "HL_BC" | "HL_DB2" | "WVOD1" | "HL_WCO2" => usual,
        // Also the model of the first Floodlight.
        "WYZE_CAKP2JFUS" => Features {
            spotlight: true,
            ..usual
        },
        "WYZECP1_JEF" => Features {
            siren: false,
            ..pan
        },
        "HL_PAN2" | "HL_PAN3" | "HL_PANP" => pan,
        _ => return None,
    })
}

// ---- Descriptors -----------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Choice {
    value: Value,
    label: String,
}

/// One setting, described well enough for the interface to draw it. `value` is
/// null when the camera did not say what it is.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Control {
    id: &'static str,
    group: &'static str,
    label: &'static str,
    kind: &'static str,
    value: Value,
    options: Option<Vec<Choice>>,
    min: Option<i64>,
    max: Option<i64>,
    step: Option<i64>,
    confirm: Option<&'static str>,
    help: Option<&'static str>,
}

#[derive(Debug, Serialize)]
pub struct Fact {
    label: &'static str,
    value: String,
}

#[derive(Debug, Serialize)]
pub struct CameraControls {
    info: Vec<Fact>,
    controls: Vec<Control>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Id {
    NightVision,
    NightTrigger,
    FlipHorizontal,
    FlipVertical,
    Fps,
    Bitrate,
    IrLights,
    StatusLight,
    Spotlight,
    MotionTagging,
    Siren,
    SirenOff,
    /// These two go through the cloud.
    Privacy,
    Restart,
}

/// In the order the interface shows them.
const ALL: [Id; 14] = [
    Id::NightVision,
    Id::NightTrigger,
    Id::FlipHorizontal,
    Id::FlipVertical,
    Id::Fps,
    Id::Bitrate,
    Id::IrLights,
    Id::StatusLight,
    Id::Spotlight,
    Id::MotionTagging,
    Id::Siren,
    Id::SirenOff,
    Id::Privacy,
    Id::Restart,
];

fn is_cloud(id: Id) -> bool {
    matches!(id, Id::Privacy | Id::Restart)
}

/// Whether the camera answers when this is changed. Most commands get none.
fn is_answered(id: Id) -> bool {
    id == Id::NightTrigger
}

fn has(features: Features, id: Id) -> bool {
    match id {
        Id::FlipHorizontal | Id::FlipVertical => features.flip,
        Id::Fps | Id::Bitrate => features.encoder,
        Id::Spotlight => features.spotlight,
        Id::Siren | Id::SirenOff => features.siren,
        _ => true,
    }
}

/// Everything but the current value.
fn describe(id: Id) -> Control {
    let toggle = |id, group, label| Control {
        id,
        group,
        label,
        kind: "toggle",
        value: Value::Null,
        options: None,
        min: None,
        max: None,
        step: None,
        confirm: None,
        help: None,
    };
    let choice = |id, group, label, options: &[(&str, &str)]| {
        let options = options.iter().map(|&(value, label)| Choice {
            value: value.into(),
            label: label.to_string(),
        });
        Control {
            kind: "choice",
            options: Some(options.collect()),
            ..toggle(id, group, label)
        }
    };
    let range = |id, group, label, min, max, step| Control {
        kind: "range",
        min: Some(min),
        max: Some(max),
        step: Some(step),
        ..toggle(id, group, label)
    };
    match id {
        Id::NightVision => choice(
            "night_vision",
            "Picture",
            "Night vision",
            &[("auto", "Auto"), ("on", "On"), ("off", "Off")],
        ),
        Id::NightTrigger => Control {
            help: Some("For automatic night vision"),
            ..choice(
                "night_trigger",
                "Picture",
                "Switch to night vision",
                &[("dusk", "At dusk"), ("dark", "When it's dark")],
            )
        },
        Id::FlipHorizontal => toggle("flip_horizontal", "Picture", "Flip left and right"),
        Id::FlipVertical => toggle("flip_vertical", "Picture", "Flip upside down"),
        Id::Fps => Control {
            help: Some("Frames per second. The camera may send fewer in the dark."),
            ..range("fps", "Picture", "Frame rate", 5, 30, 1)
        },
        Id::Bitrate => Control {
            help: Some(
                "Kilobytes per second. Starting live video sets it back to the chosen quality.",
            ),
            ..range("bitrate", "Picture", "Bitrate", 30, 240, 10)
        },
        Id::IrLights => Control {
            help: Some("Lights you can't see, for night vision. Some cameras only switch the ones that reach far."),
            ..toggle("ir_lights", "Light", "Infrared lights")
        },
        Id::StatusLight => toggle("status_light", "Light", "Status light"),
        Id::Spotlight => Control {
            help: Some("Only works if a spotlight is attached to the camera"),
            ..toggle("spotlight", "Light", "Spotlight")
        },
        Id::MotionTagging => Control {
            help: Some("Draws a box around what moves"),
            ..toggle("motion_tagging", "Detection", "Motion tagging")
        },
        Id::Privacy => Control {
            help: Some("Turns the camera off, through the cloud"),
            ..toggle("privacy_mode", "Device", "Privacy mode")
        },
        Id::Restart => Control {
            kind: "action",
            confirm: Some("The camera will be offline for about a minute."),
            ..toggle("restart", "Device", "Restart the camera")
        },
        Id::Siren => Control {
            kind: "action",
            confirm: Some("The camera will sound a loud siren until you stop it."),
            ..toggle("siren", "Sound", "Sound the siren")
        },
        Id::SirenOff => Control {
            kind: "action",
            ..toggle("siren_off", "Sound", "Stop the siren")
        },
    }
}

// ---- Values ----------------------------------------------------------------

/// Keys of the K10020 answer.
const PARAM_STATUS_LIGHT: u8 = 1;
const PARAM_NIGHT_VISION: u8 = 2;
const PARAM_MOTION_TAGGING: u8 = 21;
const PARAM_IR_LED: u8 = 50;

/// Everything the camera told about its settings.
struct Readings {
    params: LinkResult<Map<String, Value>>,
    video: LinkResult<VideoParam>,
    trigger: LinkResult<NightTrigger>,
    spotlight: LinkResult<bool>,
}

impl Default for Readings {
    fn default() -> Self {
        let not_asked = LinkError::NotSupported;
        Self {
            params: Err(not_asked.clone()),
            video: Err(not_asked.clone()),
            trigger: Err(not_asked.clone()),
            spotlight: Err(not_asked),
        }
    }
}

impl Readings {
    /// Asks only what the wanted settings need, and all of it at once: a
    /// camera that does not know a question lets it time out.
    fn take(link: &dyn CameraLink, wanted: &[Id]) -> Self {
        let mut readings = Self::default();
        let ids: Vec<u8> = wanted.iter().filter_map(|id| param_of(*id)).collect();
        let video = [Id::FlipHorizontal, Id::FlipVertical, Id::Fps, Id::Bitrate];
        let video = video.iter().any(|id| wanted.contains(id));
        thread::scope(|scope| {
            if !ids.is_empty() {
                scope.spawn(|| readings.params = link.params(&ids));
            }
            if video {
                scope.spawn(|| readings.video = link.video_param());
            }
            if wanted.contains(&Id::NightTrigger) {
                scope.spawn(|| readings.trigger = link.night_trigger());
            }
            if wanted.contains(&Id::Spotlight) {
                scope.spawn(|| readings.spotlight = link.spotlight());
            }
        });
        readings
    }

    fn param(&self, id: Id) -> Option<i64> {
        let value = self.params.as_ref().ok()?.get(&param_of(id)?.to_string())?;
        value.as_i64().or_else(|| value.as_str()?.trim().parse().ok())
    }

    /// The value for the interface, or null if the camera did not give one
    /// that is known.
    fn value(&self, id: Id) -> Value {
        // 1 is on and 2 is off everywhere.
        let on = |value: Option<i64>| match value {
            Some(1) => json!(true),
            Some(2) => json!(false),
            _ => Value::Null,
        };
        let video = self.video.as_ref().ok();
        // Here 1 is the normal picture and 2 is the flipped one.
        let flipped = |value: Option<u8>| match value {
            Some(1) => json!(false),
            Some(2) => json!(true),
            _ => Value::Null,
        };
        // Zero is how the camera says "no change" when it is set.
        let number = |value: Option<i64>| value.filter(|n| *n > 0).map_or(Value::Null, Value::from);
        match id {
            Id::NightVision => match self.param(id) {
                Some(1) => json!("on"),
                Some(2) => json!("off"),
                Some(3) => json!("auto"),
                _ => Value::Null,
            },
            Id::StatusLight | Id::MotionTagging | Id::IrLights => {
                on(self.param(id))
            }
            Id::FlipHorizontal => flipped(video.map(|v| v.hor_flip)),
            Id::FlipVertical => flipped(video.map(|v| v.ver_flip)),
            Id::Fps => number(video.map(|v| v.fps.into())),
            Id::Bitrate => number(video.map(|v| v.bitrate.into())),
            Id::NightTrigger => match self.trigger {
                Ok(NightTrigger::Dusk) => json!("dusk"),
                Ok(NightTrigger::Dark) => json!("dark"),
                Err(_) => Value::Null,
            },
            Id::Spotlight => self.spotlight.as_ref().map_or(Value::Null, |on| json!(on)),
            Id::Siren | Id::SirenOff | Id::Privacy | Id::Restart => Value::Null,
        }
    }

    fn control(&self, id: Id) -> Control {
        let mut control = describe(id);
        control.value = self.value(id);
        // Room for a value that the app itself would not choose.
        if let Some(value) = control.value.as_i64() {
            control.min = control.min.map(|min| min.min(value));
            control.max = control.max.map(|max| max.max(value));
        }
        control
    }
}

fn param_of(id: Id) -> Option<u8> {
    match id {
        Id::StatusLight => Some(PARAM_STATUS_LIGHT),
        Id::NightVision => Some(PARAM_NIGHT_VISION),
        Id::MotionTagging => Some(PARAM_MOTION_TAGGING),
        Id::IrLights => Some(PARAM_IR_LED),
        _ => None,
    }
}

/// The settings a camera has, with their values.
fn read_controls(model: &str, link: &dyn CameraLink) -> Vec<Control> {
    let Some(features) = features(model) else {
        return Vec::new();
    };
    let mut wanted = ALL.to_vec();
    wanted.retain(|id| has(features, *id) && !is_cloud(*id));
    let readings = Readings::take(link, &wanted);
    // Only the camera knows whether it has this.
    wanted.retain(|id| *id != Id::NightTrigger || readings.trigger.is_ok());
    let controls = wanted.into_iter().map(|id| readings.control(id));
    controls.collect()
}

/// The setting with this name, if the model has it.
fn find_setting(model: &str, id: &str) -> Result<Id, String> {
    let found = features(model).and_then(|features| {
        let mut ids = ALL.into_iter().filter(|id| has(features, *id));
        ids.find(|candidate| describe(*candidate).id == id)
    });
    found.ok_or_else(|| LinkError::NotSupported.to_string())
}

/// Changes one setting and returns what the camera then says about it.
fn change(
    link: &dyn CameraLink,
    id: Id,
    value: &Value,
) -> Result<Control, String> {
    let sent = send(link, id, value, &describe(id))?;
    sent.map_err(|e| e.to_string())?;

    let mut control = Readings::default().control(id);
    if control.kind == "action" {
        return Ok(control);
    }
    // Without an answer, look a few times whether the camera has done it.
    let waits: &[u64] = if is_answered(id) { &[0] } else { &[0, 300, 700] };
    for wait in waits {
        thread::sleep(Duration::from_millis(*wait));
        let readings = Readings::take(link, &[id]);
        if id == Id::Spotlight && readings.spotlight == Err(LinkError::NotSupported) {
            // It can't be read. This is the last thing the camera was told.
            control.value = value.clone();
            break;
        }
        control = readings.control(id);
        if control.value == *value {
            break;
        }
    }
    Ok(control)
}

/// The outer error is a value that makes no sense, which is not sent.
fn send(
    link: &dyn CameraLink,
    id: Id,
    value: &Value,
    control: &Control,
) -> Result<LinkResult, String> {
    const WRONG: &str = "That isn't a value for this setting";
    let on = || value.as_bool().ok_or(WRONG);
    let text = || value.as_str().ok_or(WRONG);
    let number = || {
        let limits = control.min.zip(control.max);
        let inside = |n: &i64| limits.is_some_and(|(min, max)| (min..=max).contains(n));
        value.as_i64().filter(inside).ok_or(WRONG)
    };
    Ok(match id {
        Id::NightVision => link.set_night_vision(match text()? {
            "on" => NightVision::On,
            "off" => NightVision::Off,
            "auto" => NightVision::Auto,
            _ => return Err(WRONG.to_string()),
        }),
        Id::NightTrigger => link.set_night_trigger(match text()? {
            "dusk" => NightTrigger::Dusk,
            "dark" => NightTrigger::Dark,
            _ => return Err(WRONG.to_string()),
        }),
        Id::IrLights => link.set_ir_led(on()?),
        Id::StatusLight => link.set_status_light(on()?),
        Id::Spotlight => link.set_spotlight(on()?),
        Id::FlipHorizontal => link.set_horizontal_flip(on()?),
        Id::FlipVertical => link.set_vertical_flip(on()?),
        Id::MotionTagging => link.set_motion_tagging(on()?),
        Id::Fps => link.set_fps(u8::try_from(number()?).map_err(|_| WRONG)?),
        Id::Bitrate => link.set_bitrate(u16::try_from(number()?).map_err(|_| WRONG)?),
        // `set_control` sends these to the cloud.
        Id::Privacy | Id::Restart => Err(LinkError::NotSupported),
        Id::Siren => link.set_siren(true),
        Id::SirenOff => link.set_siren(false),
    })
}

// ---- Pan and tilt ----------------------------------------------------------

/// `ptz({ mac, action: "left" })`, or with `speed`, `on`, or a position.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PtzAction {
    Left { speed: Option<u8> },
    Right { speed: Option<u8> },
    Up { speed: Option<u8> },
    Down { speed: Option<u8> },
    Stop,
    /// The camera's own starting position.
    Home,
    /// Pan in degrees, 0 to 359. Tilt is 0 to 40 on most cameras.
    Goto { vertical: u8, horizontal: u16 },
    /// Only says where the camera points.
    Position,
    Cruise { on: bool },
    Tracking { on: bool },
}

/// Returns the position when that was the question.
fn move_camera(
    model: &str,
    link: &dyn CameraLink,
    action: PtzAction,
) -> Result<Option<PtzPosition>, String> {
    if !features(model).is_some_and(|f| f.pan_tilt) {
        return Err("This camera can't turn".to_string());
    }
    let step = |direction, speed: Option<u8>| {
        link.rotate(direction, speed.unwrap_or(5).clamp(1, 9))
    };
    match action {
        PtzAction::Left { speed } => step(Direction::Left, speed),
        PtzAction::Right { speed } => step(Direction::Right, speed),
        PtzAction::Up { speed } => step(Direction::Up, speed),
        PtzAction::Down { speed } => step(Direction::Down, speed),
        PtzAction::Stop => link.stop_rotation(),
        PtzAction::Home => link.reset_rotation(),
        PtzAction::Goto {
            vertical,
            horizontal,
        } => {
            // The widest any camera has; it stops at its own limits.
            if vertical > 180 || horizontal > 359 {
                return Err("The camera can't point there".to_string());
            }
            link.set_ptz_position(PtzPosition {
                vertical,
                horizontal,
            })
        }
        PtzAction::Position => {
            let position = link.ptz_position().map_err(|e| e.to_string())?;
            return Ok(Some(position));
        }
        PtzAction::Cruise { on } => link.set_cruise(on),
        PtzAction::Tracking { on } => link.set_motion_tracking(on),
    }
    .map(|()| None)
    .map_err(|e| e.to_string())
}

// ---- Commands --------------------------------------------------------------

fn facts(source: &dyn LinkSource, mac: &str) -> Result<CameraFacts, String> {
    source.facts(mac).ok_or_else(|| "Camera not found".to_string())
}

/// `offline` leaves out what needs the cloud.
fn all_controls(from: &Controls, mac: &str, offline: bool) -> Result<CameraControls, String> {
    let camera = facts(from.links.as_ref(), mac)?;
    let mut info = vec![
        ("Model", camera.model.clone()),
        ("Firmware", camera.firmware.clone()),
        ("IP address", camera.ip.clone()),
        ("MAC address", camera.mac.clone()),
    ];
    let mut controls = Vec::new();
    if features(&camera.model).is_some() {
        match from.links.open(mac) {
            Ok(link) => controls = read_controls(&camera.model, link.as_ref()),
            Err(error) if offline => return Err(error.to_string()),
            // A camera in privacy mode may not answer, and the way to end that
            // is among the cloud controls.
            Err(error) => info.push(("Other settings", error.to_string())),
        }
        if !offline {
            let ids = ALL.into_iter().filter(|id| is_cloud(*id));
            controls.extend(ids.map(|id| describe(id)).map(|mut control| {
                if control.kind == "toggle" {
                    control.value = json!(from.cloud.is_off(&camera));
                }
                control
            }));
        }
    }
    info.retain(|(_, value)| !value.is_empty());
    Ok(CameraControls {
        info: info.into_iter().map(|(label, value)| Fact { label, value }).collect(),
        controls,
    })
}

fn set_control(
    from: &Controls,
    mac: &str,
    id: &str,
    value: &Value,
    offline: bool,
) -> Result<Control, String> {
    let camera = facts(from.links.as_ref(), mac)?;
    let id = find_setting(&camera.model, id)?;
    if !is_cloud(id) {
        let link = from.links.open(mac).map_err(|e| e.to_string())?;
        return change(link.as_ref(), id, value);
    }
    if offline {
        return Err("This needs the cloud, and offline mode is on".to_string());
    }
    let mut control = describe(id);
    let action = match (id, value.as_bool()) {
        (Id::Restart, _) => CloudAction::Restart,
        (_, Some(true)) => CloudAction::PowerOff,
        (_, Some(false)) => CloudAction::PowerOn,
        _ => return Err("Privacy mode is either on or off".to_string()),
    };
    from.cloud.run(&camera, action)?;
    if id == Id::Privacy {
        // The cloud has taken this; the camera follows a moment later.
        control.value = value.clone();
    }
    Ok(control)
}

#[tauri::command(async)]
pub fn camera_controls(
    controls: State<'_, Controls>,
    mac: String,
) -> Result<CameraControls, String> {
    all_controls(&controls, &mac, offline::is_on())
}

#[tauri::command(async)]
pub fn set_camera_control(
    controls: State<'_, Controls>,
    mac: String,
    id: String,
    value: Value,
) -> Result<Control, String> {
    set_control(&controls, &mac, &id, &value, offline::is_on())
}

#[tauri::command(async)]
pub fn ptz(
    controls: State<'_, Controls>,
    mac: String,
    action: String,
    speed: Option<u8>,
    on: Option<bool>,
    vertical: Option<u8>,
    horizontal: Option<u16>,
) -> Result<Option<PtzPosition>, String> {
    let camera = facts(controls.links.as_ref(), &mac)?;
    let request = json!({
        "action": action, "speed": speed, "on": on,
        "vertical": vertical, "horizontal": horizontal,
    });
    let action = serde_json::from_value(request).map_err(|e| format!("Unknown move: {e}"))?;
    let link = controls.links.open(&mac).map_err(|e| e.to_string())?;
    move_camera(&camera.model, link.as_ref(), action)
}

/// Ids of what a model gets, for the tests of the link.
#[cfg(test)]
pub(crate) fn offered(model: &str) -> Vec<&'static str> {
    let Some(features) = features(model) else {
        return Vec::new();
    };
    let ids = ALL.into_iter().filter(|id| has(features, *id));
    let mut ids: Vec<_> = ids.map(|id| describe(id).id).collect();
    if features.pan_tilt {
        ids.push("pan_tilt");
    }
    ids
}

/// What the interface would show, without the settings that have no value.
#[cfg(test)]
pub(crate) fn values(model: &str, link: &dyn CameraLink) -> Map<String, Value> {
    let controls = read_controls(model, link).into_iter();
    controls.filter(|c| !c.value.is_null()).map(|c| (c.id.to_string(), c.value)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::lock;
    use std::sync::Mutex;

    /// A camera that remembers its settings and what it was told.
    struct Fake {
        params: Mutex<Map<String, Value>>,
        video: Mutex<Option<VideoParam>>,
        trigger: Mutex<Option<NightTrigger>>,
        sent: Mutex<Vec<String>>,
        /// Takes commands, but does nothing with them.
        ignores: bool,
    }

    impl Fake {
        fn new() -> Self {
            let params = json!({ "1": 1, "2": 3, "21": "1", "50": 1 });
            Self {
                params: Mutex::new(params.as_object().unwrap().clone()),
                video: Mutex::new(Some(VideoParam {
                    bitrate: 120,
                    fps: 20,
                    hor_flip: 1,
                    ver_flip: 2,
                })),
                trigger: Mutex::new(None),
                sent: Mutex::default(),
                ignores: false,
            }
        }

        fn sent(&self) -> Vec<String> {
            std::mem::take(&mut lock(&self.sent))
        }

        fn told(&self, what: String, apply: impl FnOnce()) -> LinkResult {
            lock(&self.sent).push(what);
            if !self.ignores {
                apply();
            }
            Ok(())
        }

        fn set(&self, what: &str, id: &str, value: i64) -> LinkResult {
            self.told(format!("{what} {value}"), || {
                lock(&self.params).insert(id.to_string(), value.into());
            })
        }

        fn set_video(&self, what: String, edit: impl FnOnce(&mut VideoParam)) -> LinkResult {
            self.told(what, || {
                if let Some(video) = lock(&self.video).as_mut() {
                    edit(video);
                }
            })
        }
    }

    fn wire(on: bool) -> i64 {
        if on { 1 } else { 2 }
    }

    fn answered<T: Clone>(value: &Mutex<Option<T>>) -> LinkResult<T> {
        lock(value).clone().ok_or_else(|| LinkError::Failed("no answer".to_string()))
    }

    impl CameraLink for Fake {
        fn params(&self, ids: &[u8]) -> LinkResult<Map<String, Value>> {
            let mut params = lock(&self.params).clone();
            params.retain(|key, _| ids.iter().any(|id| id.to_string() == *key));
            Ok(params)
        }
        fn video_param(&self) -> LinkResult<VideoParam> {
            answered(&self.video)
        }
        fn night_trigger(&self) -> LinkResult<NightTrigger> {
            answered(&self.trigger)
        }
        fn ptz_position(&self) -> LinkResult<PtzPosition> {
            Ok(PtzPosition { vertical: 20, horizontal: 300 })
        }
        fn set_night_vision(&self, mode: NightVision) -> LinkResult {
            self.set("night_vision", "2", mode as i64)
        }
        fn set_ir_led(&self, on: bool) -> LinkResult {
            self.set("ir_led", "50", wire(on))
        }
        fn set_night_trigger(&self, trigger: NightTrigger) -> LinkResult {
            let what = format!("night_trigger {}", trigger as u8);
            self.told(what, || *lock(&self.trigger) = Some(trigger))
        }
        fn set_status_light(&self, on: bool) -> LinkResult {
            self.set("status_light", "1", wire(on))
        }
        fn set_spotlight(&self, on: bool) -> LinkResult {
            self.told(format!("spotlight {on}"), || ())
        }
        fn set_siren(&self, on: bool) -> LinkResult {
            self.told(format!("siren {on}"), || ())
        }
        fn set_horizontal_flip(&self, on: bool) -> LinkResult {
            self.set_video(format!("hor_flip {on}"), |v| v.hor_flip = 1 + u8::from(on))
        }
        fn set_vertical_flip(&self, on: bool) -> LinkResult {
            self.set_video(format!("ver_flip {on}"), |v| v.ver_flip = 1 + u8::from(on))
        }
        fn set_motion_tagging(&self, on: bool) -> LinkResult {
            self.set("motion_tagging", "21", wire(on))
        }
        fn set_fps(&self, fps: u8) -> LinkResult {
            self.set_video(format!("fps {fps}"), |v| v.fps = fps)
        }
        fn set_bitrate(&self, kilobytes: u16) -> LinkResult {
            self.set_video(format!("bitrate {kilobytes}"), |v| v.bitrate = kilobytes)
        }
        fn rotate(&self, direction: Direction, speed: u8) -> LinkResult {
            self.told(format!("rotate {} {speed}", direction as u8), || ())
        }
        fn stop_rotation(&self) -> LinkResult {
            self.told("stop".to_string(), || ())
        }
        fn reset_rotation(&self) -> LinkResult {
            self.told("home".to_string(), || ())
        }
        fn set_ptz_position(&self, p: PtzPosition) -> LinkResult {
            self.told(format!("goto {} {}", p.vertical, p.horizontal), || ())
        }
        fn set_cruise(&self, on: bool) -> LinkResult {
            self.told(format!("cruise {on}"), || ())
        }
        fn set_motion_tracking(&self, on: bool) -> LinkResult {
            self.told(format!("tracking {on}"), || ())
        }
    }

    const V3: &str = "WYZE_CAKP2JFUS";

    fn change(model: &str, link: &Fake, id: &str, value: &Value) -> Result<Control, String> {
        let id = find_setting(model, id)?;
        super::change(link, id, value)
    }

    fn ids(controls: &[Control]) -> Vec<&'static str> {
        controls.iter().map(|c| c.id).collect()
    }

    fn value_of<'a>(controls: &'a [Control], id: &str) -> &'a Value {
        &controls.iter().find(|c| c.id == id).unwrap().value
    }

    #[test]
    fn reads_the_values_a_camera_gives() {
        let controls = read_controls(V3, &Fake::new());
        for (id, value) in [
            ("night_vision", json!("auto")),
            ("status_light", json!(true)),
            ("motion_tagging", json!(true)),
            ("ir_lights", json!(true)),
            ("flip_horizontal", json!(false)),
            ("flip_vertical", json!(true)),
            ("fps", json!(20)),
            ("bitrate", json!(120)),
            // Not readable, so not guessed.
            ("spotlight", Value::Null),
        ] {
            assert_eq!(value_of(&controls, id), &value, "{id}");
        }
        // Not answered, so not there.
        assert!(!ids(&controls).contains(&"night_trigger"));
    }

    #[test]
    fn unknown_values_are_null() {
        let fake = Fake::new();
        *lock(&fake.params) = json!({ "1": 0, "2": 9, "21": "x" }).as_object().unwrap().clone();
        *lock(&fake.video) = None;
        for control in read_controls(V3, &fake) {
            assert!(control.value.is_null(), "{}", control.id);
        }
    }

    #[test]
    fn asks_the_camera_about_optional_settings() {
        let fake = Fake::new();
        *lock(&fake.trigger) = Some(NightTrigger::Dark);
        let controls = read_controls("HL_CAM4", &fake);
        assert_eq!(value_of(&controls, "night_trigger"), "dark");
    }

    #[test]
    fn each_model_gets_what_it_has() {
        let has = |model: &str, id: &str| ids(&read_controls(model, &Fake::new())).contains(&id);
        for model in ["WYZEC1", "WYZEDB3"] {
            assert!(has(model, "night_vision") && has(model, "motion_tagging"));
            for id in ["flip_horizontal", "flip_vertical", "fps", "bitrate", "spotlight"] {
                assert!(!has(model, id), "{model} {id}");
            }
        }
        assert!(has(V3, "spotlight"));
        for model in ["WYZEC1-JZ", "HL_PAN2", "HL_PAN3", "HL_DB2", "WVOD1", "HL_CAM4", "HL_CFL2", "HL_BC"] {
            assert!(!has(model, "spotlight") && has(model, "fps"), "{model}");
        }
        for model in ["WYZEC1", "WYZEC1-JZ", "WYZECP1_JEF"] {
            assert!(!has(model, "siren") && !has(model, "siren_off"), "{model}");
        }
        assert!(has(V3, "siren") && has("HL_PAN2", "siren"));
        for model in ["GW_GC1", "HL_PAN4", "LD_CFP", ""] {
            assert!(read_controls(model, &Fake::new()).is_empty(), "{model}");
        }
    }

    #[test]
    fn sends_each_setting_and_reads_it_back() {
        let fake = Fake::new();
        for (id, value, sent) in [
            ("night_vision", json!("on"), "night_vision 1"),
            ("night_vision", json!("off"), "night_vision 2"),
            ("night_vision", json!("auto"), "night_vision 3"),
            ("night_trigger", json!("dusk"), "night_trigger 1"),
            ("night_trigger", json!("dark"), "night_trigger 2"),
            ("flip_horizontal", json!(true), "hor_flip true"),
            ("flip_vertical", json!(false), "ver_flip false"),
            ("fps", json!(15), "fps 15"),
            ("bitrate", json!(240), "bitrate 240"),
            ("ir_lights", json!(false), "ir_led 2"),
            ("status_light", json!(false), "status_light 2"),
            ("spotlight", json!(true), "spotlight true"),
            ("motion_tagging", json!(false), "motion_tagging 2"),
        ] {
            let control = change(V3, &fake, id, &value).unwrap();
            assert_eq!((control.id, &control.value), (id, &value));
            assert_eq!(fake.sent(), [sent]);
        }
        for (id, sent) in [("siren", "siren true"), ("siren_off", "siren false")] {
            assert!(change(V3, &fake, id, &Value::Null).unwrap().value.is_null());
            assert_eq!(fake.sent(), [sent]);
        }
    }

    #[test]
    fn shows_what_the_camera_says_not_what_was_asked() {
        let mut fake = Fake::new();
        fake.ignores = true;
        let control = change(V3, &fake, "status_light", &json!(false)).unwrap();
        assert_eq!(control.value, json!(true));
        *lock(&fake.video) = None;
        let control = change(V3, &fake, "fps", &json!(15)).unwrap();
        assert_eq!(control.value, Value::Null);
    }

    #[test]
    fn refuses_what_makes_no_sense() {
        let fake = Fake::new();
        for (id, value) in [
            ("night_vision", json!("sometimes")),
            ("night_vision", json!(1)),
            ("status_light", json!("on")),
            ("status_light", Value::Null),
            ("fps", json!(0)),
            ("fps", json!(300)),
            ("fps", json!(15.5)),
            ("bitrate", json!(-1)),
            ("ir_range", json!("far")),
            ("format_sd_card", json!(true)),
            ("", Value::Null),
        ] {
            assert!(change(V3, &fake, id, &value).is_err(), "{id} {value}");
        }
        assert!(change("WYZEDB3", &fake, "fps", &json!(15)).is_err());
        assert!(change("GW_GC1", &fake, "siren", &Value::Null).is_err());
        assert!(fake.sent().is_empty());
    }

    #[test]
    fn descriptors_follow_the_contract() {
        for id in ALL {
            let json = serde_json::to_value(describe(id)).unwrap();
            assert_eq!(json.as_object().unwrap().len(), 11);
            let kind = json["kind"].as_str().unwrap();
            assert_eq!(json["options"].is_array(), kind == "choice");
            assert_eq!(json["step"].is_i64(), kind == "range");
            let groups = ["Picture", "Light", "Detection", "Sound", "Device"];
            assert!(groups.contains(&json["group"].as_str().unwrap()));
        }
        for id in [Id::Siren, Id::Restart] {
            assert!(describe(id).confirm.is_some());
        }
        let fake = Fake::new();
        lock(&fake.video).as_mut().unwrap().bitrate = 400;
        let controls = read_controls(V3, &fake);
        let bitrate = controls.iter().find(|c| c.id == "bitrate").unwrap();
        assert_eq!(bitrate.max, Some(400));
    }

    #[test]
    fn turns_only_cameras_that_can() {
        let fake = Fake::new();
        for (action, sent) in [
            (json!({ "action": "left" }), "rotate 1 5"),
            (json!({ "action": "right", "speed": 9 }), "rotate 2 9"),
            (json!({ "action": "up", "speed": 0 }), "rotate 3 1"),
            (json!({ "action": "down", "speed": null, "on": null }), "rotate 4 5"),
            (json!({ "action": "stop", "speed": null }), "stop"),
            (json!({ "action": "home" }), "home"),
            (json!({ "action": "goto", "vertical": 20, "horizontal": 300 }), "goto 20 300"),
            (json!({ "action": "cruise", "on": true }), "cruise true"),
            (json!({ "action": "tracking", "on": false }), "tracking false"),
        ] {
            let parsed = serde_json::from_value(action.clone()).unwrap();
            assert_eq!(move_camera("HL_PAN3", &fake, parsed), Ok(None));
            assert_eq!(fake.sent(), [sent]);
            let parsed = serde_json::from_value(action).unwrap();
            assert!(move_camera(V3, &fake, parsed).is_err());
        }
        let position = move_camera("HL_PAN2", &fake, PtzAction::Position).unwrap().unwrap();
        assert_eq!((position.vertical, position.horizontal), (20, 300));
        let away = PtzAction::Goto { vertical: 181, horizontal: 0 };
        assert!(move_camera("HL_PAN2", &fake, away).is_err());
        for bad in [json!({ "action": "jump" }), json!({ "action": "cruise" })] {
            assert!(serde_json::from_value::<PtzAction>(bad).is_err());
        }
        assert!(fake.sent().is_empty());
    }

    /// Cameras named A (reachable), B (not), and OG (another protocol).
    struct Links;

    impl LinkSource for Links {
        fn facts(&self, mac: &str) -> Option<CameraFacts> {
            let model = if mac == "OG" { "GW_GC1" } else { V3 };
            ["A", "B", "OG"].contains(&mac).then(|| CameraFacts {
                mac: mac.to_string(),
                model: model.to_string(),
                firmware: "4.36.14".to_string(),
                ..Default::default()
            })
        }
        fn open(&self, mac: &str) -> LinkResult<Arc<dyn CameraLink>> {
            if mac == "A" {
                Ok(Arc::new(Fake::new()))
            } else {
                Err(LinkError::Failed("The camera did not answer".to_string()))
            }
        }
    }

    #[derive(Clone, Default)]
    struct Cloud(Arc<Mutex<Vec<String>>>);

    impl CloudActions for Cloud {
        fn run(&self, camera: &CameraFacts, action: CloudAction) -> Result<(), String> {
            lock(&self.0).push(format!("{} {}", camera.mac, action.name()));
            Ok(())
        }
    }

    fn app() -> (Controls, Cloud) {
        let cloud = Cloud::default();
        let controls = Controls {
            links: Box::new(Links),
            cloud: Box::new(cloud.clone()),
        };
        (controls, cloud)
    }

    #[test]
    fn a_camera_out_of_reach_can_still_be_switched_on() {
        let (app, _) = app();
        let found = all_controls(&app, "B", false).unwrap();
        assert_eq!(ids(&found.controls), ["privacy_mode", "restart"]);
        assert!(found.info.iter().any(|fact| fact.value == "The camera did not answer"));
        assert_eq!(all_controls(&app, "B", true).unwrap_err(), "The camera did not answer");
        assert_eq!(all_controls(&app, "?", false).unwrap_err(), "Camera not found");
        // One that has no controls anyway need not be reached.
        let og = all_controls(&app, "OG", false).unwrap();
        assert!(og.controls.is_empty());
        assert!(og.info.iter().any(|f| f.label == "Firmware" && f.value == "4.36.14"));
    }

    #[test]
    fn offline_mode_never_uses_the_cloud() {
        let (app, cloud) = app();
        let online = all_controls(&app, "A", false).unwrap().controls;
        let offline = all_controls(&app, "A", true).unwrap().controls;
        assert_eq!(online.len(), offline.len() + 2);
        assert!(ids(&offline).contains(&"night_vision"));
        for id in ["privacy_mode", "restart"] {
            assert!(!ids(&offline).contains(&id));
            assert!(set_control(&app, "A", id, &json!(true), true).is_err());
        }
        assert!(lock(&cloud.0).is_empty());
        assert!(set_control(&app, "A", "status_light", &json!(false), true).is_ok());

        let on = set_control(&app, "B", "privacy_mode", &json!(true), false).unwrap();
        assert_eq!(on.value, json!(true));
        set_control(&app, "B", "privacy_mode", &json!(false), false).unwrap();
        set_control(&app, "B", "restart", &Value::Null, false).unwrap();
        assert!(set_control(&app, "B", "privacy_mode", &Value::Null, false).is_err());
        assert_eq!(*lock(&cloud.0), ["B power_off", "B power_on", "B restart"]);
    }
}
