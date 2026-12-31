//! The grid in full screen: nothing but the cameras, as on a wall monitor.

use std::time::Duration;

use leptos::{ev, prelude::*};

use crate::{
    ctx::{Ctx, Place},
    ui::icon,
};

/// How long the pointer and the bar stay after the last movement.
const AWAKE_FOR: Duration = Duration::from_millis(2500);

/// Fills the screen with the cameras, or goes back.
pub fn toggle(ctx: Ctx) {
    if let Some(root) = document().document_element() {
        ctx.toggle_fullscreen(&root);
    }
}

/// Keeps track of full screen. Opening a camera stays in it, so that "back"
/// returns to the wall; every other screen leaves it.
pub fn follow(ctx: Ctx) {
    let change = window_event_listener(ev::Custom::<web_sys::Event>::new("fullscreenchange"), move |_| {
        ctx.full.set(document().fullscreen_element().is_some_and(|e| e.tag_name() == "HTML"));
    });
    on_cleanup(move || change.remove());
    Effect::new(move |_| {
        let full = ctx.full.get();
        let place = ctx.place.read();
        if let Some(root) = document().document_element() {
            let _ = root.toggle_attribute_with_force("data-wall", full && *place == Place::Grid);
        }
        if full && !matches!(*place, Place::Grid | Place::Detail(_)) {
            document().exit_fullscreen();
        }
    });
}

/// What lies on the wall: a bar that comes with the pointer, and the time left
/// until the next cameras.
#[component]
pub fn Wall() -> impl IntoView {
    let ctx = Ctx::get();
    let grid = ctx.grid;
    let awake = RwSignal::new(false);
    let sleep = StoredValue::new(None::<TimeoutHandle>);
    let moved = window_event_listener(ev::pointermove, move |_| {
        if !ctx.full.get_untracked() {
            return;
        }
        if !awake.get_untracked() {
            awake.set(true);
        }
        if let Some(waiting) = sleep.get_value() {
            waiting.clear();
        }
        sleep.set_value(set_timeout_with_handle(move || awake.set(false), AWAKE_FOR).ok());
    });
    on_cleanup(move || moved.remove());
    let name = move || ctx.views.active.with(|v| v.name.clone());
    let alone = move || grid.pages.get() < 2;
    let still = move || alone() || !ctx.views.active.read().cycle;
    view! {
        <div class="wall" class:awake=awake>
            <div class="wall-bar">
                <b>{name}</b>
                <button class="icon-btn" id="wall-prev" aria-label="Previous cameras" hidden=alone on:click=move |_| grid.previous(ctx)>
                    {icon("caret-left")}
                </button>
                <button class="icon-btn" id="wall-next" aria-label="Next cameras" hidden=alone on:click=move |_| grid.next(ctx)>
                    {icon("caret-right")}
                </button>
                <button class="btn small" id="wall-exit" on:click=move |_| toggle(ctx)>
                    {icon("arrows-in")}
                    "Leave full screen"
                </button>
            </div>
            <div class="wall-time" id="wall-time" hidden=still>
                <i style:scale=move || format!("{} 1", grid.progress.get())></i>
            </div>
        </div>
    }
}
