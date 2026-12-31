//! New versions, from the releases on GitHub. Each one is signed, and only
//! installed when the signature matches the key in tauri.conf.json.

use crate::live::lock;
use crate::{offline, settings};
use serde::Serialize;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

const FIRST_CHECK: Duration = Duration::from_secs(15);
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    #[default]
    Idle,
    Checking,
    Newest,
    Available,
    Downloading,
    Installing,
    Failed,
}

#[derive(Clone, Default, Serialize)]
pub struct Status {
    step: Step,
    version: String,
    notes: String,
    /// Of the download, when its size is known.
    percent: Option<u32>,
    problem: String,
}

#[derive(Default)]
pub struct Updates {
    status: Mutex<Status>,
    found: Mutex<Option<Update>>,
}

fn change(app: &AppHandle, edit: impl FnOnce(&mut Status)) -> Status {
    let updates = app.state::<Updates>();
    let status = {
        let mut status = lock(&updates.status);
        edit(&mut status);
        status.clone()
    };
    let _ = app.emit("update", &status);
    status
}

/// Goes from one step to a busy one. False if something is under way already.
fn begin(app: &AppHandle, step: Step) -> bool {
    let updates = app.state::<Updates>();
    {
        let mut status = lock(&updates.status);
        if matches!(status.step, Step::Checking | Step::Downloading | Step::Installing) {
            return false;
        }
        status.step = step;
        status.percent = None;
        status.problem.clear();
    }
    change(app, |_| {});
    true
}

fn fail(app: &AppHandle, problem: String) -> Status {
    change(app, |s| {
        s.step = Step::Failed;
        s.problem = problem;
    })
}

fn explain(error: &Error) -> String {
    match error {
        Error::ReleaseNotFound => "There is no release to compare with yet".to_string(),
        Error::TargetNotFound(_) | Error::TargetsNotFound(_) => {
            "The new version is not available for this computer yet".to_string()
        }
        Error::Minisign(_) => "The download is not a genuine Ryze version, so it was not installed".to_string(),
        other => other.to_string(),
    }
}

async fn check(app: &AppHandle) -> Status {
    if let Err(problem) = offline::allow_internet() {
        return fail(app, problem);
    }
    if !begin(app, Step::Checking) {
        return change(app, |_| {});
    }
    let builder = app.updater_builder().timeout(Duration::from_secs(30));
    // The installer ends the app there, so recordings are finished first.
    #[cfg(windows)]
    let builder = {
        let app = app.clone();
        builder.on_before_exit(move || crate::shut_down(&app))
    };
    let found = match builder.build() {
        Ok(updater) => updater.check().await,
        Err(err) => Err(err),
    };
    match found {
        Ok(Some(update)) => {
            let (version, notes) = (update.version.clone(), update.body.clone().unwrap_or_default());
            *lock(&app.state::<Updates>().found) = Some(update);
            change(app, |s| *s = Status { step: Step::Available, version, notes, ..Default::default() })
        }
        Ok(None) => change(app, |s| *s = Status { step: Step::Newest, ..Default::default() }),
        Err(err) => fail(app, explain(&err)),
    }
}

#[tauri::command]
pub fn update_status(updates: State<'_, Updates>) -> Status {
    lock(&updates.status).clone()
}

#[tauri::command]
pub async fn check_update(app: AppHandle) -> Status {
    check(&app).await
}

/// Downloads and installs the version that was found, and starts it.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Status {
    // Taken out, so that another try after a failure starts with a fresh look.
    let take = || lock(&app.state::<Updates>().found).take();
    let mut update = match take() {
        Some(update) => update,
        None => {
            let status = check(&app).await;
            match take() {
                Some(update) => update,
                None => return status,
            }
        }
    };
    if let Err(problem) = offline::allow_internet() {
        return fail(&app, problem);
    }
    if !begin(&app, Step::Downloading) {
        return change(&app, |_| {});
    }
    // The limit for asking is far too short for a download.
    update.timeout = Some(Duration::from_secs(30 * 60));
    let (mut done, mut shown) = (0u64, 0);
    let progress = |piece: usize, total: Option<u64>| {
        done += piece as u64;
        let Some(total) = total.filter(|total| *total > 0) else { return };
        let percent = (done * 100 / total).min(100) as u32;
        if percent != shown {
            shown = percent;
            change(&app, |s| s.percent = Some(percent));
        }
    };
    let bytes = match update.download(progress, || {}).await {
        Ok(bytes) => bytes,
        Err(err) => return fail(&app, explain(&err)),
    };
    change(&app, |s| s.step = Step::Installing);
    // On Windows this ends the app, see `check`.
    let installed = tauri::async_runtime::spawn_blocking(move || update.install(bytes)).await;
    match installed {
        Ok(Ok(())) => app.restart(),
        Ok(Err(err)) => fail(&app, explain(&err)),
        Err(err) => fail(&app, err.to_string()),
    }
}

/// Looks for updates now and then, unless that is switched off. Says nothing
/// when it fails: the next look is soon enough.
pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK).await;
        loop {
            let waiting = lock(&app.state::<Updates>().status).step == Step::Available;
            if settings::current().startup.look_for_updates && !offline::is_on() && !waiting {
                let status = check(&app).await;
                if status.step == Step::Failed {
                    eprintln!("looking for updates: {}", status.problem);
                    change(&app, |s| *s = Status::default());
                }
            }
            tokio::time::sleep(EVERY).await;
        }
    });
}
