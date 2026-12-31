//! The list of parts being saved, under the timeline.

use leptos::prelude::*;

use super::{
    Sd,
    saves::{Save, Step},
};
use crate::{day::duration, ui::*};

#[component]
pub fn Jobs(sd: Sd) -> impl IntoView {
    let saves = sd.saves;
    let any = Memo::new(move |_| !saves.all.read().is_empty());
    let finished = Memo::new(move |_| saves.all.read().iter().any(|s| s.step.over()));
    // Newest first, but what is still going on before that.
    let rows = move || {
        let mut all: Vec<(bool, u32)> = saves.all.read().iter().map(|s| (s.step.over(), s.key)).collect();
        all.sort_by_key(|(over, key)| (*over, if *over { u32::MAX - key } else { *key }));
        all.into_iter().map(|(_, key)| key).collect::<Vec<_>>()
    };
    // In a small window the list is below the edge.
    let list = NodeRef::<leptos::html::Section>::new();
    let going = Memo::new(move |_| saves.going());
    Effect::new(move |before: Option<usize>| {
        let now = going.get();
        if before.is_some_and(|before| now > before) {
            request_animation_frame(move || {
                if let Some(list) = list.try_get_untracked().flatten() {
                    let options = web_sys::ScrollIntoViewOptions::new();
                    options.set_block(web_sys::ScrollLogicalPosition::Nearest);
                    options.set_behavior(web_sys::ScrollBehavior::Smooth);
                    list.scroll_into_view_with_scroll_into_view_options(&options);
                }
            });
        }
        now
    });
    view! {
        <section class="sdcard-jobs" node_ref=list hidden=move || !any.get() aria-label="Saved parts">
            <header>
                <h3>"Saved parts"</h3>
                <Show when=move || finished.get()>
                    <Button small=true look=Look::Ghost attr:id="sdcard-tidy" on:click=move |_| saves.remove_finished()>"Clear finished"</Button>
                </Show>
            </header>
            <ul>
                <For each=rows key=|key| *key let:key>
                    <Row sd key />
                </For>
            </ul>
        </section>
    }
}

#[component]
fn Row(sd: Sd, key: u32) -> impl IntoView {
    let saves = sd.saves;
    let save = Memo::new(move |last: Option<&Option<Save>>| {
        // Keeps the last look while the row is on its way out.
        saves.all.with(|all| all.iter().find(|s| s.key == key).cloned()).or_else(|| last.cloned().flatten())
    });
    let read = move |f: fn(&Save) -> String| move || save.with(|s| s.as_ref().map(f).unwrap_or_default());
    let step = Memo::new(move |_| save.with(|s| s.as_ref().map_or(Step::Cancelled, |s| s.step)));
    let done = move || save.with(|s| s.as_ref().map_or(0.0, |s| (s.done_ms / s.total_ms.max(1.0)).clamp(0.0, 1.0)));
    let glyph = move || match step.get() {
        Step::Waiting => icon("clock").into_any(),
        Step::Starting | Step::Running | Step::Stopping => icon("download-simple").into_any(),
        Step::Done => icon("check-circle").into_any(),
        Step::Failed => icon("warning").into_any(),
        Step::Cancelled => icon("x").into_any(),
    };
    let state = read(|s| match s.step {
        Step::Waiting => "Waiting for the part before it".into(),
        Step::Starting => "Starting".into(),
        Step::Stopping => "Stopping".into(),
        Step::Running => {
            let done = format!("{} of {}", text::length(s.done_ms), text::length(s.total_ms));
            match s.left_ms {
                Some(left) => format!("{done}, about {} left", duration(left.max(1000.0))),
                None => done,
            }
        }
        Step::Done if s.detail.is_empty() => "In your library".into(),
        Step::Done => format!("In your library. {}", s.detail),
        Step::Failed if s.detail.is_empty() => "Couldn’t save this part".into(),
        Step::Failed => s.detail.clone(),
        Step::Cancelled => "Cancelled".into(),
    });
    let buttons = move || {
        let small = move |id: &'static str, label: &'static str| {
            view! {
                <IconButton icon="x" label attr:data-do=id on:click=move |_| saves.remove(key) />
            }
        };
        match step.get() {
            Step::Done => view! {
                <Button small=true attr:data-do="show" on:click=move |_| saves.show_saved()>"Show in library"</Button>
                {small("remove", "Remove from this list")}
            }
            .into_any(),
            Step::Failed | Step::Cancelled => view! {
                <Button small=true attr:data-do="again" on:click=move |_| saves.again(key)>"Save again"</Button>
                {small("remove", "Remove from this list")}
            }
            .into_any(),
            now => view! {
                <Button
                    small=true
                    busy=now == Step::Stopping
                    attr:data-do="cancel"
                    on:click=move |_| saves.cancel(key)
                >
                    "Cancel"
                </Button>
            }
            .into_any(),
        }
    };
    view! {
        <li class="sdcard-job" data-step=move || format!("{:?}", step.get()).to_lowercase()>
            {glyph}
            <div>
                <b>{read(|s| s.camera.clone())} <span>{read(|s| format!("{}, {}", text::day(s.start), s.times()))}</span></b>
                <p>{state}</p>
            </div>
            <Show when=move || step.get().active()>
                <div
                    class="sdcard-progress"
                    role="progressbar"
                    aria-label="Saved so far"
                    aria-valuemin="0"
                    aria-valuemax="100"
                    aria-valuenow=move || (done() * 100.0).round()
                >
                    <i style:scale=move || format!("{} 1", done())></i>
                </div>
            </Show>
            {buttons}
        </li>
    }
}
