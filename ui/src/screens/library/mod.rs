//! Everything saved on this PC: recordings, replays, SD card footage, clips and
//! screenshots.
//!
//! Other screens can link here with `ctx.go("library", Some(…))`:
//! an item's id opens it, `name:<file name>` too, and `type:<recording, replay,
//! sd, clip, event or screenshot>` or `camera:<mac>` sets that filter.

mod grid;
mod model;
mod trim;
mod viewer;
mod words;

use std::{collections::HashSet, sync::Arc, time::Duration};

use leptos::{prelude::*, task::spawn_local};
use wasm_bindgen::JsCast;
use web_sys::{HtmlInputElement, HtmlSelectElement};

use super::Screen;
use crate::{
    api::*,
    ctx::Ctx,
    tauri::{invoke, listen},
    ui::*,
    views::ALL,
};
use grid::Grid;
use model::{Category, File, Files, Found, Query, Sort};
use viewer::Viewer;

pub const SCREEN: Screen = Screen::new("library", "Library", "film-strip", || view! { <Library /> }.into_any())
    .order(20)
    .setup(|_| provide_context(Shelf::new()));

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum When {
    #[default]
    Any,
    Today,
    Yesterday,
    Week,
    Month,
    Range,
}

impl When {
    const ALL: [(Self, &'static str, &'static str); 6] = [
        (Self::Any, "any", "Any time"),
        (Self::Today, "today", "Today"),
        (Self::Yesterday, "yesterday", "Yesterday"),
        (Self::Week, "week", "Last 7 days"),
        (Self::Month, "month", "Last 30 days"),
        (Self::Range, "range", "Choose dates…"),
    ];
}

/// The list and how it is looked at. Made once, so that coming back to the
/// library finds it as it was.
#[derive(Clone, Copy)]
pub struct Shelf {
    /// None until the first list arrives.
    files: RwSignal<Option<Files>>,
    problem: RwSignal<Option<String>>,
    /// Counts the requests, so that only the last reply is used.
    asked: StoredValue<u32>,
    category: RwSignal<Option<Category>>,
    camera: RwSignal<String>,
    room: RwSignal<String>,
    when: RwSignal<When>,
    from: RwSignal<String>,
    to: RwSignal<String>,
    words: RwSignal<String>,
    sort: RwSignal<Sort>,
    selected: RwSignal<HashSet<String>>,
    /// The file the keyboard is at.
    cursor: RwSignal<Option<String>>,
    scroll: StoredValue<f64>,
    /// A clip is being saved. That goes on when the viewer closes.
    exporting: RwSignal<bool>,
}

impl Shelf {
    fn new() -> Self {
        Self {
            files: RwSignal::new(None),
            problem: RwSignal::new(None),
            asked: StoredValue::new(0),
            category: RwSignal::new(None),
            camera: RwSignal::default(),
            room: RwSignal::default(),
            when: RwSignal::default(),
            from: RwSignal::default(),
            to: RwSignal::default(),
            words: RwSignal::default(),
            sort: RwSignal::default(),
            selected: RwSignal::default(),
            cursor: RwSignal::new(None),
            scroll: StoredValue::new(0.0),
            exporting: RwSignal::new(false),
        }
    }

    pub fn get() -> Self {
        expect_context()
    }

    /// Asks for the list. What is on the page stays until the reply is there.
    fn load(self) {
        self.asked.update_value(|n| *n += 1);
        let mine = self.asked.get_value();
        spawn_local(async move {
            let reply = invoke(ListLibrary { kind: LibraryFilter::All }).await;
            if self.asked.get_value() != mine {
                return;
            }
            match reply {
                Ok(items) => {
                    let files: Vec<_> = items
                        .into_iter()
                        .map(|item| {
                            let day = words::day_number(item.ts);
                            Arc::new(File::new(item, day))
                        })
                        .collect();
                    let ids: HashSet<&str> = files.iter().map(|f| f.item.id.as_str()).collect();
                    if self.selected.with_untracked(|s| s.iter().any(|id| !ids.contains(id.as_str()))) {
                        self.selected.update(|s| s.retain(|id| ids.contains(id.as_str())));
                    }
                    self.problem.set(None);
                    self.files.set(Some(Arc::new(files)));
                }
                Err(error) => self.problem.set(Some(error)),
            }
        });
    }

    fn query(self) -> Query {
        let days = match self.when.get() {
            When::Any => None,
            When::Today => Some((words::days_ago(0), i32::MAX)),
            When::Yesterday => Some((words::days_ago(1), words::days_ago(1))),
            When::Week => Some((words::days_ago(6), i32::MAX)),
            When::Month => Some((words::days_ago(29), i32::MAX)),
            When::Range => {
                let (from, to) = (words::field_day(&self.from.read()), words::field_day(&self.to.read()));
                let (from, to) = (from.unwrap_or(0), to.unwrap_or(i32::MAX));
                Some((from.min(to), from.max(to)))
            }
        };
        Query {
            category: self.category.get(),
            camera: self.camera.get(),
            room: self.room.get(),
            days,
            words: self.words.get(),
            sort: self.sort.get(),
        }
    }

    fn filtered(self) -> bool {
        self.category.read().is_some()
            || !self.camera.read().is_empty()
            || !self.room.read().is_empty()
            || self.when.get() != When::Any
            || !self.words.read().trim().is_empty()
    }

    fn clear_filters(self) {
        self.category.set(None);
        self.camera.set(String::new());
        self.room.set(String::new());
        self.when.set(When::Any);
        self.words.set(String::new());
    }

    /// Takes the files off the page before the new list arrives.
    fn drop_files(self, ids: &[String]) {
        self.files.update(|files| {
            if let Some(files) = files {
                *files = Arc::new(files.iter().filter(|f| !ids.contains(&f.item.id)).cloned().collect());
            }
        });
        self.selected.update(|s| s.retain(|id| !ids.contains(id)));
    }
}

/// What a delete is about.
#[derive(Clone, Copy)]
pub struct Bin {
    asking: RwSignal<bool>,
    ids: RwSignal<Vec<String>>,
    pub busy: RwSignal<bool>,
}

impl Bin {
    pub fn ask(self, ids: Vec<String>) {
        if !ids.is_empty() && !self.busy.get_untracked() {
            self.ids.set(ids);
            self.asking.set(true);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Content {
    Waiting,
    Broken,
    Nothing,
    Files,
}

fn typing(event: &web_sys::KeyboardEvent) -> bool {
    let Some(target) = event.target() else { return false };
    target.dyn_ref::<HtmlSelectElement>().is_some() || target.dyn_ref::<HtmlInputElement>().is_some()
}

#[component]
fn Library() -> impl IntoView {
    let ctx = Ctx::get();
    let shelf = Shelf::get();
    shelf.load();
    // While new files are measured this comes many times in a row.
    let mut later = leptos::prelude::debounce(Duration::from_millis(250), move |()| shelf.load());
    let later = StoredValue::new_local(move || later(()));
    listen::<LibraryChanged>(move |_| {
        later.try_update_value(|later| later());
    });

    let found = Memo::new_with_compare(
        move |_| {
            let query = shelf.query();
            shelf.files.with(|files| match files {
                Some(files) => ctx.settings.with(|s| model::find(files, &query, &s.rooms)),
                None => Found::default(),
            })
        },
        |_, _| true,
    );
    let shown = Memo::new_with_compare(move |_| found.with(|f| f.files.clone()), |_, _| true);

    // The viewer is part of the address, so Back from a camera returns to it.
    let open = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        let param = ctx.param();
        let filter = param.as_deref().and_then(|p| p.split_once(':'));
        match filter {
            Some(("type", key)) => {
                shelf.clear_filters();
                shelf.category.set(Category::from_key(key));
                ctx.go("library", None);
            }
            Some(("camera", mac)) => {
                shelf.clear_filters();
                shelf.camera.set(mac.to_string());
                ctx.go("library", None);
            }
            Some(("name", name)) => {
                // The list may still be on its way.
                let name = name.to_string();
                let id = shelf.files.with(|files| {
                    let file = files.as_ref()?.iter().find(|f| f.item.name == name)?;
                    Some(file.item.id.clone())
                });
                if id.is_some() {
                    ctx.go("library", id);
                }
            }
            _ => {
                if open.get_untracked() != param {
                    open.set(param);
                }
            }
        }
    });

    let bin = Bin { asking: RwSignal::new(false), ids: RwSignal::default(), busy: RwSignal::new(false) };
    let question = move || {
        let n = bin.ids.read().len();
        let ids: HashSet<String> = bin.ids.read().iter().cloned().collect();
        let bytes = shelf.files.with(|files| {
            files.iter().flat_map(|f| f.iter()).filter(|f| ids.contains(&f.item.id)).map(|f| f.item.bytes).sum()
        });
        let (what, them) =
            if n == 1 { ("This file goes".to_string(), "it") } else { (format!("{n} files go"), "them") };
        format!("{what} to the {} ({}). You can put {them} back from there.", crate::dom::trash(), text::bytes(bytes))
    };
    let delete = move |()| {
        let ids = bin.ids.get_untracked();
        // From the viewer, go on with the file next to it.
        let next = open.get_untracked().filter(|id| ids.contains(id)).map(|id| {
            let files = shown.get_untracked();
            let at = files.iter().position(|f| f.item.id == id);
            at.and_then(|at| files.get(at + 1).or_else(|| files.get(at.checked_sub(1)?))).map(|f| f.item.id.clone())
        });
        bin.busy.set(true);
        spawn_local(async move {
            let done = ctx.attempt(LibraryDelete { ids: ids.clone() }, "Couldn’t delete that").await;
            bin.busy.try_set(false);
            if done.is_some() {
                shelf.drop_files(&ids);
                if let Some(next) = next
                    && open.try_get_untracked().flatten().is_some_and(|id| ids.contains(&id))
                {
                    ctx.go("library", next);
                }
                let what = words::count(ids.len(), "file is", "files are");
                ctx.toast(ToastKind::Ok, "Deleted", format!("{what} in the {}.", crate::dom::trash()), None);
            }
            // Some may be gone even when it failed.
            shelf.load();
        });
    };

    let total = move || {
        let all = shelf.files.get();
        match all {
            None if shelf.problem.read().is_some() => String::new(),
            None => "Looking through your recordings folder…".to_string(),
            Some(all) if all.is_empty() => String::new(),
            Some(all) => {
                let bytes = shown.with(|files| files.iter().fold(0.0, |sum, f| sum + f.item.bytes));
                let shown = shown.read().len();
                if shown == all.len() {
                    format!("{}, {}", words::count(shown, "file", "files"), text::bytes(bytes))
                } else {
                    format!("{shown} of {}, {}", words::count(all.len(), "file", "files"), text::bytes(bytes))
                }
            }
        }
    };
    let viewing = Memo::new(move |_| open.read().is_some());

    let content = Memo::new(move |_| match shelf.files.with(|files| files.as_ref().map(|f| f.is_empty())) {
        None if shelf.problem.read().is_some() => Content::Broken,
        None => Content::Waiting,
        Some(true) => Content::Nothing,
        Some(false) => Content::Files,
    });
    let body = move || {
        match content.get() {
        Content::Waiting => view! { <Waiting /> }.into_any(),
        Content::Broken => view! {
            <Empty icon="warning" title="Couldn’t open the library" text=Signal::derive(move || shelf.problem.get().unwrap_or_default())>
                <Button
                    icon="arrows-clockwise"
                    on:click=move |_| {
                        shelf.problem.set(None);
                        shelf.load();
                    }
                >
                    "Try again"
                </Button>
            </Empty>
        }
        .into_any(),
        Content::Nothing => view! {
            <Empty
                icon="film-strip"
                title="Nothing saved yet"
                text="Recordings, replays and screenshots you save from a camera show up here."
            >
                <Button look=Look::Primary icon="squares-four" on:click=move |_| ctx.show_view(ALL)>"Go to your cameras"</Button>
            </Empty>
        }
        .into_any(),
        Content::Files => view! { <Grid shown viewing bin /> }.into_any(),
    }
    };
    let has_files = move || content.get() == Content::Files;

    view! {
        <section class="view library">
            <div class="library-page" inert=move || viewing.get()>
                <header class="head">
                    <div class="titles">
                        <h1>"Library"</h1>
                        <p aria-live="polite">{total}</p>
                    </div>
                    <Show when=has_files>
                        <Search />
                        <Select
                            label="Sort"
                            options=Sort::ALL.map(|(_, key, label)| (key.to_string(), label.to_string())).to_vec()
                            value=Signal::derive(move || {
                                Sort::ALL.iter().find(|s| s.0 == shelf.sort.get()).map_or("", |s| s.1).to_string()
                            })
                            on_pick=move |key: String| {
                                if let Some(sort) = Sort::ALL.iter().find(|s| s.1 == key) {
                                    shelf.sort.set(sort.0);
                                }
                            }
                        />
                    </Show>
                    <IconButton icon="folder-open" label="Open the recordings folder" framed=true on:click=move |_| ctx.open_folder(Folder::Videos) />
                </header>
                <Show when=has_files>
                    <Tools found shown bin />
                </Show>
                {move || {
                    shelf.problem.get().filter(|_| shelf.files.read().is_some()).map(|error| view! {
                        <Banner text=format!("The list may be out of date. {error}")>
                            <Button small=true on:click=move |_| shelf.load()>"Try again"</Button>
                        </Banner>
                    })
                }}
                {body}
            </div>
            <Show when=move || viewing.get()>
                <Viewer open shown bin />
            </Show>
            <Confirm open=bin.asking title="Delete?" text=Signal::derive(question) yes="Delete" on_yes=delete />
        </section>
    }
}

#[component]
fn Waiting() -> impl IntoView {
    let card = |_| {
        view! {
            <div>
                <Skeleton class="library-wait-pic" />
                <Skeleton class="library-wait-name" />
                <Skeleton class="library-wait-line" />
            </div>
        }
    };
    view! { <div class="library-wait" aria-busy="true">{(0..12).map(card).collect_view()}</div> }
}

#[component]
fn Search() -> impl IntoView {
    let shelf = Shelf::get();
    let field = NodeRef::<leptos::html::Input>::new();
    let clear = move || {
        shelf.words.set(String::new());
        if let Some(field) = field.get_untracked() {
            let _ = field.focus();
        }
    };
    view! {
        <div class="search library-search">
            {icon("magnifying-glass")}
            <input
                id="library-search"
                type="text"
                placeholder="Search"
                autocomplete="off"
                spellcheck="false"
                aria-label="Search by name"
                node_ref=field
                prop:value=shelf.words
                on:input:target=move |e| shelf.words.set(e.target().value())
                on:keydown=move |e| {
                    // Esc empties it first, and leaves it the second time.
                    if e.key() == "Escape" && !shelf.words.read_untracked().is_empty() {
                        e.stop_propagation();
                        clear();
                    }
                }
            />
            <Show when=move || !shelf.words.read().is_empty()>
                <button type="button" class="clear" aria-label="Clear the search" on:click=move |_| clear()>
                    {icon("x")}
                </button>
            </Show>
        </div>
    }
}

/// The filters. While files are selected, what can be done with those instead.
#[component]
fn Tools(found: Memo<Found>, shown: Memo<Files>, bin: Bin) -> impl IntoView {
    let ctx = Ctx::get();
    let shelf = Shelf::get();
    // All there is of each kind, whatever the filters say.
    let present = Memo::new(move |_| {
        let mut present = [false; 6];
        for file in shelf.files.get().iter().flat_map(|f| f.iter()) {
            present[file.category as usize] = true;
        }
        present
    });
    let chip = move |category: Option<Category>| {
        let count = move || found.with(|f| category.map_or(f.counts.iter().sum(), |c| f.counts[c as usize]));
        let hidden = move || category.is_some_and(|c| !present.read()[c as usize] && shelf.category.get() != category);
        view! {
            <button
                type="button"
                class="library-chip"
                data-type=category.map_or("all", Category::key)
                aria-pressed=move || flag(shelf.category.get() == category)
                hidden=hidden
                on:click=move |_| shelf.category.set(category)
            >
                {category.map_or("All", Category::many)}
                <em>{count}</em>
            </button>
        }
    };
    let cameras = Memo::new(move |_| {
        let mut all: Vec<(String, String)> = Vec::new();
        for file in shelf.files.get().iter().flat_map(|f| f.iter()) {
            if !all.iter().any(|(place, _)| *place == file.place) {
                all.push((file.place.clone(), file.camera().to_string()));
            }
        }
        let picked = shelf.camera.get();
        if !picked.is_empty() && !all.iter().any(|(place, _)| *place == picked) {
            let name = ctx.camera(&picked).map_or_else(|| "Unknown camera".to_string(), |c| c.name);
            all.push((picked, name));
        }
        all.sort_by_key(|(_, name)| name.to_lowercase());
        all.insert(0, (String::new(), "All cameras".into()));
        all
    });
    let rooms = Memo::new(move |_| {
        let mut all: Vec<String> =
            ctx.settings.with(|s| s.rooms.values().filter(|r| !r.trim().is_empty()).cloned().collect());
        all.sort();
        all.dedup();
        let any = (String::new(), "All rooms".to_string());
        std::iter::once(any).chain(all.into_iter().map(|r| (r.clone(), r))).collect::<Vec<_>>()
    });
    let date = move |label: &'static str, value: RwSignal<String>| {
        view! {
            <input type="date" class="field library-date" aria-label=label prop:value=value on:change:target=move |e| value.set(e.target().value()) />
        }
    };
    let picked = Memo::new(move |_| shelf.selected.read().len());
    let some = move || picked.get() > 0;
    let has_rooms = move || rooms.read().len() > 1;
    let picked_bytes = move || {
        let selected = shelf.selected.read();
        let all = shelf.files.get();
        all.iter().flat_map(|f| f.iter()).filter(|f| selected.contains(&f.item.id)).map(|f| f.item.bytes).sum::<f64>()
    };
    let ids = move || shelf.selected.with_untracked(|s| s.iter().cloned().collect::<Vec<_>>());
    view! {
        <div class="library-tools">
            <div class="library-filters" inert=some>
                <div class="library-chips" role="group" aria-label="Type">
                    {chip(None)}
                    {Category::ALL.map(|c| chip(Some(c))).collect_view()}
                </div>
                <div class="library-picks">
                    <Select label="Camera" options=cameras value=shelf.camera on_pick=move |v| shelf.camera.set(v) />
                    <Show when=has_rooms>
                        <Select label="Room" options=rooms value=shelf.room on_pick=move |v| shelf.room.set(v) />
                    </Show>
                    <Select
                        label="Date"
                        options=When::ALL.map(|(_, key, label)| (key.to_string(), label.to_string())).to_vec()
                        value=Signal::derive(move || When::ALL.iter().find(|w| w.0 == shelf.when.get()).map_or("", |w| w.1).to_string())
                        on_pick=move |key: String| {
                            if let Some(when) = When::ALL.iter().find(|w| w.1 == key) {
                                shelf.when.set(when.0);
                            }
                        }
                    />
                    <Show when=move || shelf.when.get() == When::Range>
                        {date("From", shelf.from)}
                        <span class="library-to">"to"</span>
                        {date("To", shelf.to)}
                    </Show>
                    <Show when=move || shelf.filtered()>
                        <Button look=Look::Ghost small=true icon="x" on:click=move |_| shelf.clear_filters()>"Clear"</Button>
                    </Show>
                </div>
            </div>
            <Show when=some>
                <div class="library-bar" role="toolbar" aria-label="Selected files">
                    <IconButton icon="x" label="Clear the selection" on:click=move |_| shelf.selected.update(HashSet::clear) />
                    <b aria-live="polite">{move || format!("{} selected", picked.get())}</b>
                    <span>{move || text::bytes(picked_bytes())}</span>
                    <Button
                        look=Look::Ghost
                        small=true
                        icon="check-square"
                        disabled=Signal::derive(move || picked.get() >= shown.read().len())
                        on:click=move |_| select_all(shelf, shown)
                    >
                        "Select all"
                    </Button>
                    <Button
                        look=Look::Ghost
                        small=true
                        icon="folder-open"
                        disabled=Signal::derive(move || picked.get() != 1)
                        on:click=move |_| {
                            if let Some(id) = ids().pop() {
                                ctx.send(LibraryReveal { id }, "Couldn’t show that file");
                            }
                        }
                    >
                        "Show in folder"
                    </Button>
                    <Button look=Look::Danger small=true icon="trash" busy=bin.busy on:click=move |_| bin.ask(ids())>
                        "Delete"
                    </Button>
                </div>
            </Show>
        </div>
    }
}

fn select_all(shelf: Shelf, shown: Memo<Files>) {
    shelf.selected.set(shown.with_untracked(|files| files.iter().map(|f| f.item.id.clone()).collect()));
}
