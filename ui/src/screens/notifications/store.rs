//! The history. It lives as long as the app, so the badge counts while the
//! screen is closed.

use leptos::{prelude::*, task::spawn_local};

use crate::{
    api::{
        ClearNotifications, ListNotifications, MarkNotificationsRead, MuteChanged, MuteNotifications, MutedUntil, Note,
        NoteKind, NotificationSent,
    },
    ctx::Ctx,
    tauri::{invoke, listen},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Loading,
    Ready,
    Failed(String),
}

/// What to show. Kept while the screen is closed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    pub kind: Option<NoteKind>,
    pub mac: Option<String>,
    pub unread: bool,
}

impl Filter {
    pub fn is_set(&self) -> bool {
        *self != Self::default()
    }

    pub fn lets(&self, note: &Note) -> bool {
        self.kind.is_none_or(|kind| kind == note.kind)
            && self.mac.as_ref().is_none_or(|mac| *mac == note.mac)
            && !(self.unread && note.read)
    }
}

#[derive(Clone, Copy)]
pub struct Notes {
    /// Newest first.
    pub list: RwSignal<Vec<Note>>,
    pub phase: RwSignal<Phase>,
    pub unread: Memo<usize>,
    pub filter: RwSignal<Filter>,
    pub clearing: RwSignal<bool>,
    /// When the quiet hour ends.
    pub muted: RwSignal<Option<f64>>,
    pub muting: RwSignal<bool>,
}

impl Notes {
    pub fn get() -> Self {
        expect_context()
    }

    pub fn setup(_: Ctx) {
        let list = RwSignal::new(Vec::new());
        let notes = Self {
            list,
            phase: RwSignal::new(Phase::Loading),
            unread: Memo::new(move |_| list.with(|all: &Vec<Note>| all.iter().filter(|n| !n.read).count())),
            filter: RwSignal::default(),
            clearing: RwSignal::new(false),
            muted: RwSignal::new(None),
            muting: RwSignal::new(false),
        };
        provide_context(notes);
        listen::<NotificationSent>(move |note| notes.list.update(|all| add(all, note)));
        listen::<MuteChanged>(move |now| notes.muted.set(now.until));
        spawn_local(async move {
            if let Ok(until) = invoke(MutedUntil {}).await {
                notes.muted.set(until);
            }
        });
        notes.load();
    }

    pub fn load(self) {
        self.phase.set(Phase::Loading);
        spawn_local(async move {
            match invoke(ListNotifications {}).await {
                Ok(saved) => {
                    // Some may have arrived in the meantime.
                    self.list.update(|all| saved.into_iter().for_each(|note| add(all, note)));
                    self.phase.set(Phase::Ready);
                }
                Err(error) => self.phase.set(Phase::Failed(error)),
            }
        });
    }

    pub fn mark_all(self, ctx: Ctx) {
        let unread: Vec<String> =
            self.list.with_untracked(|all| all.iter().filter(|n| !n.read).map(|n| n.id.clone()).collect());
        if unread.is_empty() {
            return;
        }
        self.mark(ctx, unread, true);
    }

    pub fn mark_one(self, ctx: Ctx, id: &str) {
        if self.list.with_untracked(|all| all.iter().any(|n| n.id == id && !n.read)) {
            self.mark(ctx, vec![id.to_string()], false);
        }
    }

    fn mark(self, ctx: Ctx, ids: Vec<String>, all: bool) {
        self.set_read(&ids, true);
        spawn_local(async move {
            let command = MarkNotificationsRead { ids: (!all).then(|| ids.clone()) };
            let failed = if all { "Couldn’t mark them as read" } else { "Couldn’t mark that as read" };
            if ctx.attempt(command, failed).await.is_none() {
                self.set_read(&ids, false);
            }
        });
    }

    /// Holds notifications back for some minutes; 0 ends that.
    pub fn mute(self, ctx: Ctx, minutes: u32) {
        self.muting.set(true);
        spawn_local(async move {
            if let Some(until) = ctx.attempt(MuteNotifications { minutes }, "Couldn’t change that").await {
                self.muted.set(until);
            }
            self.muting.set(false);
        });
    }

    fn set_read(self, ids: &[String], read: bool) {
        self.list.update(|all| all.iter_mut().filter(|n| ids.contains(&n.id)).for_each(|n| n.read = read));
    }

    pub fn clear(self, ctx: Ctx) {
        let ids: Vec<String> = self.list.with_untracked(|all| all.iter().map(|n| n.id.clone()).collect());
        self.clearing.set(true);
        spawn_local(async move {
            if ctx.attempt(ClearNotifications {}, "Couldn’t clear the notifications").await.is_some() {
                self.list.update(|all| all.retain(|n| !ids.contains(&n.id)));
                self.filter.set(Filter::default());
            }
            self.clearing.set(false);
        });
    }
}

/// Puts a note in its place by time, unless it is there already.
fn add(all: &mut Vec<Note>, note: Note) {
    if !all.iter().any(|n| n.id == note.id) {
        let at = all.partition_point(|n| n.ts > note.ts);
        all.insert(at, note);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: &str, ts: f64, kind: NoteKind, read: bool) -> Note {
        let text = String::new;
        Note { id: id.into(), ts, kind, mac: "a".into(), camera: text(), title: text(), body: text(), read }
    }

    #[test]
    fn stays_sorted_without_doubles() {
        let mut all = Vec::new();
        for (id, ts) in [("b", 2.0), ("c", 3.0), ("a", 1.0), ("b", 2.0)] {
            add(&mut all, note(id, ts, NoteKind::Motion, false));
        }
        assert_eq!(all.iter().map(|n| n.id.as_str()).collect::<String>(), "cba");
    }

    #[test]
    fn filters_combine() {
        let seen = note("a", 1.0, NoteKind::Motion, true);
        let filter = |kind, mac: Option<&str>, unread| Filter { kind, mac: mac.map(Into::into), unread };
        assert!(filter(None, None, false).lets(&seen) && filter(Some(NoteKind::Motion), Some("a"), false).lets(&seen));
        assert!(!filter(Some(NoteKind::Person), Some("a"), false).lets(&seen));
        assert!(!filter(None, Some("b"), false).lets(&seen) && !filter(None, None, true).lets(&seen));
    }
}
