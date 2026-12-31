//! What Wyze's cloud noticed at the open camera, with pictures and clips.

use leptos::{html, prelude::*, task::spawn_local};
use web_sys::{ScrollBehavior, ScrollIntoViewOptions, ScrollLogicalPosition};

use crate::{
    api::{CloudEvent, EventPicture, EventVideo, LoadEvents, ToastKind},
    ctx::Ctx,
    media::{BlobUrl, when_seen},
    tauri::{invoke, invoke_bytes},
    ui::{Empty, OfflineEmpty, icon, text},
};

#[derive(Clone, PartialEq)]
enum Events {
    Loading,
    Loaded(Vec<CloudEvent>),
    Failed(String),
    Offline,
}

#[component]
pub fn EventsPanel() -> impl IntoView {
    let ctx = Ctx::get();
    let has_card = crate::screens::all().iter().any(|screen| screen.id == "sdcard");
    let events = RwSignal::new(Events::Loading);
    let again = RwSignal::new(());
    let list = NodeRef::<html::Div>::new();
    let ticket = StoredValue::new(0_u32);

    // Follows `wanted` rather than the open screen, so loading starts at once.
    Effect::new(move |_| {
        again.track();
        let offline = ctx.offline.get();
        ticket.update_value(|n| *n += 1);
        let Some(mac) = ctx.wanted.get() else { return };
        if offline {
            return events.set(Events::Offline);
        }
        let mine = ticket.get_value();
        events.set(Events::Loading);
        if let Some(list) = list.get_untracked() {
            list.set_scroll_top(0);
        }
        spawn_local(async move {
            let loaded = match invoke(LoadEvents { mac }).await {
                Ok(found) => Events::Loaded(found),
                Err(error) => Events::Failed(error),
            };
            if mine == ticket.get_value() {
                events.set(loaded);
            }
        });
    });

    let loading = Memo::new(move |_| *events.read() == Events::Loading);
    let content = move || {
        match events.get() {
        Events::Loading => (0..6).map(|_| skeleton()).collect_view().into_any(),
        Events::Offline => view! {
            <OfflineEmpty text="Events come from the camera maker’s cloud. Live video, recording and screenshots still work." />
        }
        .into_any(),
        Events::Failed(error) => view! {
            <Empty icon="warning" title="Couldn’t load events" text=error>
                <button class="btn small" on:click=move |_| again.set(())>
                    "Try again"
                </button>
            </Empty>
        }
        .into_any(),
        Events::Loaded(found) if found.is_empty() => view! {
            <Empty icon="bell" title="All quiet" text="There are no events for this camera from the last 3 days." />
        }
        .into_any(),
        Events::Loaded(found) => rows(ctx.wanted.get_untracked().unwrap_or_default(), found).into_any(),
    }
    };
    view! {
        <aside class="events" aria-label="Cloud events">
            <header>
                <div>
                    <h2>"Cloud events"</h2>
                    <p>"Last 3 days"</p>
                </div>
                <button
                    class="icon-btn"
                    class:spin=loading
                    id="events-refresh"
                    data-tip="Refresh events"
                    aria-label="Refresh events"
                    disabled=move || loading.get() || ctx.offline.get()
                    on:click=move |_| again.set(())
                >
                    {icon("arrows-clockwise")}
                </button>
            </header>
            <div class="event-list" id="event-list" node_ref=list>
                {content}
            </div>
            {has_card
                .then(|| {
                    view! {
                        <button class="sd" on:click=move |_| ctx.go("sdcard", ctx.selected())>
                            {icon("hard-drives")}
                            <span>"Look on the camera’s SD card"</span>
                            {icon("caret-right")}
                        </button>
                    }
                })}
        </aside>
    }
}

fn skeleton() -> impl IntoView {
    view! {
        <div class="event skeleton">
            <div class="pic">
                <div class="sheen"></div>
            </div>
            <div>
                <b>
                    <div class="sheen"></div>
                </b>
            </div>
        </div>
    }
}

fn rows(mac: String, events: Vec<CloudEvent>) -> impl IntoView {
    let mut last = String::new();
    let row = |(i, event): (usize, CloudEvent)| {
        let day = text::day(event.ts);
        let heading = (day != last).then(|| view! { <h3>{day.clone()}</h3> });
        last = day;
        view! {
            {heading}
            <EventRow mac=mac.clone() event place=i />
        }
    };
    events.into_iter().enumerate().map(row).collect_view()
}

#[component]
fn EventRow(mac: String, event: CloudEvent, place: usize) -> impl IntoView {
    let ctx = Ctx::get();
    let label = event.labels.join(", ");
    let clip = RwSignal::new_local(None::<BlobUrl>);
    let fetching = RwSignal::new(false);
    let ids = StoredValue::new((mac.clone(), event.id.clone()));
    let play = move |_| {
        if clip.with_untracked(Option::is_some) {
            return clip.set(None);
        }
        fetching.set(true);
        spawn_local(async move {
            let (mac, id) = ids.get_value();
            match invoke_bytes(EventVideo { mac, id }).await {
                // Does nothing when the row is gone by now.
                Ok(bytes) => drop(clip.try_set(BlobUrl::new(&bytes, "video/mp4"))),
                Err(error) => ctx.toast(ToastKind::Error, "Couldn’t play that event", error, None),
            }
            fetching.try_set(false);
        });
    };
    let button = event.has_video.then(|| {
        view! {
            <button class="icon-btn" aria-label=format!("Play video, {label}") title="Play video" disabled=fetching on:click=play>
                {icon("play")}
            </button>
        }
    });
    view! {
        <div class="event" title=format!("Event {}", event.id) style:animation-delay=format!("{}ms", place.min(10) * 35)>
            <EventPic mac event=event.clone() />
            <div>
                <b>{label.clone()}</b>
                <time>{text::time(event.ts)}</time>
            </div>
            {button}
        </div>
        {move || clip.with(|clip| clip.as_ref().map(|url| view! { <Clip src=url.0.clone() /> }))}
    }
}

#[component]
fn Clip(src: String) -> impl IntoView {
    let video = NodeRef::<html::Video>::new();
    let playing = StoredValue::new_local(None::<web_sys::HtmlVideoElement>);
    video.on_load(move |video| {
        playing.set_value(Some(video.clone()));
        // Laid out only a moment from now, and then it can be scrolled to.
        request_animation_frame(move || {
            let options = ScrollIntoViewOptions::new();
            options.set_block(ScrollLogicalPosition::Nearest);
            options.set_behavior(ScrollBehavior::Smooth);
            video.scroll_into_view_with_scroll_into_view_options(&options);
        });
    });
    // A video that left the page would play on until it is collected.
    on_cleanup(move || {
        playing.try_with_value(|video| video.as_ref().map(|v| v.pause()));
    });
    view! {
        <div class="event-clip">
            <video node_ref=video src=src controls autoplay></video>
        </div>
    }
}

/// The small picture. Fetched when its row comes into view.
#[component]
fn EventPic(mac: String, event: CloudEvent) -> impl IntoView {
    let node = NodeRef::<html::Div>::new();
    let picture = RwSignal::new_local(None::<BlobUrl>);
    let problem = RwSignal::new(None::<&'static str>);
    if event.has_picture {
        let command = EventPicture { mac, id: event.id };
        when_seen(node, move || {
            spawn_local(async move {
                match invoke_bytes(command).await {
                    Ok(bytes) if bytes.byte_length() > 0 => drop(picture.try_set(BlobUrl::new(&bytes, ""))),
                    Ok(_) => drop(problem.try_set(Some("There is no picture for this event"))),
                    Err(_) => drop(problem.try_set(Some("The picture couldn’t be loaded"))),
                }
            });
        });
    }
    let image = move || picture.with(|p| p.as_ref().map(|url| view! { <img alt="" src=url.0.clone() /> }));
    view! {
        <div class="pic" title=move || problem.get() node_ref=node>
            {icon(event.kind.icon())}
            {image}
        </div>
    }
}
