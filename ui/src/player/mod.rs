//! The video player: live cameras, SD card playback and files.
//!
//! `mod.rs` holds what others use and the parts of the picture, `session.rs`
//! streams from a camera through Media Source, `controls.rs` is the bar.

mod controls;
mod menu;
mod pace;
mod packets;
mod session;
mod talk;
mod zoom;

use std::rc::Rc;

use leptos::{ev, html, prelude::*, task::spawn_local};
use serde::{Deserialize, Serialize};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Element, HtmlVideoElement, KeyboardEvent};

use crate::{
    api::{CloseSmall, OpenSmall, Showing, SmallClosed, ToastKind},
    ctx::Ctx,
    dom::{self, Timer},
    tauri::{invoke, listen},
    ui::{icon, text},
};
use controls::Bar;
use session::Session;
use zoom::{Map, Zoom};

/// What to play.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Source {
    /// The camera's original video, with sound.
    Live { mac: String },
    /// The SD card, from this moment on (Unix milliseconds).
    Sd { mac: String, start: f64 },
    /// A finished video: `file_url(id)` or a `blob:` address.
    File { url: String },
}

impl Source {
    fn mac(&self) -> Option<&str> {
        match self {
            Self::Live { mac } | Self::Sd { mac, .. } => Some(mac),
            Self::File { .. } => None,
        }
    }

    fn kind(&self) -> Kind {
        match self {
            Self::Live { .. } => Kind::Live,
            Self::Sd { .. } => Kind::Sd,
            Self::File { .. } => Kind::File,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Live,
    Sd,
    File,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    /// No source.
    #[default]
    Idle,
    Loading,
    Playing,
    Paused,
    Ended,
    /// A sentence for the user. The player shows it, with "Try again".
    Failed(String),
}

impl State {
    fn code(&self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Loading => "loading",
            Self::Playing => "playing",
            Self::Paused => "paused",
            Self::Ended => "ended",
            Self::Failed(_) => "failed",
        }
    }
}

/// Reads and steers a [`Player`] from outside. Make one with `Remote::new()`,
/// pass it in, and use it anywhere: it is `Copy`.
#[derive(Clone, Copy)]
pub struct Remote {
    pub state: RwSignal<State>,
    /// Seconds from the start of the file, or since playback was opened.
    pub time: RwSignal<f64>,
    /// Seconds. Files only; 0 while unknown.
    pub duration: RwSignal<f64>,
    /// When the picture on screen was taken, in Unix milliseconds. Live and SD.
    pub clock: RwSignal<Option<f64>>,
    /// No sound, because it is muted.
    pub silent: RwSignal<bool>,
    /// What was asked for and not done yet, in order.
    orders: RwSignal<Vec<Order>>,
}

/// Something the remote asks of the player.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Order {
    Play,
    Pause,
    Seek(f64),
    Retry,
    Sound,
    Small,
}

#[allow(dead_code)] // For the SD card panel and the library.
impl Remote {
    pub fn new() -> Self {
        Self {
            state: RwSignal::default(),
            time: RwSignal::default(),
            duration: RwSignal::default(),
            clock: RwSignal::default(),
            silent: RwSignal::default(),
            orders: RwSignal::default(),
        }
    }

    pub fn play(self) {
        self.ask(Order::Play);
    }

    pub fn pause(self) {
        self.ask(Order::Pause);
    }

    fn ask(self, order: Order) {
        self.orders.update(|all| all.push(order));
    }

    /// Files: seconds from the start. SD: Unix milliseconds. Doesn't start or
    /// stop playing.
    pub fn seek(self, to: f64) {
        self.ask(Order::Seek(to));
    }

    pub fn toggle_sound(self) {
        self.ask(Order::Sound);
    }

    /// Into the small window that stays on top, or back out of it.
    pub fn to_small(self) {
        self.ask(Order::Small);
    }

    pub fn retry(self) {
        self.ask(Order::Retry);
    }
}

/// Numbers for the frame information, once a second while it is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Numbers {
    width: u32,
    height: u32,
    fps: f64,
    kbps: f64,
    dropped: u32,
}

/// What the parts of one player share.
#[derive(Clone, Copy)]
struct Deck {
    ctx: Ctx,
    source: Signal<Option<Source>>,
    remote: Remote,
    range: Signal<Option<(f64, f64)>>,
    video: NodeRef<html::Video>,
    root: NodeRef<html::Div>,
    session: StoredValue<Option<Rc<Session>>, LocalStorage>,
    /// The user wants it to run. The state says whether it does.
    wants: RwSignal<bool>,
    speed: RwSignal<f64>,
    /// Sound of files, which have no camera to remember it for.
    file_sound: RwSignal<(u32, bool)>,
    /// The stream has a sound track.
    has_sound: RwSignal<bool>,
    /// Silent while the user speaks, against the echo.
    talking: RwSignal<bool>,
    /// Bytes received so far.
    received: StoredValue<f64>,
    title: Signal<String>,
    /// The small window has it now.
    lent: StoredValue<bool>,
    zoom: Zoom,
}

impl Deck {
    fn kind(self) -> Option<Kind> {
        self.source.with(|s| s.as_ref().map(Source::kind))
    }

    fn mac(self) -> Option<String> {
        self.source.with(|s| s.as_ref().and_then(Source::mac).map(str::to_string))
    }

    fn element(self) -> Option<HtmlVideoElement> {
        self.video.get_untracked()
    }

    /// Volume from 0 to 100, and whether it is muted.
    fn sound(self) -> (u32, bool) {
        match self.mac() {
            None => self.file_sound.get(),
            Some(mac) => {
                let settings = self.ctx.settings.read();
                let own = settings.audio.by_camera.get(&mac);
                own.map_or((settings.audio.volume, settings.audio.muted), |own| (own.volume, own.muted))
            }
        }
    }

    fn set_sound(self, volume: u32, muted: bool) {
        match self.source.with_untracked(|s| s.as_ref().and_then(Source::mac).map(str::to_string)) {
            None => self.file_sound.set((volume, muted)),
            Some(mac) => self.ctx.save_settings(|s| {
                s.audio.by_camera.insert(mac, crate::api::CameraAudio { volume, muted });
            }),
        }
    }

    /// Starts over with the source, an SD card from `at` if given.
    fn start(self, at: Option<f64>) {
        self.stop();
        self.remote.time.set(0.0);
        self.remote.duration.set(0.0);
        self.remote.clock.set(None);
        self.wants.set(true);
        let Some(video) = self.element() else { return };
        let Some(source) = self.source.get_untracked() else {
            self.remote.state.set(State::Idle);
            return;
        };
        self.remote.state.set(State::Loading);
        match source {
            Source::File { url } => {
                self.has_sound.set(true);
                video.set_src(&url);
                self.run();
            }
            Source::Live { mac } => self.session.set_value(Some(Session::start(self, video, mac, None))),
            Source::Sd { mac, start } => {
                self.session.set_value(Some(Session::start(self, video, mac, Some(at.unwrap_or(start)))));
            }
        }
    }

    /// Lets go of the camera and of the video.
    fn stop(self) {
        if let Some(session) = self.session.try_update_value(Option::take).flatten() {
            session.close();
        }
        if let Some(video) = self.element() {
            let _ = video.pause();
            if video.has_attribute("src") {
                let _ = video.remove_attribute("src");
                video.load();
            }
        }
    }

    /// Asks the video to play, silently when the browser wants that.
    fn run(self) {
        let Some(video) = self.element() else { return };
        video.set_playback_rate(self.speed.get_untracked());
        let Ok(started) = video.play() else { return };
        spawn_local(async move {
            let refused = JsFuture::from(started).await.is_err_and(|error| {
                js_sys::Reflect::get(&error, &"name".into()).is_ok_and(|name| name == "NotAllowedError")
            });
            if refused && !video.muted() {
                video.set_muted(true);
                if let Ok(started) = video.play() {
                    let _ = JsFuture::from(started).await;
                }
            }
        });
    }

    fn play(self) {
        if matches!(&*self.remote.state.read_untracked(), State::Failed(_)) {
            return self.start(self.remote.clock.get_untracked());
        }
        let ended = *self.remote.state.read_untracked() == State::Ended;
        if ended && self.source.with_untracked(|s| s.as_ref().is_some_and(|s| s.kind() == Kind::Sd)) {
            return self.start(None);
        }
        if self.lent.get_value() {
            self.lent.set_value(false);
            // An SD card was let go of, because it plays only once at a time.
            if self.session.with_value(Option::is_none) && self.kind_now() == Some(Kind::Sd) {
                return self.start(self.remote.clock.get_untracked());
            }
        }
        self.wants.set(true);
        // A session that went to sleep starts its video itself.
        if self.session.with_value(|s| s.as_ref().is_none_or(|s| s.awake())) {
            if let Some(session) = self.session.get_value() {
                session.to_newest();
            }
            self.run();
        } else {
            self.remote.state.set(State::Loading);
        }
    }

    fn pause(self) {
        self.wants.set(false);
        if let Some(video) = self.element() {
            let _ = video.pause();
        }
        self.remote.state.set(State::Paused);
    }

    fn toggle(self) {
        if self.wants.get_untracked() && matches!(&*self.remote.state.read_untracked(), State::Playing | State::Loading)
        {
            self.pause();
        } else {
            self.play();
        }
    }

    /// Files: seconds. SD: Unix milliseconds.
    fn seek(self, to: f64) {
        match self.source.with_untracked(|s| s.as_ref().map(Source::kind)) {
            Some(Kind::File) => {
                if let Some(video) = self.element() {
                    video.set_current_time(to.clamp(0.0, self.remote.duration.get_untracked()));
                    self.remote.time.set(to);
                }
            }
            Some(Kind::Sd) => {
                let wants = self.wants.get_untracked() || *self.remote.state.read_untracked() == State::Ended;
                self.start(Some(to));
                self.wants.set(wants);
            }
            _ => {}
        }
    }

    /// Back or forward by this many seconds.
    fn skip(self, seconds: f64) {
        match self.source.with_untracked(|s| s.as_ref().map(Source::kind)) {
            Some(Kind::File) => self.seek(self.remote.time.get_untracked() + seconds),
            Some(Kind::Sd) => {
                if let Some(clock) = self.remote.clock.get_untracked() {
                    self.seek(clock + seconds * 1000.0);
                }
            }
            _ => {}
        }
    }

    fn obey(self, order: Order) {
        match order {
            Order::Play => self.play(),
            Order::Pause => self.pause(),
            Order::Seek(to) => self.seek(to),
            Order::Sound => {
                let (volume, muted) = untrack(|| self.sound());
                self.set_sound(volume, !muted);
            }
            Order::Small => self.to_small(),
            Order::Retry => self.start(self.remote.clock.get_untracked()),
        }
    }

    fn kind_now(self) -> Option<Kind> {
        self.source.with_untracked(|s| s.as_ref().map(Source::kind))
    }

    /// Hands the video to the small window that stays on top, or takes it back.
    fn to_small(self) {
        let Some(source) = self.source.get_untracked() else { return };
        if self.ctx.small.with_untracked(|s| s.as_ref() == Some(&source)) {
            return spawn_local(async move {
                let _ = invoke(CloseSmall { at: None, back: false }).await;
            });
        }
        let at = match source.kind() {
            Kind::Live => None,
            Kind::Sd => self.remote.clock.get_untracked(),
            Kind::File => Some(self.remote.time.get_untracked()),
        };
        let size = self.element().map_or((0, 0), |v| (v.video_width(), v.video_height()));
        let ratio = if size.0 == 0 || size.1 == 0 { 16.0 / 9.0 } else { f64::from(size.0) / f64::from(size.1) };
        // Live video goes on here too, without sound. The rest moves over.
        if source.kind() != Kind::Live {
            self.pause();
            if source.kind() == Kind::Sd {
                self.stop();
            }
            self.lent.set_value(true);
        }
        let showing = Showing {
            source: source.clone(),
            title: self.title.get_untracked(),
            at,
            muted: untrack(|| self.sound().1),
        };
        self.ctx.small.set(Some(source));
        spawn_local(async move {
            if let Err(why) = invoke(OpenSmall { showing, ratio }).await {
                self.ctx.small.set(None);
                self.ctx.toast(ToastKind::Error, "Picture in picture didn’t open", why, None);
            }
        });
    }

    /// Fills the screen with the player, and with what the page put around it.
    fn fullscreen(self) {
        let Some(root) = self.root.get_untracked() else {
            return;
        };
        let around = root.closest("[data-fullscreen]").ok().flatten();
        self.ctx.toggle_fullscreen(&around.unwrap_or_else(|| root.into()));
    }

    fn keys(self, event: &KeyboardEvent) {
        if event.ctrl_key() || event.alt_key() || event.meta_key() || dom::dialog_open() && !self.in_dialog() {
            return;
        }
        // Only when nothing else has the keyboard.
        let target = event.target().and_then(|t| t.dyn_into::<Element>().ok());
        let ours = target.as_ref().is_none_or(|t| {
            t.tag_name() == "BODY" || self.root.get_untracked().is_some_and(|root| root.contains(Some(t)))
        });
        let is = |what: &str| target.as_ref().is_some_and(|t| t.matches(what).unwrap_or(false));
        // A slider someone went to with Tab keeps the keys that move it.
        let moves = event.key().starts_with("Arrow");
        let field = is("input:not([type=range]), select, textarea") || moves && is("input[type=range]");
        let button = target.as_ref().is_some_and(|t| t.tag_name() == "BUTTON");
        if !ours || field || self.root.get_untracked().is_none_or(|root| root.offset_width() == 0) {
            return;
        }
        let (volume, muted) = untrack(|| self.sound());
        // On an SD card these zoom the timeline.
        let live = self.kind_now() == Some(Kind::Live);
        match event.key().as_str() {
            " " if button => return,
            " " | "k" => self.toggle(),
            "m" => self.set_sound(volume, !muted),
            "f" => self.fullscreen(),
            "+" | "=" if live => self.zoom.step(true),
            "-" if live => self.zoom.step(false),
            "0" if live => self.zoom.reset(),
            "ArrowLeft" => self.skip(-5.0),
            "ArrowRight" => self.skip(5.0),
            "ArrowUp" => self.set_sound((volume + 5).min(100), false),
            "ArrowDown" => self.set_sound(volume.saturating_sub(5), muted),
            _ => return,
        }
        event.prevent_default();
    }

    fn in_dialog(self) -> bool {
        self.root.get_untracked().is_some_and(|root| root.closest("dialog[open]").is_ok_and(|d| d.is_some()))
    }
}

#[component]
pub fn Player(
    /// `None` shows an empty player. A new value starts over.
    #[prop(into)]
    source: Signal<Option<Source>>,
    #[prop(optional)] remote: Option<Remote>,
    /// Shown over the picture, like the camera's name.
    #[prop(optional, into)]
    title: Signal<String>,
    /// SD only: the part of the day the timeline covers, in Unix milliseconds.
    /// Without it there is no timeline.
    #[prop(optional, into)]
    range: Signal<Option<(f64, f64)>>,
    /// Extra buttons for the control bar.
    #[prop(optional, into)]
    actions: ViewFn,
) -> impl IntoView {
    let ctx = Ctx::get();
    let source = Signal::from(Memo::new(move |_| source.get()));
    let volume = ctx.settings.with_untracked(|s| s.audio.volume);
    let deck = Deck {
        ctx,
        source,
        remote: remote.unwrap_or_else(Remote::new),
        range,
        video: NodeRef::new(),
        root: NodeRef::new(),
        session: StoredValue::new_local(None),
        wants: RwSignal::new(true),
        speed: RwSignal::new(1.0),
        file_sound: RwSignal::new((volume, false)),
        has_sound: RwSignal::new(false),
        talking: RwSignal::new(false),
        received: StoredValue::new(0.0),
        title,
        lent: StoredValue::new(false),
        zoom: Zoom::new(),
    };
    let zoom = deck.zoom;
    zoom.apply(deck);
    let remote = deck.remote;
    // One that was used before may still hold what the last player was told.
    remote.orders.set(Vec::new());

    Effect::new(move |_| {
        source.track();
        if deck.video.get().is_some() {
            untrack(|| deck.start(None));
        }
    });
    Effect::new(move |_| {
        if !remote.orders.read().is_empty() {
            let orders = remote.orders.try_update_untracked(std::mem::take).unwrap_or_default();
            untrack(|| orders.into_iter().for_each(|order| deck.obey(order)));
        }
    });
    Effect::new(move |_| {
        let (volume, muted) = deck.sound();
        remote.silent.set(muted);
        // The small window has the sound of what plays in both.
        let twice = deck.ctx.small.with(|small| small.as_ref().is_some_and(|s| s.kind() == Kind::Live && s.mac() == deck.mac().as_deref()));
        let silent = muted || twice || deck.talking.get();
        if let Some(video) = deck.video.get() {
            video.set_volume(f64::from(volume.min(100)) / 100.0);
            video.set_muted(silent);
        }
    });
    Effect::new(move |_| {
        let speed = deck.speed.get();
        if let Some(video) = deck.video.get() {
            video.set_playback_rate(speed);
        }
    });
    output_device(deck);
    listen::<SmallClosed>(move |end| {
        let ours = deck.source.with_untracked(|s| s.is_some() && *s == end.showing.map(|s| s.source));
        if !ours || !deck.lent.get_value() {
            return;
        }
        match (deck.kind_now(), end.at) {
            (Some(Kind::File), Some(at)) => deck.seek(at),
            (Some(Kind::Sd), Some(at)) => remote.clock.set(Some(at)),
            _ => {}
        }
        if end.back {
            deck.play();
        }
    });
    let keys = window_event_listener(ev::keydown, move |event| deck.keys(&event));
    let held = StoredValue::new_local(None::<HtmlVideoElement>);
    deck.video.on_load(move |video| held.set_value(Some(video)));
    on_cleanup(move || {
        keys.remove();
        if let Some(session) = deck.session.try_update_value(Option::take).flatten() {
            session.close();
        }
        // A video that left the page would play on until it is collected.
        if let Some(video) = held.try_update_value(Option::take).flatten() {
            let _ = video.pause();
            let _ = video.remove_attribute("src");
            video.load();
        }
    });

    // The controls hide when the mouse rests.
    let active = RwSignal::new(false);
    let resting = StoredValue::new_local(None::<Timer>);
    let wake = move |_| {
        if !active.get_untracked() {
            active.set(true);
        }
        resting.set_value(Timer::start(2500, move || {
            active.try_set(false);
        }));
    };

    let playing = move || {
        if deck.wants.get_untracked() {
            remote.state.set(State::Playing);
        }
    };
    let waiting = move || {
        if deck.wants.get_untracked() && *remote.state.read_untracked() == State::Playing {
            remote.state.set(State::Loading);
        }
    };
    let is_file = move || deck.source.with_untracked(|s| s.as_ref().is_some_and(|s| s.kind() == Kind::File));
    let moved = move || {
        let Some(video) = deck.element() else { return };
        remote.time.set(video.current_time());
        if let Some(session) = deck.session.get_value() {
            session.tell_time(video.current_time());
        }
    };
    let failed = move || {
        // A stream notices by itself, and mends it.
        if is_file() && deck.element().is_some_and(|v| v.error().is_some()) {
            remote.state.set(State::Failed("This video can’t be played. The file may be damaged or gone.".into()));
        }
    };
    let measured = move || {
        if let Some(length) = deck.element().map(|v| v.duration()).filter(|d| d.is_finite() && is_file()) {
            remote.duration.set(length);
        }
    };
    view! {
        <div
            class="player"
            class:active=active
            class:zoomed=move || zoom.zoomed()
            class:dragging=move || zoom.dragging()
            data-state=move || remote.state.read().code()
            node_ref=deck.root
            on:pointermove=wake
            on:pointerleave=move |_| active.set(false)
            on:wheel=move |event| zoom.wheel(deck, &event)
        >
            <video
                node_ref=deck.video
                playsinline
                on:pointerdown=move |event| zoom.pressed(&event)
                on:pointermove=move |event| zoom.pulled(deck, &event)
                on:pointerup=move |_| zoom.let_go()
                on:pointercancel=move |_| zoom.let_go()
                on:click=move |_| if !zoom.was_drag() { deck.toggle() }
                on:dblclick=move |_| deck.fullscreen()
                on:playing=move |_| playing()
                on:waiting=move |_| waiting()
                on:ended=move |_| {
                    deck.wants.set(false);
                    remote.state.set(State::Ended);
                }
                on:error=move |_| failed()
                on:timeupdate=move |_| moved()
                on:loadedmetadata=move |_| measured()
                on:durationchange=move |_| measured()
            ></video>
            <Labels deck title />
            <Map deck />
            <Trouble deck />
            <Bar deck actions />
        </div>
    }
}

/// Plays through the speaker from the settings, where the platform allows it.
fn output_device(deck: Deck) {
    let device = Memo::new(move |_| deck.ctx.settings.read().audio.speaker_id.clone());
    Effect::new(move |last: Option<String>| {
        let id = device.get();
        // The default needs no asking, unless it was something else before.
        if let Some(video) = deck.video.get()
            && (!id.is_empty() || last.is_some_and(|last| !last.is_empty()))
        {
            dom::set_output(&video, &id);
        }
        id
    });
}

/// Name, time and frame information over the picture, as the settings say.
#[component]
fn Labels(deck: Deck, title: Signal<String>) -> impl IntoView {
    let shows =
        move |read: fn(&crate::api::VideoSettings) -> bool| Memo::new(move |_| read(&deck.ctx.settings.read().video));
    let (name, time, stats) = (shows(|v| v.overlay_name), shows(|v| v.overlay_time), shows(|v| v.show_stats));
    let second = Memo::new(move |_| deck.remote.clock.get().map(|ms| (ms / 1000.0).floor() * 1000.0));
    let stamp = move || time.get().then(|| second.get()).flatten().map(|ms| view! { <time>{text::stamp(ms)}</time> });
    let title = move || Some(title.get()).filter(|t| name.get() && !t.is_empty()).map(|t| view! { <b>{t}</b> });
    view! {
        <div class="player-labels">
            {title}
            {stamp}
            {move || stats.get().then(|| view! { <Stats deck /> })}
        </div>
    }
}

/// Resolution, frame rate, data rate and delay. Counts only while shown.
#[component]
fn Stats(deck: Deck) -> impl IntoView {
    let numbers = RwSignal::new(Numbers::default());
    let delay = RwSignal::new(None::<f64>);
    let last = StoredValue::new((0_u32, 0.0, dom::now()));
    let measure = move || {
        let Some(video) = deck.element() else { return };
        let quality = video.get_video_playback_quality();
        let (frames, bytes, now) = (quality.total_video_frames(), deck.received.get_value(), dom::now());
        let (old_frames, old_bytes, then) = last.get_value();
        last.set_value((frames, bytes, now));
        let seconds = ((now - then) / 1000.0).max(0.001);
        numbers.set(Numbers {
            width: video.video_width(),
            height: video.video_height(),
            fps: f64::from(frames.saturating_sub(old_frames)) / seconds,
            kbps: (bytes - old_bytes).max(0.0) * 8.0 / 1000.0 / seconds,
            dropped: quality.dropped_video_frames(),
        });
        let live = deck.source.with_untracked(|s| s.as_ref().is_some_and(|s| s.kind() == Kind::Live));
        delay.set(
            deck.remote.clock.get_untracked().filter(|_| live).map(|ms| (js_sys::Date::now() - ms).max(0.0) / 1000.0),
        );
    };
    measure();
    let ticker = set_interval_with_handle(measure, std::time::Duration::from_secs(1));
    on_cleanup(move || {
        if let Ok(ticker) = ticker {
            ticker.clear();
        }
    });
    let line = move || {
        let n = numbers.get();
        let mut parts = vec![format!("{} × {}", n.width, n.height), format!("{:.0} fps", n.fps)];
        if n.kbps > 0.0 {
            parts.push(format!("{:.1} Mbit/s", n.kbps / 1000.0));
        }
        if let Some(delay) = delay.get() {
            parts.push(format!("{delay:.1} s behind"));
        }
        if n.dropped > 0 {
            parts.push(format!("{} dropped", n.dropped));
        }
        parts.join("  ")
    };
    view! { <span class="player-stats">{line}</span> }
}

/// The spinner, or what went wrong and a way out.
#[component]
fn Trouble(deck: Deck) -> impl IntoView {
    let state = deck.remote.state;
    let problem = Memo::new(move |_| match &*state.read() {
        State::Failed(why) => Some(why.clone()),
        _ => None,
    });
    let message = move || {
        problem.get().map(|why| {
            view! {
                <div class="player-problem" role="alert">
                    {icon("video-camera-slash")}
                    <p>{why}</p>
                    <button type="button" class="btn small" on:click=move |_| deck.obey(Order::Retry)>
                        "Try again"
                    </button>
                </div>
            }
        })
    };
    view! {
        <div class="player-wait" hidden=move || *state.read() != State::Loading>
            <span class="i-box spin">{icon("circle-notch")}</span>
        </div>
        {message}
    }
}
