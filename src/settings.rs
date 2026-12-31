//! The user's preferences: what they are, their defaults, and the file they
//! live in.

use crate::live::lock;
use crate::{platform, startup};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Ryze,
    Dark,
    Rust,
    Black,
    Graphite,
    Forest,
    Ocean,
    Plum,
    Light,
    Paper,
    Frost,
    System,
}

impl Theme {
    /// Whether it is a light one. None when Windows decides.
    pub fn light(self) -> Option<bool> {
        match self {
            Self::System => None,
            Self::Light | Self::Paper | Self::Frost => Some(true),
            _ => Some(false),
        }
    }

    /// The background, `--night` in app.css, as red, green, blue.
    #[cfg_attr(not(windows), allow(dead_code))] // Only its title bar can be painted.
    pub fn background(self, light: bool) -> u32 {
        match self {
            Self::Ryze => 0x07_0518,
            Self::Rust => 0x17_100D,
            Self::Black => 0,
            Self::Graphite => 0x14_1516,
            Self::Forest => 0x0D_1512,
            Self::Ocean => 0x08_1620,
            Self::Plum => 0x17_1020,
            Self::Paper => 0xF6_F1E7,
            Self::Frost => 0xEC_F4F6,
            Self::Light => 0xF0_F2F9,
            Self::System if light => 0xF0_F2F9,
            Self::Dark | Self::System => 0x10_131F,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Accent {
    #[default]
    Ryze,
    Lamp,
    Iris,
    Mint,
    Coral,
    Sky,
    Rose,
    Rust,
    Gold,
    Lime,
    Violet,
    Silver,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    #[default]
    Highest,
    Balanced,
    Low,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: Theme,
    pub accent: Accent,
    pub reduce_motion: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Video {
    pub quality: Quality,
    pub quality_by_camera: BTreeMap<String, Quality>,
    pub overlay_name: bool,
    pub overlay_time: bool,
    pub show_stats: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraAudio {
    #[serde(deserialize_with = "whole")]
    pub volume: u32,
    pub muted: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Audio {
    #[serde(deserialize_with = "whole")]
    pub volume: u32,
    pub muted: bool,
    pub speaker_id: String,
    pub mic_id: String,
    pub by_camera: BTreeMap<String, CameraAudio>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordingSettings {
    /// Empty means the default folder.
    pub folder: String,
    pub replay: bool,
    /// Zero means no limit.
    #[serde(deserialize_with = "whole")]
    pub max_minutes: u32,
}

/// Zero switches either rule off.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Storage {
    #[serde(deserialize_with = "whole")]
    pub limit_gb: u32,
    #[serde(deserialize_with = "whole")]
    pub keep_days: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dnd {
    pub on: bool,
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifications {
    pub enabled: bool,
    pub sound: bool,
    pub dnd: Dnd,
    pub offline: bool,
    pub online: bool,
    pub motion: bool,
    pub person: bool,
    pub sound_event: bool,
    /// Smoke, CO, breaking glass and gunshots.
    pub alarm: bool,
    pub recording_failed: bool,
    pub connection_failed: bool,
    pub muted_cameras: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Network {
    /// Use the local network only and never contact the internet.
    pub offline: bool,
    #[serde(deserialize_with = "whole")]
    pub stall_seconds: u32,
    #[serde(deserialize_with = "whole")]
    pub max_backoff_seconds: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Performance {
    #[serde(deserialize_with = "whole")]
    pub grid_fps: u32,
    pub pause_when_hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Startup {
    pub launch_at_login: bool,
    pub start_minimized: bool,
    pub close_to_tray: bool,
    pub minimize_to_tray: bool,
    pub restore_view: bool,
    pub look_for_updates: bool,
    /// The question after the first sign-in was answered.
    pub welcomed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub appearance: Appearance,
    pub video: Video,
    pub audio: Audio,
    pub recording: RecordingSettings,
    pub storage: Storage,
    pub notifications: Notifications,
    pub network: Network,
    pub performance: Performance,
    pub startup: Startup,
    pub rooms: BTreeMap<String, String>,
}

impl Default for Video {
    fn default() -> Self {
        Self {
            quality: Quality::Highest,
            quality_by_camera: BTreeMap::new(),
            overlay_name: true,
            overlay_time: false,
            show_stats: false,
        }
    }
}

impl Default for CameraAudio {
    fn default() -> Self {
        Self {
            volume: 80,
            muted: true,
        }
    }
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            volume: 80,
            muted: true,
            speaker_id: String::new(),
            mic_id: String::new(),
            by_camera: BTreeMap::new(),
        }
    }
}

impl Default for RecordingSettings {
    fn default() -> Self {
        Self {
            folder: String::new(),
            replay: true,
            max_minutes: 0,
        }
    }
}

impl Default for Dnd {
    fn default() -> Self {
        Self {
            on: false,
            from: "22:00".to_string(),
            to: "07:00".to_string(),
        }
    }
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            enabled: true,
            sound: true,
            dnd: Dnd::default(),
            offline: true,
            online: false,
            motion: true,
            person: true,
            sound_event: false,
            alarm: true,
            recording_failed: true,
            connection_failed: true,
            muted_cameras: Vec::new(),
        }
    }
}

impl Default for Network {
    fn default() -> Self {
        Self {
            offline: false,
            stall_seconds: 10,
            max_backoff_seconds: 60,
        }
    }
}

impl Default for Performance {
    fn default() -> Self {
        Self {
            grid_fps: 10,
            pause_when_hidden: true,
        }
    }
}

impl Default for Startup {
    fn default() -> Self {
        Self {
            launch_at_login: false,
            start_minimized: false,
            close_to_tray: false,
            minimize_to_tray: false,
            restore_view: true,
            look_for_updates: true,
            welcomed: false,
        }
    }
}

/// Sliders may send 79.6 or -1; round and saturate rather than refuse.
fn whole<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    f64::deserialize(deserializer).map(|n| n.round() as u32)
}

impl Settings {
    /// Brings every value into the range the rest of the app relies on.
    fn sanitized(mut self) -> Self {
        self.audio.volume = self.audio.volume.min(100);
        for audio in self.audio.by_camera.values_mut() {
            audio.volume = audio.volume.min(100);
        }
        let recording = &mut self.recording;
        recording.folder = recording.folder.trim().to_string();
        // A relative folder would depend on where the app was started from.
        if !Path::new(&recording.folder).is_absolute() {
            recording.folder.clear();
        }
        recording.max_minutes = recording.max_minutes.min(24 * 60);
        self.storage.limit_gb = self.storage.limit_gb.min(100_000);
        self.storage.keep_days = self.storage.keep_days.min(3650);
        let dnd = &mut self.notifications.dnd;
        let fallback = Dnd::default();
        dnd.from = tidy_time(&dnd.from).unwrap_or(fallback.from);
        dnd.to = tidy_time(&dnd.to).unwrap_or(fallback.to);
        let muted = &mut self.notifications.muted_cameras;
        muted.retain(|mac| !mac.is_empty());
        muted.sort();
        muted.dedup();
        let network = &mut self.network;
        network.stall_seconds = network.stall_seconds.clamp(5, 60);
        network.max_backoff_seconds = network.max_backoff_seconds.clamp(5, 600);
        self.performance.grid_fps = self.performance.grid_fps.clamp(5, 15);
        self.rooms = std::mem::take(&mut self.rooms)
            .into_iter()
            .map(|(mac, room)| (mac, room.trim().chars().take(60).collect::<String>()))
            .filter(|(mac, room)| !mac.is_empty() && !room.is_empty())
            .collect();
        self
    }
}

pub fn parse_time(text: &str) -> Option<chrono::NaiveTime> {
    chrono::NaiveTime::parse_from_str(text.trim(), "%H:%M").ok()
}

fn tidy_time(text: &str) -> Option<String> {
    parse_time(text).map(|time| time.format("%H:%M").to_string())
}

/// Reads settings field by field, so one bad value costs only itself.
fn from_json(value: &Value) -> Settings {
    let mut settings = Settings::default();
    for (section, fields) in value.as_object().into_iter().flatten() {
        for (name, field) in fields.as_object().into_iter().flatten() {
            let Ok(mut candidate) = serde_json::to_value(&settings) else {
                continue;
            };
            candidate[section.as_str()][name.as_str()] = field.clone();
            if let Ok(accepted) = serde_json::from_value(candidate) {
                settings = accepted;
            }
        }
    }
    settings.sanitized()
}

// ---- The file --------------------------------------------------------------

pub use crate::platform::data_folder;

/// Writes beside the target and renames, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    let temporary = path.with_file_name(name);
    let written = std::fs::File::create(&temporary)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&temporary, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written.map_err(|e| e.to_string())
}

struct Store {
    path: PathBuf,
    current: Mutex<Settings>,
}

impl Store {
    fn open(path: PathBuf) -> Self {
        let settings = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(value) if value.is_object() => from_json(&value),
                // Keep the damaged file for a look; the next save replaces it.
                _ => {
                    let _ = std::fs::copy(&path, path.with_extension("damaged.json"));
                    Settings::default()
                }
            },
            Err(err) => {
                if err.kind() != ErrorKind::NotFound {
                    eprintln!("failed to read settings: {err}");
                }
                Settings::default()
            }
        };
        Self {
            path,
            current: Mutex::new(settings),
        }
    }

    fn current(&self) -> Settings {
        lock(&self.current).clone()
    }

    /// Edits the settings, runs `apply` with the old and new ones, then saves.
    /// If either fails nothing changes. The lock is held throughout, so two
    /// changes at once cannot undo each other.
    fn update(
        &self,
        edit: impl FnOnce(&mut Settings),
        apply: impl FnOnce(&Settings, &Settings) -> Result<(), String>,
    ) -> Result<Settings, String> {
        let mut current = lock(&self.current);
        let mut settings = current.clone();
        edit(&mut settings);
        let settings = settings.sanitized();
        let text = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
        apply(&current, &settings)?;
        if let Err(err) = write_atomic(&self.path, &text) {
            return Err(format!("Could not save your settings: {err}"));
        }
        *current = settings.clone();
        Ok(settings)
    }
}

/// Global rather than Tauri state, because the video pipeline has no app handle.
fn store() -> &'static Store {
    static STORE: OnceLock<Store> = OnceLock::new();
    STORE.get_or_init(|| Store::open(data_folder().join("settings.json")))
}

/// A copy of the settings as they are now. Cheap enough to call when needed.
pub fn current() -> Settings {
    store().current()
}

// ---- Folders ---------------------------------------------------------------

/// The folder that holds `videos` and `screenshots`. It may not exist yet.
pub fn recordings_folder() -> Result<PathBuf, String> {
    let chosen = current().recording.folder;
    if !chosen.is_empty() {
        return Ok(PathBuf::from(chosen));
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let videos = dirs::video_dir().or_else(|| dirs::home_dir().map(|home| home.join("Videos")));
    default_recordings(&exe, videos).ok_or_else(|| "The recordings folder is unavailable".to_string())
}

/// A "recordings" folder near the app if there is one, as during development,
/// and otherwise a folder of its own under the user's videos.
fn default_recordings(exe: &Path, videos: Option<PathBuf>) -> Option<PathBuf> {
    let near = exe.ancestors().skip(1).take(4).map(|dir| dir.join("recordings"));
    near.into_iter().find(|dir| dir.is_dir()).or_else(|| {
        let videos = videos?;
        // Recordings from before the app was renamed stay in the library.
        let before = videos.join("Wyze Viewer");
        Some(if before.is_dir() { before } else { videos.join("Ryze") })
    })
}

// ---- Commands --------------------------------------------------------------

#[derive(Serialize)]
pub struct AppInfo {
    version: String,
    webview: String,
    data_folder: String,
    recordings_folder: String,
}

#[tauri::command(async)]
pub fn get_settings() -> Settings {
    current()
}

#[tauri::command(async)]
pub fn set_settings(app: AppHandle, settings: Settings) -> Result<Settings, String> {
    change(&app, |current| *current = settings)
}

/// The one way settings change, whether from the interface or the tray.
pub fn change(app: &AppHandle, edit: impl FnOnce(&mut Settings)) -> Result<Settings, String> {
    let result = store().update(edit, |old, new| startup::apply(&old.startup, &new.startup));
    // Also after a failure, because a clicked menu item has already flipped.
    startup::sync_tray(app);
    let mut saved = result?;
    // Outside the store's lock, because the video pipeline reads settings.
    let switched = crate::go_offline(app, saved.network.offline);
    if switched.is_err() {
        let actual = crate::offline::is_on();
        saved = store().update(|s| s.network.offline = actual, |_, _| Ok(()))?;
        startup::sync_tray(app);
    }
    // the folder may have changed
    if let Ok(root) = recordings_folder() {
        app.state::<crate::library::Library>().set_root(root);
    }
    crate::apply_settings(app);
    let _ = app.emit("settings", &saved);
    switched.map(|()| saved)
}

#[tauri::command(async)]
pub fn app_info(app: AppHandle) -> AppInfo {
    AppInfo {
        version: app.package_info().version.to_string(),
        webview: tauri::webview_version().unwrap_or_default(),
        data_folder: data_folder().display().to_string(),
        recordings_folder: recordings_folder()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
    }
}

#[tauri::command]
pub async fn pick_folder(window: WebviewWindow) -> Result<Option<String>, String> {
    let start = recordings_folder().ok();
    tauri::async_runtime::spawn_blocking(move || platform::pick_folder(&window, start.as_deref()))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_file(name: &str) -> PathBuf {
        let unique = uuid::Uuid::new_v4();
        let dir = std::env::temp_dir().join(format!("ryze-test-{unique}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    fn remove(path: &Path) {
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn empty_object_gives_the_documented_defaults() {
        let settings: Settings = serde_json::from_value(json!({})).unwrap();
        assert_eq!(settings, Settings::default());
        let expected = json!({
            "appearance": { "theme": "ryze", "accent": "ryze", "reduce_motion": false },
            "video": { "quality": "highest", "quality_by_camera": {}, "overlay_name": true,
                "overlay_time": false, "show_stats": false },
            "audio": { "volume": 80, "muted": true, "speaker_id": "", "mic_id": "", "by_camera": {} },
            "recording": { "folder": "", "replay": true, "max_minutes": 0 },
            "storage": { "limit_gb": 0, "keep_days": 0 },
            "notifications": { "enabled": true, "sound": true,
                "dnd": { "on": false, "from": "22:00", "to": "07:00" },
                "offline": true, "online": false, "motion": true, "person": true,
                "sound_event": false, "alarm": true, "recording_failed": true, "connection_failed": true,
                "muted_cameras": [] },
            "network": { "offline": false, "stall_seconds": 10, "max_backoff_seconds": 60 },
            "performance": { "grid_fps": 10, "pause_when_hidden": true },
            "startup": { "launch_at_login": false, "start_minimized": false,
                "close_to_tray": false, "minimize_to_tray": false, "restore_view": true,
                "look_for_updates": true, "welcomed": false },
            "rooms": {}
        });
        assert_eq!(serde_json::to_value(settings).unwrap(), expected);
        // Defaults must already be valid.
        assert_eq!(Settings::default().sanitized(), Settings::default());
    }

    #[test]
    fn values_are_brought_into_range() {
        let settings = from_json(&json!({
            "audio": { "volume": 79.6, "by_camera": { "A": { "volume": 900 } } },
            "recording": { "folder": "videos\\mine" },
            "network": { "offline": true, "stall_seconds": 0, "max_backoff_seconds": 99999 },
            "performance": { "grid_fps": -4 },
            "notifications": { "dnd": { "on": true, "from": "25:00", "to": "6:05" },
                "muted_cameras": ["B", "A", "B", ""] },
            "rooms": { "A": "  Garage ", "B": "  " }
        }));
        assert_eq!(settings.audio.volume, 80);
        assert_eq!(settings.audio.by_camera["A"].volume, 100);
        assert!(settings.audio.by_camera["A"].muted);
        assert_eq!(settings.recording.folder, "");
        assert!(settings.network.offline);
        assert_eq!(settings.network.stall_seconds, 5);
        assert_eq!(settings.network.max_backoff_seconds, 600);
        assert_eq!(settings.performance.grid_fps, 5);
        assert_eq!(settings.notifications.dnd.from, "22:00");
        assert_eq!(settings.notifications.dnd.to, "06:05");
        assert_eq!(settings.notifications.muted_cameras, ["A", "B"]);
        assert_eq!(settings.rooms, BTreeMap::from([("A".into(), "Garage".into())]));
    }

    #[test]
    fn a_bad_or_unknown_field_costs_only_itself() {
        let settings = from_json(&json!({
            "appearance": { "theme": "neon", "accent": "sky" },
            "audio": "loud",
            "storage": { "limit_gb": "lots", "keep_days": 14 },
            "future": { "thing": 1 }
        }));
        assert_eq!(settings.appearance.theme, Theme::Ryze);
        assert_eq!(settings.appearance.accent, Accent::Sky);
        assert_eq!(settings.audio, Audio::default());
        assert_eq!(settings.storage.limit_gb, 0);
        assert_eq!(settings.storage.keep_days, 14);
    }

    #[test]
    fn corrupt_and_missing_files_fall_back_to_defaults() {
        let path = temp_file("settings.json");
        assert_eq!(Store::open(path.clone()).current(), Settings::default());
        for text in ["{\"audio\": {\"vol", "[]", ""] {
            std::fs::write(&path, text).unwrap();
            assert_eq!(Store::open(path.clone()).current(), Settings::default());
            let copy = std::fs::read_to_string(path.with_extension("damaged.json")).unwrap();
            assert_eq!(copy, text);
        }
        remove(&path);
    }

    #[test]
    fn saved_settings_survive_a_restart() {
        let path = temp_file("settings.json");
        let store = Store::open(path.clone());
        let mut settings = Settings::default();
        settings.recording.folder = r"D:\Cameras".to_string();
        settings.audio.volume = 500;
        let saved = store.update(|s| *s = settings, |_, _| Ok(())).unwrap();
        assert_eq!(saved.audio.volume, 100);
        assert_eq!(Store::open(path.clone()).current(), saved);
        // A second save replaces the file and leaves nothing beside it.
        store.update(|s| *s = Settings::default(), |_, _| Ok(())).unwrap();
        assert_eq!(Store::open(path.clone()).current(), Settings::default());
        assert_eq!(path.parent().unwrap().read_dir().unwrap().count(), 1);
        remove(&path);
    }

    #[test]
    fn an_edit_leaves_the_other_settings_alone() {
        let path = temp_file("settings.json");
        let store = Store::open(path.clone());
        store.update(|s| s.audio.volume = 30, |_, _| Ok(())).unwrap();
        store.update(|s| s.network.offline = true, |_, _| Ok(())).unwrap();
        let reopened = Store::open(path.clone()).current();
        assert!(reopened.network.offline);
        assert_eq!(reopened.audio.volume, 30);
        remove(&path);
    }

    #[test]
    fn a_failed_change_keeps_the_old_settings() {
        let path = temp_file("settings.json");
        let store = Store::open(path.clone());
        let mut settings = Settings::default();
        settings.startup.launch_at_login = true;
        let result = store.update(|s| *s = settings, |_, _| Err("no".to_string()));
        assert!(result.is_err());
        assert_eq!(store.current(), Settings::default());
        assert!(!path.exists());
        remove(&path);
    }

    #[test]
    fn default_recordings_folder() {
        let root = std::env::temp_dir().join(format!("wyze-folders-{}", std::process::id()));
        let exe = root.join("a/b/app.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        let videos = Some(PathBuf::from("V"));
        assert_eq!(default_recordings(&exe, videos.clone()), Some(Path::new("V").join("Ryze")));
        std::fs::create_dir(root.join("recordings")).unwrap();
        assert_eq!(default_recordings(&exe, videos), Some(root.join("recordings")));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The window frame and the page must not drift apart.
    #[test]
    fn window_colours_are_those_of_the_page() {
        let css = include_str!("../ui/static/app.css");
        for name in ["ryze", "rust", "black", "graphite", "forest", "ocean", "plum", "paper", "frost"] {
            let theme: Theme = serde_json::from_value(name.into()).unwrap();
            let rule = css.split(&format!(":root[data-theme={name}],")).nth(1).unwrap();
            let colour = rule.split("--night: #").nth(1).unwrap().get(..6).unwrap();
            assert_eq!(format!("{:06x}", theme.background(false)), colour, "{name}");
        }
        assert!(css.contains("--night: #10131f") && css.contains("--night: #f0f2f9"));
    }
}
