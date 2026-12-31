//! The notification centre: decides what may interrupt the user, keeps the
//! history, and shows them on the screen. Also works out what is worth telling.

use crate::live::lock;
use crate::settings::{self, Dnd, Notifications};
use crate::{platform, startup};
use chrono::NaiveTime;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

const HISTORY: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Offline,
    Online,
    Motion,
    Person,
    Sound,
    Alarm,
    RecordingFailed,
    ConnectionFailed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    /// Milliseconds since 1970.
    pub ts: i64,
    pub kind: Kind,
    pub mac: String,
    pub camera: String,
    pub title: String,
    pub body: String,
    pub read: bool,
}

// ---- What may interrupt ----------------------------------------------------

fn kind_enabled(settings: &Notifications, kind: Kind) -> bool {
    match kind {
        Kind::Offline => settings.offline,
        Kind::Online => settings.online,
        Kind::Motion => settings.motion,
        Kind::Person => settings.person,
        Kind::Sound => settings.sound_event,
        Kind::Alarm => settings.alarm,
        Kind::RecordingFailed => settings.recording_failed,
        Kind::ConnectionFailed => settings.connection_failed,
    }
}

/// The start is included and the end is not. Equal times mean all day.
fn is_quiet_time(dnd: &Dnd, now: NaiveTime) -> bool {
    let (true, Some(from), Some(to)) = (
        dnd.on,
        settings::parse_time(&dnd.from),
        settings::parse_time(&dnd.to),
    ) else {
        return false;
    };
    if from < to {
        from <= now && now < to
    } else {
        now >= from || now < to
    }
}

fn may_interrupt(settings: &Notifications, kind: Kind, mac: &str, now: NaiveTime) -> bool {
    let muted = settings.muted_cameras.iter();
    settings.enabled
        && kind_enabled(settings, kind)
        && !muted.into_iter().any(|m| m.eq_ignore_ascii_case(mac))
        // Smoke is worth waking up for.
        && (kind == Kind::Alarm || !is_quiet_time(&settings.dnd, now))
}

fn mute_end() -> &'static Mutex<Option<Instant>> {
    static MUTED_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);
    &MUTED_UNTIL
}

/// Holds back toasts for a while; zero ends it.
pub fn mute_for(length: Duration) {
    *lock(mute_end()) = Some(Instant::now() + length);
}

pub fn is_muted() -> bool {
    muted_for().is_some()
}

fn muted_for() -> Option<Duration> {
    let until = (*lock(mute_end()))?;
    until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero())
}

/// When the mute ends, in ms since 1970.
#[tauri::command(async)]
pub fn muted_until() -> Option<i64> {
    let left = muted_for()?;
    Some(chrono::Utc::now().timestamp_millis() + left.as_millis() as i64)
}

/// Mutes for some minutes; zero ends it.
#[tauri::command(async)]
pub fn mute_notifications(app: AppHandle, minutes: u32) -> Option<i64> {
    startup::mute(&app, Duration::from_secs(u64::from(minutes.min(24 * 60)) * 60));
    muted_until()
}

// ---- History ---------------------------------------------------------------

struct History {
    path: PathBuf,
    /// Oldest first.
    notes: Mutex<VecDeque<Note>>,
}

impl History {
    fn open(path: PathBuf) -> Self {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let saved: Vec<Value> = serde_json::from_str(&text).unwrap_or_default();
        // An entry this version cannot read should not cost the others.
        let notes = saved
            .into_iter()
            .filter_map(|note| serde_json::from_value(note).ok())
            .collect();
        Self {
            path,
            notes: Mutex::new(notes),
        }
    }

    /// Changes the list and saves it while still holding the lock, so a
    /// slower save cannot overwrite a newer one.
    fn change(&self, edit: impl FnOnce(&mut VecDeque<Note>)) {
        let mut notes = lock(&self.notes);
        edit(&mut notes);
        while notes.len() > HISTORY {
            notes.pop_front();
        }
        let saved = serde_json::to_string(&*notes)
            .map_err(|e| e.to_string())
            .and_then(|text| settings::write_atomic(&self.path, &text));
        if let Err(err) = saved {
            eprintln!("failed to save notifications: {err}");
        }
    }

    fn newest_first(&self) -> Vec<Note> {
        lock(&self.notes).iter().rev().cloned().collect()
    }
}

fn history() -> &'static History {
    static HISTORY: OnceLock<History> = OnceLock::new();
    HISTORY.get_or_init(|| History::open(settings::data_folder().join("notifications.json")))
}

#[tauri::command(async)]
pub fn notifications() -> Vec<Note> {
    history().newest_first()
}

#[tauri::command(async)]
pub fn clear_notifications() {
    history().change(VecDeque::clear);
}

#[tauri::command(async)]
pub fn mark_notifications_read(ids: Option<Vec<String>>) {
    history().change(|notes| mark_read(notes, ids.as_deref()));
}

/// Without a list, all of them.
fn mark_read(notes: &mut VecDeque<Note>, ids: Option<&[String]>) {
    for note in notes {
        note.read |= ids.is_none_or(|ids| ids.contains(&note.id));
    }
}

/// Records a notification and, if the settings allow, shows a toast.
pub fn raise(app: &AppHandle, kind: Kind, mac: &str, camera: &str, title: &str, body: &str) {
    let now = chrono::Local::now();
    let note = Note {
        id: uuid::Uuid::new_v4().to_string(),
        ts: now.timestamp_millis(),
        kind,
        mac: mac.to_string(),
        camera: camera.to_string(),
        title: title.to_string(),
        body: body.to_string(),
        read: false,
    };
    history().change(|notes| notes.push_back(note.clone()));
    let _ = app.emit("notification", &note);
    let settings = settings::current().notifications;
    let muted = is_muted() && kind != Kind::Alarm;
    if muted || !may_interrupt(&settings, kind, mac, now.time()) {
        return;
    }
    let app = app.clone();
    // The system can take a moment, and the caller may be on the main thread.
    thread::spawn(move || {
        if let Err(err) = platform::show_toast(&app, &note.title, &note.body, settings.sound) {
            eprintln!("failed to show a notification: {err}");
        }
    });
}

// ---- Watchers --------------------------------------------------------------

/// Which notification a cloud event belongs to, from `kind()` in events.rs.
/// Whatever the camera saw is motion.
pub fn event_kind(kind: &str) -> Option<Kind> {
    match kind {
        "person" => Some(Kind::Person),
        "motion" | "pet" | "vehicle" | "package" | "doorbell" => Some(Kind::Motion),
        "sound" => Some(Kind::Sound),
        "alarm" => Some(Kind::Alarm),
        _ => None,
    }
}

/// How much later than a newer event an older one may still turn up.
const LATE_MS: i64 = 2 * 60 * 1000;

#[derive(Default)]
struct Seen {
    newest: i64,
    recent: HashMap<String, i64>,
}

/// Picks out the cloud events that have appeared since the last look.
#[derive(Default)]
pub struct EventWatcher {
    cameras: HashMap<String, Seen>,
}

impl EventWatcher {
    /// Give it the latest events of one camera, in any order, and how to read
    /// the id and time (ms) of one. Returns the new ones, oldest first. The
    /// first batch is only remembered. Do not feed it an empty list for a
    /// request that failed.
    pub fn feed<'a, T>(
        &mut self,
        mac: &str,
        events: &'a [T],
        key: impl Fn(&T) -> (&str, i64),
    ) -> Vec<&'a T> {
        let first = !self.cameras.contains_key(mac);
        let seen = self.cameras.entry(mac.to_string()).or_default();
        // Deleting events in the Wyze app brings older ones back into the
        // list, so an unknown id alone does not make an event new.
        let cutoff = seen.newest - LATE_MS;
        let mut fresh = Vec::new();
        for event in events {
            let (id, ts) = key(event);
            if ts <= cutoff || seen.recent.contains_key(id) {
                continue;
            }
            seen.recent.insert(id.to_string(), ts);
            seen.newest = seen.newest.max(ts);
            if !first {
                fresh.push(event);
            }
        }
        let cutoff = seen.newest - LATE_MS;
        seen.recent.retain(|_, ts| *ts > cutoff);
        fresh.sort_by_key(|event| key(event).1);
        fresh
    }

    /// Makes the next batch of every camera a silent first one, so coming
    /// back from offline mode does not announce everything that was missed.
    pub fn reset(&mut self) {
        self.cameras.clear();
    }
}

struct Presence {
    online: bool,
    /// The last report disagreed with `online`.
    doubted: bool,
}

/// Reports a camera going offline or coming back, once two reports in a row
/// agree, so a single hiccup stays quiet.
#[derive(Default)]
pub struct OnlineWatcher {
    cameras: HashMap<String, Presence>,
}

impl OnlineWatcher {
    /// Returns the new state if it has just changed. The first report is
    /// only remembered.
    pub fn feed(&mut self, mac: &str, online: bool) -> Option<bool> {
        let Some(camera) = self.cameras.get_mut(mac) else {
            let doubted = false;
            self.cameras.insert(mac.to_string(), Presence { online, doubted });
            return None;
        };
        let differs = camera.online != online;
        let changed = differs && camera.doubted;
        if changed {
            camera.online = online;
        }
        camera.doubted = differs && !changed;
        changed.then_some(online)
    }

    /// Makes the next report of every camera a silent first one. For when
    /// "online" starts to mean something else, as in offline mode.
    pub fn reset(&mut self) {
        self.cameras.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(text: &str) -> NaiveTime {
        settings::parse_time(text).unwrap()
    }

    fn dnd(from: &str, to: &str) -> Dnd {
        Dnd {
            on: true,
            from: from.to_string(),
            to: to.to_string(),
        }
    }

    #[test]
    fn do_not_disturb_covers_ranges_over_midnight() {
        let night = dnd("22:00", "07:00");
        for quiet in ["22:00", "23:59", "00:00", "06:59"] {
            assert!(is_quiet_time(&night, time(quiet)), "{quiet}");
        }
        for loud in ["07:00", "12:00", "21:59"] {
            assert!(!is_quiet_time(&night, time(loud)), "{loud}");
        }
        let day = dnd("09:00", "17:00");
        assert!(is_quiet_time(&day, time("09:00")));
        assert!(!is_quiet_time(&day, time("17:00")));
        assert!(!is_quiet_time(&day, time("00:00")));
        assert!(is_quiet_time(&dnd("08:00", "08:00"), time("03:00")));
        let off = Dnd { on: false, ..night };
        assert!(!is_quiet_time(&off, time("23:00")));
    }

    #[test]
    fn alarms_pass_do_not_disturb_but_not_their_own_switch() {
        let mut settings = Notifications { dnd: dnd("22:00", "07:00"), ..Notifications::default() };
        assert!(!may_interrupt(&settings, Kind::Person, "AA", time("23:00")));
        assert!(may_interrupt(&settings, Kind::Alarm, "AA", time("23:00")));
        settings.alarm = false;
        assert!(!may_interrupt(&settings, Kind::Alarm, "AA", time("23:00")));
    }

    #[test]
    fn settings_decide_what_may_interrupt() {
        let noon = time("12:00");
        let mut settings = Notifications::default();
        assert!(may_interrupt(&settings, Kind::Motion, "AA", noon));
        assert!(!may_interrupt(&settings, Kind::Online, "AA", noon));
        assert!(!may_interrupt(&settings, Kind::Sound, "AA", noon));
        settings.muted_cameras = vec!["aa".to_string()];
        assert!(!may_interrupt(&settings, Kind::Motion, "AA", noon));
        assert!(may_interrupt(&settings, Kind::Motion, "BB", noon));
        settings.dnd = dnd("22:00", "07:00");
        assert!(!may_interrupt(&settings, Kind::Motion, "BB", time("02:00")));
        settings.enabled = false;
        assert!(!may_interrupt(&settings, Kind::Motion, "BB", noon));
    }

    #[test]
    fn muting_ends_early_when_asked() {
        mute_for(Duration::from_secs(60));
        assert!(is_muted());
        mute_for(Duration::ZERO);
        assert!(!is_muted());
    }

    fn note(id: usize) -> Note {
        Note {
            id: id.to_string(),
            ts: id as i64,
            kind: Kind::RecordingFailed,
            mac: "AA".to_string(),
            camera: "Porch".to_string(),
            title: "Title".to_string(),
            body: String::new(),
            read: false,
        }
    }

    #[test]
    fn history_keeps_the_last_200_and_survives_bad_entries() {
        let dir = std::env::temp_dir().join(format!("ryze-test-{}", uuid::Uuid::new_v4()));
        let path = dir.join("notifications.json");
        let history = History::open(path.clone());
        history.change(|notes| notes.extend((0..205).map(note)));
        let reopened = History::open(path.clone()).newest_first();
        assert_eq!(reopened.len(), HISTORY);
        assert_eq!((reopened[0].ts, reopened[199].ts), (204, 5));

        let good = serde_json::to_value(note(7)).unwrap();
        assert_eq!(good["kind"], "recording_failed");
        let mixed = serde_json::json!([{ "kind": "aliens" }, good]);
        std::fs::write(&path, mixed.to_string()).unwrap();
        assert_eq!(History::open(path.clone()).newest_first(), [note(7)]);
        std::fs::write(&path, "[{").unwrap();
        assert!(History::open(path).newest_first().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    const T: i64 = 1_800_000_000_000;

    type Event = (&'static str, i64);

    fn feed(watcher: &mut EventWatcher, mac: &str, events: &[Event]) -> Vec<&'static str> {
        let found = watcher.feed(mac, events, |event| *event);
        found.iter().map(|event| event.0).collect()
    }

    #[test]
    fn event_watcher_reports_each_new_event_once() {
        let mut watcher = EventWatcher::default();
        let old = ("a", T);
        assert!(feed(&mut watcher, "AA", &[old]).is_empty());
        assert!(feed(&mut watcher, "AA", &[old]).is_empty());
        let batch = [("c", T + 9000), ("b", T + 5000), old];
        assert_eq!(feed(&mut watcher, "AA", &batch), ["b", "c"]);
        assert!(feed(&mut watcher, "AA", &batch).is_empty());
        // Another camera has its own silent first batch.
        assert!(feed(&mut watcher, "BB", &batch).is_empty());
    }

    #[test]
    fn event_watcher_handles_late_and_deleted_events() {
        let mut watcher = EventWatcher::default();
        feed(&mut watcher, "AA", &[("a", T)]);
        // Uploaded late, though it happened a little before the newest one.
        assert_eq!(feed(&mut watcher, "AA", &[("b", T - 30_000)]), ["b"]);
        // An old event that came back into the list.
        assert!(feed(&mut watcher, "AA", &[("c", T - 3_600_000)]).is_empty());
        // A camera without events at first still reports its first one.
        assert!(feed(&mut watcher, "BB", &[]).is_empty());
        assert_eq!(feed(&mut watcher, "BB", &[("d", T)]), ["d"]);
    }

    #[test]
    fn watchers_are_silent_again_after_a_reset() {
        let mut events = EventWatcher::default();
        feed(&mut events, "AA", &[("a", T)]);
        events.reset();
        assert!(feed(&mut events, "AA", &[("a", T), ("b", T + 1)]).is_empty());
        assert_eq!(feed(&mut events, "AA", &[("c", T + 2)]), ["c"]);

        let mut online = OnlineWatcher::default();
        online.feed("AA", true);
        online.feed("AA", false);
        online.reset();
        assert_eq!(online.feed("AA", false), None);
        assert_eq!(online.feed("AA", false), None);
        assert_eq!(online.feed("AA", true), None);
        assert_eq!(online.feed("AA", true), Some(true));
    }

    #[test]
    fn online_watcher_waits_for_a_second_opinion() {
        let mut watcher = OnlineWatcher::default();
        assert_eq!(watcher.feed("AA", true), None);
        assert_eq!(watcher.feed("AA", false), None);
        assert_eq!(watcher.feed("AA", true), None);
        assert_eq!(watcher.feed("AA", false), None);
        assert_eq!(watcher.feed("AA", false), Some(false));
        assert_eq!(watcher.feed("AA", false), None);
        assert_eq!(watcher.feed("AA", true), None);
        assert_eq!(watcher.feed("AA", true), Some(true));
        // Offline from the start is not news.
        assert_eq!(watcher.feed("BB", false), None);
        assert_eq!(watcher.feed("BB", false), None);
    }
}
