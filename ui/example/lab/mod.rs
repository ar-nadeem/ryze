//! Not part of the app: a screen that shows the player with a file and with an
//! SD card, for `harness/lab.mjs`. Copy it into `src/screens/` to use it.

use leptos::prelude::*;

use super::Screen;
use crate::{
    player::{Player, Remote, Source},
    ui::Button,
};

pub const SCREEN: Screen = Screen::new("lab", "Player lab", "film-strip", || view! { <Lab /> }.into_any());

#[component]
fn Lab() -> impl IntoView {
    let source = RwSignal::new(Some(Source::File { url: "/frames/clip.mp4".into() }));
    let remote = Remote::new();
    let noon = 1_700_000_000_000.0;
    let sd = move |_| source.set(Some(Source::Sd { mac: "2CAA8E000000".into(), start: noon }));
    let broken = move |_| source.set(Some(Source::File { url: "/frames/none.mp4".into() }));
    let actions = move || view! { <button type="button" class="player-word">"Save"</button> };
    let words = move || format!("{:?} {:.2} {:.2} {:?}", remote.state.get(), remote.time.get(), remote.duration.get(), remote.clock.get());
    view! {
        <section class="view">
            <div style:width="700px">
                <Player source remote title="Front porch" range=Signal::derive(move || Some((noon - 3.6e6, noon + 3.6e6))) actions />
            </div>
            <Button on:click=sd attr:id="lab-sd">"SD card"</Button>
            <Button on:click=broken attr:id="lab-broken">"Broken"</Button>
            <Button on:click=move |_| source.set(None) attr:id="lab-none">"None"</Button>
            <output id="lab-out">{words}</output>
        </section>
    }
}
