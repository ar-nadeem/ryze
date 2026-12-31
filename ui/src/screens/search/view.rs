//! One event, big: its clip, or else its picture.

use leptos::{ev, html, prelude::*, task::spawn_local};
use wasm_bindgen::JsCast;
use web_sys::Element;

use super::{
    Found,
    media::{self, Picture},
};
use crate::{
    api::FoundEvent,
    dom,
    media::BlobUrl,
    player::{Player, Remote, Source, State},
    screens,
    ui::*,
};

#[component]
pub fn Viewer(found: Found) -> impl IntoView {
    let open = RwSignal::new(false);
    // Stays while the dialog fades out.
    let shown = RwSignal::new(None::<usize>);
    Effect::new(move |_| {
        if let Some(place) = found.open.get() {
            shown.set(Some(place));
            open.set(true);
        } else {
            open.set(false);
        }
    });
    Effect::new(move |before: Option<bool>| {
        let now = open.get();
        if before == Some(true) && !now {
            found.open.set(None);
            spawn_local(async move {
                dom::sleep(200).await;
                if open.try_get_untracked() == Some(false) {
                    shown.try_set(None);
                }
            });
        }
        now
    });
    let event = Memo::new(move |_| {
        let place = shown.get()?;
        found.events.with(|all| all.get(place).cloned())
    });
    view! {
        <Dialog open dismiss=true>
            <div class="search-view">{move || event.get().map(|event| view! { <Big found event open /> })}</div>
        </Dialog>
    }
}

#[derive(Clone, PartialEq)]
enum Clip {
    None,
    Loading,
    Ready,
    Failed(String),
}

#[component]
fn Big(found: Found, event: FoundEvent, open: RwSignal<bool>) -> impl IntoView {
    let ctx = found.ctx;
    let remote = Remote::new();
    let clip = RwSignal::new(if event.event.has_video { Clip::Loading } else { Clip::None });
    let url = StoredValue::new_local(None::<BlobUrl>);
    let source = RwSignal::new(None::<Source>);
    let picture = RwSignal::new(found.pictures.now(&event));
    let this = StoredValue::new(event.clone());

    if picture.get_untracked() == Picture::Waiting {
        spawn_local(async move {
            picture.try_set(found.pictures.fetch(this.get_value()).await);
        });
    }
    let fetch = move || {
        clip.set(Clip::Loading);
        spawn_local(async move {
            // Paging through quickly fetches only where it stops.
            dom::sleep(150).await;
            let Some(event) = this.try_get_value() else { return };
            match media::clip(event).await {
                Ok(got) => {
                    source.try_set(Some(Source::File { url: got.0.clone() }));
                    url.try_set_value(Some(got));
                    clip.try_set(Clip::Ready);
                }
                Err(error) => drop(clip.try_set(Clip::Failed(error))),
            }
        });
    };
    if event.event.has_video {
        fetch();
    }

    // The keyboard starts here, so that the space bar means the video.
    let stage = NodeRef::<html::Div>::new();
    stage.on_load(move |stage| {
        request_animation_frame(move || {
            let _ = stage.focus();
        });
    });

    let place = move || found.open.get().unwrap_or_default();
    let count = move || found.events.read().len();
    let turn = move |older: bool| {
        let (at, all) = untrack(|| (place(), count()));
        let next = if older { Some(at + 1).filter(|n| *n < all) } else { at.checked_sub(1) };
        if next.is_some() {
            found.open.set(next);
        }
    };
    let keys = window_event_listener(ev::keydown, move |event| {
        if event.ctrl_key() || event.alt_key() || event.meta_key() || !open.get_untracked() {
            return;
        }
        let on = event.target().and_then(|t| t.dyn_into::<Element>().ok());
        let on = |selector: &str| on.as_ref().is_some_and(|e| e.closest(selector).is_ok_and(|found| found.is_some()));
        let video = *clip.read_untracked() == Clip::Ready;
        match event.key().as_str() {
            "PageUp" => turn(false),
            "PageDown" => turn(true),
            "ArrowLeft" if !video => turn(false),
            "ArrowRight" if !video => turn(true),
            // The player only listens to keys pressed inside it.
            _ if !video || on(".player, button") => return,
            " " if *remote.state.read_untracked() == State::Playing => remote.pause(),
            " " => remote.play(),
            "ArrowLeft" => remote.seek((remote.time.get_untracked() - 5.0).max(0.0)),
            "ArrowRight" => remote.seek(remote.time.get_untracked() + 5.0),
            _ => return,
        }
        event.prevent_default();
        event.stop_immediate_propagation();
    });
    on_cleanup(move || keys.remove());

    let FoundEvent { mac, camera, event } = event;
    let glyph = event.kind.icon();
    let still = move || match picture.get() {
        Picture::Ready(url) => Some(view! { <img alt="" src=url /> }),
        _ => None,
    };
    let picture_note = move || match picture.get() {
        Picture::Ready(_) | Picture::Waiting => None,
        Picture::Missing => Some("No picture or video was stored for this event."),
        Picture::Failed => Some("The picture couldn’t be loaded, and no video was stored."),
    };
    let content = move || match clip.get() {
        Clip::Ready => view! { <Player source=source remote /> }.into_any(),
        Clip::Loading => view! {
            {still}
            <div class="search-over" role="status">
                <span class="spin">{icon("circle-notch")}</span>
                <p>"Getting the video"</p>
            </div>
        }
        .into_any(),
        Clip::Failed(error) => view! {
            {still}
            <div class="search-over dark" role="alert">
                {icon("video-camera-slash")}
                <p>{error}</p>
                <Button small=true attr:id="search-clip-again" on:click=move |_| fetch()>"Try again"</Button>
            </div>
        }
        .into_any(),
        Clip::None => view! {
            {still}
            {move || picture_note().map(|note| view! {
                <div class="search-over">
                    {icon(glyph)}
                    <p>{note}</p>
                </div>
            })}
        }
        .into_any(),
    };
    let only_picture = move || *clip.read() == Clip::None && matches!(*picture.read(), Picture::Ready(_));
    let camera_mac = StoredValue::new(mac);
    let has_sd = screens::all().iter().any(|s| s.id == "sdcard");
    let ts = event.ts;
    view! {
        <header>
            {icon(glyph)}
            <div>
                <h2>{event.labels.join(", ")}</h2>
                <p>{format!("{}, {}, {camera}", text::day(ts), text::time(ts))}</p>
            </div>
            <IconButton icon="x" label="Close (Esc)" attr:id="search-close" on:click=move |_| open.set(false) />
        </header>
        <div class="search-stage" tabindex="-1" node_ref=stage>{content}</div>
        <footer>
            <IconButton
                icon="caret-left"
                label="Newer event (Page Up)"
                disabled=Signal::derive(move || place() == 0)
                attr:id="search-newer"
                on:click=move |_| turn(false)
            />
            <IconButton
                icon="caret-right"
                label="Older event (Page Down)"
                disabled=Signal::derive(move || place() + 1 >= count())
                attr:id="search-older"
                on:click=move |_| turn(true)
            />
            <p>{move || only_picture().then_some("A picture was stored, but no video.")}</p>
            {has_sd.then(|| view! {
                <Button
                    small=true
                    look=Look::Ghost
                    icon="clock-counter-clockwise"
                    attr:id="search-sd"
                    attr:title="What the camera’s SD card recorded at this time"
                    on:click=move |_| {
                        open.set(false);
                        ctx.go("sdcard", Some(format!("{}@{}", camera_mac.get_value(), ts.round())));
                    }
                >
                    "Look on SD card"
                </Button>
            })}
            <Button
                small=true
                icon="video-camera"
                attr:id="search-live"
                on:click=move |_| {
                    open.set(false);
                    ctx.open_camera(&camera_mac.get_value());
                }
            >
                "Open camera"
            </Button>
        </footer>
    }
}
