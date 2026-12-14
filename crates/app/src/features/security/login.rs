//! `/login/2fa` (the second log-in step) and the SSO buttons of the auth
//! pages.
//!
//! The code form is a real `<form method="post">` to `/api/auth/login/2fa`,
//! so it works before hydration and without JavaScript; hydrated, it posts
//! JSON. With `?setup=1` (a workspace requires 2FA and it is off) the page
//! fetches the authenticator secret and QR code, shows the recovery codes
//! after the first code, and offers "Skip for now" during the grace period.

use leptos::{prelude::*, task::spawn_local};
use leptos_meta::Title;
use leptos_router::hooks::use_query_map;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{graphql as q, text_data_url};
use crate::{
    api::{gql, post_json},
    auth::{hard_navigate, safe_next, urlencode},
    components::ui::{
        Button, ButtonSize, ButtonVariant, Field, Icon, IconName, IconSize, Input, Logo, Palette,
        Spinner,
    },
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SsoProvider {
    pub id: String,
    pub display_name: String,
    pub start_path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProvidersData {
    sso_providers: Vec<SsoProvider>,
}

/// "Continue with Google / Microsoft / <company SSO>" links (hidden when no
/// provider is configured). Plain links: they work without JavaScript.
#[component]
pub fn SsoButtons(#[prop(into)] next: Signal<String>) -> impl IntoView {
    let providers = Resource::new(
        || (),
        |_| async move {
            gql::<ProvidersData>(q::SSO_PROVIDERS, json!({}))
                .await
                .map(|d| d.sso_providers)
                .unwrap_or_default()
        },
    );
    view! {
        <Suspense fallback=|| ()>
            {move || Suspend::new(async move {
                let list = providers.await;
                (!list.is_empty()).then(|| {
                    view! {
                        <div class="pl-sec-sso" data-testid="SsoButtons">
                            {list
                                .into_iter()
                                .map(|p| {
                                    let href = move || {
                                        format!("{}?next={}", p.start_path, urlencode(&next.get()))
                                    };
                                    let label = format!("Continue with {}", p.display_name);
                                    view! {
                                        <a class="pl-sec-sso__button" href=href data-provider=p.id.clone()>
                                            <span class="pl-sec-sso__mark" aria-hidden="true">{provider_mark(&p.id)}</span>
                                            {label}
                                        </a>
                                    }
                                })
                                .collect_view()}
                            <div class="pl-sec-sso__divider"><span>"or"</span></div>
                        </div>
                    }
                })
            })}
        </Suspense>
    }
}

fn provider_mark(id: &str) -> &'static str {
    match id {
        "google" => "G",
        "microsoft" => "M",
        _ => "\u{1F511}",
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetupInfo {
    purpose: String,
    #[serde(default)]
    secret: String,
    #[serde(default)]
    qr_svg: String,
    #[serde(default)]
    can_skip: bool,
    #[serde(default)]
    workspaces: Vec<String>,
}

/// Recovery codes, with copy-friendly text and a download link.
#[component]
pub fn RecoveryCodesList(codes: Vec<String>) -> impl IntoView {
    let text = format!(
        "Planio recovery codes\nEach code works once. Keep them somewhere safe.\n\n{}\n",
        codes.join("\n")
    );
    view! {
        <div class="pl-sec-codes" data-testid="RecoveryCodes">
            <ol class="pl-sec-codes__list">
                {codes.into_iter().map(|c| view! { <li><code>{c}</code></li> }).collect_view()}
            </ol>
            <a class="pl-sec-download" download="planio-recovery-codes.txt" href=text_data_url("text/plain", &text)>
                "Download codes"
            </a>
        </div>
    }
}

#[component]
pub fn TwoFactorLoginPage() -> impl IntoView {
    let query = use_query_map();
    let next = Memo::new(move |_| safe_next(query.with(|q| q.get("next"))));
    let setup = query.with_untracked(|q| q.get("setup").is_some_and(|v| v == "1"));
    let error = RwSignal::new(query.with_untracked(|q| q.get("error")));
    let code = RwSignal::new(String::new());
    let remember = RwSignal::new(false);
    let pending = RwSignal::new(false);
    let info = RwSignal::new(None::<SetupInfo>);
    let codes = RwSignal::new(None::<Vec<String>>);

    if setup {
        Effect::new(move |_| {
            spawn_local(async move {
                #[cfg(feature = "hydrate")]
                {
                    let res = gloo_net::http::Request::get("/api/auth/login/2fa/setup")
                        .send()
                        .await;
                    match res {
                        Ok(r) if r.ok() => {
                            if let Ok(i) = r.json::<SetupInfo>().await {
                                info.set(Some(i));
                            }
                        }
                        _ => hard_navigate(
                            "/login?error=your%20sign-in%20expired%3B%20log%20in%20again",
                        ),
                    }
                }
            });
        });
    }

    let on_submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        if pending.get_untracked() {
            return;
        }
        if code.get_untracked().trim().is_empty() {
            error.set(Some("Enter the code from your authenticator app.".into()));
            return;
        }
        pending.set(true);
        error.set(None);
        spawn_local(async move {
            let body = json!({ "code": code.get_untracked().trim(), "remember": remember.get_untracked() });
            match post_json("/api/auth/login/2fa", &body).await {
                Ok(v) => match v
                    .get("recoveryCodes")
                    .and_then(|c| serde_json::from_value::<Vec<String>>(c.clone()).ok())
                {
                    Some(list) if !list.is_empty() => {
                        codes.set(Some(list));
                        pending.set(false);
                    }
                    _ => hard_navigate(&next.get_untracked()),
                },
                Err(e) => {
                    error.set(Some(e.to_string()));
                    code.set(String::new());
                    pending.set(false);
                }
            }
        });
    };
    let skip = move |_| {
        spawn_local(async move {
            match post_json("/api/auth/login/2fa/skip", &json!({})).await {
                Ok(_) => hard_navigate(&next.get_untracked()),
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };

    let title = if setup {
        "Set up two-factor authentication"
    } else {
        "Two-factor authentication"
    };
    view! {
        <Title text=format!("{title} | Planio") />
        <div class="pl-auth">
            <div class="pl-auth__brand"><Logo /></div>
            <div class="pl-auth__card pl-sec-login" data-testid="TwoFactorLogin">
                {move || match codes.get() {
                    Some(list) => view! {
                        <h1 class="pl-auth__title">"Save your recovery codes"</h1>
                        <p class="pl-auth__subtitle">"If you lose your phone, each of these codes signs you in once. They won't be shown again."</p>
                        <RecoveryCodesList codes=list />
                        <Button palette=Palette::Teal size=ButtonSize::Md full_width=true on:click=move |_| hard_navigate(&next.get_untracked())>
                            "Continue"
                        </Button>
                    }.into_any(),
                    None => view! {
                        <h1 class="pl-auth__title">{title}</h1>
                        {if setup {
                            view! {
                                <p class="pl-auth__subtitle">
                                    {move || info.with(|i| match i {
                                        Some(i) if !i.workspaces.is_empty() => format!("{} requires two-factor authentication. ", i.workspaces.join(", ")),
                                        _ => String::new(),
                                    })}
                                    "Scan the QR code with an authenticator app (1Password, Google Authenticator, Authy…), then enter the 6-digit code."
                                </p>
                                {move || match info.get() {
                                    None => view! { <div class="pl-sec-qr"><Spinner /></div> }.into_any(),
                                    Some(i) if i.purpose != "two_factor_setup" => view! { <span></span> }.into_any(),
                                    Some(i) => view! {
                                        <div class="pl-sec-qr" inner_html=i.qr_svg.clone() data-testid="TotpQr"></div>
                                        <p class="pl-settings__hint pl-sec-secret">"Or enter this key: " <code data-testid="TotpSecret">{i.secret.clone()}</code></p>
                                    }.into_any(),
                                }}
                            }.into_any()
                        } else {
                            view! {
                                <p class="pl-auth__subtitle">"Enter the 6-digit code from your authenticator app, or one of your recovery codes."</p>
                            }.into_any()
                        }}
                        <form
                            class="pl-auth__form"
                            method="post"
                            action=move || format!("/api/auth/login/2fa?next={}", urlencode(&next.get()))
                            on:submit=on_submit
                            novalidate
                        >
                            <Show when=move || error.get().is_some()>
                                <div class="pl-auth__error" role="alert">
                                    <Icon icon=IconName::InfoCircle size=IconSize::Sm />
                                    <span>{move || error.get().unwrap_or_default()}</span>
                                </div>
                            </Show>
                            <Field label="Authentication code" label_for="twofa-code">
                                <Input
                                    id="twofa-code"
                                    name="code"
                                    autocomplete="one-time-code"
                                    placeholder="123456"
                                    value=code
                                    focus_ring=true
                                    required=true
                                />
                            </Field>
                            {(!setup).then(|| view! {
                                <label class="pl-sec-remember">
                                    <input
                                        type="checkbox"
                                        name="remember"
                                        value="on"
                                        prop:checked=move || remember.get()
                                        on:change=move |ev| remember.set(event_target_checked(&ev))
                                    />
                                    "Remember this device for 30 days"
                                </label>
                            })}
                            <Button r#type="submit" palette=Palette::Teal size=ButtonSize::Md full_width=true loading=pending>
                                {if setup { "Turn on and continue" } else { "Verify" }}
                            </Button>
                        </form>
                        <Show when=move || info.with(|i| i.as_ref().is_some_and(|i| i.can_skip))>
                            <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm full_width=true on:click=skip>
                                "Skip for now"
                            </Button>
                        </Show>
                        <p class="pl-auth__footer"><a href="/login">"Back to log in"</a></p>
                    }.into_any(),
                }}
            </div>
            <p class="pl-auth__legal">"Planio · open-source project management"</p>
        </div>
    }
}
