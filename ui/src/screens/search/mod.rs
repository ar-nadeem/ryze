//! What Wyze's cloud noticed at all cameras, by date, camera, room and
//! category.

mod card;
mod filters;
mod media;
mod view;

use std::collections::HashSet;

use js_sys::Date;
use leptos::{prelude::*, task::spawn_local};

use self::{
    filters::{Filters, Query},
    media::Pictures,
};
use super::Screen;
use crate::{
    api::{FoundEvent, SearchEvents},
    ctx::Ctx,
    dom,
    media::when_seen,
    tauri::invoke,
    ui::*,
};

pub const SCREEN: Screen = Screen::new("search", "Events", "person-simple-walk", || view! { <Events /> }.into_any())
    .order(15)
    .setup(Filters::provide)
    .cloud("Events come from the camera maker’s cloud. Live video, recordings on SD cards and your library still work.");

/// Events asked for at a time.
const PAGE: u32 = 60;

#[derive(Clone, Debug, PartialEq)]
enum Status {
    Loading,
    Ready,
    Failed(String),
}

#[derive(Clone, Copy)]
struct Found {
    ctx: Ctx,
    filters: Filters,
    /// Newest first.
    events: RwSignal<Vec<FoundEvent>>,
    status: RwSignal<Status>,
    /// The same for the next page.
    more: RwSignal<Status>,
    /// There may be older ones.
    older: RwSignal<bool>,
    ticket: StoredValue<u32>,
    pictures: Pictures,
    /// Place of the open event in the list.
    open: RwSignal<Option<usize>>,
}

impl Found {
    fn new(ctx: Ctx) -> Self {
        Self {
            ctx,
            filters: Filters::get(),
            events: RwSignal::default(),
            status: RwSignal::new(Status::Loading),
            more: RwSignal::new(Status::Ready),
            older: RwSignal::new(false),
            ticket: StoredValue::new(0),
            pictures: Pictures::new(),
            open: RwSignal::new(None),
        }
    }

    async fn ask(query: &Query, to: f64) -> Result<Vec<FoundEvent>, String> {
        invoke(SearchEvents {
            macs: query.macs.clone(),
            from: query.from,
            to: to.round(),
            kinds: query.kinds.clone(),
            limit: PAGE,
        })
        .await
    }

    /// Starts over with these filters.
    fn load(self, query: Query) {
        self.ticket.update_value(|n| *n += 1);
        let mine = self.ticket.get_value();
        self.status.set(Status::Loading);
        self.more.set(Status::Ready);
        spawn_local(async move {
            // Several categories in a row are one question.
            dom::sleep(200).await;
            if self.ticket.try_get_value() != Some(mine) {
                return;
            }
            let reply = Self::ask(&query, query.to.unwrap_or_else(Date::now)).await;
            if self.ticket.try_get_value() != Some(mine) {
                return;
            }
            match reply {
                Ok(events) => {
                    self.older.set(events.len() >= PAGE as usize);
                    self.events.set(events);
                    self.status.set(Status::Ready);
                }
                Err(error) => {
                    self.older.set(false);
                    self.events.set(Vec::new());
                    self.status.set(Status::Failed(error));
                }
            }
        });
    }

    fn load_older(self, query: Query) {
        let busy = *self.more.read_untracked() == Status::Loading || *self.status.read_untracked() != Status::Ready;
        let Some(last) = self.events.with_untracked(|all| all.last().map(|e| e.event.ts)) else { return };
        if busy || !self.older.get_untracked() {
            return;
        }
        let mine = self.ticket.get_value();
        self.more.set(Status::Loading);
        spawn_local(async move {
            // Including that moment, because two cameras can share it.
            let reply = Self::ask(&query, last).await;
            if self.ticket.try_get_value() != Some(mine) {
                return;
            }
            match reply {
                Ok(next) => {
                    let full = next.len() >= PAGE as usize;
                    let mut fresh = 0;
                    self.events.update(|all| {
                        let known: HashSet<(String, String)> = all.iter().map(key).collect();
                        let next: Vec<_> = next.into_iter().filter(|e| !known.contains(&key(e))).collect();
                        fresh = next.len();
                        all.extend(next);
                    });
                    self.older.set(full && fresh > 0);
                    self.more.set(Status::Ready);
                }
                Err(error) => self.more.set(Status::Failed(error)),
            }
        });
    }
}

fn key(event: &FoundEvent) -> (String, String) {
    (event.mac.clone(), event.event.id.clone())
}

/// A line in the grid.
#[derive(Clone, PartialEq)]
enum Row {
    Day(String),
    Event(usize, FoundEvent),
}

fn rows(events: &[FoundEvent]) -> Vec<Row> {
    let mut last = String::new();
    let mut rows = Vec::with_capacity(events.len() + 8);
    for (i, event) in events.iter().enumerate() {
        let day = text::day(event.event.ts);
        if day != last {
            rows.push(Row::Day(day.clone()));
            last = day;
        }
        rows.push(Row::Event(i, event.clone()));
    }
    rows
}

#[component]
fn Events() -> impl IntoView {
    let ctx = Ctx::get();
    let found = Found::new(ctx);
    let filters = found.filters;
    let query = filters.query(ctx);
    let again = RwSignal::new(());
    let any_camera = Memo::new(move |_| !ctx.cameras.read().is_empty());
    Effect::new(move |_| {
        again.track();
        let query = query.get();
        if any_camera.get() && !ctx.offline.get() {
            found.load(query);
        }
    });

    let loading = Memo::new(move |_| *found.status.read() == Status::Loading);
    let count = Memo::new(move |_| found.events.read().len());
    let detail = move || match (&*found.status.read(), count.get()) {
        (Status::Loading, 0) if any_camera.get() => "Looking for events".to_string(),
        (_, 0) | (Status::Failed(_), _) => "What the cloud noticed at your cameras".to_string(),
        (_, 1) => format!("1 event {}", filters.when()),
        (_, n) if found.older.get() => format!("The latest {n} events {}", filters.when()),
        (_, n) => format!("{n} events {}", filters.when()),
    };

    let content = move || {
        if !any_camera.get() {
            return view! {
                <Empty icon="video-camera" title="No cameras yet" text="Events show up here once your account has a camera." />
            }
            .into_any();
        }
        let empty = Memo::new(move |_| count.get() == 0);
        let failure = Memo::new(move |_| match &*found.status.read() {
            Status::Failed(error) => Some(error.clone()),
            _ => None,
        });
        view! {
            {move || match (failure.get(), empty.get(), loading.get()) {
                (Some(error), ..) => view! {
                    <Empty icon="warning" title="Couldn’t load events" text=error>
                        <Button attr:id="search-again" on:click=move |_| again.set(())>"Try again"</Button>
                    </Empty>
                }
                .into_any(),
                (_, true, true) => view! { <Waiting /> }.into_any(),
                (_, true, false) => view! { <Nothing filters /> }.into_any(),
                _ => ().into_any(),
            }}
            <div class="search-grid" class:stale=loading hidden=empty aria-busy=move || flag(loading.get())>
                <For
                    each=move || rows(&found.events.read())
                    key=|row| match row {
                        Row::Day(day) => (day.clone(), String::new()),
                        Row::Event(_, event) => key(event),
                    }
                    let:row
                >
                    {match row {
                        Row::Day(day) => view! { <h3 class="search-day">{day}</h3> }.into_any(),
                        Row::Event(place, event) => view! { <card::Card found place event /> }.into_any(),
                    }}
                </For>
            </div>
            <More found query />
        }
        .into_any()
    };

    view! {
        <Page
            title="Events"
            detail=detail
            actions=move || view! {
                <IconButton
                    icon="arrows-clockwise"
                    label="Look for new events"
                    framed=true
                    spin=loading
                    disabled=Signal::derive(move || loading.get() && any_camera.get())
                    attr:id="search-refresh"
                    on:click=move |_| again.set(())
                />
            }
        >
            <div class="search-screen">
                <filters::Bar filters />
                {content}
            </div>
            <view::Viewer found />
        </Page>
    }
}

/// At the end of the list: gets the next page when it comes into view.
#[component]
fn More(found: Found, query: Memo<Query>) -> impl IntoView {
    let state = move || {
        match &*found.more.read() {
        Status::Loading => view! {
            <span class="spin">{icon("circle-notch")}</span>
            <p>"Loading older events"</p>
        }
        .into_any(),
        Status::Failed(error) => view! {
            <p>{format!("Couldn’t load older events. {error}")}</p>
            <Button small=true attr:id="search-more" on:click=move |_| found.load_older(query.get_untracked())>"Try again"</Button>
        }
        .into_any(),
        Status::Ready => {
            // A new one for each page, so that one in view asks again.
            let node = NodeRef::new();
            when_seen(node, move || found.load_older(query.get_untracked()));
            view! { <div node_ref=node class="search-edge"></div> }.into_any()
        }
    }
    };
    let shown = move || found.older.get() && *found.status.read() == Status::Ready;
    view! {
        <Show when=shown>
            <div class="search-more" role="status">{state}</div>
        </Show>
    }
}

#[component]
fn Waiting() -> impl IntoView {
    let slow = RwSignal::new(false);
    spawn_local(async move {
        dom::sleep(6_000).await;
        slow.try_set(true);
    });
    let card = || {
        view! {
            <div class="search-card">
                <Skeleton class="search-pic" />
                <Skeleton class="search-bone" />
                <Skeleton class="search-bone short" />
            </div>
        }
    };
    view! {
        <p class="search-slow" role="status">{move || slow.get().then_some("Still looking. Many cameras or days take longer.")}</p>
        <div class="search-grid" aria-hidden="true">{(0..8).map(|_| card()).collect_view()}</div>
    }
}

#[component]
fn Nothing(filters: Filters) -> impl IntoView {
    let text = if filters.narrowed() {
        "Nothing matches these filters. Try more days, or fewer filters."
    } else {
        "There are no events from these days. The cloud usually keeps them for 14 days."
    };
    view! {
        <Empty icon="person-simple-walk" title="No events" text>
            {filters.narrowed().then(|| view! {
                <Button attr:id="search-reset" on:click=move |_| filters.clear()>"Clear filters"</Button>
            })}
        </Empty>
    }
}
