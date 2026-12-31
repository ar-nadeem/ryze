//! Settings: sections at the left, their controls at the right, and a search
//! over all of them. Everything is saved as it changes.

mod catalog;
mod network;
mod parts;
mod sections;
mod storage;

use leptos::{ev, html, prelude::*};
use wasm_bindgen::JsCast;
use web_sys::{HtmlElement, HtmlInputElement, HtmlSelectElement};

use self::{
    catalog::{Section, copy, is_changed},
    parts::{Find, setting},
};
use super::Screen;
use crate::{
    api::{Settings, ToastKind},
    ctx::{Action, Ctx},
    dom,
    ui::*,
};

pub const SCREEN: Screen = Screen::new("settings", "Settings", "gear-six", || view! { <SettingsScreen /> }.into_any())
    .order(90)
    .setup(|_| provide_context(LastSection(RwSignal::new(Section::General))));

/// The open section. Kept while the screen is closed.
#[derive(Clone, Copy)]
struct LastSection(RwSignal<Section>);

#[component]
fn SettingsScreen() -> impl IntoView {
    let ctx = Ctx::get();
    let LastSection(open) = expect_context();
    let find = Find::new();
    provide_context(find);
    let search = NodeRef::<html::Input>::new();
    let body = NodeRef::<html::Div>::new();
    let top = move || {
        if let Some(body) = body.get_untracked() {
            body.set_scroll_top(0);
        }
    };
    let show = move |section: Section| {
        find.text.set(String::new());
        open.set(section);
        top();
    };

    // `ctx.go("settings", Some("audio"))` opens that section.
    Effect::new(move |_| {
        let wanted = ctx.param();
        if let Some(section) = Section::ALL.iter().find(|s| wanted.as_deref() == Some(s.key())) {
            show(*section);
        }
    });

    let counts = Memo::new(move |_| Section::ALL.iter().map(|s| find.count(ctx, *s)).collect::<Vec<_>>());
    let searching = Memo::new(move |_| find.on());
    let shown = Memo::new(move |_| {
        if searching.get() {
            let counts = counts.read();
            Section::ALL.iter().zip(counts.iter()).filter(|(_, n)| **n > 0).map(|(s, _)| *s).collect()
        } else {
            vec![open.get()]
        }
    });

    let keys = window_event_listener(ev::keydown, move |event| {
        let slash = event.key() == "/" && !event.ctrl_key() && !event.alt_key() && !event.meta_key();
        let ctrl_f =
            event.key().eq_ignore_ascii_case("f") && event.ctrl_key() && !event.alt_key() && !event.shift_key();
        let target = event.target();
        let typing = target.is_some_and(|t| t.has_type::<HtmlInputElement>() || t.has_type::<HtmlSelectElement>());
        if dom::dialog_open() || !(ctrl_f || slash && !typing) {
            return;
        }
        event.prevent_default();
        if let Some(search) = search.get_untracked() {
            let _ = search.focus();
            search.select();
        }
    });
    on_cleanup(move || keys.remove());

    let clear = move || {
        find.text.set(String::new());
        top();
    };
    let actions = move || {
        view! {
            <div class="search settings-search" role="search">
                {icon("magnifying-glass")}
                <input
                    type="text"
                    id="settings-search"
                    placeholder="Search settings"
                    aria-label="Search settings"
                    autocomplete="off"
                    spellcheck="false"
                    node_ref=search
                    prop:value=find.text
                    on:input:target=move |e| {
                        find.text.set(e.target().value());
                        top();
                    }
                    on:keydown=move |e| {
                        if e.key() == "Escape" && !find.text.read_untracked().is_empty() {
                            e.stop_propagation();
                            clear();
                        }
                    }
                />
                <button
                    type="button"
                    class="clear"
                    aria-label="Clear search"
                    hidden=move || find.text.read().is_empty()
                    on:click=move |_| {
                        clear();
                        if let Some(search) = search.get_untracked() {
                            let _ = search.focus();
                        }
                    }
                >
                    {icon("x")}
                </button>
            </div>
        }
    };
    let detail = move || {
        if !searching.get() {
            return "Changes are saved right away".to_string();
        }
        match counts.read().iter().sum::<usize>() {
            0 => "Nothing found".into(),
            1 => "1 setting found".into(),
            n => format!("{n} settings found"),
        }
    };

    view! {
        <Page title="Settings" detail actions>
            <div class="settings">
                <Sections open searching counts on_pick=show />
                <div class="settings-body" node_ref=body>
                    <For each=move || shown.get() key=|s| *s let:section>
                        <SectionView section />
                    </For>
                    <Show when=move || shown.read().is_empty()>
                        <Empty icon="magnifying-glass" title="Nothing found" text="Try another word, like “sound” or “folder”.">
                            <Button on:click=move |_| clear()>"Clear search"</Button>
                        </Empty>
                    </Show>
                </div>
            </div>
        </Page>
    }
}

/// The list of sections. One stop for the Tab key; the arrows move inside it.
#[component]
fn Sections(
    open: RwSignal<Section>,
    searching: Memo<bool>,
    counts: Memo<Vec<usize>>,
    #[prop(into)] on_pick: Callback<Section>,
) -> impl IntoView {
    let root = NodeRef::<html::Nav>::new();
    let walk = move |event: ev::KeyboardEvent| {
        let last = Section::ALL.len() - 1;
        let focused = document().active_element();
        let at = Section::ALL
            .iter()
            .position(|s| focused.as_ref().is_some_and(|e| e.get_attribute("data-section").as_deref() == Some(s.key())))
            .unwrap_or(0);
        let to = match event.key().as_str() {
            "ArrowDown" => (at + 1).min(last),
            "ArrowUp" => at.saturating_sub(1),
            "Home" => 0,
            "End" => last,
            _ => return,
        };
        event.prevent_default();
        on_pick.run(Section::ALL[to]);
        let button = root.get_untracked().and_then(|nav| nav.children().item(to as u32));
        if let Some(button) = button.and_then(|b| b.dyn_into::<HtmlElement>().ok()) {
            let _ = button.focus();
        }
    };
    let entry = |(at, &section): (usize, &Section)| {
        let here = move || !searching.get() && open.get() == section;
        let count = move || counts.read().get(at).copied().unwrap_or(0);
        view! {
            <button
                type="button"
                class="nav"
                class:settings-without=move || searching.get() && count() == 0
                data-section=section.key()
                aria-current=move || current(here())
                tabindex=move || if open.get() == section { "0" } else { "-1" }
                on:click=move |_| on_pick.run(section)
            >
                {icon(section.icon())}
                <span>{section.title()}</span>
                {move || (searching.get() && count() > 0).then(|| view! { <em>{count}</em> })}
            </button>
        }
    };
    view! {
        <nav class="settings-nav" aria-label="Sections" node_ref=root on:keydown=walk>
            {Section::ALL.iter().enumerate().map(entry).collect_view()}
        </nav>
    }
}

#[component]
fn SectionView(section: Section) -> impl IntoView {
    let ctx = Ctx::get();
    let asking = RwSignal::new(false);
    let changed = setting(move |s| is_changed(section, s));
    let reset = move |()| {
        let before = ctx.settings.get_untracked();
        ctx.save_settings(|s| copy(section, &Settings::default(), s));
        let undo = Action::new("Undo", move || ctx.save_settings(|s| copy(section, &before, s)));
        ctx.toast(ToastKind::Ok, format!("{} settings reset", section.title()), "", Some(undo));
    };
    let text = match section {
        Section::Cameras => "This removes the room names and the quality chosen per camera.",
        Section::Audio => "This also removes the volume chosen per camera and the choice of microphone.",
        Section::Notifications => "This also turns notifications back on for every camera.",
        Section::Recording => {
            "New recordings go to the default folder again. Files you already have stay where they are."
        }
        Section::Storage => "This removes the limits, so files are kept until you delete them.",
        Section::Network => "This also turns off “Local network only”, so the app talks to the cloud again.",
        _ => "All settings in this section go back to how they were when you installed the app.",
    };
    let body = match section {
        Section::General => view! { <sections::General /> }.into_any(),
        Section::Appearance => view! { <sections::Appearance /> }.into_any(),
        Section::Cameras => view! { <sections::Cameras /> }.into_any(),
        Section::Video => view! { <sections::Video /> }.into_any(),
        Section::Audio => view! { <sections::Audio /> }.into_any(),
        Section::Notifications => view! { <sections::Notifications /> }.into_any(),
        Section::Recording => view! { <sections::Recording /> }.into_any(),
        Section::Storage => view! { <storage::Storage /> }.into_any(),
        Section::Network => view! { <network::Network /> }.into_any(),
        Section::Performance => view! { <sections::Performance /> }.into_any(),
        Section::Shortcuts => view! { <sections::Shortcuts /> }.into_any(),
        Section::About => view! { <sections::About /> }.into_any(),
    };
    let resets = !matches!(section, Section::Shortcuts | Section::About);
    view! {
        <section class="settings-section" data-open=section.key() aria-label=section.title()>
            <header>
                <div>
                    <h2>{section.title()}</h2>
                    {(!section.note().is_empty()).then(|| view! { <p>{section.note()}</p> })}
                </div>
                {resets.then(|| view! {
                    <Button
                        look=Look::Ghost
                        small=true
                        icon="arrow-counter-clockwise"
                        disabled=Signal::derive(move || !changed.get())
                        on:click=move |_| asking.set(true)
                        attr:data-reset=section.key()
                    >
                        "Reset"
                    </Button>
                })}
            </header>
            {body}
            {resets.then(|| view! {
                <Confirm open=asking title="Reset this section?" text=text yes="Reset" on_yes=reset />
            })}
        </section>
    }
}
