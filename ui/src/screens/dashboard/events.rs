//! What Wyze's cloud noticed at all cameras in the last day.

use leptos::{prelude::*, task::spawn_local};

use super::{
    Calm, Tile,
    numbers::{ago, last_motion},
};
use crate::{
    api::{EventPicture, FoundEvent, NoteKind, NotificationSent, SearchEvents},
    ctx::Ctx,
    dom::Timer,
    media::BlobUrl,
    tauri::{invoke, invoke_bytes, listen},
    ui::*,
};

const DAY: f64 = 86_400_000.0;
/// Enough for a day of most homes. Motion further back than this is left out.
const LIMIT: u32 = 200;
const SHOWN: usize = 6;
/// Asked again this often while the screen is open.
const AGAIN: u64 = 180_000;

#[derive(Clone, PartialEq)]
enum Found {
    Waiting,
    Failed(String),
    There(Vec<FoundEvent>),
}

#[component]
pub fn Events(now: RwSignal<f64>) -> impl IntoView {
    let ctx = Ctx::get();
    let found = RwSignal::new(Found::Waiting);
    let busy = RwSignal::new(false);
    let ticket = StoredValue::new(0_u32);
    let load = move || {
        if ctx.offline.get_untracked() {
            return;
        }
        ticket.update_value(|n| *n += 1);
        let mine = ticket.get_value();
        busy.set(true);
        spawn_local(async move {
            let to = js_sys::Date::now();
            let reply =
                invoke(SearchEvents { macs: Vec::new(), from: to - DAY, to, kinds: Vec::new(), limit: LIMIT }).await;
            if ticket.try_get_value() != Some(mine) {
                return;
            }
            busy.set(false);
            match reply {
                Ok(events) => found.set(Found::There(events)),
                // An old list says more than an error, unless asked for.
                Err(_) if matches!(&*found.read_untracked(), Found::There(_)) => {}
                Err(error) => found.set(Found::Failed(error)),
            }
        });
    };
    Effect::new(move |_| {
        if ctx.offline.get() {
            // Whatever is still on its way no longer counts.
            ticket.update_value(|n| *n += 1);
            busy.set(false);
            found.set(Found::Waiting);
        } else {
            untrack(load);
        }
    });
    // A new event tells itself through its notification.
    let soon = StoredValue::new_local(None::<Timer>);
    listen::<NotificationSent>(move |note| {
        if !matches!(
            note.kind,
            NoteKind::Offline | NoteKind::Online | NoteKind::RecordingFailed | NoteKind::ConnectionFailed
        ) {
            soon.try_set_value(Timer::start(1500, load));
        }
    });
    let ticker = set_interval_with_handle(
        move || {
            if !document().hidden() {
                load();
            }
        },
        std::time::Duration::from_millis(AGAIN),
    );
    on_cleanup(move || {
        if let Ok(ticker) = ticker {
            ticker.clear();
        }
    });

    let recent = Memo::new(move |_| match &*found.read() {
        Found::There(events) => events.iter().take(SHOWN).cloned().collect::<Vec<_>>(),
        _ => Vec::new(),
    });
    let motion = Memo::new(move |_| match &*found.read() {
        Found::There(events) => last_motion(events).into_iter().take(SHOWN).collect::<Vec<_>>(),
        _ => Vec::new(),
    });
    let instead = move |quiet: &'static str, empty: bool| {
        if ctx.offline.get() {
            return Some(view! { <Calm icon="house-line" text="Events come from the camera maker’s cloud. They are back when you leave local network only." /> }.into_any());
        }
        match &*found.read() {
            Found::Waiting => Some(
                view! { <div class="dashboard-lines">{(0..4).map(|_| view! { <Skeleton class="dashboard-event-wait" /> }).collect_view()}</div> }.into_any(),
            ),
            Found::Failed(error) => Some(
                view! {
                    <Calm icon="warning" text=error.clone()>
                        <Button small=true icon="arrows-clockwise" busy=busy on:click=move |_| load()>"Try again"</Button>
                    </Calm>
                }
                .into_any(),
            ),
            Found::There(_) if empty => Some(view! { <Calm icon="bell" text=quiet /> }.into_any()),
            Found::There(_) => None,
        }
    };
    let refresh = move || {
        view! {
            <IconButton
                icon="arrows-clockwise"
                label="Look for new events"
                spin=busy
                disabled=Signal::derive(move || busy.get() || ctx.offline.get())
                on:click=move |_| load()
            />
        }
    };
    let when = move |ts: f64| move || ago(now.get() - ts);
    view! {
        <Tile title="Recent events" class="dashboard-events" extra=refresh>
            {move || instead("Nothing happened in the last 24 hours.", recent.read().is_empty())}
            <div class="dashboard-lines">
                <For each=move || recent.get() key=|f| (f.mac.clone(), f.event.id.clone()) let:found>
                    <button type="button" class="dashboard-event" on:click={
                        let mac = found.mac.clone();
                        move |_| open(ctx, &mac)
                    }>
                        <Picture found=found.clone() />
                        <span>
                            <b>{found.event.labels.join(", ")}</b>
                            <small>{found.camera.clone()}</small>
                        </span>
                        <time title=text::time(found.event.ts)>{when(found.event.ts)}</time>
                    </button>
                </For>
            </div>
        </Tile>
        <Tile title="Last motion" class="dashboard-motion">
            {move || instead("Nothing moved in the last 24 hours.", motion.read().is_empty())}
            <div class="dashboard-lines">
                <For each=move || motion.get() key=|f| (f.mac.clone(), f.event.id.clone()) let:found>
                    <button type="button" class="dashboard-event" on:click={
                        let mac = found.mac.clone();
                        move |_| open(ctx, &mac)
                    }>
                        <i class="dashboard-kind">{icon(found.event.kind.icon())}</i>
                        <span>
                            <b>{found.camera.clone()}</b>
                            <small>{found.event.labels.join(", ")}</small>
                        </span>
                        <time title=text::time(found.event.ts)>{when(found.event.ts)}</time>
                    </button>
                </For>
            </div>
        </Tile>
    }
}

/// The camera with its events beside it.
fn open(ctx: Ctx, mac: &str) {
    ctx.panel.set("events");
    ctx.open_camera(mac);
}

#[component]
fn Picture(found: FoundEvent) -> impl IntoView {
    let picture = RwSignal::new_local(None::<BlobUrl>);
    if found.event.has_picture {
        let command = EventPicture { mac: found.mac, id: found.event.id };
        spawn_local(async move {
            // Without a picture the icon stays.
            if let Ok(bytes) = invoke_bytes(command).await
                && bytes.byte_length() > 0
            {
                drop(picture.try_set(BlobUrl::new(&bytes, "")));
            }
        });
    }
    view! {
        <i class="dashboard-picture">
            {icon(found.event.kind.icon())}
            {move || picture.with(|p| p.as_ref().map(|url| view! { <img alt="" src=url.0.clone() /> }))}
        </i>
    }
}
