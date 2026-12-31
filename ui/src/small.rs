//! What the small window shows: one video and nothing else. Its few buttons
//! come with the mouse. The page is the same as the main window's, with
//! `#small` behind its address.

use leptos::{ev, prelude::*, task::spawn_local};
use web_sys::{MouseEvent, PointerEvent};

use crate::{
    api::{CloseSmall, DragSmall, FitSmall, SettingsChanged, Showing, SmallChanged, SmallShowing},
    ctx::Ctx,
    dom::Timer,
    live::hosting,
    player::{Player, Remote, Source, State},
    tauri::{invoke, listen},
    ui::icon,
};

pub fn is_here() -> bool {
    window().location().hash().is_ok_and(|hash| hash == "#small")
}

#[component]
pub fn Small() -> impl IntoView {
    let ctx = Ctx::provide();
    let showing = RwSignal::new(None::<Showing>);
    let show = move |next: Showing| {
        // The camera whose single pictures stand in when its video can't play.
        ctx.wanted.set(match &next.source {
            Source::Live { mac } => Some(mac.clone()),
            _ => None,
        });
        showing.set(Some(next));
    };
    listen::<SettingsChanged>(move |next| ctx.receive_settings(next));
    listen::<SmallChanged>(show);
    spawn_local(async move {
        // First, or the sound would begin with the wrong volume.
        ctx.load_settings().await;
        if let Ok(Some(first)) = invoke(SmallShowing {}).await {
            show(first);
        }
    });
    move || showing.get().map(|showing| view! { <Picture showing /> })
}

#[component]
fn Picture(showing: Showing) -> impl IntoView {
    let ctx = Ctx::get();
    let remote = Remote::new();
    let live = matches!(showing.source, Source::Live { .. });
    let sd = matches!(showing.source, Source::Sd { .. });
    let source = match (showing.source.clone(), showing.at) {
        (Source::Sd { mac, .. }, Some(start)) => Source::Sd { mac, start },
        (source, _) => source,
    };
    // A file starts at its beginning, so go on from there once it has begun.
    let resume = StoredValue::new(showing.at.filter(|_| !live && !sd));
    let muted = StoredValue::new(showing.muted && matches!(source, Source::File { .. }));
    Effect::new(move |_| {
        if muted.get_value() {
            muted.set_value(false);
            remote.toggle_sound();
        }
        if remote.duration.get() > 0.0
            && let Some(at) = resume.try_update_value(Option::take).flatten()
        {
            remote.seek(at);
        }
    });

    let leave = move |back: bool| {
        let at = if live {
            None
        } else if sd {
            remote.clock.get_untracked()
        } else {
            // Not there yet? Then it is still where it was.
            resume.get_value().or(Some(remote.time.get_untracked()))
        };
        spawn_local(async move {
            let _ = invoke(CloseSmall { at, back }).await;
        });
    };

    // The buttons go when the mouse rests.
    let awake = RwSignal::new(false);
    let resting = StoredValue::new_local(None::<Timer>);
    let wake = move || {
        awake.set(true);
        resting.set_value(Timer::start(2000, move || {
            awake.try_set(false);
        }));
    };

    // The whole picture is the handle of the window.
    let held = StoredValue::new(None::<(i32, i32)>);
    let down = move |event: PointerEvent| {
        // A Mac tells a window in the background nothing of the mouse until then.
        wake();
        held.set_value((event.button() == 0).then(|| (event.screen_x(), event.screen_y())));
    };
    let moved = move |event: PointerEvent| {
        wake();
        let far = |(x, y): (i32, i32)| (event.screen_x() - x).abs() + (event.screen_y() - y).abs() > 3;
        if event.buttons() == 1 && held.get_value().is_some_and(far) {
            held.set_value(None);
            spawn_local(async move {
                let _ = invoke(DragSmall {}).await;
            });
        }
    };

    let size = move || {
        let read = |value: Result<wasm_bindgen::JsValue, _>| value.ok().and_then(|v| v.as_f64()).unwrap_or(0.0);
        (read(window().inner_width()), read(window().inner_height()))
    };
    let before = StoredValue::new(size());
    let settling = StoredValue::new_local(None::<Timer>);
    let resized = window_event_listener(ev::resize, move |_| {
        settling.set_value(Timer::start(250, move || {
            let (width, height) = before.get_value();
            before.set_value(size());
            spawn_local(async move {
                let _ = invoke(FitSmall { width, height }).await;
            });
        }));
    });
    let keys = window_event_listener(ev::keydown, move |event| {
        if event.key() == "Escape" {
            leave(false);
        }
    });
    on_cleanup(move || {
        resized.remove();
        keys.remove();
    });

    let running = move || matches!(&*remote.state.read(), State::Playing | State::Loading);
    let sound = move || if remote.silent.get() { "Sound on (M)" } else { "Mute (M)" };
    let no_focus = |event: MouseEvent| event.prevent_default();
    let title = showing.title.clone();
    view! {
        <main class="pip" class:awake=awake aria-label=title on:pointerleave=move |_| awake.set(false) on:contextmenu=no_focus>
            {live.then(|| view! { <img alt="" hidden use:hosting=ctx.stage().detail.clone() /> })}
            <Player source=Signal::derive(move || Some(source.clone())) remote />
            <div class="pip-cover" on:pointerdown=down on:pointermove=moved on:dblclick=move |_| leave(true)></div>
            <div class="pip-corner" on:mousedown=no_focus on:pointermove=move |_| wake()>
                <button type="button" class="pip-button" data-do="back" aria-label="Back to Ryze" title="Back to Ryze" on:click=move |_| leave(true)>
                    {icon("arrow-square-out")}
                </button>
                <button type="button" class="pip-button" data-do="close" aria-label="Close" title="Close (Esc)" on:click=move |_| leave(false)>
                    {icon("x")}
                </button>
            </div>
            <div class="pip-foot" on:mousedown=no_focus on:pointermove=move |_| wake()>
                {(!live)
                    .then(|| {
                        view! {
                            <button
                                type="button"
                                class="pip-button"
                                data-do="play"
                                aria-label=move || if running() { "Pause" } else { "Play" }
                                on:click=move |_| if running() { remote.pause() } else { remote.play() }
                            >
                                {move || icon(if running() { "pause" } else { "play" })}
                            </button>
                        }
                    })}
                <button type="button" class="pip-button" data-do="mute" aria-label=sound title=sound on:click=move |_| remote.toggle_sound()>
                    {move || icon(if remote.silent.get() { "speaker-slash" } else { "speaker-high" })}
                </button>
            </div>
        </main>
    }
}
