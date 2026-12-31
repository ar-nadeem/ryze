//! The day as a strip: what was recorded, where playback is, and the part to
//! save. Wheel or pinch zooms, sideways moves, click or drag plays.

use leptos::{ev, html, prelude::*};
use web_sys::Element;

use super::Sd;
use crate::{
    day::{MINUTE, SECOND, Window, aimed, clock, duration, recorded_at},
    dom,
    ui::*,
};

/// Room for a label like "12:00 PM".
const LABEL: f64 = 84.0;
/// A recording can be missed by this many pixels.
const REACH: f64 = 4.0;

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    /// The moment to play from.
    Head,
    /// An end of the part to save.
    Edge { end: bool },
}

fn percent(place: f64) -> String {
    format!("{:.4}%", place * 100.0)
}

/// How far along this element the pointer is, from 0 to 1.
fn along(node: &Element, x: i32) -> f64 {
    let rect = node.get_bounding_client_rect();
    ((f64::from(x) - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0)
}

#[component]
pub fn Timeline(sd: Sd) -> impl IntoView {
    let track = NodeRef::<html::Div>::new();
    let width = RwSignal::new(900.0);
    dom::on_resize(track, move |element| {
        let now = f64::from(element.client_width());
        if now > 0.0 && width.get_untracked() != now {
            width.set(now);
        }
    });
    let drag = RwSignal::new(None::<Drag>);
    let pointer = RwSignal::new(None::<f64>);
    let time_at = move |x: i32| track.get_untracked().map(|node| sd.window.get_untracked().at(along(&node, x)));

    let aim = move |at: f64| {
        let reach = REACH * sd.window.get_untracked().span / width.get_untracked();
        sd.clips.with_untracked(|clips| aimed(clips, at, reach))
    };

    let down = move |event: ev::PointerEvent, what: Drag| {
        if event.button() != 0 {
            return;
        }
        event.stop_propagation();
        if let Some(track) = track.get_untracked() {
            let _ = track.set_pointer_capture(event.pointer_id());
        }
        drag.set(Some(what));
        pointer.set(time_at(event.client_x()));
    };
    let moved = move |event: ev::PointerEvent| {
        let at = time_at(event.client_x());
        pointer.set(at);
        if let (Some(Drag::Edge { end }), Some(at)) = (drag.get_untracked(), at) {
            // The two ends can't cross.
            sd.part.update(|part| match end {
                true => part.end = Some(at.max(part.start.map_or(at, |start| start + SECOND))),
                false => part.start = Some(at.min(part.end.map_or(at, |end| end - SECOND))),
            });
        }
    };
    let up = move |event: ev::PointerEvent| {
        if let (Some(Drag::Head), Some(at)) = (drag.get_untracked(), time_at(event.client_x())) {
            sd.seek(aim(at), true);
        }
        drag.set(None);
        if event.pointer_type() != "mouse" {
            pointer.set(None);
        }
    };
    let wheel = move |event: ev::WheelEvent| {
        event.prevent_default();
        let day = sd.day.get_untracked();
        let (x, y) = (event.delta_x(), event.delta_y());
        // A wheel that counts lines rather than pixels.
        let unit = if event.delta_mode() == 0 { 1.0 } else { 33.0 };
        if x.abs() > y.abs() || event.shift_key() {
            let by = (if x == 0.0 { y } else { x }) * unit / width.get_untracked();
            return sd.window.update(|w| *w = w.moved(by * w.span, day));
        }
        let Some(around) = time_at(event.client_x()) else { return };
        let factor = 2_f64.powf((-y * unit / 200.0).clamp(-1.5, 1.5));
        sd.window.update(|w| *w = w.zoomed(factor, around, day));
    };

    let left = move |ts: f64| percent(sd.window.get().place(ts));
    let ticks = move || {
        let (window, day) = (sd.window.get(), sd.day.get());
        let room = width.get();
        let tick = |ts: f64| {
            let place = window.place(ts);
            // At the right edge there is no room for words.
            let words = (place < 1.0 - LABEL / room).then(|| clock(ts));
            view! { <span style:left=percent(place)>{words}</span> }
        };
        window.ticks(day, room / LABEL).into_iter().map(tick).collect_view()
    };
    let shown = move || match drag.get() {
        Some(Drag::Head) => pointer.get().unwrap_or_else(|| sd.head.get()),
        _ => sd.head.get(),
    };
    let tip = move || {
        let at = pointer.get()?;
        let gap = !sd.clips.with(|clips| recorded_at(clips, aim(at)));
        let place = sd.window.get().place(at);
        let words = if gap { format!("{}, not recorded", clock(at)) } else { text::time(aim(at)) };
        let side = if place < 0.1 {
            "start"
        } else if place > 0.9 {
            "end"
        } else {
            ""
        };
        Some(view! {
            <i class="sdcard-pointer" class:gap=gap style:left=percent(place) data-side=side>
                <span>{words}</span>
            </i>
        })
    };
    let spoken = move || {
        let head = sd.head.get();
        let gap = if sd.clips.with(|clips| recorded_at(clips, head)) { "" } else { ", not recorded" };
        format!("{}{gap}", text::time(head))
    };
    let edge = move |end: bool| {
        let at = move || if end { sd.part.get().end } else { sd.part.get().start };
        move || {
            at().map(|_| {
                view! {
                    <b
                        class="sdcard-edge"
                        class:end=end
                        style:left=move || left(at().unwrap_or_default())
                        on:pointerdown=move |event| down(event, Drag::Edge { end })
                    ></b>
                }
            })
        }
    };
    let part = move || {
        sd.part.get().both().map(|(start, end)| {
            let window = sd.window.get();
            view! {
                <i class="sdcard-range" style:left=percent(window.place(start)) style:width=percent((end - start) / window.span)></i>
            }
        })
    };
    let now = move || {
        let (day, now) = (sd.day.get(), js_sys::Date::now());
        day.contains(now).then(|| view! { <i class="sdcard-later" style:left=left(now)></i> })
    };

    let zoom = move |factor: f64| {
        let day = sd.day.get_untracked();
        let head = sd.head.get_untracked();
        sd.window.update(|w| *w = w.zoomed(factor, head, day).showing(head, day));
    };
    let whole = Memo::new(move |_| sd.window.get() == Window::whole(sd.day.get()));
    let closest = Memo::new(move |_| sd.window.get().closest());

    view! {
        <div class="sdcard-line">
            <div
                class="sdcard-track"
                id="sdcard-track"
                class:dragging=move || drag.get().is_some()
                node_ref=track
                role="slider"
                tabindex="0"
                aria-label="Time of day. Arrow keys move by 10 seconds, with Shift by a minute."
                aria-valuemin="0"
                aria-valuemax=move || (sd.day.get().length() / SECOND) as u32
                aria-valuenow=move || ((sd.head.get() - sd.day.get().start) / SECOND) as u32
                aria-valuetext=spoken
                on:pointerdown=move |event| down(event, Drag::Head)
                on:pointermove=moved
                on:pointerup=up
                on:pointercancel=move |_| drag.set(None)
                on:pointerleave=move |_| {
                    if drag.get_untracked().is_none() {
                        pointer.set(None);
                    }
                }
                on:wheel=wheel
            >
                <div class="sdcard-ticks" aria-hidden="true">{ticks}</div>
                <div class="sdcard-strip">
                    <Recorded sd window=sd.window />
                    {now}
                </div>
                {part}
                {edge(false)}
                {edge(true)}
                <i class="sdcard-head" style:left=move || left(shown())></i>
                {tip}
            </div>
            <div class="sdcard-under">
                <Overview sd whole />
                <p role="status">{move || sd.hint.get()}</p>
                <div class="sdcard-zoom" role="group" aria-label="Zoom">
                    <Button small=true look=Look::Ghost disabled=whole attr:id="sdcard-whole" on:click=move |_| sd.window.set(Window::whole(sd.day.get_untracked()))>
                        "Whole day"
                    </Button>
                    <IconButton icon="minus" label="Zoom out (-)" disabled=whole attr:id="sdcard-out" on:click=move |_| zoom(0.5) />
                    <output>{move || duration((sd.window.get().span / MINUTE).round() * MINUTE)}</output>
                    <IconButton icon="plus" label="Zoom in (+)" disabled=closest attr:id="sdcard-in" on:click=move |_| zoom(2.0) />
                </div>
            </div>
        </div>
    }
}

/// The recorded stretches. Zooming only moves and widens the layer they are in.
#[component]
fn Recorded(sd: Sd, #[prop(into)] window: Signal<Window>) -> impl IntoView {
    let clips = move || {
        let day = sd.day.get_untracked();
        let clip = |c: &crate::api::SdClip| {
            let (start, end) = (c.start.max(day.start), c.end.min(day.end));
            let (left, width) = ((start - day.start) / day.length(), (end - start) / day.length());
            (width > 0.0).then(|| view! { <i style:left=percent(left) style:width=percent(width)></i> })
        };
        sd.clips.with(|clips| clips.iter().map(clip).collect_view())
    };
    view! {
        <div
            class="sdcard-recorded"
            style:left=move || percent(window.get().place(sd.day.get().start))
            style:width=move || percent(sd.day.get().length() / window.get().span)
        >
            {clips}
        </div>
    }
}

/// The whole day, small, with a frame around what the timeline shows. Drag the
/// frame to move.
#[component]
fn Overview(sd: Sd, whole: Memo<bool>) -> impl IntoView {
    let node = NodeRef::<html::Div>::new();
    let held = StoredValue::new(None::<f64>);
    let day = move || sd.day.get_untracked();
    let time = move |x: i32| node.get_untracked().map(|n| Window::whole(day()).at(along(&n, x)));
    let down = move |event: ev::PointerEvent| {
        let Some(at) = time(event.client_x()).filter(|_| event.button() == 0) else { return };
        if let Some(node) = node.get_untracked() {
            let _ = node.set_pointer_capture(event.pointer_id());
        }
        let window = sd.window.get_untracked();
        // Outside the frame: it jumps there first.
        let inside = (0.0..=1.0).contains(&window.place(at));
        let grip = if inside { at - window.from } else { window.span / 2.0 };
        held.set_value(Some(grip));
        sd.window.set(window.moved(at - grip - window.from, day()));
    };
    let moved = move |event: ev::PointerEvent| {
        if let Some((grip, at)) = held.get_value().zip(time(event.client_x())) {
            sd.window.update(|w| *w = w.moved(at - grip - w.from, day()));
        }
    };
    let whole_day = Signal::derive(move || Window::whole(sd.day.get()));
    let frame = move || {
        let (all, window) = (whole_day.get(), sd.window.get());
        (percent(all.place(window.from)), percent(window.span / all.span))
    };
    view! {
        <div
            class="sdcard-overview"
            class:off=whole
            aria-hidden="true"
            node_ref=node
            on:pointerdown=down
            on:pointermove=moved
            on:pointerup=move |_| held.set_value(None)
            on:pointercancel=move |_| held.set_value(None)
        >
            <Recorded sd window=whole_day />
            <i class="sdcard-window" style:left=move || frame().0 style:width=move || frame().1></i>
        </div>
    }
}
