//! One camera, big, with its controls, facts and cloud events.

use leptos::prelude::*;

use super::{RecordingPill, actions, grid::Veil, side::SidePanels, transition_name};
use crate::{
    api::Camera,
    ctx::{Ctx, Status},
    live::hosting,
    player::{Player, Source},
    ui::{Button, Dialog, Look, icon, text::model_name},
};

#[component]
pub fn DetailView() -> impl IntoView {
    let ctx = Ctx::get();
    // The last camera stays in place while the screen is on its way out.
    let camera = Memo::new(move |last: Option<&Camera>| {
        ctx.selected().and_then(|mac| ctx.camera(&mac)).or_else(|| last.cloned()).unwrap_or_default()
    });
    let mac = Memo::new(move |_| camera.read().mac.clone());
    let status = Memo::new(move |_| ctx.status(&mac.read()));
    let thumb = move || ctx.thumbs.with(|all| all.get(&*mac.read()).cloned());
    let picture = ctx.stage().detail.clone();
    // Nothing to wait for when the camera can't be reached; the veil says why.
    let source = Memo::new(move |_| {
        let mac = ctx.selected()?;
        let reachable = camera.read().streamable && status.get() != Status::Offline;
        reachable.then_some(Source::Live { mac })
    });
    let in_full = move || view! { <FullScreenActions mac status /> };
    view! {
        <section id="detail-view" class="view detail" hidden=move || ctx.selected().is_none()>
            <div class="detail-main">
                <header class="head">
                    <button
                        class="icon-btn framed"
                        id="back"
                        data-tip="All cameras (Esc)"
                        aria-label="Back to all cameras"
                        on:click=move |_| ctx.close_camera()
                    >
                        {icon("arrow-left")}
                    </button>
                    <div class="titles">
                        <h1 id="d-name">{move || camera.read().name.clone()}</h1>
                    </div>
                    <span class="pill" id="d-status" data-s=move || status.get().code()>
                        {move || status.get().label()}
                    </span>
                    <Restart mac camera />
                </header>
                <div class="theatre" id="theatre">
                    <div
                        class="screen"
                        id="screen"
                        data-fullscreen
                        data-s=move || status.get().code()
                        style:view-transition-name=move || transition_name(&mac.read())
                    >
                        <img id="d-thumb" alt="" src=thumb use:hosting=picture />
                        <div class="sheen"></div>
                        <Veil status />
                        <RecordingPill mac attr:id="d-rec" />
                        <Player source title=Signal::derive(move || camera.read().name.clone()) actions=in_full />
                        <i class="flash" id="flash"></i>
                    </div>
                </div>
                <Controls mac status />
                <Facts camera />
            </div>
            <SidePanels />
        </section>
    }
}

#[component]
fn Restart(mac: Memo<String>, camera: Memo<Camera>) -> impl IntoView {
    let ctx = Ctx::get();
    let [asking, busy] = [(); 2].map(|()| RwSignal::new(false));
    let tip = move || {
        if ctx.offline.get() { "Restarting needs the internet, and “Local network only” is on" } else { "Restart this camera" }
    };
    view! {
        <button
            class="btn"
            class:busy=busy
            id="restart"
            title=tip
            disabled=move || ctx.offline.get() || busy.get()
            on:click=move |_| asking.set(true)
        >
            {icon("power")}
            <span>"Restart"</span>
        </button>
        <Dialog open=asking dismiss=true attr:id="restart-ask">
            <h2>{move || format!("Restart {}?", camera.read().name)}</h2>
            <p>"It will be offline for about a minute. A recording that is running has a gap there."</p>
            <div class="row">
                <Button look=Look::Ghost attr:data-do="no" on:click=move |_| asking.set(false)>"Cancel"</Button>
                <Button
                    look=Look::Primary
                    attr:data-do="yes"
                    on:click=move |_| {
                        asking.set(false);
                        actions::restart(ctx, mac.get_untracked(), busy);
                    }
                >
                    "Restart"
                </Button>
            </div>
        </Dialog>
    }
}

#[component]
fn Controls(mac: Memo<String>, status: Memo<Status>) -> impl IntoView {
    let ctx = Ctx::get();
    let [busy, shot_busy, replay_busy] = [(); 3].map(|()| RwSignal::new(false));
    // What the button was asked to do, so it can say so while that takes time.
    let stopping = RwSignal::new(false);
    let recording = Memo::new(move |_| ctx.recordings.with(|all| all.contains_key(&*mac.read())));
    let saving = move || busy.get() && stopping.get();
    let not_live = move || status.get() != Status::Live;
    let record = move |_| {
        stopping.set(recording.get_untracked());
        actions::toggle_recording(ctx, mac.get_untracked(), busy);
    };
    let record_text = move || match (saving(), recording.get()) {
        (true, _) => "Saving…",
        (_, true) => "Stop recording",
        _ => "Record",
    };
    let replay = move |seconds: u32| {
        view! {
            <button
                data-seconds=seconds
                disabled=move || not_live() || replay_busy.get()
                on:click=move |_| actions::save_replay(ctx, mac.get_untracked(), seconds, replay_busy)
            >
                {format!("{seconds}s")}
            </button>
        }
    };
    view! {
        <div class="controls">
            <button
                class="btn record"
                class:busy=busy
                class:on=move || recording.get() || saving()
                id="record"
                disabled=move || !recording.get() && !busy.get() && not_live()
                on:click=record
            >
                <i class="dot"></i>
                <span>{record_text}</span>
            </button>
            <button
                class="btn"
                class:busy=shot_busy
                id="shot"
                disabled=not_live
                on:click=move |_| actions::take_screenshot(ctx, mac.get_untracked(), shot_busy)
            >
                {icon("camera")}
                <span>"Screenshot"</span>
            </button>
            <div class="replay" class:busy=replay_busy class:off=not_live id="replay" role="group" aria-label="Save recent video" hidden=move || !ctx.settings.read().recording.replay>
                <span>{icon("clock-counter-clockwise")} "Save last"</span>
                {replay(10)}
                {replay(30)}
                {replay(60)}
            </div>
        </div>
    }
}

/// Record, save and screenshot again, for full screen, where the page's own
/// buttons are out of sight.
#[component]
fn FullScreenActions(mac: Memo<String>, status: Memo<Status>) -> impl IntoView {
    let ctx = Ctx::get();
    let [busy, shot_busy, replay_busy] = [(); 3].map(|()| RwSignal::new(false));
    let recording = Memo::new(move |_| ctx.recordings.with(|all| all.contains_key(&*mac.read())));
    let not_live = move || status.get() != Status::Live;
    let label = move || {
        if recording.get() { "Stop recording" } else { "Record" }
    };
    view! {
        <span class="player-only-full">
            <button
                type="button"
                class="player-button"
                class:busy=busy
                aria-label=label
                title=label
                disabled=move || !recording.get() && not_live()
                on:click=move |_| actions::toggle_recording(ctx, mac.get_untracked(), busy)
            >
                {move || icon(if recording.get() { "stop" } else { "record" })}
            </button>
            <button
                type="button"
                class="player-button"
                class:busy=replay_busy
                aria-label="Save the last 30 seconds"
                title="Save the last 30 seconds"
                hidden=move || !ctx.settings.read().recording.replay
                disabled=not_live
                on:click=move |_| actions::save_replay(ctx, mac.get_untracked(), 30, replay_busy)
            >
                {icon("clock-counter-clockwise")}
            </button>
            <button
                type="button"
                class="player-button"
                class:busy=shot_busy
                aria-label="Take a screenshot"
                title="Take a screenshot"
                disabled=not_live
                on:click=move |_| actions::take_screenshot(ctx, mac.get_untracked(), shot_busy)
            >
                {icon("camera")}
            </button>
        </span>
    }
}

#[component]
fn Facts(camera: Memo<Camera>) -> impl IntoView {
    let fact = move |label: &'static str, read: fn(&Camera) -> &str| {
        let value = move || {
            let camera = camera.read();
            let value = read(&camera);
            if value.is_empty() { "Unknown".to_string() } else { value.to_string() }
        };
        view! {
            <div>
                <dt>{label}</dt>
                <dd>{value}</dd>
            </div>
        }
    };
    view! {
        <dl class="facts" id="facts">
            {fact("Model", |c| model_name(&c.model))}
            {fact("Firmware", |c| &c.firmware)}
            {fact("IP address", |c| &c.ip)}
            {fact("MAC address", |c| &c.mac)}
        </dl>
    }
}
