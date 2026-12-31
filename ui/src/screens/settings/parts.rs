//! What the sections are made of.

use leptos::{prelude::*, task::spawn_local};

use super::catalog::{Item, Section, words};
use crate::{
    api::{Camera, Command, Settings},
    ctx::Ctx,
    dom,
    tauri::invoke,
    ui::{text::model_name, *},
};

/// The search. Without one, everything is found.
#[derive(Clone, Copy)]
pub struct Find {
    pub text: RwSignal<String>,
    pub words: Memo<Vec<String>>,
}

impl Find {
    pub fn new() -> Self {
        let text = RwSignal::new(String::new());
        Self { text, words: Memo::new(move |_| words(&text.read())) }
    }

    pub fn on(self) -> bool {
        !self.words.read().is_empty()
    }

    pub fn item(self, ctx: Ctx, item: Item) -> bool {
        let words = self.words.read();
        item.found(&words, "")
            || item.per_camera() && ctx.cameras.with(|all| all.iter().any(|c| item.found(&words, &c.name)))
    }

    pub fn camera(self, item: Item, name: &str) -> bool {
        item.found(&self.words.read(), name)
    }

    pub fn count(self, ctx: Ctx, section: Section) -> usize {
        Item::ALL.iter().filter(|item| item.section() == section && self.item(ctx, **item)).count()
    }
}

/// A part of the settings, to read in a closure.
pub fn setting<T: PartialEq + Clone + Send + Sync + 'static>(
    read: impl Fn(&Settings) -> T + Send + Sync + 'static,
) -> Memo<T> {
    let ctx = Ctx::get();
    Memo::new(move |_| ctx.settings.with(|s| read(s)))
}

/// One setting: its words at the left, its control at the right.
#[component]
pub fn Setting(
    item: Item,
    /// Instead of the note in the catalog.
    #[prop(optional, into)]
    note: Option<Signal<String>>,
    children: Children,
) -> impl IntoView {
    let ctx = Ctx::get();
    let find = expect_context::<Find>();
    let note = note.unwrap_or_else(|| Signal::stored(item.note().to_string()));
    view! {
        <Line label=item.title() note=note attr:data-item=format!("{item:?}") attr:hidden=move || !find.item(ctx, item)>
            {children()}
        </Line>
    }
}

/// A setting that is on or off.
#[component]
pub fn Toggle(
    item: Item,
    #[prop(optional, into)] note: Option<Signal<String>>,
    #[prop(into)] on: Signal<bool>,
    set: fn(&mut Settings, bool),
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let ctx = Ctx::get();
    let note = note.unwrap_or_else(|| Signal::stored(item.note().to_string()));
    view! {
        <Setting item note>
            <Switch
                checked=on
                disabled
                on_change=move |on| ctx.save_settings(|s| set(s, on))
                attr:aria-label=item.title()
            />
        </Setting>
    }
}

/// A setting with a list below it. The heading hides when nothing in it is found.
#[component]
pub fn Block(item: Item, #[prop(optional, into)] actions: ViewFnOnce, children: Children) -> impl IntoView {
    let ctx = Ctx::get();
    let find = expect_context::<Find>();
    view! {
        <section class="settings-block" data-item=format!("{item:?}") hidden=move || !find.item(ctx, item)>
            <header>
                <div>
                    <h3>{item.title()}</h3>
                    {(!item.note().is_empty()).then(|| view! { <p>{item.note()}</p> })}
                </div>
                {actions.run()}
            </header>
            {children()}
        </section>
    }
}

/// A line for each camera that fits the search.
#[component]
pub fn PerCamera<V: IntoView + 'static>(
    item: Item,
    line: impl Fn(Camera) -> V + Clone + Send + Sync + 'static,
) -> impl IntoView {
    let ctx = Ctx::get();
    let find = expect_context::<Find>();
    let some = Memo::new(move |_| !ctx.cameras.read().is_empty());
    let empty = move || {
        let waiting = ctx.snapshot.with(|s| !s.loaded && s.fetch_error.is_none());
        if waiting {
            view! { <Skeleton class="settings-wait" /> }.into_any()
        } else {
            view! { <p class="settings-none">"No cameras yet. They show up here once the app has found them."</p> }
                .into_any()
        }
    };
    view! {
        <Show when=move || some.get() fallback=empty>
            <ul class="settings-cameras">
                {
                    let line = line.clone();
                    view! {
                        <For each=move || ctx.cameras.get() key=|c| (c.mac.clone(), c.name.clone()) let:camera>
                            {
                                let name = camera.name.clone();
                                view! { <li hidden=move || !find.camera(item, &name)>{line(camera)}</li> }
                            }
                        </For>
                    }
                }
            </ul>
        </Show>
    }
}

/// The name of a camera at the start of its line.
#[component]
pub fn CameraName(camera: Camera) -> impl IntoView {
    view! {
        <div class="settings-camera">
            <b title=camera.name.clone()>{camera.name.clone()}</b>
            <span>{model_name(&camera.model).to_string()}</span>
        </div>
    }
}

/// A slider with its value. Shows the change while dragging, saves when let go.
#[component]
pub fn Range(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] value: Signal<f64>,
    #[prop(optional, default = 0.0)] min: f64,
    #[prop(optional, default = 100.0)] max: f64,
    unit: fn(f64) -> String,
    #[prop(into)] on_save: Callback<f64>,
) -> impl IntoView {
    let draft = RwSignal::new(None::<f64>);
    let shown = Signal::derive(move || draft.get().unwrap_or(value.get()));
    view! {
        <div class="settings-range">
            <Slider
                label
                min
                max
                value=shown
                on_input=move |v| draft.set(Some(v))
                on_change=move |v| {
                    on_save.run(v);
                    draft.set(None);
                }
                attr:aria-valuetext=move || unit(shown.get())
            />
            <output>{move || unit(shown.get())}</output>
        </div>
    }
}

pub fn percent(v: f64) -> String {
    format!("{v:.0}%")
}

/// Choices for a number, with the current one added if it is unusual.
pub fn numbers(usual: &[u32], now: u32, name: fn(u32) -> String) -> Vec<(String, String)> {
    let mut all = usual.to_vec();
    if !all.contains(&now) {
        // Zero stands for "off" and stays first.
        let at = all.iter().position(|n| *n > now).unwrap_or(all.len());
        all.insert(at, now);
    }
    all.into_iter().map(|n| (n.to_string(), name(n))).collect()
}

/// `90` as "1 minute 30 seconds" is too much; this keeps to one unit where it can.
pub fn seconds(n: u32) -> String {
    match n {
        1 => "1 second".into(),
        60 => "1 minute".into(),
        n if n >= 60 && n % 60 == 0 => format!("{} minutes", n / 60),
        n => format!("{n} seconds"),
    }
}

/// What a command gave: `None` while waiting.
pub struct Fetch<C: Command>
where
    C::Reply: Send + Sync,
{
    pub reply: RwSignal<Option<Result<C::Reply, String>>>,
}

impl<C: Command> Clone for Fetch<C>
where
    C::Reply: Send + Sync,
{
    fn clone(&self) -> Self {
        *self
    }
}
impl<C: Command> Copy for Fetch<C> where C::Reply: Send + Sync {}

impl<C: Command + 'static> Fetch<C>
where
    C::Reply: Send + Sync,
{
    pub fn idle() -> Self {
        Self { reply: RwSignal::new(None) }
    }

    pub fn start(command: C) -> Self {
        let fetch = Self::idle();
        fetch.again(command);
        fetch
    }

    pub fn again(self, command: C) {
        self.reply.set(None);
        spawn_local(async move {
            self.reply.try_set(Some(invoke(command).await));
        });
    }

    /// Asks again and again until the component is gone, but not while the
    /// window is hidden.
    pub fn repeat(make: fn() -> C, every_ms: i32) -> Self {
        let fetch = Self::idle();
        spawn_local(async move {
            while !fetch.reply.is_disposed() {
                if document().hidden() {
                    dom::shown().await;
                    continue;
                }
                fetch.reply.try_set(Some(invoke(make()).await));
                dom::sleep(every_ms).await;
            }
        });
        fetch
    }
}

/// A failure inside a section, with a way to try again.
#[component]
pub fn Failed(#[prop(into)] text: Signal<String>, #[prop(into)] again: Callback<()>) -> impl IntoView {
    view! {
        <Banner text>
            <Button small=true on:click=move |_| again.run(())>"Try again"</Button>
        </Banner>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unusual_numbers_join_the_list() {
        let list = |now| numbers(&[0, 10, 30], now, seconds).into_iter().map(|n| n.0).collect::<Vec<_>>();
        assert_eq!(list(10), ["0", "10", "30"]);
        assert_eq!(list(20), ["0", "10", "20", "30"]);
        assert_eq!(list(90), ["0", "10", "30", "90"]);
    }

    #[test]
    fn seconds_in_words() {
        assert_eq!(
            [seconds(1), seconds(45), seconds(60), seconds(90), seconds(600)],
            ["1 second", "45 seconds", "1 minute", "90 seconds", "10 minutes"]
        );
    }
}
