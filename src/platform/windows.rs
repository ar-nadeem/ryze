//! Windows.

use std::fs::OpenOptions;
use std::io::ErrorKind;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

#[path = "dialogs.rs"]
mod dialogs;

#[path = "toasts.rs"]
mod toasts;

pub use toasts::show_toast;
pub use dialogs::{pick_folder, recycle};
pub use job::adopt;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BELOW_NORMAL_PRIORITY: u32 = 0x4000;

pub trait Quiet {
    /// Runs without a console window.
    fn quiet(&mut self) -> &mut Self;
    /// The same, and behind whatever else the computer is doing.
    fn in_background(&mut self) -> &mut Self;
}

impl Quiet for Command {
    fn quiet(&mut self) -> &mut Self {
        self.creation_flags(CREATE_NO_WINDOW)
    }

    fn in_background(&mut self) -> &mut Self {
        self.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY)
    }
}

/// The page's own address. No other page may read media.
pub const APP_ORIGIN: &str = "http://tauri.localhost";

// ---- Files -----------------------------------------------------------------

/// The user's own folder is closed to others already.
pub(super) fn create_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes)
}

/// Whether some program, such as a recording, still has the file open for
/// writing: reading without sharing it with writers fails in that case.
pub fn being_written(path: &Path) -> bool {
    const SHARE_READ_AND_DELETE: u32 = 1 | 4;
    const SHARING_VIOLATION: i32 = 32;
    let opened = OpenOptions::new().read(true).share_mode(SHARE_READ_AND_DELETE).open(path);
    opened.is_err_and(|e| e.raw_os_error() == Some(SHARING_VIOLATION))
}

/// Whether nobody has the file open. Asking for it exclusively fails while
/// ffmpeg is writing it or a player is reading it.
pub fn is_free(path: &Path) -> bool {
    OpenOptions::new().read(true).share_mode(0).open(path).is_ok()
}

pub fn open_folder(path: &Path) -> Result<(), String> {
    let mut explorer = Command::new("explorer.exe");
    explorer.arg(path);
    super::launch(explorer)
}

/// Shows a file in its folder.
pub fn reveal(path: &Path) -> Result<(), String> {
    // Explorer wants the quotes around the path only. A path has none itself.
    let mut explorer = Command::new("explorer.exe");
    explorer.raw_arg(format!("/select,\"{}\"", path.display()));
    super::launch(explorer)
}

// ---- Starting at sign-in ---------------------------------------------------

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "Ryze";
/// From before the app was renamed.
const OLD_RUN_VALUE: &str = "WyzeViewer";

/// `None` stops starting at sign-in.
pub fn set_autostart(arguments: Option<&str>) -> std::io::Result<()> {
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN_KEY)?;
    let _ = key.delete_value(OLD_RUN_VALUE);
    if let Some(arguments) = arguments {
        return key.set_value(RUN_VALUE, &run_command(&std::env::current_exe()?, arguments));
    }
    match key.delete_value(RUN_VALUE) {
        Err(err) if err.kind() != ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

fn run_command(exe: &Path, arguments: &str) -> String {
    format!("\"{}\" {arguments}", exe.display()).trim_end().to_string()
}

#[cfg(test)]
#[test]
fn run_command_quotes_the_path() {
    let exe = Path::new(r"C:\My Apps\ryze.exe");
    assert_eq!(run_command(exe, ""), r#""C:\My Apps\ryze.exe""#);
    assert_eq!(run_command(exe, "--minimized"), r#""C:\My Apps\ryze.exe" --minimized"#);
}

// ---- The link of older versions --------------------------------------------

/// Until 0.3.1 signing in went through the browser, which came back with a
/// `wyze://` link. Removes that link, unless it belongs to another program.
pub fn forget_link() {
    const LINK: &str = r"Software\Classes\wyze";
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let command = user.open_subkey(format!(r"{LINK}\shell\open\command")).and_then(|key| key.get_value::<String, _>(""));
    if command.is_ok_and(|command| is_our_link(&command))
        && let Err(err) = user.delete_subkey_all(LINK)
    {
        eprintln!("failed to remove the old link: {err}");
    }
}

fn is_our_link(command: &str) -> bool {
    command.to_lowercase().ends_with(r#"\ryze.exe" --oauth-callback "%1""#)
}

#[cfg(test)]
#[test]
fn only_our_own_link_is_removed() {
    assert!(is_our_link(r#""C:\My Apps\Ryze.exe" --oauth-callback "%1""#));
    assert!(!is_our_link(r#""C:\Other\wyze.exe" "%1""#));
    assert!(!is_our_link(r#""C:\Other\notryze.exe" --oauth-callback "%1""#));
    assert!(!is_our_link(""));
}

// ---- Processes -------------------------------------------------------------

/// Windows ends every process in this job when the app goes away, however
/// that happens, so no ffmpeg is left running.
mod job {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use std::sync::OnceLock;

    /// JOBOBJECT_EXTENDED_LIMIT_INFORMATION; only `limit_flags` is used.
    #[repr(C)]
    #[derive(Default)]
    struct ExtendedLimits {
        times: [i64; 2],
        limit_flags: u32,
        working_set: [usize; 2],
        active_processes: u32,
        affinity: usize,
        classes: [u32; 2],
        io: [u64; 6],
        memory: [usize; 4],
    }

    const EXTENDED_LIMIT_INFORMATION: i32 = 9;
    const KILL_ON_JOB_CLOSE: u32 = 0x2000;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> *mut c_void;
        fn SetInformationJobObject(
            job: *mut c_void,
            class: i32,
            info: *const c_void,
            size: u32,
        ) -> i32;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
    }

    pub fn adopt(child: &Child) {
        static JOB: OnceLock<usize> = OnceLock::new();
        let job = *JOB.get_or_init(|| {
            let limits = ExtendedLimits {
                limit_flags: KILL_ON_JOB_CLOSE,
                ..Default::default()
            };
            // SAFETY: null arguments are allowed, and `limits` has the layout
            // and size Windows expects. The handle stays open on purpose.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                SetInformationJobObject(
                    job,
                    EXTENDED_LIMIT_INFORMATION,
                    (&raw const limits).cast(),
                    size_of::<ExtendedLimits>() as u32,
                );
                job as usize
            }
        });
        // SAFETY: both handles are open. If this fails the child is still
        // stopped on a normal exit.
        unsafe { AssignProcessToJobObject(job as *mut c_void, child.as_raw_handle()) };
    }

    #[cfg(test)]
    #[test]
    fn limits_match_the_windows_layout() {
        assert_eq!(size_of::<ExtendedLimits>(), 144);
    }
}

/// What processes cost.
pub mod processes {
    use std::ffi::c_void;

    type Handle = *mut c_void;

    const SNAP_PROCESS: u32 = 2;
    const QUERY_LIMITED_INFORMATION: u32 = 0x1000;

    /// PROCESSENTRY32W.
    #[repr(C)]
    struct ProcessEntry {
        size: u32,
        usage: u32,
        pid: u32,
        heap: usize,
        module: u32,
        threads: u32,
        parent: u32,
        priority: i32,
        flags: u32,
        file: [u16; 260],
    }

    /// PROCESS_MEMORY_COUNTERS_EX.
    #[repr(C)]
    #[derive(Default)]
    struct MemoryCounters {
        size: u32,
        page_faults: u32,
        peak_working_set: usize,
        working_set: usize,
        pools: [usize; 4],
        page_file: usize,
        peak_page_file: usize,
        private: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
        fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry) -> i32;
        fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        fn CloseHandle(handle: Handle) -> i32;
        /// FILETIME is two u32 values, low one first: a u64 on x64 and ARM64.
        fn GetProcessTimes(
            process: Handle,
            created: *mut u64,
            exited: *mut u64,
            kernel: *mut u64,
            user: *mut u64,
        ) -> i32;
        fn K32GetProcessMemoryInfo(
            process: Handle,
            counters: *mut MemoryCounters,
            size: u32,
        ) -> i32;
        fn GetDiskFreeSpaceExW(
            folder: *const u16,
            free_for_user: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }

    struct Owned(Handle);

    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: the handle is open and owned by this value.
            unsafe { CloseHandle(self.0) };
        }
    }

    pub struct Usage {
        pub started: u64,
        pub cpu: u64,
        pub memory: u64,
    }

    /// Every process as (pid, parent pid).
    pub fn all() -> Vec<(u32, u32)> {
        let mut found = Vec::new();
        // SAFETY: `entry` has the layout and size Windows expects, and zeros
        // are valid for all its fields.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(SNAP_PROCESS, 0);
            if snapshot as isize == -1 {
                return found;
            }
            let snapshot = Owned(snapshot);
            let mut entry: ProcessEntry = std::mem::zeroed();
            entry.size = size_of::<ProcessEntry>() as u32;
            let mut more = Process32FirstW(snapshot.0, &mut entry);
            while more != 0 {
                found.push((entry.pid, entry.parent));
                more = Process32NextW(snapshot.0, &mut entry);
            }
        }
        found
    }

    fn open(pid: u32) -> Option<Owned> {
        // SAFETY: a plain call; null means the process is gone or protected.
        let handle = unsafe { OpenProcess(QUERY_LIMITED_INFORMATION, 0, pid) };
        (!handle.is_null()).then_some(Owned(handle))
    }

    /// (start time, processor time used), both in units of 100 ns.
    fn times(process: &Owned) -> Option<(u64, u64)> {
        let (mut created, mut exited, mut kernel, mut user) = (0, 0, 0, 0);
        // SAFETY: the handle is open and all four pointers are valid.
        let ok = unsafe {
            GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user)
        };
        (ok != 0).then_some((created, kernel + user))
    }

    pub fn started(pid: u32) -> Option<u64> {
        times(&open(pid)?).map(|(created, _)| created)
    }

    pub fn usage(pid: u32) -> Option<Usage> {
        let process = open(pid)?;
        let (started, cpu) = times(&process)?;
        let mut counters = MemoryCounters::default();
        let size = size_of::<MemoryCounters>() as u32;
        counters.size = size;
        // SAFETY: the handle is open and `counters` is as large as `size` says.
        let ok = unsafe { K32GetProcessMemoryInfo(process.0, &mut counters, size) };
        // Private memory: pages the processes share would count many times.
        let memory = if ok != 0 { counters.private as u64 } else { 0 };
        Some(Usage {
            started,
            cpu,
            memory,
        })
    }

    pub fn free_bytes(folder: &std::path::Path) -> Option<u64> {
        use std::os::windows::ffi::OsStrExt;
        let folder: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
        ask(&folder)
    }

    fn ask(folder: &[u16]) -> Option<u64> {
        let (mut free, mut total, mut all_free) = (0, 0, 0);
        // SAFETY: `folder` ends in a zero and the pointers are valid.
        let ok =
            unsafe { GetDiskFreeSpaceExW(folder.as_ptr(), &mut free, &mut total, &mut all_free) };
        (ok != 0).then_some(free)
    }

    #[cfg(test)]
    #[test]
    fn structs_match_the_windows_layout() {
        assert_eq!(size_of::<ProcessEntry>(), 568);
        assert_eq!(size_of::<MemoryCounters>(), 80);
    }
}

// ---- Secrets ---------------------------------------------------------------

/// Windows' per-user encryption.
pub mod secret {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};

    #[repr(C)]
    struct Blob {
        len: u32,
        data: *mut u8,
    }

    type Crypt = unsafe extern "system" fn(
        *const Blob,
        *const c_void,
        *const Blob,
        *const c_void,
        *const c_void,
        u32,
        *mut Blob,
    ) -> i32;

    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            input: *const Blob,
            description: *const c_void,
            entropy: *const Blob,
            reserved: *const c_void,
            prompt: *const c_void,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
        fn CryptUnprotectData(
            input: *const Blob,
            description: *const c_void,
            entropy: *const Blob,
            reserved: *const c_void,
            prompt: *const c_void,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }

    const NO_PROMPTS: u32 = 1;

    fn run(crypt: Crypt, bytes: &[u8]) -> Option<Vec<u8>> {
        let input = Blob {
            len: u32::try_from(bytes.len()).ok()?,
            data: bytes.as_ptr().cast_mut(),
        };
        let mut output = Blob { len: 0, data: null_mut() };
        // SAFETY: the input outlives the call and is only read. On success
        // Windows returns a buffer of `len` bytes, which is copied and freed.
        unsafe {
            if crypt(&input, null(), null(), null(), null(), NO_PROMPTS, &mut output) == 0
                || output.data.is_null()
            {
                return None;
            }
            let bytes = std::slice::from_raw_parts(output.data, output.len as usize).to_vec();
            LocalFree(output.data.cast());
            Some(bytes)
        }
    }

    pub fn protect(bytes: &[u8]) -> Option<Vec<u8>> {
        run(CryptProtectData, bytes)
    }

    pub fn unprotect(bytes: &[u8]) -> Option<Vec<u8>> {
        run(CryptUnprotectData, bytes)
    }
}
