//! What the app asks of this computer, over the last two minutes.

use leptos::prelude::*;

use super::{
    Calm, Reading, SLOTS, Tile, Watch,
    numbers::{free, memory, points, rate},
};
use crate::{ctx::Ctx, dom, ui::*};

#[component]
pub fn System(watch: Watch) -> impl IntoView {
    let ctx = Ctx::get();
    let known = Memo::new(move |_| watch.stats.read().is_some());
    // `Into`, because the backend may not know it.
    let disk = move || watch.stats.with(|s| s.as_ref().and_then(|s| s.disk_free_gb));
    let library = move || watch.stats.with(|s| s.as_ref().map(|s| text::bytes(s.library_bytes)).unwrap_or_default());
    let low = move || disk().is_some_and(|gb| gb < 10.0);
    let content = move || {
        if !known.get() {
            return match watch.problem.get() {
                // It keeps trying by itself.
                Some(error) => view! { <Calm icon="warning" text=error /> }.into_any(),
                None => view! {
                    <div class="dashboard-meters">
                        {(0..3).map(|_| view! { <Skeleton class="dashboard-meter-wait" /> }).collect_view()}
                    </div>
                }
                .into_any(),
            };
        }
        view! {
            <div class="dashboard-meters" class:stale=move || watch.problem.read().is_some()>
                <Meter label="Processor" watch read=|r| r.cpu say=|v| format!("{v:.0}%") />
                <Meter label="Memory" watch read=|r| r.memory say=memory />
                <Meter label="Video data" watch read=|r| r.kbps say=rate />
            </div>
            <div class="dashboard-space">
                <button type="button" class="dashboard-fact" class:low=low data-fact="library" on:click=move |_| ctx.go("library", None)>
                    {icon("film-strip")}
                    <span>"Library"</span>
                    <b>{library}</b>
                </button>
                <button type="button" class="dashboard-fact" class:low=low data-fact="disk" on:click=move |_| ctx.go("settings", Some("storage".into()))>
                    {move || icon(if low() { "warning" } else { "hard-drives" })}
                    <span>{move || if low() { "Low disk space" } else { "Free disk space" }}</span>
                    <b>{move || disk().map_or_else(|| "Unknown".into(), free)}</b>
                </button>
            </div>
            {move || watch.problem.get().map(|error| view! { <p class="dashboard-note" role="status">{format!("Not up to date. {error}")}</p> })}
        }
        .into_any()
    };
    view! {
        <Tile title="This computer" class="dashboard-system">
            {content}
        </Tile>
    }
}

/// A number, and the line of how it got there. Pointing at the line shows what
/// it was at that time.
#[component]
fn Meter(label: &'static str, watch: Watch, read: fn(&Reading) -> f64, say: fn(f64) -> String) -> impl IntoView {
    let line = Memo::new(move |_| watch.history.with(|all| points(&all.iter().map(read).collect::<Vec<_>>(), SLOTS)));
    let at = RwSignal::new(None::<usize>);
    let latest = move || watch.history.with(|all| all.last().map(|r| say(read(r))).unwrap_or_default());
    let shape = move |closed: bool| {
        line.with(|points| {
            let mut path = String::new();
            for (n, (x, y)) in points.iter().enumerate() {
                path += &format!("{}{x:.2},{y:.2}", if n == 0 { "M" } else { "L" });
            }
            if let (true, Some(first), Some(last)) = (closed, points.first(), points.last()) {
                path += &format!("L{:.2},100L{:.2},100Z", last.0, first.0);
            }
            path
        })
    };
    let marked = move || {
        let n = at.get()?;
        let point = line.with(|points| points.get(n).copied())?;
        let reading = watch.history.with(|all| all.get(n).copied())?;
        Some((point, reading))
    };
    let caption = move || match marked() {
        Some((_, r)) => {
            let seconds = ((dom::now() - r.at) / 1000.0).round();
            format!("{}, {seconds:.0} s ago", say(read(&r)))
        }
        None => label.to_string(),
    };
    let point_at = move |event: web_sys::PointerEvent| {
        let Some(target) = event.current_target() else { return };
        let target: web_sys::Element = wasm_bindgen::JsCast::unchecked_into(target);
        let area = target.get_bounding_client_rect();
        let x = (f64::from(event.client_x()) - area.x()) / area.width().max(1.0) * 100.0;
        at.set(line.with_untracked(|points| {
            let near = |p: &(f64, f64)| (p.0 - x).abs();
            (0..points.len()).min_by(|a, b| near(&points[*a]).total_cmp(&near(&points[*b])))
        }));
    };
    view! {
        <div class="dashboard-meter" role="img" aria-label=move || format!("{label}: {}", latest())>
            <span>{caption}</span>
            <b>{latest}</b>
            <div class="dashboard-spark" on:pointermove=point_at on:pointerleave=move |_| at.set(None)>
                <svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
                    <path class="area" d=move || shape(true) />
                    <path class="line" d=move || shape(false) />
                </svg>
                {move || marked().map(|((x, y), _)| view! {
                    <i class="hair" style:left=format!("{x}%")></i>
                    <i class="dot" style:left=format!("{x}%") style:top=format!("{y}%")></i>
                })}
            </div>
        </div>
    }
}
