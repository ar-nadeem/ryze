//! Example screen: names the room of each camera. Copy this folder into
//! `src/screens` to see it run.

use leptos::{prelude::*, task::spawn_local};

use super::Screen;
use crate::{
    api::{AppInfo, Info, NotificationSent},
    ctx::Ctx,
    tauri::{invoke, listen},
    ui::*,
};

pub const SCREEN: Screen = Screen::new("rooms", "Rooms", "house-line", || view! { <Rooms /> }.into_any())
    .order(50)
    .badge(|ctx| ctx.cameras.read().iter().filter(|c| room(ctx, &c.mac).is_empty()).count());

fn room(ctx: Ctx, mac: &str) -> String {
    ctx.settings.read().rooms.get(mac).cloned().unwrap_or_default()
}

#[component]
fn Rooms() -> impl IntoView {
    let ctx = Ctx::get();

    // Load when the screen opens: None while waiting, then what came of it.
    let info = RwSignal::new(None::<Result<Info, String>>);
    let load = move || {
        info.set(None);
        spawn_local(async move {
            // `try_set`, because the screen may be closed by now.
            info.try_set(Some(invoke(AppInfo {}).await));
        });
    };
    load();

    // Stops by itself when the screen closes.
    let last = RwSignal::new(String::new());
    listen::<NotificationSent>(move |note| last.set(note.title));

    let clearing = RwSignal::new(false);
    let volume = Signal::derive(move || f64::from(ctx.settings.read().audio.volume));
    let motion = Signal::derive(move || ctx.settings.read().appearance.reduce_motion);

    view! {
        <Page
            title="Rooms"
            detail=move || format!("{} cameras", ctx.cameras.read().len())
            actions=move || view! {
                <Button look=Look::Ghost icon="trash" on:click=move |_| clearing.set(true)>"Clear all"</Button>
                <IconButton icon="arrows-clockwise" label="Load again" framed=true on:click=move |_| load() />
            }
        >
            <Panel title="Cameras" note="Used for searching and sorting.">
                <For each=move || ctx.cameras.get() key=|c| c.mac.clone() let:camera>
                    <RoomLine mac=camera.mac name=camera.name />
                </For>
            </Panel>
            <Panel title="Sound and motion">
                <Line label="Volume" note=move || format!("{}%", volume.get())>
                    <Slider
                        label="Volume"
                        value=volume
                        on_change=move |v: f64| ctx.save_settings(|s| s.audio.volume = v as u32)
                    />
                </Line>
                <Line label="Less motion">
                    <Switch
                        checked=motion
                        on_change=move |on| ctx.save_settings(|s| s.appearance.reduce_motion = on)
                        attr:aria-label="Less motion"
                    />
                </Line>
            </Panel>
            <Panel title="This app">
                {move || match info.get() {
                    None => view! { <Skeleton class="rooms-wait" /> }.into_any(),
                    Some(Ok(info)) => view! { <p class="rooms-version">"Version " {info.version}</p> }.into_any(),
                    Some(Err(error)) => view! {
                        <Banner text=error>
                            <Button small=true on:click=move |_| load()>"Try again"</Button>
                        </Banner>
                    }
                    .into_any(),
                }}
            </Panel>
            <Confirm
                open=clearing
                title="Clear all rooms?"
                text="The cameras themselves stay as they are."
                yes="Clear"
                on_yes=move |()| ctx.save_settings(|s| s.rooms.clear())
            />
        </Page>
    }
}

#[component]
fn RoomLine(mac: String, name: String) -> impl IntoView {
    let ctx = Ctx::get();
    let mac = StoredValue::new(mac);
    let status = Memo::new(move |_| mac.with_value(|mac| ctx.status(mac)));
    let save = move |text: String| ctx.save_settings(|s| drop(s.rooms.insert(mac.get_value(), text)));
    view! {
        <Line label=name note=move || status.get().label()>
            <TextField
                label="Room"
                placeholder="Room"
                value=Signal::derive(move || mac.with_value(|mac| room(ctx, mac)))
                on_change=save
            />
            <Button small=true icon="play" on:click=move |_| ctx.open_camera(&mac.get_value())>"Watch"</Button>
        </Line>
    }
}
