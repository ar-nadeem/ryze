//! Everything the Rust side offers, as types. One struct per command and per
//! event, so a call can't be misspelt or get the wrong arguments.
#![allow(dead_code)] // Some of these are for screens that are still to come.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize, de::DeserializeOwned};

/// A command: its fields are the arguments. Call it with [`crate::tauri::invoke`].
pub trait Command: Serialize {
    const NAME: &'static str;
    type Reply: DeserializeOwned + 'static;
}

/// An event. Listen with [`crate::tauri::listen`].
pub trait Event: 'static {
    const NAME: &'static str;
    type Payload: DeserializeOwned + 'static;
}

macro_rules! commands {
    ($($(#[$doc:meta])* $name:ident = $command:literal { $($field:ident: $ty:ty),* } -> $reply:ty;)*) => {$(
        $(#[$doc])*
        #[derive(Clone, Debug, Serialize)]
        pub struct $name { $(pub $field: $ty),* }
        impl Command for $name {
            const NAME: &'static str = $command;
            type Reply = $reply;
        }
    )*};
}

macro_rules! events {
    ($($(#[$doc:meta])* $name:ident = $event:literal -> $payload:ty;)*) => {$(
        $(#[$doc])*
        pub struct $name;
        impl Event for $name {
            const NAME: &'static str = $event;
            type Payload = $payload;
        }
    )*};
}

commands! {
    Init = "init" {} -> (Snapshot, Vec<Thumb>);
    /// `id` and `key` are from the developer console.
    SignIn = "sign_in" { email: String, password: String, id: String, key: String } -> ();
    /// The two-step code, if [`Snapshot::code_from`] says that one is needed.
    SubmitCode = "submit_code" { code: String } -> ();
    ResendCode = "resend_code" {} -> ();
    CancelCode = "cancel_code" {} -> ();
    /// Opens the page where the key is made, in the browser.
    OpenKeyPage = "open_key_page" {} -> ();
    SignOut = "sign_out" {} -> ();
    Refresh = "refresh" {} -> ();
    /// Full-resolution video for one camera, or none.
    SetFocus = "set_focus" { mac: Option<String> } -> ();
    LoadEvents = "load_events" { mac: String } -> Vec<CloudEvent>;
    /// Replies with the path of the new file.
    Screenshot = "screenshot" { mac: String } -> String;
    StartRecording = "start_recording" { mac: String } -> ();
    /// Replies with the path of the new file.
    StopRecording = "stop_recording" { mac: String } -> String;
    /// 10, 30 or 60 seconds. Replies with the path of the new file.
    SaveReplay = "save_replay" { mac: String, seconds: u32 } -> String;
    OpenFolder = "open_folder" { kind: Folder } -> ();

    GetSettings = "get_settings" {} -> Settings;
    /// Use `ctx.save_settings` instead, which also updates the page.
    SetSettings = "set_settings" { settings: Settings } -> Settings;
    GetUpdate = "update_status" {} -> UpdateStatus;
    /// Asks the releases for a newer version.
    CheckUpdate = "check_update" {} -> UpdateStatus;
    /// Installs the one that was found. The app restarts, so this only replies when it fails.
    InstallUpdate = "install_update" {} -> UpdateStatus;
    AppInfo = "app_info" {} -> Info;
    PickFolder = "pick_folder" {} -> Option<String>;
    GetStats = "stats" {} -> Stats;
    Diagnose = "diagnose" { mac: String } -> Vec<Check>;

    ListLibrary = "library" { kind: LibraryFilter } -> Vec<LibraryItem>;
    /// Moves the files to the trash.
    LibraryDelete = "library_delete" { ids: Vec<String> } -> ();
    LibraryReveal = "library_reveal" { id: String } -> ();
    /// From and to are in seconds. Replies with the path of the new file.
    ExportClip = "export_clip" { id: String, from: f64, to: f64 } -> String;

    ListNotifications = "notifications" {} -> Vec<Note>;
    ClearNotifications = "clear_notifications" {} -> ();
    /// `None` marks all of them.
    MarkNotificationsRead = "mark_notifications_read" { ids: Option<Vec<String>> } -> ();
    /// Holds notifications on the screen back, but not alarms. 0 ends it. Replies with
    /// the end.
    MuteNotifications = "mute_notifications" { minutes: u32 } -> Option<f64>;
    MutedUntil = "muted_until" {} -> Option<f64>;

    /// Live video with sound, for a player. See [`NextLive`].
    OpenLive = "open_live" { mac: String } -> u32;
    CloseLive = "close_live" { id: u32 } -> ();

    /// What is on the card between two times. Takes a few seconds. Fails when
    /// there is no card, or the camera is busy.
    SdRecordings = "sd_recordings" { mac: String, from: f64, to: f64 } -> SdIndex;
    /// Then `NextLive` and `CloseLive`. One playback per camera.
    OpenSd = "open_sd" { mac: String, start: f64 } -> u32;
    /// Replies with the number of the job, and `SdSaving` tells how it goes.
    SaveSd = "save_sd" { mac: String, start: f64, end: f64 } -> u32;
    CancelSd = "cancel_sd" { id: u32 } -> ();

    /// The small window that stays on top. `ratio` is width by height.
    OpenSmall = "open_small" { showing: Showing, ratio: f64 } -> ();
    SmallShowing = "small_showing" {} -> Option<Showing>;
    /// `back` goes on in the main window.
    CloseSmall = "close_small" { at: Option<f64>, back: bool } -> ();
    DragSmall = "drag_small" {} -> ();
    /// After a change of size; these are the ones from before.
    FitSmall = "fit_small" { width: f64, height: f64 } -> ();

    AudioDevices = "audio_devices" {} -> Devices;
    /// Rust records the microphone. One camera at a time.
    StartTalk = "start_talk" { mac: String } -> ();
    StopTalk = "stop_talk" {} -> ();

    /// Events of several cameras, newest first. No MAC addresses or kinds means
    /// all of them. Cloud only.
    SearchEvents = "search_events" { macs: Vec<String>, from: f64, to: f64, kinds: Vec<EventKind>, limit: u32 } -> Vec<FoundEvent>;

    CameraControls = "camera_controls" { mac: String } -> ControlSheet;
    SetCameraControl = "set_camera_control" { mac: String, id: String, value: ControlValue } -> Control;
}

/// These reply with raw bytes; call them with [`crate::tauri::invoke_bytes`].
#[derive(Clone, Debug, Serialize)]
pub struct EventPicture {
    pub mac: String,
    pub id: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct EventVideo {
    pub mac: String,
    pub id: String,
}

/// What arrived since the last call; empty when that is nothing for a second.
/// An error means: close and open again.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct NextLive {
    pub id: u32,
}

pub trait BytesCommand: Serialize {
    const NAME: &'static str;
}
impl BytesCommand for EventPicture {
    const NAME: &'static str = "event_picture";
}
impl BytesCommand for EventVideo {
    const NAME: &'static str = "event_video";
}
impl BytesCommand for NextLive {
    const NAME: &'static str = "next_live";
}

events! {
    StateChanged = "state" -> Snapshot;
    NoticeSent = "notice" -> Notice;
    UpdateChanged = "update" -> UpdateStatus;
    ThumbChanged = "thumb" -> Thumb;
    SettingsChanged = "settings" -> Settings;
    /// The library changed; ask for the list again.
    LibraryChanged = "library" -> serde::de::IgnoredAny;
    NotificationSent = "notification" -> Note;
    /// Muted or not any more, here or from the tray.
    MuteChanged = "muted" -> Mute;
    /// Progress of saving a part of an SD card.
    SdSaving = "sd_save" -> SdSave;
    /// About ten times a second while talking, and once when it ended.
    Talking = "talk" -> Talk;
    /// The small window gets another video.
    SmallChanged = "small" -> Showing;
    SmallClosed = "small_closed" -> SmallEnd;
}

/// What the small window plays.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Showing {
    /// As the player had it that lent it.
    pub source: crate::player::Source,
    pub title: String,
    /// Where to go on. Files: seconds. SD: Unix milliseconds.
    pub at: Option<f64>,
    pub muted: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SmallEnd {
    pub showing: Option<Showing>,
    pub at: Option<f64>,
    pub back: bool,
}

/// Web views reach the app's own protocols in two ways. On Linux, video needs
/// a third, which the app puts on the page.
fn media() -> String {
    let given = js_sys::Reflect::get(&leptos::prelude::window(), &"__RYZE_MEDIA__".into());
    let usual = if crate::dom::on_windows() { "http://media.localhost" } else { "media://localhost" };
    given.ok().and_then(|base| base.as_string()).unwrap_or_else(|| usual.to_string())
}

/// Where a file in the library, or its thumbnail, can be loaded from.
pub fn file_url(id: &str) -> String {
    format!("{}/file/{id}", media())
}
pub fn thumb_url(id: &str) -> String {
    format!("{}/thumb/{id}", media())
}

// ---- State ----

/// The full state. Times are `f64`, as JavaScript sends them.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Snapshot {
    /// Counts up. 0 means nothing has arrived yet.
    pub rev: u64,
    pub signed_in: bool,
    pub email: String,
    pub exchanging: bool,
    /// Where the two-step code comes from: app, sms or email.
    #[serde(default)]
    pub code_from: Option<String>,
    pub auth_error: Option<String>,
    pub cameras: Vec<Camera>,
    pub loaded: bool,
    pub fetching: bool,
    pub fetch_error: Option<String>,
    pub recordings: Vec<Recording>,
    #[serde(default)]
    pub offline: bool,
    /// Camera details are saved on this PC, so offline works without signing in.
    #[serde(default)]
    pub offline_ready: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Camera {
    pub mac: String,
    pub name: String,
    pub model: String,
    pub firmware: String,
    pub ip: String,
    pub online: bool,
    pub streamable: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Recording {
    pub mac: String,
    pub elapsed_ms: f64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Thumb {
    pub mac: String,
    pub url: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Notice {
    pub kind: ToastKind,
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToastKind {
    Error,
    #[serde(other)]
    Ok,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct CloudEvent {
    pub id: String,
    pub ts: f64,
    pub kind: EventKind,
    pub labels: Vec<String>,
    pub has_picture: bool,
    pub has_video: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EventKind {
    Motion,
    Person,
    Sound,
    Alarm,
    Doorbell,
    Pet,
    Vehicle,
    Package,
    #[serde(other)]
    Other,
}

impl EventKind {
    pub fn icon(self) -> &'static str {
        match self {
            Self::Motion => "person-simple-walk",
            Self::Person => "user",
            Self::Sound => "speaker-high",
            Self::Alarm => "fire",
            Self::Doorbell => "bell-ringing",
            Self::Pet => "dog",
            Self::Vehicle => "car",
            Self::Package => "package",
            Self::Other => "bell",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Folder {
    Screenshots,
    Videos,
}

// ---- Settings ----

/// A choice that is written in lower case, with its default first. An unknown
/// value becomes the default, so the other settings are still read.
macro_rules! choices {
    ($($name:ident { $first:ident = $first_name:literal $(, $rest:ident = $rest_name:literal)* })*) => {$(
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "lowercase")]
        pub enum $name { $($rest,)* #[default] #[serde(other)] $first }
        impl $name {
            pub const ALL: &'static [Self] = &[Self::$first, $(Self::$rest),*];
            /// As in the settings file, and in `data-` attributes.
            pub const fn name(self) -> &'static str {
                match self { Self::$first => $first_name, $(Self::$rest => $rest_name),* }
            }
        }
    )*};
}

choices! {
    Theme { Ryze = "ryze", Dark = "dark", Rust = "rust", Black = "black", Graphite = "graphite", Forest = "forest", Ocean = "ocean", Plum = "plum", Light = "light", Paper = "paper", Frost = "frost", System = "system" }
    Accent { Ryze = "ryze", Lamp = "lamp", Iris = "iris", Mint = "mint", Coral = "coral", Sky = "sky", Rose = "rose", Rust = "rust", Gold = "gold", Lime = "lime", Violet = "violet", Silver = "silver" }
    Quality { Highest = "highest", Balanced = "balanced", Low = "low" }
}

macro_rules! settings {
    ($($name:ident { $($(#[$doc:meta])* $field:ident: $ty:ty = $default:expr),* $(,)? })*) => {$(
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(default)]
        pub struct $name { $($(#[$doc])* pub $field: $ty),* }
        impl Default for $name {
            fn default() -> Self { Self { $($field: $default),* } }
        }
    )*};
}

settings! {
    Settings {
        appearance: Appearance = Default::default(),
        video: VideoSettings = Default::default(),
        audio: AudioSettings = Default::default(),
        recording: RecordingSettings = Default::default(),
        storage: StorageSettings = Default::default(),
        notifications: NotificationSettings = Default::default(),
        network: NetworkSettings = Default::default(),
        performance: PerformanceSettings = Default::default(),
        startup: StartupSettings = Default::default(),
        rooms: BTreeMap<String, String> = Default::default(),
    }
    Appearance { theme: Theme = Theme::Ryze, accent: Accent = Accent::Ryze, reduce_motion: bool = false }
    VideoSettings {
        quality: Quality = Quality::Highest,
        quality_by_camera: BTreeMap<String, Quality> = Default::default(),
        overlay_name: bool = true,
        overlay_time: bool = false,
        show_stats: bool = false,
    }
    AudioSettings {
        volume: u32 = 80,
        muted: bool = true,
        speaker_id: String = String::new(),
        mic_id: String = String::new(),
        by_camera: BTreeMap<String, CameraAudio> = Default::default(),
    }
    CameraAudio { volume: u32 = 80, muted: bool = true }
    RecordingSettings { folder: String = String::new(), replay: bool = true, max_minutes: u32 = 0 }
    StorageSettings { limit_gb: u32 = 0, keep_days: u32 = 0 }
    NotificationSettings {
        enabled: bool = true,
        sound: bool = true,
        dnd: DoNotDisturb = Default::default(),
        offline: bool = true,
        online: bool = false,
        motion: bool = true,
        person: bool = true,
        sound_event: bool = false,
        /// Smoke, CO, breaking glass and gunshots.
        alarm: bool = true,
        recording_failed: bool = true,
        connection_failed: bool = true,
        muted_cameras: Vec<String> = Vec::new(),
    }
    DoNotDisturb { on: bool = false, from: String = "22:00".into(), to: String = "07:00".into() }
    NetworkSettings { stall_seconds: u32 = 10, max_backoff_seconds: u32 = 60, offline: bool = false }
    PerformanceSettings { grid_fps: u32 = 10, pause_when_hidden: bool = true }
    StartupSettings {
        launch_at_login: bool = false,
        start_minimized: bool = false,
        close_to_tray: bool = false,
        minimize_to_tray: bool = false,
        restore_view: bool = true,
        look_for_updates: bool = true,
        /// The question after the first sign-in was answered. Not on the page.
        welcomed: bool = false,
    }
}

// ---- App and health ----

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateStep {
    #[default]
    Idle,
    Checking,
    Newest,
    Available,
    Downloading,
    Installing,
    Failed,
}

impl UpdateStep {
    pub fn is_installing(self) -> bool {
        matches!(self, Self::Downloading | Self::Installing)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct UpdateStatus {
    pub step: UpdateStep,
    pub version: String,
    pub notes: String,
    /// Of the download, when its size is known.
    pub percent: Option<u32>,
    pub problem: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Info {
    pub version: String,
    pub webview: String,
    pub data_folder: String,
    pub recordings_folder: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Stats {
    pub cpu_percent: f64,
    pub memory_mb: f64,
    /// `None` when the system doesn’t say.
    pub disk_free_gb: Option<f64>,
    pub library_bytes: f64,
    pub streams: Vec<StreamHealth>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct StreamHealth {
    pub mac: String,
    pub state: StreamState,
    pub fps: f64,
    pub kbps: f64,
    pub width: u32,
    pub height: u32,
    pub frame_age_ms: Option<f64>,
    pub reconnects: u32,
    pub retry_in_ms: Option<f64>,
    pub uptime_ms: Option<f64>,
    pub last_error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamState {
    Live,
    Connecting,
    Retrying,
    Offline,
    Unsupported,
    #[serde(other)]
    Other,
}

/// One line of a camera's diagnosis. `ok` is `None` when it doesn't apply.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Check {
    pub label: String,
    pub ok: Option<bool>,
    pub detail: String,
}

// ---- Library ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LibraryFilter {
    All,
    Video,
    Screenshot,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct LibraryItem {
    pub id: String,
    pub kind: FileKind,
    pub mac: String,
    pub camera: String,
    pub ts: f64,
    pub seconds: Option<f64>,
    pub bytes: f64,
    pub name: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub source: FileSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    Video,
    Screenshot,
    #[serde(other)]
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileSource {
    Recording,
    Replay,
    Screenshot,
    Sd,
    Event,
    /// Cut out of another file.
    Clip,
    #[serde(other)]
    Other,
}

// ---- SD card ----

/// Times are Unix milliseconds.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct SdIndex {
    pub earliest: Option<f64>,
    pub latest: Option<f64>,
    /// Oldest first.
    pub clips: Vec<SdClip>,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct SdClip {
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SdSave {
    pub id: u32,
    pub mac: String,
    pub start: f64,
    pub end: f64,
    pub done_ms: f64,
    pub total_ms: f64,
    /// About how long the rest takes, once that is known.
    pub left_ms: Option<f64>,
    pub state: SdSaveState,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SdSaveState {
    Running,
    Done,
    Failed,
    Cancelled,
}

// ---- Talking ----

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Devices {
    pub microphones: Vec<Device>,
    /// For show only. The page picks its own output.
    pub speakers: Vec<Device>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Talk {
    pub mac: String,
    /// 0 to 1. `None` when talking ended.
    pub level: Option<f64>,
    #[serde(default)]
    pub error: Option<String>,
}

// ---- Events of all cameras ----

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct FoundEvent {
    pub mac: String,
    pub camera: String,
    pub event: CloudEvent,
}

// ---- Notifications ----

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Note {
    pub id: String,
    pub ts: f64,
    pub kind: NoteKind,
    pub mac: String,
    pub camera: String,
    pub title: String,
    pub body: String,
    pub read: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteKind {
    Offline,
    Online,
    Motion,
    Person,
    Sound,
    Alarm,
    RecordingFailed,
    ConnectionFailed,
    /// From a newer backend.
    #[serde(other)]
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Mute {
    pub until: Option<f64>,
}

// ---- Camera controls ----

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ControlSheet {
    pub info: Vec<Fact>,
    pub controls: Vec<Control>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Fact {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Control {
    pub id: String,
    pub group: String,
    pub label: String,
    pub kind: ControlKind,
    pub value: Option<ControlValue>,
    pub options: Option<Vec<ControlOption>>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    /// Ask this before doing it.
    pub confirm: Option<String>,
    pub help: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ControlKind {
    Toggle,
    Choice,
    Range,
    Action,
    /// From a newer backend. Leave it out, and keep the rest of the list.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ControlOption {
    pub value: ControlValue,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ControlValue {
    Bool(bool),
    Number(f64),
    Text(String),
}
