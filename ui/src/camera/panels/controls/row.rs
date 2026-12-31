//! One setting: shows what the camera says, sends what the user picks, and
//! goes back when the camera refuses.

use leptos::{prelude::*, task::spawn_local};

use crate::{
    api::{Control, ControlKind, ControlValue, SetCameraControl},
    tauri::invoke,
    ui::*,
};

/// What a kind of control needs to draw itself and to send.
#[derive(Clone, Copy)]
pub struct Setting {
    pub mac: StoredValue<String>,
    pub id: StoredValue<String>,
    pub label: StoredValue<String>,
    /// On screen. Ahead of the camera while a change is on its way.
    pub shown: RwSignal<Option<ControlValue>>,
    /// The last thing the camera said.
    known: StoredValue<Option<ControlValue>>,
    /// The last thing it was told to be.
    told: RwSignal<Option<ControlValue>>,
    pub busy: RwSignal<bool>,
    /// Picked while the one before it was still on its way.
    next: StoredValue<Option<ControlValue>>,
    problem: RwSignal<Option<String>>,
    note: RwSignal<Option<&'static str>>,
    confirm: StoredValue<Option<String>>,
    /// Waits for a yes.
    asked: RwSignal<Option<ControlValue>>,
    asking: RwSignal<bool>,
    action: bool,
}

impl Setting {
    fn new(mac: StoredValue<String>, control: &Control) -> Self {
        Self {
            mac,
            id: StoredValue::new(control.id.clone()),
            label: StoredValue::new(control.label.clone()),
            shown: RwSignal::new(control.value.clone()),
            known: StoredValue::new(control.value.clone()),
            told: RwSignal::new(None),
            busy: RwSignal::new(false),
            next: StoredValue::new(None),
            problem: RwSignal::new(None),
            note: RwSignal::new(None),
            confirm: StoredValue::new(control.confirm.clone()),
            asked: RwSignal::new(None),
            asking: RwSignal::new(false),
            action: control.kind == ControlKind::Action,
        }
    }

    /// The user picked this.
    pub fn pick(self, value: ControlValue) {
        if self.action && self.busy.get_untracked() {
            return;
        }
        if !self.action {
            self.shown.set(Some(value.clone()));
        }
        if self.confirm.with_value(Option::is_some) {
            self.asked.set(Some(value));
            self.asking.set(true);
        } else {
            self.send(value);
        }
    }

    fn answered(self, yes: bool) {
        let Some(value) = self.asked.try_update(Option::take).flatten() else { return };
        if yes {
            self.send(value);
        } else {
            self.shown.set(self.known.get_value());
        }
    }

    fn send(self, value: ControlValue) {
        self.problem.set(None);
        self.note.set(None);
        if self.busy.get_untracked() {
            return self.next.set_value(Some(value));
        }
        self.busy.set(true);
        spawn_local(async move {
            let mut value = value;
            loop {
                let Some((mac, id)) = self.mac.try_get_value().zip(self.id.try_get_value()) else { return };
                let reply = invoke(SetCameraControl { mac, id, value: value.clone() }).await;
                // The panel may be gone by now.
                let Some(next) = self.next.try_update_value(Option::take) else { return };
                if let Ok(control) = &reply {
                    self.known.set_value(control.value.clone());
                    self.told.set(Some(value.clone()));
                }
                if let Some(next) = next {
                    value = next;
                    continue;
                }
                self.shown.set(self.known.get_value());
                match reply {
                    Err(error) => self.problem.set(Some(error)),
                    Ok(_) if self.action => self.note.set(Some("Sent to the camera.")),
                    Ok(control) if control.value.as_ref().is_some_and(|now| *now != value) => {
                        self.note.set(Some("The camera still reports another value. It may need a moment."));
                    }
                    Ok(_) => {}
                }
                break;
            }
            self.busy.set(false);
        });
    }
}

#[component]
pub fn Row(mac: StoredValue<String>, control: Control) -> impl IntoView {
    let setting = Setting::new(mac, &control);
    let unknown = control.value.is_none();
    let label = control.label.clone();
    let help = control.help.clone();
    let kind = control.kind;
    let body = match control.kind {
        ControlKind::Toggle if unknown => view! { <Told setting /> }.into_any(),
        ControlKind::Toggle => view! {
            <Switch
                checked=Signal::derive(move || setting.shown.get() == Some(ControlValue::Bool(true)))
                on_change=move |on| setting.pick(ControlValue::Bool(on))
                attr:aria-label=label.clone()
            />
        }
        .into_any(),
        ControlKind::Choice => view! { <Pick setting control=control.clone() /> }.into_any(),
        ControlKind::Range => view! { <Slide setting control=control.clone() /> }.into_any(),
        ControlKind::Action => view! {
            <Button small=true busy=setting.busy on:click=move |_| setting.pick(ControlValue::Bool(true))>{setting.label.get_value()}</Button>
        }
        .into_any(),
        ControlKind::Unknown => ().into_any(),
    };
    let honest = move || {
        if !unknown || kind == ControlKind::Action {
            return None;
        }
        Some(match (kind, setting.told.get()) {
            (ControlKind::Toggle, Some(ControlValue::Bool(on))) => {
                format!(
                    "You turned it {} here. The camera doesn’t say whether it still is.",
                    if on { "on" } else { "off" }
                )
            }
            (ControlKind::Toggle, _) => "The camera doesn’t say whether this is on.".to_string(),
            _ if setting.shown.read().is_some() => return None,
            _ => "The camera doesn’t say what this is set to.".to_string(),
        })
    };
    let yes = label.clone();
    let title = label.clone();
    let words = control.confirm.clone();
    // Closing the question in any other way is a no.
    Effect::new(move |before: Option<bool>| {
        let open = setting.asking.get();
        if before == Some(true) && !open {
            untrack(|| setting.answered(false));
        }
        open
    });
    view! {
        <div
            class="controls-row"
            class:busy=setting.busy
            data-control=control.id.clone()
            data-kind=format!("{kind:?}").to_lowercase()
            aria-busy=move || flag(setting.busy.get())
        >
            <div class="controls-main">
                {(kind != ControlKind::Action).then(|| view! { <b>{label.clone()}</b> })}
                <span class="controls-spin spin" hidden=move || kind == ControlKind::Action || !setting.busy.get()>{icon("circle-notch")}</span>
                {body}
            </div>
            {help.map(|help| view! { <p>{help}</p> })}
            {move || honest().map(|words| view! { <p class="controls-honest">{words}</p> })}
            <div role="status">
                {move || setting.note.get().map(|note| view! { <p>{note}</p> })}
                {move || setting.problem.get().map(|problem| view! {
                    <p class="controls-problem">{icon("warning")} <span>{problem}</span></p>
                })}
            </div>
            {words.map(|words| view! {
                <Dialog open=setting.asking dismiss=true>
                    <h2>{format!("{title}?")}</h2>
                    <p>{words}</p>
                    <div class="row">
                        <Button look=Look::Ghost attr:data-do="no" on:click=move |_| setting.asking.set(false)>"Cancel"</Button>
                        <Button
                            look=Look::Danger
                            attr:data-do="yes"
                            on:click=move |_| {
                                setting.answered(true);
                                setting.asking.set(false);
                            }
                        >
                            {yes}
                        </Button>
                    </div>
                </Dialog>
            })}
        </div>
    }
}

/// On and off as two buttons, for something whose state nobody knows. A switch
/// would claim one.
#[component]
fn Told(setting: Setting) -> impl IntoView {
    let button = move |on: bool, words: &'static str| {
        view! {
            <button
                type="button"
                aria-pressed=move || flag(setting.shown.get().or(setting.told.get()) == Some(ControlValue::Bool(on)))
                on:click=move |_| setting.pick(ControlValue::Bool(on))
            >
                {words}
            </button>
        }
    };
    view! {
        <div class="controls-told" role="group" aria-label=setting.label.get_value()>
            {button(false, "Off")}
            {button(true, "On")}
        </div>
    }
}

#[component]
fn Pick(setting: Setting, control: Control) -> impl IntoView {
    let choices = StoredValue::new(control.options.unwrap_or_default());
    // Values can be numbers or words, so the list goes by position.
    let at = Memo::new(move |_| {
        let shown = setting.shown.get()?;
        choices.with_value(|all| all.iter().position(|c| c.value == shown))
    });
    let options = Signal::derive(move || {
        let mut options: Vec<(String, String)> =
            choices.with_value(|all| all.iter().enumerate().map(|(i, c)| (i.to_string(), c.label.clone())).collect());
        if at.get().is_none() {
            options.insert(0, (String::new(), "Not known".into()));
        }
        options
    });
    let pick = move |key: String| {
        let picked =
            key.parse::<usize>().ok().and_then(|i| choices.with_value(|all| all.get(i).map(|c| c.value.clone())));
        if let Some(value) = picked {
            setting.pick(value);
        }
    };
    view! {
        <Select
            label=setting.label.get_value()
            options=options
            value=Signal::derive(move || at.get().map(|i| i.to_string()).unwrap_or_default())
            on_pick=pick
        />
    }
}

#[component]
fn Slide(setting: Setting, control: Control) -> impl IntoView {
    let (min, max) = (control.min.unwrap_or(0.0), control.max.unwrap_or(100.0));
    let step = control.step.filter(|s| *s > 0.0).unwrap_or(1.0);
    let number = move || match setting.shown.get() {
        Some(ControlValue::Number(n)) => Some(n),
        _ => None,
    };
    // While dragging only the number moves.
    let held = RwSignal::new(None::<f64>);
    let shown = move || held.get().or_else(number);
    let keys = StoredValue::new_local(None::<crate::dom::Timer>);
    let by_key = StoredValue::new(false);
    let send = move |n: f64| {
        setting.pick(ControlValue::Number(n));
        held.set(None);
    };
    let change = move |n: f64| {
        if by_key.get_value() {
            // Each press of an arrow key is a change of its own to the browser.
            keys.set_value(crate::dom::Timer::start(500, move || send(n)));
        } else {
            send(n);
        }
    };
    view! {
        <output>{move || shown().map_or_else(|| "Not known".to_string(), |n| n.to_string())}</output>
        <div
            class="controls-slide"
            class:unknown=move || shown().is_none()
            on:keydown=move |_| by_key.set_value(true)
            on:pointerdown=move |_| {
                by_key.set_value(false);
                keys.set_value(None);
            }
        >
            <Slider
                label=setting.label.get_value()
                value=Signal::derive(move || shown().unwrap_or(min))
                min=min
                max=max
                step=step
                on_input=move |n: f64| held.set(Some(n))
                on_change=change
            />
        </div>
    }
}
