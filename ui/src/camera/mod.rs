//! Watching cameras: the grid, one camera, its cloud events, and saved views.

pub mod actions;
pub mod detail;
pub mod editor;
pub mod events;
pub mod grid;
pub mod panels;
mod side;
pub mod wall;

use leptos::prelude::*;

use crate::{ctx::Ctx, ui::text};

/// The name that lets a card and the big picture turn into each other.
pub fn transition_name(mac: &str) -> String {
    let safe = |c: char| {
        if c.is_ascii_alphanumeric() || "_-".contains(c) { c } else { '_' }
    };
    format!("cam-{}", mac.chars().map(safe).collect::<String>())
}

/// The red pill with the running time, while recording.
#[component]
pub fn RecordingPill(#[prop(into)] mac: Signal<String>) -> impl IntoView {
    let ctx = Ctx::get();
    let elapsed = Memo::new(move |_| ctx.recording_for(&mac.read()).map(text::length));
    view! {
        <span class="pill rec" hidden=move || elapsed.read().is_none()>
            {move || elapsed.get()}
        </span>
    }
}
