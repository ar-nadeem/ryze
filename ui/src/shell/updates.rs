//! New versions: a word when there is one, a place in the sidebar until it is
//! installed, and the question before that happens.

use leptos::{prelude::*, task::spawn_local};

use crate::{
    api::{CheckUpdate, InstallUpdate, ToastKind, UpdateStatus, UpdateStep},
    ctx::{Action, Ctx},
    tauri::invoke,
    ui::{Dialog, icon},
};

#[derive(Clone, Copy)]
pub struct Updates {
    pub status: RwSignal<UpdateStatus>,
    asking: RwSignal<bool>,
    /// The version that was announced last.
    told: StoredValue<String>,
}

impl Updates {
    pub fn provide() -> Self {
        let updates = Self {
            status: RwSignal::default(),
            asking: RwSignal::new(false),
            told: StoredValue::default(),
        };
        provide_context(updates);
        updates
    }

    pub fn get() -> Self {
        expect_context()
    }

    pub fn receive(self, ctx: Ctx, next: UpdateStatus) {
        let news = next.step == UpdateStep::Available && self.told.with_value(|told| *told != next.version);
        if news {
            self.told.set_value(next.version.clone());
            let show = Action::new("Update now", move || self.asking.set(true));
            ctx.toast(ToastKind::Ok, format!("Ryze {} is available", next.version), "Install it now, or later from the sidebar.", Some(show));
        }
        if next.step == UpdateStep::Failed && self.status.read_untracked().step.is_installing() {
            ctx.toast(ToastKind::Error, "Couldn’t update", next.problem.clone(), None);
        }
        self.status.set(next);
    }

    pub fn check(self, ctx: Ctx) {
        spawn_local(async move {
            if let Ok(status) = invoke(CheckUpdate {}).await {
                self.receive(ctx, status);
            }
        });
    }

    pub fn ask(self) {
        self.asking.set(true);
    }

    fn install(self, ctx: Ctx) {
        self.asking.set(false);
        spawn_local(async move {
            if let Ok(status) = invoke(InstallUpdate {}).await {
                self.receive(ctx, status);
            }
        });
    }
}

/// What the sidebar and the settings say about it.
pub fn describe(status: &UpdateStatus) -> String {
    match (status.step, status.percent) {
        (UpdateStep::Idle, _) => String::new(),
        (UpdateStep::Checking, _) => "Looking for a new version…".into(),
        (UpdateStep::Newest, _) => "This is the newest version.".into(),
        (UpdateStep::Available, _) => format!("Ryze {} is available", status.version),
        (UpdateStep::Downloading, Some(percent)) => format!("Downloading, {percent}%"),
        (UpdateStep::Downloading, None) => "Downloading…".into(),
        (UpdateStep::Installing, _) => "Installing. Ryze opens again by itself.".into(),
        (UpdateStep::Failed, _) => status.problem.clone(),
    }
}

/// In the sidebar, while there is something to install.
#[component]
pub fn Entry() -> impl IntoView {
    let updates = Updates::get();
    let step = Memo::new(move |_| updates.status.read().step);
    let failed = move || step.get() == UpdateStep::Failed && !updates.status.read().version.is_empty();
    let label = move || match step.get() {
        UpdateStep::Failed => "Try the update again".into(),
        UpdateStep::Available => format!("Update to {}", updates.status.read().version),
        UpdateStep::Installing => "Installing…".into(),
        _ => describe(&updates.status.read()),
    };
    view! {
        <button
            class="nav update"
            id="update"
            hidden=move || step.get() != UpdateStep::Available && !step.get().is_installing() && !failed()
            disabled=move || step.get().is_installing()
            data-tip=label
            on:click=move |_| updates.ask()
        >
            {icon("download-simple")}
            <span>{label}</span>
        </button>
    }
}

#[component]
pub fn Question() -> impl IntoView {
    let ctx = Ctx::get();
    let updates = Updates::get();
    let text = move || {
        let saved = if ctx.recordings.read().is_empty() { "" } else { " Anything still recording is saved first." };
        format!("The app downloads the new version, closes, and opens again.{saved}")
    };
    let notes = move || Some(updates.status.read().notes.trim().to_string()).filter(|notes| !notes.is_empty());
    view! {
        <Dialog open=updates.asking dismiss=true>
            <h2>{move || format!("Update to Ryze {}?", updates.status.read().version)}</h2>
            <p>{text}</p>
            {move || notes().map(|notes| view! { <p class="update-notes">{notes}</p> })}
            <div class="row">
                <button type="button" class="btn ghost" id="update-later" on:click=move |_| updates.asking.set(false)>
                    "Later"
                </button>
                <button type="button" class="btn primary" id="update-now" on:click=move |_| updates.install(ctx)>
                    "Update now"
                </button>
            </div>
        </Dialog>
    }
}
