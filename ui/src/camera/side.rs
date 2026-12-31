//! Beside the open camera: cloud events, and the panels of `src/camera/panels`
//! as more tabs.

use leptos::prelude::*;

use super::{events::EventsPanel, panels};
use crate::{
    ctx::Ctx,
    ui::{OfflineEmpty, flag, icon},
};

const EVENTS: &str = "events";

#[component]
pub fn SidePanels() -> impl IntoView {
    let ctx = Ctx::get();
    let panels = StoredValue::new(panels::all());
    let tab = move |id: &'static str, title: &'static str, glyph: &'static str| {
        view! {
            <button
                role="tab"
                data-panel=id
                aria-selected=move || flag(ctx.panel.get() == id)
                aria-label=title
                title=title
                on:click=move |_| ctx.panel.set(id)
            >
                {icon(glyph)}
                <span>{title}</span>
            </button>
        }
    };
    let tabbed = panels.with_value(|all| !all.is_empty());
    let tabs = tabbed.then(|| {
        let more = panels.with_value(|all| all.iter().map(|p| tab(p.id, p.title, p.icon)).collect_view());
        view! {
            <div class="ui-tabs" role="tablist" aria-label="Beside the camera">
                {tab(EVENTS, "Events", "cloud")}
                {more}
            </div>
        }
    });
    // Built anew for another tab or another camera, and only while one is open.
    let mac = Memo::new(move |_| ctx.selected());
    let content = move || {
        let mac = mac.get()?;
        let panel = panels.with_value(|all| all.iter().find(|p| p.id == ctx.panel.get()).copied())?;
        Some(match panel.cloud {
            Some(why) if ctx.offline.get() => view! { <OfflineEmpty text=why /> }.into_any(),
            _ => (panel.view)(mac),
        })
    };
    view! {
        <div class="ui-side" class:tabbed=tabbed>
            {tabs}
            // Stays in place, so that its list survives a look at another tab.
            <EventsPanel attr:hidden=move || ctx.panel.get() != EVENTS />
            <aside class="events ui-side-panel" role="tabpanel" hidden=move || ctx.panel.get() == EVENTS>
                {content}
            </aside>
        </div>
    }
}
