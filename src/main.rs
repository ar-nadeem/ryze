#![cfg_attr(windows, windows_subsystem = "windows")]

mod camera_link;
mod cleanup;
mod cloud_action;
mod controls;
mod diagnose;
mod event_media;
mod events;
mod ffmpeg;
mod library;
mod live;
mod media;
#[cfg(any(target_os = "linux", test))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod media_server;
mod notify;
mod offline;
mod platform;
mod sdcard;
mod sdsave;
mod session;
mod settings;
mod small;
mod startup;
mod station;
mod stats;
mod talk;
mod updater;
mod wyze;

use base64::Engine;
use events::{CloudEvent, EventApi};
use controls::{
    CameraFacts, CameraLink, CloudAction, CloudActions, Controls, LinkError, LinkSource,
};
use library::{Library, NewFile, Source};
use live::{Capture, Frame, LiveRuntime, lock};
use serde::Serialize;
use session::SavedSession;
use station::StreamHealth;
use stats::{Sampler, Stats};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewWindow};
use wyze::{
    Camera, CodeFrom, CodeRequest, FetchError, KeyLogin, Login, Tokens, decode_token_claims,
    fetch_cameras, fetch_thumbnail, login_with_code, login_with_key, make_client, refresh_tokens,
    send_code,
};

/// As in tauri.conf.json.
pub const IDENTIFIER: &str = "io.github.ar-nadeem.ryze";
const REFRESH_EVERY: Duration = Duration::from_secs(60);
const EVENT_DAYS: i64 = 3;

#[derive(Default)]
struct Inner {
    email: String,
    exchanging: bool,
    /// A sign-in that waits for its two-step code. Only ever kept here.
    half_way: Option<(KeyLogin, CodeRequest)>,
    auth_error: Option<String>,
    tokens: Option<Tokens>,
    /// Numbers snapshots, so the interface can ignore one that arrives late.
    rev: u64,
    /// Bumped on sign-out so late replies for the old account are dropped.
    account: u64,
    cameras: Vec<Camera>,
    offline_ready: bool,
    loaded: bool,
    fetching: bool,
    fetch_error: Option<String>,
    last_fetch: Option<Instant>,
    thumbs: HashMap<String, String>,
    events: HashMap<String, Vec<CloudEvent>>,
    runtime: Option<Arc<LiveRuntime>>,
    /// The user has been told why there is no live video.
    live_failed: bool,
    /// Cameras that were connected at the last look, and those whose trouble
    /// has been announced.
    connected: HashSet<String>,
    troubled: HashSet<String>,
    recordings: HashMap<String, Capture>,
    online: notify::OnlineWatcher,
    seen_events: notify::EventWatcher,
    polling: bool,
}

type Shared = Arc<Mutex<Inner>>;

/// Everything the interface may know. Tokens and stream keys stay in Rust.
#[derive(Clone, Serialize)]
struct Snapshot {
    rev: u64,
    signed_in: bool,
    offline: bool,
    /// Camera details are saved, so offline mode works without signing in.
    offline_ready: bool,
    email: String,
    exchanging: bool,
    /// Set while a two-step code is needed.
    code_from: Option<CodeFrom>,
    auth_error: Option<String>,
    cameras: Vec<CameraView>,
    loaded: bool,
    fetching: bool,
    fetch_error: Option<String>,
    recordings: Vec<RecordingView>,
}

#[derive(Clone, Serialize)]
struct CameraView {
    mac: String,
    name: String,
    model: String,
    firmware: String,
    ip: String,
    online: bool,
    /// Video is arriving.
    live: bool,
    streamable: bool,
}

#[derive(Clone, Serialize)]
struct RecordingView {
    mac: String,
    elapsed_ms: u64,
}

#[derive(Clone, Serialize)]
struct Thumb {
    mac: String,
    url: String,
}

#[derive(Serialize)]
struct EventView {
    id: String,
    ts: i64,
    /// For icons and filters: motion, person, sound…
    kind: &'static str,
    labels: Vec<&'static str>,
    has_picture: bool,
    has_video: bool,
}

#[derive(Clone, Serialize)]
struct Notice {
    kind: &'static str,
    title: String,
    detail: String,
}

impl EventView {
    fn of(event: &CloudEvent) -> Self {
        Self {
            id: event.id.clone(),
            ts: event.ts,
            kind: event.kind(),
            labels: event.labels(),
            has_picture: !event.thumbnail_url.is_empty(),
            has_video: event.has_video(),
        }
    }
}

impl Inner {
    fn is_live(&self, mac: &str) -> bool {
        self.runtime.as_ref().is_some_and(|r| r.is_live(mac))
    }

    fn snapshot(&mut self) -> Snapshot {
        self.rev += 1;
        Snapshot {
            rev: self.rev,
            signed_in: self.tokens.is_some() || (offline::is_on() && self.loaded),
            offline: offline::is_on(),
            offline_ready: self.offline_ready,
            email: self.email.trim().to_string(),
            exchanging: self.exchanging,
            code_from: self.half_way.as_ref().map(|(_, request)| request.from),
            auth_error: self.auth_error.clone(),
            cameras: self
                .cameras
                .iter()
                .map(|c| CameraView {
                    mac: c.mac.clone(),
                    name: c.nickname.clone(),
                    model: c.product_model.clone(),
                    firmware: c.firmware_ver.clone(),
                    ip: c.ip.clone(),
                    // Without Wyze only the connection itself can tell.
                    online: if offline::is_on() { self.is_live(&c.mac) } else { c.online },
                    live: self.is_live(&c.mac),
                    streamable: live::can_stream(c),
                })
                .collect(),
            loaded: self.loaded,
            fetching: self.fetching,
            fetch_error: self.fetch_error.clone(),
            recordings: self
                .recordings
                .iter()
                .map(|(mac, r)| RecordingView {
                    mac: mac.clone(),
                    elapsed_ms: r.started.elapsed().as_millis() as u64,
                })
                .collect(),
        }
    }

    fn persist(&self, tokens: &Tokens) {
        let saved = SavedSession {
            access_token: tokens.access_token.clone(),
            refresh_token: tokens.refresh_token.clone(),
            user_id: tokens.user_id.clone(),
            email: self.email.trim().to_string(),
        };
        if let Err(err) = session::save(&saved) {
            eprintln!("failed to save session: {err}");
        }
    }
}

fn emit_state(app: &AppHandle) {
    let snapshot = lock(app.state::<Shared>().inner()).snapshot();
    // this runs whenever the list of cameras has changed
    let names = snapshot.cameras.iter().map(|c| (c.mac.clone(), c.name.clone()));
    app.state::<Library>().set_cameras(names.collect());
    let _ = app.emit("state", snapshot);
}

fn notify(app: &AppHandle, kind: &'static str, title: &str, detail: impl Into<String>) {
    let notice = Notice {
        kind,
        title: title.to_string(),
        detail: detail.into(),
    };
    let _ = app.emit("notice", notice);
}

// ---- Sign-in ---------------------------------------------------------------

/// What a step of signing in leads to.
enum Outcome {
    SignedIn(KeyLogin, Tokens),
    NeedsCode(KeyLogin, CodeRequest),
}

/// Runs one step of signing in. After a failure the user can try it again.
fn sign_in_step(app: AppHandle, step: impl FnOnce() -> Result<Outcome, String> + Send + 'static) {
    let allowed = offline::allow_internet();
    let start = {
        let state = app.state::<Shared>();
        let mut inner = lock(&state);
        if inner.exchanging || inner.tokens.is_some() {
            return;
        }
        inner.exchanging = allowed.is_ok();
        inner.auth_error = allowed.err();
        inner.exchanging
    };
    emit_state(&app);
    if !start {
        return;
    }
    thread::spawn(move || {
        let result = step();
        {
            let state = app.state::<Shared>();
            let mut inner = lock(&state);
            inner.exchanging = false;
            match result {
                Ok(Outcome::SignedIn(login, tokens)) => {
                    inner.half_way = None;
                    inner.email = decode_token_claims(&tokens.access_token)
                        .map(|claims| claims.email)
                        .filter(|email| !email.is_empty())
                        .unwrap_or(login.email);
                    inner.persist(&tokens);
                    inner.tokens = Some(tokens);
                }
                Ok(Outcome::NeedsCode(login, request)) => inner.half_way = Some((login, request)),
                Err(err) => inner.auth_error = Some(err),
            }
        }
        spawn_fetch(&app);
        emit_state(&app);
    });
}

/// Signs in with a key from the developer console.
#[tauri::command(async)]
fn sign_in(app: AppHandle, state: State<'_, Shared>, email: String, password: String, id: String, key: String) {
    lock(&state).half_way = None;
    sign_in_step(app, move || {
        let client = make_client()?;
        let login = KeyLogin::new(&email, &password, &id, &key);
        Ok(match login_with_key(&client, &login)? {
            Login::Done(tokens) => Outcome::SignedIn(login, tokens),
            Login::NeedsCode(mut request) => {
                send_code(&client, &login, &mut request)?;
                Outcome::NeedsCode(login, request)
            }
        })
    });
}

/// Goes on with the two-step code.
#[tauri::command(async)]
fn submit_code(app: AppHandle, state: State<'_, Shared>, code: String) {
    let half_way = lock(&state).half_way.clone();
    if let Some((login, request)) = half_way {
        sign_in_step(app, move || {
            let tokens = login_with_code(&make_client()?, &login, &request, &code)?;
            Ok(Outcome::SignedIn(login, tokens))
        });
    }
}

#[tauri::command(async)]
fn resend_code(app: AppHandle, state: State<'_, Shared>) {
    let half_way = lock(&state).half_way.clone();
    if let Some((login, mut request)) = half_way {
        sign_in_step(app, move || {
            send_code(&make_client()?, &login, &mut request)?;
            Ok(Outcome::NeedsCode(login, request))
        });
    }
}

/// Back to the start, with the password and the key forgotten here.
#[tauri::command(async)]
fn cancel_code(app: AppHandle, state: State<'_, Shared>) {
    {
        let mut inner = lock(&state);
        if inner.exchanging {
            return;
        }
        inner.half_way = None;
        inner.auth_error = None;
    }
    emit_state(&app);
}

/// Opens the page where the key is made.
#[tauri::command(async)]
fn open_key_page() -> Result<(), String> {
    webbrowser::open(wyze::KEY_PAGE).map_err(|e| format!("Could not open your browser: {e}"))
}

#[tauri::command(async)]
fn sign_out(app: AppHandle, state: State<'_, Shared>) {
    let (runtime, recordings) = {
        let mut inner = lock(&state);
        let runtime = inner.runtime.take();
        let recordings = std::mem::take(&mut inner.recordings);
        *inner = Inner {
            account: inner.account + 1,
            rev: inner.rev,
            ..Default::default()
        };
        session::clear();
        offline::forget();
        offline::set(false);
        (runtime, recordings)
    };
    if settings::current().network.offline
        && let Err(err) = settings::change(&app, |s| s.network.offline = false)
    {
        eprintln!("failed to leave offline mode: {err}");
    }
    small::close(&app);
    emit_state(&app);
    end_extras(&app);
    // Finish the files while their streams are still running.
    finish_all(recordings);
    if let Some(runtime) = runtime {
        runtime.stop();
    }
}

// ---- Cameras ---------------------------------------------------------------

fn load_cameras(tokens: &Tokens) -> Result<(Option<Tokens>, Vec<Camera>), String> {
    let client = make_client()?;
    match fetch_cameras(&client, tokens) {
        Ok(cameras) => Ok((None, cameras)),
        Err(FetchError::Other(msg)) => Err(msg),
        Err(FetchError::TokenExpired(_)) => {
            let refreshed = refresh_tokens(&client, tokens)?;
            match fetch_cameras(&client, &refreshed) {
                Ok(cameras) => Ok((Some(refreshed), cameras)),
                Err(FetchError::TokenExpired(msg)) => Err(format!("Session expired: {msg}")),
                Err(FetchError::Other(msg)) => Err(msg),
            }
        }
    }
}

fn spawn_fetch(app: &AppHandle) {
    if offline::is_on() {
        return;
    }
    let state = app.state::<Shared>();
    let (tokens, account) = {
        let mut inner = lock(&state);
        let Some(tokens) = inner.tokens.clone() else {
            return;
        };
        if inner.fetching {
            return;
        }
        inner.fetching = true;
        inner.last_fetch = Some(Instant::now());
        (tokens, inner.account)
    };
    emit_state(app);
    let app = app.clone();
    thread::spawn(move || {
        let result = load_cameras(&tokens);
        let state = app.state::<Shared>();
        let (cameras, runtime, changed) = {
            let mut inner = lock(&state);
            if inner.account != account {
                return;
            }
            inner.fetching = false;
            match result {
                Ok((refreshed, cameras)) => {
                    if let Some(refreshed) = refreshed {
                        inner.persist(&refreshed);
                        inner.tokens = Some(refreshed);
                    }
                    inner.fetch_error = None;
                    inner.loaded = true;
                    if let Err(err) = offline::remember(&cameras) {
                        eprintln!("failed to save the camera list: {err}");
                    } else {
                        inner.offline_ready = !cameras.is_empty();
                    }
                    inner.cameras = cameras;
                }
                Err(err) => {
                    inner.fetch_error = Some(err);
                    drop(inner);
                    emit_state(&app);
                    return;
                }
            }
            if let Err(err) = ensure_live(&mut inner) {
                let title = "Live video is unavailable";
                notify::raise(&app, notify::Kind::ConnectionFailed, "", "", title, &err);
                notify(&app, "error", title, err);
            }
            let cameras = inner.cameras.clone();
            let changed: Vec<(Camera, bool)> = cameras
                .iter()
                .filter_map(|c| Some((c.clone(), inner.online.feed(&c.mac, c.online)?)))
                .collect();
            (cameras, inner.runtime.clone(), changed)
        };
        emit_state(&app);
        for (camera, online) in changed {
            raise_presence(&app, &camera, online);
        }
        poll_events(&app);
        let token = lock(&state).tokens.as_ref().map(|t| t.access_token.clone());
        if let Some(token) = token {
            load_thumbnails(&app, account, &token, &cameras, runtime.as_deref());
        }
    });
}

fn raise_presence(app: &AppHandle, camera: &Camera, online: bool) {
    let (kind, word) = if online {
        (notify::Kind::Online, "online")
    } else {
        (notify::Kind::Offline, "offline")
    };
    let title = format!("{} is {word}", camera.nickname);
    notify::raise(app, kind, &camera.mac, &camera.nickname, &title, "");
}

/// Looks for events since the last look and announces them. Runs on the
/// thread that just refreshed the camera list.
fn poll_events(app: &AppHandle) {
    let state = app.state::<Shared>();
    let (tokens, account, names) = {
        let mut inner = lock(&state);
        let Some(tokens) = inner.tokens.clone() else {
            return;
        };
        if inner.polling || inner.cameras.is_empty() {
            return;
        }
        inner.polling = true;
        let names = inner.cameras.iter().map(|c| (c.mac.clone(), c.nickname.clone()));
        let names: Vec<(String, String)> = names.collect();
        (tokens, inner.account, names)
    };
    let macs: Vec<String> = names.iter().map(|(mac, _)| mac.clone()).collect();
    let now = chrono::Utc::now().timestamp_millis();
    let events = make_client().ok().and_then(|client| {
        let api = EventApi { client: &client, tokens: &tokens };
        api.list(&macs, now - 10 * 60_000, now).ok()
    });
    let mut inner = lock(&state);
    inner.polling = false;
    let Some(events) = events.filter(|_| inner.account == account) else {
        return;
    };
    let mut notes = Vec::new();
    for (mac, name) in names {
        let own: Vec<CloudEvent> = events.iter().filter(|e| e.mac == mac).cloned().collect();
        let fresh = inner.seen_events.feed(&mac, &own, |e| (&e.id, e.ts));
        // One note per kind, however many events came in at once.
        let mut kinds: Vec<(notify::Kind, Vec<&CloudEvent>)> = Vec::new();
        for event in fresh {
            let Some(kind) = notify::event_kind(event.kind()) else {
                continue;
            };
            match kinds.iter_mut().find(|(k, _)| *k == kind) {
                Some((_, list)) => list.push(event),
                None => kinds.push((kind, vec![event])),
            }
        }
        for (kind, list) in kinds {
            let title = format!("{} at {name}", list[list.len() - 1].labels().join(", "));
            let body = match list.len() {
                1 => String::new(),
                n => format!("{n} new events"),
            };
            notes.push((kind, mac.clone(), name.clone(), title, body));
        }
    }
    drop(inner);
    for (kind, mac, name, title, body) in notes {
        notify::raise(app, kind, &mac, &name, &title, &body);
    }
}

/// Starts from the saved camera list when the app was last left offline.
fn resume_offline(app: &AppHandle) {
    let started = {
        let state = app.state::<Shared>();
        let mut inner = lock(&state);
        inner.cameras = offline::recall().unwrap_or_default();
        inner.loaded = !inner.cameras.is_empty();
        ensure_live(&mut inner)
    };
    if let Err(err) = started {
        notify(app, "error", "Live video is unavailable", err);
    }
    emit_state(app);
}

/// Switches between the Wyze cloud and the local network only.
fn go_offline(app: &AppHandle, on: bool) -> Result<(), String> {
    let state = app.state::<Shared>();
    let stopped = {
        let mut inner = lock(&state);
        if on == offline::is_on() {
            return Ok(());
        }
        if on {
            let saved = offline::recall();
            inner.cameras = saved.ok_or("Sign in once first, so the app can learn how to reach your cameras")?;
            inner.loaded = true;
        }
        offline::set(on);
        // Replies still on their way belong to the other mode.
        inner.account += 1;
        inner.fetching = false;
        inner.online.reset();
        inner.seen_events.reset();
        inner.fetch_error = None;
        inner.half_way = None;
        inner.auth_error = None;
        if on && let Err(err) = ensure_live(&mut inner) {
            notify(app, "error", "Live video is unavailable", err);
        }
        if !on && inner.tokens.is_none() {
            inner.cameras.clear();
            inner.loaded = false;
            Some((inner.runtime.take(), std::mem::take(&mut inner.recordings)))
        } else {
            None
        }
    };
    emit_state(app);
    if let Some((runtime, recordings)) = stopped {
        end_extras(app);
        finish_all(recordings);
        if let Some(runtime) = runtime {
            runtime.stop();
        }
    }
    spawn_fetch(app);
    Ok(())
}

#[tauri::command(async)]
fn set_offline(app: AppHandle, on: bool) -> Result<(), String> {
    settings::change(&app, |s| s.network.offline = on).map(|_| ())
}

/// Connects to the cameras in the list, and drops those that are gone.
fn ensure_live(inner: &mut Inner) -> Result<(), String> {
    let runtime = match &inner.runtime {
        Some(runtime) => runtime.clone(),
        None if !inner.cameras.iter().any(live::can_stream) => return Ok(()),
        None => match LiveRuntime::new() {
            Ok(runtime) => inner.runtime.insert(Arc::new(runtime)).clone(),
            // The minute-by-minute retry should not repeat the same message.
            Err(_) if inner.live_failed => return Ok(()),
            Err(err) => {
                inner.live_failed = true;
                return Err(err);
            }
        },
    };
    inner.live_failed = false;
    runtime.sync(&inner.cameras);
    Ok(())
}

/// Called after every change of the settings.
fn apply_settings(app: &AppHandle) {
    let runtime = lock(&app.state::<Shared>()).runtime.clone();
    if let Some(runtime) = runtime {
        runtime.apply_quality();
    }
    if let Some(window) = app.get_webview_window("main") {
        tint_title_bar(&window);
    }
}

fn load_thumbnails(
    app: &AppHandle,
    account: u64,
    token: &str,
    cameras: &[Camera],
    runtime: Option<&LiveRuntime>,
) {
    let Ok(client) = make_client() else {
        return;
    };
    for camera in cameras {
        let is_live = runtime.is_some_and(|r| r.is_live(&camera.mac));
        if camera.thumbnail_url.is_empty() || is_live {
            continue;
        }
        let Ok(bytes) = fetch_thumbnail(&client, token, &camera.thumbnail_url) else {
            continue;
        };
        let mime = match image::guess_format(&bytes) {
            Ok(image::ImageFormat::Jpeg) => "image/jpeg",
            Ok(image::ImageFormat::Png) => "image/png",
            _ => continue,
        };
        let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let url = format!("data:{mime};base64,{data}");
        {
            let state = app.state::<Shared>();
            let mut inner = lock(&state);
            if inner.account != account {
                return;
            }
            inner.thumbs.insert(camera.mac.clone(), url.clone());
        }
        let mac = camera.mac.clone();
        let _ = app.emit("thumb", Thumb { mac, url });
    }
}

#[tauri::command(async)]
fn init(state: State<'_, Shared>) -> (Snapshot, Vec<Thumb>) {
    let mut inner = lock(&state);
    let thumbs = inner
        .thumbs
        .iter()
        .map(|(mac, url)| Thumb {
            mac: mac.clone(),
            url: url.clone(),
        })
        .collect();
    (inner.snapshot(), thumbs)
}

#[tauri::command(async)]
fn refresh(app: AppHandle) {
    let runtime = lock(&app.state::<Shared>()).runtime.clone();
    if let Some(runtime) = runtime {
        runtime.retry_now();
    }
    spawn_fetch(&app);
}

/// Returns a frame newer than `after`, waiting briefly for one if the camera
/// is sending video, and nothing at once if it is not. The reply is the frame id (8 bytes,
/// little endian) followed by a JPEG.
/// The interface asks for the next frame only when it has drawn the last one,
/// so a slow or hidden window skips frames instead of queueing them.
#[tauri::command]
async fn next_frame(
    state: State<'_, Shared>,
    mac: String,
    focus: bool,
    after: u64,
) -> Result<Response, ()> {
    let receiver = lock(&state)
        .runtime
        .as_ref()
        .and_then(|r| r.subscribe(&mac, focus));
    let Some(mut receiver) = receiver else {
        return Ok(Response::new(Vec::new()));
    };
    let fresh = |f: &Frame| f.at.elapsed() < Duration::from_secs(2);
    if !receiver.borrow().as_ref().is_some_and(fresh) {
        return Ok(Response::new(Vec::new()));
    }
    // `!=` rather than `>`: ids restart when the pipeline does.
    let wait = receiver.wait_for(|f| f.as_ref().is_some_and(|f| f.id != after && fresh(f)));
    let frame = match tokio::time::timeout(Duration::from_secs(1), wait).await {
        Ok(Ok(frame)) => frame.clone(),
        _ => None,
    };
    let body = frame.map_or_else(Vec::new, |frame| {
        let mut body = Vec::with_capacity(8 + frame.jpeg.len());
        body.extend_from_slice(&frame.id.to_le_bytes());
        body.extend_from_slice(&frame.jpeg);
        body
    });
    Ok(Response::new(body))
}

fn runtime(state: &Shared) -> Result<Arc<LiveRuntime>, String> {
    let runtime = lock(state).runtime.clone();
    runtime.ok_or_else(|| "Live video is not running".to_string())
}

/// Older interfaces announce the open camera. Large pictures now start when
/// they are asked for, so there is nothing to do.
#[tauri::command]
fn set_focus() {}

/// Opens a camera's original video, with sound, for a player.
#[tauri::command(async)]
fn open_live(state: State<'_, Shared>, mac: String) -> Result<u32, String> {
    runtime(&state)?.open_viewer(&mac)
}

/// The video since the last call; see `Viewer::next` for the format. Empty
/// when nothing arrived within a second, an error when the player has to open
/// the camera again.
#[tauri::command]
async fn next_live(state: State<'_, Shared>, id: u32) -> Result<Response, String> {
    let runtime = runtime(&state)?;
    let read = tauri::async_runtime::spawn_blocking(move || runtime.read_viewer(id));
    let chunk = read.await.map_err(|e| e.to_string())?;
    chunk.map(Response::new).ok_or_else(|| "The camera was disconnected".to_string())
}

#[tauri::command(async)]
fn close_live(state: State<'_, Shared>, id: u32) {
    if let Ok(runtime) = runtime(&state) {
        runtime.close_viewer(id);
    }
}

#[tauri::command]
async fn diagnose(state: State<'_, Shared>, mac: String) -> Result<Vec<diagnose::Check>, String> {
    let (camera, runtime) = {
        let inner = lock(&state);
        let camera = inner.cameras.iter().find(|c| c.mac == mac).cloned();
        (camera.ok_or("Camera not found")?, inner.runtime.clone())
    };
    tauri::async_runtime::spawn_blocking(move || diagnose::run(&camera, runtime.as_deref()))
        .await
        .map_err(|e| e.to_string())
}

// ---- Cloud events ----------------------------------------------------------

/// Runs a request about cloud events away from the interface.
async fn with_events<T: Send + 'static>(
    state: &State<'_, Shared>,
    work: impl FnOnce(&EventApi) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let tokens = lock(state).tokens.clone().ok_or("You are signed out")?;
    let run = move || {
        let client = make_client()?;
        work(&EventApi { client: &client, tokens: &tokens })
    };
    tauri::async_runtime::spawn_blocking(run).await.map_err(|e| e.to_string())?
}

fn known_event(inner: &Inner, mac: &str, id: &str) -> Result<CloudEvent, String> {
    let events = inner.events.get(mac);
    let event = events.and_then(|events| events.iter().find(|e| e.id == id));
    event.cloned().ok_or_else(|| "That event is no longer available".to_string())
}

#[tauri::command]
async fn load_events(state: State<'_, Shared>, mac: String) -> Result<Vec<EventView>, String> {
    let account = lock(&state).account;
    let macs = vec![mac.clone()];
    let events = with_events(&state, move |api| {
        let now = chrono::Utc::now().timestamp_millis();
        api.list(&macs, now - EVENT_DAYS * 86_400_000, now).map_err(|err| match err {
            FetchError::TokenExpired(msg) => format!("Session expired: {msg}"),
            FetchError::Other(msg) => msg,
        })
    })
    .await?;
    let views = events.iter().map(EventView::of).collect();
    let mut inner = lock(&state);
    if inner.account == account {
        inner.events.insert(mac, events);
    }
    Ok(views)
}

#[derive(Serialize)]
struct FoundEvent {
    mac: String,
    camera: String,
    event: EventView,
}

/// Events from several cameras; no cameras or kinds means all of them.
#[tauri::command]
async fn search_events(
    state: State<'_, Shared>,
    macs: Vec<String>,
    from: i64,
    to: i64,
    kinds: Vec<String>,
    limit: usize,
) -> Result<Vec<FoundEvent>, String> {
    let (account, names) = {
        let inner = lock(&state);
        let wanted = inner.cameras.iter().filter(|c| macs.is_empty() || macs.contains(&c.mac));
        let names = wanted.map(|c| (c.mac.clone(), c.nickname.clone()));
        (inner.account, names.collect::<HashMap<_, _>>())
    };
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let macs: Vec<String> = names.keys().cloned().collect();
    let wanted = move |e: &CloudEvent| kinds.is_empty() || kinds.iter().any(|k| k == e.kind());
    let events = with_events(&state, move |api| {
        // A rare kind may take many pages to find.
        let enough = |all: &[CloudEvent]| all.iter().filter(|e| wanted(e)).count() >= limit;
        let events = api.list_until(&macs, from, to, 60, enough);
        let events = events.map(|all| all.into_iter().filter(wanted).take(limit).collect::<Vec<_>>());
        events.map_err(|err| match err {
            FetchError::TokenExpired(msg) => format!("Session expired: {msg}"),
            FetchError::Other(msg) => msg,
        })
    })
    .await?;
    let mut inner = lock(&state);
    let same_account = inner.account == account;
    let mut found = Vec::new();
    for event in events {
        let Some(camera) = names.get(&event.mac) else { continue };
        found.push(FoundEvent {
            mac: event.mac.clone(),
            camera: camera.clone(),
            event: EventView::of(&event),
        });
        // Pictures and clips are asked for by id.
        if same_account {
            let known = inner.events.entry(event.mac.clone()).or_default();
            if known.iter().all(|e| e.id != event.id) {
                known.push(event);
            }
        }
    }
    Ok(found)
}

/// The picture's bytes, or none when Wyze never stored one.
#[tauri::command]
async fn event_picture(state: State<'_, Shared>, mac: String, id: String) -> Result<Response, String> {
    let event = known_event(&lock(&state), &mac, &id)?;
    // Enough to fill the list quickly without flooding the connection.
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(6);
    let _slot = SLOTS.acquire().await.map_err(|e| e.to_string())?;
    let picture = with_events(&state, move |api| event_media::picture(api, &event)).await?;
    Ok(Response::new(picture.unwrap_or_default()))
}

/// The clip as an MP4 the interface can play.
#[tauri::command]
async fn event_video(state: State<'_, Shared>, mac: String, id: String) -> Result<Response, String> {
    let event = known_event(&lock(&state), &mac, &id)?;
    let clip = with_events(&state, move |api| {
        let path = event_media::clip(api, &event)?;
        std::fs::read(path).map_err(|e| e.to_string())
    })
    .await?;
    Ok(Response::new(clip))
}

// ---- Capture ---------------------------------------------------------------

fn recordings_dir(kind: &str) -> Result<PathBuf, String> {
    let dir = settings::recordings_folder()?.join(kind);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    if cleaned.is_empty() { "camera".to_string() } else { cleaned }
}

fn capture_path(kind: &str, name: &str, extension: &str) -> Result<PathBuf, String> {
    capture_path_at(kind, name, extension, chrono::Utc::now().timestamp_millis())
}

/// A file name that says when the footage was filmed (Unix ms).
fn capture_path_at(kind: &str, name: &str, extension: &str, ts: i64) -> Result<PathBuf, String> {
    let time = chrono::DateTime::from_timestamp_millis(ts).ok_or("That time is not valid")?;
    let stamp = time.with_timezone(&chrono::Local).format("%Y%m%d_%H%M%S");
    let file = format!("{}_{stamp}.{extension}", sanitize_filename(name));
    // two in one second must not overwrite each other
    Ok(media::unused_path(&recordings_dir(kind)?.join(file)))
}

#[tauri::command(async)]
fn screenshot(app: AppHandle, state: State<'_, Shared>, mac: String) -> Result<String, String> {
    let runtime = runtime(&state)?;
    let path = capture_path("screenshots", &mac, "png")?;
    runtime.screenshot(&mac, &path)?;
    let file = NewFile {
        path: &path,
        mac: &mac,
        camera: &camera_name(&state, &mac),
        source: Source::Screenshot,
        ts: None,
    };
    library::register(&app, &file);
    Ok(path.display().to_string())
}

#[tauri::command(async)]
fn start_recording(app: AppHandle, state: State<'_, Shared>, mac: String) -> Result<(), String> {
    {
        let mut inner = lock(&state);
        if inner.recordings.contains_key(&mac) {
            return Err("This camera is already recording".to_string());
        }
        let camera = inner.cameras.iter().find(|c| c.mac == mac);
        let name = camera.ok_or("Camera not found")?.nickname.clone();
        let path = capture_path("videos", &name, "mp4")?;
        let runtime = inner.runtime.clone().ok_or("Live video is not running")?;
        let recording = runtime.record(&mac, path)?;
        inner.recordings.insert(mac, recording);
    }
    emit_state(&app);
    Ok(())
}

/// Ends talking and everything that uses an SD card.
fn end_extras(app: &AppHandle) {
    app.state::<talk::Talk>().stop();
    app.state::<sdcard::SdCards>().stop();
}

/// Finishes several recordings side by side, so the wait does not add up.
fn finish_all(recordings: HashMap<String, Capture>) {
    thread::scope(|scope| {
        for recording in recordings.into_values() {
            scope.spawn(|| recording.finish());
        }
    });
}

fn camera_name(state: &Shared, mac: &str) -> String {
    let inner = lock(state);
    let camera = inner.cameras.iter().find(|c| c.mac == mac);
    camera.map(|c| c.nickname.clone()).unwrap_or_default()
}

// turns a finished .mkv into an .mp4 and lists it
fn add_recording(
    app: &AppHandle,
    mac: &str,
    path: &Path,
    source: Source,
    ts: Option<i64>,
) -> PathBuf {
    let file = NewFile {
        path,
        mac,
        camera: &camera_name(&app.state::<Shared>(), mac),
        source,
        ts,
    };
    library::add_video(app, &file)
}

/// Ends a recording and lists its files. Returns the first of them.
fn keep_recording(app: &AppHandle, mac: &str, recording: Capture) -> Result<PathBuf, String> {
    let done = recording.finish();
    let error = done.error;
    let saved = done.files.iter().map(|f| add_recording(app, mac, f, Source::Recording, None));
    let saved: Vec<PathBuf> = saved.collect();
    saved.into_iter().next().ok_or_else(|| {
        error.unwrap_or_else(|| "The camera sent no video, so nothing was saved".to_string())
    })
}

#[tauri::command(async)]
fn stop_recording(app: AppHandle, state: State<'_, Shared>, mac: String) -> Result<String, String> {
    let recording = lock(&state).recordings.remove(&mac);
    let recording = recording.ok_or("This camera is not recording")?;
    emit_state(&app);
    keep_recording(&app, &mac, recording).map(|path| path.display().to_string())
}

#[tauri::command]
async fn save_replay(
    app: AppHandle,
    state: State<'_, Shared>,
    mac: String,
    seconds: u64,
) -> Result<String, String> {
    if ![10, 30, 60].contains(&seconds) {
        return Err("Choose 10, 30 or 60 seconds".to_string());
    }
    if !settings::current().recording.replay {
        return Err("Instant replay is off. You can turn it on under Settings, Recording.".to_string());
    }
    let (runtime, name) = {
        let inner = lock(&state);
        let camera = inner.cameras.iter().find(|c| c.mac == mac);
        let name = camera.ok_or("Camera not found")?.nickname.clone();
        (inner.runtime.clone(), name)
    };
    let runtime = runtime.ok_or("Live video is not running")?;
    let path = capture_path("videos", &format!("{name}_last{seconds}s"), "mp4")?;
    // The name says when it was saved, the library when it was filmed.
    let start = chrono::Utc::now().timestamp_millis() - seconds as i64 * 1000;
    tauri::async_runtime::spawn_blocking(move || {
        runtime.save_replay(&mac, Duration::from_secs(seconds), &path)?;
        let path = add_recording(&app, &mac, &path, Source::Replay, Some(start));
        Ok(path.display().to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command(async)]
fn open_folder(kind: String) -> Result<(), String> {
    let kind = match kind.as_str() {
        "screenshots" => "screenshots",
        "videos" => "videos",
        _ => return Err("Unknown folder".to_string()),
    };
    platform::open_folder(&recordings_dir(kind)?)
}

// ---- Library, stats and controls --------------------------------------------

#[tauri::command(async)]
fn stats(
    state: State<'_, Shared>,
    library: State<'_, Library>,
    sampler: State<'_, Sampler>,
) -> Stats<Vec<StreamHealth>> {
    let streams = runtime(&state).map(|r| r.health()).unwrap_or_default();
    sampler.stats(&library.root(), library.bytes(), streams)
}

struct CameraLinks(Shared);

impl LinkSource for CameraLinks {
    fn facts(&self, mac: &str) -> Option<CameraFacts> {
        let inner = lock(&self.0);
        let camera = inner.cameras.iter().find(|c| c.mac == mac)?;
        Some(CameraFacts {
            mac: camera.mac.clone(),
            model: camera.product_model.clone(),
            firmware: camera.firmware_ver.clone(),
            ip: camera.ip.clone(),
        })
    }

    fn open(&self, mac: &str) -> Result<Arc<dyn CameraLink>, LinkError> {
        let runtime = lock(&self.0).runtime.clone();
        let camera = runtime.and_then(|r| r.camera(mac)).ok_or_else(|| {
            LinkError::Failed("The camera isn't connected right now".to_string())
        })?;
        Ok(Arc::new(camera_link::Link(camera)))
    }
}

struct CameraCloud(Shared);

impl CloudActions for CameraCloud {
    fn run(&self, camera: &CameraFacts, action: CloudAction) -> Result<(), String> {
        let client = make_client()?;
        let tokens = lock(&self.0).tokens.clone().ok_or("Sign in first")?;
        let (mac, model) = (&camera.mac, &camera.model);
        let result = cloud_action::run_action(&client, &tokens, mac, model, action);
        let mut inner = lock(&self.0);
        match result {
            Ok(()) => {
                if action != CloudAction::Restart
                    && let Some(camera) = inner.cameras.iter_mut().find(|c| c.mac == *mac)
                {
                    camera.switched_off = Some(action == CloudAction::PowerOff);
                }
                Ok(())
            }
            // The next refresh of the camera list renews the sign-in. Two
            // renewals at the same time could end the session.
            Err(FetchError::TokenExpired(_)) => {
                inner.last_fetch = None;
                Err("The sign-in is being renewed. Try again in a moment.".to_string())
            }
            Err(FetchError::Other(why)) => Err(why),
        }
    }

    fn is_off(&self, camera: &CameraFacts) -> Option<bool> {
        lock(&self.0).cameras.iter().find(|c| c.mac == camera.mac)?.switched_off
    }
}

// ---- Startup ---------------------------------------------------------------

/// Once a second: refresh the camera list when due, and notice a recording
/// that ended by itself.
/// How long a camera may be gone before that is worth a notification.
const TROUBLE: Duration = Duration::from_secs(60);

fn spawn_ticker(app: AppHandle) {
    thread::spawn(move || {
        loop {
            thread::sleep(Duration::from_secs(1));
            let state = app.state::<Shared>();
            let limit = u64::from(settings::current().recording.max_minutes) * 60;
            let too_long = |r: &Capture| limit > 0 && r.started.elapsed().as_secs() >= limit;
            let (due, ended, changed, troubled) = {
                let mut inner = lock(&state);
                let due = inner.tokens.is_some()
                    && !inner.fetching
                    && inner.last_fetch.is_none_or(|t| t.elapsed() >= REFRESH_EVERY);
                let ended: Vec<(String, Capture)> = inner
                    .recordings
                    .extract_if(|_, r| r.is_over() || too_long(r))
                    .collect();
                let (changed, troubled) = watch_connections(&mut inner);
                (due, ended, changed, troubled)
            };
            if changed || !ended.is_empty() {
                emit_state(&app);
            }
            for camera in troubled {
                let title = format!("Can't connect to {}", camera.nickname);
                let body = "The app keeps trying";
                let kind = notify::Kind::ConnectionFailed;
                notify::raise(&app, kind, &camera.mac, &camera.nickname, &title, body);
            }
            for (mac, recording) in ended {
                let app = app.clone();
                let planned = !recording.is_over();
                // Writing the index of a long file takes a moment.
                thread::spawn(move || end_recording(&app, &mac, recording, planned));
            }
            if due {
                spawn_fetch(&app);
            }
        }
    });
}

/// Whether a camera connected or dropped out since the last look, and the
/// cameras that Wyze calls online but that have been unreachable for a while.
fn watch_connections(inner: &mut Inner) -> (bool, Vec<Camera>) {
    let Some(runtime) = inner.runtime.clone() else {
        let changed = !inner.connected.is_empty();
        inner.connected.clear();
        inner.troubled.clear();
        return (changed, Vec::new());
    };
    let live = |c: &&Camera| runtime.is_live(&c.mac);
    let connected: HashSet<String> =
        inner.cameras.iter().filter(live).map(|c| c.mac.clone()).collect();
    let changed = connected != inner.connected;
    inner.troubled.retain(|mac| !connected.contains(mac));
    inner.connected = connected;
    let mut troubled = Vec::new();
    for camera in &inner.cameras {
        let down = runtime.down_for(&camera.mac).is_some_and(|d| d > TROUBLE);
        // An offline camera has its own notification.
        if down
            && camera.online
            && camera.switched_off != Some(true)
            && inner.troubled.insert(camera.mac.clone()) {
            troubled.push(camera.clone());
        }
    }
    (changed, troubled)
}

/// Saves a recording that nobody stopped: it reached the time limit, or it
/// could not go on.
fn end_recording(app: &AppHandle, mac: &str, recording: Capture, planned: bool) {
    let saved = keep_recording(app, mac, recording);
    if planned && let Ok(path) = &saved {
        let detail = format!("It reached the time limit. Saved to {}", path.display());
        notify(app, "ok", "Recording finished", detail);
        return;
    }
    let detail = match saved {
        Ok(path) => format!("Saved what was recorded to {}", path.display()),
        Err(err) => err,
    };
    let name = camera_name(&app.state::<Shared>(), mac);
    let kind = notify::Kind::RecordingFailed;
    notify::raise(app, kind, mac, &name, "Recording stopped", &detail);
    notify(app, "error", "Recording stopped", detail);
}

/// Gives the window the chosen theme, and the Windows 11 title bar the app's
/// background colour.
fn tint_title_bar(window: &WebviewWindow) {
    let theme = settings::current().appearance.theme.light().map(tone);
    let _ = window.set_theme(theme);
    paint_title_bar(window, theme.or_else(|| window.theme().ok()));
}

fn tone(light: bool) -> tauri::Theme {
    if light { tauri::Theme::Light } else { tauri::Theme::Dark }
}

#[cfg(not(windows))]
fn paint_title_bar(_: &WebviewWindow, _: Option<tauri::Theme>) {}

/// `windows` is what Windows itself wears, for the theme that follows it.
#[cfg(windows)]
fn paint_title_bar(window: &WebviewWindow, windows: Option<tauri::Theme>) {
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: *mut std::ffi::c_void,
            attribute: u32,
            value: *const u32,
            size: u32,
        ) -> i32;
    }
    const DWMWA_CAPTION_COLOR: u32 = 35;
    let chosen = settings::current().appearance.theme;
    let background = chosen.background(windows == Some(tauri::Theme::Light));
    // Windows wants blue first.
    let background_bgr = background.swap_bytes() >> 8;
    if let Ok(hwnd) = window.hwnd() {
        // SAFETY: the handle belongs to a live window and the value is a u32.
        // Older Windows versions return an error, which is harmless.
        unsafe { DwmSetWindowAttribute(hwnd.0, DWMWA_CAPTION_COLOR, &background_bgr, 4) };
    }
}

fn restore_session() -> Inner {
    let mut inner = Inner {
        ..Default::default()
    };
    offline::set(settings::current().network.offline);
    inner.offline_ready = offline::recall().is_some();
    if let Some(saved) = session::load() {
        inner.email = saved.email;
        if inner.email.is_empty()
            && let Some(claims) = decode_token_claims(&saved.access_token)
        {
            inner.email = claims.email;
        }
        inner.tokens = Some(Tokens {
            access_token: saved.access_token,
            refresh_token: saved.refresh_token,
            user_id: saved.user_id,
        });
    }
    inner
}

pub fn shut_down(app: &AppHandle) {
    session::leave();
    let (runtime, recordings) = {
        let state = app.state::<Shared>();
        let mut inner = lock(&state);
        // Keeps a fetch that is still running from starting new streams.
        inner.account += 1;
        inner.tokens = None;
        let recordings = std::mem::take(&mut inner.recordings);
        (inner.runtime.take(), recordings)
    };
    finish_all(recordings);
    if let Some(runtime) = runtime {
        runtime.stop();
    }
    event_media::clear();
}

fn main() {
    let mut listener = session::claim();
    if listener.is_none() {
        if session::show_running_copy() {
            return;
        }
        // The copy that installed this version may still be on its way out.
        for _ in 0..20 {
            thread::sleep(Duration::from_millis(100));
            listener = session::claim();
            if listener.is_some() {
                break;
            }
        }
    }
    if !platform::TEST_COPY {
        platform::take_over_old_data(IDENTIFIER);
        platform::forget_link();
    }

    event_media::clear();
    let shared: Shared = Arc::new(Mutex::new(restore_session()));
    let app = tauri::Builder::default();
    #[cfg(unix)]
    let app = app.plugin(tauri_plugin_dialog::init());
    #[cfg(target_os = "linux")]
    let app = match media_server::plugin() {
        Ok(server) => app.plugin(server),
        Err(err) => {
            eprintln!("recordings can't be played: {err}");
            app
        }
    };
    app.plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updater::Updates::default())
        // from here to register_asynchronous_uri_scheme_protocol
        .manage(Controls {
            links: Box::new(CameraLinks(shared.clone())),
            cloud: Box::new(CameraCloud(shared.clone())),
        })
        .manage(Library::new(settings::recordings_folder().unwrap_or_default()))
        .manage(media::Cache::in_temp())
        .manage(sdcard::SdCards::default())
        .manage(talk::Talk::default())
        .manage(Sampler::default())
        .register_asynchronous_uri_scheme_protocol("media", media::protocol)
        .manage(shared)
        .manage(small::Small::default())
        .invoke_handler(tauri::generate_handler![
            init,
            sign_in,
            submit_code,
            resend_code,
            cancel_code,
            open_key_page,
            sign_out,
            refresh,
            next_frame,
            set_focus,
            open_live,
            next_live,
            close_live,
            diagnose,
            load_events,
            search_events,
            event_picture,
            event_video,
            set_offline,
            sdcard::sd_recordings,
            sdcard::open_sd,
            sdcard::save_sd,
            sdcard::cancel_sd,
            talk::audio_devices,
            talk::start_talk,
            talk::stop_talk,
            screenshot,
            start_recording,
            stop_recording,
            save_replay,
            open_folder,
           
            library::library,
            library::library_delete,
            library::library_reveal,
            library::export_clip,
            stats,
            controls::camera_controls,
            controls::set_camera_control,
            controls::ptz,
            settings::get_settings,
            settings::set_settings,
            settings::app_info,
            settings::pick_folder,
            notify::notifications,
            notify::clear_notifications,
            notify::mark_notifications_read,
            notify::mute_notifications,
            notify::muted_until,
            updater::update_status,
            updater::check_update,
            updater::install_update,
            small::open_small,
            small::small_showing,
            small::close_small,
            small::drag_small,
            small::fit_small,
        ])
        .on_window_event(startup::on_window_event)
        .setup(move |app| {
            if let Some(window) = app.get_webview_window("main") {
                tint_title_bar(&window);
                if platform::TEST_COPY {
                    let _ = window.set_title("Ryze (test)");
                }
            }
            startup::init(app);
            let handle = app.handle().clone();
            if let Some(listener) = listener {
                let handle = handle.clone();
                session::listen(listener, move || startup::show_window(&handle));
            }
            if offline::is_on() {
                let handle = handle.clone();
                thread::spawn(move || resume_offline(&handle));
            }
            spawn_fetch(&handle);
            let shared = handle.state::<Shared>().inner().clone();
            let cards = handle.clone();
            cleanup::spawn(handle.clone(), move || {
                let inner = lock(&shared);
                let recordings = inner.recordings.values().map(|r| r.path.clone());
                recordings.chain(cards.state::<sdcard::SdCards>().open_files()).collect()
            });
            updater::spawn(handle.clone());
            spawn_ticker(handle);
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to start Ryze")
        .run(|app, event| match event {
            RunEvent::Exit => shut_down(app),
            #[cfg(target_os = "macos")]
            RunEvent::Reopen { .. } => startup::show_window(app),
            _ => {}
        });
}
