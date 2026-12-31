//! `Ctx`: everything a screen needs. It is `Copy`, so closures can just use it.
//! Get it with `Ctx::get()` inside any component.

use std::{collections::HashMap, rc::Rc, sync::Arc};

use leptos::{
    prelude::*,
    task::{spawn_local, tick},
};
use web_sys::Element;

use crate::{
    api::*,
    camera::{editor::Editor, grid::Grid},
    dom::{self, now},
    live::{GIVE_UP_AFTER, Stage},
    player::Source,
    tauri::invoke,
    transition::transition,
    views::Views,
};

/// Where the user is, ignoring whether they are signed in.
#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    Grid,
    /// One camera, by MAC address.
    Camera(String),
    /// One of the screens in `src/screens`, by id.
    Page {
        id: String,
        param: Option<String>,
    },
}

/// What is on the page right now.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// Nothing has arrived from Rust yet.
    Boot,
    Login,
    /// The question after the first sign-in.
    Welcome,
    Grid,
    Detail(String),
    Page(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    Live,
    #[default]
    Connecting,
    NoVideo,
    Offline,
}

impl Status {
    /// The value of `data-s`, which app.css uses for the colours.
    pub fn code(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Connecting => "connecting",
            Self::NoVideo => "novideo",
            Self::Offline => "offline",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Live => "Live",
            Self::Connecting => "Connecting",
            Self::NoVideo => "No video",
            Self::Offline => "Offline",
        }
    }
}

/// The button in a toast.
#[derive(Clone)]
pub struct Action {
    pub label: &'static str,
    pub run: Arc<dyn Fn() + Send + Sync>,
}

impl Action {
    pub fn new(label: &'static str, run: impl Fn() + Send + Sync + 'static) -> Self {
        Self { label, run: Arc::new(run) }
    }
}

#[derive(Clone)]
pub struct Toast {
    pub id: u32,
    pub kind: ToastKind,
    pub title: String,
    pub detail: String,
    pub action: Option<Action>,
}

#[derive(Clone, Copy)]
pub struct Ctx {
    /// The last full state from Rust.
    pub snapshot: RwSignal<Snapshot>,
    pub cameras: Memo<Vec<Camera>>,
    /// Local network only: nothing may call a cloud command while this is true.
    pub offline: Memo<bool>,
    /// Read only. Change it with `save_settings`.
    pub settings: ReadSignal<Settings>,
    set_settings: WriteSignal<Settings>,
    /// Saves that are still on their way.
    /// What Rust last said the settings are. `None` until it did.
    saved: StoredValue<Option<Settings>>,
    saving: StoredValue<u32>,

    pub route: RwSignal<Route>,
    pub place: Memo<Place>,
    /// The question after signing in still has to be answered.
    unasked: RwSignal<bool>,
    /// Where "back" goes from a camera.
    came_from: StoredValue<Route>,
    /// The camera being opened. Like the route, but set before the transition runs.
    pub wanted: RwSignal<Option<String>>,
    /// The camera shown as single full-size pictures, where video can't play.
    pictures: StoredValue<Option<String>>,
    focusing: StoredValue<bool>,

    pub views: Views,
    pub grid: Grid,
    pub editor: Editor,

    statuses: RwSignal<HashMap<String, Status>>,
    /// When each running recording started, on the clock of `dom::now`.
    pub recordings: RwSignal<HashMap<String, f64>>,
    /// The time, moving only while something is recording.
    pub clock: RwSignal<f64>,
    pub thumbs: RwSignal<HashMap<String, String>>,
    /// The open tab beside a camera: a panel's id, or `events`.
    pub panel: RwSignal<&'static str>,
    pub toasts: RwSignal<Vec<Toast>>,
    /// The question before signing out is open.
    pub signing_out: RwSignal<bool>,
    /// The whole app fills the screen. The grid then shows only its cameras.
    pub full: RwSignal<bool>,
    /// What the small window plays, while it is open.
    pub small: RwSignal<Option<Source>>,
    stage: StoredValue<Rc<Stage>, LocalStorage>,
}

impl Ctx {
    pub fn get() -> Self {
        expect_context()
    }

    /// Called once, by the app.
    pub fn provide() -> Self {
        let snapshot = RwSignal::new(Snapshot::default());
        let cameras = Memo::new(move |_| snapshot.with(|s| s.cameras.clone()));
        let (settings, set_settings) = signal(Settings::default());
        let route = RwSignal::new(Route::Grid);
        let views = Views::load();
        let unasked = RwSignal::new(false);
        let place = Memo::new(move |_| {
            let (rev, signed_in) = snapshot.with(|s| (s.rev, s.signed_in));
            match route.get() {
                _ if rev == 0 => Place::Boot,
                _ if !signed_in => Place::Login,
                _ if unasked.get() => Place::Welcome,
                Route::Grid => Place::Grid,
                Route::Camera(mac) => Place::Detail(mac),
                Route::Page { id, .. } => Place::Page(id),
            }
        });
        let ctx = Self {
            snapshot,
            cameras,
            offline: Memo::new(move |_| snapshot.with(|s| s.offline)),
            settings,
            set_settings,
            saved: StoredValue::new(None),
            saving: StoredValue::new(0),
            route,
            place,
            unasked,
            came_from: StoredValue::new(Route::Grid),
            wanted: RwSignal::new(None),
            pictures: StoredValue::new(None),
            focusing: StoredValue::new(false),
            views,
            grid: Grid::new(snapshot, cameras, views),
            editor: Editor::new(),
            statuses: RwSignal::default(),
            recordings: RwSignal::default(),
            clock: RwSignal::new(now()),
            thumbs: RwSignal::default(),
            panel: RwSignal::new("events"),
            toasts: RwSignal::default(),
            signing_out: RwSignal::new(false),
            full: RwSignal::new(false),
            small: RwSignal::new(None),
            stage: StoredValue::new_local(Stage::new()),
        };
        provide_context(ctx);
        ctx
    }

    // ---- Cameras ----

    pub fn stage(self) -> Rc<Stage> {
        self.stage.get_value()
    }

    pub fn camera(self, mac: &str) -> Option<Camera> {
        self.cameras.with(|all| all.iter().find(|c| c.mac == mac).cloned())
    }

    /// The open camera's MAC address.
    pub fn selected(self) -> Option<String> {
        match self.place.get() {
            Place::Detail(mac) => Some(mac),
            _ => None,
        }
    }

    /// Reactive, like the other getters here.
    pub fn status(self, mac: &str) -> Status {
        self.statuses.with(|all| all.get(mac).copied().unwrap_or_default())
    }

    /// Shows one camera, with full-resolution video.
    pub fn open_camera(self, mac: &str) {
        if self.wanted.with_untracked(|w| w.as_deref() == Some(mac)) {
            return;
        }
        let from = self.route.get_untracked();
        if !matches!(from, Route::Camera(_)) {
            self.came_from.set_value(from);
        }
        self.focus_on(Some(mac.to_string()));
        let to = Route::Camera(mac.to_string());
        transition(self, true, move || self.route.set(to));
    }

    /// Leaves the open camera, if there is one.
    pub fn close_camera(self) {
        if self.wanted.with_untracked(Option::is_none) {
            return;
        }
        self.focus_on(None);
        let to = self.came_from.get_value();
        transition(self, true, move || self.route.set(to));
    }

    fn focus_on(self, mac: Option<String>) {
        self.wanted.set(mac);
        self.set_pictures(None);
    }

    /// Shows the open camera as single full-size pictures, for when the player
    /// can't play its video.
    pub fn use_pictures(self, mac: &str) {
        if self.wanted.with_untracked(|w| w.as_deref() == Some(mac)) {
            self.set_pictures(Some(mac.to_string()));
        }
    }

    /// One request at a time, and always ending with the last one asked for,
    /// because overlapping requests could be carried out in the wrong order.
    fn set_pictures(self, mac: Option<String>) {
        self.stage().stop_focus();
        if self.pictures.with_value(|now| *now == mac) {
            return;
        }
        self.pictures.set_value(mac);
        if self.focusing.get_value() {
            return;
        }
        self.focusing.set_value(true);
        spawn_local(async move {
            loop {
                let mac = self.pictures.get_value();
                let asked = invoke(SetFocus { mac: mac.clone() }).await;
                if self.pictures.with_value(|now| *now != mac) {
                    continue;
                }
                if let (Ok(()), Some(mac)) = (asked, mac) {
                    self.stage().start_focus(self, &mac);
                }
                break;
            }
            self.focusing.set_value(false);
        });
    }

    // ---- Moving around ----

    /// Opens a screen from `src/screens`.
    pub fn go(self, id: &str, param: Option<String>) {
        let to = Route::Page { id: id.to_string(), param };
        if self.wanted.with_untracked(Option::is_some) {
            self.focus_on(None);
        }
        let same = matches!(&*self.route.read_untracked(), Route::Page { id: open, .. } if open == id);
        if same {
            self.route.set(to);
        } else {
            transition(self, true, move || self.route.set(to));
        }
    }

    #[allow(dead_code)] // For screens.
    /// What the caller of `go` passed along.
    pub fn param(self) -> Option<String> {
        self.route.with(|route| match route {
            Route::Page { param, .. } => param.clone(),
            _ => None,
        })
    }

    /// Shows the grid with one of the saved views.
    pub fn show_view(self, id: &str) {
        let here = self.route.with_untracked(|r| *r == Route::Grid);
        if here && self.wanted.with_untracked(Option::is_none) && self.views.active_id.with_untracked(|a| a == id) {
            return;
        }
        self.show_view_again(id);
    }

    /// The same, but redraws even when that view is already open.
    pub fn show_view_again(self, id: &str) {
        let id = id.to_string();
        let screens = self.route.with_untracked(|r| *r != Route::Grid) || self.wanted.with_untracked(Option::is_some);
        if self.wanted.with_untracked(Option::is_some) {
            self.focus_on(None);
        }
        transition(self, screens, move || {
            self.views.active_id.set(id);
            self.views.save();
            self.route.set(Route::Grid);
            self.grid.reset();
        });
    }

    /// Makes a change and does what has to follow from it: feeds, statuses, and
    /// the keyboard's place. The future resolves when the page shows it all.
    pub fn settle(self, change: impl FnOnce() + 'static) -> impl Future<Output = ()> + 'static {
        let from = self.place.get_untracked();
        let focused = document().active_element();
        change();
        self.leave_missing_camera();
        let to = self.place.get_untracked();
        let stage = self.stage();
        stage.sync(self);
        if from != to {
            match &to {
                Place::Grid => {
                    self.grid.restart_cycle();
                    stage.redraw_all();
                }
                Place::Detail(mac) => stage.hand_over(mac),
                _ => {}
            }
        }
        self.paint_status();
        async move {
            // Once for effects of the change, once more for effects of those.
            tick().await;
            tick().await;
            crate::shell::sidebar::place_pill();
            if from != to {
                self.keep_focus(&from, &to, focused);
            }
        }
    }

    fn leave_missing_camera(self) {
        let gone = |mac: &str| self.cameras.with_untracked(|all| !all.iter().any(|c| c.mac == mac));
        let left = matches!(&*self.route.read_untracked(), Route::Camera(mac) if gone(mac));
        if left {
            self.route.set(Route::Grid);
            if self.wanted.get_untracked().is_some_and(|mac| gone(&mac)) {
                self.focus_on(None);
            }
        }
    }

    /// Keeps the keyboard's place when the screen it was on goes away.
    fn keep_focus(self, from: &Place, to: &Place, focused: Option<Element>) {
        let was_in = |id| dom::by_id(id).is_some_and(|view| view.contains(focused.as_deref()));
        let target = match (from, to) {
            (Place::Grid, Place::Detail(_)) if was_in("grid-view") => dom::by_id("back"),
            (Place::Detail(mac), Place::Grid) if was_in("detail-view") => self
                .stage()
                .card(mac)
                .canvas
                .parent_element()
                .and_then(|card| card.query_selector(".cover").ok()?)
                .and_then(|cover| wasm_bindgen::JsCast::dyn_into(cover).ok()),
            _ => None,
        };
        if let Some(target) = target {
            dom::focus_quietly(&target, true);
        }
    }

    // ---- State from Rust ----

    pub fn receive(self, next: Snapshot) {
        let last = self.snapshot.with_untracked(|s| (s.rev, s.signed_in));
        // Events and replies can overtake each other; never go back in time.
        if next.rev <= last.0 {
            return;
        }
        let start = |r: &Recording| (r.mac.clone(), now() - r.elapsed_ms);
        self.recordings.set(next.recordings.iter().map(start).collect());
        let flip = next.signed_in != last.1;
        let apply = move || {
            if next.rev <= self.snapshot.with_untracked(|s| s.rev) {
                return;
            }
            let leaving = flip && !next.signed_in;
            self.snapshot.set(next);
            if leaving {
                self.reset();
            }
        };
        if flip && last.0 > 0 {
            transition(self, true, apply);
        } else {
            spawn_local(self.settle(apply));
        }
    }

    fn reset(self) {
        self.route.set(Route::Grid);
        self.grid.reset();
        if self.wanted.with_untracked(Option::is_some) {
            self.focus_on(None);
        }
        self.thumbs.update(HashMap::clear);
    }

    pub fn set_thumb(self, thumb: Thumb) {
        // Pictures come from Rust as data. Nothing here loads from the internet.
        if thumb.url.starts_with("https:") {
            return;
        }
        self.stage().mini_thumb(&thumb.mac, &thumb.url);
        self.thumbs.update(|all| {
            all.insert(thumb.mac, thumb.url);
        });
    }

    /// Everything that depends on time rather than on a snapshot. Only touches
    /// the signals when something really changed.
    pub fn paint_status(self) {
        let stage = self.stage();
        let next: HashMap<String, Status> = self.cameras.with_untracked(|cameras| {
            let status = |c: &Camera| {
                if stage.live(&c.mac) {
                    Status::Live
                } else if !c.online {
                    Status::Offline
                } else if c.streamable && now() - stage.since(&c.mac) < GIVE_UP_AFTER {
                    Status::Connecting
                } else {
                    Status::NoVideo
                }
            };
            cameras.iter().map(|c| (c.mac.clone(), status(c))).collect()
        });
        if self.statuses.with_untracked(|last| *last != next) {
            self.statuses.set(next);
        }
        if self.recordings.with_untracked(|r| !r.is_empty()) {
            self.clock.set(now());
        }
    }

    /// How long this camera has been recording, in milliseconds.
    pub fn recording_for(self, mac: &str) -> Option<f64> {
        let start = self.recordings.with(|all| all.get(mac).copied())?;
        Some((self.clock.get() - start).max(0.0))
    }

    // ---- Commands ----

    pub fn toast(self, kind: ToastKind, title: impl Into<String>, detail: impl Into<String>, action: Option<Action>) {
        let (title, detail) = (title.into(), detail.into());
        self.toasts.update(|all| {
            let id = all.last().map_or(1, |t| t.id + 1);
            all.retain(|t| (&t.title, &t.detail) != (&title, &detail));
            let extra = all.len().saturating_sub(2);
            all.drain(..extra);
            all.push(Toast { id, kind, title, detail, action });
        });
    }

    /// Runs a command, and shows a toast when it fails.
    pub async fn attempt<C: Command>(self, command: C, failure: &str) -> Option<C::Reply> {
        invoke(command).await.map_err(|error| self.toast(ToastKind::Error, failure, error, None)).ok()
    }

    /// `attempt` for when nothing has to happen afterwards.
    pub fn send<C: Command + 'static>(self, command: C, failure: &'static str) {
        spawn_local(async move {
            self.attempt(command, failure).await;
        });
    }

    pub fn open_folder(self, kind: Folder) {
        self.send(OpenFolder { kind }, "Couldn’t open the folder");
    }

    pub fn folder_action(self, kind: Folder) -> Option<Action> {
        Some(Action::new("Open folder", move || self.open_folder(kind)))
    }

    /// Local network only, or not. A new snapshot follows when it worked.
    pub fn set_offline(self, on: bool) {
        self.save_settings(|s| s.network.offline = on);
    }

    // ---- Settings ----

    /// Settings that arrived from Rust.
    pub fn receive_settings(self, next: Settings) {
        self.saved.set_value(Some(next.clone()));
        // With a save on its way, its reply will have everything.
        if self.saving.get_value() == 0 && self.settings.with_untracked(|last| *last != next) {
            self.set_settings.set(next);
        }
    }

    /// When that fails, the page goes back to the last settings it knows.
    pub async fn load_settings(self) {
        match invoke(GetSettings {}).await {
            Ok(settings) => {
                // Only at the start, so that it never comes up in between.
                if self.saved.with_value(Option::is_none) {
                    self.unasked.set(!settings.startup.welcomed);
                }
                self.receive_settings(settings);
            }
            Err(_) => {
                if self.saving.get_value() == 0 {
                    self.set_settings.set(self.saved.get_value().unwrap_or_default());
                }
            }
        }
    }

    /// Changes the settings at once and saves them. When that fails, a toast
    /// says why and the settings go back to what Rust has. Until the settings
    /// were read nothing is saved, or defaults would replace the user's own.
    pub fn save_settings(self, change: impl FnOnce(&mut Settings)) {
        let mut next = self.settings.get_untracked();
        change(&mut next);
        self.set_settings.set(next.clone());
        if self.saved.with_value(Option::is_none) {
            spawn_local(async move {
                self.load_settings().await;
                let detail = if self.saved.with_value(Option::is_some) {
                    "They hadn’t been read yet. Now they have, so try again."
                } else {
                    "The app can’t read your settings right now. Nothing was changed."
                };
                self.toast(ToastKind::Error, "Couldn’t save that setting", detail, None);
            });
            return;
        }
        self.saving.update_value(|n| *n += 1);
        spawn_local(async move {
            let saved = self.attempt(SetSettings { settings: next }, "Couldn’t save that setting").await;
            self.saving.update_value(|n| *n -= 1);
            match saved {
                Some(settings) => self.receive_settings(settings),
                None => self.load_settings().await,
            }
        });
    }

    /// Goes on to the cameras, also when saving fails: then it asks again at
    /// the next start.
    pub fn answer_welcome(self, replay: bool) {
        if !self.unasked.get_untracked() {
            return;
        }
        self.save_settings(|s| {
            s.recording.replay = replay;
            s.startup.welcomed = true;
        });
        transition(self, true, move || self.unasked.set(false));
    }

    /// Less motion, because Windows or the settings ask for it.
    pub fn calm(self) -> bool {
        self.settings.with_untracked(|s| s.appearance.reduce_motion)
            || window()
                .match_media("(prefers-reduced-motion: reduce)")
                .is_ok_and(|query| query.is_some_and(|q| q.matches()))
    }

    // ---- Full screen ----

    /// Fills the screen with this element, or goes back. Esc also leaves.
    /// A player can do this while the whole app already fills the screen.
    pub fn toggle_fullscreen(self, element: &Element) {
        if document().fullscreen_element().as_ref() == Some(element) {
            document().exit_fullscreen();
        } else {
            dom::fullscreen(element);
        }
    }
}
