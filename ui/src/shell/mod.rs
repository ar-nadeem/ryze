//! The window around the screens.

mod login;
pub mod sidebar;
mod toasts;
pub mod updates;
mod welcome;

use std::time::Duration;

use leptos::{ev, prelude::*, task::spawn_local};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Element, HtmlInputElement};

use crate::{
    api::{GetUpdate, Init, NoticeSent, SettingsChanged, SmallClosed, StateChanged, Theme, ThumbChanged, UpdateChanged},
    camera::{detail::DetailView, editor::EditorDialog, grid::GridView, wall},
    ctx::{Ctx, Place},
    dom,
    player::Source,
    screens,
    tauri::{Subscription, invoke, subscribe},
    transition,
    ui::{Empty, OfflineEmpty},
};

#[component]
pub fn App() -> impl IntoView {
    let ctx = Ctx::provide();
    let updates = updates::Updates::provide();
    connect(ctx, updates);
    keyboard(ctx);
    appearance(ctx);
    wall::follow(ctx);
    // Lives as long as the app, and stops listening with it.
    StoredValue::new_local(transition::pass_clicks_on());
    let ticker = set_interval_with_handle(
        move || {
            if !document().hidden() {
                ctx.paint_status();
                ctx.grid.tick(ctx);
            }
        },
        Duration::from_millis(250),
    );
    on_cleanup(move || {
        if let Ok(ticker) = ticker {
            ticker.clear();
        }
    });
    for setup in screens::all().iter().filter_map(|s| s.setup) {
        setup(ctx);
    }
    view! {
        <login::Login />
        <welcome::Welcome />
        <div id="shell" class="shell" hidden=move || matches!(*ctx.place.read(), Place::Boot | Place::Login | Place::Welcome)>
            <sidebar::Sidebar />
            <div class="stage">
                <GridView />
                <DetailView />
                <Page />
            </div>
        </div>
        <EditorDialog />
        <sidebar::SignOut />
        <updates::Question />
        <toasts::Toasts />
    }
}

/// The open screen from `src/screens`, if any. Closing it takes it off the page.
#[component]
fn Page() -> impl IntoView {
    let ctx = Ctx::get();
    let open = Memo::new(move |_| match &*ctx.place.read() {
        Place::Page(id) => Some(id.clone()),
        _ => None,
    });
    move || {
        let id = open.get()?;
        let Some(screen) = screens::all().into_iter().find(|s| s.id == id) else {
            return Some(
                view! { <Empty icon="info" title="Nothing here" text="This screen doesn’t exist." /> }.into_any(),
            );
        };
        Some(match screen.cloud {
            Some(why) if ctx.offline.get() => view! {
                <section class="view">
                    <OfflineEmpty text=why />
                </section>
            }
            .into_any(),
            _ => (screen.view)(),
        })
    }
}

/// Listens first and asks for the state second, so nothing is missed.
fn connect(ctx: Ctx, updates: updates::Updates) {
    let listening = StoredValue::new_local(Vec::<Option<Subscription>>::new());
    spawn_local(async move {
        let all = vec![
            subscribe::<StateChanged>(move |next| ctx.receive(next)).await,
            subscribe::<NoticeSent>(move |n| ctx.toast(n.kind, n.title, n.detail, None)).await,
            subscribe::<ThumbChanged>(move |thumb| ctx.set_thumb(thumb)).await,
            subscribe::<UpdateChanged>(move |next| updates.receive(ctx, next)).await,
            subscribe::<SmallClosed>(move |end| {
                ctx.small.set(None);
                // Files and SD cards go on in the player that lent them.
                if end.back
                    && let Some(Source::Live { mac }) = end.showing.map(|s| s.source)
                {
                    ctx.open_camera(&mac);
                }
            })
            .await,
            subscribe::<SettingsChanged>(move |next| ctx.receive_settings(next)).await,
        ];
        listening.set_value(all);
        ctx.load_settings().await;
        match invoke(Init {}).await {
            Ok((first, thumbs)) => {
                thumbs.into_iter().for_each(|thumb| ctx.set_thumb(thumb));
                if let Ok(ready) = document().fonts().ready() {
                    let _ = JsFuture::from(ready).await;
                }
                ctx.receive(first);
                if let Ok(status) = invoke(GetUpdate {}).await {
                    updates.receive(ctx, status);
                }
            }
            Err(error) => leptos::logging::error!("The app didn’t start: {error}"),
        }
    });
}

/// Puts the look from the settings on the root element, for the stylesheets.
fn appearance(ctx: Ctx) {
    let light = RwSignal::new(false);
    if let Some(query) = window().match_media("(prefers-color-scheme: light)").ok().flatten() {
        light.set(query.matches());
        let watch =
            dom::Listener::capture(&query.clone(), "change", move |_: web_sys::Event| light.set(query.matches()));
        StoredValue::new_local(watch);
    }
    Effect::new(move |_| {
        let look = ctx.settings.with(|s| s.appearance.clone());
        let Some(root) = document().document_element() else {
            return;
        };
        let _ = root.set_attribute("data-theme", theme(look.theme, light.get()));
        let _ = root.set_attribute("data-accent", look.accent.name());
        let _ = root.toggle_attribute_with_force("data-calm", look.reduce_motion);
    });
}

/// What the page wears: styles only know these two.
fn theme(chosen: Theme, light: bool) -> &'static str {
    match chosen {
        Theme::System if light => Theme::Light.name(),
        Theme::System => Theme::Dark.name(),
        chosen => chosen.name(),
    }
}

fn keyboard(ctx: Ctx) {
    let keys = window_event_listener(ev::keydown, move |event| {
        if event.ctrl_key() || event.alt_key() || event.meta_key() || dom::dialog_open() {
            return;
        }
        let field = event.target().and_then(|t| t.dyn_into::<HtmlInputElement>().ok());
        match (event.key().as_str(), field) {
            ("Escape", Some(field)) if field.id() == "search" && !field.value().is_empty() => {
                ctx.grid.clear_search(ctx)
            }
            ("Escape", Some(field)) => drop(field.blur()),
            ("Escape", None) => ctx.close_camera(),
            (key, None) if *ctx.place.read_untracked() == Place::Grid => match key {
                "/" => {
                    event.prevent_default();
                    if let Some(search) = dom::by_id("search") {
                        let _ = search.focus();
                    }
                }
                "f" | "F" => wall::toggle(ctx),
                "ArrowLeft" => ctx.grid.previous(ctx),
                "ArrowRight" => ctx.grid.next(ctx),
                _ => {}
            },
            _ => {}
        }
    });
    let menu = window_event_listener(ev::contextmenu, |event| {
        let text = event
            .target()
            .and_then(|t| t.dyn_into::<Element>().ok())
            .is_some_and(|t| t.matches("input, dd, .toast p").unwrap_or(false));
        if !text {
            event.prevent_default();
        }
    });
    on_cleanup(move || {
        keys.remove();
        menu.remove();
    });
}
