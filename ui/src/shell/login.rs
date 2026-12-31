use leptos::prelude::*;

use crate::{
    api::{CancelCode, OpenKeyPage, ResendCode, SignIn, SubmitCode},
    ctx::{Ctx, Place},
    ui::icon,
};

/// Where signing in is. Offline mode without saved cameras gets stuck here,
/// because signing in needs the internet.
#[derive(Clone, Copy, PartialEq)]
enum Step {
    Start,
    /// The account wants a two-step code.
    Code,
    Offline,
}

#[component]
pub fn Login() -> impl IntoView {
    let ctx = Ctx::get();
    let state = ctx.snapshot;
    let step = Memo::new(move |_| {
        let state = state.read();
        match (state.offline, state.code_from.is_some()) {
            (true, _) => Step::Offline,
            (_, true) => Step::Code,
            _ => Step::Start,
        }
    });
    let is = move |wanted: Step| step.get() == wanted;
    let busy = Memo::new(move |_| state.read().exchanging);
    let code_from = Memo::new(move |_| state.read().code_from.clone());
    let problem = Memo::new(move |_| state.read().auth_error.clone());
    let [email, password, key_id, api_key] = [(); 4].map(|()| RwSignal::new(String::new()));
    let code = RwSignal::new(String::new());
    let code_field = NodeRef::<leptos::html::Input>::new();
    let signed_in = Memo::new(move |_| state.read().signed_in);
    // Nothing secret stays behind in the page.
    Effect::new(move |_| {
        if signed_in.get() {
            for field in [email, password, key_id, api_key] {
                field.set(String::new());
            }
        }
    });
    Effect::new(move |_| {
        code.set(String::new());
        if is(Step::Code) {
            // Once it is shown.
            request_animation_frame(move || {
                if let Some(field) = code_field.get_untracked() {
                    let _ = field.focus();
                }
            });
        }
    });

    let lede = move || match step.get() {
        Step::Start => "Use the account your cameras belong to, and an API key from the camera maker.",
        Step::Code => match code_from.get().as_deref() {
            Some("sms") => "Enter the code that was just sent to your phone.",
            Some("email") => "Enter the code that was just sent to your email address.",
            _ => "Enter the code that your authenticator app shows.",
        },
        Step::Offline => "Offline mode is on. Signing in needs the internet, so turn it off first.",
    };
    let ready = move || {
        !password.read().is_empty() && [email, key_id, api_key].iter().all(|field| !field.read().trim().is_empty())
    };
    let submit = move |event: web_sys::SubmitEvent| {
        event.prevent_default();
        if untrack(ready) {
            let login = SignIn {
                email: email.get_untracked(),
                password: password.get_untracked(),
                id: key_id.get_untracked(),
                key: api_key.get_untracked(),
            };
            ctx.send(login, "Couldn’t sign in");
        }
    };
    let submit_code = move |event: web_sys::SubmitEvent| {
        event.prevent_default();
        let code = code.get_untracked();
        if !code.trim().is_empty() && !busy.get_untracked() {
            ctx.send(SubmitCode { code }, "Couldn’t sign in");
        }
    };
    // The button that goes on, in both forms.
    let go = move |id: &'static str, ready: Signal<bool>| {
        view! {
            <button class="btn primary big" class:busy=busy id=id disabled=move || busy.get() || !ready.get()>
                <svg class="i" class:spin=busy>
                    <use_ href=move || if busy.get() { "#i-circle-notch" } else { "#i-lock-key" } />
                </svg>
                <span>{move || if busy.get() { "Signing in" } else { "Sign in" }}</span>
            </button>
        }
    };
    let field = move |id: &'static str, label: &'static str, kind: &'static str, value: RwSignal<String>| {
        view! {
            <label for=id>{label}</label>
            <input
                id=id
                class="field"
                type=kind
                autocomplete="off"
                spellcheck="false"
                disabled=busy
                prop:value=value
                on:input:target=move |e| value.set(e.target().value())
            />
        }
    };
    view! {
        <main id="login" class="login" hidden=move || *ctx.place.read() != Place::Login>
            <section class="scene" aria-hidden="true">
                <div class="scene-art" inner_html=include_str!("../../assets/scene.svg")></div>
                <p class="scene-line">"Live, straight from"<br />"your own cameras."</p>
            </section>
            <section class="signin">
                <div class="signin-inner">
                    <img class="mark" src="logo.png" alt="" width="52" height="52" />
                    <h1>"Ryze"</h1>
                    <p class="lede" id="login-lede">{lede}</p>
                    <div class="login-error" id="login-error" role="alert" hidden=move || problem.read().is_none()>
                        {icon("warning")}
                        <span>{problem}</span>
                    </div>
                    <form id="key-form" class="key-form" hidden=move || !is(Step::Start) on:submit=submit>
                        {field("key-email", "Email", "email", email)}
                        {field("key-password", "Password", "password", password)}
                        {field("key-id", "Key ID", "text", key_id)}
                        {field("key-secret", "API key", "password", api_key)}
                        {go("signin", Signal::derive(ready))}
                    </form>
                    <form id="code-form" class="key-form" hidden=move || !is(Step::Code) on:submit=submit_code>
                        <label for="code">"Code"</label>
                        <input
                            id="code"
                            class="field"
                            type="text"
                            inputmode="numeric"
                            autocomplete="one-time-code"
                            spellcheck="false"
                            disabled=busy
                            node_ref=code_field
                            prop:value=code
                            on:input:target=move |e| code.set(e.target().value())
                        />
                        {go("code-send", Signal::derive(move || !code.read().trim().is_empty()))}
                    </form>
                    <button
                        class="btn ghost"
                        id="code-again"
                        hidden=move || !is(Step::Code) || code_from.get().as_deref() == Some("app")
                        disabled=busy
                        on:click=move |_| ctx.send(ResendCode {}, "Couldn’t send a new code")
                    >
                        "Send a new code"
                    </button>
                    <button
                        class="btn ghost"
                        id="code-cancel"
                        hidden=move || !is(Step::Code)
                        disabled=busy
                        on:click=move |_| ctx.send(CancelCode {}, "Couldn’t go back")
                    >
                        "Back"
                    </button>
                    <button
                        class="btn ghost"
                        id="key-page"
                        hidden=move || !is(Step::Start) || busy.get()
                        on:click=move |_| ctx.send(OpenKeyPage {}, "Couldn’t open the page")
                    >
                        {icon("arrow-square-out")}
                        <span>"Get an API key"</span>
                    </button>
                    <button
                        class="btn primary big"
                        id="offline-off"
                        hidden=move || !is(Step::Offline)
                        on:click=move |_| ctx.set_offline(false)
                    >
                        "Turn off"
                    </button>
                    <button
                        class="btn ghost"
                        id="use-offline"
                        hidden=move || !state.read().offline_ready || busy.get() || !is(Step::Start)
                        on:click=move |_| ctx.set_offline(true)
                    >
                        {icon("house-line")}
                        <span>"Use offline"</span>
                    </button>
                </div>
            </section>
        </main>
    }
}
