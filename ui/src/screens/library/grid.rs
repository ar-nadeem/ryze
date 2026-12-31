//! The files as pictures, by day. Only the rows in view are on the page, so
//! thousands of files scroll like twenty.

use std::sync::Arc;

use leptos::{ev, html, prelude::*};
use web_sys::{KeyboardEvent, MouseEvent};

use super::{
    Bin, Shelf,
    model::{File, Files, Layout, Placed, Row, Step},
    select_all, typing, words,
};
use crate::{ctx::Ctx, dom, ui::*};

/// Rows beyond the edges that are kept ready.
const SPARE: f64 = 500.0;

#[component]
pub fn Grid(
    shown: Memo<Files>,
    /// The viewer is over the grid.
    #[prop(into)]
    viewing: Signal<bool>,
    bin: Bin,
) -> impl IntoView {
    let ctx = Ctx::get();
    let shelf = Shelf::get();
    let scroller = NodeRef::<html::Div>::new();
    let sheet = NodeRef::<html::Div>::new();
    let (width, height, top) = (RwSignal::new(0.0), RwSignal::new(0.0), RwSignal::new(shelf.scroll.get_value()));
    // The keyboard is in use, so its place is shown.
    let keys = RwSignal::new(false);
    dom::on_resize(sheet, move |e| {
        let now = f64::from(e.client_width());
        if width.get_untracked() != now {
            width.set(now);
        }
    });
    dom::on_resize(scroller, move |e| {
        let now = f64::from(e.client_height());
        if height.get_untracked() != now {
            height.set(now);
        }
    });

    let layout = Memo::new_with_compare(
        move |_| Arc::new(shown.with(|files| Layout::new(files, shelf.sort.get().by_day(), width.get()))),
        |_, _| true,
    );
    let range = Memo::new(move |_| {
        let top = top.get();
        layout.with(|l| l.between(top - SPARE, top + height.get() + SPARE))
    });
    let rows = move || {
        let range = range.get();
        layout.with(|l| l.rows.get(range).map(<[Placed]>::to_vec).unwrap_or_default())
    };
    let day = Memo::new(move |_| layout.with(|l| l.day_at(top.get())));

    let scroll_to = move |to: f64| {
        if let Some(scroller) = scroller.get_untracked() {
            scroller.set_scroll_top(to as i32);
            top.set(f64::from(scroller.scroll_top()));
        }
    };
    // Back to where it was, once there is something to scroll.
    let restored = StoredValue::new(false);
    Effect::new(move |_| {
        if height.get() > 0.0 && layout.with(|l| l.height > 0.0) && !restored.get_value() {
            restored.set_value(true);
            let to = shelf.scroll.get_value();
            request_animation_frame(move || scroll_to(to));
        }
    });
    // A different selection of files starts at the top.
    Effect::new(move |last: Option<_>| {
        let query = shelf.query();
        if last.is_some_and(|last| last != query) {
            shelf.cursor.set(None);
            scroll_to(0.0);
        }
        query
    });

    let index_of = move |id: &str| shown.with_untracked(|files| files.iter().position(|f| f.item.id == id));
    let reveal = move |index: usize| {
        let place = layout.with_untracked(|l| l.place_of(index).map(|p| (p.top, p.height)));
        if let Some((row, tall)) = place {
            let (top, height) = (top.get_untracked(), height.get_untracked());
            // Room for the heading of the day above.
            if row - 48.0 < top {
                scroll_to((row - 48.0).max(0.0));
            } else if row + tall > top + height {
                scroll_to(row + tall - height + 8.0);
            }
        }
    };

    // Where a range of files starts when Shift is held.
    let anchor = StoredValue::new(None::<String>);
    let toggle = move |id: &str| {
        shelf.selected.update(|s| {
            if !s.remove(id) {
                s.insert(id.to_string());
            }
        });
        anchor.set_value(Some(id.to_string()));
    };
    let select_to = move |id: &str| {
        let from = anchor.get_value().and_then(|a| index_of(&a));
        let (Some(to), Some(from)) = (index_of(id), from) else { return toggle(id) };
        shown.with_untracked(|files| {
            shelf.selected.update(|s| s.extend(files[from.min(to)..=from.max(to)].iter().map(|f| f.item.id.clone())));
        });
    };
    let pick = Callback::new(move |(id, event): (String, Pick)| {
        shelf.cursor.set(Some(id.clone()));
        let selecting = shelf.selected.with_untracked(|s| !s.is_empty());
        match event {
            Pick::Range => select_to(&id),
            Pick::Toggle => toggle(&id),
            Pick::Open if selecting => toggle(&id),
            Pick::Open => ctx.go("library", Some(id)),
        }
    });

    let on_key = move |event: KeyboardEvent| {
        if viewing.get_untracked() || dom::dialog_open() || event.alt_key() || event.meta_key() || typing(&event) {
            return;
        }
        let key = event.key();
        if event.ctrl_key() {
            if key.eq_ignore_ascii_case("a") {
                event.prevent_default();
                select_all(shelf, shown);
            }
            return;
        }
        match key.as_str() {
            "/" => {
                event.prevent_default();
                if let Some(search) = dom::by_id("library-search") {
                    let _ = search.focus();
                }
                return;
            }
            "Escape" => return shelf.selected.update(|s| s.clear()),
            "Delete" => {
                let mut ids: Vec<_> = shelf.selected.with_untracked(|s| s.iter().cloned().collect());
                if ids.is_empty() && keys.get_untracked() {
                    ids.extend(shelf.cursor.get_untracked());
                }
                return bin.ask(ids);
            }
            _ => {}
        }
        // The arrows work from anywhere. Enter and space belong to a focused button.
        let on_button = document().active_element().is_some_and(|a| a.tag_name() == "BUTTON");
        if on_button && matches!(key.as_str(), "Enter" | " ") {
            return;
        }
        let here = shelf.cursor.get_untracked().and_then(|id| index_of(&id));
        let page = (height.get_untracked() - 80.0).max(100.0);
        let step = match key.as_str() {
            "ArrowLeft" => Step::Left,
            "ArrowRight" => Step::Right,
            "ArrowUp" => Step::Up,
            "ArrowDown" => Step::Down,
            "Home" => Step::First,
            "End" => Step::Last,
            "PageUp" => Step::PageUp(page),
            "PageDown" => Step::PageDown(page),
            "Enter" | " " => {
                event.prevent_default();
                if let Some(id) = shelf.cursor.get_untracked().filter(|_| here.is_some()) {
                    keys.set(true);
                    if key == "Enter" { ctx.go("library", Some(id)) } else { toggle(&id) }
                }
                return;
            }
            _ => return,
        };
        event.prevent_default();
        keys.set(true);
        let count = shown.with_untracked(|f| f.len());
        if count == 0 {
            return;
        }
        let to = match here {
            Some(here) => layout.with_untracked(|l| l.step(here, step, count)),
            None => 0,
        };
        let id = shown.with_untracked(|files| files[to].item.id.clone());
        if event.shift_key() {
            if anchor.get_value().is_none() {
                anchor.set_value(shelf.cursor.get_untracked());
            }
            select_to(&id);
        }
        shelf.cursor.set(Some(id));
        reveal(to);
        if let Some(scroller) = scroller.get_untracked() {
            dom::focus_quietly(&scroller, false);
        }
    };
    let listener = window_event_listener(ev::keydown, on_key);
    on_cleanup(move || listener.remove());

    // Closing the viewer: show the file that was open last.
    Effect::new(move |was: Option<bool>| {
        let now = viewing.get();
        if was == Some(true) && !now {
            if let Some(index) = shelf.cursor.get_untracked().and_then(|id| index_of(&id)) {
                reveal(index);
            }
            if let Some(scroller) = scroller.get_untracked() {
                request_animation_frame(move || dom::focus_quietly(&scroller, false));
            }
        }
        now
    });

    let nothing = move || {
        shown.read().is_empty().then(|| {
            view! {
                <Empty icon="magnifying-glass" title="No files match" text="Try other words or fewer filters.">
                    <Button on:click=move |_| shelf.clear_filters()>"Clear filters"</Button>
                </Empty>
            }
        })
    };
    view! {
        <div class="library-frame">
            <div
                class="library-scroll"
                class:library-keys=keys
                node_ref=scroller
                tabindex="0"
                role="listbox"
                aria-label="Files"
                aria-multiselectable="true"
                aria-activedescendant=move || shelf.cursor.get().map(|id| format!("library-{id}"))
                on:scroll=move |_| {
                    if let Some(scroller) = scroller.get_untracked() {
                        let now = f64::from(scroller.scroll_top());
                        shelf.scroll.set_value(now);
                        top.set(now);
                    }
                }
                on:pointerdown=move |_| keys.set(false)
                on:focus:target=move |e| {
                    if e.target().matches(":focus-visible").unwrap_or(false) {
                        keys.set(true);
                        if shelf.cursor.read_untracked().is_none() {
                            shelf.cursor.set(shown.with_untracked(|f| f.first().map(|f| f.item.id.clone())));
                        }
                    }
                }
            >
                {nothing}
                <div class="library-sheet" node_ref=sheet style:height=move || format!("{}px", layout.with(|l| l.height)) style=("--library-columns", move || layout.with(|l| l.columns.to_string()))>
                    <For each=rows key=|row| row.key let:row>
                        <OneRow row shown pick />
                    </For>
                </div>
            </div>
            <Show when=move || day.get().is_some()>
                <div class="library-day" aria-hidden="true">{move || day.get().map(text::day)}</div>
            </Show>
        </div>
    }
}

#[derive(Clone, Copy)]
enum Pick {
    Open,
    Toggle,
    Range,
}

#[component]
fn OneRow(row: Placed, shown: Memo<Files>, pick: Callback<(String, Pick)>) -> impl IntoView {
    let shelf = Shelf::get();
    let top = format!("0 {}px", row.top);
    match row.row {
        Row::Day { files, ts } => {
            let ids = StoredValue::new(shown.with_untracked(|all| {
                all.get(files.clone()).into_iter().flatten().map(|f| f.item.id.clone()).collect::<Vec<_>>()
            }));
            let all =
                Memo::new(move |_| shelf.selected.with(|s| ids.with_value(|ids| ids.iter().all(|id| s.contains(id)))));
            let toggle = move |_| {
                let on = !all.get_untracked();
                shelf.selected.update(|s| {
                    ids.with_value(|ids| {
                        for id in ids {
                            if on {
                                s.insert(id.clone())
                            } else {
                                s.remove(id)
                            };
                        }
                    });
                });
            };
            view! {
                <div class="library-head" role="presentation" style:translate=top>
                    <h2>{text::day(ts)}</h2>
                    <span>{files.len()}</span>
                    <button type="button" class="btn ghost small" tabindex="-1" on:click=toggle>
                        {move || if all.get() { "Deselect" } else { "Select" }}
                    </button>
                </div>
            }
            .into_any()
        }
        Row::Cards { files, .. } => view! {
            <div class="library-row" role="presentation" style:translate=top>
                {files.into_iter().map(|file| view! { <Card file pick /> }).collect_view()}
            </div>
        }
        .into_any(),
    }
}

#[component]
fn Card(file: Arc<File>, pick: Callback<(String, Pick)>) -> impl IntoView {
    let shelf = Shelf::get();
    let id = StoredValue::new(file.item.id.clone());
    let selected = Memo::new(move |_| shelf.selected.with(|s| id.with_value(|id| s.contains(id))));
    let here = Memo::new(move |_| shelf.cursor.with(|c| id.with_value(|id| c.as_ref() == Some(id))));
    // A day is in the heading already.
    let when = if shelf.sort.get_untracked().by_day() { words::hour(file.item.ts) } else { words::short(file.item.ts) };
    let length = file.item.seconds.map(|s| text::length(s * 1000.0));
    let said = format!(
        "{}, {}, {} {}{}",
        file.category.one(),
        file.camera(),
        text::day(file.item.ts),
        words::hour(file.item.ts),
        length.as_ref().map(|l| format!(", {l}")).unwrap_or_default()
    );
    let picture = RwSignal::new(Picture::Coming);
    let tick = move |event: MouseEvent| {
        event.stop_propagation();
        pick.run((id.get_value(), if event.shift_key() { Pick::Range } else { Pick::Toggle }));
    };
    view! {
        <div
            class="library-card"
            class:library-at=here
            role="option"
            id=format!("library-{}", file.item.id)
            data-type=file.category.key()
            aria-selected=move || flag(selected.get())
            aria-label=said
            title=file.item.name.clone()
            on:click=move |event: MouseEvent| {
                let how = match () {
                    _ if event.shift_key() => Pick::Range,
                    _ if event.ctrl_key() => Pick::Toggle,
                    _ => Pick::Open,
                };
                pick.run((id.get_value(), how));
            }
        >
            <div class="library-pic" data-p=move || picture.get().code()>
                {icon(file.category.icon())}
                <img
                    alt=""
                    decoding="async"
                    draggable="false"
                    src=crate::api::thumb_url(&file.item.id)
                    on:load=move |_| picture.set(Picture::There)
                    on:error=move |_| picture.set(Picture::Missing)
                />
                <div class="sheen"></div>
                {length.map(|length| view! { <span class="library-length">{length}</span> })}
                <button type="button" class="library-tick" tabindex="-1" aria-hidden="true" on:click=tick>
                    {icon("check")}
                </button>
            </div>
            <b>{file.camera().to_string()}</b>
            <p>
                {icon(file.category.icon())}
                <span>{when}</span>
                <span>{text::bytes(file.item.bytes)}</span>
            </p>
        </div>
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Picture {
    Coming,
    There,
    Missing,
}

impl Picture {
    fn code(self) -> &'static str {
        match self {
            Self::Coming => "coming",
            Self::There => "there",
            Self::Missing => "missing",
        }
    }
}
