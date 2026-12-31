//! How the app connects, and why a camera doesn't.

use leptos::{prelude::*, task::spawn_local};

use super::{catalog::Item, parts::*};
use crate::{
    api::{Camera, Check, Diagnose},
    ctx::Ctx,
    tauri::invoke,
    ui::*,
};

#[derive(Clone, Debug, Default, PartialEq)]
enum Finding {
    #[default]
    None,
    Waiting,
    Busy,
    Done(Vec<Check>),
    Failed(String),
}

/// The state of each camera's check, by its address.
#[derive(Clone, Copy)]
struct Findings {
    all: RwSignal<Vec<(String, Finding)>>,
    running: RwSignal<bool>,
}

impl Findings {
    fn of(self, mac: &str) -> Finding {
        self.all.with(|all| all.iter().find(|f| f.0 == mac).map(|f| f.1.clone()).unwrap_or_default())
    }

    /// Reports whether the screen is still there.
    fn put(self, mac: &str, finding: Finding) -> bool {
        let put = |all: &mut Vec<(String, Finding)>| {
            all.retain(|f| f.0 != mac);
            all.push((mac.to_string(), finding));
        };
        self.all.try_update(put).is_some()
    }

    /// One after the other, because each check takes some of the network.
    fn check(self, macs: Vec<String>) {
        if self.running.get_untracked() {
            return;
        }
        self.running.set(true);
        for mac in &macs {
            self.put(mac, Finding::Waiting);
        }
        spawn_local(async move {
            for mac in macs {
                if !self.put(&mac, Finding::Busy) {
                    return;
                }
                let finding = match invoke(Diagnose { mac: mac.clone() }).await {
                    Ok(checks) => Finding::Done(checks),
                    Err(error) => Finding::Failed(error),
                };
                self.put(&mac, finding);
            }
            self.running.try_set(false);
        });
    }
}

#[component]
pub fn Network() -> impl IntoView {
    let ctx = Ctx::get();
    let findings = Findings { all: RwSignal::default(), running: RwSignal::new(false) };
    provide_context(findings);
    let stall = setting(|s| f64::from(s.network.stall_seconds));
    let backoff = setting(|s| s.network.max_backoff_seconds);
    let none = Memo::new(move |_| ctx.cameras.read().is_empty());
    let all = move |_| findings.check(ctx.cameras.with_untracked(|all| all.iter().map(|c| c.mac.clone()).collect()));
    view! {
        <Setting item=Item::LocalOnly>
            <Switch
                checked=setting(|s| s.network.offline)
                on_change=move |on| ctx.set_offline(on)
                attr:aria-label=Item::LocalOnly.title()
            />
        </Setting>
        <Setting item=Item::Stall>
            <Range
                label=Item::Stall.title()
                value=stall
                min=5.0
                max=60.0
                unit=|v| seconds(v as u32)
                on_save=move |v: f64| ctx.save_settings(|s| s.network.stall_seconds = v as u32)
            />
        </Setting>
        <Setting item=Item::Backoff>
            <Select
                label=Item::Backoff.title()
                options=Signal::derive(move || numbers(&[5, 10, 30, 60, 120, 300, 600], backoff.get(), seconds))
                value=Signal::derive(move || backoff.get().to_string())
                on_pick=move |n: String| {
                    if let Ok(n) = n.parse() {
                        ctx.save_settings(|s| s.network.max_backoff_seconds = n);
                    }
                }
                attr:id="settings-backoff"
            />
        </Setting>
        <Block
            item=Item::Diagnose
            actions=move || view! {
                <Button small=true icon="heartbeat" busy=findings.running disabled=none on:click=all attr:id="settings-check-all">
                    "Check all"
                </Button>
            }
        >
            <PerCamera item=Item::Diagnose line=|camera| view! { <CheckLine camera /> } />
        </Block>
    }
}

#[component]
fn CheckLine(camera: Camera) -> impl IntoView {
    let ctx = Ctx::get();
    let findings = expect_context::<Findings>();
    let mac = StoredValue::new(camera.mac.clone());
    let finding = Memo::new(move |_| mac.with_value(|mac| findings.of(mac)));
    let status = Memo::new(move |_| mac.with_value(|mac| ctx.status(mac)));
    let label = format!("Check {}", camera.name);
    let summary = move || match finding.get() {
        Finding::None => None,
        Finding::Waiting => Some("Waiting".to_string()),
        Finding::Busy => Some("Checking".to_string()),
        Finding::Failed(_) => Some("Couldn’t check".to_string()),
        Finding::Done(checks) => Some(match checks.iter().filter(|c| c.ok == Some(false)).count() {
            0 => "No problems found".to_string(),
            1 => "1 problem found".to_string(),
            n => format!("{n} problems found"),
        }),
    };
    let results = move || match finding.get() {
        Finding::Failed(error) => {
            Some(view! { <p class="settings-failed">{icon("warning")}<span>{error}</span></p> }.into_any())
        }
        Finding::Done(checks) => {
            Some(view! { <ul class="settings-checks">{checks.into_iter().map(result).collect_view()}</ul> }.into_any())
        }
        _ => None,
    };
    view! {
        <CameraName camera />
        <span class="settings-finding" role="status">{summary}</span>
        <span class="pill" data-s=move || status.get().code()>{move || status.get().label()}</span>
        <Button
            small=true
            busy=Signal::derive(move || *finding.read() == Finding::Busy)
            disabled=findings.running
            on:click=move |_| findings.check(vec![mac.get_value()])
            attr:aria-label=label
        >
            "Check"
        </Button>
        {results}
    }
}

fn result(check: Check) -> impl IntoView {
    let (state, glyph, says) = match check.ok {
        Some(true) => ("good", "check", "OK"),
        Some(false) => ("bad", "x", "Problem"),
        None => ("none", "minus", "Doesn’t apply"),
    };
    view! {
        <li data-ok=state>
            <i title=says>{icon(glyph)}</i>
            <b>{check.label}</b>
            <span>{check.detail}</span>
        </li>
    }
}
