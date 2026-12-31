//! What can be set in the camera itself.

mod row;

use leptos::{prelude::*, task::spawn_local};

use self::row::Row;
use super::CameraPanel;
use crate::{
    api::{CameraControls, Control, ControlKind, ControlSheet},
    ctx::Ctx,
    dom,
    tauri::invoke,
    ui::*,
};

pub const PANEL: CameraPanel =
    CameraPanel::new("controls", "Settings", "sliders-horizontal", |mac| view! { <Controls mac /> }.into_any())
        .order(20);

const GROUPS: [&str; 5] = ["Picture", "Light", "Detection", "Sound", "Device"];

/// The controls by group. Groups nobody knows come last, in their own order.
fn grouped(controls: &[Control]) -> Vec<(String, Vec<Control>)> {
    let mut groups: Vec<(String, Vec<Control>)> = GROUPS.iter().map(|name| (name.to_string(), Vec::new())).collect();
    for control in controls.iter().filter(|c| c.kind != ControlKind::Unknown) {
        match groups.iter_mut().find(|(name, _)| *name == control.group) {
            Some((_, group)) => group.push(control.clone()),
            None => groups.push((control.group.clone(), vec![control.clone()])),
        }
    }
    groups.retain(|(_, group)| !group.is_empty());
    groups
}

#[component]
fn Controls(mac: String) -> impl IntoView {
    let ctx = Ctx::get();
    let mac = StoredValue::new(mac);
    let sheet = RwSignal::new(None::<Result<ControlSheet, String>>);
    let ticket = StoredValue::new(0_u32);
    let load = move || {
        ticket.update_value(|n| *n += 1);
        let mine = ticket.get_value();
        sheet.set(None);
        spawn_local(async move {
            let reply = invoke(CameraControls { mac: mac.get_value() }).await;
            if ticket.try_get_value() == Some(mine) {
                sheet.set(Some(reply));
            }
        });
    };
    // Some settings go through Wyze's cloud and are only there with it.
    Effect::new(move |_| {
        ctx.offline.track();
        untrack(load);
    });
    let loading = Memo::new(move |_| sheet.read().is_none());

    let content = move || match sheet.get() {
        None => view! { <Waiting /> }.into_any(),
        Some(Err(error)) => view! {
            <Empty icon="warning" title="Couldn’t read the settings" text=error>
                <Button small=true attr:id="controls-again" on:click=move |_| load()>"Try again"</Button>
            </Empty>
        }
        .into_any(),
        Some(Ok(sheet)) => {
            let groups = grouped(&sheet.controls);
            let none = groups.is_empty();
            let group = |(name, controls): (String, Vec<Control>)| {
                view! {
                    <section>
                        <h3>{name}</h3>
                        {controls.into_iter().map(|control| view! { <Row mac control /> }).collect_view()}
                    </section>
                }
            };
            view! {
                {none.then(|| view! { <p class="controls-none">"This app can’t change any settings of this camera right now."</p> })}
                {groups.into_iter().map(group).collect_view()}
                <section>
                    <h3>"About this camera"</h3>
                    <dl class="controls-facts">
                        {sheet.info.into_iter().map(|fact| {
                            let value = if fact.label == "Model" { text::model_name(&fact.value).to_string() } else { fact.value };
                            view! {
                                <div>
                                    <dt>{fact.label}</dt>
                                    <dd>{value}</dd>
                                </div>
                            }
                        }).collect_view()}
                    </dl>
                </section>
            }
            .into_any()
        }
    };
    view! {
        <header>
            <div>
                <h2>"Camera settings"</h2>
                <p>"Saved in the camera itself"</p>
            </div>
            <IconButton
                icon="arrows-clockwise"
                label="Read the settings again"
                spin=loading
                disabled=loading
                attr:id="controls-refresh"
                on:click=move |_| load()
            />
        </header>
        <div class="controls-sheet" id="controls-sheet" aria-busy=move || flag(loading.get())>{content}</div>
    }
}

#[component]
fn Waiting() -> impl IntoView {
    let slow = RwSignal::new(false);
    spawn_local(async move {
        dom::sleep(5_000).await;
        slow.try_set(true);
    });
    view! {
        <p class="controls-none" role="status">
            {move || if slow.get() { "Still waiting. A camera with a weak connection takes longer." } else { "Asking the camera" }}
        </p>
        {(0..7).map(|_| view! {
            <div class="controls-bone">
                <Skeleton class="controls-bone-label" />
                <Skeleton class="controls-bone-switch" />
            </div>
        }).collect_view()}
    }
}
