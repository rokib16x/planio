//! Account & security: change password (signs out the other sessions), the
//! active sessions (revoke one, sign out the others or everywhere) and account
//! deletion (typed confirmation; refused while the viewer is the only owner of
//! a workspace with other members).

use leptos::{prelude::*, task::spawn_local};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{graphql as q, widgets::Section};
use crate::{
    api::{gql, handle_error, post_json},
    auth::{hard_navigate, logout},
    components::ui::{
        Badge, Button, ButtonSize, ButtonVariant, Field, Input, Palette, Spinner,
        dates::date_prefs, use_toasts,
    },
    features::task_detail::time::{now, to_local},
    state::{entities::parse_time, global::GlobalState},
};

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSession {
    pub id: String,
    pub device: String,
    pub user_agent: Option<String>,
    pub created_at: String,
    pub last_used_at: String,
    pub current: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionsData {
    my_sessions: Vec<AccountSession>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Blocker {
    name: String,
    other_members: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BlockersData {
    my_account_deletion_blockers: Vec<Blocker>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangePasswordData {
    change_my_password: ChangePasswordPayload,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangePasswordPayload {
    revoked_sessions: i64,
}

/// "Mar 5, 5:30 pm" (date preferences).
fn when(s: &str) -> String {
    let Some(t) = parse_time(s) else {
        return String::new();
    };
    let p = date_prefs();
    let l = to_local(t);
    format!("{}, {}", p.short_date(l.date()), p.time(l.time()))
}

/// "Active now" / "5 minutes ago" / a date.
fn last_active(s: &str) -> String {
    let Some(t) = parse_time(s) else {
        return String::new();
    };
    let mins = (now() - t).num_minutes();
    match mins {
        m if m < 16 => "Active now".into(),
        m if m < 60 => format!("Active {m} minutes ago"),
        m if m < 24 * 60 => format!("Active {} hours ago", m / 60),
        _ => format!("Last active {}", when(s)),
    }
}

#[component]
pub fn AccountTab() -> impl IntoView {
    provide_context(SessionsReload(RwSignal::new(0)));
    view! {
        <PasswordSection />
        <crate::features::security::SecuritySettings />
        <SessionsSection />
        <DeleteSection />
    }
}

#[component]
fn PasswordSection() -> impl IntoView {
    let toasts = use_toasts();
    let reload = use_context::<SessionsReload>();
    let current = RwSignal::new(String::new());
    let new = RwSignal::new(String::new());
    let confirm = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let submitted = RwSignal::new(false);
    let server_error = RwSignal::new(None::<String>);
    let new_error = Signal::derive(move || {
        (submitted.get() && new.with(|n| n.chars().count() < 8))
            .then(|| "Use at least 8 characters".to_owned())
    });
    let confirm_error = Signal::derive(move || {
        (submitted.get() && new.get() != confirm.get())
            .then(|| "The passwords don't match".to_owned())
    });
    let save = move || {
        submitted.set(true);
        server_error.set(None);
        if new_error.get_untracked().is_some() || confirm_error.get_untracked().is_some() {
            return;
        }
        busy.set(true);
        let vars = json!({ "input": { "currentPassword": current.get_untracked(), "newPassword": new.get_untracked() } });
        spawn_local(async move {
            match gql::<ChangePasswordData>(q::CHANGE_MY_PASSWORD, vars).await {
                Ok(d) => {
                    let n = d.change_my_password.revoked_sessions;
                    toasts.success(
                        "Password changed",
                        if n == 0 {
                            "No other sessions were signed in.".to_owned()
                        } else {
                            format!(
                                "{n} other session{} signed out.",
                                if n == 1 { " was" } else { "s were" }
                            )
                        },
                    );
                    current.set(String::new());
                    new.set(String::new());
                    confirm.set(String::new());
                    submitted.set(false);
                    if let Some(r) = reload {
                        r.0.update(|v| *v += 1);
                    }
                }
                Err(e) => server_error.set(Some(handle_error(e).to_string())),
            }
            busy.set(false);
        });
    };
    view! {
        <Section title="Password" description="Changing it signs you out on every other device.">
            <form
                class="pl-settings__form"
                on:submit=move |ev| {
                    ev.prevent_default();
                    save();
                }
            >
                <Field label="Current password" label_for="pw-current" error=Signal::derive(move || server_error.get())>
                    <Input id="pw-current" r#type="password" autocomplete="current-password" value=current />
                </Field>
                <Field label="New password" label_for="pw-new" error=new_error>
                    <Input id="pw-new" r#type="password" autocomplete="new-password" value=new invalid=Signal::derive(move || new_error.get().is_some()) />
                </Field>
                <Field label="Confirm new password" label_for="pw-confirm" error=confirm_error>
                    <Input id="pw-confirm" r#type="password" autocomplete="new-password" value=confirm invalid=Signal::derive(move || confirm_error.get().is_some()) />
                </Field>
                <div class="pl-settings__actions">
                    <Button
                        r#type="submit"
                        palette=Palette::Teal
                        size=ButtonSize::Sm
                        loading=busy
                        disabled=Signal::derive(move || current.with(String::is_empty) || new.with(String::is_empty))
                    >
                        "Change password"
                    </Button>
                </div>
            </form>
        </Section>
    }
}

/// Bumped to reload the sessions list.
#[derive(Clone, Copy)]
struct SessionsReload(RwSignal<u32>);

#[component]
fn SessionsSection() -> impl IntoView {
    let toasts = use_toasts();
    let reload =
        use_context::<SessionsReload>().unwrap_or_else(|| SessionsReload(RwSignal::new(0)));
    let sessions = RwSignal::new(None::<Vec<AccountSession>>);
    let error = RwSignal::new(None::<String>);
    // Client-only: the current-session marker comes from the browser's cookie.
    Effect::new(move |_| {
        reload.0.track();
        spawn_local(async move {
            match gql::<SessionsData>(q::MY_SESSIONS, json!({})).await {
                Ok(d) => {
                    error.set(None);
                    sessions.set(Some(d.my_sessions));
                }
                Err(e) => error.set(Some(handle_error(e).to_string())),
            }
        });
    });
    let revoke = move |s: AccountSession| {
        if s.current {
            spawn_local(logout());
            return;
        }
        spawn_local(async move {
            match gql::<Value>(q::REVOKE_MY_SESSION, json!({ "id": s.id })).await {
                Ok(_) => {
                    sessions.update(|v| {
                        if let Some(v) = v {
                            v.retain(|x| x.id != s.id);
                        }
                    });
                    toasts.success("", format!("Signed out {}.", s.device));
                }
                Err(e) => {
                    toasts.error(
                        "Couldn't sign out that session",
                        handle_error(e).to_string(),
                    );
                }
            }
        });
    };
    let sign_out_others = move |_| {
        spawn_local(async move {
            match gql::<Value>(q::REVOKE_MY_OTHER_SESSIONS, json!({})).await {
                Ok(v) => {
                    let n = v
                        .get("revokeMyOtherSessions")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    toasts.success(
                        "",
                        format!(
                            "Signed out {n} other session{}.",
                            if n == 1 { "" } else { "s" }
                        ),
                    );
                    reload.0.update(|v| *v += 1);
                }
                Err(e) => {
                    toasts.error(
                        "Couldn't sign out the other sessions",
                        handle_error(e).to_string(),
                    );
                }
            }
        });
    };
    let sign_out_everywhere = move |_| {
        spawn_local(async move {
            let _ = post_json("/api/auth/revoke_refresh_tokens", &json!({})).await;
            hard_navigate("/login");
        });
    };
    let others = Signal::derive(move || {
        sessions.with(|s| {
            s.as_ref()
                .map(|s| s.iter().filter(|x| !x.current).count())
                .unwrap_or(0)
        })
    });
    view! {
        <Section
            title="Where you're signed in"
            description="Sessions stay signed in for 30 days of inactivity. Signing one out takes effect immediately on every device."
        >
            {move || match (sessions.get(), error.get()) {
                (_, Some(e)) => view! { <p class="pl-settings__error">{e}</p> }.into_any(),
                (None, _) => view! { <Spinner /> }.into_any(),
                (Some(list), _) => {
                    view! {
                        <ul class="pl-sessions" data-testid="Sessions">
                            {list
                                .into_iter()
                                .map(|s| {
                                    let s2 = s.clone();
                                    view! {
                                        <li class="pl-sessions__item" data-current=s.current.then_some("")>
                                            <div class="pl-sessions__text">
                                                <div class="pl-settings__label">
                                                    {s.device.clone()}
                                                    {s.current.then(|| view! { <Badge>"This device"</Badge> })}
                                                </div>
                                                <div class="pl-settings__hint">
                                                    {format!("Signed in {} · {}", when(&s.created_at), last_active(&s.last_used_at))}
                                                </div>
                                                {s.user_agent.clone().map(|ua| view! { <div class="pl-sessions__ua" title=ua.clone()>{ua.clone()}</div> })}
                                            </div>
                                            <Button variant=ButtonVariant::Outline size=ButtonSize::Xs on:click=move |_| revoke(s2.clone())>
                                                {if s.current { "Sign out" } else { "Revoke" }}
                                            </Button>
                                        </li>
                                    }
                                })
                                .collect_view()}
                        </ul>
                    }
                        .into_any()
                }
            }}
            <div class="pl-settings__actions">
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    disabled=Signal::derive(move || others.get() == 0)
                    on:click=sign_out_others
                >
                    "Sign out other sessions"
                </Button>
                <Button variant=ButtonVariant::Outline palette=Palette::Red size=ButtonSize::Sm on:click=sign_out_everywhere>
                    "Sign out everywhere"
                </Button>
            </div>
        </Section>
    }
}

#[component]
fn DeleteSection() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let blockers = RwSignal::new(None::<Vec<Blocker>>);
    let password = RwSignal::new(String::new());
    let confirmation = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        spawn_local(async move {
            if let Ok(d) = gql::<BlockersData>(q::MY_ACCOUNT_DELETION_BLOCKERS, json!({})).await {
                blockers.set(Some(d.my_account_deletion_blockers));
            }
        });
    });
    let email = move || {
        g.me.with(|m| m.as_ref().map(|m| m.email.clone()))
            .unwrap_or_default()
    };
    let can_submit = Signal::derive(move || {
        !password.with(String::is_empty)
            && confirmation.with(|c| c.trim().eq_ignore_ascii_case(email().trim()))
            && blockers.with(|b| b.as_ref().is_some_and(Vec::is_empty))
    });
    let delete = move || {
        if !can_submit.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        let vars = json!({ "input": { "password": password.get_untracked(), "confirmation": confirmation.get_untracked() } });
        spawn_local(async move {
            match gql::<Value>(q::DELETE_MY_ACCOUNT, vars).await {
                Ok(_) => {
                    // The sessions are gone; clear the cookies too.
                    let _ = post_json("/api/auth/logout", &json!({})).await;
                    hard_navigate("/login");
                }
                Err(e) => {
                    error.set(Some(handle_error(e).to_string()));
                    busy.set(false);
                }
            }
        });
    };
    view! {
        <Section
            title="Delete account"
            danger=true
            description="Removes your name, email, photo, password, sessions, preferences, favorites and memberships. Tasks and comments you wrote stay, shown as \"Deleted user\". This can't be undone."
        >
            {move || match blockers.get() {
                None => view! { <Spinner /> }.into_any(),
                Some(b) if !b.is_empty() => {
                    view! {
                        <div class="pl-settings__notice" data-testid="DeleteBlocked">
                            <p>"You can't delete your account yet. You are the only owner of:"</p>
                            <ul>
                                {b
                                    .into_iter()
                                    .map(|w| {
                                        view! {
                                            <li>
                                                <strong>{w.name}</strong>
                                                {format!(
                                                    " ({} other member{})",
                                                    w.other_members,
                                                    if w.other_members == 1 { "" } else { "s" },
                                                )}
                                            </li>
                                        }
                                    })
                                    .collect_view()}
                            </ul>
                            <p>
                                "Its members would lose their admin. Make another member an owner (Settings → Workspace) or remove the other members first."
                            </p>
                        </div>
                    }
                        .into_any()
                }
                Some(_) => {
                    view! {
                        <form
                            class="pl-settings__form"
                            on:submit=move |ev| {
                                ev.prevent_default();
                                delete();
                            }
                        >
                            <Field label="Password" label_for="del-password">
                                <Input id="del-password" r#type="password" autocomplete="current-password" value=password />
                            </Field>
                            <Field
                                label=format!("Type your email ({}) to confirm", email())
                                label_for="del-confirm"
                                error=Signal::derive(move || error.get())
                            >
                                <Input id="del-confirm" value=confirmation autocomplete="off" />
                            </Field>
                            <div class="pl-settings__actions">
                                <Button r#type="submit" palette=Palette::Red size=ButtonSize::Sm loading=busy disabled=Signal::derive(move || !can_submit.get())>
                                    "Delete my account"
                                </Button>
                            </div>
                        </form>
                    }
                        .into_any()
                }
            }}
        </Section>
    }
}
