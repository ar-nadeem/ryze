//! What the app costs the computer: processor and memory for the app and every
//! process it started, and the space left for recordings.

use crate::live::lock;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use crate::platform::processes;
use std::path::Path;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

/// The first reading has nothing to compare with, so it takes this long.
const FIRST_SAMPLE: Duration = Duration::from_millis(200);

#[derive(Clone, Serialize)]
pub struct Stats<S> {
    /// Share of the whole computer, as Task Manager shows it.
    pub cpu_percent: f64,
    pub memory_mb: f64,
    pub disk_free_gb: Option<f64>,
    pub library_bytes: u64,
    pub streams: S,
}

/// A process id can be used again, so the start time is part of the identity.
type ProcessKey = (u32, u64);

struct Sample {
    at: Instant,
    /// Processor time used so far, in units of 100 ns.
    used: HashMap<ProcessKey, u64>,
    memory: u64,
}

/// Remembers the last reading, because processor use is a difference.
#[derive(Default)]
pub struct Sampler(Mutex<Option<Sample>>);

impl Sampler {
    /// Processor use since the last call in percent, and memory in bytes.
    fn read(&self) -> (f64, u64) {
        let mut last = lock(&self.0);
        let before = last.take().unwrap_or_else(|| {
            let first = sample();
            thread::sleep(FIRST_SAMPLE);
            first
        });
        let now = sample();
        let reading = (cpu_percent(&before, &now), now.memory);
        *last = Some(now);
        reading
    }

    /// `folder` is the recordings folder; `streams` is passed through.
    pub fn stats<S: Serialize>(&self, folder: &Path, library_bytes: u64, streams: S) -> Stats<S> {
        let (cpu_percent, memory) = self.read();
        Stats {
            cpu_percent: (cpu_percent * 10.0).round() / 10.0,
            memory_mb: (memory as f64 / 1_048_576.0).round(),
            disk_free_gb: disk_free(folder)
                .map(|bytes| (bytes as f64 / 1_073_741_824.0 * 10.0).round() / 10.0),
            library_bytes,
            streams,
        }
    }
}

fn cpu_percent(before: &Sample, now: &Sample) -> f64 {
    let used: u64 = now
        .used
        .iter()
        // A process that is new since the last reading started from zero.
        .map(|(key, used)| used.saturating_sub(before.used.get(key).copied().unwrap_or(0)))
        .sum();
    let elapsed = now.at.duration_since(before.at).as_secs_f64();
    let cores = thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    if elapsed <= 0.0 {
        return 0.0;
    }
    (used as f64 / 1e7 / elapsed / cores * 100.0).clamp(0.0, 100.0)
}

fn sample() -> Sample {
    let mut sample = Sample {
        at: Instant::now(),
        used: HashMap::new(),
        memory: 0,
    };
    for pid in family(std::process::id(), &processes::all(), processes::started) {
        if let Some(usage) = processes::usage(pid) {
            sample.used.insert((pid, usage.started), usage.cpu);
            sample.memory += usage.memory;
        }
    }
    sample
}

/// `root` and everything it started, from (pid, parent pid) pairs. A parent id
/// may belong to a newer process than the real parent, so a child must not be
/// older than its parent.
fn family(
    root: u32,
    processes: &[(u32, u32)],
    started: impl Fn(u32) -> Option<u64>,
) -> HashSet<u32> {
    let mut found = HashSet::from([root]);
    let mut queue = vec![root];
    while let Some(parent) = queue.pop() {
        let parent_started = started(parent);
        for &(pid, _) in processes.iter().filter(|(_, p)| *p == parent) {
            if pid != 0 && started(pid) >= parent_started && found.insert(pid) {
                queue.push(pid);
            }
        }
    }
    found
}

/// Bytes free for this user on the drive that holds `folder`.
pub fn disk_free(folder: &Path) -> Option<u64> {
    // The folder may not exist yet, so ask about the nearest one that does.
    let existing = folder.ancestors().find(|p| p.is_dir())?;
    processes::free_bytes(existing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn family_follows_children_and_skips_reused_ids() {
        let processes = [(10, 1), (11, 10), (12, 11), (13, 10), (20, 2), (0, 10)];
        // 13 is older than 10, so 10 can't have started it.
        let started = |pid| Some(if pid == 13 { 1 } else { u64::from(pid) });
        let found = family(10, &processes, started);
        assert_eq!(found, HashSet::from([10, 11, 12]));
    }

    #[test]
    fn cpu_is_a_share_of_the_whole_computer() {
        let cores = thread::available_parallelism().unwrap().get() as u64;
        let start = Instant::now();
        let sample = |seconds, used: &[(ProcessKey, u64)]| Sample {
            at: start + Duration::from_secs(seconds),
            used: used.iter().copied().collect(),
            memory: 0,
        };
        let before = sample(0, &[((1, 1), 50_000_000), ((2, 1), 90_000_000)]);
        // Process 1 used all cores for one of two seconds; 2 was replaced.
        let now = sample(2, &[((1, 1), 50_000_000 + cores * 10_000_000), ((2, 7), 0)]);
        assert!((cpu_percent(&before, &now) - 50.0).abs() < 0.001);
        assert_eq!(cpu_percent(&now, &now), 0.0);
    }

    #[test]
    fn counts_this_process_and_its_children() {
        let mut child = Command::new(if cfg!(windows) { "cmd.exe" } else { "sh" })
            .args(if cfg!(windows) { ["/d", "/c", "pause"] } else { ["-c", "sleep 9; :", "sh"] })
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let found = family(std::process::id(), &processes::all(), processes::started);
        let child_memory = processes::usage(child.id()).unwrap().memory;
        let _ = child.kill();
        let _ = child.wait();
        assert!(found.contains(&child.id()));
        assert!(child_memory > 0);

        let sampler = Sampler::default();
        sampler.read();
        let busy = Instant::now();
        while busy.elapsed() < Duration::from_millis(150) {
            std::hint::spin_loop();
        }
        let stats = sampler.stats(&std::env::temp_dir(), 7, ["stream"]);
        assert!(stats.cpu_percent > 0.0 && stats.cpu_percent <= 100.0);
        assert!(stats.memory_mb > 0.0);
        assert!(stats.disk_free_gb.unwrap() > 0.0);
        let json = serde_json::to_value(&stats).unwrap();
        assert_eq!(json["library_bytes"], 7);
        assert_eq!(json["streams"][0], "stream");
    }

    #[test]
    fn free_space_works_for_a_folder_that_does_not_exist_yet() {
        assert!(disk_free(&std::env::temp_dir().join("no/such/folder")).unwrap() > 0);
        assert_eq!(disk_free(Path::new("")), None);
    }
}
