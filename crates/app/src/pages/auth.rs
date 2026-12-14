//! `/login` and `/signup`: a card on
//! the page-loader backdrop, posting to `/api/auth/{login,signup}`, then a full
//! navigation to `?next=` (default `/my_tasks/list`).

use leptos::{prelude::*, task::spawn_local};
use leptos_meta::Title;
use leptos_router::hooks::use_query_map;

use crate::{
    auth::{self, hard_navigate, safe_next, urlencode},
    components::ui::{Button, ButtonSize, Field, Icon, IconName, IconSize, Input, Logo, Palette},
    features::security::SsoButtons,
};

/// If the access cookie expired but the refresh cookie is valid, skip the form.
fn resume_session(next: String) {
    Effect::new(move |_| {
        let next = next.clone();
        spawn_local(async move {
            #[cfg(feature = "hydrate")]
            if crate::api::refresh().await {
                hard_navigate(&next);
            }
            #[cfg(not(feature = "hydrate"))]
            let _ = next;
        });
    });
}

#[component]
fn AuthCard(
    #[prop(into)] title: String,
    #[prop(into)] subtitle: String,
    children: Children,
) -> impl IntoView {
    view! {
        <div class="pl-auth">
            <div class="pl-auth__brand">
                <Logo />
            </div>
            <div class="pl-auth__card">
                <h1 class="pl-auth__title">{title}</h1>
                <p class="pl-auth__subtitle">{subtitle}</p>
                {children()}
            </div>
            <p class="pl-auth__legal">"Planio · open-source project management"</p>
        </div>
    }
}

#[component]
fn ErrorBanner(error: RwSignal<Option<String>>) -> impl IntoView {
    view! {
        <Show when=move || error.get().is_some()>
            <div class="pl-auth__error" role="alert">
                <Icon icon=IconName::InfoCircle size=IconSize::Sm />
                <span>{move || error.get().unwrap_or_default()}</span>
            </div>
        </Show>
    }
}

#[component]
pub fn LoginPage() -> impl IntoView {
    let query = use_query_map();
    let next = Memo::new(move |_| safe_next(query.with(|q| q.get("next"))));
    resume_session(next.get_untracked());

    let email = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let error = RwSignal::new(query.with_untracked(|q| q.get("error")));
    let pending = RwSignal::new(false);

    let on_submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        if pending.get_untracked() {
            return;
        }
        if email.get_untracked().trim().is_empty() || password.get_untracked().is_empty() {
            error.set(Some("Enter your email and password.".into()));
            return;
        }
        pending.set(true);
        error.set(None);
        spawn_local(async move {
            match auth::login(
                email.get_untracked().trim().to_owned(),
                password.get_untracked(),
            )
            .await
            {
                Ok(auth::LoginOutcome::SignedIn) => hard_navigate(&next.get_untracked()),
                Ok(auth::LoginOutcome::TwoFactor { setup }) => hard_navigate(&format!(
                    "/login/2fa?next={}{}",
                    urlencode(&next.get_untracked()),
                    if setup { "&setup=1" } else { "" }
                )),
                Err(e) => {
                    error.set(Some(e.to_string()));
                    pending.set(false);
                }
            }
        });
    };

    let signup_href = move || {
        let n = next.get();
        if n == "/my_tasks/list" {
            "/signup".to_owned()
        } else {
            format!("/signup?next={}", urlencode(&n))
        }
    };

    view! {
        <Title text="Log in | Planio" />
        <AuthCard title="Log in to Planio" subtitle="Welcome back! Pick up where you left off.">
            <SsoButtons next=next />
            <form
                class="pl-auth__form"
                method="post"
                action=move || format!("/api/auth/login?next={}", urlencode(&next.get()))
                on:submit=on_submit
                novalidate
            >
                <ErrorBanner error=error />
                <Field label="Email address" label_for="login-email">
                    <Input
                        id="login-email"
                        r#type="email"
                        name="email"
                        autocomplete="email"
                        placeholder="name@company.com"
                        value=email
                        focus_ring=true
                        required=true
                    />
                </Field>
                <Field label="Password" label_for="login-password">
                    <Input
                        id="login-password"
                        r#type="password"
                        name="password"
                        autocomplete="current-password"
                        value=password
                        focus_ring=true
                        required=true
                    />
                </Field>
                <Button r#type="submit" palette=Palette::Teal size=ButtonSize::Md full_width=true loading=pending>
                    "Log in"
                </Button>
            </form>
            <p class="pl-auth__footer">
                "Don't have an account? " <a href=signup_href>"Sign up"</a>
            </p>
        </AuthCard>
    }
}

#[component]
pub fn SignupPage() -> impl IntoView {
    let query = use_query_map();
    let next = Memo::new(move |_| safe_next(query.with(|q| q.get("next"))));
    resume_session(next.get_untracked());

    let name = RwSignal::new(String::new());
    let email = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let error = RwSignal::new(query.with_untracked(|q| q.get("error")));
    let pending = RwSignal::new(false);

    let on_submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        if pending.get_untracked() {
            return;
        }
        let (n, e, p) = (
            name.get_untracked(),
            email.get_untracked(),
            password.get_untracked(),
        );
        if n.trim().is_empty() || e.trim().is_empty() || p.is_empty() {
            error.set(Some("Fill in your name, email and password.".into()));
            return;
        }
        pending.set(true);
        error.set(None);
        spawn_local(async move {
            match auth::signup(n.trim().to_owned(), e.trim().to_owned(), p).await {
                Ok(()) => hard_navigate(&next.get_untracked()),
                Err(err) => {
                    error.set(Some(err.to_string()));
                    pending.set(false);
                }
            }
        });
    };

    let login_href = move || {
        let n = next.get();
        if n == "/my_tasks/list" {
            "/login".to_owned()
        } else {
            format!("/login?next={}", urlencode(&n))
        }
    };

    view! {
        <Title text="Sign up | Planio" />
        <AuthCard title="Create your Planio account" subtitle="Plan, organize and track your team's work.">
            <SsoButtons next=next />
            <form
                class="pl-auth__form"
                method="post"
                action=move || format!("/api/auth/signup?next={}", urlencode(&next.get()))
                on:submit=on_submit
                novalidate
            >
                <ErrorBanner error=error />
                <Field label="Full name" label_for="signup-name">
                    <Input
                        id="signup-name"
                        name="name"
                        autocomplete="name"
                        placeholder="Ada Lovelace"
                        value=name
                        focus_ring=true
                        required=true
                    />
                </Field>
                <Field label="Email address" label_for="signup-email">
                    <Input
                        id="signup-email"
                        r#type="email"
                        name="email"
                        autocomplete="email"
                        placeholder="name@company.com"
                        value=email
                        focus_ring=true
                        required=true
                    />
                </Field>
                <Field label="Password" label_for="signup-password">
                    <Input
                        id="signup-password"
                        r#type="password"
                        name="password"
                        autocomplete="new-password"
                        placeholder="At least 8 characters"
                        value=password
                        focus_ring=true
                        required=true
                    />
                </Field>
                <Button r#type="submit" palette=Palette::Teal size=ButtonSize::Md full_width=true loading=pending>
                    "Sign up"
                </Button>
            </form>
            <p class="pl-auth__footer">
                "Already have an account? " <a href=login_href>"Log in"</a>
            </p>
        </AuthCard>
    }
}
