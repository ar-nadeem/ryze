//! Everything at a glance: how the cameras do, what happened, and what the app
//! asks of this computer.

mod activity;
mod events;
mod health;
mod numbers;
mod system;

use leptos::{prelude::*, task::spawn_local};

use super::Screen;
use crate::{
    api::*,
    ctx::Ctx,
    dom,
    tauri::{invoke, listen},
    ui::*,
    views::ALL,
};
use activity::{Recordings, Screenshots};
use events::Events;
use health::{Connections, Counts, Pick};
use system::System;

pub const SCREEN: Screen =
    Screen::new("dashboard", "Dashboard", "chart-line-up", || view! { <Dashboard /> }.into_any()).order(10);

/// Between two readings of the statistics.
const PAUSE: i32 = 2000;
/// Two minutes of them.
pub const SLOTS: usize = 60;

/// One reading, with the time it was taken.
#[derive(Clone, Copy)]
pub struct Reading {
    pub at: f64,
    pub cpu: f64,
    pub memory: f64,
    pub kbps: f64,
}

#[derive(Clone, Copy)]
pub struct Watch {
    pub stats: RwSignal<Option<Stats>>,
    pub history: RwSignal<Vec<Reading>>,
    /// Why the last reading failed.
    pub problem: RwSignal<Option<String>>,
}

impl Watch {
    /// Reads for as long as this screen is open and the window is visible.
    fn start() -> Self {
        let watch = Self { stats: RwSignal::new(None), history: RwSignal::default(), problem: RwSignal::new(None) };
        spawn_local(async move {
            loop {
                if document().hidden() {
                    dom::shown().await;
                }
                if watch.stats.is_disposed() {
                    return;
                }
                let reply = invoke(GetStats {}).await;
                if watch.stats.is_disposed() {
                    return;
                }
                match reply {
                    Ok(stats) => watch.add(stats),
                    Err(error) => watch.problem.set(Some(error)),
                }
                dom::sleep(PAUSE).await;
            }
        });
        watch
    }

    fn add(self, stats: Stats) {
        let kbps = stats.streams.iter().fold(0.0, |sum, s| sum + s.kbps);
        let now = Reading { at: dom::now(), cpu: stats.cpu_percent, memory: stats.memory_mb, kbps };
        self.history.update(|all| {
            // After a pause, such as a hidden window, a line would connect
            // things that have nothing to do with each other.
            if all.last().is_some_and(|last| now.at - last.at > f64::from(PAUSE) * 4.0) {
                all.clear();
            }
            all.push(now);
            let extra = all.len().saturating_sub(SLOTS);
            all.drain(..extra);
        });
        self.problem.set(None);
        self.stats.set(Some(stats));
    }
}

/// What was saved, for the numbers of today and the latest screenshots.
#[derive(Clone, PartialEq)]
pub enum Saved {
    Waiting,
    Failed(String),
    There(Vec<LibraryItem>),
}

#[component]
fn Dashboard() -> impl IntoView {
    let ctx = Ctx::get();
    let watch = Watch::start();
    let pick = RwSignal::new(Pick::All);

    let saved = RwSignal::new(Saved::Waiting);
    let load = move || {
        spawn_local(async move {
            let next = match invoke(ListLibrary { kind: LibraryFilter::All }).await {
                Ok(items) => Saved::There(items),
                Err(error) => Saved::Failed(error),
            };
            saved.try_set(next);
        });
    };
    load();
    let later = StoredValue::new_local(None::<dom::Timer>);
    listen::<LibraryChanged>(move |_| {
        later.try_set_value(dom::Timer::start(400, load));
    });

    // For "4 min ago".
    let now = RwSignal::new(js_sys::Date::now());
    let ticker = set_interval_with_handle(move || now.set(js_sys::Date::now()), std::time::Duration::from_secs(20));
    on_cleanup(move || {
        if let Ok(ticker) = ticker {
            ticker.clear();
        }
    });

    let detail = move || {
        if ctx.offline.get() {
            return "Local network only".to_string();
        }
        let running = ctx.recordings.read().len();
        match running {
            0 => "Everything at a glance".to_string(),
            1 => "1 camera is recording".to_string(),
            n => format!("{n} cameras are recording"),
        }
    };
    let loaded = Memo::new(move |_| ctx.snapshot.with(|s| s.loaded || !s.cameras.is_empty()));
    let failure = Memo::new(move |_| ctx.snapshot.with(|s| s.fetch_error.clone()));
    let none = Memo::new(move |_| loaded.get() && ctx.cameras.read().is_empty());
    let fetching = Signal::derive(move || ctx.snapshot.with(|s| s.fetching));

    view! {
        <section class="view dashboard">
            <header class="head">
                <div class="titles">
                    <h1>"Dashboard"</h1>
                    <p>{detail}</p>
                </div>
                <Show when=move || !ctx.offline.get()>
                    <IconButton
                        icon="arrows-clockwise"
                        label="Look for cameras again"
                        framed=true
                        spin=fetching
                        disabled=fetching
                        on:click=move |_| ctx.send(Refresh {}, "Couldn’t refresh")
                    />
                </Show>
                <Button icon="squares-four" on:click=move |_| ctx.show_view(ALL)>"Watch all"</Button>
            </header>
            <div class="ui-body dashboard-body">
                {move || failure.get().map(|error| view! {
                    <Banner text=error>
                        <Button small=true busy=fetching on:click=move |_| ctx.send(Refresh {}, "Couldn’t refresh")>"Try again"</Button>
                    </Banner>
                })}
                <Counts watch pick loaded />
                <div class="dashboard-grid">
                    <Connections watch pick loaded none />
                    <System watch />
                    <Events now />
                    <Recordings saved now again=load />
                    <Screenshots saved again=load />
                </div>
            </div>
        </section>
    }
}

/// A part of the dashboard, with a way to the screen that has more.
#[component]
pub fn Tile(
    #[prop(into)] title: Signal<String>,
    class: &'static str,
    #[prop(optional, into)] more: Option<(&'static str, Callback<()>)>,
    #[prop(optional, into)] extra: ViewFn,
    children: Children,
) -> impl IntoView {
    view! {
        <section class=format!("dashboard-tile {class}") aria-label=title>
            <header>
                <h2>{title}</h2>
                {extra.run()}
                {more.map(|(label, go)| view! {
                    <button type="button" class="dashboard-more" on:click=move |_| go.run(())>
                        {label}
                        {icon("caret-right")}
                    </button>
                })}
            </header>
            {children()}
        </section>
    }
}

/// A short remark in a tile that has nothing to show.
#[component]
pub fn Calm(
    icon: &'static str,
    #[prop(into)] text: Signal<String>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        <div class="dashboard-calm">
            {crate::ui::icon(icon)}
            <p>{text}</p>
            {children.map(|children| children())}
        </div>
    }
}
