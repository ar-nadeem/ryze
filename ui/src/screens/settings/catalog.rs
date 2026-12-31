//! Every section and setting with its words, in one place, so the search finds
//! exactly what the page shows.

use crate::api::Settings;

macro_rules! sections {
    ($($name:ident $key:literal $title:literal $icon:literal $note:literal;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Section { $($name),* }
        impl Section {
            pub const ALL: &'static [Self] = &[$(Self::$name),*];
            /// For `ctx.go("settings", Some("audio"))`, tests and styles.
            pub const fn key(self) -> &'static str { match self { $(Self::$name => $key),* } }
            pub const fn title(self) -> &'static str { match self { $(Self::$name => $title),* } }
            pub const fn icon(self) -> &'static str { match self { $(Self::$name => $icon),* } }
            pub const fn note(self) -> &'static str { match self { $(Self::$name => $note),* } }
        }
    };
}

sections! {
    General "general" "General" "sliders-horizontal" "How the app starts, and what its window buttons do.";
    Appearance "appearance" "Appearance" "paint-brush" "";
    Cameras "cameras" "Cameras" "video-camera" "";
    Video "video" "Video" "monitor" "";
    Audio "audio" "Audio" "speaker-high" "";
    Notifications "notifications" "Notifications" "bell" "What shows up on your screen. The history in the sidebar keeps everything, whatever you choose here.";
    Recording "recording" "Recording" "record" "";
    Storage "storage" "Storage" "hard-drives" "";
    Network "network" "Network" "wifi-high" "";
    Performance "performance" "Performance" "cpu" "";
    Shortcuts "shortcuts" "Keyboard shortcuts" "keyboard" "";
    About "about" "About" "info" "";
}

macro_rules! items {
    ($($name:ident $section:ident $title:literal $note:literal $words:literal;)*) => {
        /// One setting. The words are extra ones that find it.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Item { $($name),* }
        impl Item {
            pub const ALL: &'static [Self] = &[$(Self::$name),*];
            pub const fn section(self) -> Section { match self { $(Self::$name => Section::$section),* } }
            pub const fn title(self) -> &'static str { match self { $(Self::$name => $title),* } }
            pub const fn note(self) -> &'static str { match self { $(Self::$name => $note),* } }
            const fn words(self) -> &'static str { match self { $(Self::$name => $words),* } }
        }
    };
}

items! {
    LaunchAtLogin General "Start at sign-in" "Opens the app when you sign in to this computer." "windows startup boot login launch autostart automatically";
    StartMinimized General "Start minimized" "Opens without showing the window." "startup hidden background launch";
    RestoreView General "Restore the last view" "Opens with the cameras and layout you had last time." "remember reopen startup layout";
    AutoUpdate General "Look for updates" "Tells you when there is a new version. Nothing is installed until you say so." "upgrade new release automatic version";
    CloseToTray General "Close to the notification area" "The close button hides the window and the app keeps running next to the clock." "tray exit quit background x";
    MinimizeToTray General "Minimize to the notification area" "The minimize button hides the window from the taskbar too." "tray background taskbar";

    Theme Appearance "Theme" "" "ryze dark dusk rust black oled graphite forest ocean plum light daylight paper frost system mode night day colours colors";
    Accent Appearance "Accent colour" "Marks what is selected or switched on." "color highlight tint ryze lamp iris mint coral sky rose rust gold lime violet silver";
    LessMotion Appearance "Less motion" "Screens change without gliding and bouncing. Always on when the system asks for it." "reduce animations effects transitions accessibility";

    CameraList Cameras "Rooms and quality" "Name the room each camera is in, and choose its quality if it should differ from the rest." "group location resolution override per camera name";

    Quality Video "Quality" "" "resolution hd sd bandwidth picture sharp";
    OverlayName Video "Camera name on the picture" "" "overlay label title";
    OverlayTime Video "Time on the picture" "" "overlay clock timestamp date";
    ShowStats Video "Stream details on the picture" "Frame rate, data rate and size, to see how a stream is doing." "overlay stats statistics fps bitrate debug";

    Volume Audio "Volume" "" "sound loud quiet speaker level";
    Muted Audio "Mute" "Cameras stay silent until you turn their sound on." "sound silent off";
    Microphone Audio "Microphone" "Used when you talk through a camera." "talk speak input device two-way intercom";
    CameraAudio Audio "Sound per camera" "A camera follows the volume above until you change it here." "volume mute override";

    NotifyEnabled Notifications "Desktop notifications" "Shown in the corner of the screen, also while the window is hidden." "alerts toasts popups banner";
    NotifySound Notifications "Play a sound" "" "alert chime ding";
    DoNotDisturb Notifications "Do Not Disturb" "" "dnd quiet hours night schedule silence pause";
    KindPerson Notifications "Person" "A camera sees someone." "people human detection event";
    KindMotion Notifications "Motion" "Something moves in front of a camera." "movement detection event";
    KindSound Notifications "Sound" "A camera hears something." "noise audio detection event";
    KindAlarm Notifications "Alarm" "Smoke or carbon monoxide alarms, breaking glass and gunshots." "smoke co fire glass gunshot detection event emergency";
    KindOffline Notifications "Camera goes offline" "" "disconnected lost down";
    KindOnline Notifications "Camera comes back online" "" "reconnected up";
    KindConnection Notifications "Video can’t connect" "The camera is online, but its picture doesn’t arrive." "connection failed error problem";
    KindRecording Notifications "Recording stops by itself" "" "failed error problem";
    CameraNotify Notifications "Notify per camera" "Cameras that are off here stay out of desktop notifications." "mute alerts silence";

    Folder Recording "Recordings folder" "" "location path directory save where drive disk move";
    Replay Recording "Instant replay" "Keeps the last minute of every camera, so you can save what just happened." "buffer rewind past seconds";
    MaxMinutes Recording "Longest recording" "A recording stops by itself after this time." "limit length duration minutes maximum stop";

    Usage Storage "Space used" "" "disk free library size full capacity";
    LimitSize Storage "Size limit" "When the library grows past this, the oldest files go first." "gb gigabytes maximum clean-up cleanup delete";
    KeepDays Storage "Keep files for" "Older files are cleaned up." "days age expire retention clean-up cleanup delete";

    LocalOnly Network "Local network only" "Reaches your cameras directly, without the cloud. Events, updates and anything else from the internet are not available then." "offline cloud internet privacy lan";
    Stall Network "Reconnect after" "How long a picture may stand still before the app connects again." "stall frozen freeze timeout seconds";
    Backoff Network "Longest wait between tries" "After each failed try the app waits a little longer, up to this." "retry backoff reconnect timeout seconds";
    Diagnose Network "Check a camera" "Finds out why a camera doesn’t show a picture." "diagnose test troubleshoot problem ping connection";

    GridFps Performance "Frame rate in the grid" "Fewer frames per second need less of the processor. An open camera is not affected." "fps smooth cpu processor speed";
    PauseHidden Performance "Pause while hidden" "Stops drawing while the window is minimized or hidden. Recording goes on." "background minimized battery cpu power";
    Load Performance "Right now" "The app together with its video helpers." "cpu memory ram usage processor load streams";

    Keys Shortcuts "All shortcuts" "" "keys hotkeys keyboard arrow escape slash";

    Version About "Version" "" "build number webview2";
    Updates About "Updates" "New versions come from the app’s page on GitHub." "upgrade new release automatic";
    Folders About "Where things are kept" "" "data folder path location settings file";
}

/// Copies one section's settings. Resetting copies from the defaults, undoing
/// from how it was before.
pub fn copy(section: Section, from: &Settings, to: &mut Settings) {
    let from = from.clone();
    match section {
        Section::General => {
            // Not a setting on the page, so a reset does not ask again.
            let welcomed = to.startup.welcomed;
            to.startup = from.startup;
            to.startup.welcomed = welcomed;
        }
        Section::Appearance => to.appearance = from.appearance,
        Section::Cameras => {
            to.rooms = from.rooms;
            to.video.quality_by_camera = from.video.quality_by_camera;
        }
        Section::Video => {
            let mine = std::mem::take(&mut to.video.quality_by_camera);
            to.video = from.video;
            to.video.quality_by_camera = mine;
        }
        Section::Audio => to.audio = from.audio,
        Section::Notifications => to.notifications = from.notifications,
        Section::Recording => to.recording = from.recording,
        Section::Storage => to.storage = from.storage,
        Section::Network => to.network = from.network,
        Section::Performance => to.performance = from.performance,
        Section::Shortcuts | Section::About => {}
    }
}

/// Whether a reset would change anything.
pub fn is_changed(section: Section, settings: &Settings) -> bool {
    let mut reset = settings.clone();
    copy(section, &Settings::default(), &mut reset);
    reset != *settings
}

/// The words of a text, in lower case.
pub fn words(text: &str) -> Vec<String> {
    let parts = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    parts.map(str::to_lowercase).collect()
}

/// Every word of the search has to be the start of a word in the texts.
pub fn finds(query: &[String], texts: &[&str]) -> bool {
    let all: Vec<String> = texts.iter().flat_map(|text| words(text)).collect();
    query.iter().all(|part| all.iter().any(|word| word.starts_with(part.as_str())))
}

impl Item {
    /// With the name of a camera, for the lines that belong to one.
    pub fn found(self, query: &[String], camera: &str) -> bool {
        finds(query, &[self.section().title(), self.title(), self.note(), self.words(), camera])
    }

    /// Has a line for each camera.
    pub fn per_camera(self) -> bool {
        matches!(self, Self::CameraList | Self::CameraAudio | Self::CameraNotify | Self::Diagnose)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Accent, CameraAudio, DoNotDisturb, Quality};

    /// Nothing in here is as it is by default.
    fn unusual() -> Settings {
        let mut s = Settings::default();
        s.startup.close_to_tray = true;
        s.appearance.accent = Accent::Iris;
        s.rooms.insert("a".into(), "Hall".into());
        s.video.quality_by_camera.insert("a".into(), Quality::Low);
        s.video.quality = Quality::Balanced;
        s.audio.by_camera.insert("a".into(), CameraAudio { volume: 5, muted: false });
        s.notifications.dnd = DoNotDisturb { on: true, ..Default::default() };
        s.recording.replay = false;
        s.storage.keep_days = 7;
        s.network.offline = true;
        s.performance.grid_fps = 5;
        s
    }

    #[test]
    fn sections_together_cover_every_setting() {
        let mut s = unusual();
        for section in Section::ALL {
            let with_settings = !matches!(section, Section::Shortcuts | Section::About);
            assert_eq!(is_changed(*section, &s), with_settings, "{section:?}");
            copy(*section, &Settings::default(), &mut s);
            assert!(!is_changed(*section, &s), "{section:?}");
        }
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn a_reset_can_be_undone_and_leaves_the_rest() {
        let before = unusual();
        for section in Section::ALL {
            let mut s = before.clone();
            copy(*section, &Settings::default(), &mut s);
            copy(*section, &before, &mut s);
            assert_eq!(s, before, "{section:?}");
        }
        let mut s = before.clone();
        copy(Section::Video, &Settings::default(), &mut s);
        assert_eq!(s.video.quality_by_camera, before.video.quality_by_camera);
        s.startup.welcomed = true;
        copy(Section::General, &Settings::default(), &mut s);
        assert!(s.startup.welcomed && !is_changed(Section::General, &s));
    }

    #[test]
    fn searching() {
        let found = |text: &str| Item::ALL.iter().copied().filter(|i| i.found(&words(text), "")).collect::<Vec<_>>();
        assert_eq!(found("fps grid"), [Item::GridFps]);
        assert_eq!(found("DND"), [Item::DoNotDisturb]);
        assert!(found("tray").contains(&Item::CloseToTray) && found("clean-up").contains(&Item::KeepDays));
        assert!(found("zebra").is_empty());
        assert_eq!(found("").len(), Item::ALL.len());
        assert!(Item::CameraAudio.found(&words("volume driveway"), "Driveway"));
    }

    #[test]
    fn every_section_has_something() {
        for section in Section::ALL {
            assert!(Item::ALL.iter().any(|item| item.section() == *section), "{section:?}");
        }
    }
}
