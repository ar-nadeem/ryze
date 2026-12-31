//! Small helpers for the parts of the browser that Leptos leaves alone.

use js_sys::{Array, Function, Object, Promise, Reflect};
use leptos::prelude::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{AddEventListenerOptions, Element, EventTarget, FocusOptions, HtmlElement, ResizeObserver};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(extends = Element)]
    type Animated;
    #[wasm_bindgen(method)]
    fn animate(this: &Animated, frames: &JsValue, options: &JsValue);

    /// Parts of the browser that web-sys leaves out.
    #[wasm_bindgen(extends = web_sys::HtmlVideoElement)]
    type Player;
    #[wasm_bindgen(method, catch, js_name = setSinkId)]
    fn set_sink_id(this: &Player, id: &str) -> Result<Promise, JsValue>;

    #[wasm_bindgen(extends = Element)]
    type Filling;
    #[wasm_bindgen(method, catch, js_name = requestFullscreen)]
    fn request_fullscreen(this: &Filling) -> Result<Promise, JsValue>;
}

/// Milliseconds since the page opened.
pub fn now() -> f64 {
    window().performance().map_or(0.0, |p| p.now())
}

pub fn by_id(id: &str) -> Option<HtmlElement> {
    document().get_element_by_id(id)?.dyn_into().ok()
}

pub fn find(selector: &str) -> Option<HtmlElement> {
    document().query_selector(selector).ok()??.dyn_into().ok()
}

/// A dialog is open, so shortcuts and auto-cycle hold still.
pub fn dialog_open() -> bool {
    find("dialog[open]").is_some()
}

/// Moves the focus without scrolling. `ring: false` never shows the focus ring;
/// otherwise the browser decides.
pub fn focus_quietly(element: &HtmlElement, ring: bool) {
    let options = FocusOptions::new();
    options.set_prevent_scroll(true);
    if !ring {
        let _ = Reflect::set(&options, &"focusVisible".into(), &false.into());
    }
    let _ = element.focus_with_options(&options);
}

pub fn object(entries: &[(&str, JsValue)]) -> Object {
    let object = Object::new();
    for (key, value) in entries {
        let _ = Reflect::set(&object, &(*key).into(), value);
    }
    object
}

/// The white blink of a screenshot.
pub fn flash(element: &Element) {
    let frame = |opacity: f64| object(&[("opacity", opacity.into()), ("background", "#fff".into())]);
    let frames = Array::of2(&frame(0.75), &frame(0.0));
    let options = object(&[("duration", 420.into()), ("easing", "ease-out".into())]);
    element.unchecked_ref::<Animated>().animate(&frames, &options);
}

pub async fn sleep(ms: i32) {
    let promise = Promise::new(&mut |done, _| {
        let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(&done, ms);
    });
    let _ = JsFuture::from(promise).await;
}

/// Waits for a promise whose failure doesn't matter.
fn ignore(promise: Result<Promise, JsValue>) {
    if let Ok(promise) = promise {
        leptos::task::spawn_local(async move {
            let _ = JsFuture::from(promise).await;
        });
    }
}

/// Sends the sound to another speaker; an empty id is the default. The browser
/// may refuse, and then it stays where it is.
pub fn set_output(video: &web_sys::HtmlVideoElement, id: &str) {
    ignore(video.unchecked_ref::<Player>().set_sink_id(id));
}

/// Fills the screen with an element, if the browser lets it.
pub fn fullscreen(element: &Element) {
    ignore(element.unchecked_ref::<Filling>().request_fullscreen());
}

/// A timer that stops when it is dropped or replaced.
pub struct Timer(TimeoutHandle);

impl Timer {
    pub fn start(ms: u64, then: impl FnOnce() + 'static) -> Option<Self> {
        set_timeout_with_handle(then, std::time::Duration::from_millis(ms)).ok().map(Self)
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        self.0.clear();
    }
}

/// Waits until the window is visible again.
pub async fn shown() {
    let promise = Promise::new(&mut |done, _| {
        let once = AddEventListenerOptions::new();
        once.set_once(true);
        let _ = document().add_event_listener_with_callback_and_add_event_listener_options(
            "visibilitychange",
            &done,
            &once,
        );
    });
    let _ = JsFuture::from(promise).await;
}

/// An event listener that is removed when dropped. Prefer `on:` in views and
/// `window_event_listener`; this one is for listening before anyone else does.
pub struct Listener {
    target: EventTarget,
    event: &'static str,
    handler: Closure<dyn Fn(JsValue)>,
}

impl Listener {
    pub fn capture<E: JsCast>(target: &EventTarget, event: &'static str, handler: impl Fn(E) + 'static) -> Self {
        let handler = Closure::<dyn Fn(JsValue)>::new(move |e: JsValue| handler(e.unchecked_into()));
        let _ = target.add_event_listener_with_callback_and_bool(event, handler.as_ref().unchecked_ref(), true);
        Self { target: target.clone(), event, handler }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let handler: &Function = self.handler.as_ref().unchecked_ref();
        let _ = self.target.remove_event_listener_with_callback_and_bool(self.event, handler, true);
    }
}

struct Resizing {
    observer: ResizeObserver,
    _handler: Closure<dyn Fn()>,
}

impl Drop for Resizing {
    fn drop(&mut self) {
        self.observer.disconnect();
    }
}

/// Runs `then` when the element gets a size, and whenever that changes, for as
/// long as the current component is on the page.
pub fn on_resize<E>(node: NodeRef<E>, then: impl Fn(&HtmlElement) + 'static)
where
    E: leptos::html::ElementType + 'static,
    E::Output: JsCast + Clone + Into<HtmlElement> + 'static,
{
    let slot = StoredValue::new_local(None);
    node.on_load(move |element| {
        let element: HtmlElement = element.into();
        let watched = element.clone();
        let handler = Closure::<dyn Fn()>::new(move || then(&element));
        if let Ok(observer) = ResizeObserver::new(handler.as_ref().unchecked_ref()) {
            observer.observe(&watched);
            slot.set_value(Some(Resizing { observer, _handler: handler }));
        }
    });
}

pub fn on_windows() -> bool {
    window().navigator().user_agent().is_ok_and(|agent| agent.contains("Windows"))
}

/// What the system calls the place for deleted files.
pub fn trash() -> &'static str {
    if on_windows() { "Recycle Bin" } else { "trash" }
}
