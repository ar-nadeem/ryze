//! Not part of the app: the smallest panel beside a camera, for
//! `harness/panel.mjs`. Copy it into `src/camera/panels/lab/` to use it.

use leptos::prelude::*;

use super::CameraPanel;

pub const PANEL: CameraPanel = CameraPanel::new("lab", "Lab", "gear-six", |mac| {
    let left = StoredValue::new(mac.clone());
    on_cleanup(move || leptos::logging::log!("left {}", left.get_value()));
    view! { <p id="lab-panel">{mac}</p> }.into_any()
})
.cloud("Needs the internet.");
