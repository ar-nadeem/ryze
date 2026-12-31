//! Choosing a part of a video to save as a clip, under the player.

use leptos::{html, prelude::*};
use wasm_bindgen::JsCast;
use web_sys::{HtmlElement, HtmlVideoElement, KeyboardEvent, PointerEvent};

use super::{
    Shelf,
    model::{exact, trim_to},
};
use crate::{player::Remote, ui::*};

/// Which part of the line the pointer holds.
#[derive(Clone, Copy, PartialEq)]
enum Grip {
    Head,
    Start,
    End,
}

/// The selection, and the video it is about.
#[derive(Clone, Copy)]
pub struct Trim {
    pub part: RwSignal<Option<(f64, f64)>>,
    remote: Remote,
    /// The element the player is in.
    around: NodeRef<html::Div>,
    /// Where to go once the last seek is done. Only the newest counts.
    goal: StoredValue<Option<f64>>,
}

impl Trim {
    pub fn new(remote: Remote, around: NodeRef<html::Div>) -> Self {
        Self { part: RwSignal::new(None), remote, around, goal: StoredValue::new(None) }
    }

    pub fn video(self) -> Option<HtmlVideoElement> {
        self.around.try_get_untracked().flatten()?.query_selector("video").ok()??.dyn_into().ok()
    }

    fn length(self) -> f64 {
        self.remote.duration.get_untracked()
    }

    fn at(self) -> f64 {
        self.goal.get_value().unwrap_or_else(|| self.video().map_or(0.0, |v| v.current_time()))
    }

    pub fn on(self) -> bool {
        self.part.read_untracked().is_some()
    }

    pub fn possible(self) -> bool {
        self.remote.duration.get() >= 1.0
    }

    pub fn start(self) {
        let length = self.length();
        if length < 1.0 || self.on() {
            return;
        }
        // From the picture that is showing, and short enough to be handled.
        let part = (length * 0.25).clamp(1.0, 30.0).min(length);
        let from = self.at().min(length - part);
        self.part.set(Some((from, from + part)));
        self.goal.set_value(Some(from));
        self.remote.pause();
    }

    pub fn stop(self) {
        self.goal.set_value(None);
        self.part.set(None);
    }

    /// The start or the end goes to where the video is.
    pub fn mark(self, start: bool) {
        let (at, length) = (self.at(), self.length());
        self.part.update(|t| *t = t.map(|t| trim_to(t, start, at, length)));
    }

    /// Moves an edge and shows the picture there.
    fn set(self, start: bool, to: f64) {
        let length = self.length();
        self.part.update(|t| *t = t.map(|t| trim_to(t, start, to, length)));
        if let Some((from, end)) = self.part.get_untracked() {
            self.goal.set_value(Some(if start { from } else { end.min(length - 0.05) }));
        }
    }
}

#[component]
pub fn TrimBar(trim: Trim, #[prop(into)] on_save: Callback<(f64, f64)>) -> impl IntoView {
    let shelf = Shelf::get();
    let line = NodeRef::<html::Div>::new();
    let grip = StoredValue::new(None::<Grip>);
    let part = move || trim.part.get().unwrap_or_default();
    let share = move |seconds: f64| {
        let length = trim.remote.duration.get();
        format!("{:.4}%", if length > 0.0 { (seconds / length * 100.0).clamp(0.0, 100.0) } else { 0.0 })
    };

    // Runs with every frame while this is open: the video has to stop at the
    // end of the part exactly, and its own events come only four times a second.
    let ran = StoredValue::new(false);
    each_frame(move || {
        let Some(video) = trim.video() else { return };
        if let Some(goal) = trim.goal.get_value() {
            if !video.seeking() {
                trim.goal.set_value(None);
                trim.remote.seek(goal);
            }
        } else if let Some((from, to)) = trim.part.get_untracked() {
            let (at, running) = (video.current_time(), !video.paused() && !video.ended());
            let outside = at >= to - 0.03 || at < from - 0.1;
            if running && !ran.get_value() && outside {
                trim.goal.set_value(Some(from));
            } else if running && at >= to {
                trim.remote.pause();
            }
            ran.set_value(running);
        }
        let length = trim.length();
        if let Some(line) = line.get_untracked().filter(|_| length > 0.0) {
            let _ =
                HtmlElement::style(&line).set_property("--at", &format!("{:.5}", (trim.at() / length).clamp(0.0, 1.0)));
        }
    });

    let drag = move |x: i32| {
        let (Some(grip), Some(line)) = (grip.get_value(), line.get_untracked()) else { return };
        let area = line.get_bounding_client_rect();
        let to = ((f64::from(x) - area.x()) / area.width().max(1.0)).clamp(0.0, 1.0) * trim.length();
        match grip {
            Grip::Head => trim.goal.set_value(Some(to.min(trim.length() - 0.05))),
            edge => trim.set(edge == Grip::Start, to),
        }
    };
    let grab = move |event: PointerEvent, what: Grip| {
        if event.button() != 0 {
            return;
        }
        event.stop_propagation();
        if let Some(line) = line.get_untracked() {
            let _ = line.set_pointer_capture(event.pointer_id());
        }
        grip.set_value(Some(what));
        trim.remote.pause();
        drag(event.client_x());
    };
    let handle = move |start: bool| {
        let value = move || if start { part().0 } else { part().1 };
        let on_key = move |event: KeyboardEvent| {
            let step = if event.shift_key() { 1.0 } else { 0.1 };
            let by = match event.key().as_str() {
                "ArrowLeft" | "ArrowDown" => -step,
                "ArrowRight" | "ArrowUp" => step,
                "PageDown" => -10.0,
                "PageUp" => 10.0,
                _ => return,
            };
            event.prevent_default();
            event.stop_propagation();
            trim.set(start, untrack(value) + by);
        };
        view! {
            <div
                class="library-handle"
                class:end=!start
                role="slider"
                tabindex="0"
                id=if start { "library-from" } else { "library-to" }
                aria-label=if start { "Start of the clip" } else { "End of the clip" }
                aria-valuemin="0"
                aria-valuemax=move || format!("{:.1}", trim.remote.duration.get())
                aria-valuenow=move || format!("{:.1}", value())
                aria-valuetext=move || exact(value())
                style:left=move || share(value())
                on:pointerdown=move |e| grab(e, if start { Grip::Start } else { Grip::End })
                on:keydown=on_key
            ></div>
        }
    };
    view! {
        <div class="library-trim" role="group" aria-label="Trim">
            <div
                class="library-line"
                node_ref=line
                on:pointerdown=move |e| grab(e, Grip::Head)
                on:pointermove=move |e| drag(e.client_x())
                on:pointerup=move |_| grip.set_value(None)
                on:lostpointercapture=move |_| grip.set_value(None)
            >
                <div class="library-part" style:left=move || share(part().0) style:width=move || share(part().1 - part().0)></div>
                <i class="library-now"></i>
                {handle(true)}
                {handle(false)}
            </div>
            <div class="library-buttons">
                <button type="button" class="library-mark" title="Start at this picture (I)" on:click=move |_| trim.mark(true)>
                    <span>"Start here"</span>
                    <b>{move || exact(part().0)}</b>
                </button>
                <button type="button" class="library-mark" title="End at this picture (O)" on:click=move |_| trim.mark(false)>
                    <span>"End here"</span>
                    <b>{move || exact(part().1)}</b>
                </button>
                <p id="library-long">{move || format!("{} long", exact(part().1 - part().0))}</p>
                <Button look=Look::Ghost disabled=shelf.exporting on:click=move |_| trim.stop()>"Cancel"</Button>
                <Button
                    look=Look::Primary
                    icon="download-simple"
                    busy=shelf.exporting
                    attr:id="library-export"
                    on:click=move |_| on_save.run(untrack(part))
                >
                    {move || if shelf.exporting.get() { "Saving…" } else { "Save clip" }}
                </Button>
            </div>
        </div>
    }
}

/// Runs before every frame, for as long as the current component is there.
fn each_frame(run: impl Fn() + Copy + 'static) {
    let alive = StoredValue::new(true);
    fn next(alive: StoredValue<bool>, run: impl Fn() + Copy + 'static) {
        request_animation_frame(move || {
            if alive.try_get_value() == Some(true) {
                run();
                next(alive, run);
            }
        });
    }
    next(alive, run);
}
