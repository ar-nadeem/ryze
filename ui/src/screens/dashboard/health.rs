//! The counts at the top, and the connection of every camera.

use leptos::prelude::*;

use super::{
    Calm, Tile, Watch,
    numbers::{Health, age, rate},
};
use crate::{api::StreamHealth, ctx::Ctx, ui::*};

/// Which cameras the list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    All,
    Online,
    Offline,
    Streaming,
}

impl Pick {
    fn has(self, health: Health, online: bool) -> bool {
        match self {
            Self::All => true,
            Self::Online => online,
            Self::Offline => !online,
            Self::Streaming => health == Health::Live,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Line {
    mac: String,
    name: String,
    model: String,
    online: bool,
    health: Health,
    stream: Option<StreamHealth>,
}

fn lines(ctx: Ctx, watch: Watch) -> Vec<Line> {
    let stats = watch.stats.read();
    let stream = |mac: &str| stats.as_ref().and_then(|s| s.streams.iter().find(|s| s.mac == mac).cloned());
    let line = |c: &crate::api::Camera| {
        let stream = stream(&c.mac);
        Line {
            mac: c.mac.clone(),
            name: c.name.clone(),
            model: model_of(c),
            online: c.online,
            health: Health::of(c, stream.as_ref()),
            stream,
        }
    };
    ctx.cameras.with(|all| all.iter().map(line).collect())
}

fn model_of(camera: &crate::api::Camera) -> String {
    text::model_name(&camera.model).to_string()
}

#[component]
pub fn Counts(watch: Watch, pick: RwSignal<Pick>, loaded: Memo<bool>) -> impl IntoView {
    let ctx = Ctx::get();
    let all = Memo::new(move |_| lines(ctx, watch));
    let count = move |which: Pick| all.with(|all| all.iter().filter(|l| which.has(l.health, l.online)).count());
    let rooms = move || {
        let rooms = ctx.settings.with(|s| {
            let here = |mac: &String| ctx.cameras.with(|all| all.iter().any(|c| c.mac == *mac));
            let mut rooms: Vec<String> =
                s.rooms.iter().filter(|(mac, r)| !r.is_empty() && here(mac)).map(|(_, r)| r.clone()).collect();
            rooms.sort();
            rooms.dedup();
            rooms.len()
        });
        match rooms {
            0 => "On your account".to_string(),
            1 => "In 1 room".to_string(),
            n => format!("In {n} rooms"),
        }
    };
    let away = move || {
        let names = all.with(|all| all.iter().filter(|l| !l.online).map(|l| l.name.clone()).collect::<Vec<_>>());
        if names.is_empty() { "None".to_string() } else { names.join(", ") }
    };
    let traffic = move || match watch.stats.with(|s| s.as_ref().map(|s| s.streams.iter().map(|s| s.kbps).sum::<f64>()))
    {
        Some(kbps) if kbps > 0.0 => rate(kbps),
        _ => "No video right now".to_string(),
    };
    let known = Memo::new(move |_| watch.stats.read().is_some());
    let tile = move |which: Pick, key: &'static str, label: &'static str, note: Signal<String>| {
        let ready = move || loaded.get() && (which != Pick::Streaming || known.get() || watch.problem.read().is_some());
        view! {
            <button
                type="button"
                class="dashboard-count"
                data-count=key
                aria-pressed=move || flag(pick.get() == which)
                on:click=move |_| pick.update(|p| *p = if *p == which { Pick::All } else { which })
            >
                <span>{label}</span>
                {move || if ready() {
                    view! { <b>{count(which)}</b> }.into_any()
                } else {
                    view! { <Skeleton class="dashboard-count-wait" /> }.into_any()
                }}
                <small>{note}</small>
            </button>
        }
    };
    view! {
        <div class="dashboard-counts" role="group" aria-label="Cameras. Choose which ones the list shows.">
            {tile(Pick::All, "all", "Cameras", Signal::derive(rooms))}
            {tile(Pick::Online, "online", "Online", Signal::derive(move || format!("Of {}", count(Pick::All))))}
            {tile(Pick::Offline, "offline", "Offline", Signal::derive(away))}
            {tile(Pick::Streaming, "streaming", "Streaming", Signal::derive(traffic))}
        </div>
    }
}

#[component]
pub fn Connections(watch: Watch, pick: RwSignal<Pick>, loaded: Memo<bool>, none: Memo<bool>) -> impl IntoView {
    let ctx = Ctx::get();
    let all = Memo::new(move |_| lines(ctx, watch));
    // The order only changes when a camera's state does, so rows don't jump.
    let order = Memo::new(move |_| {
        let pick = pick.get();
        let mut shown: Vec<_> = all.with(|all| {
            all.iter().filter(|l| pick.has(l.health, l.online)).map(|l| (l.health.rank(), l.mac.clone())).collect()
        });
        shown.sort_by_key(|(rank, _)| *rank);
        shown.into_iter().map(|(_, mac)| mac).collect::<Vec<_>>()
    });
    let title = Signal::derive(move || {
        match pick.get() {
            Pick::All => "Connections",
            Pick::Online => "Online cameras",
            Pick::Offline => "Offline cameras",
            Pick::Streaming => "Streaming cameras",
        }
        .to_string()
    });
    let nothing = move || {
        if !loaded.get() {
            return Some(view! { <div class="dashboard-lines">{(0..4).map(|_| view! { <Skeleton class="dashboard-line-wait" /> }).collect_view()}</div> }.into_any());
        }
        if none.get() {
            return Some(view! { <Calm icon="video-camera" text="There are no cameras on this account yet. Add one in the phone app." /> }.into_any());
        }
        if order.read().is_empty() {
            let text = match pick.get() {
                Pick::Offline => "Every camera is online.",
                Pick::Streaming => "No camera is sending video right now.",
                _ => "No camera is online right now.",
            };
            return Some(view! { <Calm icon="check-circle" text=text /> }.into_any());
        }
        None
    };
    let show_all =
        move || {
            (pick.get() != Pick::All).then(|| view! {
            <button type="button" class="dashboard-more" on:click=move |_| pick.set(Pick::All)>"Show all"</button>
        })
        };
    let has_rows = move || loaded.get() && !order.read().is_empty();
    view! {
        <Tile title class="dashboard-health" extra=move || show_all>
            {nothing}
            <Show when=has_rows>
                <div class="dashboard-labels" aria-hidden="true">
                    <span>"Camera"</span>
                    <span>"Frames"</span>
                    <span>"Data"</span>
                    <span>"Picture"</span>
                    <span title="How old the newest picture is">"Age"</span>
                    <span title="How often the connection had to be made again">"Reconnects"</span>
                </div>
            </Show>
            <div class="dashboard-lines">
                <For each=move || order.get() key=Clone::clone let:mac>
                    <Row mac all />
                </For>
            </div>
        </Tile>
    }
}

#[component]
fn Row(mac: String, all: Memo<Vec<Line>>) -> impl IntoView {
    let ctx = Ctx::get();
    let mac = StoredValue::new(mac);
    let line = Memo::new(move |_| all.with(|all| mac.with_value(|mac| all.iter().find(|l| l.mac == *mac).cloned())));
    let read = move |f: fn(&Line) -> String| move || line.with(|l| l.as_ref().map(f).unwrap_or_default());
    // Without video the numbers of the stream mean nothing.
    fn number(line: &Line, f: fn(&StreamHealth) -> String) -> String {
        line.stream.as_ref().filter(|_| line.health == Health::Live).map_or_else(|| "–".into(), f)
    }
    let state = read(|l| l.health.label(l.stream.as_ref().and_then(|s| s.retry_in_ms)));
    let problem = move || line.with(|l| l.as_ref()?.stream.as_ref()?.last_error.clone()).filter(|e| !e.is_empty());
    let said = move || {
        let name = read(|l| l.name.clone())();
        format!("{name}, {}{}. Open the camera.", state(), problem().map(|p| format!(", {p}")).unwrap_or_default())
    };
    view! {
        <button
            type="button"
            class="dashboard-line"
            data-h=move || line.with(|l| l.as_ref().map_or("offline", |l| l.health.code()))
            aria-label=said
            title=move || problem().unwrap_or_default()
            on:click=move |_| ctx.open_camera(&mac.get_value())
        >
            <span class="dashboard-who">
                <i></i>
                <b>{read(|l| l.name.clone())}</b>
                <small>{state} " · " {move || problem().unwrap_or_else(read(|l| l.model.clone()))}</small>
            </span>
            <span>{read(|l| number(l, |s| format!("{:.0} fps", s.fps)))}</span>
            <span>{read(|l| number(l, |s| rate(s.kbps)))}</span>
            <span>{read(|l| number(l, |s| format!("{} × {}", s.width, s.height)))}</span>
            <span>{read(|l| number(l, |s| s.frame_age_ms.map_or_else(|| "–".into(), age)))}</span>
            <span>{read(|l| l.stream.as_ref().map_or_else(|| "–".into(), |s| s.reconnects.to_string()))}</span>
        </button>
    }
}
