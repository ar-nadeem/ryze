//! Screenshot, record and save-the-last-seconds. They work from a card in the
//! grid as well as from the open camera.

use leptos::{prelude::*, task::spawn_local};
use wasm_bindgen::JsCast;
use web_sys::Element;

use crate::{
    api::{ControlValue, Folder, SaveReplay, Screenshot, SetCameraControl, StartRecording, StopRecording, ToastKind},
    ctx::{Ctx, Place},
    dom,
};

pub fn take_screenshot(ctx: Ctx, mac: String, busy: RwSignal<bool>) {
    busy.set(true);
    spawn_local(async move {
        let done = ctx.attempt(Screenshot { mac: mac.clone() }, "Couldn’t take a screenshot").await;
        busy.try_set(false);
        let Some(path) = done else { return };
        let picture = match &*ctx.place.read_untracked() {
            Place::Detail(_) => dom::by_id("flash").map(JsCast::unchecked_into::<Element>),
            _ => ctx.stage().card(&mac).canvas.parent_element().and_then(|card| card.query_selector(".sheen").ok()?),
        };
        if let Some(picture) = picture.filter(|_| !ctx.calm()) {
            dom::flash(&picture);
        }
        ctx.toast(ToastKind::Ok, "Screenshot saved", path, ctx.folder_action(Folder::Screenshots));
    });
}

pub fn toggle_recording(ctx: Ctx, mac: String, busy: RwSignal<bool>) {
    busy.set(true);
    let stopping = ctx.recordings.with_untracked(|r| r.contains_key(&mac));
    spawn_local(async move {
        if stopping {
            let saved = ctx.attempt(StopRecording { mac }, "The recording wasn’t saved").await;
            if let Some(path) = saved {
                ctx.toast(ToastKind::Ok, "Recording saved", path, ctx.folder_action(Folder::Videos));
            }
        } else {
            ctx.attempt(StartRecording { mac }, "Couldn’t start recording").await;
        }
        busy.try_set(false);
    });
}

pub fn save_replay(ctx: Ctx, mac: String, seconds: u32, busy: RwSignal<bool>) {
    busy.set(true);
    spawn_local(async move {
        let saved = ctx.attempt(SaveReplay { mac, seconds }, "Couldn’t save the replay").await;
        busy.try_set(false);
        if let Some(path) = saved {
            let title = format!("Saved the last {seconds} seconds");
            ctx.toast(ToastKind::Ok, title, path, ctx.folder_action(Folder::Videos));
        }
    });
}

/// Through the cloud, so it also works on a camera that hangs.
pub fn restart(ctx: Ctx, mac: String, busy: RwSignal<bool>) {
    busy.set(true);
    let name = ctx.camera(&mac).map(|c| c.name).unwrap_or_default();
    spawn_local(async move {
        let order = SetCameraControl { mac, id: "restart".into(), value: ControlValue::Bool(true) };
        let done = ctx.attempt(order, "Couldn’t restart the camera").await;
        busy.try_set(false);
        if done.is_some() {
            ctx.toast(ToastKind::Ok, format!("{name} is restarting"), "It comes back by itself in about a minute.", None);
        }
    });
}
