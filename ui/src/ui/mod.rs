//! Shared building blocks. They use the classes of app.css, plus ui.css for the
//! few that app.css has no style for.
#![allow(dead_code, unused_imports)] // Some are for screens that are still to come.

mod controls;
mod layout;
pub mod text;

pub use controls::*;
pub use layout::*;

/// `aria-pressed`, `aria-checked` and the like want words, not a bare attribute.
pub fn flag(on: bool) -> &'static str {
    if on { "true" } else { "false" }
}

/// `aria-current`: there when it is, gone when it isn't.
pub fn current(on: bool) -> Option<&'static str> {
    on.then_some("true")
}
