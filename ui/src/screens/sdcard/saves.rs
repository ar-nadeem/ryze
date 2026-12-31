//! Parts of an SD card being saved. This goes on while the screen is closed.
//! A camera plays its card to one viewer at a time, so parts of the same camera
//! wait for each other here.

use leptos::{prelude::*, task::spawn_local};

use crate::day::{MINUTE, clock};
use crate::{
    api::{CancelSd, Folder, SaveSd, SdSave, SdSaveState, SdSaving, ToastKind},
    ctx::{Action, Ctx, Place},
    screens,
    tauri::{invoke, listen},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Another part of the same camera goes first.
    Waiting,
    /// Asked for, but without a number yet.
    Starting,
    Running,
    /// Told to stop.
    Stopping,
    Done,
    Failed,
    Cancelled,
}

impl Step {
    /// It has the camera's card, or is about to.
    pub fn active(self) -> bool {
        matches!(self, Self::Starting | Self::Running | Self::Stopping)
    }

    pub fn over(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Save {
    pub key: u32,
    /// From Rust.
    id: Option<u32>,
    pub mac: String,
    pub camera: String,
    pub start: f64,
    pub end: f64,
    pub step: Step,
    pub done_ms: f64,
    pub total_ms: f64,
    pub left_ms: Option<f64>,
    pub detail: String,
}

impl Save {
    pub fn times(&self) -> String {
        // Minutes alone would make a short part "9:19 PM to 9:19 PM".
        let words = if self.end - self.start < 5.0 * MINUTE { crate::ui::text::time } else { clock };
        format!("{} to {}", words(self.start), words(self.end))
    }
}

#[derive(Clone, Copy)]
pub struct Saves {
    ctx: Ctx,
    /// Oldest first.
    pub all: RwSignal<Vec<Save>>,
    keys: StoredValue<u32>,
    /// For the next time the screen opens.
    pub last_camera: StoredValue<Option<String>>,
}

impl Saves {
    pub fn get() -> Self {
        expect_context()
    }

    /// Called once, at the start of the app.
    pub fn provide(ctx: Ctx) {
        let saves =
            Self { ctx, all: RwSignal::default(), keys: StoredValue::new(0), last_camera: StoredValue::new(None) };
        provide_context(saves);
        listen::<SdSaving>(move |news| saves.receive(news));
    }

    fn key(self) -> u32 {
        self.keys.update_value(|n| *n += 1);
        self.keys.get_value()
    }

    pub fn going(self) -> usize {
        self.all.with(|all| all.iter().filter(|s| !s.step.over()).count())
    }

    /// The part that has this camera's card now.
    pub fn holding(self, mac: &str) -> Option<Save> {
        self.all.with(|all| all.iter().find(|s| s.mac == mac && s.step.active()).cloned())
    }

    pub fn add(self, mac: String, start: f64, end: f64) {
        let save = Save {
            key: self.key(),
            id: None,
            camera: self
                .ctx
                .cameras
                .with_untracked(|all| all.iter().find(|c| c.mac == mac).map(|c| c.name.clone()).unwrap_or_default()),
            mac,
            start,
            end,
            step: Step::Waiting,
            done_ms: 0.0,
            total_ms: end - start,
            left_ms: None,
            detail: String::new(),
        };
        self.all.update(|all| all.push(save));
        self.next();
    }

    pub fn again(self, key: u32) {
        let old = self.all.with_untracked(|all| all.iter().find(|s| s.key == key).cloned());
        if let Some(old) = old {
            self.remove(key);
            self.add(old.mac, old.start, old.end);
        }
    }

    pub fn remove(self, key: u32) {
        self.all.update(|all| all.retain(|s| s.key != key));
    }

    pub fn remove_finished(self) {
        self.all.update(|all| all.retain(|s| !s.step.over()));
    }

    fn edit(self, key: u32, change: impl FnOnce(&mut Save)) {
        self.all.update(|all| {
            if let Some(save) = all.iter_mut().find(|s| s.key == key) {
                change(save);
            }
        });
    }

    /// Starts everything that has its camera to itself.
    fn next(self) {
        loop {
            let ready = self.all.with_untracked(|all| {
                let free = |mac: &str| !all.iter().any(|s| s.mac == mac && s.step.active());
                all.iter().find(|s| s.step == Step::Waiting && free(&s.mac)).cloned()
            });
            let Some(save) = ready else { return };
            self.edit(save.key, |s| s.step = Step::Starting);
            spawn_local(self.start(save));
        }
    }

    async fn start(self, save: Save) {
        let reply = invoke(SaveSd { mac: save.mac, start: save.start, end: save.end }).await;
        let step = self.all.with_untracked(|all| all.iter().find(|s| s.key == save.key).map(|s| s.step));
        match reply {
            Ok(id) => {
                self.edit(save.key, |s| {
                    s.id = Some(id);
                    if s.step == Step::Starting {
                        s.step = Step::Running;
                    }
                });
                if step == Some(Step::Stopping) {
                    self.stop(save.key, id).await;
                }
            }
            // Cancelled before it started, so there is nothing to complain about.
            Err(_) if step == Some(Step::Stopping) => self.finish(save.key, Step::Cancelled, String::new()),
            Err(error) => self.finish(save.key, Step::Failed, error),
        }
    }

    pub fn cancel(self, key: u32) {
        let save = self.all.with_untracked(|all| all.iter().find(|s| s.key == key).cloned());
        let Some(save) = save else { return };
        match (save.step, save.id) {
            (Step::Waiting, _) => self.remove(key),
            (Step::Starting, _) => self.edit(key, |s| s.step = Step::Stopping),
            (Step::Running, Some(id)) => {
                self.edit(key, |s| s.step = Step::Stopping);
                spawn_local(self.stop(key, id));
            }
            _ => {}
        }
    }

    async fn stop(self, key: u32, id: u32) {
        let stopped = self.ctx.attempt(CancelSd { id }, "Couldn’t stop saving").await.is_some();
        let over = self.all.with_untracked(|all| all.iter().any(|s| s.key == key && s.step.over()));
        match (over, stopped) {
            (true, _) => {}
            (_, true) => self.finish(key, Step::Cancelled, String::new()),
            (_, false) => self.edit(key, |s| s.step = Step::Running),
        }
    }

    fn receive(self, news: SdSave) {
        // News can overtake the reply that has the number.
        let known = self.all.with_untracked(|all| {
            all.iter()
                .find(|s| s.id == Some(news.id))
                .or_else(|| all.iter().find(|s| s.id.is_none() && s.mac == news.mac && s.step.active()))
                .map(|s| (s.key, s.step))
        });
        let Some((key, step)) = known else {
            // Started before the page was loaded again.
            if news.state == SdSaveState::Running {
                let camera = self.ctx.camera(&news.mac).map(|c| c.name).unwrap_or_default();
                let save = Save {
                    key: self.key(),
                    id: Some(news.id),
                    mac: news.mac,
                    camera,
                    start: news.start,
                    end: news.end,
                    step: Step::Running,
                    done_ms: news.done_ms,
                    total_ms: news.total_ms,
                    left_ms: news.left_ms,
                    detail: news.detail,
                };
                self.all.update(|all| all.push(save));
            }
            return;
        };
        if step.over() {
            return;
        }
        self.edit(key, |s| {
            s.id = Some(news.id);
            s.done_ms = news.done_ms;
            s.total_ms = news.total_ms;
            s.left_ms = news.left_ms;
            if s.step == Step::Starting {
                s.step = Step::Running;
            }
        });
        match news.state {
            SdSaveState::Running => {}
            SdSaveState::Done => self.finish(key, Step::Done, news.detail),
            SdSaveState::Failed => self.finish(key, Step::Failed, news.detail),
            SdSaveState::Cancelled => self.finish(key, Step::Cancelled, news.detail),
        }
    }

    fn finish(self, key: u32, step: Step, detail: String) {
        self.edit(key, |s| {
            s.step = step;
            s.detail = detail;
        });
        self.next();
        // On the screen itself the list says so.
        if self.ctx.place.with_untracked(|p| matches!(p, Place::Page(id) if id == super::ID)) {
            return;
        }
        let save = self.all.with_untracked(|all| all.iter().find(|s| s.key == key).cloned());
        let Some(save) = save else { return };
        let what = format!("{}, {}", save.camera, save.times());
        match step {
            Step::Done => {
                let action = Action::new("Show it", move || self.show_saved());
                self.ctx.toast(ToastKind::Ok, "Saved from the SD card", what, Some(action));
            }
            Step::Failed => {
                self.ctx.toast(
                    ToastKind::Error,
                    "Couldn’t save from the SD card",
                    format!("{what}. {}", save.detail),
                    None,
                );
            }
            _ => {}
        }
    }

    /// The library, or the folder in a build without one.
    pub fn show_saved(self) {
        if screens::all().iter().any(|s| s.id == "library") {
            self.ctx.go("library", None);
        } else {
            self.ctx.open_folder(Folder::Videos);
        }
    }
}
