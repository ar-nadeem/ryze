//! The recordings folder: what is in it, which camera each file came from, and
//! how long it is. That is kept in library.json, next to the files; for files
//! it does not know, the name says most of it.
//!
//! The interface only ever holds an id, and an id is only ever compared with
//! the files that are really in the folder. No path comes from the interface.

use crate::live::lock;
use crate::platform::{self, being_written};
use crate::media::{self, Probe, hex};
use chrono::{Local, NaiveDateTime, TimeZone};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::UNIX_EPOCH;
use tauri::{AppHandle, Emitter, Manager, State};

const INDEX: &str = "library.json";
const STAMP: &str = "%Y%m%d_%H%M%S";
const GONE: &str = "That file is no longer there";
/// Files measured at the same time, and before the interface hears of it.
const PROBES_AT_ONCE: usize = 4;
const PROBE_BATCH: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Video,
    Screenshot,
}

/// Where files are looked for, and which ones.
const FOLDERS: [(&str, Kind, &[&str]); 2] = [
    ("videos", Kind::Video, &["mp4", "mkv"]),
    ("screenshots", Kind::Screenshot, &["png", "jpg", "jpeg"]),
];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Recording,
    Replay,
    Screenshot,
    /// Cut out of another video.
    Clip,
    /// Copied from a camera's SD card.
    Sd,
    /// Downloaded from a cloud event.
    #[allow(dead_code, reason = "for the event download")]
    Event,
}

#[derive(Clone, Debug, Serialize)]
pub struct LibraryItem {
    pub id: String,
    pub kind: Kind,
    pub mac: String,
    pub camera: String,
    pub ts: i64,
    pub seconds: Option<f64>,
    pub bytes: u64,
    pub name: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub source: Source,
}

/// A file the app has just saved.
pub struct NewFile<'a> {
    pub path: &'a Path,
    pub mac: &'a str,
    pub camera: &'a str,
    pub source: Source,
    /// When it was filmed, in ms; `None` takes the time in its name.
    pub ts: Option<i64>,
}

/// A file that is in the folder right now.
#[derive(Clone, Debug)]
pub struct Found {
    /// "videos/Porch_20260102_030405.mp4"
    key: String,
    pub path: PathBuf,
    pub kind: Kind,
    pub bytes: u64,
    /// In ms.
    pub modified: i64,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Index {
    files: BTreeMap<String, Entry>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Entry {
    /// Set together, by `register`.
    origin: Option<Origin>,
    /// What was measured, and for which version of the file.
    probe: Option<Probe>,
    bytes: u64,
    modified: i64,
}

#[derive(Clone, Serialize, Deserialize)]
struct Origin {
    mac: String,
    camera: String,
    source: Source,
    ts: i64,
}

impl Entry {
    fn probe_of(&self, file: &Found) -> Option<&Probe> {
        let same = self.bytes == file.bytes && self.modified == file.modified;
        self.probe.as_ref().filter(|_| same)
    }
}

/// Holds the folder and guards library.json. Managed by Tauri.
pub struct Library {
    root: Mutex<PathBuf>,
    index: Mutex<()>,
    /// MAC and name of the cameras on the account.
    cameras: Mutex<Vec<(String, String)>>,
    probing: AtomicBool,
}

impl Library {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root: Mutex::new(root),
            index: Mutex::default(),
            cameras: Mutex::default(),
            probing: AtomicBool::new(false),
        }
    }

    pub fn root(&self) -> PathBuf {
        lock(&self.root).clone()
    }

    /// For when the recordings folder is changed in the settings.
    pub fn set_root(&self, root: PathBuf) {
        *lock(&self.root) = root;
    }

    /// The names that files without an entry are matched with.
    pub fn set_cameras(&self, cameras: Vec<(String, String)>) {
        *lock(&self.cameras) = cameras;
    }

    /// Newest first. `None` is every kind. A file that has not been measured
    /// yet has no length or size.
    pub fn list(&self, kind: Option<Kind>) -> Vec<LibraryItem> {
        let root = self.root();
        let index = {
            let _index = lock(&self.index);
            load(&root)
        };
        let cameras = lock(&self.cameras).clone();
        let mut items: Vec<LibraryItem> = scan(&root)
            .into_iter()
            .filter(|file| kind.is_none_or(|kind| file.kind == kind))
            .filter_map(|file| {
                let entry = index.files.get(&file.key);
                // Leave out what is still being written.
                let known = entry.is_some_and(|e| e.probe_of(&file).is_some());
                (known || !being_written(&file.path)).then(|| describe(&file, entry, &cameras))
            })
            .collect();
        items.sort_by(|a, b| b.ts.cmp(&a.ts).then_with(|| b.name.cmp(&a.name)));
        items
    }

    /// Everything the folder holds, including what is being recorded.
    pub fn bytes(&self) -> u64 {
        scan(&self.root()).iter().map(|file| file.bytes).sum()
    }

    /// The file with this id, unless it is still being written.
    pub fn find(&self, id: &str) -> Option<Found> {
        let mut files = scan(&self.root()).into_iter();
        files.find(|file| id_of(&file.key) == id && !being_written(&file.path))
    }

    /// Remembers where a file came from. The file must be in the folder.
    pub fn register(&self, file: &NewFile) -> Result<(), String> {
        let root = self.root();
        let real_root = root.canonicalize().map_err(|e| e.to_string())?;
        let real = file.path.canonicalize().map_err(|e| e.to_string())?;
        let inside = real.strip_prefix(&real_root);
        let inside = inside.map_err(|_| "That file is outside the recordings folder")?;
        let parts: Vec<_> = inside.iter().map(|part| part.to_string_lossy()).collect();
        let stem = real.file_stem().unwrap_or_default().to_string_lossy();
        let named = parse_name(&stem).map(|name| name.ts);
        let ts = file.ts.or(named);
        let origin = Origin {
            mac: file.mac.to_string(),
            camera: file.camera.to_string(),
            source: file.source,
            ts: ts.unwrap_or_else(|| Local::now().timestamp_millis()),
        };
        self.change(&root, |index| {
            index.files.insert(
                parts.join("/"),
                Entry {
                    origin: Some(origin),
                    ..Default::default()
                },
            );
        })
    }

    fn change(&self, root: &Path, edit: impl FnOnce(&mut Index)) -> Result<(), String> {
        let _index = lock(&self.index);
        let mut index = load(root);
        edit(&mut index);
        let data = serde_json::to_vec_pretty(&index).map_err(|e| e.to_string())?;
        // Never leaves half a file behind, even if the power goes.
        let partial = root.join("library.part");
        std::fs::write(&partial, data)
            .and_then(|()| std::fs::rename(&partial, root.join(INDEX)))
            .map_err(|e| e.to_string())
    }

    /// Measures new files once, and calls `changed` when some are done.
    fn measure(&self, changed: impl Fn()) {
        if self.probing.swap(true, Ordering::SeqCst) {
            return;
        }
        let root = self.root();
        let index = {
            let _index = lock(&self.index);
            load(&root)
        };
        let mut waiting = scan(&root);
        waiting.retain(|file| {
            let entry = index.files.get(&file.key);
            entry.is_none_or(|e| e.probe_of(file).is_none()) && !being_written(&file.path)
        });
        // The newest are the ones on screen.
        waiting.sort_by_key(|file| std::cmp::Reverse(file.modified));
        for batch in waiting.chunks(PROBE_BATCH) {
            let done = measure_all(batch);
            // Without a stored result the files would be measured for ever.
            let stored = !done.is_empty()
                && self
                    .change(&root, |index| {
                        for (file, probe) in done {
                            let entry = index.files.entry(file.key.clone()).or_default();
                            entry.probe = Some(probe);
                            entry.bytes = file.bytes;
                            entry.modified = file.modified;
                        }
                    })
                    .is_ok();
            if !stored {
                break;
            }
            changed();
        }
        self.probing.store(false, Ordering::SeqCst);
    }

    fn delete(
        &self,
        ids: &[String],
        remove: impl FnOnce(&[PathBuf]) -> Result<(), String>,
    ) -> Result<(), String> {
        let root = self.root();
        let ids: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut files = scan(&root);
        files.retain(|file| ids.contains(id_of(&file.key).as_str()));
        if files.is_empty() {
            return Err(GONE.to_string());
        }
        if files.iter().any(|file| being_written(&file.path)) {
            return Err("Stop the recording before you delete it".to_string());
        }
        let paths: Vec<PathBuf> = files.iter().map(|file| file.path.clone()).collect();
        let result = remove(&paths);
        // Some may be gone even if others were not.
        files.retain(|file| !file.path.exists());
        if !files.is_empty() {
            // A leftover entry does no harm.
            let _ = self.change(&root, |index| {
                for file in &files {
                    index.files.remove(&file.key);
                }
            });
        }
        result
    }

    /// Saves part of a video as a new file, without encoding the video again.
    /// The cut starts at the key frame before `from`; a player that follows the
    /// file's edit list starts exactly at `from`.
    fn export(&self, id: &str, from: f64, to: f64) -> Result<PathBuf, String> {
        let file = self.find(id).ok_or(GONE)?;
        if file.kind != Kind::Video {
            return Err("Only videos can be exported".to_string());
        }
        let length = media::probe(&file.path)?.seconds;
        let length = length.ok_or("This video can't be read")?;
        let to = to.min(length);
        if !from.is_finite() || !to.is_finite() || from < 0.0 || to - from < 0.1 {
            return Err("Choose where the clip starts and ends".to_string());
        }
        let root = self.root();
        let entry = {
            let _index = lock(&self.index);
            load(&root).files.remove(&file.key)
        };
        let item = describe(&file, entry.as_ref(), &lock(&self.cameras));
        let ts = item.ts + (from * 1000.0) as i64;
        let label = [&item.camera, &item.mac].into_iter().find(|name| !name.is_empty());
        let label = crate::sanitize_filename(label.map_or("", |name| name));
        let stamp = Local.timestamp_millis_opt(ts).earliest();
        let stamp = stamp.unwrap_or_else(Local::now).format(STAMP);
        let name = format!("{label}_clip_{stamp}.mp4");
        let out = media::unused_path(&root.join("videos").join(name));
        media::to_mp4(&file.path, &out, Some((from, to)))?;
        self.register(&NewFile {
            path: &out,
            mac: &item.mac,
            camera: &item.camera,
            source: Source::Clip,
            ts: Some(ts),
        })?;
        Ok(out)
    }
}

fn measure_all(files: &[Found]) -> Vec<(&Found, Probe)> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for _ in 0..PROBES_AT_ONCE.min(files.len()) {
            scope.spawn(|| {
                while let Some(file) = files.get(next.fetch_add(1, Ordering::SeqCst)) {
                    if let Some(probe) = measure_one(file) {
                        lock(&done).push((file, probe));
                    }
                }
            });
        }
    });
    done.into_inner().unwrap_or_default()
}

/// `None` means it should be tried again another time.
fn measure_one(file: &Found) -> Option<Probe> {
    if file.kind == Kind::Video {
        return media::probe(&file.path).ok();
    }
    let reader = image::ImageReader::open(&file.path).ok()?;
    let size = reader.with_guessed_format().ok()?.into_dimensions().ok();
    Some(Probe {
        width: size.map(|(width, _)| width),
        height: size.map(|(_, height)| height),
        ..Default::default()
    })
}

fn load(root: &Path) -> Index {
    let path = root.join(INDEX);
    let Ok(data) = std::fs::read(&path) else {
        return Index::default();
    };
    serde_json::from_slice(&data).unwrap_or_else(|_| {
        // Start again, but keep what is there for a person to look at.
        let _ = std::fs::rename(&path, root.join("library.damaged.json"));
        Index::default()
    })
}

/// The media files in the folder. Links are left out, and so is a subfolder
/// that leads somewhere else, so nothing outside the folder is ever included.
fn scan(root: &Path) -> Vec<Found> {
    let Ok(real_root) = root.canonicalize() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (folder, kind, extensions) in FOLDERS {
        let dir = root.join(folder);
        if dir.canonicalize().ok() != Some(real_root.join(folder)) {
            continue;
        }
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let extension = path.extension().unwrap_or_default().to_ascii_lowercase();
            let wanted = extension.to_str().is_some_and(|e| extensions.contains(&e));
            if !wanted || !entry.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let (Ok(about), Ok(name)) = (entry.metadata(), entry.file_name().into_string()) else {
                continue;
            };
            let modified = about.modified().ok();
            let modified = modified.and_then(|t| t.duration_since(UNIX_EPOCH).ok());
            found.push(Found {
                key: format!("{folder}/{name}"),
                path,
                kind,
                bytes: about.len(),
                modified: modified.map_or(0, |t| t.as_millis() as i64),
            });
        }
    }
    found
}

fn id_of(key: &str) -> String {
    hex(&Sha256::digest(key)[..16])
}

#[derive(Debug, PartialEq)]
struct Name<'a> {
    /// The camera's name or MAC, as `sanitize_filename` left it.
    label: &'a str,
    ts: i64,
    replay: bool,
}

/// Reads "Front_door_last30s_20260102_030405-2" and the like.
fn parse_name(stem: &str) -> Option<Name<'_>> {
    // The number that `unused_path` adds.
    let numbered = stem.rsplit_once('-');
    let numbered = numbered.filter(|(_, n)| (1..=4).contains(&n.len()) && digits(n));
    let stem = numbered.map_or(stem, |(rest, _)| rest);
    let split = stem.len().checked_sub("_20260102_030405".len())?;
    let (label, stamp) = (stem.get(..split)?, stem.get(split..)?.strip_prefix('_')?);
    let time = NaiveDateTime::parse_from_str(stamp, STAMP).ok()?;
    let ts = Local.from_local_datetime(&time).earliest()?.timestamp_millis();
    let label = label.strip_suffix("_clip").unwrap_or(label);
    let replay = label.rsplit_once("_last").filter(|(_, rest)| {
        rest.strip_suffix('s').is_some_and(digits)
    });
    Some(Name {
        label: replay.map_or(label, |(name, _)| name),
        ts,
        replay: replay.is_some(),
    })
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// Wyze MACs are 12 hex digits, with a model in front on newer cameras.
fn is_mac(label: &str) -> bool {
    let last = label.rsplit('_').next().unwrap_or_default();
    last.len() == 12 && last.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_lowercase())
}

fn describe(file: &Found, entry: Option<&Entry>, cameras: &[(String, String)]) -> LibraryItem {
    let stem = file.path.file_stem().unwrap_or_default().to_string_lossy();
    let origin = entry.and_then(|e| e.origin.clone());
    let origin = origin.unwrap_or_else(|| guess_origin(&stem, file, cameras));
    let probe = entry.and_then(|e| e.probe_of(file)).cloned();
    let probe = probe.unwrap_or_default();
    LibraryItem {
        id: id_of(&file.key),
        kind: file.kind,
        mac: origin.mac,
        camera: origin.camera,
        ts: origin.ts,
        seconds: probe.seconds,
        bytes: file.bytes,
        name: file.path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        width: probe.width,
        height: probe.height,
        source: origin.source,
    }
}

fn guess_origin(stem: &str, file: &Found, cameras: &[(String, String)]) -> Origin {
    let name = parse_name(stem);
    let label = name.as_ref().map_or("", |name| name.label);
    let mut matching = cameras.iter().filter(|(mac, name)| {
        !label.is_empty() && (mac == label || crate::sanitize_filename(name) == label)
    });
    let (mac, camera) = match (matching.next(), matching.next()) {
        (Some(camera), None) => camera.clone(),
        // Unknown, or two cameras with the same name.
        _ if is_mac(label) => (label.to_string(), label.to_string()),
        _ => (String::new(), label.replace('_', " ").trim().to_string()),
    };
    Origin {
        mac,
        camera,
        source: match file.kind {
            Kind::Screenshot => Source::Screenshot,
            Kind::Video if file.key.contains("_clip_") => Source::Clip,
            Kind::Video if name.as_ref().is_some_and(|name| name.replay) => Source::Replay,
            Kind::Video => Source::Recording,
        },
        ts: name.map_or(file.modified, |name| name.ts),
    }
}

// ---- For the rest of the app -----------------------------------------------

fn announce(app: &AppHandle) {
    let _ = app.emit("library", ());
}

/// Adds a file the app has just saved, such as a screenshot.
pub fn register(app: &AppHandle, file: &NewFile) {
    // Without an entry the file still shows up, described by its name.
    if let Err(err) = app.state::<Library>().register(file) {
        eprintln!("could not add {} to the library: {err}", file.path.display());
    }
    announce(app);
}

/// Adds a finished recording, first turning it into an MP4 if that is possible.
/// Returns where it is now. Takes about as long as copying the file.
pub fn add_video(app: &AppHandle, file: &NewFile) -> PathBuf {
    let path = media::finalize(file.path).unwrap_or_else(|err| {
        eprintln!("{} stays as it is: {err}", file.path.display());
        file.path.to_path_buf()
    });
    register(app, &NewFile { path: &path, ..*file });
    path
}

#[tauri::command(async)]
pub fn library(
    app: AppHandle,
    state: State<'_, Library>,
    kind: String,
) -> Result<Vec<LibraryItem>, String> {
    let kind = match kind.as_str() {
        "all" => None,
        "video" => Some(Kind::Video),
        "screenshot" => Some(Kind::Screenshot),
        _ => return Err("Unknown kind of file".to_string()),
    };
    let items = state.list(kind);
    // Lengths of new files follow with a "library" event.
    if !state.probing.load(Ordering::SeqCst) {
        thread::spawn(move || app.state::<Library>().measure(|| announce(&app)));
    }
    Ok(items)
}

#[tauri::command(async)]
pub fn library_delete(
    app: AppHandle,
    state: State<'_, Library>,
    ids: Vec<String>,
) -> Result<(), String> {
    let result = state.delete(&ids, platform::recycle);
    announce(&app);
    result
}

#[tauri::command(async)]
pub fn library_reveal(state: State<'_, Library>, id: String) -> Result<(), String> {
    let file = state.find(&id).ok_or(GONE)?;
    let path = std::path::absolute(&file.path).map_err(|e| e.to_string())?;
    platform::reveal(&path)
}

#[tauri::command(async)]
pub fn export_clip(
    app: AppHandle,
    state: State<'_, Library>,
    id: String,
    from: f64,
    to: f64,
) -> Result<String, String> {
    let path = state.export(&id, from, to)?;
    announce(&app);
    Ok(path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::tests::{TempFolder, count_frames, sample_mkv};
    #[cfg(unix)]
    use std::os::unix::fs::symlink as symlink_file;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_file;

    fn local(text: &str) -> i64 {
        let time = NaiveDateTime::parse_from_str(text, STAMP).unwrap();
        Local.from_local_datetime(&time).unwrap().timestamp_millis()
    }

    #[test]
    fn reads_names() {
        let ts = local("20260102_030405");
        for (stem, label, replay) in [
            ("Front_door_20260102_030405", "Front_door", false),
            ("Front_door_last30s_20260102_030405", "Front_door", true),
            ("Front_door_clip_20260102_030405-12", "Front_door", false),
            ("Porch_last60s_clip_20260102_030405", "Porch", true),
            ("2CAA8E001122_20260102_030405", "2CAA8E001122", false),
            ("My_last_camera_20260102_030405", "My_last_camera", false),
            ("a-b_20260102_030405", "a-b", false),
        ] {
            assert_eq!(parse_name(stem), Some(Name { label, ts, replay }), "{stem}");
        }
        for stem in ["", "holiday", "20260102_030405", "x_20261332_030405", "é20260102_03040"] {
            assert_eq!(parse_name(stem), None, "{stem}");
        }
    }

    #[test]
    fn describes_older_files_by_their_name() {
        let folder = TempFolder::new();
        folder.write("videos/Front_door_last30s_20260102_030405.mkv", b"x");
        folder.write("videos/Twin_20260102_030406.mkv", b"x");
        folder.write("videos/My_video.mp4", b"x");
        folder.write("videos/notes.txt", b"x");
        folder.write("videos/half.part", b"x");
        folder.write("screenshots/AABBCCDDEEFF_20260102_030407.png", b"x");
        folder.write("screenshots/001122334455_20260102_030408.png", b"x");
        let library = Library::new(folder.0.clone());
        let camera = |mac: &str, name: &str| (mac.to_string(), name.to_string());
        library.set_cameras(vec![
            camera("AABBCCDDEEFF", "Front door"),
            camera("111111111111", "Twin"),
            camera("222222222222", "Twin"),
        ]);
        let items = library.list(None);
        // My_video has no time in its name, so it is as new as the file.
        assert_eq!(items[0].name, "My_video.mp4");
        assert_eq!((items[0].mac.as_str(), items[0].camera.as_str()), ("", ""));
        let rest: Vec<_> = items[1..]
            .iter()
            .map(|i| (i.mac.as_str(), i.camera.as_str(), i.source))
            .collect();
        assert_eq!(
            rest,
            [
                ("001122334455", "001122334455", Source::Screenshot),
                ("AABBCCDDEEFF", "Front door", Source::Screenshot),
                ("", "Twin", Source::Recording),
                ("AABBCCDDEEFF", "Front door", Source::Replay),
            ]
        );
        assert_eq!(library.list(Some(Kind::Screenshot)).len(), 2);
        assert_eq!(library.bytes(), 5);
        let json = serde_json::to_value(&items[1]).unwrap();
        assert_eq!((&json["kind"], &json["source"]), (&"screenshot".into(), &"screenshot".into()));
        assert!(json["seconds"].is_null());
    }

    #[test]
    fn remembers_what_was_registered_and_measured() {
        let folder = TempFolder::new();
        let path = folder.write("videos/Porch_20260102_030405.mkv", sample_mkv());
        let picture = folder.0.join("screenshots/Porch_20260102_030406.png");
        image::RgbImage::new(64, 36).save(&picture).unwrap();
        folder.write("videos/Broken_20260102_030400.mkv", b"broken");
        let library = Library::new(folder.0.clone());
        library
            .register(&NewFile {
                path: &path,
                mac: "AABBCCDDEEFF",
                camera: "Porch ☀",
                source: Source::Sd,
                ts: Some(5_000_000_000_000),
            })
            .unwrap();
        let times = AtomicUsize::new(0);
        let changed = || {
            times.fetch_add(1, Ordering::SeqCst);
        };
        library.measure(changed);
        // The second time there is nothing left to do, not even for the
        // broken file, and nothing to tell the interface.
        library.measure(changed);
        assert_eq!(times.load(Ordering::SeqCst), 1);

        // A new copy reads the same from the file.
        let items = Library::new(folder.0.clone()).list(None);
        assert_eq!(items.len(), 3);
        let first = &items[0];
        assert_eq!((first.mac.as_str(), first.camera.as_str()), ("AABBCCDDEEFF", "Porch ☀"));
        assert_eq!((first.ts, first.source), (5_000_000_000_000, Source::Sd));
        assert!((first.seconds.unwrap() - 12.0).abs() < 0.3);
        assert_eq!((first.width, first.height), (Some(320), Some(180)));
        assert_eq!((items[1].width, items[1].height), (Some(64), Some(36)));
        assert_eq!((items[2].seconds, items[2].width), (None, None));

        // A file that changed is measured again.
        folder.write("videos/Broken_20260102_030400.mkv", sample_mkv());
        library.measure(changed);
        assert!(library.list(None)[2].seconds.is_some());
    }

    #[test]
    fn survives_a_damaged_index() {
        let folder = TempFolder::new();
        let path = folder.write("videos/Porch_20260102_030405.mkv", b"x");
        folder.write(INDEX, b"{ half");
        let library = Library::new(folder.0.clone());
        assert_eq!(library.list(None)[0].camera, "Porch");
        assert!(folder.0.join("library.damaged.json").exists());
        let file = NewFile {
            path: &path,
            mac: "M",
            camera: "C",
            source: Source::Recording,
            ts: None,
        };
        library.register(&file).unwrap();
        let item = &library.list(None)[0];
        assert_eq!((item.mac.as_str(), item.ts), ("M", local("20260102_030405")));
    }

    #[test]
    fn ids_only_reach_files_in_the_folder() {
        let folder = TempFolder::new();
        let outside = TempFolder::new();
        let secret = outside.write("videos/secret_20260102_030405.mp4", b"secret");
        let inside = folder.write("videos/Porch_20260102_030405.mp4", b"video");
        folder.write("top.mp4", b"video");
        let library = Library::new(folder.0.clone());
        let id = library.list(None)[0].id.clone();
        assert_eq!(library.find(&id).unwrap().path, inside);
        assert!(!id.contains("Porch"));
        let absolute = secret.display().to_string();
        for bad in [
            "",
            ".",
            "..",
            "Porch_20260102_030405.mp4",
            "videos/Porch_20260102_030405.mp4",
            r"..\top.mp4",
            "../top.mp4",
            r"C:\Windows\win.ini",
            r"\\?\C:\Windows\win.ini",
            r"\\server\share\a.mp4",
            &absolute,
            &id.to_uppercase(),
            &format!("{id}/"),
            &id[..31],
        ] {
            assert!(library.find(bad).is_none(), "{bad}");
            assert!(library.export(bad, 0.0, 1.0).is_err());
            let ids = [bad.to_string()];
            assert!(library.delete(&ids, |_| panic!("deletes {bad}")).is_err());
        }
        let file = NewFile {
            path: &secret,
            mac: "",
            camera: "",
            source: Source::Recording,
            ts: None,
        };
        assert!(library.register(&file).is_err());
    }

    #[test]
    fn links_are_not_followed() {
        let folder = TempFolder::new();
        let outside = TempFolder::new();
        let secret = outside.write("videos/secret_20260102_030405.mp4", b"secret");
        let library = Library::new(folder.0.clone());

        // A junction needs no special rights, unlike a symbolic link.
        std::fs::remove_dir(folder.0.join("videos")).unwrap();
        #[cfg(unix)]
        symlink_file(outside.0.join("videos"), folder.0.join("videos")).unwrap();
        #[cfg(windows)]
        let made = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(folder.0.join("videos"))
            .arg(outside.0.join("videos"))
            .output()
            .unwrap();
        #[cfg(windows)]
        assert!(made.status.success());
        assert!(folder.0.join("videos/secret_20260102_030405.mp4").exists());
        assert!(library.list(None).is_empty());
        assert!(library.find(&id_of("videos/secret_20260102_030405.mp4")).is_none());
        #[cfg(unix)]
        std::fs::remove_file(folder.0.join("videos")).unwrap();
        #[cfg(windows)]
        std::fs::remove_dir(folder.0.join("videos")).unwrap();
        assert!(secret.exists());

        std::fs::create_dir(folder.0.join("videos")).unwrap();
        if symlink_file(&secret, folder.0.join("videos/link_20260102_030405.mp4")).is_ok() {
            assert!(library.list(None).is_empty());
        }
    }

    /// Elsewhere only the app's own recordings are known, see `platform`.
    #[cfg(windows)]
    #[test]
    fn leaves_out_a_file_that_is_being_written() {
        let folder = TempFolder::new();
        let path = folder.write("videos/Porch_20260102_030405.mkv", b"x");
        let library = Library::new(folder.0.clone());
        let id = library.list(None)[0].id.clone();
        let writer = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        assert!(library.list(None).is_empty() && library.find(&id).is_none());
        let ids = [id];
        assert!(library.delete(&ids, |_| panic!("deletes a recording")).is_err());
        drop(writer);
        let reader = std::fs::File::open(&path).unwrap();
        assert_eq!(library.list(None).len(), 1);
        drop(reader);
    }

    #[test]
    fn deletes_the_chosen_files_only() {
        let folder = TempFolder::new();
        let first = folder.write("videos/A_20260102_030405.mp4", b"x");
        let second = folder.write("videos/B_20260102_030406.mp4", b"x");
        let library = Library::new(folder.0.clone());
        for path in [&first, &second] {
            let file = NewFile {
                path,
                mac: "M",
                camera: "C",
                source: Source::Recording,
                ts: None,
            };
            library.register(&file).unwrap();
        }
        // The oldest is last.
        let ids = [library.list(None)[1].id.clone(), "unknown".to_string()];
        let remove = |paths: &[PathBuf]| {
            assert_eq!(paths, [first.clone()]);
            std::fs::remove_file(&paths[0]).map_err(|e| e.to_string())
        };
        library.delete(&ids, remove).unwrap();
        assert_eq!(library.list(None).len(), 1);
        assert_eq!(load(&folder.0).files.len(), 1);
        assert!(second.exists());
    }

    #[test]
    fn exports_a_clip() {
        let folder = TempFolder::new();
        folder.write("videos/Front_door_20260102_030405.mkv", sample_mkv());
        folder.write("screenshots/Front_door_20260102_030405.png", b"x");
        let library = Library::new(folder.0.clone());
        let id = library.list(Some(Kind::Video))[0].id.clone();

        let clip = library.export(&id, 3.0, 8.0).unwrap();
        assert_eq!(clip, folder.0.join("videos/Front_door_clip_20260102_030408.mp4"));
        let made = media::probe(&clip).unwrap();
        assert_eq!(made.audio.as_deref(), Some("aac"));
        let seconds = made.seconds.unwrap();
        assert!((4.9..=7.2).contains(&seconds), "{seconds} seconds");
        // Five seconds at 10 fps, give or take the key frame before it.
        let frames = count_frames(&clip);
        assert!((49..=71).contains(&frames), "{frames} frames");
        let item = &library.list(Some(Kind::Video))[0];
        assert_eq!((item.camera.as_str(), item.source), ("Front door", Source::Clip));
        assert_eq!(item.ts, local("20260102_030408"));

        // Past the end stops at the end, and the name is not used twice.
        let again = library.export(&id, 3.0, 500.0).unwrap();
        assert!(again.ends_with("Front_door_clip_20260102_030408-2.mp4"));
        for (from, to) in [(5.0, 5.0), (8.0, 3.0), (-1.0, 3.0), (50.0, 60.0), (f64::NAN, 3.0)] {
            assert!(library.export(&id, from, to).is_err(), "{from} to {to}");
        }
        let picture = library.list(Some(Kind::Screenshot))[0].id.clone();
        assert!(library.export(&picture, 0.0, 1.0).is_err());
    }
}
