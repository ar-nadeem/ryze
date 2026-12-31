use leptos::prelude::*;

use crate::{
    api::ToastKind,
    ctx::{Ctx, Toast},
    dom::Timer,
    ui::icon,
};

#[component]
pub fn Toasts() -> impl IntoView {
    let ctx = Ctx::get();
    view! {
        <div id="toasts" role="status" aria-live="polite">
            <For each=move || ctx.toasts.get() key=|toast| toast.id let:toast>
                <ToastCard toast />
            </For>
        </div>
    }
}

#[component]
fn ToastCard(toast: Toast) -> impl IntoView {
    let ctx = Ctx::get();
    let Toast { id, kind, title, detail, action } = toast;
    let failed = kind == ToastKind::Error;
    let leaving = RwSignal::new(false);
    let timer = StoredValue::new_local(None::<Timer>);
    let leave = move || {
        leaving.set(true);
        timer.set_value(Timer::start(240, move || ctx.toasts.update(|all| all.retain(|t| t.id != id))));
    };
    let wait = move || {
        if !leaving.get_untracked() {
            timer.set_value(Timer::start(if failed { 9000 } else { 5500 }, leave));
        }
    };
    let hold = move || {
        if !leaving.get_untracked() {
            timer.set_value(None);
        }
    };
    wait();
    let button = action.map(|action| {
        let run = action.run;
        let click = move |_| {
            run();
            leave();
        };
        view! {
            <button class="btn small" on:click=click>
                {action.label}
            </button>
        }
    });
    view! {
        <div
            class="toast"
            class:error=failed
            class:ok=!failed
            class:leave=leaving
            on:mouseenter=move |_| hold()
            on:mouseleave=move |_| wait()
        >
            {icon(if failed { "warning" } else { "check-circle" })}
            <div>
                <b>{title}</b>
                {(!detail.is_empty()).then(|| view! { <p>{detail}</p> })}
                {button}
            </div>
            <button class="icon-btn" aria-label="Dismiss" on:click=move |_| leave()>
                {icon("x")}
            </button>
        </div>
    }
}
