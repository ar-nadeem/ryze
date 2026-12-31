//! One file, large, over the grid.

use std::sync::Arc;

use leptos::{ev, html, prelude::*, task::spawn_local};
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, KeyboardEvent, MouseEvent};

use super::{
    Bin, Shelf,
    model::{File, Files},
    trim::{Trim, TrimBar},
    words,
};
use crate::{
    api::*,
    ctx::{Action, Ctx},
    dom::{self, Timer},
    player::{Player, Remote, Source, State},
    ui::*,
};

/// After this long a file is probably being converted first.
const PATIENCE: u64 = 3000;

const SHORTCUTS: [(&str, &str); 14] = [
    ("Space, K", "Play or pause"),
    ("← →", "5 seconds back or on"),
    ("J L", "10 seconds back or on"),
    (", .", "One picture back or on, while paused"),
    ("0 to 9", "Jump to 0% to 90%"),
    ("Home, End", "Start or end"),
    ("↑ ↓ M", "Volume, sound on or off"),
    ("F", "Full screen"),
    ("P", "Picture in picture"),
    ("T", "Trim"),
    ("I O", "Start or end the clip here"),
    ("Page Up, Page Down", "Previous or next file"),
    ("Delete", "Delete"),
    ("Esc", "Close"),
];

/// What the viewer has to show.
#[derive(Clone, PartialEq)]
enum Show {
    /// The list isn't there yet.
    Waiting,
    Gone,
    Video(String),
    Still(String),
}

#[component]
pub fn Viewer(open: RwSignal<Option<String>>, shown: Memo<Files>, bin: Bin) -> impl IntoView {
    let ctx = Ctx::get();
    let shelf = Shelf::get();
    let id = Memo::new(move |_| open.get());
    let file = Memo::new(move |last: Option<&Option<Arc<File>>>| {
        let id = id.get()?;
        let found = shelf.files.with(|files| files.as_ref()?.iter().find(|f| f.item.id == id).cloned());
        // The name of a file that disappears stays on the page.
        found.or_else(|| last.cloned().flatten().filter(|f| f.item.id == id))
    });
    let show = Memo::new(move |_| {
        let Some(id) = id.get() else { return Show::Waiting };
        shelf.files.with(|files| match files {
            None if shelf.problem.read().is_some() => Show::Gone,
            None => Show::Waiting,
            Some(files) => match files.iter().find(|f| f.item.id == id) {
                Some(file) if file.is_video() => Show::Video(id),
                Some(_) => Show::Still(id),
                None => Show::Gone,
            },
        })
    });
    let there = move || matches!(&*show.read(), Show::Video(_) | Show::Still(_));

    // Next and previous go through what the grid shows.
    let place = Memo::new(move |_| {
        let id = id.get()?;
        shown.with(|files| files.iter().position(|f| f.item.id == id).map(|at| (at, files.len())))
    });
    let step = move |on: bool| {
        let Some((at, _)) = place.get_untracked() else { return };
        let next = if on { Some(at + 1) } else { at.checked_sub(1) };
        let next = next.and_then(|n| shown.with_untracked(|files| files.get(n).map(|f| f.item.id.clone())));
        if next.is_some() {
            ctx.go("library", next);
        }
    };
    let close = move || ctx.go("library", None);

    let stage = NodeRef::<html::Div>::new();
    // The player hears its keys only while nothing else has the focus.
    stage.on_load(|_| {
        if let Some(active) = document().active_element().and_then(|a| a.dyn_into::<HtmlElement>().ok()) {
            let _ = active.blur();
        }
    });
    let remote = Remote::new();
    let trim = Trim::new(remote, stage);
    let source = Signal::derive(move || match &*show.read() {
        Show::Video(id) => Some(Source::File { url: file_url(id) }),
        _ => None,
    });
    Effect::new(move |_| {
        if let Some(id) = id.get() {
            shelf.cursor.set(Some(id));
        }
        trim.stop();
    });

    // Loading that takes long gets a word of explanation.
    let slow = RwSignal::new(false);
    let patience = StoredValue::new_local(None::<Timer>);
    let first_load = Memo::new(move |_| {
        *remote.state.read() == State::Loading && remote.duration.get() == 0.0 && source.read().is_some()
    });
    Effect::new(move |_| {
        id.track();
        slow.set(false);
        let timer = first_load.get().then(|| {
            Timer::start(PATIENCE, move || {
                slow.try_set(true);
            })
        });
        patience.set_value(timer.flatten());
    });
    let failed = Memo::new(move |_| matches!(&*remote.state.read(), State::Failed(_)) && source.read().is_some());
    Effect::new(move |_| {
        // The file may have been moved or deleted; the list knows.
        if failed.get() {
            shelf.load();
        }
    });

    on_cleanup(|| {
        if document().fullscreen_element().is_some() {
            document().exit_fullscreen();
        }
    });
    let fullscreen = move || {
        if let Some(stage) = stage.get_untracked() {
            ctx.toggle_fullscreen(&stage);
        }
    };

    let export = move |(from, to): (f64, f64)| {
        let Some(id) = id.get_untracked() else { return };
        if shelf.exporting.get_untracked() {
            return;
        }
        shelf.exporting.set(true);
        spawn_local(async move {
            let made = ctx.attempt(ExportClip { id: id.clone(), from, to }, "Couldn’t save the clip").await;
            shelf.exporting.set(false);
            let Some(path) = made else { return };
            shelf.load();
            let name = path.rsplit(['\\', '/']).next().unwrap_or_default().to_string();
            let target = format!("name:{name}");
            let show = Action::new("Show clip", move || ctx.go("library", Some(target.clone())));
            ctx.toast(ToastKind::Ok, "Clip saved", name, Some(show));
            if open.try_get_untracked().flatten() == Some(id) {
                trim.stop();
            }
        });
    };
    let reveal = move || {
        if let Some(id) = id.get_untracked() {
            ctx.send(LibraryReveal { id }, "Couldn’t show that file");
        }
    };
    let remove = move || bin.ask(id.get_untracked().into_iter().collect());
    let help = RwSignal::new(false);

    // The player has keys of its own: space, K, M, F and the arrows.
    let on_key = move |event: KeyboardEvent| {
        if event.default_prevented() || dom::dialog_open() || event.ctrl_key() || event.alt_key() || event.meta_key() {
            return;
        }
        let key = event.key();
        let target = event.target().and_then(|t| t.dyn_into::<Element>().ok());
        if key != "Escape" && target.is_some_and(|t| t.matches("input, select, [role=slider]").unwrap_or(false)) {
            return;
        }
        let video = matches!(&*show.read_untracked(), Show::Video(_));
        let (time, length) = (remote.time.get_untracked(), remote.duration.get_untracked());
        match key.as_str() {
            "Escape" if document().fullscreen_element().is_some() => document().exit_fullscreen(),
            "Escape" if trim.on() => trim.stop(),
            "Escape" | "Backspace" => close(),
            "PageDown" => step(true),
            "PageUp" => step(false),
            "ArrowRight" if !video => step(true),
            "ArrowLeft" if !video => step(false),
            "f" if !video => fullscreen(),
            "Delete" if there() => remove(),
            "?" => help.set(true),
            _ if !video || length <= 0.0 => return,
            "l" => remote.seek((time + 10.0).min(length)),
            "j" => remote.seek((time - 10.0).max(0.0)),
            "." | "," if *remote.state.read_untracked() == State::Playing => remote.pause(),
            "." => remote.seek((time + 0.05).min(length)),
            "," => remote.seek((time - 0.05).max(0.0)),
            "Home" => remote.seek(0.0),
            "End" => remote.seek((length - 0.05).max(0.0)),
            "p" => remote.to_small(),
            "t" => trim.start(),
            "i" => trim.mark(true),
            "o" => trim.mark(false),
            digit if digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit() => {
                remote.seek(f64::from(digit.as_bytes()[0] - b'0') / 10.0 * length);
            }
            _ => return,
        }
        event.prevent_default();
    };
    let listener = window_event_listener(ev::keydown, on_key);
    on_cleanup(move || listener.remove());
    // The player only hears its keys while nothing else has the focus, so
    // clicking a button or dragging a slider must not keep it.
    let no_focus = |event: MouseEvent| {
        let target = event.target().and_then(|t| t.dyn_into::<Element>().ok());
        if target.is_some_and(|t| t.closest("button").is_ok_and(|b| b.is_some())) {
            event.prevent_default();
        }
    };
    let let_go = move |_| {
        request_animation_frame(|| {
            let active = document().active_element().and_then(|a| a.dyn_into::<HtmlElement>().ok());
            if let Some(active) = active.filter(|a| a.matches("input[type=range]").unwrap_or(false)) {
                let _ = active.blur();
            }
        });
    };

    let title = move || file.with(|f| f.as_ref().map_or_else(|| "Library".to_string(), |f| f.camera().to_string()));
    let about = move || {
        file.with(|f| {
            let Some(f) = f else { return String::new() };
            let size = f.item.width.zip(f.item.height).map(|(w, h)| format!(" · {w} × {h}")).unwrap_or_default();
            let when = format!("{}, {}", text::day(f.starts()), words::hour(f.starts()));
            format!("{when} · {}{size} · {}", f.category.one(), text::bytes(f.item.bytes))
        })
    };
    let camera = Memo::new(move |_| {
        let mac = file.with(|f| f.as_ref().map(|f| f.item.mac.clone()))?;
        ctx.camera(&mac).map(|c| c.mac)
    });

    let broken_still = RwSignal::new(None::<String>);
    let trouble = move || {
        let gone = *show.read() == Show::Gone;
        let still = matches!(&*show.read(), Show::Still(id) if broken_still.read().as_ref() == Some(id));
        if !gone && !still && !failed.get() {
            return None;
        }
        let (title, why) = match (gone, still) {
            (true, _) => ("This file is no longer there", "It was moved or deleted."),
            (_, true) => ("This picture can’t be shown", "The file may be damaged."),
            _ => (
                "This video can’t be played",
                "The file may be damaged or still being saved, or this computer can’t play this kind of video.",
            ),
        };
        let again = move |_| {
            broken_still.set(None);
            if source.read_untracked().is_some() {
                remote.retry();
            }
        };
        let ways_out = if gone {
            view! { <Button on:click=move |_| close()>"Back to the library"</Button> }.into_any()
        } else {
            view! {
                <Button icon="arrows-clockwise" on:click=again>"Try again"</Button>
                <Button icon="folder-open" on:click=move |_| reveal()>"Show in folder"</Button>
            }
            .into_any()
        };
        Some(view! {
            <div class="library-trouble" role="alert">
                {icon(if still { "image" } else { "video-camera-slash" })}
                <h2>{title}</h2>
                <p>{why}</p>
                <div class="row">{ways_out}</div>
            </div>
        })
    };
    let still = move || match show.get() {
        Show::Still(id) => {
            let name = file.with_untracked(|f| f.as_ref().map(|f| f.camera().to_string()).unwrap_or_default());
            let (loaded, broken) = (RwSignal::new(false), id.clone());
            Some(view! {
                <img
                    class="library-still"
                    class:there=loaded
                    alt=format!("Screenshot of {name}")
                    draggable="false"
                    src=move || broken_still.read().is_none().then(|| file_url(&id))
                    on:load=move |_| loaded.set(true)
                    on:error=move |_| {
                        broken_still.set(Some(broken.clone()));
                        shelf.load();
                    }
                    on:dblclick=move |_| fullscreen()
                />
            })
        }
        _ => None,
    };
    let at_first = move || place.get().is_none_or(|(at, _)| at == 0);
    let at_last = move || place.get().is_none_or(|(at, n)| at + 1 >= n);
    let trimming = Memo::new(move |_| trim.part.read().is_some());
    let trim_button = move || {
        view! {
            <button
                type="button"
                class="player-word"
                id="library-trim"
                title="Save a part as a clip (T)"
                disabled=move || !trim.possible() || trimming.get()
                on:click=move |_| trim.start()
            >
                {icon("scissors")}
                "Trim"
            </button>
        }
    };

    view! {
        <div class="library-viewer" on:mousedown=no_focus>
            <header class="head">
                <IconButton icon="arrow-left" label="Back to the library (Esc)" framed=true attr:id="library-back" on:click=move |_| close() />
                <div class="titles">
                    <h1>{title}</h1>
                    <p>{about}</p>
                </div>
                <span class="library-place">{move || place.get().map(|(at, n)| format!("{} of {n}", at + 1))}</span>
                <IconButton icon="keyboard" label="Shortcuts (?)" on:click=move |_| help.set(true) />
                {move || {
                    camera.get().map(|mac| view! {
                        <IconButton icon="video-camera" label="Watch this camera live" on:click=move |_| ctx.open_camera(&mac) />
                    })
                }}
                <IconButton icon="folder-open" label="Show in folder" disabled=Signal::derive(move || !there()) on:click=move |_| reveal() />
                <IconButton
                    icon="trash"
                    label="Delete"
                    attr:id="library-delete"
                    disabled=Signal::derive(move || bin.busy.get() || !there())
                    on:click=move |_| remove()
                />
            </header>
            <div class="library-stage" data-fullscreen node_ref=stage on:pointerup=let_go>
                <div class="library-media">
                    <div class="library-player" hidden=move || source.read().is_none() inert=failed>
                        <Player source=source remote=remote actions=trim_button />
                    </div>
                    {still}
                    {move || slow.get().then(|| view! {
                        <p class="library-slow" role="status">"Getting this video ready. A long recording can take a moment."</p>
                    })}
                    {trouble}
                    <button type="button" class="library-side" aria-label="Previous file" title="Previous (Page Up)" disabled=at_first on:click=move |_| step(false)>
                        {icon("caret-left")}
                    </button>
                    <button type="button" class="library-side next" aria-label="Next file" title="Next (Page Down)" disabled=at_last on:click=move |_| step(true)>
                        {icon("caret-right")}
                    </button>
                </div>
                <Show when=move || trimming.get()>
                    <TrimBar trim on_save=export />
                </Show>
            </div>
            <Dialog open=help dismiss=true>
                <h2>"Shortcuts"</h2>
                <dl class="library-keylist">
                    {SHORTCUTS.map(|(key, what)| view! { <dt>{key}</dt> <dd>{what}</dd> }).collect_view()}
                </dl>
                <div class="row">
                    <Button on:click=move |_| help.set(false)>"Close"</Button>
                </div>
            </Dialog>
        </div>
    }
}
