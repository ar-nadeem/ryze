//! The sections with plain controls. Storage and Network have files of their own.

use leptos::prelude::*;

use super::{catalog::Item, parts::*};
use crate::{
    api::{
        Accent, AppInfo, AudioDevices, Camera, CameraAudio, Folder, GetStats, NotificationSettings, PickFolder,
        Quality, Settings, StreamState, Theme, UpdateStep,
    },
    ctx::Ctx,
    dnd,
    shell::updates::{Updates, describe},
    ui::*,
};

#[component]
pub fn General() -> impl IntoView {
    view! {
        <Toggle item=Item::LaunchAtLogin on=setting(|s| s.startup.launch_at_login) set=|s, on| s.startup.launch_at_login = on />
        <Toggle item=Item::StartMinimized on=setting(|s| s.startup.start_minimized) set=|s, on| s.startup.start_minimized = on />
        <Toggle item=Item::RestoreView on=setting(|s| s.startup.restore_view) set=|s, on| s.startup.restore_view = on />
        <Toggle item=Item::AutoUpdate on=setting(|s| s.startup.look_for_updates) set=|s, on| s.startup.look_for_updates = on />
        <Toggle item=Item::CloseToTray on=setting(|s| s.startup.close_to_tray) set=|s, on| s.startup.close_to_tray = on />
        <Toggle item=Item::MinimizeToTray on=setting(|s| s.startup.minimize_to_tray) set=|s, on| s.startup.minimize_to_tray = on />
    }
}

// ---- Appearance ----

#[component]
pub fn Appearance() -> impl IntoView {
    let ctx = Ctx::get();
    let theme = setting(|s| s.appearance.theme);
    let accent = setting(|s| s.appearance.accent);
    let themes = Theme::ALL.iter().map(move |&choice| {
        let label = match choice {
            Theme::Ryze => "Ryze",
            Theme::Dark => "Dusk",
            Theme::Rust => "Rust",
            Theme::Black => "Black",
            Theme::Graphite => "Graphite",
            Theme::Forest => "Forest",
            Theme::Ocean => "Ocean",
            Theme::Plum => "Plum",
            Theme::Light => "Daylight",
            Theme::Paper => "Paper",
            Theme::Frost => "Frost",
            Theme::System => "Like the system",
        };
        view! {
            <label class="settings-theme">
                <input
                    type="radio"
                    name="settings-theme"
                    value=choice.name()
                    prop:checked=move || theme.get() == choice
                    on:change=move |_| ctx.save_settings(|s| s.appearance.theme = choice)
                />
                <i class="settings-look" data-look=choice.name() aria-hidden="true">
                    <i></i>
                    <i></i>
                    <i></i>
                </i>
                <span>{label}</span>
            </label>
        }
    });
    let accents = Accent::ALL.iter().map(move |&choice| {
        let label = match choice {
            Accent::Ryze => "Ryze",
            Accent::Lamp => "Lamp",
            Accent::Iris => "Iris",
            Accent::Mint => "Mint",
            Accent::Coral => "Coral",
            Accent::Sky => "Sky",
            Accent::Rose => "Rose",
            Accent::Rust => "Rust",
            Accent::Gold => "Gold",
            Accent::Lime => "Lime",
            Accent::Violet => "Violet",
            Accent::Silver => "Silver",
        };
        view! {
            <label class="settings-accent" title=label>
                <input
                    type="radio"
                    name="settings-accent"
                    value=choice.name()
                    aria-label=label
                    prop:checked=move || accent.get() == choice
                    on:change=move |_| ctx.save_settings(|s| s.appearance.accent = choice)
                />
                <i data-swatch=choice.name()>{icon("check")}</i>
            </label>
        }
    });
    view! {
        <Setting item=Item::Theme>
            <div class="settings-themes" role="radiogroup" aria-label="Theme">
                {themes.collect_view()}
            </div>
        </Setting>
        <Setting item=Item::Accent>
            <div class="settings-accents" role="radiogroup" aria-label="Accent colour">
                {accents.collect_view()}
            </div>
        </Setting>
        <Toggle item=Item::LessMotion on=setting(|s| s.appearance.reduce_motion) set=|s, on| s.appearance.reduce_motion = on />
    }
}

// ---- Cameras and video ----

fn quality_name(quality: Quality) -> &'static str {
    match quality {
        Quality::Highest => "Highest",
        Quality::Balanced => "Balanced",
        Quality::Low => "Low",
    }
}

#[component]
pub fn Cameras() -> impl IntoView {
    let rooms = setting(|s| {
        let mut rooms: Vec<String> = s.rooms.values().filter(|r| !r.is_empty()).cloned().collect();
        rooms.sort();
        rooms.dedup();
        rooms
    });
    view! {
        <Block item=Item::CameraList>
            <datalist id="settings-rooms">
                {move || rooms.get().into_iter().map(|room| view! { <option value=room></option> }).collect_view()}
            </datalist>
            <PerCamera item=Item::CameraList line=|camera| view! { <CameraLine camera /> } />
        </Block>
    }
}

#[component]
fn CameraLine(camera: Camera) -> impl IntoView {
    let ctx = Ctx::get();
    let mac = StoredValue::new(camera.mac.clone());
    let room = setting(move |s| mac.with_value(|mac| s.rooms.get(mac).cloned()).unwrap_or_default());
    let quality = setting(move |s| {
        mac.with_value(|mac| s.video.quality_by_camera.get(mac).copied()).map_or("", Quality::name).to_string()
    });
    let general = setting(|s| s.video.quality);
    let options = Signal::derive(move || {
        let own = Quality::ALL.iter().map(|q| (q.name().to_string(), quality_name(*q).to_string()));
        let usual = (String::new(), format!("Default ({})", quality_name(general.get()).to_lowercase()));
        std::iter::once(usual).chain(own).collect::<Vec<_>>()
    });
    let (room_label, quality_label) = (format!("Room of {}", camera.name), format!("Quality of {}", camera.name));
    view! {
        <CameraName camera />
        <input
            type="text"
            class="field settings-room"
            list="settings-rooms"
            maxlength="60"
            autocomplete="off"
            spellcheck="false"
            placeholder="No room"
            aria-label=room_label
            prop:value=room
            on:change:target=move |e| {
                let text = e.target().value().trim().to_string();
                e.target().set_value(&text);
                if text != room.get_untracked() {
                    ctx.save_settings(|s| {
                        if text.is_empty() {
                            s.rooms.remove(&mac.get_value());
                        } else {
                            s.rooms.insert(mac.get_value(), text);
                        }
                    });
                }
            }
            on:keydown:target=move |e| {
                if e.key() == "Enter" {
                    let _ = e.target().blur();
                }
            }
        />
        <Select
            label=quality_label
            options
            value=quality
            on_pick=move |name: String| {
                let own = Quality::ALL.iter().find(|q| q.name() == name).copied();
                ctx.save_settings(|s| {
                    match own {
                        Some(quality) => s.video.quality_by_camera.insert(mac.get_value(), quality),
                        None => s.video.quality_by_camera.remove(&mac.get_value()),
                    };
                });
            }
        />
    }
}

#[component]
pub fn Video() -> impl IntoView {
    let ctx = Ctx::get();
    let quality = setting(|s| s.video.quality);
    let own = setting(|s| s.video.quality_by_camera.len());
    let note = move || {
        let text = match quality.get() {
            Quality::Highest => "The best picture your cameras can send.",
            Quality::Balanced => "A good picture that asks less of the computer and your network.",
            Quality::Low => "The smallest picture, for a slow PC or network.",
        };
        match own.get() {
            0 => text.to_string(),
            1 => format!("{text} One camera has its own setting."),
            n => format!("{text} {n} cameras have their own setting."),
        }
    };
    let options = Quality::ALL
        .iter()
        .map(|&value| Segment { value, label: quality_name(value), key: value.name(), icon: None })
        .collect();
    view! {
        <Setting item=Item::Quality note=Signal::derive(note)>
            <Segments
                label="Quality"
                options
                value=quality
                on_pick=move |quality| ctx.save_settings(|s| s.video.quality = quality)
            />
        </Setting>
        <Toggle item=Item::OverlayName on=setting(|s| s.video.overlay_name) set=|s, on| s.video.overlay_name = on />
        <Toggle item=Item::OverlayTime on=setting(|s| s.video.overlay_time) set=|s, on| s.video.overlay_time = on />
        <Toggle item=Item::ShowStats on=setting(|s| s.video.show_stats) set=|s, on| s.video.show_stats = on />
    }
}

// ---- Audio ----

#[component]
pub fn Audio() -> impl IntoView {
    let ctx = Ctx::get();
    let volume = setting(|s| f64::from(s.audio.volume));
    view! {
        <Setting item=Item::Volume>
            <Range label="Volume" value=volume unit=percent on_save=move |v: f64| ctx.save_settings(|s| s.audio.volume = v as u32) />
        </Setting>
        <Toggle item=Item::Muted on=setting(|s| s.audio.muted) set=|s, on| s.audio.muted = on />
        <Setting item=Item::Microphone>
            <Microphone />
        </Setting>
        <Block item=Item::CameraAudio>
            <PerCamera item=Item::CameraAudio line=|camera| view! { <AudioLine camera /> } />
        </Block>
    }
}

#[component]
fn Microphone() -> impl IntoView {
    let ctx = Ctx::get();
    let devices = Fetch::start(AudioDevices {});
    let chosen = setting(|s| s.audio.mic_id.clone());
    let options = move || {
        let mut all = vec![(String::new(), "System default".to_string())];
        if let Some(Ok(found)) = &*devices.reply.read() {
            all.extend(found.microphones.iter().map(|m| (m.id.clone(), m.name.clone())));
        }
        let now = chosen.get();
        if !all.iter().any(|(id, _)| *id == now) {
            all.push((now, "Not connected".into()));
        }
        all
    };
    // Only one of these at a time; a memo, so the list isn't rebuilt while open.
    let state = Memo::new(move |_| {
        devices.reply.with(|reply| match reply {
            None => (0, String::new()),
            Some(Err(error)) => (1, error.clone()),
            Some(Ok(found)) if found.microphones.is_empty() => (2, String::new()),
            Some(Ok(_)) => (3, String::new()),
        })
    });
    let again = move |_| devices.again(AudioDevices {});
    move || match state.get() {
        (0, _) => view! { <Skeleton class="settings-wait-select" /> }.into_any(),
        (1, error) => view! {
            <div class="settings-inline">
                <span title=error>"Couldn’t list the microphones"</span>
                <Button small=true on:click=again>"Try again"</Button>
            </div>
        }
        .into_any(),
        (2, _) => view! {
            <div class="settings-inline">
                <span>"No microphone found"</span>
                <Button small=true on:click=again>"Look again"</Button>
            </div>
        }
        .into_any(),
        _ => view! {
            <Select
                label="Microphone"
                options=Signal::derive(options)
                value=chosen
                on_pick=move |id| ctx.save_settings(|s| s.audio.mic_id = id)
                attr:id="settings-microphone"
            />
        }
        .into_any(),
    }
}

#[component]
fn AudioLine(camera: Camera) -> impl IntoView {
    let ctx = Ctx::get();
    let mac = StoredValue::new(camera.mac.clone());
    let own = setting(move |s| mac.with_value(|mac| s.audio.by_camera.get(mac).cloned()));
    let usual = setting(|s| CameraAudio { volume: s.audio.volume, muted: s.audio.muted });
    let now = Memo::new(move |_| own.get().unwrap_or_else(|| usual.get()));
    let change = move |edit: &dyn Fn(&mut CameraAudio)| {
        let mut next = now.get_untracked();
        edit(&mut next);
        ctx.save_settings(|s| {
            s.audio.by_camera.insert(mac.get_value(), next);
        });
    };
    let name = StoredValue::new(camera.name.clone());
    let sound = move || {
        name.with_value(|n| if now.get().muted { format!("Turn on the sound of {n}") } else { format!("Mute {n}") })
    };
    view! {
        <CameraName camera />
        <button
            type="button"
            class="icon-btn settings-mute"
            aria-label=sound
            title=sound
            on:click=move |_| change(&|a| a.muted = !a.muted)
        >
            {move || icon(if now.get().muted { "speaker-slash" } else { "speaker-high" })}
        </button>
        <div class:settings-muted=move || now.get().muted>
            <Range
                label=name.with_value(|n| format!("Volume of {n}"))
                value=Signal::derive(move || f64::from(now.get().volume))
                unit=percent
                // Moving the volume means wanting to hear it.
                on_save=move |v: f64| change(&|a| *a = CameraAudio { volume: v as u32, muted: v == 0.0 })
            />
        </div>
        <IconButton
            icon="arrow-counter-clockwise"
            label=name.with_value(|n| format!("Use the volume above for {n}"))
            disabled=Signal::derive(move || own.read().is_none())
            on:click=move |_| ctx.save_settings(|s| {
                s.audio.by_camera.remove(&mac.get_value());
            })
        />
    }
}

// ---- Notifications ----

type Kind = (Item, fn(&NotificationSettings) -> bool, fn(&mut Settings, bool));

const KINDS: [Kind; 8] = [
    (Item::KindPerson, |n| n.person, |s, on| s.notifications.person = on),
    (Item::KindMotion, |n| n.motion, |s, on| s.notifications.motion = on),
    (Item::KindSound, |n| n.sound_event, |s, on| s.notifications.sound_event = on),
    (Item::KindAlarm, |n| n.alarm, |s, on| s.notifications.alarm = on),
    (Item::KindOffline, |n| n.offline, |s, on| s.notifications.offline = on),
    (Item::KindOnline, |n| n.online, |s, on| s.notifications.online = on),
    (Item::KindConnection, |n| n.connection_failed, |s, on| s.notifications.connection_failed = on),
    (Item::KindRecording, |n| n.recording_failed, |s, on| s.notifications.recording_failed = on),
];

#[component]
pub fn Notifications() -> impl IntoView {
    let off = setting(|s| !s.notifications.enabled);
    let kinds = KINDS.map(
        |(item, read, set)| view! { <Toggle item on=setting(move |s| read(&s.notifications)) set disabled=off /> },
    );
    view! {
        <Toggle item=Item::NotifyEnabled on=setting(|s| s.notifications.enabled) set=|s, on| s.notifications.enabled = on />
        <Toggle item=Item::NotifySound on=setting(|s| s.notifications.sound) set=|s, on| s.notifications.sound = on disabled=off />
        <Quiet off />
        <h3 class="settings-about-what">"What to notify about"</h3>
        {kinds.into_iter().collect_view()}
        <Block item=Item::CameraNotify>
            <PerCamera item=Item::CameraNotify line=move |camera| view! { <NotifyLine camera off /> } />
        </Block>
    }
}

/// Do Not Disturb with its hours.
#[component]
fn Quiet(off: Memo<bool>) -> impl IntoView {
    let ctx = Ctx::get();
    let dnd = setting(|s| s.notifications.dnd.clone());
    let minute = RwSignal::new(dnd::now());
    if let Ok(ticker) = set_interval_with_handle(move || minute.set(dnd::now()), std::time::Duration::from_secs(15)) {
        on_cleanup(move || ticker.clear());
    }
    let note = move || {
        dnd.with(|dnd| match dnd::describe(dnd, minute.get()) {
            Some(now) => format!("{now}. Smoke and carbon monoxide alarms still come through."),
            None => "No desktop notifications between these hours, except smoke and carbon monoxide alarms.".into(),
        })
    };
    let time =
        move |label: &'static str, read: fn(&crate::api::DoNotDisturb) -> String, write: fn(&mut Settings, String)| {
            view! {
                <input
                    type="time"
                    class="field settings-time"
                    required
                    aria-label=label
                    disabled=off
                    prop:value=move || dnd.with(read)
                    on:change:target=move |e| {
                        let text = e.target().value();
                        if text.is_empty() {
                            e.target().set_value(&dnd.with_untracked(read));
                        } else {
                            ctx.save_settings(|s| write(s, text));
                        }
                    }
                />
            }
        };
    view! {
        <Setting item=Item::DoNotDisturb note=Signal::derive(note)>
            <div class="settings-times">
                {time("Quiet from", |d| d.from.clone(), |s, t| s.notifications.dnd.from = t)}
                <span>"to"</span>
                {time("Quiet until", |d| d.to.clone(), |s, t| s.notifications.dnd.to = t)}
            </div>
            <Switch
                checked=Signal::derive(move || dnd.read().on)
                disabled=off
                on_change=move |on| ctx.save_settings(|s| s.notifications.dnd.on = on)
                attr:aria-label="Do Not Disturb"
            />
        </Setting>
    }
}

#[component]
fn NotifyLine(camera: Camera, off: Memo<bool>) -> impl IntoView {
    let ctx = Ctx::get();
    let mac = StoredValue::new(camera.mac.clone());
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let on = setting(move |s| mac.with_value(|mac| !s.notifications.muted_cameras.iter().any(|m| same(m, mac))));
    let label = format!("Notify about {}", camera.name);
    view! {
        <CameraName camera />
        <Switch
            checked=on
            disabled=off
            on_change=move |on: bool| {
                ctx.save_settings(|s| {
                    let muted = &mut s.notifications.muted_cameras;
                    mac.with_value(|mac| muted.retain(|m| !same(m, mac)));
                    if !on {
                        muted.push(mac.get_value());
                    }
                })
            }
            attr:aria-label=label
        />
    }
}

// ---- Recording ----

#[component]
pub fn Recording() -> impl IntoView {
    let ctx = Ctx::get();
    let folder = setting(|s| s.recording.folder.clone());
    let info = Fetch::start(AppInfo {});
    let place = move || match (folder.get(), &*info.reply.read()) {
        (own, _) if !own.is_empty() => own,
        (_, Some(Ok(info))) => format!("{} (default)", info.recordings_folder),
        (_, Some(Err(_))) => "The default folder".into(),
        _ => "…".into(),
    };
    let picking = RwSignal::new(false);
    let pick = move |_| {
        picking.set(true);
        leptos::task::spawn_local(async move {
            let picked = ctx.attempt(PickFolder {}, "Couldn’t choose a folder").await.flatten();
            picking.try_set(false);
            if let Some(path) = picked.filter(|path| ctx.settings.with_untracked(|s| s.recording.folder != *path)) {
                ctx.save_settings(|s| s.recording.folder = path);
            }
        });
    };
    let longest = setting(|s| s.recording.max_minutes);
    let name = |n: u32| match n {
        0 => "No limit".to_string(),
        n if n % 60 == 0 => {
            if n == 60 {
                "1 hour".into()
            } else {
                format!("{} hours", n / 60)
            }
        }
        1 => "1 minute".into(),
        n => format!("{n} minutes"),
    };
    let options = Signal::derive(move || numbers(&[0, 5, 10, 15, 30, 60, 120, 240, 480], longest.get(), name));
    view! {
        <Block item=Item::Folder>
            <div class="settings-folder">
                {icon("folder")}
                <output title=place>{place}</output>
            </div>
            <div class="settings-buttons">
                <Button icon="folder-open" busy=picking on:click=pick attr:id="settings-pick">"Choose folder"</Button>
                <Button look=Look::Ghost on:click=move |_| ctx.open_folder(Folder::Videos)>"Open folder"</Button>
                <Show when=move || !folder.read().is_empty()>
                    <Button look=Look::Ghost on:click=move |_| ctx.save_settings(|s| s.recording.folder.clear())>"Use the default"</Button>
                </Show>
            </div>
            <p class="settings-hint">"New recordings go to the folder you choose. Files you already have stay where they are."</p>
        </Block>
        <Toggle item=Item::Replay on=setting(|s| s.recording.replay) set=|s, on| s.recording.replay = on />
        <Setting item=Item::MaxMinutes>
            <Select
                label="Longest recording"
                options
                value=Signal::derive(move || longest.get().to_string())
                on_pick=move |n: String| ctx.save_settings(|s| s.recording.max_minutes = n.parse().unwrap_or(0))
                attr:id="settings-longest"
            />
        </Setting>
    }
}

// ---- Performance ----

#[component]
pub fn Performance() -> impl IntoView {
    let ctx = Ctx::get();
    let stats = Fetch::repeat(|| GetStats {}, 2000);
    let fps = setting(|s| f64::from(s.performance.grid_fps));
    let load = move || match stats.reply.get() {
        None => view! { <Skeleton class="settings-wait" /> }.into_any(),
        Some(Err(error)) => view! { <p class="settings-none">{format!("Not available. {error}")}</p> }.into_any(),
        Some(Ok(now)) => {
            let live = now.streams.iter().filter(|s| s.state == StreamState::Live).count();
            let rate: f64 = now.streams.iter().map(|s| s.kbps).sum::<f64>() / 1000.0;
            view! {
                <dl class="settings-figures">
                    <Figure name="Processor" value=format!("{:.0}%", now.cpu_percent) />
                    <Figure name="Memory" value=format!("{:.0} MB", now.memory_mb) />
                    <Figure name="Live cameras" value=format!("{live} of {}", now.streams.len()) />
                    <Figure name="Video data" value=format!("{rate:.1} Mbit/s") />
                </dl>
            }
            .into_any()
        }
    };
    view! {
        <Setting item=Item::GridFps>
            <Range
                label="Frame rate in the grid"
                value=fps
                min=5.0
                max=15.0
                unit=|v| format!("{v:.0} fps")
                on_save=move |v: f64| ctx.save_settings(|s| s.performance.grid_fps = v as u32)
            />
        </Setting>
        <Toggle item=Item::PauseHidden on=setting(|s| s.performance.pause_when_hidden) set=|s, on| s.performance.pause_when_hidden = on />
        <Block item=Item::Load>{load}</Block>
    }
}

/// A number with its name. Goes inside a `dl`.
#[component]
pub fn Figure(name: &'static str, #[prop(into)] value: Signal<String>) -> impl IntoView {
    view! {
        <div>
            <dt>{name}</dt>
            <dd>{value}</dd>
        </div>
    }
}

// ---- Keyboard and about ----

/// Every key handler in the crate, by place: `shell/mod.rs`, `player/`, the
/// screens, and `ui/controls.rs`. Spaces separate keys; see `is_word`.
const KEYS: &[(&str, &[(&str, &str)])] = &[
    (
        "All cameras",
        &[
            ("/", "Search for a camera"),
            ("Esc", "Clear the search, then leave it"),
            ("← or →", "Previous or next page of cameras"),
            ("F", "Full screen on or off"),
        ],
    ),
    (
        "One camera and its video",
        &[
            ("Esc", "Back to where you came from"),
            ("Space or K", "Play or pause"),
            ("← or →", "5 seconds back or ahead, where the video allows it"),
            ("↑ or ↓", "Louder or softer"),
            ("M", "Sound on or off"),
            ("F", "Full screen on or off"),
            ("Hold Space", "Talk, while the talk button has the focus"),
        ],
    ),
    (
        "Events",
        &[
            ("Page Up or Page Down", "Newer or older event, while one is open"),
            ("Space", "Play or pause its video"),
            ("← or →", "5 seconds back or ahead in the video, or another event if there is none"),
        ],
    ),
    (
        "Library",
        &[
            ("/", "Search the library"),
            ("← → ↑ ↓", "Move from file to file"),
            ("Shift", "Hold it with an arrow key to select a range"),
            ("Home or End", "First or last file"),
            ("Page Up or Page Down", "One page up or down"),
            ("Enter", "Open the file"),
            ("Space", "Select the file, or not"),
            ("Ctrl + A", "Select everything"),
            ("Del", "Delete the selected files"),
            ("Esc", "Select nothing"),
        ],
    ),
    (
        "An open file",
        &[
            ("Esc", "Stop trimming, or go back to the library"),
            ("Page Up or Page Down", "Previous or next file in the list"),
            ("J or L", "10 seconds back or ahead"),
            (", or .", "One small step back or ahead"),
            ("0 to 9", "Jump to a tenth of the video"),
            ("Home or End", "Start or end of the video"),
            ("P", "Picture in picture"),
            ("T", "Trim the video"),
            ("I or O", "Start or end of the part to keep"),
            ("Del", "Delete the file"),
            ("?", "Show these keys there"),
        ],
    ),
    (
        "SD card",
        &[
            ("Space", "Play or pause"),
            ("← or →", "10 seconds back or ahead, a minute with Shift"),
            ("Page Up or Page Down", "Previous or next recording"),
            ("Home or End", "First or last recording of the day"),
            ("I or O", "Start or end of the part to save"),
            ("+ or -", "Zoom the timeline in or out"),
            ("0", "Show the whole day"),
        ],
    ),
    (
        "Notifications",
        &[
            ("↑ or ↓", "Previous or next notification"),
            ("Home or End", "Newest or oldest notification"),
            ("Enter", "Open the camera"),
        ],
    ),
    (
        "Settings",
        &[
            ("/ or Ctrl + F", "Search the settings"),
            ("Esc", "Clear the search, then leave it"),
            ("↑ or ↓", "Previous or next section, in the list of sections"),
        ],
    ),
    (
        "Everywhere",
        &[
            ("Tab", "Next control, or the previous one with Shift"),
            ("Space", "Press a button or flip a switch"),
            ("Enter", "Save what you typed in a field"),
            ("Esc", "Close a dialog"),
        ],
    ),
];

/// Text between keys, rather than a key. A plus between two keys is one too.
fn is_word(at: usize, part: &str) -> bool {
    matches!(part, "or" | "to" | "Hold") || at > 0 && part == "+"
}

#[component]
pub fn Shortcuts() -> impl IntoView {
    let group = |(place, keys): &(&'static str, &'static [(&'static str, &'static str)])| {
        let line = |(keys, does): &(&'static str, &'static str)| {
            // "Page Up" is one key.
            let keys = keys.replace("Page ", "Page\u{a0}");
            let parts = keys.split(' ').enumerate().map(|(at, part)| {
                let text = part.to_string();
                if is_word(at, part) {
                    view! { <span>{text}</span> }.into_any()
                } else {
                    view! { <kbd>{text}</kbd> }.into_any()
                }
            });
            view! {
                <div>
                    <dt>{parts.collect_view()}</dt>
                    <dd>{*does}</dd>
                </div>
            }
        };
        view! {
            <h3>{*place}</h3>
            <dl class="settings-keys">{keys.iter().map(line).collect_view()}</dl>
        }
    };
    view! { <div class="settings-shortcuts">{KEYS.iter().map(group).collect_view()}</div> }
}

#[component]
fn UpdateLine() -> impl IntoView {
    let ctx = Ctx::get();
    let updates = Updates::get();
    let step = Memo::new(move |_| updates.status.read().step);
    let found = move || step.get() == UpdateStep::Available;
    view! {
        <p class="settings-update" id="settings-update" role="status">{move || describe(&updates.status.read())}</p>
        <div class="settings-buttons">
            <Show
                when=found
                fallback=move || {
                    let busy = Signal::derive(move || step.get() == UpdateStep::Checking || step.get().is_installing());
                    view! {
                        <Button small=true icon="arrows-clockwise" busy attr:id="settings-check" on:click=move |_| updates.check(ctx)>
                            "Look for updates"
                        </Button>
                    }
                }
            >
                <Button small=true icon="download-simple" attr:id="settings-install" on:click=move |_| updates.ask()>"Update…"</Button>
            </Show>
        </div>
    }
}

#[component]
pub fn About() -> impl IntoView {
    let ctx = Ctx::get();
    let find = expect_context::<Find>();
    let info = Fetch::start(AppInfo {});
    let facts = move |item: Item, rows: fn(&crate::api::Info) -> Vec<(&'static str, String)>| {
        move || match info.reply.get() {
            None => view! { <Skeleton class="settings-wait" /> }.into_any(),
            Some(Err(error)) => view! { <Failed text=error again=move |()| info.again(AppInfo {}) /> }.into_any(),
            Some(Ok(info)) => {
                let rows =
                    rows(&info).into_iter().map(|(name, value)| view! { <div><dt>{name}</dt><dd>{value}</dd></div> });
                view! { <dl class="settings-facts" data-facts=format!("{item:?}")>{rows.collect_view()}</dl> }
                    .into_any()
            }
        }
    };
    view! {
        <div class="settings-app" hidden=move || find.on()>
            <img src="logo.png" alt="" width="56" height="56" />
            <div>
                <b>"Ryze"</b>
                <p>"Your cameras, live on your desktop."</p>
            </div>
        </div>
        <Block item=Item::Version>
            {facts(Item::Version, |i| {
                let webview = if i.webview.is_empty() { "Unknown".into() } else { i.webview.clone() };
                vec![("Ryze", i.version.clone()), ("Web view", webview)]
            })}
        </Block>
        <Block item=Item::Updates>
            <UpdateLine />
        </Block>
        <Block item=Item::Folders>
            {facts(Item::Folders, |i| vec![("Settings and history", i.data_folder.clone()), ("Recordings", i.recordings_folder.clone())])}
            <div class="settings-buttons">
                <Button small=true icon="film-strip" on:click=move |_| ctx.open_folder(Folder::Videos)>"Open recordings"</Button>
                <Button small=true icon="image" on:click=move |_| ctx.open_folder(Folder::Screenshots)>"Open screenshots"</Button>
            </div>
        </Block>
    }
}
