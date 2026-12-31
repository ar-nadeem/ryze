//! The bridge to the Rust side: typed commands and events.

use js_sys::{ArrayBuffer, Function, Object, Reflect};
use leptos::{prelude::*, task::spawn_local};
use serde::Serialize;
use serde_wasm_bindgen::Serializer;
use wasm_bindgen::prelude::*;

use crate::api::{BytesCommand, Command, Event};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(catch, js_namespace = ["window", "__TAURI__", "core"], js_name = invoke)]
    async fn raw_invoke(command: &str, args: &JsValue) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(catch, js_namespace = ["window", "__TAURI__", "event"], js_name = listen)]
    async fn raw_listen(event: &str, handler: &Function) -> Result<JsValue, JsValue>;

    /// The same text that JavaScript's `String(value)` gives.
    #[wasm_bindgen(js_name = String)]
    fn text_of(value: &JsValue) -> String;
}

fn arguments(command: &impl Serialize) -> Result<JsValue, String> {
    command.serialize(&Serializer::json_compatible()).map_err(|error| error.to_string())
}

/// Runs a command. The error is a sentence for the user.
pub async fn invoke<C: Command>(command: C) -> Result<C::Reply, String> {
    let reply = raw_invoke(C::NAME, &arguments(&command)?).await.map_err(|error| text_of(&error))?;
    serde_wasm_bindgen::from_value(reply).map_err(|error| error.to_string())
}

/// Runs a command that replies with raw bytes. They stay on the JavaScript side.
pub async fn invoke_bytes<C: BytesCommand>(command: C) -> Result<ArrayBuffer, String> {
    raw_invoke(C::NAME, &arguments(&command)?)
        .await
        .map_err(|error| text_of(&error))?
        .dyn_into()
        .map_err(|_| "Unexpected reply".to_string())
}

/// The frame loop's own request. It is asked ten times a second per camera, so
/// it keeps its arguments and only changes the number of the last frame.
pub struct FrameRequest(JsValue);

impl FrameRequest {
    pub fn new(mac: &str, focus: bool) -> Self {
        let args = Object::new();
        let _ = Reflect::set(&args, &"mac".into(), &mac.into());
        let _ = Reflect::set(&args, &"focus".into(), &focus.into());
        Self(args.into())
    }

    /// Waits for a frame newer than `after`. Eight bytes of number, then a JPEG.
    pub async fn next(&self, after: f64) -> Result<ArrayBuffer, JsValue> {
        Reflect::set(&self.0, &"after".into(), &after.into())?;
        raw_invoke("next_frame", &self.0).await?.dyn_into()
    }
}

/// A live event listener. Dropping it stops listening.
pub struct Subscription {
    stop: JsValue,
    _handler: Closure<dyn Fn(JsValue)>,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.dyn_ref::<Function>() {
            let _ = stop.call0(&JsValue::NULL);
        }
    }
}

/// Starts listening, and resolves once no event can be missed any more.
pub async fn subscribe<E: Event>(handler: impl Fn(E::Payload) + 'static) -> Option<Subscription> {
    let handler = Closure::<dyn Fn(JsValue)>::new(move |event: JsValue| {
        let payload = Reflect::get(&event, &"payload".into()).unwrap_or_default();
        match serde_wasm_bindgen::from_value(payload) {
            Ok(payload) => handler(payload),
            Err(error) => leptos::logging::warn!("event {}: {error}", E::NAME),
        }
    });
    let stop = raw_listen(E::NAME, handler.as_ref().unchecked_ref()).await.ok()?;
    Some(Subscription { stop, _handler: handler })
}

#[allow(dead_code)] // For screens.
/// Listens for as long as the current component is on the page.
pub fn listen<E: Event>(handler: impl Fn(E::Payload) + 'static) {
    let slot = StoredValue::new_local(None);
    spawn_local(async move {
        let subscription = subscribe::<E>(handler).await;
        // Gone already? Then this hands it back, and dropping it stops it.
        drop(slot.try_set_value(subscription));
    });
}
