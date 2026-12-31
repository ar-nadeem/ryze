//! The small window that stays on top of all others and shows one video. The
//! browser's own picture in picture always writes the page's address on it.

use crate::startup;
use serde_json::{Value, json};
use std::sync::{Mutex, PoisonError};
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, PhysicalSize, Runtime, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

pub const LABEL: &str = "small";
/// In logical pixels, as the first time.
const WIDTH: f64 = 480.0;
const LEAST: f64 = 200.0;
/// Between the window and the corner of the screen.
const MARGIN: f64 = 24.0;

#[derive(Default)]
struct Inner {
    /// What it plays, as the interface wrote it. Only the interface reads it.
    showing: Option<Value>,
    /// Width by height of the video.
    ratio: f64,
    /// Where playing had got to when it was closed, and whether it goes on in
    /// the main window.
    end: Option<(Option<f64>, bool)>,
    /// Kept from the last time, until the app ends.
    place: Option<(PhysicalPosition<i32>, PhysicalSize<u32>)>,
}

#[derive(Default)]
pub struct Small(Mutex<Inner>);

impl Small {
    fn with<T>(&self, work: impl FnOnce(&mut Inner) -> T) -> T {
        work(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// The height for a width, or the reverse: whichever was changed more follows
/// the user, and the other one the video.
fn fitted(size: (f64, f64), before: (f64, f64), ratio: f64) -> (f64, f64) {
    let change = |now: f64, then: f64| (now - then).abs() / then.max(1.0);
    if change(size.1, before.1) > change(size.0, before.0) {
        (size.1 * ratio, size.1)
    } else {
        (size.0, size.0 / ratio)
    }
}

fn sane(ratio: f64) -> f64 {
    if ratio.is_finite() && ratio > 0.0 { ratio.clamp(0.4, 3.0) } else { 16.0 / 9.0 }
}

/// Shows a video in the small window, in place of the one it shows now.
#[tauri::command(async)]
pub fn open_small(app: AppHandle, small: State<'_, Small>, showing: Value, ratio: f64) -> Result<(), String> {
    let ratio = sane(ratio);
    let place = small.with(|inner| {
        inner.showing = Some(showing.clone());
        inner.ratio = ratio;
        inner.end = None;
        inner.place
    });
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.emit("small", showing);
        let _ = window.show();
        return Ok(());
    }
    // Windows of one app must agree on the browser's arguments, so this one
    // begins as a copy of the main one.
    let mut config = app.config().app.windows.first().cloned().unwrap_or_default();
    config.label = LABEL.to_string();
    config.url = WebviewUrl::App("index.html#small".into());
    config.title = "Ryze".to_string();
    (config.width, config.height) = (WIDTH, WIDTH / ratio);
    (config.min_width, config.min_height) = (Some(LEAST), Some(LEAST / ratio));
    config.center = false;
    config.decorations = false;
    config.always_on_top = true;
    config.skip_taskbar = true;
    // On a Mac the first click would otherwise only wake the window, and it
    // would stay behind on one desktop.
    config.accept_first_mouse = true;
    config.visible_on_all_workspaces = true;
    config.maximizable = false;
    config.visible = false;
    let window = WebviewWindowBuilder::from_config(&app, &config)
        .and_then(WebviewWindowBuilder::build)
        .map_err(|e| format!("The small window could not be opened: {e}"))?;
    match place.filter(|(at, _)| on_a_screen(&window, *at)) {
        Some((at, size)) => {
            let height = (f64::from(size.width) / ratio).round() as u32;
            let _ = window.set_size(PhysicalSize::new(size.width, height));
            let _ = window.set_position(at);
        }
        None => to_corner(&app, &window),
    }
    window.show().map_err(|e| e.to_string())
}

/// The screen may have been unplugged since.
fn on_a_screen<R: Runtime>(window: &WebviewWindow<R>, at: PhysicalPosition<i32>) -> bool {
    window.available_monitors().unwrap_or_default().iter().any(|m| {
        let (from, size) = (m.position(), m.size());
        (from.x..from.x + size.width as i32 - 50).contains(&at.x) && (from.y..from.y + size.height as i32 - 50).contains(&at.y)
    })
}

/// The lower right corner of the screen the main window is on.
fn to_corner(app: &AppHandle, window: &WebviewWindow) {
    let main = app.get_webview_window("main").and_then(|w| w.current_monitor().ok().flatten());
    let Some(monitor) = main.or_else(|| window.primary_monitor().ok().flatten()) else {
        return;
    };
    let (area, scale) = (monitor.work_area(), monitor.scale_factor());
    let Ok(size) = window.inner_size() else { return };
    let size = size.to_logical::<f64>(window.scale_factor().unwrap_or(1.0)).to_physical::<i32>(scale);
    let margin = (MARGIN * scale) as i32;
    let _ = window.set_position(PhysicalPosition::new(
        area.position.x + area.size.width as i32 - size.width - margin,
        area.position.y + area.size.height as i32 - size.height - margin,
    ));
}

#[tauri::command]
pub fn small_showing(small: State<'_, Small>) -> Option<Value> {
    small.with(|inner| inner.showing.clone())
}

/// `at` is where playing had got to. `back` goes on in the main window.
#[tauri::command(async)]
pub fn close_small(app: AppHandle, small: State<'_, Small>, at: Option<f64>, back: bool) {
    small.with(|inner| inner.end = Some((at, back)));
    close(&app);
}

pub fn close(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.close();
    }
}

/// Call while the mouse button is down.
#[tauri::command(async)]
pub fn drag_small(window: WebviewWindow) {
    if window.label() == LABEL {
        let _ = window.start_dragging();
    }
}

/// Gives the window the shape of its video, after the user changed its size.
#[tauri::command(async)]
pub fn fit_small(window: WebviewWindow, small: State<'_, Small>, width: f64, height: f64) {
    let (Ok(size), Ok(scale)) = (window.inner_size(), window.scale_factor()) else { return };
    if window.label() != LABEL {
        return;
    }
    let size = size.to_logical::<f64>(scale);
    let ratio = small.with(|inner| inner.ratio);
    let (w, h) = fitted((size.width, size.height), (width, height), sane(ratio));
    if (w - size.width).abs() > 1.0 || (h - size.height).abs() > 1.0 {
        let _ = window.set_size(LogicalSize::new(w, h));
    }
}

/// However it was closed, the main window has to know.
pub fn on_closing<R: Runtime>(window: &tauri::Window<R>) {
    if let (Ok(at), Ok(size)) = (window.outer_position(), window.inner_size()) {
        window.state::<Small>().with(|inner| inner.place = Some((at, size)));
    }
}

pub fn on_closed(app: &AppHandle) {
    let (showing, end) = app.state::<Small>().with(|inner| (inner.showing.take(), inner.end.take()));
    let (at, back) = end.unwrap_or_default();
    if back {
        startup::show_window(app);
    }
    let _ = app.emit("small_closed", json!({ "showing": showing, "at": at, "back": back }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_side_that_was_dragged_leads() {
        let ratio = 16.0 / 9.0;
        assert_eq!(fitted((640.0, 270.0), (480.0, 270.0), ratio), (640.0, 360.0));
        assert_eq!(fitted((480.0, 360.0), (480.0, 270.0), ratio), (640.0, 360.0));
        assert_eq!(fitted((480.0, 270.0), (480.0, 270.0), ratio), (480.0, 270.0));
    }

    #[test]
    fn odd_shapes_are_bent_into_something_usable() {
        assert_eq!(sane(f64::NAN), 16.0 / 9.0);
        assert_eq!(sane(0.0), 16.0 / 9.0);
        assert_eq!(sane(20.0), 3.0);
    }
}
