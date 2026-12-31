//! Windows shell features that need COM: the folder picker and the Recycle Bin.

use std::path::{Path, PathBuf};
use std::thread;
use windows::Win32::Foundation::{E_ABORT, ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{
    CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    FOF_ALLOWUNDO, FOF_NO_UI, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FOS_FORCEFILESYSTEM,
    FOS_PICKFOLDERS, FileOpenDialog, FileOperation, IFileOpenDialog, IFileOperation,
    IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem,
    SHCreateItemFromParsingName, SIGDN_FILESYSPATH, TSF_DELETE_RECYCLE_IF_POSSIBLE,
};
use windows::core::{HRESULT, HSTRING, PCWSTR, Ref, Result as WinResult, implement};

/// Shell objects want a thread of their own kind, so give them a fresh one
/// instead of changing a borrowed one.
fn with_com<T: Send>(work: impl FnOnce() -> WinResult<T> + Send) -> Result<T, String> {
    let run = || {
        // SAFETY: balanced by CoUninitialize once `work` has dropped its objects.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        let result = work();
        unsafe { CoUninitialize() };
        result
    };
    thread::scope(|scope| scope.spawn(run).join())
        .map_err(|_| "Windows did not complete the request".to_string())?
        .map_err(|err| err.message())
}

fn shell_item(path: &Path) -> WinResult<IShellItem> {
    // SAFETY: the string outlives the call.
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None) }
}

/// Shows the folder dialog over the window. None if it was cancelled.
pub fn pick_folder(window: &tauri::WebviewWindow, start: Option<&Path>) -> Result<Option<String>, String> {
    // As a number, because a window handle may not cross threads.
    let owner = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
    with_com(|| {
        // SAFETY: plain COM calls on objects that live in this thread.
        unsafe {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
            if let Some(Ok(folder)) = start.map(shell_item) {
                let _ = dialog.SetDefaultFolder(&folder);
            }
            match dialog.Show(Some(HWND(owner as *mut _))) {
                Err(err) if err.code() == ERROR_CANCELLED.to_hresult() => return Ok(None),
                shown => shown?,
            }
            let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = name.to_string();
            CoTaskMemFree(Some(name.0 as *const _));
            Ok(Some(path?))
        }
    })
}

/// Moves files to the Recycle Bin. A file that cannot go there, for example
/// on a network drive, is left where it is and reported as an error.
pub fn recycle(paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    with_com(|| {
        // SAFETY: plain COM calls on objects that live in this thread.
        unsafe {
            let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            operation.SetOperationFlags(
                FOFX_RECYCLEONDELETE | FOF_ALLOWUNDO | FOF_NO_UI | FOFX_EARLYFAILURE,
            )?;
            let guard: IFileOperationProgressSink = RecycleOnly.into();
            for path in paths {
                operation.DeleteItem(&shell_item(path)?, &guard)?;
            }
            operation.PerformOperations()
        }
    })?;
    match paths.iter().filter(|path| path.exists()).count() {
        0 => Ok(()),
        left => Err(format!("{left} files could not be moved to the Recycle Bin")),
    }
}

/// Without a dialog, Windows silently deletes for good whatever does not fit
/// in the Recycle Bin. This stops it just before that happens.
#[implement(IFileOperationProgressSink)]
struct RecycleOnly;

type Item<'a> = Ref<'a, IShellItem>;

#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for RecycleOnly_Impl {
    fn PreDeleteItem(&self, flags: u32, _: Item) -> WinResult<()> {
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            return Err(E_ABORT.into());
        }
        Ok(())
    }

    // The rest of the interface is not needed.
    fn StartOperations(&self) -> WinResult<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> WinResult<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Item, _: &PCWSTR) -> WinResult<()> {
        Ok(())
    }
    fn PostRenameItem(&self, _: u32, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> WinResult<()> {
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> WinResult<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: Item,
        _: Item,
        _: &PCWSTR,
        _: HRESULT,
        _: Item,
    ) -> WinResult<()> {
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> WinResult<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: Item,
        _: Item,
        _: &PCWSTR,
        _: HRESULT,
        _: Item,
    ) -> WinResult<()> {
        Ok(())
    }
    fn PostDeleteItem(&self, _: u32, _: Item, _: HRESULT, _: Item) -> WinResult<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Item, _: &PCWSTR) -> WinResult<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Item,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Item,
    ) -> WinResult<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> WinResult<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> WinResult<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> WinResult<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> WinResult<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Leaves one tiny file in the Recycle Bin, so it only runs when asked:
    /// `cargo test --release -- --ignored recycle`
    #[test]
    #[ignore]
    fn recycle_removes_the_file_from_its_folder() {
        let name = format!("ryze-test-{}.txt", uuid::Uuid::new_v4());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, "Ryze test file, safe to delete").unwrap();
        recycle(std::slice::from_ref(&path)).unwrap();
        assert!(!path.exists());
    }

    /// Reaches the temp folder through the administrative share, which has no
    /// Recycle Bin. Only runs when asked, because not every account may use it.
    #[test]
    #[ignore]
    fn recycle_leaves_files_that_would_be_lost() {
        let name = format!("ryze-test-{}.txt", uuid::Uuid::new_v4());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, "test").unwrap();
        let shared = path.display().to_string().replacen(':', "$", 1);
        let shared = PathBuf::from(format!(r"\\localhost\{shared}"));
        assert!(shared.exists(), "the share is not available");
        let result = recycle(&[shared]);
        let kept = path.exists();
        let _ = std::fs::remove_file(&path);
        assert!(kept && result.is_err(), "{result:?}");
    }

    #[test]
    fn recycle_reports_a_missing_file() {
        let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        assert!(recycle(&[path]).is_err());
        assert!(recycle(&[]).is_ok());
    }
}
