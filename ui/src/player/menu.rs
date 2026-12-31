use leptos::{ev, html, prelude::*};
use wasm_bindgen::JsCast;
use web_sys::Node;

use crate::ui::{flag, icon};

/// A small menu of choices that opens above its button.
#[component]
pub fn Menu<T>(
    /// What it is about: tooltip and name.
    label: &'static str,
    /// The words on the button.
    #[prop(into)]
    shows: Signal<String>,
    /// Value, words, and a remark.
    choices: Vec<(T, &'static str, &'static str)>,
    #[prop(into)] value: Signal<T>,
    #[prop(into)] on_pick: Callback<T>,
) -> impl IntoView
where
    T: Copy + PartialEq + Send + Sync + 'static,
{
    let open = RwSignal::new(false);
    let root = NodeRef::<html::Div>::new();
    let rows = choices
        .into_iter()
        .map(|(choice, words, remark)| {
            let on = move || value.get() == choice;
            view! {
                <button
                    type="button"
                    role="menuitemradio"
                    aria-checked=move || flag(on())
                    on:click=move |_| {
                        on_pick.run(choice);
                        open.set(false);
                    }
                >
                    <span>{words}</span>
                    <small>{remark}</small>
                    {icon("check")}
                </button>
            }
        })
        .collect_view();
    let left = move |event: ev::FocusEvent| {
        let to = event.related_target().and_then(|t| t.dyn_into::<Node>().ok());
        if !root.get_untracked().is_some_and(|root| root.contains(to.as_ref())) {
            open.set(false);
        }
    };
    view! {
        <div
            class="player-menu"
            node_ref=root
            on:focusout=left
            on:keydown=move |event| {
                if event.key() == "Escape" && open.get_untracked() {
                    event.stop_propagation();
                    open.set(false);
                }
            }
        >
            <button
                type="button"
                class="player-word"
                aria-haspopup="menu"
                aria-expanded=move || flag(open.get())
                aria-label=label
                title=label
                on:click=move |_| open.update(|o| *o = !*o)
            >
                {shows}
            </button>
            <div class="player-choices" role="menu" aria-label=label hidden=move || !open.get()>
                {rows}
            </div>
        </div>
    }
}
