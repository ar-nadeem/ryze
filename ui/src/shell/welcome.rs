//! The question after the first sign-in: keep the last minute of every camera?
//! The answer is the switch "Instant replay" under Settings, Recording.

use leptos::{html, prelude::*};

use crate::{
    ctx::{Ctx, Place},
    dom,
    ui::icon,
};

#[component]
pub fn Welcome() -> impl IntoView {
    let ctx = Ctx::get();
    let here = Memo::new(move |_| *ctx.place.read() == Place::Welcome);
    let title = NodeRef::<html::H1>::new();
    Effect::new(move |_| {
        if here.get() {
            // Once it is shown. Screen readers start with the question.
            request_animation_frame(move || {
                if let Some(title) = title.get_untracked() {
                    dom::focus_quietly(&title, true);
                }
            });
        }
    });
    // Built only when it is needed: nearly always it is not.
    move || {
        here.get().then(|| {
            view! {
                <main id="welcome" class="login welcome">
                    <section class="scene" aria-hidden="true">
                        <Art />
                        <p class="scene-line">"The moment"<br />"before you looked."</p>
                    </section>
                    <section class="signin">
                        <div class="signin-inner">
                            <p class="welcome-done">{icon("check-circle")} "You’re signed in"</p>
                            <h1 node_ref=title tabindex="-1">"Keep the last minute?"</h1>
                            <p class="lede">
                                "With instant replay, you can still save what just happened, even if you weren’t recording."
                            </p>
                            <ul class="welcome-facts">
                                <li>{icon("clock-counter-clockwise")} <span>"Save the last 10, 30 or 60 seconds of a camera."</span></li>
                                <li>{icon("cpu")} <span>"The last minute stays in this computer’s memory, and new video replaces it."</span></li>
                                <li>{icon("folder")} <span>"Nothing becomes a file until you save it."</span></li>
                            </ul>
                            <button class="btn primary big" id="welcome-yes" on:click=move |_| ctx.answer_welcome(true)>
                                "Turn on instant replay"
                            </button>
                            <button class="btn ghost" id="welcome-no" on:click=move |_| ctx.answer_welcome(false)>
                                "No thanks"
                            </button>
                            <p class="welcome-later">"You can change this any time under Settings, Recording."</p>
                        </div>
                    </section>
                </main>
            }
        })
    }
}

/// A porch at night, a cat that has just walked by, and the minute that has it.
#[component]
fn Art() -> impl IntoView {
    view! {
        <div class="welcome-art">
            <div class="welcome-picture" inner_html=include_str!("../../assets/welcome.svg")></div>
            <div class="welcome-track"><i></i><b></b></div>
            <div class="welcome-times"><span>"1 minute ago"</span><span>"Now"</span></div>
        </div>
    }
}
