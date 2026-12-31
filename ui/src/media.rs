//! Pictures and videos that arrive as bytes, and fetching them only when
//! someone looks.

use js_sys::{Array, ArrayBuffer};
use leptos::{html, prelude::*};
use wasm_bindgen::prelude::*;
use web_sys::{Blob, BlobPropertyBag, IntersectionObserver, IntersectionObserverEntry, IntersectionObserverInit, Url};

use crate::dom::Timer;

/// A `blob:` address that frees its memory when dropped. Keep it as long as an
/// element uses the address.
pub struct BlobUrl(pub String);

impl BlobUrl {
    /// `kind` is the MIME type. Pictures do without; videos need theirs.
    pub fn new(bytes: &ArrayBuffer, kind: &str) -> Option<Self> {
        let options = BlobPropertyBag::new();
        options.set_type(kind);
        let blob = Blob::new_with_buffer_source_sequence_and_options(&Array::of1(bytes), &options).ok()?;
        Url::create_object_url_with_blob(&blob).ok().map(Self)
    }
}

impl Drop for BlobUrl {
    fn drop(&mut self) {
        let _ = Url::revoke_object_url(&self.0);
    }
}

struct Watch {
    observer: IntersectionObserver,
    _handler: Closure<dyn FnMut(Array)>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.observer.disconnect();
    }
}

/// Runs once, when the element has been in view, or nearly, for a moment. What
/// only flies past while scrolling is left alone.
pub fn when_seen(node: NodeRef<html::Div>, then: impl FnOnce() + 'static) {
    let slot = StoredValue::new_local(None::<Watch>);
    let waiting = StoredValue::new_local(None::<Timer>);
    let then = StoredValue::new_local(Some(then));
    node.on_load(move |element| {
        let handler = Closure::<dyn FnMut(Array)>::new(move |entries: Array| {
            // The last one is how it is now.
            let seen = entries
                .iter()
                .last()
                .is_some_and(|e| e.unchecked_into::<IntersectionObserverEntry>().is_intersecting());
            let timer = seen.then(|| {
                Timer::start(120, move || {
                    slot.try_with_value(|watch| {
                        if let Some(watch) = watch {
                            watch.observer.disconnect();
                        }
                    });
                    if let Some(then) = then.try_update_value(Option::take).flatten() {
                        then();
                    }
                })
            });
            waiting.try_set_value(timer.flatten());
        });
        let options = IntersectionObserverInit::new();
        options.set_root_margin("200px");
        if let Ok(observer) = IntersectionObserver::new_with_options(handler.as_ref().unchecked_ref(), &options) {
            observer.observe(&element);
            slot.set_value(Some(Watch { observer, _handler: handler }));
        }
    });
}
