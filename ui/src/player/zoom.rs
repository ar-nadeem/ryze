//! Zooming into the picture: the wheel or a pinch zooms where the mouse is,
//! dragging moves, and a small map in the corner shows which part is on screen.

use leptos::{ev, html, prelude::*};
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement};

use super::{Deck, Kind, State};
use crate::{
    live::{Surface, hosting},
    ui::icon,
};

const CLOSEST: f64 = 8.0;
/// Movement, in pixels, that makes a press a drag.
const DRAG_FROM: f64 = 4.0;
/// How wide the picture in the map is drawn, for sharp screens too.
const MAP: u32 = 320;
/// How often the map gets a new picture.
const MAP_EVERY: std::time::Duration = std::time::Duration::from_millis(400);

/// How large the picture is, and where its top left corner is, measured in
/// frames. So nothing changes when the player gets another size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    scale: f64,
    x: f64,
    y: f64,
}

impl Look {
    pub const WHOLE: Self = Self { scale: 1.0, x: 0.0, y: 0.0 };

    fn zoomed(self) -> bool {
        self.scale > 1.0
    }

    /// Never shows anything beside the picture.
    fn kept(self) -> Self {
        let keep = |at: f64| at.clamp(1.0 - self.scale, 0.0);
        Self { x: keep(self.x), y: keep(self.y), ..self }
    }

    /// Closer by this factor, while the point under the mouse stays there.
    fn closer(self, factor: f64, (x, y): (f64, f64)) -> Self {
        let scale = (self.scale * factor).clamp(1.0, CLOSEST);
        // Almost all of it is all of it.
        if scale < 1.02 {
            return Self::WHOLE;
        }
        let by = scale / self.scale;
        Self { scale, x: x - (x - self.x) * by, y: y - (y - self.y) * by }.kept()
    }

    fn moved(self, x: f64, y: f64) -> Self {
        Self { x: self.x + x, y: self.y + y, ..self }.kept()
    }

    /// Puts this point of the picture in the middle.
    fn around(self, (x, y): (f64, f64)) -> Self {
        Self { x: 0.5 - x * self.scale, y: 0.5 - y * self.scale, ..self }.kept()
    }

    /// The part on screen: left, top, and its size.
    fn part(self) -> (f64, f64, f64) {
        (-self.x / self.scale, -self.y / self.scale, 1.0 / self.scale)
    }
}

/// A pressed mouse button, which may become a drag.
#[derive(Clone, Copy)]
struct Press {
    from: (f64, f64),
    look: Look,
}

#[derive(Clone, Copy)]
pub struct Zoom {
    look: RwSignal<Look>,
    press: StoredValue<Option<Press>>,
    dragging: RwSignal<bool>,
    /// The click that ends a drag means nothing.
    dragged: StoredValue<bool>,
}

impl Zoom {
    pub fn new() -> Self {
        Self {
            look: RwSignal::new(Look::WHOLE),
            press: StoredValue::new(None),
            dragging: RwSignal::new(false),
            dragged: StoredValue::new(false),
        }
    }

    pub fn zoomed(self) -> bool {
        self.look.read().zoomed()
    }

    pub fn dragging(self) -> bool {
        self.dragging.get()
    }

    pub fn reset(self) {
        if self.look.get_untracked().zoomed() {
            self.look.set(Look::WHOLE);
        }
        self.press.set_value(None);
        self.dragging.set(false);
    }

    /// From the keyboard, which points at the middle.
    pub fn step(self, closer: bool) {
        self.look.update(|l| *l = l.closer(if closer { 1.5 } else { 1.0 / 1.5 }, (0.5, 0.5)));
    }

    /// True once after a drag.
    pub fn was_drag(self) -> bool {
        self.dragged.try_update_value(std::mem::take).unwrap_or_default()
    }

    pub fn wheel(self, deck: Deck, event: &ev::WheelEvent) {
        let on_bar = event
            .target()
            .and_then(|t| t.dyn_into::<Element>().ok())
            .is_some_and(|e| e.closest(".player-bar").ok().flatten().is_some());
        let nothing = deck.kind_now().is_none() || matches!(&*deck.remote.state.read_untracked(), State::Failed(_));
        let Some(root) = deck.root.get_untracked().filter(|_| !on_bar && !nothing) else { return };
        let look = self.look.get_untracked();
        // A wheel that counts lines rather than pixels.
        let unit = if event.delta_mode() == 0 { 1.0 } else { 33.0 };
        let (x, y) = (event.delta_x() * unit, event.delta_y() * unit);
        let next = if !event.ctrl_key() && (event.shift_key() || x.abs() > y.abs()) {
            let (width, height) = size(&root);
            // Shift turns the wheel sideways, in some browsers by itself.
            let (x, y) = if x == 0.0 { (y, 0.0) } else { (x, y) };
            look.moved(-x / width, -y / height)
        } else {
            // A pinch arrives as a wheel with Ctrl, in smaller steps.
            let speed = if event.ctrl_key() { 100.0 } else { 300.0 };
            look.closer(2_f64.powf((-y / speed).clamp(-1.0, 1.0)), place(&root, event))
        };
        // Else the page may scroll.
        if next != look || look.zoomed() || event.ctrl_key() {
            event.prevent_default();
        }
        if next != look {
            self.look.set(next);
        }
    }

    pub fn pressed(self, event: &ev::PointerEvent) {
        self.dragged.set_value(false);
        let look = self.look.get_untracked();
        if look.zoomed() && event.button() == 0 && event.is_primary() {
            self.press.set_value(Some(Press { from: at(event), look }));
        }
    }

    pub fn pulled(self, deck: Deck, event: &ev::PointerEvent) {
        let (Some(press), Some(root)) = (self.press.get_value(), deck.root.get_untracked()) else { return };
        let now = at(event);
        let (x, y) = (now.0 - press.from.0, now.1 - press.from.1);
        if !self.dragging.get_untracked() {
            if x.hypot(y) < DRAG_FROM {
                return;
            }
            self.dragging.set(true);
            self.dragged.set_value(true);
            hold(event);
        }
        let (width, height) = size(&root);
        self.look.set(press.look.moved(x / width, y / height));
    }

    pub fn let_go(self) {
        self.press.set_value(None);
        self.dragging.set(false);
    }

    /// Everything that shows the picture gets its place from here. Around the
    /// player of a camera lie pictures that stand in for the video.
    pub fn apply(self, deck: Deck) {
        Effect::new(move |_| {
            let look = self.look.get();
            let Some(root) = deck.root.get() else { return };
            let around = root.closest(".screen").ok().flatten().and_then(|e| e.dyn_into::<HtmlElement>().ok());
            let style = around.unwrap_or_else(|| root.into()).style();
            let _ = style.set_property("--zoom", &look.scale.to_string());
            let _ = style.set_property("--zoom-x", &format!("{}%", look.x * 100.0));
            let _ = style.set_property("--zoom-y", &format!("{}%", look.y * 100.0));
        });
        // Something else to look at starts whole. Another moment of the same
        // recording does not.
        let what = Memo::new(move |_| {
            deck.source.with(|s| {
                s.as_ref().map(|s| match s {
                    super::Source::File { url } => (Kind::File, url.clone()),
                    other => (other.kind(), other.mac().unwrap_or_default().to_string()),
                })
            })
        });
        Effect::new(move |_| {
            // Read, because a memo that nobody reads never notices a change.
            what.get();
            self.reset();
        });
    }
}

fn at(event: &ev::PointerEvent) -> (f64, f64) {
    (f64::from(event.client_x()), f64::from(event.client_y()))
}

/// Keeps getting the movements when the mouse leaves the element.
fn hold(event: &ev::PointerEvent) {
    if let Some(element) = event.current_target() {
        let _ = element.unchecked_into::<Element>().set_pointer_capture(event.pointer_id());
    }
}

fn size(element: &Element) -> (f64, f64) {
    let shape = element.get_bounding_client_rect();
    (shape.width().max(1.0), shape.height().max(1.0))
}

/// Where in this element the mouse is, from 0 to 1.
fn place(element: &Element, event: &web_sys::MouseEvent) -> (f64, f64) {
    let shape = element.get_bounding_client_rect();
    let share = |at: i32, from: f64, length: f64| ((f64::from(at) - from) / length.max(1.0)).clamp(0.0, 1.0);
    (share(event.client_x(), shape.left(), shape.width()), share(event.client_y(), shape.top(), shape.height()))
}

/// The whole picture, small, with a frame around the part on screen. Click or
/// drag in it to look elsewhere.
#[component]
pub fn Map(deck: Deck) -> impl IntoView {
    let shown = Memo::new(move |_| deck.zoom.zoomed());
    view! { <Show when=move || shown.get()><Overview deck /></Show> }
}

#[component]
fn Overview(deck: Deck) -> impl IntoView {
    let look = deck.zoom.look;
    let picture = Surface::new();
    let paint = {
        let picture = picture.clone();
        move || match deck.element() {
            Some(video) if video.video_width() > 0 => picture.blit(&video, MAP),
            // Cameras whose video can't be played here send pictures.
            _ => {
                let detail = &deck.ctx.stage().detail;
                if deck.kind_now() == Some(Kind::Live) && detail.drawn() {
                    picture.blit(&detail.canvas, MAP);
                }
            }
        }
    };
    paint();
    let ticker = set_interval_with_handle(paint, MAP_EVERY);
    on_cleanup(move || {
        if let Ok(ticker) = ticker {
            ticker.clear();
        }
    });
    let map = NodeRef::<html::Div>::new();
    let held = RwSignal::new(false);
    let go = move |event: &ev::PointerEvent| {
        if let Some(map) = map.get_untracked() {
            let to = place(&map, event);
            look.update(|l| *l = l.around(to));
        }
    };
    let percent = |share: f64| format!("{}%", share * 100.0);
    let live = deck.kind_now() == Some(Kind::Live);
    view! {
        <div class="player-map" class:over-line=!live>
            <div
                class="player-map-picture"
                class:held=held
                node_ref=map
                title="Click or drag to look elsewhere"
                use:hosting=picture
                on:pointerdown=move |event| {
                    if event.button() == 0 {
                        event.prevent_default();
                        hold(&event);
                        held.set(true);
                        go(&event);
                    }
                }
                on:pointermove=move |event| if held.get_untracked() { go(&event) }
                on:pointerup=move |_| held.set(false)
                on:pointercancel=move |_| held.set(false)
            >
                <i
                    style:left=move || percent(look.get().part().0)
                    style:top=move || percent(look.get().part().1)
                    style:width=move || percent(look.get().part().2)
                    style:height=move || percent(look.get().part().2)
                ></i>
            </div>
            <button
                type="button"
                class="player-map-out"
                aria-label="Show the whole picture"
                title=if live { "Show the whole picture (0)" } else { "Show the whole picture" }
                on:click=move |_| deck.zoom.reset()
            >
                <span>{move || format!("{:.1}×", look.get().scale)}</span>
                {icon("x")}
            </button>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn the_point_under_the_mouse_stays() {
        let mouse = (0.3, 0.6);
        let before = Look::WHOLE.closer(2.0, (0.5, 0.5));
        let after = before.closer(1.5, mouse);
        let under = |l: Look| ((mouse.0 - l.x) / l.scale, (mouse.1 - l.y) / l.scale);
        assert!(near(under(before).0, under(after).0) && near(under(before).1, under(after).1));
        assert!(near(after.scale, 3.0));
    }

    #[test]
    fn stays_within_the_picture() {
        let corner = Look::WHOLE.closer(4.0, (0.0, 0.0));
        assert_eq!((corner.x, corner.y), (0.0, 0.0));
        assert_eq!(corner.moved(1.0, 1.0), corner);
        let far = corner.moved(-99.0, -99.0);
        assert_eq!((far.x, far.y), (-3.0, -3.0));
        assert_eq!(far.part(), (0.75, 0.75, 0.25));
        // Zooming out at an edge must not show what is beside the picture.
        let out = far.closer(0.5, (0.0, 0.0));
        assert!(out.x >= 1.0 - out.scale && out.y >= 1.0 - out.scale);
    }

    #[test]
    fn has_two_ends() {
        assert_eq!(Look::WHOLE.closer(99.0, (0.5, 0.5)).scale, CLOSEST);
        assert_eq!(Look::WHOLE.closer(3.0, (0.2, 0.2)).closer(0.01, (0.9, 0.9)), Look::WHOLE);
        assert_eq!(Look::WHOLE.moved(0.4, 0.4), Look::WHOLE);
    }

    #[test]
    fn the_map_puts_a_point_in_the_middle() {
        let look = Look::WHOLE.closer(4.0, (0.5, 0.5)).around((0.5, 0.25));
        let (left, top, size) = look.part();
        assert!(near(left + size / 2.0, 0.5) && near(top + size / 2.0, 0.25));
    }
}
