use leptos::{html, prelude::*};
use wasm_bindgen::JsCast;
use web_sys::{HtmlElement, MouseEvent};

use super::icon;

/// The frame of a screen: header with title, then a scrolling body.
#[component]
pub fn Page(
    #[prop(into)] title: Signal<String>,
    #[prop(optional, into)] detail: Signal<String>,
    /// Buttons at the right of the header.
    #[prop(optional, into)]
    actions: ViewFnOnce,
    children: Children,
) -> impl IntoView {
    view! {
        <section class="view">
            <header class="head">
                <div class="titles">
                    <h1>{title}</h1>
                    <p>{detail}</p>
                </div>
                {actions.run()}
            </header>
            <div class="ui-body">{children()}</div>
        </section>
    }
}

/// A titled group, such as one section of settings.
#[component]
pub fn Panel(title: &'static str, #[prop(optional)] note: &'static str, children: Children) -> impl IntoView {
    view! {
        <section class="ui-panel">
            <header>
                <h2>{title}</h2>
                {(!note.is_empty()).then(|| view! { <p>{note}</p> })}
            </header>
            {children()}
        </section>
    }
}

/// A label with its control at the right. Goes inside a [`Panel`].
#[component]
pub fn Line(
    #[prop(into)] label: Signal<String>,
    #[prop(optional, into)] note: Signal<String>,
    children: Children,
) -> impl IntoView {
    view! {
        <div class="ui-line">
            <div>
                <b>{label}</b>
                {move || Some(note.get()).filter(|n| !n.is_empty()).map(|n| view! { <p>{n}</p> })}
            </div>
            {children()}
        </div>
    }
}

/// Nothing to show, and why. Children are for a button.
#[component]
pub fn Empty(
    icon: &'static str,
    #[prop(into)] title: Signal<String>,
    #[prop(into)] text: Signal<String>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        <div class="empty">
            {super::icon(icon)}
            <h2>{title}</h2>
            <p>{text}</p>
            {children.map(|children| children())}
        </div>
    }
}

/// For anything that needs Wyze's servers. Show it instead of calling them
/// while `ctx.offline` is true.
#[component]
pub fn OfflineEmpty(
    /// Like "Cloud events come from Wyze’s servers."
    #[prop(into)]
    text: Signal<String>,
) -> impl IntoView {
    view! { <Empty icon="house-line" title="Not available offline" text=text /> }
}

/// A shimmering placeholder. Size it with a class of your own.
#[component]
pub fn Skeleton(#[prop(optional)] class: &'static str) -> impl IntoView {
    view! {
        <div class=format!("ui-skeleton skeleton {class}")>
            <div class="sheen"></div>
        </div>
    }
}

/// A modal dialog, open while `open` is true. Esc closes it.
#[component]
pub fn Dialog(
    open: RwSignal<bool>,
    /// A click outside also closes it.
    #[prop(optional)]
    dismiss: bool,
    children: Children,
) -> impl IntoView {
    let node = NodeRef::<html::Dialog>::new();
    Effect::new(move |_| {
        let Some(dialog) = node.get() else { return };
        match (open.get(), dialog.open()) {
            (true, false) => drop(dialog.show_modal()),
            (false, true) => dialog.close(),
            _ => {}
        }
    });
    let outside = move |event: MouseEvent| {
        let Some(dialog) = node.get_untracked() else {
            return;
        };
        let on_itself = event.target().is_some_and(|t| t.dyn_ref::<HtmlElement>() == Some(&*dialog));
        let (x, y) = (event.offset_x(), event.offset_y());
        if on_itself && (x < 0 || y < 0 || x > dialog.offset_width() || y > dialog.offset_height()) {
            open.set(false);
        }
    };
    view! {
        <dialog
            node_ref=node
            on:close=move |_| open.set(false)
            on:click=move |event| {
                if dismiss {
                    outside(event);
                }
            }
        >
            {children()}
        </dialog>
    }
}

/// "Are you sure?" for something that can't be undone.
#[component]
pub fn Confirm(
    open: RwSignal<bool>,
    title: &'static str,
    #[prop(into)] text: Signal<String>,
    yes: &'static str,
    #[prop(optional, default = "Cancel")] no: &'static str,
    #[prop(into)] on_yes: Callback<()>,
) -> impl IntoView {
    view! {
        <Dialog open dismiss=true>
            <h2>{title}</h2>
            <p>{text}</p>
            <div class="row">
                <button type="button" class="btn ghost" on:click=move |_| open.set(false)>
                    {no}
                </button>
                <button
                    type="button"
                    class="btn danger"
                    on:click=move |_| {
                        open.set(false);
                        on_yes.run(());
                    }
                >
                    {yes}
                </button>
            </div>
        </Dialog>
    }
}

/// A notice above the content, for a failure that lasts.
#[component]
pub fn Banner(#[prop(into)] text: Signal<String>, #[prop(optional)] children: Option<Children>) -> impl IntoView {
    view! {
        <div class="banner" role="alert">
            {icon("warning")}
            <span>{text}</span>
            {children.map(|children| children())}
        </div>
    }
}
