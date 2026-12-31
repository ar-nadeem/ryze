//! Animated changes to the page, with the browser's view transitions.

use std::cell::RefCell;

use js_sys::Promise;
use leptos::{prelude::*, task::spawn_local};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, future_to_promise};
use web_sys::{Element, HtmlElement, MouseEvent};

use crate::{ctx::Ctx, dom};

#[wasm_bindgen]
extern "C" {
    type ViewDocument;
    #[wasm_bindgen(method, getter, js_name = startViewTransition)]
    fn supported(this: &ViewDocument) -> JsValue;
    #[wasm_bindgen(method, js_name = startViewTransition)]
    fn start(this: &ViewDocument, update: &JsValue) -> ViewTransition;

    #[derive(Clone, PartialEq)]
    type ViewTransition;
    #[wasm_bindgen(method, getter)]
    fn ready(this: &ViewTransition) -> Promise;
    #[wasm_bindgen(method, getter)]
    fn finished(this: &ViewTransition) -> Promise;
    #[wasm_bindgen(method, js_name = skipTransition)]
    fn skip(this: &ViewTransition);
}

thread_local! {
    /// The browser allows one at a time, so there is one place for it.
    static MOVING: RefCell<Option<ViewTransition>> = const { RefCell::new(None) };
    /// The transition that swallowed the press of a click still being made.
    static PRESSED: RefCell<Option<ViewTransition>> = const { RefCell::new(None) };
}

/// Runs a change to the page as an animated transition where possible.
/// `screens` is for going from one screen to another. Changes within a screen
/// only animate the cards, which leaves the rest of the page clickable.
pub fn transition(ctx: Ctx, screens: bool, change: impl FnOnce() + 'static) {
    let view: ViewDocument = JsValue::from(document()).unchecked_into();
    if view.supported().is_undefined() || ctx.calm() || document().hidden() {
        spawn_local(ctx.settle(change));
        return;
    }
    if let Some(root) = document().document_element() {
        let _ = root.class_list().toggle_with_force("moving", screens);
    }
    // The browser takes its picture of the new page when this promise resolves.
    let update = Closure::once_into_js(move || {
        let settled = ctx.settle(change);
        future_to_promise(async move {
            settled.await;
            Ok(JsValue::UNDEFINED)
        })
    });
    let current = view.start(&update);
    MOVING.set(Some(current.clone()));
    // Starting another one, or hiding the window, cancels this. That is fine.
    let (ready, finished) = (JsFuture::from(current.ready()), JsFuture::from(current.finished()));
    spawn_local(async move {
        let _ = ready.await;
        let _ = finished.await;
        MOVING.with_borrow_mut(|moving| {
            if moving.as_ref() == Some(&current) {
                *moving = None;
            }
        });
    });
}

/// The page can't be clicked while a transition is drawn over it. Finish the
/// transition at once and pass the click on, so quick clicks are never lost.
///
/// A click takes time. When its press lands on the transition and its release
/// on the page, the browser reports a click on what holds both, after the
/// transition is gone. So the press has to be remembered.
pub fn pass_clicks_on() -> [dom::Listener; 2] {
    // Cards in motion can't be hit, so the page behind them is.
    let missed = |event: &MouseEvent| {
        event
            .target()
            .and_then(|t| t.dyn_into::<Element>().ok())
            .is_some_and(|t| t.closest("button, input, summary").is_ok_and(|control| control.is_none()))
    };
    let press = dom::Listener::capture(&window(), "pointerdown", move |event: MouseEvent| {
        PRESSED.set(MOVING.with_borrow(Clone::clone).filter(|_| missed(&event)));
        PRESSED.with_borrow(|pressed| {
            if let Some(current) = pressed {
                current.skip();
            }
        });
    });
    let click = dom::Listener::capture(&window(), "click", move |event: MouseEvent| {
        let pressed = PRESSED.take();
        let Some(current) = pressed.or_else(|| MOVING.with_borrow(Clone::clone)) else {
            return;
        };
        if !missed(&event) {
            return;
        }
        let (x, y) = (event.client_x() as f32, event.client_y() as f32);
        current.skip();
        spawn_local(async move {
            let _ = JsFuture::from(current.finished()).await;
            let target = document()
                .element_from_point(x, y)
                .and_then(|e| e.closest("button, input, summary").ok()?)
                .and_then(|e| e.dyn_into::<HtmlElement>().ok());
            if let Some(target) = target {
                dom::focus_quietly(&target, false);
                target.click();
            }
        });
    });
    [press, click]
}
