# Adding a screen

The interface is Rust with [Leptos](https://leptos.dev) 0.8, compiled to WASM. There is no JavaScript to write.

## Start

1. Make `src/screens/<name>/` with a `mod.rs`, and a `<name>.css` if you need one. Add `icons.svg` for icons that are missing (see below). **Edit nothing else**: `build.rs` finds the folder, and the build script picks up the CSS and icons. More modules inside your folder are fine.
2. In `mod.rs`, say what the screen is:

```rust
use leptos::prelude::*;
use super::Screen;
use crate::{ctx::Ctx, ui::*};

pub const SCREEN: Screen = Screen::new("library", "Library", "film-strip", || view! { <Library /> }.into_any())
    .order(20);                                         // place in the sidebar
//  .badge(|ctx| 3)                                     // a number in the sidebar, reactive
//  .setup(|ctx| { /* runs once at start */ })          // for work while the screen is closed
//  .cloud("The timeline comes from Wyze’s servers.")   // offline, this text shows instead of the screen

#[component]
fn Library() -> impl IntoView {
    let ctx = Ctx::get();
    view! {
        <Page title="Library" detail=move || format!("{} cameras", ctx.cameras.read().len())>
            <Empty icon="film-strip" title="Nothing here yet" text="Recordings show up here." />
        </Page>
    }
}
```

`example/rooms/` is a complete screen: loading, errors, an event, settings, a list, a dialog. Copy it into `src/screens/` to see it run.

A screen is built when it opens and removed when it closes, so nothing runs while it is hidden. What has to last goes into signals made in `setup` and shared with `provide_context`.

## A panel beside the camera

The same idea, in `src/camera/panels/<name>/mod.rs`: a tab next to the cloud events of the open camera. It gets about 300 to 340 px of width and scrolls by itself.

```rust
use leptos::prelude::*;
use super::CameraPanel;

pub const PANEL: CameraPanel = CameraPanel::new("sdcard", "SD card", "hard-drives", |mac| view! { <SdCard mac /> }.into_any())
    .order(10);
//  .cloud("…")   // offline, this text shows instead
```

It is built when its tab opens, and again for another camera. `ctx.panel.set("sdcard")` before `ctx.open_camera(mac)` opens a camera on that tab.

## The player

`src/player/` plays everything: `use crate::player::{Player, Remote, Source, State};`

```rust
<Player source=source />                       // Signal<Option<Source>>; None is an empty player
<Player
    source=source
    remote=remote                              // let remote = Remote::new();
    title="Front porch"                        // over the picture
    range=Signal::derive(|| Some((from, to)))  // SD: what the timeline covers, Unix ms
    actions=move || view! { <Button>"Save"</Button> }  // more in the control bar
/>
```

- `Source::Live { mac }`, `Source::Sd { mac, start }` (Unix ms), `Source::File { url }` (`file_url(id)` or a `blob:` address). A new value starts over, so to seek on an SD card from your own timeline either set a new source or call `remote.seek(unix_ms)`.
- `Remote` is `Copy`. Read `state` (`Idle`, `Loading`, `Playing`, `Paused`, `Ended`, `Failed(text)`), `time`, `duration` (seconds) and `clock` (when the picture on screen was taken, Unix ms). Call `play()`, `pause()`, `seek(…)`, `retry()`.
- It opens and closes the camera itself, shows its own errors with "Try again", and fills the width it gets at 16:9.
- Keys, when nothing else has the keyboard: space or K, M, F, arrows left and right (5 s) and up and down (volume). Live also plus, minus and 0 (zoom).
- The wheel or a pinch zooms in where the mouse is, dragging moves, and a map in the corner shows which part is on screen (`zoom.rs`). The zoom of a player inside `.screen` also moves the pictures beside it.
- Full screen takes the nearest element around it with `data-fullscreen`, or else the player itself.
- Inside: `session.rs` streams (opening, catching up, trimming, mending, falling back to JPEG pictures with `ctx.use_pictures`), `packets.rs` reads `next_live`, `pace.rs` decides about delay, `controls.rs`, `menu.rs` and `talk.rs` are the bar.
- `example/lab` is a screen with a file and an SD source; `harness/lab.mjs` tests it. `example/lab-panel` and `harness/panel.mjs` do the same for a camera panel.

## Themes

`data-theme` on the root is `dark` or `light` (never `system`; the shell resolves that) and `data-accent` is the accent. Styles must not ask for either. Use the tokens at the top of `static/app.css`:

- Surfaces: `--night` page, `--dusk-1` sunken, `--dusk-2` raised, `--dusk-3` hover and rest, `--panel`, `--raised` (toasts), `--well` (a picture that has not come yet), `--thumb`, `--hover`.
- Words: `--text`, `--dim`, `--faint` (all readable on every surface), `--rec-text` for errors. `--lamp-hi` for words in the accent, `--lamp` for icons and fills, `--lamp-ink` on a fill of `--lamp`.
- See-through: `rgb(var(--edge) / .1)`, `rgb(from var(--lamp) r g b / .16)`. Never a fixed `rgb(186 198 255 / …)`.
- Shadows: `--lift`, `--float`, `--shade`.

What lies on video keeps the night colours in both themes: `.card`, `.screen`, `.player`, `.pick` and `.pill` set the tokens again for everything inside them. For a video surface of your own, add its class to that list in `app.css` (ask the shell's owner) or use `--on-video` for the words. `harness/look.mjs` measures the contrast of all words.

## Ctx

`Ctx::get()` in any component. It is `Copy`; use it in closures freely.

| | |
|---|---|
| `ctx.cameras` | `Memo<Vec<Camera>>` |
| `ctx.camera(mac)`, `ctx.status(mac)` | one camera; `Status::Live`, `Connecting`, `NoVideo`, `Offline`. Both reactive |
| `ctx.snapshot` | the whole state from Rust |
| `ctx.settings` | read it: `ctx.settings.read().audio.volume` |
| `ctx.save_settings(\|s\| s.audio.muted = false)` | changes the page at once, saves, and undoes it with a toast if that fails |
| `ctx.offline` | `Memo<bool>`: local network only. Call no cloud command while true; show `<OfflineEmpty>` |
| `ctx.attempt(command, "Couldn’t …").await` | runs a command, shows a toast when it fails, gives `Option` |
| `ctx.send(command, "Couldn’t …")` | the same, without waiting |
| `ctx.toast(ToastKind::Ok, title, detail, action)` | action: `Some(Action::new("Undo", move \|\| …))` or `None` |
| `ctx.open_camera(mac)`, `ctx.go(id, param)`, `ctx.param()` | moving around. Back from a camera returns to your screen |
| `ctx.toggle_fullscreen(&element)` | |

## Commands and events

All of them are typed in `src/api.rs`, from the contract. `tauri::invoke(LibraryDelete { ids }).await` gives `Result<Reply, String>`, and the error is a sentence for the user. `listen::<NotificationSent>(move |note| …)` in a component stops by itself when the component goes away. Pictures and videos that arrive as bytes: `invoke_bytes`; then `media::BlobUrl::new(&bytes, "video/mp4")` for an address, and `media::when_seen(node, …)` to fetch only what someone looks at. Library files have addresses: `file_url(id)`, `thumb_url(id)`.

If a type there is wrong or missing, say so in your report rather than changing it.

## Components (`crate::ui`)

`Page`, `Panel`, `Line` (label and control), `Button` (`look`, `small`, `icon`, `busy`), `IconButton`, `Switch`, `Segments`, `Select`, `Slider`, `Stepper`, `TextField`, `Dialog`, `Confirm`, `Banner`, `Empty`, `OfflineEmpty`, `Skeleton`, `icon("name")`; `text::{day, time, length, bytes, model_name}`. Pass ids and handlers at the call: `<Button attr:id="save" on:click=…>`. app.css has more to reuse: `.pill`, `.row`, `.nav`, `.field`.

Icons are [Phosphor](https://phosphoricons.com), regular weight. `assets/icons.svg` lists what is there. For others, put `<symbol id="i-name" viewBox="0 0 256 256"><path d="…"/></symbol>` lines in your `icons.svg`.

## Rules

- Content security policy: no `style="…"` attributes and no inline handlers. `style:width=…` and `style=("--x", …)` are fine. Nothing loads from the internet.
- After an `.await` the screen may be gone: use `try_set` on its signals.
- Clean up what Leptos doesn't: timers, observers and the like go in a struct with `Drop`, kept in `StoredValue::new_local` (see `dom.rs`, `toasts.rs`).
- Don't put video frames or other fast data in signals.
- Prefix your classes with the screen's name. Colours only through the tokens in `:root` of app.css; mint and red only mean status. Sentence case, plain words, no em dashes. Every control needs hover, press, focus-visible, disabled and loading looks. Works from 820x560 up.
- Themes: the root element has `data-theme`, `data-accent` and, for less motion, `data-calm`.

## Build and test

```powershell
.\build.ps1 -Only library -Out ..\dist-library -Target ..\target-library
cd ..\harness; node run.mjs ..\dist-library ..\shots my-scenario.mjs 9600
```

`-Only` leaves out other people's screens and panels (`-Only sdcard,search`), and your own `-Out` and `-Target` keep builds apart. `-Out` must sit next to `tauri.conf.json`. `-Dev` compiles faster and shows readable panics. The final build is `.\build.ps1`, into `..\dist`. Copy `harness\mock.js` and `run.mjs` to a folder of your own when you need more fake commands. Pick a port nobody uses; the next one up is taken too.

More scenarios: `tour.mjs` (every screen in three looks and sizes), `states.mjs` (empty and failed), `soak.mjs` (long session, `ONLY_OPEN=1` for only opening and closing), `keys.mjs`, `reuse.mjs`. Scenarios named `settings*` and `notifications*` get `mock-setnote.js`; `MOCK=setnote` does that for others. Run `cargo fmt` for the shared files and `rustfmt --edition 2024` on a screen's own `mod.rs`.

Tools, once: `rustup target add wasm32-unknown-unknown`; `cargo install wasm-bindgen-cli --version 0.2.131 --locked` (the version must match Cargo.toml); `wasm-opt.exe` from a [binaryen](https://github.com/WebAssembly/binaryen/releases) release. Unit tests: `cargo test` with your own `--target-dir`.
