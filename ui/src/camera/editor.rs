//! The dialog that makes and changes saved views. It shows the screen as tiles.
//! Cameras are dragged to where they should be, or clicked and then put there.

use leptos::{ev, html, prelude::*};
use wasm_bindgen::JsCast;
use web_sys::{Element, PointerEvent};

use super::grid::usual_columns;
use crate::{
    api::ToastKind,
    ctx::{Action, Ctx},
    live::{Surface, hosting},
    ui::{Dialog, Segment, Segments, Stepper, Switch, flag, icon},
    views::{ALL, Mode, View, stepped},
};

/// How often the pictures of the cameras are renewed.
const BEAT: std::time::Duration = std::time::Duration::from_secs(1);
/// Movement, in pixels, that makes a press a drag.
const DRAG_FROM: f64 = 6.0;

/// Where a dragged camera would land.
#[derive(Clone, Copy, PartialEq)]
enum Target {
    /// A place in the view: a tile, or behind the tiles.
    Place(usize),
    /// The end of the line.
    Line,
    /// Out of the view.
    Out,
}

/// A pressed camera, which may become a drag.
#[derive(Clone, PartialEq)]
struct Drag {
    mac: String,
    from: (f64, f64),
    at: (f64, f64),
    moving: bool,
    over: Option<Target>,
}

/// Lives in `Ctx`, so that any place can open it.
#[derive(Clone, Copy)]
pub struct Editor {
    open: RwSignal<bool>,
    draft: RwSignal<View>,
    existing: RwSignal<bool>,
    /// The place that was clicked. The next click says what goes there.
    held: RwSignal<Option<usize>>,
    drag: RwSignal<Option<Drag>>,
    /// The click that ends a drag means nothing.
    dragged: StoredValue<bool>,
    /// Counts while the dialog is open. Each time, the pictures are renewed.
    beat: RwSignal<u32>,
}

impl Editor {
    pub fn new() -> Self {
        Self {
            open: RwSignal::new(false),
            draft: RwSignal::new(View::new()),
            existing: RwSignal::new(false),
            held: RwSignal::new(None),
            drag: RwSignal::new(None),
            dragged: StoredValue::new(false),
            beat: RwSignal::new(0),
        }
    }

    /// Edits this view, or a new one.
    pub fn edit(self, ctx: Ctx, view: Option<View>) {
        self.existing.set(view.is_some());
        let mut draft = view.unwrap_or_else(View::new);
        // Cameras that left the account would otherwise count without being seen.
        ctx.cameras.with_untracked(|all| {
            for mac in draft.cameras.clone().unwrap_or_default() {
                if !all.iter().any(|c| c.mac == mac) {
                    draft.take_out(&mac);
                }
            }
        });
        self.draft.set(draft);
        self.held.set(None);
        self.drag.set(None);
        self.open.set(true);
    }

    fn chosen(self) -> usize {
        self.draft.read().cameras.as_ref().map_or(0, Vec::len)
    }

    /// Cameras on screen at once, and those that wait behind them.
    fn sizes(self) -> (usize, usize) {
        let chosen = self.chosen();
        let tiles = self.draft.read().mode.size().unwrap_or(chosen.max(1));
        (tiles, chosen.saturating_sub(tiles))
    }

    /// Some cameras take turns, so tiles can be kept out of that.
    fn takes_turns(self) -> bool {
        let chosen = self.chosen();
        self.draft.with(|d| d.cycle && d.pages(chosen) > 1)
    }

    fn mac_at(self, at: usize) -> Option<String> {
        self.draft.read().cameras.as_ref()?.get(at).cloned()
    }

    fn put(self, mac: &str, at: usize) {
        self.draft.update(|d| d.put(mac, at));
        self.held.set(None);
    }

    fn take_out(self, mac: &str) {
        self.draft.update(|d| d.take_out(mac));
        self.held.set(None);
    }

    /// A click on a place in the view: the first picks it, the second swaps.
    fn choose(self, at: usize) {
        if self.dragged.get_value() {
            return;
        }
        let Some(held) = self.held.get_untracked() else {
            return self.held.set(Some(at));
        };
        let macs = self.draft.with_untracked(|d| d.cameras.clone().unwrap_or_default());
        match (macs.get(held), macs.get(at)) {
            _ if held == at => self.held.set(None),
            (Some(mac), _) => self.put(mac, at),
            (None, Some(mac)) => self.put(mac, held),
            (None, None) => self.held.set(Some(at)),
        }
    }

    /// A click on a camera that is not in the view.
    fn add(self, mac: &str) {
        if !self.dragged.get_value() {
            self.put(mac, self.held.get_untracked().unwrap_or(usize::MAX));
        }
    }

    fn press(self, event: &PointerEvent, mac: Option<String>) {
        self.dragged.set_value(false);
        let on_button = event
            .target()
            .and_then(|t| t.dyn_into::<Element>().ok())
            .is_some_and(|e| e.closest(".editor-pin, .editor-x").ok().flatten().is_some());
        if let Some(mac) = mac.filter(|_| event.button() == 0 && event.is_primary() && !on_button) {
            let at = (f64::from(event.client_x()), f64::from(event.client_y()));
            self.drag.set(Some(Drag { mac, from: at, at, moving: false, over: None }));
        }
    }

    fn moved(self, event: &PointerEvent) {
        let Some(mut drag) = self.drag.get_untracked() else { return };
        drag.at = (f64::from(event.client_x()), f64::from(event.client_y()));
        if !drag.moving {
            if (drag.at.0 - drag.from.0).hypot(drag.at.1 - drag.from.1) < DRAG_FROM {
                return;
            }
            drag.moving = true;
            self.dragged.set_value(true);
            self.held.set(None);
            if let Some(element) = event.current_target() {
                let _ = element.unchecked_into::<Element>().set_pointer_capture(event.pointer_id());
            }
        }
        drag.over = target_at(drag.at);
        self.drag.set(Some(drag));
    }

    fn let_go(self) {
        // After the click that may follow at once.
        set_timeout(move || self.dragged.set_value(false), std::time::Duration::ZERO);
        let Some(drag) = self.drag.get_untracked() else { return };
        self.drag.set(None);
        if !drag.moving {
            return;
        }
        match drag.over {
            Some(Target::Place(at)) => self.put(&drag.mac, at),
            Some(Target::Line) => self.draft.update(|d| {
                d.take_out(&drag.mac);
                d.put(&drag.mac, usize::MAX);
            }),
            Some(Target::Out) => self.take_out(&drag.mac),
            None => {}
        }
    }

    fn is_over(self, target: Target) -> bool {
        self.drag.with(|d| d.as_ref().is_some_and(|d| d.over == Some(target)))
    }

    fn dragging(self, mac: &str) -> bool {
        self.drag.with(|d| d.as_ref().is_some_and(|d| d.moving && d.mac == mac))
    }

    fn save(self, ctx: Ctx) {
        let mut draft = self.draft.get_untracked();
        let macs = draft.cameras.clone().unwrap_or_default();
        if macs.is_empty() {
            return;
        }
        draft.name = draft.name.trim().to_string();
        if draft.name.is_empty() {
            draft.name = ctx.cameras.with_untracked(|all| {
                let name = |mac: &String| all.iter().find(|c| c.mac == *mac).map(|c| c.name.as_str());
                macs.iter().filter_map(name).take(2).collect::<Vec<_>>().join(", ")
            });
        }
        let id = draft.id.clone();
        ctx.views.list.update(|all| match all.iter_mut().find(|v| v.id == draft.id) {
            Some(view) => *view = draft,
            None => all.push(draft),
        });
        self.open.set(false);
        ctx.show_view_again(&id);
    }

    fn delete(self, ctx: Ctx) {
        let id = self.draft.with_untracked(|d| d.id.clone());
        let Some(at) = ctx.views.list.with_untracked(|all| all.iter().position(|v| v.id == id)) else {
            return;
        };
        let Some(gone) = ctx.views.list.try_update(|all| all.remove(at)) else {
            return;
        };
        self.open.set(false);
        ctx.show_view_again(ALL);
        let title = format!("Deleted “{}”", gone.name);
        let undo = move || {
            ctx.views.list.update(|all| {
                if !all.iter().any(|v| v.id == gone.id) {
                    all.insert(at.min(all.len()), gone.clone());
                }
            });
            ctx.show_view(&gone.id);
        };
        ctx.toast(ToastKind::Ok, title, "", Some(Action::new("Undo", undo)));
    }
}

fn target_at((x, y): (f64, f64)) -> Option<Target> {
    let found = document().element_from_point(x as f32, y as f32)?.closest("[data-drop]").ok()??;
    match found.get_attribute("data-drop")?.as_str() {
        "line" => Some(Target::Line),
        "out" => Some(Target::Out),
        at => at.parse().ok().map(Target::Place),
    }
}

const MODES: [Segment<Mode>; 5] = [
    Segment { value: Mode::All, label: "All", key: "all", icon: None },
    Segment { value: Mode::Four, label: "Four", key: "4", icon: None },
    Segment { value: Mode::Three, label: "Three", key: "3", icon: None },
    Segment { value: Mode::Two, label: "Two", key: "2", icon: None },
    Segment { value: Mode::One, label: "One", key: "1", icon: None },
];

fn name_of(ctx: Ctx, mac: &str) -> String {
    ctx.cameras.with(|all| all.iter().find(|c| c.mac == mac).map(|c| c.name.clone()).unwrap_or_default())
}

#[component]
pub fn EditorDialog() -> impl IntoView {
    let ctx = Ctx::get();
    let editor = ctx.editor;
    let draft = editor.draft;
    let cycle = Signal::derive(move || draft.read().cycle);
    let hint = move || {
        let Some(at) = editor.held.get() else {
            return match editor.chosen() {
                0 => "Click the cameras you want to see, or drag them onto a tile.".to_string(),
                _ => "Drag a camera to move it. Or click it, and then the place where it should go.".to_string(),
            };
        };
        match editor.mac_at(at) {
            Some(mac) => format!("{} is picked. Click where it should go, or a camera to swap it with.", name_of(ctx, &mac)),
            None => format!("Tile {} is picked. Click the camera that should go there.", at + 1),
        }
    };
    let cycle_note = move || {
        let draft = draft.read();
        if !draft.cycle {
            return "Off".to_string();
        }
        if draft.mode == Mode::All {
            return "All cameras are on screen, so none take turns".to_string();
        }
        if !editor.takes_turns() {
            return "All of them fit on screen, so none take turns yet".to_string();
        }
        let (stay, moving) = draft.split().unwrap_or_default();
        let tiles = |n: usize| if n == 1 { "1 tile".to_string() } else { format!("{n} tiles") };
        match stay {
            0 => format!("All tiles change every {} seconds", draft.secs),
            _ => format!("{} always shown, {} changing every {} seconds", tiles(stay), tiles(moving), draft.secs),
        }
    };
    let tiles = Memo::new(move |_| editor.sizes().0);
    let line = Memo::new(move |_| {
        let (tiles, _) = editor.sizes();
        draft.with(|d| d.cameras.iter().flatten().skip(tiles).cloned().collect::<Vec<_>>())
    });
    let others = Memo::new(move |_| {
        let known = ctx.cameras.with(|all| all.iter().map(|c| c.mac.clone()).collect::<Vec<_>>());
        let draft = draft.read();
        known.into_iter().filter(|mac| !draft.cameras.iter().flatten().any(|m| m == mac)).collect::<Vec<_>>()
    });
    let columns = move || match draft.read().mode {
        Mode::One => 1,
        Mode::All => usual_columns(tiles.get()),
        _ => 2,
    };
    // Follows the pointer. Inside the dialog, because that lies on top of everything.
    let ghost = NodeRef::<html::Div>::new();
    let carried = Memo::new(move |_| editor.drag.with(|d| d.as_ref().filter(|d| d.moving).map(|d| d.mac.clone())));
    let place = move |x: bool| {
        move || {
            let at = editor.drag.with(|d| d.as_ref().map(|d| d.at)).unwrap_or_default();
            let dialog = ghost.get().and_then(|ghost| ghost.closest("dialog").ok().flatten());
            let corner = dialog.map(|d| d.get_bounding_client_rect()).map_or((0.0, 0.0), |r| (r.left(), r.top()));
            format!("{}px", if x { at.0 - corner.0 } else { at.1 - corner.1 })
        }
    };
    // The lists are built long before the dialog opens, when no camera has sent
    // anything yet.
    Effect::new(move |_| {
        if !editor.open.get() {
            return;
        }
        editor.beat.update(|n| *n = n.wrapping_add(1));
        let ticker = set_interval_with_handle(move || editor.beat.update(|n| *n = n.wrapping_add(1)), BEAT);
        on_cleanup(move || {
            if let Ok(ticker) = ticker {
                ticker.clear();
            }
        });
    });
    let escape = move |event: ev::KeyboardEvent| {
        let busy = editor.held.get_untracked().is_some() || carried.with_untracked(Option::is_some);
        if event.key() == "Escape" && busy {
            // Only lets go. The next one closes the dialog.
            event.prevent_default();
            event.stop_propagation();
            editor.held.set(None);
            editor.drag.set(None);
        }
    };
    view! {
        <Dialog open=editor.open attr:id="editor" attr:aria-labelledby="editor-title">
            <form
                id="editor-form"
                class:dragging=move || carried.read().is_some()
                on:keydown=escape
                on:submit=move |event| {
                    event.prevent_default();
                    editor.save(ctx);
                }
            >
                <div class="editor-top">
                    <h2 id="editor-title">{move || if editor.existing.get() { "Edit view" } else { "New view" }}</h2>
                    <input
                        class="field"
                        id="editor-name"
                        maxlength="40"
                        placeholder="Name, like “Front of house”"
                        aria-label="View name"
                        autocomplete="off"
                        spellcheck="false"
                        prop:value=move || draft.read().name.clone()
                        on:input:target=move |e| draft.update(|d| d.name = e.target().value())
                    />
                </div>
                <div class="editor-body">
                    <div class="editor-screen">
                        <div
                            class="tiles"
                            id="tiles"
                            role="group"
                            aria-label="The screen"
                            style=("--cols", move || columns().to_string())
                            style=("--rows", move || tiles.get().div_ceil(columns()).to_string())
                        >
                            <For each=move || 0..tiles.get() key=|at| *at let:at>
                                <Tile at />
                            </For>
                        </div>
                        <p id="editor-hint" role="status">{hint}</p>
                        <div class="editor-row">
                            <h3>"On screen at once"</h3>
                            <Segments
                                options=MODES.to_vec()
                                value=Signal::derive(move || draft.read().mode)
                                on_pick=move |mode| {
                                    editor.held.set(None);
                                    draft.update(|d| d.mode = mode);
                                }
                                label="Cameras on screen at once"
                                attr:id="editor-modes"
                            />
                        </div>
                        <div class="editor-row">
                            <div>
                                <h3>"Auto-cycle"</h3>
                                <p id="editor-cycle-note">{cycle_note}</p>
                            </div>
                            <div class="cycle" class:on=cycle id="editor-cycle">
                                <Stepper
                                    value=Signal::derive(move || format!("{}s", draft.read().secs))
                                    on_step=move |up| draft.update(|d| d.secs = stepped(d.secs, up))
                                    less="Shorter interval"
                                    more="Longer interval"
                                />
                                <Switch
                                    checked=cycle
                                    on_change=move |on| draft.update(|d| d.cycle = on)
                                    attr:aria-label="Auto-cycle"
                                />
                            </div>
                        </div>
                    </div>
                    <div class="editor-lists">
                        <section
                            id="editor-line"
                            data-drop="line"
                            class:over=move || editor.is_over(Target::Line)
                            hidden=move || line.read().is_empty()
                        >
                            <h3>{move || if cycle.get() { "Next in line" } else { "On the next pages" }}</h3>
                            <For each=move || line.get() key=|mac| mac.clone() let:mac>
                                <Row mac />
                            </For>
                        </section>
                        <section id="editor-others" data-drop="out" class:over=move || editor.is_over(Target::Out)>
                            <h3>"Not in this view"</h3>
                            <For each=move || others.get() key=|mac| mac.clone() let:mac>
                                <Row mac />
                            </For>
                            <p hidden=move || !others.read().is_empty()>"All your cameras are in it."</p>
                        </section>
                    </div>
                </div>
                <div class="row">
                    <button
                        type="button"
                        class="btn ghost"
                        id="editor-delete"
                        hidden=move || !editor.existing.get()
                        on:click=move |_| editor.delete(ctx)
                    >
                        {icon("trash")}
                        "Delete view"
                    </button>
                    <button type="button" class="btn ghost" id="editor-cancel" on:click=move |_| editor.open.set(false)>
                        "Cancel"
                    </button>
                    <button class="btn primary" id="editor-save" disabled=move || editor.chosen() == 0>
                        "Save view"
                    </button>
                </div>
            </form>
            <div class="pick editor-ghost" node_ref=ghost hidden=move || carried.read().is_none() style:left=place(true) style:top=place(false) aria-hidden="true">
                <Shots mac=carried />
                <span>{move || carried.get().map(|mac| name_of(ctx, &mac))}</span>
            </div>
        </Dialog>
    }
}

/// The camera's last picture, or the still from the cloud until there is one.
#[component]
fn Shot(mac: String) -> impl IntoView {
    let ctx = Ctx::get();
    let picture = Surface::new();
    picture.canvas.set_hidden(true);
    let still = {
        let mac = mac.clone();
        move || ctx.thumbs.with(|all| all.get(&mac).cloned())
    };
    let shown = RwSignal::new(false);
    let to = picture.clone();
    Effect::new(move |_| {
        ctx.editor.beat.track();
        let stage = ctx.stage();
        if let Some(source) = [stage.card(&mac), stage.row(&mac)].into_iter().find(|s| s.drawn()) {
            to.blit(&source.canvas, 640);
            to.canvas.set_hidden(false);
            shown.set(true);
        }
    });
    view! {
        <div class="shot" use:hosting=picture>
            {move || (!shown.get()).then(|| still.clone()()).flatten().map(|url| view! { <img src=url alt="" draggable="false" /> })}
        </div>
    }
}

/// The same for a place whose camera changes. Each camera has a canvas of its own.
#[component]
fn Shots(mac: Memo<Option<String>>) -> impl IntoView {
    view! {
        <For each=move || mac.get() key=|mac| mac.clone() let:mac>
            <Shot mac />
        </For>
    }
}

/// One place on the screen.
#[component]
fn Tile(at: usize) -> impl IntoView {
    let ctx = Ctx::get();
    let editor = ctx.editor;
    let mac = Memo::new(move |_| editor.mac_at(at));
    let name = Memo::new(move |_| mac.get().map(|mac| name_of(ctx, &mac)));
    let held = move || editor.held.get() == Some(at);
    let pinned = Memo::new(move |_| editor.draft.with(|d| d.pins().contains(&at)));
    let pinnable = Memo::new(move |_| editor.takes_turns() && name.read().is_some());
    // Something has to change, or the cameras in line would never come.
    let last = Memo::new(move |_| !pinned.get() && editor.draft.with(|d| d.split().is_none_or(|(_, moving)| moving < 2)));
    let label = move || match name.get() {
        Some(name) => format!("Tile {}, {name}", at + 1),
        None => format!("Tile {}, empty", at + 1),
    };
    let arrows = move |event: ev::KeyboardEvent| {
        let step: isize = match event.key().as_str() {
            "ArrowRight" => 1,
            "ArrowLeft" => -1,
            "ArrowDown" => 2,
            "ArrowUp" => -2,
            _ => return,
        };
        let step = match editor.draft.with_untracked(|d| d.mode) {
            Mode::One => step.signum(),
            Mode::All => step.signum() * if step.abs() > 1 { usual_columns(editor.sizes().0) as isize } else { 1 },
            _ => step,
        };
        if let Some(next) = at.checked_add_signed(step)
            && let Some(tile) = crate::dom::find(&format!("#tiles .tile:nth-child({}) .editor-pick", next + 1))
        {
            event.prevent_default();
            let _ = tile.focus();
        }
    };
    view! {
        <div
            class="pick tile"
            data-drop=at.to_string()
            class:vacant=move || name.read().is_none()
            class:held=held
            class:over=move || editor.is_over(Target::Place(at))
            class:away=move || mac.get().is_some_and(|mac| editor.dragging(&mac))
            on:pointerdown=move |e| editor.press(&e, mac.get_untracked())
            on:pointermove=move |e| editor.moved(&e)
            on:pointerup=move |_| editor.let_go()
            on:pointercancel=move |_| editor.drag.set(None)
        >
            <Shots mac />
            <span>{move || name.get().unwrap_or_else(|| "Empty".into())}</span>
            <button
                type="button"
                class="editor-pick"
                aria-label=label
                aria-pressed=move || flag(held())
                on:click=move |_| editor.choose(at)
                on:keydown=arrows
            ></button>
            <Show when=move || pinnable.get()>
                <button
                    type="button"
                    class="editor-pin"
                    aria-pressed=move || flag(pinned.get())
                    aria-label=move || format!("Always show {}", name.get().unwrap_or_default())
                    title=move || {
                        if last.get() {
                            "One tile has to change, or the other cameras would never be shown"
                        } else if pinned.get() {
                            "Always on this tile. Click to let it take turns."
                        } else {
                            "Takes turns with the others. Click to keep it on this tile."
                        }
                    }
                    disabled=last
                    on:click=move |_| editor.draft.update(|d| d.pin(at, !d.pins().contains(&at)))
                >
                    {icon("push-pin")}
                    {move || if pinned.get() { "Always shown" } else { "Takes turns" }}
                </button>
            </Show>
            <Show when=move || name.read().is_some()>
                <button
                    type="button"
                    class="editor-x"
                    title="Take out of the view"
                    aria-label=move || format!("Take {} out of the view", name.get().unwrap_or_default())
                    on:click=move |_| if let Some(mac) = mac.get_untracked() { editor.take_out(&mac) }
                >
                    {icon("x")}
                </button>
            </Show>
        </div>
    }
}

/// A camera that is not on a tile: behind the others, or not in the view.
#[component]
fn Row(mac: String) -> impl IntoView {
    let ctx = Ctx::get();
    let editor = ctx.editor;
    let shot = mac.clone();
    let mac = StoredValue::new(mac);
    let name = Memo::new(move |_| mac.with_value(|mac| name_of(ctx, mac)));
    let at = Memo::new(move |_| {
        let draft = editor.draft.read();
        mac.with_value(|mac| draft.cameras.as_ref()?.iter().position(|m| m == mac))
    });
    let held = move || at.get().is_some_and(|at| editor.held.get() == Some(at));
    let label = move || match (at.get(), editor.held.get()) {
        (Some(_), _) => name.get(),
        (None, None) => format!("Add {}", name.get()),
        (None, Some(tile)) => format!("Put {} on tile {}", name.get(), tile + 1),
    };
    let click = move |_| match at.get_untracked() {
        Some(at) => editor.choose(at),
        None => mac.with_value(|mac| editor.add(mac)),
    };
    view! {
        <div
            class="editor-camera"
            data-drop=move || at.get().map_or("out".to_string(), |at| at.to_string())
            class:held=held
            class:over=move || at.get().is_some_and(|at| editor.is_over(Target::Place(at)))
            class:away=move || mac.with_value(|mac| editor.dragging(mac))
            on:pointerdown=move |e| editor.press(&e, Some(mac.get_value()))
            on:pointermove=move |e| editor.moved(&e)
            on:pointerup=move |_| editor.let_go()
            on:pointercancel=move |_| editor.drag.set(None)
        >
            <Shot mac=shot />
            <span>{name}</span>
            <button type="button" class="editor-pick" aria-label=label aria-pressed=move || at.get().map(|_| flag(held())) on:click=click></button>
            <Show when=move || at.get().is_some() fallback=|| view! { <i>{icon("plus")}</i> }>
                <button
                    type="button"
                    class="editor-x"
                    title="Take out of the view"
                    aria-label=move || format!("Take {} out of the view", name.get())
                    on:click=move |_| mac.with_value(|mac| editor.take_out(mac))
                >
                    {icon("x")}
                </button>
            </Show>
        </div>
    }
}
