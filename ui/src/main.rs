//! Ryze interface. Rust on the other side owns all state and sends a full
//! snapshot when something changes; this draws it and plays the live frames.
//! Start with GUIDE.md to add a screen.

mod api;
mod camera;
mod ctx;
mod day;
mod dnd;
mod dom;
mod live;
mod media;
mod player;
mod screens;
mod shell;
mod small;
mod tauri;
mod transition;
mod ui;
mod views;

fn main() {
    #[cfg(feature = "debug")]
    console_error_panic_hook::set_once();
    if small::is_here() {
        leptos::mount::mount_to_body(small::Small);
    } else {
        leptos::mount::mount_to_body(shell::App);
    }
}
