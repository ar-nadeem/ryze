use leptos::prelude::*;
use web_sys::HtmlInputElement;

use super::{Deck, Kind, State, menu::Menu, talk::TalkButton};
use crate::{
    api::Quality,
    ui::{icon, text},
};

const QUALITIES: [(Quality, &str, &str); 3] = [
    (Quality::Highest, "Highest", "Best picture"),
    (Quality::Balanced, "Balanced", "Less data"),
    (Quality::Low, "Low", "Weak Wi-Fi"),
];

const SPEEDS: [(u32, &str, &str); 6] =
    [(25, "0.25×", ""), (50, "0.5×", ""), (100, "1×", "Normal"), (150, "1.5×", ""), (200, "2×", ""), (400, "4×", "")];

#[component]
pub fn Bar(deck: Deck, actions: ViewFn) -> impl IntoView {
    let kind = Memo::new(move |_| deck.kind());
    let state = deck.remote.state;
    let running = move || deck.wants.get() && matches!(&*state.read(), State::Playing | State::Loading);
    let actions = StoredValue::new(actions);
    let glyph = move || match (running(), &*state.read()) {
        (true, _) => icon("pause"),
        (_, State::Ended) => icon("arrows-clockwise"),
        _ => icon("play"),
    };
    let words = move || {
        if running() { "Pause (space)" } else { "Play (space)" }
    };
    let nothing = move || kind.get().is_none() || matches!(&*state.read(), State::Idle | State::Failed(_));
    view! {
        <div class="player-bar" hidden=nothing>
            {move || kind.get().filter(|k| *k != Kind::Live).map(|kind| view! { <Timeline deck kind /> })}
            <div class="player-row">
                <button type="button" class="player-button" data-do="play" aria-label=words title=words on:click=move |_| deck.toggle()>
                    {glyph}
                </button>
                <Sound deck />
                <Position deck kind />
                {move || (kind.get() == Some(Kind::Live)).then(|| view! { <TalkButton deck /> })}
                <span class="player-gap"></span>
                {move || actions.with_value(|actions| actions.run())}
                {move || (kind.get() == Some(Kind::File)).then(|| view! { <Speed deck /> })}
                {move || (kind.get() == Some(Kind::Live)).then(|| view! { <Resolution deck /> })}
                <Corner deck />
            </div>
        </div>
    }
}

/// A slider moved with the mouse gives the keyboard back to the player.
fn let_go(event: web_sys::PointerEvent) {
    if let Some(slider) = event.current_target() {
        let slider: HtmlInputElement = wasm_bindgen::JsCast::unchecked_into(slider);
        // After the slider's own `change`.
        request_animation_frame(move || drop(slider.blur()));
    }
}

/// Where in the file, or when on the card.
#[component]
fn Position(deck: Deck, kind: Memo<Option<Kind>>) -> impl IntoView {
    let words = Memo::new(move |_| match kind.get() {
        Some(Kind::File) => {
            let length = |s: f64| text::length(s * 1000.0);
            format!("{} / {}", length(deck.remote.time.get()), length(deck.remote.duration.get()))
        }
        Some(Kind::Sd) => deck.remote.clock.get().map(text::time).unwrap_or_default(),
        _ => String::new(),
    });
    view! { <output class="player-time">{words}</output> }
}

#[component]
fn Sound(deck: Deck) -> impl IntoView {
    let sound = Memo::new(move |_| deck.sound());
    let silent = move || sound.get().1 || sound.get().0 == 0;
    let glyph = move || match sound.get() {
        (0, _) | (_, true) => icon("speaker-slash"),
        (1..50, _) => icon("speaker-low"),
        _ => icon("speaker-high"),
    };
    let label = move || match (deck.has_sound.get(), silent()) {
        (false, _) => "This video has no sound",
        (_, true) => "Sound on (M)",
        _ => "Mute (M)",
    };
    let toggle = move |_| {
        let (volume, muted) = sound.get_untracked();
        // Sound on at zero would still be silence.
        if muted || volume == 0 {
            deck.set_sound(if volume == 0 { 50 } else { volume }, false)
        } else {
            deck.set_sound(volume, true)
        }
    };
    let shown = move || if silent() { 0 } else { sound.get().0 };
    let read = |input: HtmlInputElement| input.value_as_number() as u32;
    view! {
        <div class="player-sound">
            <button type="button" class="player-button" data-do="mute" aria-label=label title=label disabled=move || !deck.has_sound.get() on:click=toggle>
                {glyph}
            </button>
            <input
                type="range"
                class="ui-slider"
                min="0"
                max="100"
                aria-label="Volume"
                disabled=move || !deck.has_sound.get()
                prop:value=move || shown().to_string()
                style=("--filled", move || format!("{}%", shown()))
                on:pointerup=let_go
                on:input:target=move |e| {
                    // Hear it while dragging; it is saved when let go.
                    if let Some(video) = deck.element() {
                        video.set_volume(f64::from(read(e.target())) / 100.0);
                        video.set_muted(false);
                    }
                }
                on:change:target=move |e| {
                    let volume = read(e.target());
                    deck.set_sound(volume, volume == 0);
                }
            />
        </div>
    }
}

#[component]
fn Resolution(deck: Deck) -> impl IntoView {
    let quality = Memo::new(move |_| {
        let mac = deck.mac().unwrap_or_default();
        let settings = deck.ctx.settings.read();
        settings.video.quality_by_camera.get(&mac).copied().unwrap_or(settings.video.quality)
    });
    let words = Signal::derive(move || {
        let quality = quality.get();
        QUALITIES.iter().find(|q| q.0 == quality).map_or("", |q| q.1).to_string()
    });
    let pick = move |quality: Quality| {
        if let Some(mac) = untrack(|| deck.mac()) {
            deck.ctx.save_settings(|s| {
                s.video.quality_by_camera.insert(mac, quality);
            });
        }
    };
    view! { <Menu label="Resolution" shows=words choices=QUALITIES.to_vec() value=quality on_pick=pick /> }
}

#[component]
fn Speed(deck: Deck) -> impl IntoView {
    let percent = Memo::new(move |_| (deck.speed.get() * 100.0).round() as u32);
    let words = Signal::derive(move || {
        let percent = percent.get();
        SPEEDS.iter().find(|s| s.0 == percent).map_or("", |s| s.1).to_string()
    });
    let pick = move |percent: u32| deck.speed.set(f64::from(percent) / 100.0);
    view! { <Menu label="Speed" shows=words choices=SPEEDS.to_vec() value=percent on_pick=pick /> }
}

/// Picture in picture, and full screen.
#[component]
fn Corner(deck: Deck) -> impl IntoView {
    let full = RwSignal::new(false);
    let watch = window_event_listener(leptos::ev::Custom::<web_sys::Event>::new("fullscreenchange"), move |_| {
        full.set(document().fullscreen_element().is_some_and(|e| e.tag_name() != "HTML"));
    });
    on_cleanup(move || watch.remove());
    let label = move || {
        if full.get() { "Leave full screen (F)" } else { "Full screen (F)" }
    };
    view! {
        <button type="button" class="player-button" data-do="pip" aria-label="Picture in picture" title="Picture in picture" on:click=move |_| deck.to_small()>
            {icon("picture-in-picture")}
        </button>
        <button type="button" class="player-button" data-do="full" aria-label=label title=label on:click=move |_| deck.fullscreen()>
            {move || icon(if full.get() { "arrows-in" } else { "arrows-out" })}
        </button>
    }
}

/// Drag to go anywhere: in the file, or in the given part of the day.
#[component]
fn Timeline(deck: Deck, kind: Kind) -> impl IntoView {
    let span = Memo::new(move |_| match kind {
        Kind::File => (0.0, deck.remote.duration.get()),
        _ => deck.range.get().unwrap_or_default(),
    });
    // Where the handle is held, while it is.
    let held = RwSignal::new(None::<f64>);
    let at = Memo::new(move |_| {
        let (from, to) = span.get();
        let playing = match kind {
            Kind::File => deck.remote.time.get(),
            _ => deck.remote.clock.get().unwrap_or(from),
        };
        held.get().unwrap_or(playing).clamp(from, to.max(from))
    });
    let part = move |value: f64| {
        let (from, to) = span.get();
        if to > from { ((value - from) / (to - from) * 100.0).clamp(0.0, 100.0) } else { 0.0 }
    };
    let words = move |value: f64| match kind {
        Kind::File => text::length(value * 1000.0),
        _ => text::time(value),
    };
    let hover = RwSignal::new(None::<f64>);
    let over = move |event: web_sys::PointerEvent| {
        let Some(track) = event.current_target() else {
            return;
        };
        let track: HtmlInputElement = wasm_bindgen::JsCast::unchecked_into(track);
        let (from, to) = span.get_untracked();
        let share = f64::from(event.offset_x()) / f64::from(track.offset_width().max(1));
        hover.set(Some(from + (to - from) * share.clamp(0.0, 1.0)));
    };
    let bubble = move || {
        held.get().or(hover.get()).map(|value| {
            view! { <output style:left=format!("{}%", part(value))>{words(value)}</output> }
        })
    };
    let drag = move |input: HtmlInputElement| {
        let value = input.value_as_number();
        held.set(Some(value));
        // A file can follow along, one picture at a time.
        if kind == Kind::File && deck.element().is_some_and(|video| !video.seeking()) {
            deck.seek(value);
        }
    };
    view! {
        <div class="player-line" hidden=move || span.get().1 <= span.get().0>
            {bubble}
            <input
                type="range"
                class="ui-slider"
                aria-label="Position"
                aria-valuetext=move || words(at.get())
                min=move || span.get().0
                max=move || span.get().1
                step=if kind == Kind::File { "0.05" } else { "1000" }
                prop:value=move || at.get().to_string()
                style=("--filled", move || format!("{}%", part(at.get())))
                on:pointermove=over
                on:pointerup=let_go
                on:pointerleave=move |_| hover.set(None)
                on:input:target=move |e| drag(e.target())
                on:change:target=move |e| {
                    deck.seek(e.target().value_as_number());
                    held.set(None);
                }
            />
        </div>
    }
}
