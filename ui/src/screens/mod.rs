//! Screens in the sidebar. Each is a folder here with a `mod.rs` that has a
//! `pub const SCREEN: Screen`; build.rs finds them, so nothing else changes.

use leptos::prelude::*;

use crate::ctx::Ctx;

include!(concat!(env!("OUT_DIR"), "/screens.rs"));

#[derive(Clone, Copy)]
pub struct Screen {
    /// Also what `ctx.go` takes.
    pub id: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
    /// Lower comes first in the sidebar.
    pub order: u32,
    /// Why this can't work on the local network alone, if so.
    pub cloud: Option<&'static str>,
    /// Runs once at start, for work that goes on while the screen is closed.
    pub setup: Option<fn(Ctx)>,
    /// A number to show in the sidebar. Reactive; 0 hides it.
    pub badge: Option<fn(Ctx) -> usize>,
    /// Runs each time the screen opens. Closing it cleans up what it made.
    pub view: fn() -> AnyView,
}

#[allow(dead_code)] // Until every option has a screen that uses it.
impl Screen {
    pub const fn new(id: &'static str, label: &'static str, icon: &'static str, view: fn() -> AnyView) -> Self {
        Self { id, label, icon, order: 100, cloud: None, setup: None, badge: None, view }
    }

    pub const fn order(mut self, order: u32) -> Self {
        self.order = order;
        self
    }

    /// Needs Wyze's servers. Offline, the router shows this text instead of the
    /// screen: "The timeline comes from Wyze’s servers."
    pub const fn cloud(mut self, why: &'static str) -> Self {
        self.cloud = Some(why);
        self
    }

    pub const fn setup(mut self, setup: fn(Ctx)) -> Self {
        self.setup = Some(setup);
        self
    }

    pub const fn badge(mut self, badge: fn(Ctx) -> usize) -> Self {
        self.badge = Some(badge);
        self
    }
}

/// All screens, in the order of the sidebar.
pub fn all() -> Vec<Screen> {
    let mut all = FOUND.to_vec();
    all.sort_by_key(|screen| (screen.order, screen.id));
    all
}
