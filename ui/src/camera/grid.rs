//! The grid of cameras: search, pages, auto-cycle, and the cards.

use std::time::Duration;

use leptos::{ev, html, prelude::*};

use super::{
    RecordingPill, actions, transition_name,
    wall::{self, Wall},
};
use crate::{
    api::{Camera, Refresh, Snapshot},
    ctx::{Ctx, Place, Status},
    dom::{self, now},
    live::hosting,
    transition::transition,
    ui::{Empty, Segment, Segments, Stepper, Switch, current, icon, text::model_name},
    views::{Mode, View, Views, stepped},
};

/// What the grid shows. Lives in `Ctx`, because shortcuts and views change it.
#[derive(Clone, Copy)]
pub struct Grid {
    /// The text in the search field.
    typed: RwSignal<String>,
    /// The text the grid is filtered by, a moment later.
    query: RwSignal<String>,
    page: RwSignal<usize>,
    cycle_start: StoredValue<f64>,
    /// How far auto-cycle is towards the next page, 0 to 1.
    pub progress: RwSignal<f64>,
    /// Cameras of the active view, before searching.
    in_view: Memo<Vec<Camera>>,
    matching: Memo<Vec<Camera>>,
    pub pages: Memo<usize>,
    /// Waiting for the first list of cameras.
    loading: Memo<bool>,
    typing: StoredValue<Option<TimeoutHandle>>,
}

impl Grid {
    pub fn new(snapshot: RwSignal<Snapshot>, cameras: Memo<Vec<Camera>>, views: Views) -> Self {
        let query = RwSignal::new(String::new());
        let in_view = Memo::new(move |_| {
            views.active.with(|view| match &view.cameras {
                None => cameras.get(),
                Some(macs) => cameras
                    .with(|all| macs.iter().filter_map(|mac| all.iter().find(|c| c.mac == *mac).cloned()).collect()),
            })
        });
        let matching = Memo::new(move |_| {
            let needle = query.read().trim().to_lowercase();
            let found = |c: &Camera| {
                [&c.name, &c.model, model_name(&c.model), &c.mac].iter().any(|v| v.to_lowercase().contains(&needle))
            };
            in_view.with(|all| all.iter().filter(|c| found(c)).cloned().collect::<Vec<_>>())
        });
        let pages = Memo::new(move |_| {
            let total = matching.read().len();
            views.active.with(|v| v.pages(total))
        });
        Self {
            typed: RwSignal::new(String::new()),
            query,
            page: RwSignal::new(0),
            cycle_start: StoredValue::new(now()),
            progress: RwSignal::new(0.0),
            in_view,
            matching,
            pages,
            loading: Memo::new(move |_| snapshot.with(|s| !s.loaded && s.fetch_error.is_none())),
            typing: StoredValue::new(None),
        }
    }

    /// Back to the first page, without a search.
    pub fn reset(self) {
        self.typed.set(String::new());
        self.query.set(String::new());
        self.first_page();
    }

    fn first_page(self) {
        self.page.set(0);
        self.restart_cycle();
    }

    /// Gives the current page its full time again.
    pub fn restart_cycle(self) {
        self.cycle_start.set_value(now());
    }

    fn page(self) -> usize {
        self.page.get().min(self.pages.get() - 1)
    }

    /// The cameras of a page.
    fn on_page(self, view: &View, page: usize) -> Vec<String> {
        self.matching.with(|all| view.slots(all.len(), page).into_iter().map(|at| all[at].mac.clone()).collect())
    }

    /// The cameras that need large pictures, because their cards are large.
    /// The next ones start a little early, so that they are sharp in time.
    fn large(self, view: &View) -> Vec<String> {
        let page = self.page();
        let mut macs = self.on_page(view, page);
        if view.cycle && self.pages.get() > 1 && self.progress.get() > 0.6 {
            macs.extend(self.on_page(view, (page + 1) % self.pages.get()));
            macs.sort();
            macs.dedup();
        }
        macs
    }

    fn go_to(self, ctx: Ctx, pick: impl FnOnce(usize, usize) -> usize + 'static) {
        if self.pages.get_untracked() < 2 {
            return;
        }
        self.restart_cycle();
        transition(ctx, false, move || {
            let pages = self.pages.get_untracked();
            let page = self.page.get_untracked().min(pages - 1);
            self.page.set(pick(page, pages) % pages);
        });
    }

    pub fn next(self, ctx: Ctx) {
        self.go_to(ctx, |page, _| page + 1);
    }

    pub fn previous(self, ctx: Ctx) {
        self.go_to(ctx, |page, pages| page + pages - 1);
    }

    fn search(self, ctx: Ctx, text: String) {
        self.typed.set(text);
        if let Some(waiting) = self.typing.get_value() {
            waiting.clear();
        }
        let run = move || {
            transition(ctx, false, move || {
                self.query.set(self.typed.get_untracked());
                self.page.set(0);
            });
        };
        self.typing.set_value(set_timeout_with_handle(run, Duration::from_millis(140)).ok());
    }

    pub fn clear_search(self, ctx: Ctx) {
        self.search(ctx, String::new());
        if let Some(input) = dom::by_id("search") {
            let _ = input.focus();
        }
    }

    /// Runs four times a second: moves auto-cycle along.
    pub fn tick(self, ctx: Ctx) {
        let (cycle, secs) = ctx.views.active.with_untracked(|v| (v.cycle, v.secs));
        if !cycle || self.pages.get_untracked() < 2 || ctx.place.with_untracked(|p| *p != Place::Grid) {
            return;
        }
        let done = (now() - self.cycle_start.get_value()) / (f64::from(secs) * 1000.0);
        if done >= 1.0 && !dom::dialog_open() {
            self.next(ctx);
        }
        self.progress.set(done.clamp(0.0, 1.0));
    }
}

const GAP: f64 = 16.0;
/// The same in full screen, where every pixel counts.
const WALL_GAP: f64 = 4.0;
/// Cards wider than this, in real pixels, get large pictures. Small ones have 640.
const LARGE: f64 = 860.0;

/// How the cards are laid out. Goes into CSS variables.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Layout {
    cols: f64,
    width: f64,
    ratio: f64,
    page_height: f64,
}

/// Columns of so many cards in a window of usual size.
pub(super) fn usual_columns(count: usize) -> usize {
    fit(1156.0, 722.0, count.max(1), GAP).cols as usize
}

/// Picks the column count that makes the pictures largest without scrolling,
/// and falls back to a scrolling grid once they would get too small.
fn fit(width: f64, height: f64, count: usize, gap: f64) -> Layout {
    let rows = |cols: f64| (count as f64 / cols).ceil();
    let (mut w, mut cols) = (0.0, 1.0);
    for columns in (1..=count).map(|n| n as f64) {
        let lines = rows(columns);
        let by_width = (width - gap * (columns - 1.0)) / columns;
        let by_height = ((height - gap * (lines - 1.0)) / lines) * (16.0 / 9.0);
        // More columns fill the window better, so let them win a near tie.
        if by_width.min(by_height) > w * 0.85 {
            (w, cols) = (by_width.min(by_height), columns);
        }
    }
    let smallest = width.min(320.0);
    if w < smallest {
        cols = ((width + gap) / (smallest + gap)).floor().max(1.0);
        w = (width - gap * (cols - 1.0)) / cols;
    }
    // Rather than stop just short of the edges, crop the pictures slightly.
    let mut ratio = 16.0 / 9.0;
    let full = (width - gap * (cols - 1.0)) / cols;
    if w < full && w > full * 0.92 {
        ratio *= full / w;
        w = full;
    }
    let lines = rows(cols);
    let page_height = (w.floor() / ratio * lines + gap * (lines - 1.0)).floor();
    Layout { cols, width: w.floor(), ratio, page_height }
}

const MODES: [Segment<Mode>; 5] = [
    Segment { value: Mode::All, label: "All", key: "all", icon: Some("grid-four") },
    Segment { value: Mode::Four, label: "Four", key: "4", icon: Some("squares-four") },
    Segment { value: Mode::Three, label: "Three", key: "3", icon: Some("layout") },
    Segment { value: Mode::Two, label: "Two", key: "2", icon: Some("columns") },
    Segment { value: Mode::One, label: "One", key: "1", icon: Some("square") },
];

#[component]
pub fn GridView() -> impl IntoView {
    let ctx = Ctx::get();
    let problem = Memo::new(move |_| ctx.snapshot.read().fetch_error.clone());
    view! {
        <section id="grid-view" class="view" hidden=move || *ctx.place.read() != Place::Grid>
            <Header />
            <Tools />
            <div class="banner" id="banner" role="alert" hidden=move || problem.read().is_none()>
                {icon("warning")}
                <span>{problem}</span>
                <button class="btn small" id="banner-retry" disabled=move || ctx.snapshot.read().fetching on:click=move |_| refresh(ctx)>
                    "Try again"
                </button>
            </div>
            <Cards />
            <Wall />
        </section>
    }
}

fn refresh(ctx: Ctx) {
    ctx.send(Refresh {}, "Couldn’t refresh your cameras");
}

/// "All 6 live" and the like.
fn summary(ctx: Ctx) -> String {
    let (loaded, failed) = ctx.snapshot.with(|s| (s.loaded, s.fetch_error.is_some()));
    if !loaded {
        return if failed { "Not loaded" } else { "Finding your cameras…" }.into();
    }
    let (live, total) =
        ctx.grid.in_view.with(|all| (all.iter().filter(|c| ctx.status(&c.mac) == Status::Live).count(), all.len()));
    match (live, total) {
        (_, 0) => "No cameras".into(),
        (1, 1) => "Your camera is live".into(),
        _ if live == total => format!("All {total} live"),
        _ => format!("{live} of {total} live"),
    }
}

#[component]
fn Header() -> impl IntoView {
    let ctx = Ctx::get();
    let grid = ctx.grid;
    let fetching = move || ctx.snapshot.read().fetching;
    let summary = Memo::new(move |_| summary(ctx));
    view! {
        <header class="head">
            <div class="titles">
                <h1 id="view-name">
                    {move || ctx.views.active.with(|v| if v.is_all() { "Cameras".to_string() } else { v.name.clone() })}
                </h1>
                <p id="summary">{summary}</p>
            </div>
            <button
                class="btn"
                id="view-edit"
                hidden=move || ctx.views.active.read().is_all()
                on:click=move |_| ctx.editor.edit(ctx, Some(ctx.views.active.get_untracked()))
            >
                {icon("pencil-simple")}
                <span>"Edit view"</span>
            </button>
            <button class="btn" id="view-full" title="Full screen (F)" on:click=move |_| wall::toggle(ctx)>
                {icon("arrows-out")}
                <span>"Full screen"</span>
            </button>
            <label class="search">
                {icon("magnifying-glass")}
                <input
                    id="search"
                    type="text"
                    placeholder="Find a camera"
                    aria-label="Find a camera"
                    autocomplete="off"
                    spellcheck="false"
                    prop:value=grid.typed
                    on:input:target=move |e| grid.search(ctx, e.target().value())
                />
                <button
                    class="clear"
                    id="search-clear"
                    aria-label="Clear search"
                    hidden=move || grid.typed.read().is_empty()
                    on:click=move |_| grid.clear_search(ctx)
                >
                    {icon("x")}
                </button>
            </label>
            <button
                class="icon-btn framed"
                class:spin=fetching
                id="refresh"
                data-tip="Refresh cameras"
                aria-label="Refresh cameras"
                disabled=fetching
                on:click=move |_| refresh(ctx)
            >
                {icon("arrows-clockwise")}
            </button>
        </header>
    }
}

#[component]
fn Tools() -> impl IntoView {
    let ctx = Ctx::get();
    let (views, grid) = (ctx.views, ctx.grid);
    let secs = Signal::derive(move || views.active.with(|v| v.secs));
    let mode = Signal::derive(move || views.active.with(|v| v.mode));
    let cycle = Signal::derive(move || views.active.with(|v| v.cycle));
    let still = move || mode.get() == Mode::All;
    let set_mode = move |next: Mode| {
        if next == mode.get_untracked() {
            return;
        }
        transition(ctx, false, move || {
            views.change(|v| v.mode = next);
            grid.first_page();
        });
    };
    let set_cycle = move |on: bool| {
        transition(ctx, false, move || {
            views.change(|v| v.cycle = on);
            grid.first_page();
        });
    };
    // How many of the cameras on screen take turns.
    let split = Memo::new(move |_| views.active.with(|v| v.split().unwrap_or_default()));
    let set_moving = move |up: bool| {
        transition(ctx, false, move || {
            views.change(|v| v.step_moving(up));
            grid.first_page();
        });
    };
    let step = move |up: bool| {
        grid.restart_cycle();
        views.change(|v| v.secs = stepped(v.secs, up));
    };
    view! {
        <div class="tools">
            <Segments options=MODES.to_vec() value=mode on_pick=set_mode label="Cameras per page" attr:id="modes" />
            <div class="cycle" class:off=still class:on=cycle id="cycle" inert=still>
                <Switch checked=cycle on_change=set_cycle label="Auto-cycle" attr:id="cycle-toggle" />
                <Stepper
                    id="cycle"
                    value=Signal::derive(move || format!("{}s", secs.get()))
                    on_step=step
                    at_min=Signal::derive(move || secs.get() <= 3)
                    at_max=Signal::derive(move || secs.get() >= 120)
                    less="Shorter interval"
                    more="Longer interval"
                />
                <div class="moving" title=move || if views.active.read().is_all() { "How many tiles take turns. The first ones stay." } else { "How many tiles take turns. “Edit view” lets you choose which." } hidden=move || split.with(|(stay, moving)| stay + moving < 2)>
                    <Stepper
                        id="moving"
                        value=Signal::derive(move || split.with(|(stay, moving)| format!("{moving} of {}", stay + moving)))
                        on_step=set_moving
                        at_min=Signal::derive(move || split.with(|(_, moving)| *moving <= 1))
                        at_max=Signal::derive(move || split.with(|(stay, _)| *stay == 0))
                        less="Fewer tiles take turns"
                        more="More tiles take turns"
                    />
                </div>
            </div>
            <Pager />
        </div>
    }
}

#[component]
fn Pager() -> impl IntoView {
    let ctx = Ctx::get();
    let grid = ctx.grid;
    let cycles = Memo::new(move |_| ctx.views.active.read().cycle);
    let dots = move || {
        let pages = grid.pages.get();
        let dot = |i: usize| {
            let here = Memo::new(move |_| grid.page() == i);
            let bar = move || (here.get() && cycles.get()).then(|| format!("{} 1", grid.progress.get()));
            view! {
                <button
                    aria-label=format!("Page {} of {pages}", i + 1)
                    aria-current=move || current(here.get())
                    on:click=move |_| grid.go_to(ctx, move |_, _| i)
                >
                    <i style:scale=bar></i>
                </button>
            }
        };
        (0..pages).map(dot).collect_view()
    };
    let timed = move || cycles.get() && grid.pages.get() > 1;
    view! {
        <div class="pager" class:off=move || grid.pages.get() < 2 id="pager">
            <button class="icon-btn" id="prev" aria-label="Previous page" on:click=move |_| grid.previous(ctx)>
                {icon("caret-left")}
            </button>
            <div class="dots" class:timed=timed id="dots">
                {dots}
            </div>
            <button class="icon-btn" id="next" aria-label="Next page" on:click=move |_| grid.next(ctx)>
                {icon("caret-right")}
            </button>
        </div>
    }
}

/// Why there are no cards.
#[derive(Clone, Copy, PartialEq)]
enum Nothing {
    InView,
    Found,
    Registered,
    Loaded,
}

#[component]
fn Cards() -> impl IntoView {
    let ctx = Ctx::get();
    let grid = ctx.grid;
    let mode = move || ctx.views.active.read().mode;

    // Each card with its place among the ones that weren't there before, which
    // is what staggers their entrance.
    let shown = Memo::new(move |last: Option<&Vec<(String, usize)>>| {
        if grid.loading.get() {
            return Vec::new();
        }
        let mut fresh = 0;
        let mut place = |mac: &str| {
            let known = last.is_some_and(|last| last.iter().any(|(m, _)| m == mac));
            fresh += usize::from(!known);
            if known { 0 } else { fresh - 1 }
        };
        let page = grid.page();
        let macs = ctx.views.active.with(|view| grid.on_page(view, page));
        macs.into_iter().map(|mac| (mac.clone(), place(&mac))).collect()
    });

    let nothing = Memo::new(move |_| {
        if grid.loading.get() || !shown.read().is_empty() {
            return None;
        }
        let (any, loaded) = ctx.snapshot.with(|s| (!s.cameras.is_empty(), s.loaded));
        Some(match (any, loaded) {
            (true, _) if grid.query.read().trim().is_empty() => Nothing::InView,
            (true, _) => Nothing::Found,
            (_, true) => Nothing::Registered,
            _ => Nothing::Loaded,
        })
    });

    let scroll = NodeRef::<html::Div>::new();
    let size = RwSignal::new((0.0, 0.0));
    dom::on_resize(scroll, move |e| {
        let next = (f64::from(e.client_width()), f64::from(e.client_height()));
        // Hidden, for now. Keep the layout for when it comes back.
        if next.0 > 48.0 && next.1 > 30.0 && size.get_untracked() != next {
            size.set(next);
        }
    });
    let layout = Memo::new(move |_| {
        let (width, height) = size.get();
        let (width, height, gap) =
            if ctx.full.get() { (width, height, WALL_GAP) } else { (width - 48.0, height - 30.0, GAP) };
        let total = grid.matching.read().len();
        // Sized for a full page, so a short last page does not jump.
        let count = if grid.loading.get() { 4 } else { mode().size().map_or(total, |n| n.min(total)).max(1) };
        (width > 0.0).then(|| fit(width, height, count, gap))
    });
    let large = Memo::new(move |_| {
        let wide = layout.get().is_some_and(|l| l.width * window().device_pixel_ratio() > LARGE);
        let here = wide && !grid.loading.get() && *ctx.place.read() == Place::Grid;
        if here { ctx.views.active.with(|view| grid.large(view)) } else { Vec::new() }
    });
    Effect::new(move |_| ctx.stage().sharpen(ctx, &large.read()));
    let var = move |read: fn(Layout) -> String| move || layout.get().map(read);

    view! {
        <div class="scroll" id="grid-scroll" node_ref=scroll>
            <div
                class="cards"
                id="cards"
                hidden=move || nothing.read().is_some()
                style=("--ar", var(|l| l.ratio.to_string()))
                style=("--page-h", var(|l| format!("{}px", l.page_height)))
                style=("--cols", var(|l| l.cols.to_string()))
                style=("--w", var(|l| format!("{}px", l.width)))
            >
                <Show when=move || grid.loading.get()>
                    {(0..4).map(|_| view! { <div class="card skeleton"><div class="sheen"></div></div> }).collect_view()}
                </Show>
                <For each=move || shown.get() key=|(mac, _)| mac.clone() let((mac, place))>
                    <Card mac place />
                </For>
            </div>
            {move || nothing.get().map(|why| empty(ctx, why))}
        </div>
    }
}

fn empty(ctx: Ctx, why: Nothing) -> AnyView {
    let grid = ctx.grid;
    match why {
        Nothing::InView => view! {
            <Empty icon="layout" title="This view has no cameras" text="Its cameras are no longer on this account." attr:id="empty">
                <button class="btn" on:click=move |_| ctx.editor.edit(ctx, Some(ctx.views.active.get_untracked()))>
                    "Edit view"
                </button>
            </Empty>
        }
        .into_any(),
        Nothing::Found => view! {
            <Empty
                icon="magnifying-glass"
                title=Signal::derive(move || format!("Nothing matches “{}”", grid.query.read().trim()))
                text="Search looks at camera names, models and MAC addresses."
                attr:id="empty"
            >
                <button class="btn" on:click=move |_| grid.clear_search(ctx)>
                    "Clear search"
                </button>
            </Empty>
        }
        .into_any(),
        Nothing::Registered => view! {
            <Empty icon="video-camera" title="No cameras here yet" text="Set one up in the phone app, then refresh." attr:id="empty">
                <button class="btn" on:click=move |_| refresh(ctx)>
                    "Refresh"
                </button>
            </Empty>
        }
        .into_any(),
        Nothing::Loaded => view! {
            <Empty icon="wifi-slash" title="Couldn’t load your cameras" text="The message above has the details." attr:id="empty" />
        }
        .into_any(),
    }
}

#[component]
fn Card(mac: String, place: usize) -> impl IntoView {
    let ctx = Ctx::get();
    let stage = ctx.stage();
    stage.redraw(&mac);
    let surface = stage.card(&mac);
    let name = transition_name(&mac);
    let mac = StoredValue::new(mac);
    let camera = Memo::new(move |last: Option<&Camera>| {
        mac.with_value(|mac| ctx.camera(mac)).or_else(|| last.cloned()).unwrap_or_default()
    });
    let status = Memo::new(move |_| mac.with_value(|mac| ctx.status(mac)));
    let recording = Memo::new(move |_| ctx.recordings.with(|all| mac.with_value(|mac| all.contains_key(mac))));
    let thumb = move || ctx.thumbs.with(|all| mac.with_value(|mac| all.get(mac).cloned()));
    let not_live = move || status.get() != Status::Live;

    let [recording_busy, shot_busy, replay_busy] = [(); 3].map(|()| RwSignal::new(false));
    let record_label = move || {
        let verb = if recording.get() { "Stop recording" } else { "Record" };
        format!("{verb} {}", camera.read().name)
    };
    let entered = |event: ev::AnimationEvent| {
        if let Some(card) = event.current_target() {
            let card: web_sys::Element = wasm_bindgen::JsCast::unchecked_into(card);
            let _ = card.class_list().remove_1("enter");
        }
    };
    view! {
        <div
            class="card enter"
            class:recording=recording
            data-s=move || status.get().code()
            style:view-transition-name=name
            style:animation-delay=format!("{}ms", place.min(10) * 45)
            on:animationend=entered
        >
            <img alt="" src=thumb use:hosting=surface />
            <div class="sheen"></div>
            <Veil status />
            <div class="plate">
                <b>{move || camera.read().name.clone()}</b>
                <span>{move || model_name(&camera.read().model).to_string()}</span>
            </div>
            <span class="pill" data-s=move || status.get().code()>
                {move || status.get().label()}
            </span>
            <RecordingPill mac=mac.get_value() />
            <button
                class="cover"
                aria-label=move || format!("Open {}", camera.read().name)
                on:click=move |_| ctx.open_camera(&mac.get_value())
            ></button>
            <div class="quick">
                <button
                    class:busy=recording_busy
                    title=record_label
                    aria-label=record_label
                    disabled=move || !recording.get() && !recording_busy.get() && not_live()
                    on:click=move |_| actions::toggle_recording(ctx, mac.get_value(), recording_busy)
                >
                    {icon("record")}
                </button>
                <button
                    class:busy=replay_busy
                    title="Save the last 30 seconds"
                    aria-label="Save the last 30 seconds"
                    hidden=move || !ctx.settings.read().recording.replay
                    disabled=not_live
                    on:click=move |_| actions::save_replay(ctx, mac.get_value(), 30, replay_busy)
                >
                    {icon("clock-counter-clockwise")}
                </button>
                <button
                    class:busy=shot_busy
                    title="Take a screenshot"
                    aria-label="Take a screenshot"
                    disabled=not_live
                    on:click=move |_| actions::take_screenshot(ctx, mac.get_value(), shot_busy)
                >
                    {icon("camera")}
                </button>
            </div>
        </div>
    }
}

/// Covers the picture when there is no video. Keeps its words while it fades.
#[component]
pub fn Veil(#[prop(into)] status: Signal<Status>) -> impl IntoView {
    let words = Memo::new(move |last: Option<&Option<(&'static str, &'static str)>>| match status.get() {
        Status::Offline => Some(("wifi-slash", "This camera is offline")),
        Status::NoVideo => Some(("video-camera-slash", "No video from this camera")),
        _ => last.copied().flatten(),
    });
    view! { <div class="veil">{move || words.get().map(|(glyph, text)| (icon(glyph), text))}</div> }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn six_cameras_fill_a_wide_window() {
        let layout = fit(1156.0, 722.0, 6, GAP);
        assert_eq!((layout.cols, layout.width), (3.0, 374.0));
    }

    #[test]
    fn small_windows_scroll() {
        let layout = fit(694.0, 380.0, 6, GAP);
        assert_eq!(layout.cols, 2.0);
        assert!(layout.width >= 320.0 && layout.page_height > 380.0);
    }

    #[test]
    fn one_camera_never_overflows() {
        let layout = fit(1156.0, 500.0, 1, GAP);
        assert!(layout.width / layout.ratio <= 500.0);
    }
}
