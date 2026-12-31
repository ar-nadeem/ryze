//! Panels beside the open camera. Each is a folder here with a `mod.rs` that
//! has a `pub const PANEL: CameraPanel`; build.rs finds them.

use leptos::prelude::*;

include!(concat!(env!("OUT_DIR"), "/panels.rs"));

#[derive(Clone, Copy)]
pub struct CameraPanel {
    pub id: &'static str,
    pub title: &'static str,
    pub icon: &'static str,
    /// Lower comes first. Cloud events are always the first tab.
    pub order: u32,
    /// Why this can't work on the local network alone, if so. Offline, this
    /// text shows instead of the panel.
    pub cloud: Option<&'static str>,
    /// Gets the camera's MAC address. Runs when the tab opens and again when
    /// another camera does; leaving cleans up what it made.
    pub view: fn(String) -> AnyView,
}

#[allow(dead_code)] // Until every option has a panel that uses it.
impl CameraPanel {
    pub const fn new(id: &'static str, title: &'static str, icon: &'static str, view: fn(String) -> AnyView) -> Self {
        Self { id, title, icon, order: 100, cloud: None, view }
    }

    pub const fn order(mut self, order: u32) -> Self {
        self.order = order;
        self
    }

    pub const fn cloud(mut self, why: &'static str) -> Self {
        self.cloud = Some(why);
        self
    }
}

/// All panels, in the order of the tabs.
pub fn all() -> Vec<CameraPanel> {
    let mut all = FOUND.to_vec();
    all.sort_by_key(|panel| (panel.order, panel.id));
    all
}
