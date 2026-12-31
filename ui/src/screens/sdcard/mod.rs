//! What a camera recorded on its own SD card: a day as a timeline, played from
//! any moment, and parts of it saved to this PC.
//!
//! `ctx.go("sdcard", Some(mac))` opens it for one camera, and `mac@time` (Unix
//! milliseconds) also for a moment.

mod jobs;
mod saves;
mod stage;
mod timeline;

use std::collections::HashMap;

use leptos::{ev, prelude::*, task::spawn_local};
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlInputElement};

use self::saves::Saves;
use super::Screen;
use crate::{
    api::{SdClip, SdIndex, SdRecordings, ToastKind},
    ctx::Ctx,
    day::{self, Day, HOUR, MINUTE, SECOND, Window},
    dom,
    player::{Remote, Source, State},
    tauri::invoke,
    ui::*,
};

const ID: &str = "sdcard";

pub const SCREEN: Screen = Screen::new(ID, "SD card", "sdcard-card", || view! { <SdCard /> }.into_any())
    .order(25)
    .setup(Saves::provide)
    .badge(|_| use_context::<Saves>().map_or(0, Saves::going));

#[derive(Clone, Debug, PartialEq)]
enum Load {
    /// No camera chosen, because there is none.
    Nothing,
    /// The app says this camera can't be reached, so it isn't asked.
    Away,
    Asking,
    Ready(SdIndex),
    Failed(String),
}

/// A part to save. Either end can still be missing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Part {
    start: Option<f64>,
    end: Option<f64>,
}

impl Part {
    fn both(self) -> Option<(f64, f64)> {
        self.start.zip(self.end)
    }
}

/// Everything the parts of this screen share.
#[derive(Clone, Copy)]
struct Sd {
    ctx: Ctx,
    saves: Saves,
    mac: RwSignal<Option<String>>,
    day: RwSignal<Day>,
    load: RwSignal<Load>,
    clips: Memo<Vec<SdClip>>,
    window: RwSignal<Window>,
    /// The moment that plays, or from which playing starts.
    head: RwSignal<f64>,
    part: RwSignal<Part>,
    source: RwSignal<Option<Source>>,
    remote: Remote,
    /// Something the user should know about the last thing they did.
    hint: RwSignal<Option<String>>,
    /// The player still shows the time from before the last jump.
    jumping: StoredValue<bool>,
    /// Counts jumps, so that only the last of a quick series is carried out.
    jumps: StoredValue<u32>,
    /// Where to go once the recordings are there.
    target: StoredValue<Option<f64>>,
    /// Counts requests, so that a late reply can't replace a newer one.
    asked: StoredValue<u32>,
    /// Days that are over don't change, and asking takes seconds.
    known: StoredValue<HashMap<(String, u64), SdIndex>>,
    /// Ask this camera even though it seems to be away.
    insist: StoredValue<Option<String>>,
    /// Asking again about what is already on screen.
    refreshing: RwSignal<bool>,
    /// What the screen was opened with, so that it only counts once.
    param: StoredValue<Option<String>>,
}

impl Sd {
    fn new(ctx: Ctx) -> Self {
        let day = Day::today();
        let load = RwSignal::new(Load::Nothing);
        Self {
            ctx,
            saves: Saves::get(),
            mac: RwSignal::new(None),
            day: RwSignal::new(day),
            load,
            clips: Memo::new(move |_| match &*load.read() {
                Load::Ready(index) => index.clips.clone(),
                _ => Vec::new(),
            }),
            window: RwSignal::new(Window::whole(day)),
            head: RwSignal::new(day.start),
            part: RwSignal::default(),
            source: RwSignal::new(None),
            remote: Remote::new(),
            hint: RwSignal::new(None),
            jumping: StoredValue::new(false),
            jumps: StoredValue::new(0),
            target: StoredValue::new(None),
            asked: StoredValue::new(0),
            known: StoredValue::default(),
            insist: StoredValue::new(None),
            refreshing: RwSignal::new(false),
            param: StoredValue::new(None),
        }
    }

    // ---- What is on the card ----

    fn pick_camera(self, mac: String) {
        if self.mac.with_untracked(|m| m.as_ref() == Some(&mac)) {
            return;
        }
        self.saves.last_camera.set_value(Some(mac.clone()));
        self.stop();
        self.part.set(Part::default());
        self.mac.set(Some(mac));
        self.ask(false);
    }

    fn pick_day(self, day: Day) {
        if self.day.get_untracked() == day || day.start > js_sys::Date::now() {
            return;
        }
        self.stop();
        self.part.set(Part::default());
        self.day.set(day);
        self.ask(false);
    }

    /// Asks the camera what it has. `fresh` also asks about what is known.
    fn ask(self, fresh: bool) {
        self.asked.update_value(|n| *n += 1);
        let mine = self.asked.get_value();
        let day = self.day.get_untracked();
        let Some(mac) = self.mac.get_untracked() else { return self.load.set(Load::Nothing) };
        self.refreshing.set(false);
        if !fresh {
            self.window.set(Window::whole(day));
            self.head.set(day.start);
            self.hint.set(None);
        }
        let away = self.ctx.cameras.with_untracked(|all| all.iter().any(|c| c.mac == mac && !c.online));
        if away && self.insist.with_value(|m| m.as_ref() != Some(&mac)) {
            return self.load.set(Load::Away);
        }
        let key = (mac.clone(), day.start as u64);
        if !fresh && let Some(index) = self.known.with_value(|all| all.get(&key).cloned()) {
            return self.show(index);
        }
        // What is there stays on screen while asking about it again.
        let again = fresh && matches!(*self.load.read_untracked(), Load::Ready(_));
        self.refreshing.set(again);
        if !again {
            self.load.set(Load::Asking);
        }
        spawn_local(async move {
            // Clicking through the days asks only about the last one.
            dom::sleep(250).await;
            if self.asked.try_get_value() != Some(mine) {
                return;
            }
            let to = day.end.min(js_sys::Date::now());
            let reply = invoke(SdRecordings { mac, from: day.start, to }).await;
            if self.asked.try_get_value() != Some(mine) {
                return;
            }
            self.refreshing.set(false);
            match reply {
                Ok(index) => {
                    if to == day.end {
                        self.known.update_value(|all| drop(all.insert(key, index.clone())));
                    }
                    self.show(index);
                }
                Err(error) if again => {
                    self.ctx.toast(ToastKind::Error, "Couldn’t look for new recordings", error, None);
                }
                Err(error) => self.load.set(Load::Failed(error)),
            }
        });
    }

    fn show(self, index: SdIndex) {
        let day = self.day.get_untracked();
        let last = index.clips.last().copied();
        let first = index.clips.first().map(|c| c.start);
        self.load.set(Load::Ready(index));
        if let Some(target) = self.target.try_update_value(Option::take).flatten() {
            self.show_moment(target);
        } else if !day.contains(self.head.get_untracked()) || self.head.get_untracked() == day.start {
            // Today people look for what just happened, on other days for all of it.
            let recent = last.map(|c| c.start.max(c.end - 10.0 * MINUTE));
            let at = if day == Day::today() { recent } else { first };
            self.head.set(at.unwrap_or(day.start));
        }
    }

    /// An hour around this moment, ready to play.
    fn show_moment(self, ts: f64) {
        let day = self.day.get_untracked();
        self.window.set(Window::whole(day).zoomed(day.length() / HOUR, ts, day));
        self.seek(ts, false);
        self.window.update(|w| *w = w.moved(self.head.get_untracked() - w.at(0.5), day));
    }

    // ---- Playing ----

    fn stop(self) {
        self.jumps.update_value(|n| *n += 1);
        self.jumping.set_value(false);
        self.source.set(None);
    }

    /// The card is taken by a part that is being saved.
    fn taken(self) -> bool {
        untrack(|| self.mac.with(|mac| mac.as_ref().is_some_and(|mac| self.saves.holding(mac).is_some())))
    }

    /// Moves to this moment, or to the next one that was recorded.
    fn seek(self, to: f64, play: bool) {
        self.seek_after(to, play, 0);
    }

    /// The same, but playing starts after a pause without another jump. Each
    /// start makes the camera open its recording anew.
    fn seek_after(self, to: f64, play: bool, delay: i32) {
        let day = self.day.get_untracked();
        let found = self.clips.with_untracked(|clips| {
            // Rust wants whole milliseconds.
            let at = day::playable(clips, to)?.round();
            Some((at, clips.last().is_some_and(|last| to >= last.end)))
        });
        let Some((at, past_the_end)) = found else { return };
        self.hint.set(((at - to).abs() > SECOND).then(|| {
            if past_the_end {
                format!("Nothing was recorded after this, so here is the last minute before {}.", day::clock(to))
            } else {
                format!("Nothing was recorded at {}. The next recording starts at {}.", day::clock(to), day::clock(at))
            }
        }));
        self.head.set(at);
        self.window.update(|w| *w = w.showing(at, day));
        self.jumps.update_value(|n| *n += 1);
        if !play || self.taken() {
            return;
        }
        self.jumping.set_value(true);
        let mine = self.jumps.get_value();
        spawn_local(async move {
            if delay > 0 {
                dom::sleep(delay).await;
            }
            if self.jumps.try_get_value() == Some(mine) {
                self.open(at);
            }
        });
    }

    fn open(self, start: f64) {
        let Some(mac) = self.mac.get_untracked() else { return };
        let next = Some(Source::Sd { mac, start });
        if self.source.with_untracked(|now| *now == next) {
            // The same moment again, which the player wouldn't notice.
            self.remote.seek(start);
            self.remote.play();
        } else {
            // A new player would carry out the last thing that was asked of the
            // one before it, like pausing.
            self.remote.play();
            self.source.set(next);
        }
    }

    fn playing(self) -> bool {
        self.source.with_untracked(Option::is_some)
    }

    fn step(self, by: f64) {
        let head = self.head.get_untracked();
        let mut to = head + by;
        // Going back over a gap would otherwise land where it started.
        if by < 0.0 && !self.clips.with_untracked(|clips| day::recorded_at(clips, to)) {
            let before = self.clips.with_untracked(|clips| clips.iter().rev().find(|c| c.end <= head).map(|c| c.end));
            let start = self.clips.with_untracked(|clips| clips.first().map(|c| c.start));
            match before.or(start) {
                Some(edge) if before.is_some() => to = (edge + by).max(edge - MINUTE),
                Some(start) => to = start,
                None => return,
            }
        }
        self.seek_after(to, self.playing(), 450);
    }

    fn jump(self, forward: bool) {
        let head = self.head.get_untracked();
        if let Some(to) = self.clips.with_untracked(|clips| day::neighbour(clips, head, forward)) {
            self.seek_after(to, self.playing(), 450);
        }
    }

    fn toggle(self) {
        match self.remote.state.get_untracked() {
            State::Playing | State::Loading if self.playing() => self.remote.pause(),
            State::Paused if self.playing() => self.remote.play(),
            _ => self.seek(self.head.get_untracked(), true),
        }
    }

    // ---- A part to save ----

    fn mark(self, end: bool) {
        self.mark_at(end, self.head.get_untracked());
    }

    fn mark_at(self, end: bool, at: f64) {
        self.part.update(|part| {
            if end {
                part.end = Some(at);
                part.start = part.start.filter(|start| *start < at);
            } else {
                part.start = Some(at);
                part.end = part.end.filter(|end| *end > at);
            }
        });
    }

    fn save(self) {
        let Some(((start, end), mac)) = self.part.get_untracked().both().zip(self.mac.get_untracked()) else { return };
        // The camera plays its card for one purpose at a time.
        self.stop();
        self.part.set(Part::default());
        self.hint.set(None);
        self.saves.add(mac, start.round(), end.round());
    }

    // ---- Keyboard ----

    fn key(self, event: &ev::KeyboardEvent) {
        if event.ctrl_key() || event.alt_key() || event.meta_key() || event.default_prevented() || dom::dialog_open() {
            return;
        }
        if !matches!(&*self.load.read_untracked(), Load::Ready(index) if !index.clips.is_empty()) {
            return;
        }
        let on = event.target().and_then(|t| t.dyn_into::<Element>().ok());
        let on = |selector: &str| on.as_ref().is_some_and(|e| e.closest(selector).is_ok_and(|found| found.is_some()));
        if on("input, select, textarea") {
            return;
        }
        let day = self.day.get_untracked();
        let head = self.head.get_untracked();
        let zoom = |factor: f64| self.window.update(|w| *w = w.zoomed(factor, head, day));
        let step = if event.shift_key() { MINUTE } else { 10.0 * SECOND };
        match event.key().as_str() {
            " " if on("button") => return,
            " " => self.toggle(),
            "ArrowLeft" => self.step(-step),
            "ArrowRight" => self.step(step),
            "PageUp" => self.jump(false),
            "PageDown" => self.jump(true),
            "Home" => self.edge(false),
            "End" => self.edge(true),
            "i" | "I" => self.mark(false),
            "o" | "O" => self.mark(true),
            "+" | "=" => zoom(2.0),
            "-" => zoom(0.5),
            "0" => self.window.set(Window::whole(day)),
            _ => return,
        }
        event.prevent_default();
        // The player listens too, but doesn't know the gaps.
        event.stop_immediate_propagation();
    }

    /// The start of the first recording, or of the last one.
    fn edge(self, last: bool) {
        let clip = self.clips.with_untracked(|clips| if last { clips.last().copied() } else { clips.first().copied() });
        if let Some(clip) = clip {
            self.seek_after(clip.start, self.playing(), 450);
        }
    }

    /// Follows what the player shows.
    fn follow(self) {
        Effect::new(move |_| {
            // Until the player has started over, this is the time of the old
            // place. It starts over with no time at all.
            let Some(clock) = self.remote.clock.get() else { return self.jumping.set_value(false) };
            if self.jumping.get_value() || !self.playing() {
                return;
            }
            let day = self.day.get_untracked();
            let before = self.head.get_untracked();
            self.head.set(clock.round().clamp(day.start, day.end));
            // Turns the page when the picture leaves it, but not when the user
            // has moved the timeline somewhere else.
            self.window.maybe_update(|w| {
                let next = if (0.0..=1.0).contains(&w.place(before)) { w.showing(clock, day) } else { *w };
                std::mem::replace(w, next) != next
            });
        });
    }
}

#[component]
fn SdCard() -> impl IntoView {
    let ctx = Ctx::get();
    let sd = Sd::new(ctx);
    sd.follow();

    // The camera that was asked for, the one from last time, or the first that is there.
    Effect::new(move |_| {
        let param = ctx.param();
        let known = ctx.cameras.with(|all| all.iter().map(|c| (c.mac.clone(), c.online)).collect::<Vec<_>>());
        let exists = |mac: &str| known.iter().any(|(m, _)| m == mac);
        untrack(|| {
            let (wanted, moment) = match param.as_deref().map(|p| p.split_once('@').unwrap_or((p, ""))) {
                Some((mac, ts)) => (Some(mac.to_string()), ts.parse::<f64>().ok()),
                None => (None, None),
            };
            let new = sd.param.with_value(|last| *last != param);
            sd.param.set_value(param);
            if let Some(mac) = wanted.filter(|mac| new && exists(mac)) {
                if let Some(ts) = moment.filter(|ts| *ts > 0.0 && *ts <= js_sys::Date::now()) {
                    sd.target.set_value(Some(ts));
                    sd.day.set(Day::of(ts));
                }
                sd.mac.set(None);
                return sd.pick_camera(mac);
            }
            if sd.mac.with(|mac| mac.as_deref().is_some_and(exists)) {
                return;
            }
            let last = sd.saves.last_camera.get_value().filter(|mac| exists(mac));
            let first = known.iter().find(|(_, online)| *online).or(known.first()).map(|(mac, _)| mac.clone());
            match last.or(first) {
                Some(mac) => sd.pick_camera(mac),
                None => sd.mac.set(None),
            }
        });
    });

    let keys = window_event_listener(ev::keydown, move |event| sd.key(&event));
    on_cleanup(move || keys.remove());

    let detail = move || match &*sd.load.read() {
        Load::Ready(index) if !index.clips.is_empty() => {
            let day = sd.day.get();
            let recorded = day::recorded_between(&index.clips, day.start, day.end);
            format!("{} recorded {}", day::duration(recorded), day::on(&text::day(day.start)))
        }
        _ => "What the cameras recorded themselves".to_string(),
    };
    view! {
        <Page title="SD card" detail=detail actions=move || view! { <Choose sd /> }>
            <div class="sdcard">
                <stage::Content sd />
                <jobs::Jobs sd />
            </div>
        </Page>
    }
}

/// Which camera and which day.
#[component]
fn Choose(sd: Sd) -> impl IntoView {
    let options = Signal::derive(move || {
        sd.ctx.cameras.with(|all| all.iter().map(|c| (c.mac.clone(), c.name.clone())).collect::<Vec<_>>())
    });
    let today = move || sd.day.get().contains(js_sys::Date::now());
    let none = Memo::new(move |_| sd.mac.read().is_none());
    let asking = Memo::new(move |_| *sd.load.read() == Load::Asking || sd.refreshing.get());
    // Nothing is older than the oldest recording.
    let oldest = move || match &*sd.load.read() {
        Load::Ready(index) => index.earliest.is_some_and(|earliest| sd.day.get().contains(earliest)),
        _ => false,
    };
    let since = move || match &*sd.load.read() {
        Load::Ready(index) => index.earliest.map(|earliest| Day::of(earliest).field()),
        _ => None,
    };
    let pick = move |input: HtmlInputElement| match Day::from_field(&input.value()) {
        Some(day) if day.start <= js_sys::Date::now() => sd.pick_day(day),
        _ => input.set_value(&sd.day.get_untracked().field()),
    };
    view! {
        <div class="sdcard-choose">
            <Select
                label="Camera"
                options=options
                value=Signal::derive(move || sd.mac.get().unwrap_or_default())
                on_pick=move |mac| sd.pick_camera(mac)
                disabled=none
            />
            <div class="sdcard-day" role="group" aria-label="Day">
                <button
                    type="button"
                    class="icon-btn"
                    id="sdcard-before"
                    aria-label="Day before"
                    title="Day before"
                    disabled=move || none.get() || oldest()
                    on:click=move |_| sd.pick_day(sd.day.get_untracked().moved(-1))
                >
                    {icon("caret-left")}
                </button>
                <input
                    type="date"
                    aria-label="Day"
                    min=since
                    max=Day::today().field()
                    prop:value=move || sd.day.get().field()
                    disabled=none
                    on:change:target=move |e| pick(e.target())
                />
                <button
                    type="button"
                    class="icon-btn"
                    id="sdcard-after"
                    aria-label="Day after"
                    title="Day after"
                    disabled=move || none.get() || today()
                    on:click=move |_| sd.pick_day(sd.day.get_untracked().moved(1))
                >
                    {icon("caret-right")}
                </button>
            </div>
            <IconButton
                icon="arrows-clockwise"
                label="Ask the camera again"
                framed=true
                spin=asking
                disabled=Signal::derive(move || none.get() || asking.get())
                attr:id="sdcard-refresh"
                on:click=move |_| sd.ask(true)
            />
        </div>
    }
}
