//! What is being recorded, and what was saved.

use leptos::prelude::*;

use super::{Calm, Saved, Tile, numbers::ago};
use crate::{
    api::{FileKind, FileSource, LibraryItem, thumb_url},
    camera::actions::toggle_recording,
    ctx::Ctx,
    ui::*,
};

const PICTURES: usize = 6;
const VIDEOS: usize = 3;

#[component]
pub fn Recordings(saved: RwSignal<Saved>, now: RwSignal<f64>, #[prop(into)] again: Callback<()>) -> impl IntoView {
    let ctx = Ctx::get();
    let running = Memo::new(move |_| {
        let mut all: Vec<(String, f64)> =
            ctx.recordings.with(|r| r.iter().map(|(mac, start)| (mac.clone(), *start)).collect());
        all.sort_by(|a, b| a.1.total_cmp(&b.1));
        all.into_iter().map(|(mac, _)| mac).collect::<Vec<_>>()
    });
    let today = Memo::new(move |_| match &*saved.read() {
        Saved::Waiting => None,
        Saved::Failed(error) => Some(Err(error.clone())),
        Saved::There(items) => {
            // The list has the newest first.
            let today: Vec<&LibraryItem> = items.iter().take_while(|i| text::day(i.ts) == "Today").collect();
            let videos = today.iter().filter(|i| i.kind == FileKind::Video).count();
            let bytes: f64 = today.iter().map(|i| i.bytes).sum();
            Some(Ok((videos, today.len() - videos, bytes)))
        }
    });
    let latest = Memo::new(move |_| match &*saved.read() {
        Saved::There(items) => {
            items.iter().filter(|i| i.kind == FileKind::Video).take(VIDEOS).cloned().collect::<Vec<_>>()
        }
        _ => Vec::new(),
    });
    let count = |n: usize, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") };
    let summary = move || {
        match today.get() {
        None => view! { <Skeleton class="dashboard-line-wait" /> }.into_any(),
        Some(Err(error)) => view! {
            <Calm icon="warning" text=error>
                <Button small=true icon="arrows-clockwise" on:click=move |_| again.run(())>"Try again"</Button>
            </Calm>
        }
        .into_any(),
        Some(Ok((videos, pictures, bytes))) => view! {
            <button type="button" class="dashboard-fact" data-fact="today" on:click=move |_| ctx.go("library", None)>
                {icon("folder-open")}
                <span>"Saved today"</span>
                <b>
                    {if videos + pictures == 0 {
                        "Nothing yet".to_string()
                    } else {
                        format!("{}, {}, {}", count(videos, "video", "videos"), count(pictures, "picture", "pictures"), text::bytes(bytes))
                    }}
                </b>
            </button>
        }
        .into_any(),
    }
    };
    view! {
        <Tile title="Recording" class="dashboard-recording" more=("Library", Callback::new(move |()| ctx.go("library", None)))>
            <div class="dashboard-lines">
                <For each=move || running.get() key=Clone::clone let:mac>
                    <Running mac />
                </For>
            </div>
            {move || running.read().is_empty().then(|| view! { <p class="dashboard-note">"No camera is recording right now."</p> })}
            <div class="dashboard-lines">
                <For each=move || latest.get() key=|i| (i.id.clone(), i.seconds.map(f64::to_bits)) let:item>
                    <Video item now />
                </For>
            </div>
            {summary}
        </Tile>
    }
}

/// A saved video. Opens in the library.
#[component]
fn Video(item: LibraryItem, now: RwSignal<f64>) -> impl IntoView {
    let ctx = Ctx::get();
    let broken = RwSignal::new(false);
    let source = match item.source {
        FileSource::Replay => "Replay",
        FileSource::Sd => "SD card",
        FileSource::Event => "Event",
        FileSource::Clip => "Clip",
        _ => "Recording",
    };
    let about = match item.seconds {
        Some(seconds) => format!("{source}, {}", text::length(seconds * 1000.0)),
        None => source.to_string(),
    };
    let (id, ts) = (item.id.clone(), item.ts);
    view! {
        <button type="button" class="dashboard-event" data-video=item.id.clone() on:click=move |_| ctx.go("library", Some(id.clone()))>
            <i class="dashboard-picture">
                {icon("film-strip")}
                <img alt="" decoding="async" draggable="false" hidden=broken src=thumb_url(&item.id) on:error=move |_| broken.set(true) />
            </i>
            <span>
                <b>{item.camera.clone()}</b>
                <small>{about}</small>
            </span>
            <time title=text::time(ts)>{move || ago(now.get() - ts)}</time>
        </button>
    }
}

#[component]
fn Running(mac: String) -> impl IntoView {
    let ctx = Ctx::get();
    let mac = StoredValue::new(mac);
    let busy = RwSignal::new(false);
    let name = move || mac.with_value(|mac| ctx.camera(mac)).map_or_else(|| "Camera".to_string(), |c| c.name);
    let time = move || mac.with_value(|mac| ctx.recording_for(mac)).map(text::length).unwrap_or_default();
    view! {
        <div class="dashboard-running">
            <button type="button" class="dashboard-event" on:click=move |_| ctx.open_camera(&mac.get_value())>
                <i class="dashboard-rec"></i>
                <span>
                    <b>{name}</b>
                    <small>{time}</small>
                </span>
            </button>
            <Button
                small=true
                icon="stop"
                busy=busy
                attr:aria-label=move || format!("Stop recording {}", name())
                on:click=move |_| toggle_recording(ctx, mac.get_value(), busy)
            >
                "Stop"
            </Button>
        </div>
    }
}

#[component]
pub fn Screenshots(saved: RwSignal<Saved>, #[prop(into)] again: Callback<()>) -> impl IntoView {
    let ctx = Ctx::get();
    let latest = Memo::new(move |_| match &*saved.read() {
        Saved::There(items) => {
            items.iter().filter(|i| i.kind == FileKind::Screenshot).take(PICTURES).cloned().collect::<Vec<_>>()
        }
        _ => Vec::new(),
    });
    let instead = move || {
        match &*saved.read() {
        Saved::Waiting => Some(
            view! { <div class="dashboard-pictures">{(0..PICTURES).map(|_| view! { <Skeleton class="dashboard-shot-wait" /> }).collect_view()}</div> }
                .into_any(),
        ),
        Saved::Failed(error) => Some(
            view! {
                <Calm icon="warning" text=error.clone()>
                    <Button small=true icon="arrows-clockwise" on:click=move |_| again.run(())>"Try again"</Button>
                </Calm>
            }
            .into_any(),
        ),
        Saved::There(_) if latest.read().is_empty() => {
            Some(view! { <Calm icon="camera" text="Screenshots you take from a camera show up here." /> }.into_any())
        }
        Saved::There(_) => None,
    }
    };
    view! {
        <Tile
            title="Latest screenshots"
            class="dashboard-shots"
            more=("All screenshots", Callback::new(move |()| ctx.go("library", Some("type:screenshot".into()))))
        >
            {instead}
            <Show when=move || !latest.read().is_empty()>
                <div class="dashboard-pictures">
                    <For each=move || latest.get() key=|i| i.id.clone() let:item>
                        <Shot item />
                    </For>
                </div>
            </Show>
        </Tile>
    }
}

#[component]
fn Shot(item: LibraryItem) -> impl IntoView {
    let ctx = Ctx::get();
    let broken = RwSignal::new(false);
    let when = format!("{}, {}", text::day(item.ts), text::time(item.ts));
    let id = item.id.clone();
    view! {
        <button
            type="button"
            class="dashboard-shot"
            title=when.clone()
            aria-label=format!("Screenshot of {}, {when}", item.camera)
            on:click=move |_| ctx.go("library", Some(id.clone()))
        >
            {icon("image")}
            <img alt="" decoding="async" draggable="false" hidden=broken src=thumb_url(&item.id) on:error=move |_| broken.set(true) />
            <span>{item.camera.clone()}</span>
        </button>
    }
}
