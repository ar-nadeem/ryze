//! Keeps the recordings folder within the limits the user chose, by moving
//! the oldest files to the trash. Off unless a limit is set.

use crate::settings::{self, Storage};
use crate::platform::{self, is_free};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Emitter};

const EVERY: Duration = Duration::from_secs(60 * 60);
/// A file changed this recently may still be in the making.
const SETTLED: Duration = Duration::from_secs(5 * 60);
const FOLDERS: [(&str, &[&str]); 2] = [("videos", &["mkv", "mp4"]), ("screenshots", &["png"])];

#[derive(Clone, Debug)]
struct Candidate {
    path: PathBuf,
    bytes: u64,
    /// When it was made or last changed, whichever is later.
    at: SystemTime,
    busy: bool,
}

/// The time in a name made by `capture_path`, such as
/// `Front_Door_20260131_235959.mkv`, or the same with -2, -3 and so on added
/// because the name was taken. None for any other name.
fn captured_at(name: &str, extensions: &[&str]) -> Option<SystemTime> {
    let (stem, extension) = name.rsplit_once('.')?;
    if !extensions.contains(&extension) {
        return None;
    }
    let stem = match stem.rsplit_once('-') {
        Some((rest, number)) if number.parse::<u32>().is_ok_and(|n| n >= 2) => rest,
        _ => stem,
    };
    let split = stem.len().checked_sub("_20260131_235959".len())?;
    let (camera, stamp) = (stem.get(..split)?, stem.get(split..)?);
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if camera.is_empty() || !camera.chars().all(plain) {
        return None;
    }
    let digits = |c: (usize, char)| c.1.is_ascii_digit() || (matches!(c.0, 0 | 9) && c.1 == '_');
    if !stamp.char_indices().all(digits) {
        return None;
    }
    let time = chrono::NaiveDateTime::parse_from_str(stamp, "_%Y%m%d_%H%M%S").ok()?;
    Some(time.and_local_timezone(chrono::Local).earliest()?.into())
}

/// Chooses what to remove: everything too old, then the oldest until the rest
/// fits. Busy files count towards the size but are never chosen.
fn select(mut files: Vec<Candidate>, policy: &Storage, now: SystemTime) -> Vec<PathBuf> {
    files.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.path.cmp(&b.path)));
    let limit = match policy.limit_gb {
        0 => u64::MAX,
        gb => u64::from(gb) << 30,
    };
    let keep = Duration::from_secs(u64::from(policy.keep_days) * 24 * 60 * 60);
    let mut total: u64 = files.iter().map(|f| f.bytes).sum();
    let mut chosen = Vec::new();
    for file in files.into_iter().filter(|f| !f.busy) {
        let age = now.duration_since(file.at).unwrap_or_default();
        let expired = policy.keep_days > 0 && age > keep;
        if expired || total > limit {
            total -= file.bytes;
            chosen.push(file.path);
        }
    }
    chosen
}

fn candidates(root: &Path, in_use: &[PathBuf], now: SystemTime) -> Vec<Candidate> {
    let mut found = Vec::new();
    for (folder, extensions) in FOLDERS {
        let entries = std::fs::read_dir(root.join(folder)).into_iter().flatten();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let made = name.to_str().and_then(|name| captured_at(name, extensions));
            // Links are not files here, so nothing outside the folder is reached.
            let (Some(made), true) = (made, entry.file_type().is_ok_and(|t| t.is_file())) else {
                continue;
            };
            let path = entry.path();
            // Ask the file itself, see ReplayBuffer::segments.
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            let at = meta.modified().map_or(made, |changed| changed.max(made));
            let settled = now.duration_since(at).is_ok_and(|age| age > SETTLED);
            found.push(Candidate {
                busy: !settled || in_use.contains(&path),
                bytes: meta.len(),
                path,
                at,
            });
        }
    }
    found
}

/// Applies the policy once and returns how many files were moved.
fn run(
    root: &Path,
    policy: &Storage,
    in_use: &[PathBuf],
    recycle: impl Fn(&[PathBuf]) -> Result<(), String>,
) -> Result<usize, String> {
    if *policy == Storage::default() {
        return Ok(0);
    }
    let now = SystemTime::now();
    let mut chosen = select(candidates(root, in_use, now), policy, now);
    chosen.retain(|path| is_free(path));
    // One at a time, so a file that will not move does not hold up the rest.
    let (mut moved, mut failure) = (0, None);
    for path in &chosen {
        match recycle(std::slice::from_ref(path)) {
            Ok(()) => moved += 1,
            Err(err) => failure = Some(err),
        }
    }
    match failure {
        Some(err) if moved == 0 => Err(err),
        _ => Ok(moved),
    }
}

/// Checks a minute after the start and then every hour. `in_use` lists the
/// recordings being written at that moment.
pub fn spawn(app: AppHandle, in_use: impl Fn() -> Vec<PathBuf> + Send + 'static) {
    thread::spawn(move || {
        let mut complained = false;
        thread::sleep(Duration::from_secs(60));
        loop {
            let policy = settings::current().storage;
            let result = settings::recordings_folder()
                .and_then(|root| run(&root, &policy, &in_use(), platform::recycle));
            match result {
                Ok(0) => {}
                Ok(_) => {
                    let _ = app.emit("library", ());
                }
                // Once is enough: the next hour will probably fail the same way.
                Err(err) if !complained => {
                    complained = true;
                    crate::notify(&app, "error", "Could not clean up old recordings", err);
                }
                Err(_) => {}
            }
            thread::sleep(EVERY);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;
    use std::cell::RefCell;

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);
    const GB: u64 = 1 << 30;

    fn now() -> SystemTime {
        SystemTime::UNIX_EPOCH + DAY * 20_000
    }

    fn file(name: &str, gb: u64, days_old: u32) -> Candidate {
        Candidate {
            path: PathBuf::from(name),
            bytes: gb * GB,
            at: now() - DAY * days_old,
            busy: false,
        }
    }

    fn chosen(files: Vec<Candidate>, limit_gb: u32, keep_days: u32) -> Vec<String> {
        let policy = Storage {
            limit_gb,
            keep_days,
        };
        let paths = select(files, &policy, now());
        paths.iter().map(|p| p.display().to_string()).collect()
    }

    #[test]
    fn only_names_this_app_makes_are_recognised() {
        let videos = FOLDERS[0].1;
        for name in [
            "Front_Door_20260131_235959.mkv",
            "Cam_last30s_20260131_000000.mp4",
            "Cam_clip_20260131_000000-12.mp4",
        ] {
            assert!(captured_at(name, videos).is_some(), "{name}");
        }
        assert!(captured_at("AABBCCDDEEFF_20260131_120000.png", FOLDERS[1].1).is_some());
        for name in [
            "holiday.mkv",
            "_20260131_120000.mkv",
            "Front Door_20260131_120000.mkv",
            "Cam_20260231_120000.mkv",
            "Cam_20260131_126000.mkv",
            "Cam_20260131-120000.mkv",
            "Cam_20260131_120000 (1).mkv",
            "Cam_20260131_120000.avi",
            "Cam_20260131_120000.part",
            "Cam_20260131_120000-1.mp4",
            "Cam_20260131_120000-copy.mp4",
            "Cam_20260131_120000.mkv.txt",
            "Cam_20260131_120000mkv",
            "Câm_20260131_120000.mkv",
            "é20260131_120000.mkv",
            "",
        ] {
            assert!(captured_at(name, videos).is_none(), "{name}");
        }
    }

    #[test]
    fn nothing_is_chosen_when_both_rules_are_off() {
        assert!(chosen(vec![file("a", 5000, 4000)], 0, 0).is_empty());
    }

    #[test]
    fn old_files_go_whatever_the_size() {
        let files = vec![file("new", 1, 1), file("old", 1, 31), file("edge", 1, 30)];
        assert_eq!(chosen(files, 0, 30), ["old"]);
    }

    #[test]
    fn the_oldest_go_until_the_rest_fits() {
        let files = vec![file("c", 4, 1), file("a", 4, 3), file("b", 4, 2)];
        assert_eq!(chosen(files.clone(), 8, 0), ["a"]);
        assert_eq!(chosen(files.clone(), 7, 0), ["a", "b"]);
        assert!(chosen(files.clone(), 12, 0).is_empty());
        // Files removed for their age count towards the size rule.
        assert_eq!(chosen(files, 8, 2), ["a"]);
    }

    #[test]
    fn a_busy_file_is_never_chosen() {
        let mut busy = file("busy", 10, 99);
        busy.busy = true;
        assert_eq!(chosen(vec![busy, file("a", 1, 2)], 5, 30), ["a"]);
    }

    #[test]
    fn a_run_moves_only_settled_files_of_this_app() {
        let root = std::env::temp_dir().join(format!("ryze-test-{}", uuid::Uuid::new_v4()));
        let videos = root.join("videos");
        std::fs::create_dir_all(&videos).unwrap();
        let make = |name: &str, old: bool| {
            let path = videos.join(name);
            std::fs::write(&path, "x").unwrap();
            let age = if old { DAY * 400 } else { Duration::ZERO };
            let file = OpenOptions::new().write(true).open(&path).unwrap();
            file.set_modified(SystemTime::now() - age).unwrap();
            path
        };
        let old = make("Cam_20200101_120000.mkv", true);
        let recording = make("Cam_20200101_130000.mkv", true);
        let opened = make("Cam_20200101_140000.mkv", true);
        make("Cam_20200101_150000.mkv", false);
        make("wedding.mkv", true);
        // Only Windows knows that somebody is reading a file.
        #[cfg(windows)]
        let _reader = std::fs::File::open(&opened).unwrap();
        #[cfg(unix)]
        std::fs::remove_file(&opened).unwrap();

        let moved = RefCell::new(Vec::new());
        let recycle = |paths: &[PathBuf]| {
            moved.borrow_mut().extend_from_slice(paths);
            Ok(())
        };
        let policy = Storage {
            limit_gb: 0,
            keep_days: 30,
        };
        let count = run(&root, &policy, &[recording], recycle).unwrap();
        assert_eq!(count, 1);
        assert_eq!(*moved.borrow(), [old]);
        assert_eq!(run(&root, &Storage::default(), &[], recycle), Ok(0));
        #[cfg(windows)]
        drop(_reader);
        std::fs::remove_dir_all(root).unwrap();
    }
}
