//! The picture, the buttons under it, and what is there instead of them.

use leptos::prelude::*;

use super::{Load, Sd, timeline::Timeline};
use crate::{
    day::{Day, MINUTE, SECOND, clock, duration, on, recorded_between},
    dom,
    player::Player,
    ui::*,
};

/// What the screen shows. Only a change of this builds it anew.
#[derive(Clone, PartialEq)]
enum Show {
    Nothing,
    Away,
    Asking,
    Recordings,
    /// Nothing on this day. The day of the newest recording, if there is one.
    Quiet(Option<Day>),
    Failed(String),
}

#[component]
pub fn Content(sd: Sd) -> impl IntoView {
    let name = move || {
        let mac = sd.mac.get().unwrap_or_default();
        sd.ctx.camera(&mac).map_or_else(|| "This camera".to_string(), |c| c.name)
    };
    let show = Memo::new(move |_| match &*sd.load.read() {
        Load::Nothing => Show::Nothing,
        Load::Away => Show::Away,
        Load::Asking => Show::Asking,
        Load::Failed(error) => Show::Failed(error.clone()),
        Load::Ready(index) if index.clips.is_empty() => Show::Quiet(index.latest.map(Day::of)),
        Load::Ready(_) => Show::Recordings,
    });
    let again = move || view! { <Button attr:id="sdcard-again" on:click=move |_| sd.ask(false)>"Try again"</Button> };
    move || {
        match show.get() {
        Show::Nothing => view! {
            <Empty icon="video-camera" title="No cameras yet" text="Cameras from your account show up here by themselves." />
        }
        .into_any(),
        Show::Away => view! {
            <Empty
                icon="wifi-slash"
                title=move || format!("{} is offline", name())
                text="Its SD card can only be read while the camera is on and connected."
            >
                <Button
                    attr:id="sdcard-insist"
                    on:click=move |_| {
                        sd.insist.set_value(sd.mac.get_untracked());
                        sd.ask(false);
                    }
                >
                    "Try anyway"
                </Button>
            </Empty>
        }
        .into_any(),
        Show::Asking => view! { <Asking name=name() /> }.into_any(),
        Show::Failed(error) => {
            let (icon, title) = match Trouble::of(&error) {
                Trouble::NoCard => ("sdcard-card", "No SD card"),
                Trouble::Busy => ("hourglass", "The camera is busy"),
                Trouble::Other => ("warning", "Couldn’t read the SD card"),
            };
            view! { <Empty icon title text=error>{again()}</Empty> }.into_any()
        }
        Show::Quiet(latest) => {
            let title = format!("Nothing recorded {}", on(&text::day(sd.day.get_untracked().start)));
            let other = latest.filter(|latest| *latest != sd.day.get_untracked());
            let text = match (latest, other) {
                (None, _) => "The SD card has no recordings yet. You can choose when it records in the Wyze app.",
                (_, None) => "The camera was off or had nothing to record.",
                _ => "The camera was off, had nothing to record, or has made room for newer recordings since.",
            };
            view! {
                <Empty icon="sdcard-card" title text>
                    {other.map(|latest| view! {
                        <Button attr:id="sdcard-latest" on:click=move |_| sd.pick_day(latest)>"Go to the newest recording"</Button>
                    })}
                </Empty>
            }
            .into_any()
        }
        Show::Recordings => view! {
            <Picture sd />
            <Bar sd />
            <Timeline sd />
            <PartLine sd />
        }
        .into_any(),
    }
    }
}

/// Rust only says what went wrong as a sentence.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Trouble {
    NoCard,
    Busy,
    Other,
}

impl Trouble {
    fn of(error: &str) -> Self {
        let error = error.to_lowercase();
        let says = |words: &[&str]| words.iter().any(|w| error.contains(w));
        if says(&["no sd card", "no card", "without an sd card", "no memory card"]) {
            Self::NoCard
        } else if says(&["busy", "another viewer", "in use"]) {
            Self::Busy
        } else {
            Self::Other
        }
    }
}

#[component]
fn Asking(name: String) -> impl IntoView {
    let slow = RwSignal::new(false);
    leptos::task::spawn_local(async move {
        dom::sleep(8_000).await;
        slow.try_set(true);
    });
    view! {
        <div class="sdcard-stage" role="status">
            <div class="sdcard-frame quiet skeleton">
                <div class="sheen"></div>
                <div class="sdcard-wait">
                    <span class="spin">{icon("circle-notch")}</span>
                    <b>{format!("Asking {name} what it recorded")}</b>
                    <p>
                        {move || if slow.get() { "Still waiting. A camera with a weak connection takes longer." } else { "This takes a few seconds." }}
                    </p>
                </div>
            </div>
        </div>
        <Skeleton class="sdcard-skeleton bar" />
        <Skeleton class="sdcard-skeleton" />
        <Skeleton class="sdcard-skeleton line" />
    }
}

/// The player, or an invitation to start it.
#[component]
fn Picture(sd: Sd) -> impl IntoView {
    let saving = Memo::new(move |_| sd.mac.with(|mac| mac.as_ref().and_then(|mac| sd.saves.holding(mac))));
    let started = Memo::new(move |_| sd.source.read().is_some());
    let mac = move || sd.mac.get().unwrap_or_default();
    let name = Signal::derive(move || sd.ctx.camera(&mac()).map(|c| c.name).unwrap_or_default());
    let thumb = move || sd.ctx.thumbs.with(|all| all.get(&mac()).cloned());
    let content = move || {
        if saving.with(Option::is_some) {
            let left = move || {
                let left = saving.get().and_then(|s| s.left_ms.or((s.done_ms > 0.0).then_some(s.total_ms - s.done_ms)));
                match left {
                    Some(left) => format!("You can watch this card again in about {}.", duration(left.max(SECOND))),
                    None => "You can watch this card again when it’s done.".to_string(),
                }
            };
            return view! {
                <img alt="" src=thumb />
                <div class="sdcard-wait">
                    {icon("download-simple")}
                    <b>"Saving a part from this card"</b>
                    <p>{left}</p>
                </div>
            }
            .into_any();
        }
        if started.get() {
            return view! { <Player source=sd.source remote=sd.remote title=name /> }.into_any();
        }
        view! {
            <img alt="" src=thumb />
            <button type="button" class="sdcard-play" id="sdcard-play" on:click=move |_| sd.toggle()>
                <i>{icon("play")}</i>
                <span>{move || format!("Play from {}", clock(sd.head.get()))}</span>
            </button>
        }
        .into_any()
    };
    view! {
        <div class="sdcard-stage">
            <div class="sdcard-frame">{content}</div>
        </div>
    }
}

#[component]
fn Bar(sd: Sd) -> impl IntoView {
    let jump = move |id: &'static str, label: &'static str, glyph: &'static str, forward: bool| {
        let nowhere = move || {
            let head = sd.head.get();
            sd.clips.with(|clips| crate::day::neighbour(clips, head, forward).is_none())
        };
        view! {
            <IconButton icon=glyph label disabled=Signal::derive(nowhere) attr:id=id on:click=move |_| sd.jump(forward) />
        }
    };
    let step = move |id: &'static str, label: &'static str, text: &'static str, by: f64| {
        view! {
            <button type="button" class="btn ghost small sdcard-step" id=id aria-label=label title=label on:click=move |_| sd.step(by)>
                {text}
            </button>
        }
    };
    let mark = move |end: bool, id: &'static str, label: &'static str, tip: &'static str, key: &'static str| {
        view! {
            <button type="button" class="btn small" id=id title=tip aria-keyshortcuts=key on:click=move |_| sd.mark(end)>
                {label}
            </button>
        }
    };
    let recorded = Memo::new(move |_| {
        let part = sd.part.get().both()?;
        Some(sd.clips.with(|clips| recorded_between(clips, part.0, part.1)))
    });
    view! {
        <div class="sdcard-bar">
            <div class="sdcard-moves" role="group" aria-label="Move">
                {jump("sdcard-previous", "Previous recording (Page Up)", "skip-back", false)}
                {step("sdcard-back", "10 seconds back (Left arrow)", "−10 s", -10.0 * SECOND)}
                <output class="sdcard-clock" id="sdcard-clock">
                    {move || text::time(sd.head.get())}
                </output>
                {step("sdcard-forward", "10 seconds on (Right arrow)", "+10 s", 10.0 * SECOND)}
                {jump("sdcard-next", "Next recording (Page Down)", "skip-forward", true)}
            </div>
            <div class="sdcard-marks" role="group" aria-label="Save a part">
                {mark(false, "sdcard-start", "Start here", "The part to save starts here (I)", "I")}
                {mark(true, "sdcard-end", "End here", "The part to save ends here (O)", "O")}
                <Button
                    small=true
                    look=Look::Primary
                    icon="download-simple"
                    disabled=Signal::derive(move || recorded.get().is_none_or(|ms| ms < SECOND))
                    attr:id="sdcard-save"
                    on:click=move |_| sd.save()
                >
                    "Save part"
                </Button>
            </div>
        </div>
    }
}

fn time_to_save(length: f64) -> String {
    format!("Saving takes about {}, because cameras can only play their card. You can do something else meanwhile.", duration(length))
}

/// What is marked, how long saving it takes, and hints.
#[component]
fn PartLine(sd: Sd) -> impl IntoView {
    let words = move || {
        let part = sd.part.get();
        let Some((start, end)) = part.both() else {
            let next = match part {
                super::Part { start: Some(start), .. } => {
                    format!("Starts at {}. Now go to where it ends.", text::time(start))
                }
                super::Part { end: Some(end), .. } => {
                    format!("Ends at {}. Now go to where it starts.", text::time(end))
                }
                _ => "Mark a start and an end to save a part.".to_string(),
            };
            return (
                next,
                "Cameras can only play their card, so saving takes as long as the part lasts.".to_string(),
            );
        };
        let recorded = sd.clips.with(|clips| recorded_between(clips, start, end));
        let what = format!("{} to {}", text::time(start), text::time(end));
        let note = if recorded < SECOND {
            "Nothing was recorded in this part.".to_string()
        } else if end - start - recorded > MINUTE / 2.0 {
            format!("{} of it is recorded. {}", duration(recorded), time_to_save(recorded))
        } else {
            // Whole seconds, to agree with the two times next to it.
            let length = (end / SECOND).floor() - (start / SECOND).floor();
            time_to_save(length * SECOND)
        };
        (what, note)
    };
    let words = Memo::new(move |_| words());
    let marked = move || sd.part.with(|p| p.start.is_some() || p.end.is_some());
    view! {
        <div class="sdcard-part" id="sdcard-part">
            <p>
                <b>{move || words.read().0.clone()}</b>
                <span>{move || words.read().1.clone()}</span>
            </p>
            {move || marked().then(|| view! {
                <Button small=true look=Look::Ghost attr:id="sdcard-clear" on:click=move |_| sd.part.set(Default::default())>
                    "Clear"
                </Button>
            })}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn troubles() {
        assert_eq!(Trouble::of("The camera has no SD card"), Trouble::NoCard);
        assert_eq!(Trouble::of("SD card playback is used by another viewer"), Trouble::Busy);
        assert_eq!(Trouble::of("The camera is busy"), Trouble::Busy);
        assert_eq!(Trouble::of("The camera didn’t answer"), Trouble::Other);
    }
}
