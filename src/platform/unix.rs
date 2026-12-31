//! macOS and Linux.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const MAC: bool = cfg!(target_os = "macos");

pub trait Quiet {
    /// Runs without a console window.
    fn quiet(&mut self) -> &mut Self;
    /// The same, and behind whatever else the computer is doing.
    fn in_background(&mut self) -> &mut Self;
}

impl Quiet for Command {
    fn quiet(&mut self) -> &mut Self {
        self
    }

    fn in_background(&mut self) -> &mut Self {
        use std::os::unix::process::CommandExt;
        // SAFETY: setpriority may be called between fork and exec.
        unsafe {
            self.pre_exec(|| {
                libc::setpriority(libc::PRIO_PROCESS, 0, 10);
                Ok(())
            })
        }
    }
}

/// The page's own address. No other page may read media.
pub const APP_ORIGIN: &str = "tauri://localhost";

/// Nothing to do: helpers read from a pipe that closes when the app goes away,
/// or work on one file and end soon.
pub fn adopt(_: &Child) {}

// ---- Files -----------------------------------------------------------------

pub(super) fn create_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?.write_all(bytes)
}

/// Whether a recording is still being written. Nothing locks files here, but a
/// recording in progress has only just changed.
pub fn being_written(path: &Path) -> bool {
    crate::live::recording_to(path)
}

pub fn is_free(path: &Path) -> bool {
    let changed = std::fs::metadata(path).and_then(|m| m.modified());
    let age = changed.ok().and_then(|at| at.elapsed().ok());
    !being_written(path) && age.is_some_and(|age| age > Duration::from_secs(10))
}

pub fn open_folder(path: &Path) -> Result<(), String> {
    let mut opener = Command::new(if MAC { "open" } else { "xdg-open" });
    opener.arg(path).stdout(Stdio::null()).stderr(Stdio::null());
    super::launch(opener)
}

/// Shows a file in its folder.
pub fn reveal(path: &Path) -> Result<(), String> {
    if MAC {
        let mut finder = Command::new("open");
        finder.arg("-R").arg(path);
        return super::launch(finder);
    }
    let link = tauri::Url::from_file_path(path).map_err(|()| "That file has no address".to_string())?;
    let shown = Command::new("dbus-send")
        .args(["--session", "--print-reply", "--dest=org.freedesktop.FileManager1", "/org/freedesktop/FileManager1"])
        .arg("org.freedesktop.FileManager1.ShowItems")
        .args([format!("array:string:{link}"), "string:".to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if shown.is_ok_and(|status| status.success()) {
        return Ok(());
    }
    open_folder(path.parent().unwrap_or(path))
}

/// Moves files to the trash.
pub fn recycle(paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    trash::delete_all(paths).map_err(|e| format!("The files could not be moved to the trash: {e}"))
}

/// Shows the folder dialog. None if it was cancelled.
pub fn pick_folder(window: &tauri::WebviewWindow, start: Option<&Path>) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let mut dialog = window.dialog().file().set_parent(window);
    if let Some(start) = start.filter(|folder| folder.is_dir()) {
        dialog = dialog.set_directory(start);
    }
    Ok(dialog.blocking_pick_folder().map(|folder| folder.to_string()))
}

/// Shows a notification. `sound` is up to the system on a Mac.
pub fn show_toast(app: &tauri::AppHandle, title: &str, body: &str, sound: bool) -> Result<(), String> {
    let mut note = notify_rust::Notification::new();
    note.appname("Ryze").summary(title).body(body);
    #[cfg(target_os = "macos")]
    {
        let _ = app;
        let _ = notify_rust::set_application(crate::IDENTIFIER);
        if sound {
            note.sound_name("default");
        }
        note.show().map(|_| ()).map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        note.icon("ryze").action("default", "Open");
        if !sound {
            note.hint(notify_rust::Hint::SuppressSound(true));
        }
        let shown = note.show().map_err(|e| e.to_string())?;
        let app = app.clone();
        std::thread::spawn(move || {
            shown.wait_for_action(|action| {
                if action == "default" {
                    crate::startup::show_window(&app);
                }
            });
        });
        Ok(())
    }
}

// ---- Starting at sign-in ---------------------------------------------------

/// The file to start this app with. An AppImage runs from a temporary folder.
fn app_file() -> std::io::Result<PathBuf> {
    std::env::var_os("APPIMAGE").map_or_else(std::env::current_exe, |image| Ok(image.into()))
}

fn home(folder: &str) -> std::io::Result<PathBuf> {
    dirs::home_dir().map(|home| home.join(folder)).ok_or_else(|| ErrorKind::NotFound.into())
}

/// `None` stops starting at sign-in.
pub fn set_autostart(arguments: Option<&str>) -> std::io::Result<()> {
    let path = if MAC {
        home("Library/LaunchAgents")?.join("io.github.ar-nadeem.ryze.plist")
    } else {
        dirs::config_dir().ok_or(ErrorKind::NotFound)?.join("autostart/ryze.desktop")
    };
    let Some(arguments) = arguments else {
        return match std::fs::remove_file(path) {
            Err(err) if err.kind() != ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        };
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let app = app_file()?;
    std::fs::write(path, if MAC { launch_agent(&app, arguments) } else { desktop_entry(&app, arguments, "") })
}

fn launch_agent(app: &Path, arguments: &str) -> String {
    let escape = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let app = app.to_string_lossy();
    let words = std::iter::once(&*app).chain(arguments.split_whitespace());
    let words: String = words.map(|word| format!("<string>{}</string>", escape(word))).collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\"><dict><key>Label</key><string>io.github.ar-nadeem.ryze</string>\
         <key>ProgramArguments</key><array>{words}</array><key>RunAtLoad</key><true/></dict></plist>\n"
    )
}

/// A desktop entry, whose format has its own rules for quoting.
fn desktop_entry(app: &Path, arguments: &str, more: &str) -> String {
    let mut quoted = String::new();
    for c in app.to_string_lossy().chars() {
        match c {
            '"' | '`' | '$' => quoted.extend(['\\', '\\', c]),
            '\\' => quoted.push_str("\\\\\\\\"),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    format!("[Desktop Entry]\nType=Application\nName=Ryze\nExec=\"{quoted}\" {arguments}\nTerminal=false\n{more}")
}

// ---- The link of older versions --------------------------------------------

/// Until 0.3.1 signing in went through the browser, which came back with a
/// `wyze://` link. This file made it open the app on Linux.
pub fn forget_link() {
    if let Some(data) = dirs::data_dir().filter(|_| !MAC) {
        let _ = std::fs::remove_file(data.join("applications/ryze-link.desktop"));
    }
}

// ---- Processes -------------------------------------------------------------

/// What processes cost.
pub mod processes {
    use std::path::Path;
    use std::sync::{Mutex, PoisonError};
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

    pub struct Usage {
        pub started: u64,
        /// Processor time in units of 100 ns.
        pub cpu: u64,
        pub memory: u64,
    }

    static SYSTEM: Mutex<Option<System>> = Mutex::new(None);

    fn with<T>(read: impl FnOnce(&mut System) -> T) -> Option<T> {
        let mut system = SYSTEM.lock().unwrap_or_else(PoisonError::into_inner);
        if system.is_none() {
            *system = System::new().ok();
        }
        system.as_mut().map(read)
    }

    /// Every process as (pid, parent pid).
    pub fn all() -> Vec<(u32, u32)> {
        with(|system| {
            let what = ProcessRefreshKind::nothing().with_cpu().with_memory().without_tasks();
            system.refresh_processes_specifics(ProcessesToUpdate::All, true, what);
            let pair = |(pid, process): (&Pid, &sysinfo::Process)| {
                (pid.as_u32(), process.parent().map_or(0, Pid::as_u32))
            };
            system.processes().iter().map(pair).collect()
        })
        .unwrap_or_default()
    }

    pub fn started(pid: u32) -> Option<u64> {
        with(|system| system.process(Pid::from_u32(pid)).map(sysinfo::Process::start_time))?
    }

    pub fn usage(pid: u32) -> Option<Usage> {
        with(|system| {
            let process = system.process(Pid::from_u32(pid))?;
            Some(Usage {
                started: process.start_time(),
                cpu: process.accumulated_cpu_time() * 10_000,
                memory: process.memory(),
            })
        })?
    }

    pub fn free_bytes(folder: &Path) -> Option<u64> {
        let disk = rustix::fs::statvfs(folder).ok()?;
        Some(disk.f_bavail * disk.f_frsize)
    }
}

// ---- Secrets ---------------------------------------------------------------

/// There is no encryption for a user here that works without asking them: the
/// file is only readable for this user instead, see `write_private`.
pub mod secret {
    pub fn protect(bytes: &[u8]) -> Option<Vec<u8>> {
        Some(bytes.to_vec())
    }

    pub fn unprotect(bytes: &[u8]) -> Option<Vec<u8>> {
        Some(bytes.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_survive_odd_paths() {
        let entry = desktop_entry(Path::new("/home/a b/100% $me.AppImage"), "--minimized", "");
        assert!(entry.contains("Exec=\"/home/a b/100%% \\\\$me.AppImage\" --minimized\n"), "{entry}");
        let agent = launch_agent(Path::new("/Applications/A & B.app/ryze"), "--minimized");
        assert!(agent.contains("<string>/Applications/A &amp; B.app/ryze</string><string>--minimized</string>"));
        assert!(!launch_agent(Path::new("/x"), "").contains("<string></string>"));
    }
}
