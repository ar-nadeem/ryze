use leptos::{html, prelude::*};
use wasm_bindgen::JsCast;
use web_sys::HtmlElement;

use super::flag;
use crate::dom;

/// A Phosphor icon from the sprite, by name: `icon("play")`.
pub fn icon(name: &'static str) -> impl IntoView {
    view! {
        <svg class="i">
            <use_ href=format!("#i-{name}") />
        </svg>
    }
}

/// The looks of [`Button`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Look {
    #[default]
    Plain,
    Primary,
    Ghost,
    Danger,
}

/// A button with text. Add `on:click`, `attr:id` and so on at the call.
#[component]
pub fn Button(
    #[prop(optional)] look: Look,
    #[prop(optional)] small: bool,
    #[prop(optional)] icon: Option<&'static str>,
    #[prop(optional, into)] disabled: Signal<bool>,
    /// Shows a spinner and takes no clicks.
    #[prop(optional, into)]
    busy: Signal<bool>,
    children: Children,
) -> impl IntoView {
    let spinner = move || match (busy.get(), icon) {
        (true, _) => Some(view! { <span class="ui-spinner spin">{super::icon("circle-notch")}</span> }.into_any()),
        (false, name) => name.map(|name| super::icon(name).into_any()),
    };
    view! {
        <button
            type="button"
            class="btn"
            class:primary=look == Look::Primary
            class:ghost=look == Look::Ghost
            class:danger=look == Look::Danger
            class:small=small
            class:busy=busy
            disabled=disabled
        >
            {spinner}
            <span>{children()}</span>
        </button>
    }
}

/// A square button with only an icon. `label` is its name and its tooltip.
#[component]
pub fn IconButton(
    icon: &'static str,
    #[prop(into)] label: Signal<String>,
    /// With an outline, for page headers.
    #[prop(optional)]
    framed: bool,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] spin: Signal<bool>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="icon-btn"
            class:framed=framed
            class:spin=spin
            aria-label=label
            title=label
            disabled=disabled
        >
            {super::icon(icon)}
        </button>
    }
}

/// On or off. `label` is the visible text; without it, pass `attr:aria-label`.
#[component]
pub fn Switch(
    #[prop(into)] checked: Signal<bool>,
    #[prop(into)] on_change: Callback<bool>,
    #[prop(optional, into)] label: Option<&'static str>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="switch"
            role="switch"
            aria-checked=move || flag(checked.get())
            disabled=disabled
            on:click=move |_| on_change.run(!checked.get_untracked())
        >
            <i></i>
            {label}
        </button>
    }
}

/// One choice in [`Segments`].
#[derive(Clone, Copy)]
pub struct Segment<T> {
    pub value: T,
    pub label: &'static str,
    /// Ends up in `data-mode`, for tests and styles.
    pub key: &'static str,
    pub icon: Option<&'static str>,
}

/// A few choices side by side, one of them on.
#[component]
pub fn Segments<T>(
    options: Vec<Segment<T>>,
    #[prop(into)] value: Signal<T>,
    #[prop(into)] on_pick: Callback<T>,
    /// What the choice is about, for screen readers.
    label: &'static str,
) -> impl IntoView
where
    T: Copy + PartialEq + Send + Sync + 'static,
{
    let root = NodeRef::<html::Div>::new();
    let thumb = NodeRef::<html::I>::new();
    let values: Vec<T> = options.iter().map(|o| o.value).collect();
    let at = Memo::new(move |_| values.iter().position(|v| *v == value.get()));
    let place = move || {
        let (Some(root), Some(thumb), Some(at)) = (root.get_untracked(), thumb.get_untracked(), at.get_untracked())
        else {
            return;
        };
        // The thumb is the first child, so button number n is child n + 1.
        let button = root.children().item(at as u32 + 1).and_then(|b| b.dyn_into::<HtmlElement>().ok());
        if let Some(button) = button.filter(|b| b.offset_width() > 0) {
            let style = web_sys::HtmlElement::style(&thumb);
            let _ = style.set_property("width", &format!("{}px", button.offset_width()));
            let _ = style.set_property("translate", &format!("{}px", button.offset_left()));
        }
    };
    dom::on_resize(root, move |_| place());
    Effect::new(move |_| {
        at.track();
        place();
    });
    let buttons = options
        .into_iter()
        .map(|option| {
            view! {
                <button
                    type="button"
                    data-mode=option.key
                    aria-pressed=move || flag(value.get() == option.value)
                    on:click=move |_| on_pick.run(option.value)
                >
                    {option.icon.map(icon)}
                    {option.label}
                </button>
            }
        })
        .collect_view();
    view! {
        <div class="segments" role="group" aria-label=label node_ref=root>
            <i class="thumb" node_ref=thumb></i>
            {buttons}
        </div>
    }
}

/// Minus, a value, plus. `on_step` gets true for up.
#[component]
pub fn Stepper(
    #[prop(into)] value: Signal<String>,
    #[prop(into)] on_step: Callback<bool>,
    #[prop(optional, into)] at_min: Signal<bool>,
    #[prop(optional, into)] at_max: Signal<bool>,
    less: &'static str,
    more: &'static str,
    /// The buttons and the value become `{id}-less`, `{id}-secs`, `{id}-more`.
    #[prop(optional)]
    id: Option<&'static str>,
) -> impl IntoView {
    let id = move |part: &str| id.map(|id| format!("{id}-{part}"));
    view! {
        <div class="stepper">
            <button type="button" class="icon-btn" id=id("less") aria-label=less disabled=at_min on:click=move |_| on_step.run(false)>
                {icon("minus")}
            </button>
            <output id=id("secs")>{value}</output>
            <button type="button" class="icon-btn" id=id("more") aria-label=more disabled=at_max on:click=move |_| on_step.run(true)>
                {icon("plus")}
            </button>
        </div>
    }
}

/// A drop-down list of `(value, label)`.
#[component]
pub fn Select(
    #[prop(into)] options: Signal<Vec<(String, String)>>,
    #[prop(into)] value: Signal<String>,
    #[prop(into)] on_pick: Callback<String>,
    #[prop(into)] label: Signal<String>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let choices = move || {
        let chosen = value.get();
        options
            .get()
            .into_iter()
            .map(|(value, label)| view! { <option value=value.clone() selected=value == chosen>{label}</option> })
            .collect_view()
    };
    // Browsers ignore `selected` once someone has picked, so the value is set
    // too, after the options were drawn.
    let list = NodeRef::<html::Select>::new();
    let follow = move || {
        request_animation_frame(move || {
            if let (Some(Some(list)), Some(value)) = (list.try_get_untracked(), value.try_get_untracked())
                && list.value() != value
            {
                list.set_value(&value);
            }
        });
    };
    Effect::new(move |_| {
        options.track();
        value.track();
        follow();
    });
    let pick = move |picked: String| {
        on_pick.run(picked);
        // Also when the pick was refused and the value never changed.
        follow();
    };
    view! {
        <label class="ui-select">
            <select node_ref=list aria-label=label disabled=disabled on:change:target=move |e| pick(e.target().value())>
                {choices}
            </select>
            {icon("caret-down")}
        </label>
    }
}

/// A slider. `on_input` runs while dragging, `on_change` when let go.
#[component]
pub fn Slider(
    #[prop(into)] value: Signal<f64>,
    #[prop(optional, default = 0.0)] min: f64,
    #[prop(optional, default = 100.0)] max: f64,
    #[prop(optional, default = 1.0)] step: f64,
    #[prop(into)] label: Signal<String>,
    #[prop(optional, into)] on_input: Option<Callback<f64>>,
    #[prop(optional, into)] on_change: Option<Callback<f64>>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let run = |then: Option<Callback<f64>>, input: web_sys::HtmlInputElement| {
        if let Some(then) = then {
            then.run(input.value_as_number());
        }
    };
    let filled = move || format!("{}%", ((value.get() - min) / (max - min) * 100.0).clamp(0.0, 100.0));
    view! {
        <input
            type="range"
            class="ui-slider"
            min=min
            max=max
            step=step
            aria-label=label
            disabled=disabled
            prop:value=move || value.get().to_string()
            style=("--filled", filled)
            on:input:target=move |e| run(on_input, e.target())
            on:change:target=move |e| run(on_change, e.target())
        />
    }
}

/// One line of text. Enter or leaving the field runs `on_change`.
#[component]
pub fn TextField(
    #[prop(into)] value: Signal<String>,
    #[prop(into)] label: Signal<String>,
    #[prop(optional)] placeholder: &'static str,
    #[prop(optional, into)] on_input: Option<Callback<String>>,
    #[prop(optional, into)] on_change: Option<Callback<String>>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let run = |then: Option<Callback<String>>, text: String| {
        if let Some(then) = then {
            then.run(text);
        }
    };
    view! {
        <input
            type="text"
            class="field"
            autocomplete="off"
            spellcheck="false"
            aria-label=label
            placeholder=placeholder
            disabled=disabled
            prop:value=value
            on:input:target=move |e| run(on_input, e.target().value())
            on:change:target=move |e| run(on_change, e.target().value())
            on:keydown:target=move |e| {
                if e.key() == "Enter" {
                    let _ = e.target().blur();
                }
            }
        />
    }
}
