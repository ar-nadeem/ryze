//! Which events to show. Kept while the app runs, so that coming back from a
//! camera finds the same list.

use js_sys::Date;
use leptos::prelude::*;
use web_sys::HtmlInputElement;

use crate::day::Day;
use crate::{api::EventKind, ctx::Ctx, ui::*};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Range {
    Today,
    Three,
    Week,
    /// From one day to another, both included.
    Own,
}

/// What Rust is asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Query {
    pub macs: Vec<String>,
    pub from: f64,
    /// `None` is now, whenever that is when the question goes out.
    pub to: Option<f64>,
    pub kinds: Vec<EventKind>,
}

const KINDS: [(EventKind, &str); 9] = [
    (EventKind::Person, "Person"),
    (EventKind::Motion, "Motion"),
    (EventKind::Sound, "Sound"),
    (EventKind::Pet, "Pet"),
    (EventKind::Vehicle, "Vehicle"),
    (EventKind::Package, "Package"),
    (EventKind::Doorbell, "Doorbell"),
    (EventKind::Alarm, "Alarm"),
    (EventKind::Other, "Other"),
];

#[derive(Clone, Copy)]
pub struct Filters {
    range: RwSignal<Range>,
    own: RwSignal<(Day, Day)>,
    /// Empty is all.
    room: RwSignal<String>,
    camera: RwSignal<String>,
    kinds: RwSignal<Vec<EventKind>>,
}

impl Filters {
    /// Called once, at the start of the app.
    pub fn provide(_: Ctx) {
        let today = Day::today();
        provide_context(Self {
            range: RwSignal::new(Range::Three),
            own: RwSignal::new((today, today)),
            room: RwSignal::default(),
            camera: RwSignal::default(),
            kinds: RwSignal::default(),
        });
    }

    pub fn get() -> Self {
        expect_context()
    }

    /// Something other than the days is chosen.
    pub fn narrowed(self) -> bool {
        untrack(|| !self.room.read().is_empty() || !self.camera.read().is_empty() || !self.kinds.read().is_empty())
    }

    pub fn clear(self) {
        self.room.set(String::new());
        self.camera.set(String::new());
        self.kinds.set(Vec::new());
    }

    /// For the end of a sentence about how many there are.
    pub fn when(self) -> String {
        match self.range.get() {
            Range::Today => "from today".into(),
            Range::Three => "from the last 3 days".into(),
            Range::Week => "from the last 7 days".into(),
            Range::Own => match self.own.get() {
                (from, to) if from == to => format!("from {}", in_sentence(from)),
                (from, to) => format!("from {} to {}", in_sentence(from), in_sentence(to)),
            },
        }
    }

    /// Changes only when the question does.
    pub fn query(self, ctx: Ctx) -> Memo<Query> {
        Memo::new(move |_| {
            let today = Day::today();
            let (from, to) = match self.range.get() {
                Range::Today => (today.start, None),
                Range::Three => (today.moved(-2).start, None),
                Range::Week => (today.moved(-6).start, None),
                Range::Own => {
                    let (from, to) = self.own.get();
                    (from.start, (to.end <= Date::now()).then_some(to.end - 1.0))
                }
            };
            let (camera, room) = (self.camera.get(), self.room.get());
            let macs = match (camera.is_empty(), room.is_empty()) {
                (false, _) => vec![camera],
                (true, true) => Vec::new(),
                (true, false) => in_room(ctx, &room).into_iter().map(|(mac, _)| mac).collect(),
            };
            Query { macs, from, to, kinds: self.kinds.get() }
        })
    }

    fn toggle(self, kind: EventKind) {
        self.kinds.update(|kinds| match kinds.iter().position(|k| *k == kind) {
            Some(at) => drop(kinds.remove(at)),
            None => kinds.push(kind),
        });
    }

    /// A start after the end moves the end, and the other way round.
    fn set_own(self, first: bool, day: Day) {
        self.own.update(|(from, to)| {
            if first {
                *from = day;
                if to.start < day.start {
                    *to = day;
                }
            } else {
                *to = day;
                if from.start > day.start {
                    *from = day;
                }
            }
        });
    }
}

fn in_sentence(day: Day) -> String {
    match text::day(day.start).as_str() {
        "Today" => "today".into(),
        "Yesterday" => "yesterday".into(),
        date => date.into(),
    }
}

/// Address and name of the cameras in a room. No room is all of them.
fn in_room(ctx: Ctx, room: &str) -> Vec<(String, String)> {
    let settings = ctx.settings.read();
    let inside = |mac: &str| room.is_empty() || settings.rooms.get(mac).is_some_and(|r| r == room);
    ctx.cameras.read().iter().filter(|c| inside(&c.mac)).map(|c| (c.mac.clone(), c.name.clone())).collect()
}

#[component]
pub fn Bar(filters: Filters) -> impl IntoView {
    let ctx = Ctx::get();
    let rooms = Memo::new(move |_| {
        let settings = ctx.settings.read();
        let cameras = ctx.cameras.read();
        let mut rooms: Vec<String> =
            cameras.iter().filter_map(|c| settings.rooms.get(&c.mac)).filter(|r| !r.is_empty()).cloned().collect();
        rooms.sort();
        rooms.dedup();
        rooms
    });
    let cameras = Memo::new(move |_| in_room(ctx, &filters.room.read()));
    // A room or a camera that is gone would find nothing for no visible reason.
    Effect::new(move |_| {
        let room = filters.room.get();
        if !room.is_empty() && !rooms.read().contains(&room) {
            filters.room.set(String::new());
        }
        let camera = filters.camera.get();
        let known = !ctx.cameras.read().is_empty();
        if known && !camera.is_empty() && !cameras.read().iter().any(|(mac, _)| *mac == camera) {
            filters.camera.set(String::new());
        }
    });
    let all = |label: &str, rest: Vec<(String, String)>| {
        let mut options = vec![(String::new(), label.to_string())];
        options.extend(rest);
        options
    };
    let segment = |value, label, key| Segment { value, label, key, icon: None };
    let ranges = vec![
        segment(Range::Today, "Today", "today"),
        segment(Range::Three, "3 days", "three"),
        segment(Range::Week, "7 days", "week"),
        segment(Range::Own, "Dates", "own"),
    ];
    let date = move |first: bool, id: &'static str, label: &'static str| {
        let day = move || if first { filters.own.get().0 } else { filters.own.get().1 };
        let pick = move |input: HtmlInputElement| match Day::from_field(&input.value()) {
            Some(day) if day.start <= Date::now() => filters.set_own(first, day),
            _ => input.set_value(&untrack(day).field()),
        };
        view! {
            <input
                type="date"
                class="search-date"
                id=id
                aria-label=label
                max=Day::today().field()
                prop:value=move || day().field()
                on:change:target=move |e| pick(e.target())
            />
        }
    };
    let kind = move |(kind, label): (EventKind, &'static str)| {
        view! {
            <button
                type="button"
                class="search-kind"
                data-kind=label
                aria-pressed=move || flag(filters.kinds.read().contains(&kind))
                on:click=move |_| filters.toggle(kind)
            >
                {icon(kind.icon())}
                {label}
            </button>
        }
    };
    view! {
        <div class="search-bar">
            <Segments
                options=ranges
                value=filters.range
                on_pick=move |range| filters.range.set(range)
                label="Days"
            />
            <Show when=move || filters.range.get() == Range::Own>
                <div class="search-dates" role="group" aria-label="Dates">
                    {date(true, "search-from", "First day")}
                    "to"
                    {date(false, "search-to", "Last day")}
                </div>
            </Show>
            <Show when=move || !rooms.read().is_empty()>
                <Select
                    label="Room"
                    options=Signal::derive(move || all("All rooms", rooms.get().into_iter().map(|r| (r.clone(), r)).collect()))
                    value=filters.room
                    on_pick=move |room| filters.room.set(room)
                    attr:id="search-room"
                />
            </Show>
            <Select
                label="Camera"
                options=Signal::derive(move || all("All cameras", cameras.get()))
                value=filters.camera
                on_pick=move |mac| filters.camera.set(mac)
                attr:id="search-camera"
            />
        </div>
        <div class="search-kinds" role="group" aria-label="Categories">
            {KINDS.map(kind).collect_view()}
            <Show when=move || !filters.kinds.read().is_empty()>
                <button type="button" class="search-kind clear-kinds" aria-label="All categories" title="All categories" on:click=move |_| filters.kinds.set(Vec::new())>
                    {icon("x")}
                </button>
            </Show>
        </div>
    }
}
