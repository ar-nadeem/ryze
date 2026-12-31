use leptos::{prelude::*, task::spawn_local};
use web_sys::{Element, PointerEvent};

use super::Deck;
use crate::{
    api::{StartTalk, StopTalk, Talking, ToastKind},
    dom::now,
    tauri::{invoke, listen},
    ui::{flag, icon},
};
use wasm_bindgen::JsCast;

#[derive(Clone, Copy, PartialEq)]
enum Talk {
    Off,
    /// Pressed; the camera is getting ready to listen.
    Opening,
    On,
}

/// Hold to speak through the camera.
#[component]
pub fn TalkButton(deck: Deck) -> impl IntoView {
    let ctx = deck.ctx;
    let talk = RwSignal::new(Talk::Off);
    let level = RwSignal::new(0.0);
    let pressed = StoredValue::new(None::<f64>);
    Effect::new(move |_| deck.talking.set(talk.get() != Talk::Off));

    let start = move || {
        if talk.get_untracked() != Talk::Off {
            return;
        }
        let Some(mac) = untrack(|| deck.mac()) else {
            return;
        };
        pressed.set_value(Some(now()));
        level.set(0.0);
        talk.set(Talk::Opening);
        spawn_local(async move {
            let opened = invoke(StartTalk { mac }).await;
            let held = pressed.try_get_value().flatten().is_some();
            match opened {
                Ok(()) if held => talk.set(Talk::On),
                // Let go before it was ready.
                Ok(()) => {
                    let _ = invoke(StopTalk {}).await;
                    talk.try_set(Talk::Off);
                }
                Err(error) => {
                    pressed.try_set_value(None);
                    talk.try_set(Talk::Off);
                    ctx.toast(ToastKind::Error, "Couldn’t talk through this camera", error, None);
                }
            }
        });
    };
    let stop = move || {
        let Some(since) = pressed.try_update_value(Option::take).flatten() else {
            return;
        };
        if now() - since < 350.0 {
            ctx.toast(ToastKind::Ok, "Hold the button while you speak", "", None);
        }
        if talk.get_untracked() == Talk::On {
            talk.set(Talk::Off);
            ctx.send(StopTalk {}, "Couldn’t stop talking");
        }
    };
    listen::<Talking>(move |news| {
        match news.level {
            Some(now) => level.set(now.clamp(0.0, 1.0)),
            None => {
                // Ended by itself: the camera hung up, or the microphone is gone.
                let was_on = talk.get_untracked() == Talk::On;
                pressed.set_value(None);
                talk.set(Talk::Off);
                if let Some(error) = news.error.filter(|_| was_on) {
                    ctx.toast(ToastKind::Error, "Talking stopped", error, None);
                }
            }
        }
    });
    let on = StoredValue::new(false);
    Effect::new(move |_| on.set_value(talk.get() != Talk::Off));
    on_cleanup(move || {
        if on.try_get_value() == Some(true) {
            spawn_local(async {
                let _ = invoke(StopTalk {}).await;
            });
        }
    });

    let words = move || match talk.get() {
        Talk::Off => "Hold to talk",
        Talk::Opening => "Connecting…",
        Talk::On => "Speak now",
    };
    view! {
        <button
            type="button"
            class="player-talk"
            class:on=move || talk.get() == Talk::On
            class:opening=move || talk.get() == Talk::Opening
            aria-pressed=move || flag(talk.get() != Talk::Off)
            aria-label="Hold to talk"
            title="Hold to talk"
            style=("--level", move || level.get().to_string())
            on:pointerdown=move |event: PointerEvent| {
                // Keeps the release ours, wherever the mouse is by then.
                if let Some(button) = event.current_target() {
                    let _ = button.unchecked_into::<Element>().set_pointer_capture(event.pointer_id());
                }
                start();
            }
            on:pointerup=move |_| stop()
            on:pointercancel=move |_| stop()
            on:blur=move |_| stop()
            on:contextmenu=move |event| event.prevent_default()
            on:keydown=move |event| {
                if matches!(event.key().as_str(), " " | "Enter") {
                    event.prevent_default();
                    if !event.repeat() {
                        start();
                    }
                }
            }
            on:keyup=move |event| {
                if matches!(event.key().as_str(), " " | "Enter") {
                    stop();
                }
            }
        >
            {icon("microphone")}
            <span>{words}</span>
        </button>
    }
}
