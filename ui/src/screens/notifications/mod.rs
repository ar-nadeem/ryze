//! What happened, by day: the history of notifications.

mod store;

use std::time::Duration;

use leptos::{ev::KeyboardEvent, prelude::*};
use wasm_bindgen::JsCast;
use web_sys::Element;

use self::store::{Filter, Notes, Phase};
use super::Screen;
use crate::{
    api::{Note, NoteKind},
    ctx::Ctx,
    dnd, dom,
    ui::{text::day, *},
};

pub const SCREEN: Screen =
    Screen::new("notifications", "Notifications", "bell-ringing", || view! { <History /> }.into_any())
        .order(80)
        .setup(Notes::setup)
        .badge(|_| use_context::<Notes>().map_or(0, |notes| notes.unread.get()));

const KINDS: [(NoteKind, &str, &str); 9] = [
    (NoteKind::Person, "Person", "user"),
    (NoteKind::Motion, "Motion", "person-simple-walk"),
    (NoteKind::Sound, "Sound", "speaker-high"),
    (NoteKind::Alarm, "Alarm", "fire"),
    (NoteKind::Offline, "Camera offline", "wifi-slash"),
    (NoteKind::Online, "Camera back online", "wifi-high"),
    (NoteKind::ConnectionFailed, "Connection problem", "plugs"),
    (NoteKind::RecordingFailed, "Recording problem", "record"),
    (NoteKind::Other, "Other", "bell"),
];

/// Its place in the list, its name and its icon.
fn kind(kind: NoteKind) -> (usize, &'static str, &'static str) {
    let at = KINDS.iter().position(|k| k.0 == kind).unwrap_or(KINDS.len() - 1);
    (at, KINDS[at].1, KINDS[at].2)
}

fn trouble(kind: NoteKind) -> bool {
    matches!(kind, NoteKind::Alarm | NoteKind::Offline | NoteKind::ConnectionFailed | NoteKind::RecordingFailed)
}

type Day = (String, Vec<Note>);

#[component]
fn History() -> impl IntoView {
    let ctx = Ctx::get();
    let notes = Notes::get();

    // Moves "Today" and Do Not Disturb along.
    let minute = RwSignal::new(dnd::now());
    if let Ok(ticker) = set_interval_with_handle(move || minute.set(dnd::now()), Duration::from_secs(15)) {
        on_cleanup(move || ticker.clear());
    }

    let days = Memo::new(move |_| {
        minute.track();
        let filter = notes.filter.read();
        let mut days: Vec<Day> = Vec::new();
        for note in notes.list.read().iter().filter(|n| filter.lets(n)) {
            let name = day(note.ts);
            match days.last_mut() {
                Some((last, group)) if *last == name => group.push(note.clone()),
                _ => days.push((name, vec![note.clone()])),
            }
        }
        days
    });
    let total = Memo::new(move |_| notes.list.read().len());
    let muted = Memo::new(move |_| {
        minute.track();
        notes.muted.get().filter(|until| *until > dom::now())
    });
    let quiet = move || match muted.get() {
        Some(until) => Some(format!("Quiet until {}", dnd::short_time(until))),
        None => ctx.settings.with(|s| dnd::describe(&s.notifications.dnd, minute.get())),
    };
    let detail = move || {
        let count = match (notes.phase.get(), total.get(), notes.unread.get()) {
            (Phase::Loading, 0, _) => "Loading".to_string(),
            (Phase::Failed(_), 0, _) => "Not available".to_string(),
            (_, 0, _) => "Nothing new".to_string(),
            (.., 0) => "All read".to_string(),
            (.., unread) => format!("{unread} unread"),
        };
        [Some(count), quiet()].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    };
    let asking = RwSignal::new(false);
    let enabled = Memo::new(move |_| ctx.settings.read().notifications.enabled);
    let quiet_on = Memo::new(move |_| ctx.settings.read().notifications.dnd.on);
    let text = move || match total.get() {
        1 => "This removes the only notification from the history. It can’t be undone.".to_string(),
        n => format!(
            "This removes all {n} notifications from the history, also the ones a filter hides. It can’t be undone."
        ),
    };

    let actions = move || {
        view! {
            <div class="notifications-actions">
                <Switch
                    label="Do Not Disturb"
                    checked=quiet_on
                    on_change=move |on| ctx.save_settings(|s| s.notifications.dnd.on = on)
                    attr:id="notifications-dnd"
                    attr:title="Quiet during the hours in Settings. The history goes on."
                />
                <Button
                    look=Look::Ghost
                    small=true
                    busy=notes.muting
                    on:click=move |_| notes.mute(ctx, if muted.get_untracked().is_some() { 0 } else { 60 })
                    attr:id="notifications-mute"
                    attr:title="Holds notifications on the screen back, except smoke and carbon monoxide alarms."
                >
                    {move || if muted.get().is_some() { "End quiet" } else { "Quiet for an hour" }}
                </Button>
                <IconButton
                    icon="checks"
                    label="Mark all as read"
                    framed=true
                    disabled=Signal::derive(move || notes.unread.get() == 0)
                    on:click=move |_| notes.mark_all(ctx)
                    attr:id="notifications-read"
                />
                <IconButton
                    icon="trash"
                    label="Clear history"
                    framed=true
                    disabled=Signal::derive(move || total.get() == 0 || notes.clearing.get())
                    on:click=move |_| asking.set(true)
                    attr:id="notifications-clear"
                />
                <IconButton
                    icon="gear-six"
                    label="Notification settings"
                    framed=true
                    on:click=move |_| ctx.go("settings", Some("notifications".into()))
                    attr:id="notifications-settings"
                />
            </div>
        }
    };

    // Which of the five faces to show. A memo, so new notes don't rebuild the list.
    #[derive(Clone, PartialEq)]
    enum Face {
        Waiting,
        Broken(String),
        Nothing,
        Filtered,
        List,
    }
    let face = Memo::new(move |_| match (total.get(), notes.phase.get()) {
        (0, Phase::Loading) => Face::Waiting,
        (0, Phase::Failed(error)) => Face::Broken(error),
        (0, Phase::Ready) => Face::Nothing,
        _ if days.read().is_empty() => Face::Filtered,
        _ => Face::List,
    });
    let body = move || {
        match face.get() {
        Face::Waiting => view! { <Waiting /> }.into_any(),
        Face::Broken(error) => view! {
            <Empty icon="warning" title="Couldn’t load the history" text=error>
                <Button on:click=move |_| notes.load()>"Try again"</Button>
            </Empty>
        }
        .into_any(),
        Face::Nothing => view! {
            <Empty icon="bell" title="Nothing here yet" text="When a camera sees someone or loses its connection, it shows up here." />
        }
        .into_any(),
        Face::Filtered => view! {
            <Empty icon="funnel" title="No matches" text="No notifications fit these filters.">
                <Button on:click=move |_| notes.filter.set(Filter::default())>"Clear filters"</Button>
            </Empty>
        }
        .into_any(),
        Face::List => view! { <Days days /> }.into_any(),
    }
    };

    view! {
        <Page title="Notifications" detail actions>
            <div class="notifications">
                <Show when=move || !enabled.get()>
                    <div class="notifications-off" role="status">
                        {icon("bell-slash")}
                        <span>"Desktop notifications are off. New ones only show up here."</span>
                        <Button small=true on:click=move |_| ctx.save_settings(|s| s.notifications.enabled = true)>"Turn on"</Button>
                    </div>
                </Show>
                <Show when=move || matches!(notes.phase.get(), Phase::Failed(_)) && total.get() != 0>
                    <Banner text="Older notifications couldn’t be loaded.">
                        <Button small=true on:click=move |_| notes.load()>"Try again"</Button>
                    </Banner>
                </Show>
                <Show when=move || total.get() != 0>
                    <Filters />
                </Show>
                {body}
            </div>
            <Confirm
                open=asking
                title="Clear the history?"
                text=Signal::derive(text)
                yes="Clear"
                on_yes=move |()| notes.clear(ctx)
                attr:id="notifications-confirm"
            />
        </Page>
    }
}

#[component]
fn Filters() -> impl IntoView {
    let ctx = Ctx::get();
    let notes = Notes::get();
    let kinds = move || {
        let list = notes.list.read();
        let some = KINDS.iter().enumerate().filter_map(|(at, (kind, name, _))| {
            let count = list.iter().filter(|n| n.kind == *kind).count();
            let chosen = notes.filter.read().kind == Some(*kind);
            (count > 0 || chosen).then(|| (at.to_string(), format!("{name} ({count})")))
        });
        std::iter::once((String::new(), "All kinds".to_string())).chain(some).collect::<Vec<_>>()
    };
    // Cameras in the history, also those that are gone by now.
    let cameras = move || {
        let mut found: Vec<(String, String)> = Vec::new();
        for note in notes.list.read().iter().filter(|n| !n.mac.is_empty()) {
            if !found.iter().any(|(mac, _)| *mac == note.mac) {
                found.push((note.mac.clone(), ctx.camera(&note.mac).map_or(note.camera.clone(), |c| c.name)));
            }
        }
        found.sort_by_key(|(_, name)| name.to_lowercase());
        std::iter::once((String::new(), "All cameras".to_string())).chain(found).collect::<Vec<_>>()
    };
    // Memos, so the lists are only rebuilt when they really differ.
    let (kinds, cameras) = (Memo::new(move |_| kinds()), Memo::new(move |_| cameras()));
    let kind_now = Memo::new(move |_| notes.filter.read().kind.map_or(String::new(), |k| kind(k).0.to_string()));
    let camera_now = Memo::new(move |_| notes.filter.read().mac.clone().unwrap_or_default());
    let unread = Memo::new(move |_| notes.filter.read().unread);
    let filtered = Memo::new(move |_| notes.filter.read().is_set());
    view! {
        <div class="notifications-filters" role="group" aria-label="Filter">
            <Select
                label="Kind"
                options=kinds
                value=kind_now
                on_pick=move |at: String| {
                    let kind = at.parse::<usize>().ok().map(|at| KINDS[at].0);
                    notes.filter.update(|f| f.kind = kind);
                }
                attr:id="notifications-kind"
            />
            <Select
                label="Camera"
                options=cameras
                value=camera_now
                on_pick=move |mac: String| notes.filter.update(|f| f.mac = Some(mac).filter(|m| !m.is_empty()))
                attr:id="notifications-camera"
            />
            <Switch
                label="Unread only"
                checked=unread
                on_change=move |on| notes.filter.update(|f| f.unread = on)
                attr:id="notifications-unread"
            />
            <Show when=move || filtered.get()>
                <Button look=Look::Ghost small=true icon="x" on:click=move |_| notes.filter.set(Filter::default())>
                    "Clear filters"
                </Button>
            </Show>
        </div>
    }
}

#[component]
fn Days(days: Memo<Vec<Day>>) -> impl IntoView {
    let names = move || days.read().iter().map(|d| d.0.clone()).collect::<Vec<_>>();
    view! {
        <div class="notifications-list" on:keydown=walk>
            <For each=names key=|name| name.clone() let:name>
                <OneDay days name />
            </For>
        </div>
    }
}

#[component]
fn OneDay(days: Memo<Vec<Day>>, name: String) -> impl IntoView {
    let id = name.clone();
    let mine = move || days.with(|all| all.iter().find(|d| d.0 == id).map(|d| d.1.clone()).unwrap_or_default());
    view! {
        <section>
            <h3>{name}</h3>
            <ul>
                <For each=mine key=|note| note.id.clone() let:note>
                    <Row note />
                </For>
            </ul>
        </section>
    }
}

#[component]
fn Row(note: Note) -> impl IntoView {
    let ctx = Ctx::get();
    let notes = Notes::get();
    let (_, name, glyph) = kind(note.kind);
    let id = StoredValue::new(note.id);
    let mac = StoredValue::new(note.mac);
    let read = Memo::new(move |_| {
        id.with_value(|id| notes.list.with(|all| all.iter().find(|n| n.id == *id).is_none_or(|n| n.read)))
    });
    let known = Memo::new(move |_| mac.with_value(|mac| ctx.camera(mac)).is_some());
    let camera = note.camera.clone();
    let source = move || {
        let now = mac.with_value(|mac| ctx.camera(mac)).map(|c| c.name);
        match now {
            Some(name) => name,
            None if camera.is_empty() => name.to_string(),
            None => format!("{camera} (not in your list)"),
        }
    };
    let open = move |_| {
        id.with_value(|id| notes.mark_one(ctx, id));
        if known.get_untracked() {
            mac.with_value(|mac| ctx.open_camera(mac));
        }
    };
    view! {
        <li>
            <button type="button" class="notifications-row" class:unread=move || !read.get() class:still=move || !known.get() on:click=open>
                <span class="notifications-icon" class:trouble=trouble(note.kind) title=name>
                    {icon(glyph)}
                </span>
                <span class="notifications-text">
                    <b>{note.title}</b>
                    {(!note.body.is_empty()).then(|| view! { <span>{note.body}</span> })}
                </span>
                <span class="notifications-from">
                    <span>{source}</span>
                    <time>{dnd::short_time(note.ts)}</time>
                </span>
                <i class="notifications-dot">{move || (!read.get()).then(|| view! { <span>"Unread"</span> })}</i>
            </button>
        </li>
    }
}

/// Arrow keys, Home and End move through the rows, across days.
fn walk(event: KeyboardEvent) {
    let here = event.target().and_then(|t| t.dyn_into::<Element>().ok());
    let Some(here) = here.and_then(|e| e.closest(".notifications-row").ok().flatten()) else { return };
    let Some(list) = dom::find(".notifications-list") else { return };
    let rows = list.get_elements_by_class_name("notifications-row");
    let count = rows.length();
    let at = (0..count).find(|at| rows.item(*at).as_ref() == Some(&here)).unwrap_or(0);
    let to = match event.key().as_str() {
        "ArrowDown" => (at + 1).min(count - 1),
        "ArrowUp" => at.saturating_sub(1),
        "Home" => 0,
        "End" => count - 1,
        _ => return,
    };
    event.prevent_default();
    if let Some(row) = rows.item(to).and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok()) {
        let _ = row.focus();
    }
}

#[component]
fn Waiting() -> impl IntoView {
    view! {
        <div class="notifications-wait" aria-busy="true" aria-label="Loading">
            {(0..6).map(|_| view! { <Skeleton /> }).collect_view()}
        </div>
    }
}
