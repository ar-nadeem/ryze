use leptos::prelude::*;
use web_sys::{ScrollIntoViewOptions, ScrollLogicalPosition};

use crate::{
    shell::updates,
    api::{Camera, Folder, SignOut as SignOutNow},
    ctx::{Ctx, Place},
    dom,
    live::hosting,
    screens::{self, Screen},
    ui::{Confirm, current, flag, icon},
    views::{ALL, Mode, View},
};

#[component]
pub fn Sidebar() -> impl IntoView {
    let ctx = Ctx::get();
    let on_grid = Memo::new(move |_| *ctx.place.read() == Place::Grid);
    let email = Memo::new(move |_| ctx.snapshot.read().email.clone());
    let initial = move || email.read().chars().next().unwrap_or('W').to_uppercase().to_string();
    let who = move || {
        if email.read().is_empty() { "Signed in".to_string() } else { email.get() }
    };
    let folder = move |id: &'static str, kind: Folder, glyph: &'static str, label: &'static str| {
        view! {
            <button class="nav" data-folder=id data-tip=format!("{label} folder") on:click=move |_| ctx.open_folder(kind)>
                {icon(glyph)}
                <span>{label}</span>
            </button>
        }
    };
    let all = screens::all();
    // The library shows these files itself, and has the way to the folders.
    let folders = (!all.iter().any(|screen| screen.id == "library")).then(|| {
        view! {
            {folder("screenshots", Folder::Screenshots, "image", "Screenshots")}
            {folder("videos", Folder::Videos, "film-strip", "Recordings")}
        }
    });
    view! {
        <nav class="side" aria-label="Cameras">
            <div class="brand">
                <img src="logo.png" alt="" width="34" height="34" />
                <span>"Ryze"</span>
            </div>
            <div class="side-nav">
            <button
                class="nav"
                id="nav-all"
                data-tip="All cameras"
                aria-current=move || current(on_grid.get() && ctx.views.active.read().is_all())
                on:click=move |_| ctx.show_view(ALL)
            >
                {icon("squares-four")}
                <span>"All cameras"</span>
            </button>
            {all.into_iter().map(|screen| view! { <Entry screen /> }).collect_view()}
            </div>
            <div class="side-head">
                <h3>"Views"</h3>
                <button class="icon-btn" id="view-new" aria-label="New view" title="New view" on:click=move |_| ctx.editor.edit(ctx, None)>
                    {icon("plus")}
                </button>
            </div>
            <div class="side-views" id="side-views">
                <SavedViews on_grid />
            </div>
            <div class="side-head">
                <h3>"Cameras"</h3>
            </div>
            <div class="side-list" id="side-list">
                <i class="side-pill" id="side-pill"></i>
                <For each=move || ctx.cameras.get() key=|c| c.mac.clone() let:camera>
                    <CameraRow camera />
                </For>
            </div>
            <div class="side-foot">
                {folders}
                <updates::Entry />
                <OfflineSwitch />
                <div class="account">
                    <b id="avatar">{initial}</b>
                    <span id="email" title=email>
                        {who}
                    </span>
                    <button
                        class="icon-btn"
                        id="signout"
                        data-tip="Sign out"
                        aria-label="Sign out"
                        on:click=move |_| ctx.signing_out.set(true)
                    >
                        {icon("sign-out")}
                    </button>
                </div>
            </div>
        </nav>
    }
}

/// A screen from `src/screens`.
#[component]
fn Entry(screen: Screen) -> impl IntoView {
    let ctx = Ctx::get();
    let here = Memo::new(move |_| matches!(&*ctx.place.read(), Place::Page(id) if id == screen.id));
    let badge = screen.badge.map(|count| {
        let count = Memo::new(move |_| count(ctx));
        move || (count.get() > 0).then(|| view! { <em class="ui-badge">{count.get().min(99)}</em> })
    });
    view! {
        <button
            class="nav"
            data-screen=screen.id
            data-tip=screen.label
            aria-current=move || current(here.get())
            on:click=move |_| {
                if !here.get_untracked() {
                    ctx.go(screen.id, None);
                }
            }
        >
            {icon(screen.icon)}
            <span>{screen.label}</span>
            {badge}
        </button>
    }
}

#[component]
fn SavedViews(on_grid: Memo<bool>) -> impl IntoView {
    let ctx = Ctx::get();
    let entry = move |view: &View| {
        let id = StoredValue::new(view.id.clone());
        let here = move || on_grid.get() && id.with_value(|id| ctx.views.active.read().id == *id);
        view! {
            <button
                class="nav"
                title=view.name.clone()
                aria-current=move || current(here())
                on:click=move |_| ctx.show_view(&id.get_value())
            >
                {icon("layout")}
                <span>{view.name.clone()}</span>
                {(view.cycle && view.mode != Mode::All).then(|| icon("arrows-clockwise"))}
            </button>
        }
    };
    move || {
        let list = ctx.views.list.read();
        if list.len() < 2 {
            view! { <p class="side-hint">"Save a set of cameras to come back to."</p> }.into_any()
        } else {
            list.iter().skip(1).map(entry).collect_view().into_any()
        }
    }
}

#[component]
fn CameraRow(camera: Camera) -> impl IntoView {
    let ctx = Ctx::get();
    let stage = ctx.stage();
    let picture = stage.row(&camera.mac);
    if let Some(url) = ctx.thumbs.with_untracked(|all| all.get(&camera.mac).cloned()) {
        stage.mini_thumb(&camera.mac, &url);
    }
    let mac = StoredValue::new(camera.mac);
    // The name can change while the row stays.
    let name = Memo::new(move |_| mac.with_value(|mac| ctx.camera(mac)).map(|c| c.name).unwrap_or_default());
    let status = Memo::new(move |_| mac.with_value(|mac| ctx.status(mac)));
    let recording = move || ctx.recordings.with(|all| mac.with_value(|mac| all.contains_key(mac)));
    let here = Memo::new(move |_| ctx.selected().is_some_and(|open| mac.with_value(|mac| *mac == open)));
    view! {
        <button
            class="side-cam"
            class:recording=recording
            data-s=move || status.get().code()
            title=name
            aria-current=move || current(here.get())
            on:click=move |_| ctx.open_camera(&mac.get_value())
        >
            <i class="mini" use:hosting=picture></i>
            <span>{name}</span>
            <em></em>
        </button>
    }
}

/// "Local network only": always visible, and a switch.
#[component]
fn OfflineSwitch() -> impl IntoView {
    let ctx = Ctx::get();
    let tip = move || format!("Local network only: {}", if ctx.offline.get() { "on" } else { "off" });
    view! {
        <button
            class="nav offline"
            id="offline"
            role="switch"
            aria-checked=move || flag(ctx.offline.get())
            aria-label="Local network only"
            data-tip=tip
            on:click=move |_| ctx.set_offline(!ctx.offline.get_untracked())
        >
            {icon("house-line")}
            <span>"Local network only"</span>
            <i></i>
        </button>
    }
}

/// Slides the highlight behind the open camera's row. Needs the page as it is,
/// so `Ctx::settle` calls it after every change.
pub fn place_pill() {
    let Some(pill) = dom::by_id("side-pill") else {
        return;
    };
    let style = web_sys::HtmlElement::style(&pill);
    let Some(row) = dom::find("#side-list .side-cam[aria-current]") else {
        let _ = style.set_property("opacity", "0");
        return;
    };
    // Appear in place the first time; glide after that.
    if style.get_property_value("opacity").as_deref() != Ok("1") {
        let _ = style.set_property("transition", "opacity 180ms");
    }
    let _ = style.set_property("translate", &format!("0 {}px", row.offset_top()));
    let _ = style.set_property("opacity", "1");
    request_animation_frame(move || drop(style.remove_property("transition")));
    let options = ScrollIntoViewOptions::new();
    options.set_block(ScrollLogicalPosition::Nearest);
    row.scroll_into_view_with_scroll_into_view_options(&options);
}

#[component]
pub fn SignOut() -> impl IntoView {
    let ctx = Ctx::get();
    let text = move || {
        let again = "You’ll need to sign in again to watch your cameras.";
        if ctx.recordings.read().is_empty() {
            again.to_string()
        } else {
            format!("Anything still recording will be saved first. {again}")
        }
    };
    view! {
        <Confirm
            open=ctx.signing_out
            title="Sign out?"
            text=Signal::derive(text)
            yes="Sign out"
            no="Stay signed in"
            on_yes=move |()| ctx.send(SignOutNow {}, "Couldn’t sign out")
            attr:id="confirm"
        />
    }
}
