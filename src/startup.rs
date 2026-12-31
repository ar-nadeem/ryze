//! Starting at sign-in, the tray icon, and what closing or minimizing the
//! window does.

use crate::settings::{self, Startup};
use crate::{notify, platform, small};
use std::thread;
use std::time::Duration;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Emitter, Manager, Window, WindowEvent, Wry};

const MINIMIZED: &str = "--minimized";
const TRAY: &str = "main";
/// Kept as Tauri state, so the tick can follow the setting.
struct OfflineItem(CheckMenuItem<Wry>);

const MUTE_FOR: Duration = Duration::from_secs(60 * 60);

// ---- Launch at login -------------------------------------------------------

fn write_run_entry(startup: &Startup) -> std::io::Result<()> {
    let arguments = if startup.start_minimized { MINIMIZED } else { "" };
    platform::set_autostart(startup.launch_at_login.then_some(arguments))
}

/// Brings the computer in line with changed settings.
pub fn apply(old: &Startup, new: &Startup) -> Result<(), String> {
    let entry = |s: &Startup| (s.launch_at_login, s.launch_at_login && s.start_minimized);
    if entry(old) == entry(new) {
        return Ok(());
    }
    write_run_entry(new).map_err(|e| format!("Could not change launch at login: {e}"))
}

// ---- Window ----------------------------------------------------------------

/// Brings the window forward, whether it is covered, minimized or in the tray.
pub fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Whether the icon is really on the taskbar. Building it succeeds even when
/// Explorer refused it, and hiding the window then would leave no way back.
fn tray_ready(app: &AppHandle) -> bool {
    app.tray_by_id(TRAY)
        // Linux can't tell where the icon is, so trust it there.
        .is_some_and(|tray| cfg!(target_os = "linux") || matches!(tray.rect(), Ok(Some(_))))
}

pub fn on_window_event(window: &Window, event: &WindowEvent) {
    if window.label() == small::LABEL {
        return match event {
            WindowEvent::CloseRequested { .. } => small::on_closing(window),
            WindowEvent::Destroyed => small::on_closed(window.app_handle()),
            _ => {}
        };
    }
    match event {
        WindowEvent::CloseRequested { api, .. }
            if settings::current().startup.close_to_tray
                && tray_ready(window.app_handle())
                && window.hide().is_ok() =>
        {
            api.prevent_close();
        }
        // On its own it would keep the app running, with no way back.
        WindowEvent::CloseRequested { .. } => small::close(window.app_handle()),
        // Windows reports minimizing as a change of size.
        WindowEvent::Resized(_)
            if window.is_minimized().unwrap_or(false)
                && settings::current().startup.minimize_to_tray
                && tray_ready(window.app_handle()) =>
        {
            let _ = window.hide();
        }
        // Only with the "system" theme does this come from outside.
        WindowEvent::ThemeChanged(theme) => {
            if let Some(window) = window.app_handle().get_webview_window(window.label()) {
                crate::paint_title_bar(&window, Some(*theme));
            }
        }
        _ => {}
    }
}

// ---- Tray ------------------------------------------------------------------

fn build_tray(app: &App) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Ryze", true, None::<&str>)?;
    let label = "Mute notifications for 1 hour";
    let mute = CheckMenuItem::with_id(app, "mute", label, true, false, None::<&str>)?;
    let label = "Offline mode (local network only)";
    let on = settings::current().network.offline;
    let offline = CheckMenuItem::with_id(app, "offline", label, true, on, None::<&str>)?;
    app.manage(OfflineItem(offline.clone()));
    app.manage(MuteItem(mute.clone()));
    let line = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &mute, &offline, &line, &quit])?;
    let mut tray = TrayIconBuilder::with_id(TRAY)
        .tooltip("Ryze")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_window(app),
            "mute" => toggle_mute(app),
            "offline" => toggle_offline(app),
            // Ends in RunEvent::Exit, which finishes recordings and streams.
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app).map(|_| ())
}

/// The tray entry that shows whether notifications are muted.
struct MuteItem(CheckMenuItem<Wry>);

fn toggle_mute(app: &AppHandle) {
    mute(app, if notify::is_muted() { Duration::ZERO } else { MUTE_FOR });
}

/// Mutes notifications for a while and tells the tray and the interface. Zero
/// ends it.
pub fn mute(app: &AppHandle, length: Duration) {
    notify::mute_for(length);
    show_mute(app);
    if length.is_zero() {
        return;
    }
    let app = app.clone();
    thread::spawn(move || {
        thread::sleep(length + Duration::from_secs(1));
        // It may have been switched off and on again in the meantime.
        if !notify::is_muted() {
            show_mute(&app);
        }
    });
}

fn show_mute(app: &AppHandle) {
    if let Some(item) = app.try_state::<MuteItem>() {
        let _ = item.0.set_checked(notify::is_muted());
    }
    let _ = app.emit("muted", serde_json::json!({ "until": notify::muted_until() }));
}

fn toggle_offline(app: &AppHandle) {
    let result = settings::change(app, |s| s.network.offline = !s.network.offline);
    if let Err(err) = result {
        crate::notify(app, "error", "Could not change offline mode", err);
    }
}

/// Makes the tray menu agree with the settings.
pub fn sync_tray(app: &AppHandle) {
    if let Some(item) = app.try_state::<OfflineItem>() {
        let _ = item.0.set_checked(settings::current().network.offline);
    }
}

/// Call from `setup`, once the main window exists.
pub fn init(app: &App) {
    if let Err(err) = build_tray(app) {
        eprintln!("failed to create the tray icon: {err}");
    }
    let startup = settings::current().startup;
    // The app may have been moved since the entry was written.
    if startup.launch_at_login
        && let Err(err) = write_run_entry(&startup)
    {
        eprintln!("failed to update launch at login: {err}");
    }
    if std::env::args().any(|arg| arg == MINIMIZED)
        && let Some(window) = app.get_webview_window("main")
    {
        let to_tray = startup.close_to_tray || startup.minimize_to_tray;
        let _ = if to_tray && tray_ready(app.handle()) {
            window.hide()
        } else {
            window.minimize()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unrelated_changes_leave_the_registry_alone() {
        let old = Startup::default();
        let new = Startup {
            start_minimized: true,
            close_to_tray: true,
            ..old.clone()
        };
        // Would write to the real registry if it did not return early.
        assert!(apply(&old, &new).is_ok());
    }
}
