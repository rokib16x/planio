//! Account & security tab additions: two-factor authentication, sign-in
//! methods (SSO identities), the sign-in email, "download my data" and the
//! viewer's security activity.

use leptos::{prelude::*, task::spawn_local};
use leptos_router::hooks::use_query_map;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    AuditPage, DataExport, action_label, event_where, graphql as q, login::RecoveryCodesList,
    size_label, when,
};
use crate::{
    api::{gql, handle_error},
    components::ui::{
        Badge, Button, ButtonSize, ButtonVariant, Field, Input, Palette, Spinner, use_toasts,
    },
    features::settings::widgets::Section,
};

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TwoFactorStatus {
    enabled: bool,
    enabled_at: Option<String>,
    recovery_codes_remaining: i64,
    trusted_devices: i64,
    required_by: Vec<String>,
    required_grace_until: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Enrollment {
    secret: String,
    qr_svg: String,
}

/// The security sections of Settings → Account & security.
#[component]
pub fn SecuritySettings() -> impl IntoView {
    view! {
        <TwoFactorSection />
        <SignInMethodsSection />
        <MyDataSection />
        <ActivitySection />
    }
}

fn codes_of(v: &Value, field: &str) -> Vec<String> {
    serde_json::from_value(v[field]["codes"].clone()).unwrap_or_default()
}

#[component]
fn TwoFactorSection() -> impl IntoView {
    let toasts = use_toasts();
    let status = RwSignal::new(None::<TwoFactorStatus>);
    let reload = RwSignal::new(0u32);
    let enrollment = RwSignal::new(None::<Enrollment>);
    let codes = RwSignal::new(None::<Vec<String>>);
    let code = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    // "disable" | "regenerate" while asking for confirmation.
    let confirming = RwSignal::new(None::<&'static str>);

    Effect::new(move |_| {
        reload.track();
        spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                my_two_factor: TwoFactorStatus,
            }
            match gql::<D>(q::MY_TWO_FACTOR, json!({})).await {
                Ok(d) => status.set(Some(d.my_two_factor)),
                Err(e) => error.set(Some(handle_error(e).to_string())),
            }
        });
    });

    let begin = move |_| {
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                begin_two_factor_enrollment: Enrollment,
            }
            match gql::<D>(q::BEGIN_ENROLLMENT, json!({})).await {
                Ok(d) => enrollment.set(Some(d.begin_two_factor_enrollment)),
                Err(e) => error.set(Some(handle_error(e).to_string())),
            }
            busy.set(false);
        });
    };
    let confirm = move || {
        busy.set(true);
        error.set(None);
        let c = code.get_untracked();
        spawn_local(async move {
            match gql::<Value>(q::CONFIRM_ENROLLMENT, json!({ "code": c.trim() })).await {
                Ok(v) => {
                    codes.set(Some(codes_of(&v, "confirmTwoFactorEnrollment")));
                    enrollment.set(None);
                    code.set(String::new());
                    toasts.success("Two-factor authentication is on", "");
                    reload.update(|r| *r += 1);
                }
                Err(e) => error.set(Some(handle_error(e).to_string())),
            }
            busy.set(false);
        });
    };
    let run_confirmed = move || {
        let Some(what) = confirming.get_untracked() else {
            return;
        };
        busy.set(true);
        error.set(None);
        let (c, p) = (code.get_untracked(), password.get_untracked());
        spawn_local(async move {
            let res = if what == "disable" {
                gql::<Value>(
                    q::DISABLE_TWO_FACTOR,
                    json!({ "input": { "password": p, "code": c.trim() } }),
                )
                .await
            } else {
                gql::<Value>(q::REGENERATE_CODES, json!({ "code": c.trim() })).await
            };
            match res {
                Ok(v) => {
                    if what == "regenerate" {
                        codes.set(Some(codes_of(&v, "regenerateRecoveryCodes")));
                    } else {
                        toasts.success("Two-factor authentication is off", "");
                    }
                    confirming.set(None);
                    code.set(String::new());
                    password.set(String::new());
                    reload.update(|r| *r += 1);
                }
                Err(e) => error.set(Some(handle_error(e).to_string())),
            }
            busy.set(false);
        });
    };
    let forget = move |_| {
        spawn_local(async move {
            match gql::<Value>(q::FORGET_DEVICES, json!({})).await {
                Ok(_) => {
                    toasts.success("", "Remembered devices will ask for a code again.");
                    reload.update(|r| *r += 1);
                }
                Err(e) => {
                    toasts.error("Couldn't forget devices", handle_error(e).to_string());
                }
            }
        });
    };

    view! {
        <Section
            title="Two-factor authentication"
            description="Ask for a code from an authenticator app, in addition to your password, when you sign in."
        >
            <div class="pl-sec-2fa" data-testid="TwoFactorCard">
                {move || error.get().map(|e| view! { <p class="pl-settings__error">{e}</p> })}
                {move || codes.get().map(|list| view! {
                    <div class="pl-sec-callout">
                        <p class="pl-settings__label">"Save your recovery codes"</p>
                        <p class="pl-settings__hint">"Each code signs you in once if you lose your phone. They won't be shown again."</p>
                        <RecoveryCodesList codes=list />
                        <Button size=ButtonSize::Xs variant=ButtonVariant::Ghost on:click=move |_| codes.set(None)>"Done"</Button>
                    </div>
                })}
                {move || match status.get() {
                    None => view! { <Spinner /> }.into_any(),
                    Some(s) if !s.enabled => view! {
                        <div class="pl-sec-2fa__state">
                            <Badge>"Off"</Badge>
                            {(!s.required_by.is_empty()).then(|| view! {
                                <span class="pl-settings__hint pl-sec-warn">
                                    {format!("Required by {}", s.required_by.join(", "))}
                                    {s.required_grace_until.as_deref().map(|g| format!(" — set it up before {}", when(g)))}
                                </span>
                            })}
                        </div>
                        {move || match enrollment.get() {
                            None => view! {
                                <div class="pl-settings__actions">
                                    <Button palette=Palette::Teal size=ButtonSize::Sm loading=busy on:click=begin>"Set up authenticator app"</Button>
                                </div>
                            }.into_any(),
                            Some(en) => view! {
                                <div class="pl-sec-enroll">
                                    <div class="pl-sec-qr" inner_html=en.qr_svg.clone() data-testid="TotpQr"></div>
                                    <div class="pl-sec-enroll__steps">
                                        <p class="pl-settings__hint">"1. Scan the QR code with your authenticator app, or enter this key:"</p>
                                        <code class="pl-sec-secret" data-testid="TotpSecret">{en.secret.clone()}</code>
                                        <p class="pl-settings__hint">"2. Enter the 6-digit code it shows."</p>
                                        <form class="pl-sec-inline" on:submit=move |ev| { ev.prevent_default(); confirm(); }>
                                            <Input id="twofa-enroll-code" autocomplete="one-time-code" placeholder="123456" value=code />
                                            <Button r#type="submit" palette=Palette::Teal size=ButtonSize::Sm loading=busy>"Turn on"</Button>
                                            <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm on:click=move |_| enrollment.set(None)>"Cancel"</Button>
                                        </form>
                                    </div>
                                </div>
                            }.into_any(),
                        }}
                    }.into_any(),
                    Some(s) => view! {
                        <div class="pl-sec-2fa__state">
                            <Badge palette=Palette::Teal>"On"</Badge>
                            <span class="pl-settings__hint">
                                {s.enabled_at.as_deref().map(|t| format!("Since {} · ", when(t)))}
                                {format!("{} recovery code{} left", s.recovery_codes_remaining, if s.recovery_codes_remaining == 1 { "" } else { "s" })}
                                {(s.trusted_devices > 0).then(|| format!(" · {} remembered device{}", s.trusted_devices, if s.trusted_devices == 1 { "" } else { "s" }))}
                            </span>
                        </div>
                        {move || match confirming.get() {
                            None => view! {
                                <div class="pl-settings__actions">
                                    <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=move |_| confirming.set(Some("regenerate"))>"New recovery codes"</Button>
                                    <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=forget>"Forget remembered devices"</Button>
                                    <Button variant=ButtonVariant::Outline palette=Palette::Red size=ButtonSize::Sm on:click=move |_| confirming.set(Some("disable"))>"Turn off"</Button>
                                </div>
                            }.into_any(),
                            Some(what) => view! {
                                <form class="pl-settings__form" on:submit=move |ev| { ev.prevent_default(); run_confirmed(); }>
                                    {(what == "disable").then(|| view! {
                                        <Field label="Password" label_for="twofa-off-password">
                                            <Input id="twofa-off-password" r#type="password" autocomplete="current-password" value=password />
                                        </Field>
                                    })}
                                    <Field label="Code from your app (or a recovery code)" label_for="twofa-confirm-code">
                                        <Input id="twofa-confirm-code" autocomplete="one-time-code" value=code />
                                    </Field>
                                    <div class="pl-settings__actions">
                                        <Button r#type="submit" palette=if what == "disable" { Palette::Red } else { Palette::Teal } size=ButtonSize::Sm loading=busy>
                                            {if what == "disable" { "Turn off two-factor" } else { "Generate new codes" }}
                                        </Button>
                                        <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm on:click=move |_| confirming.set(None)>"Cancel"</Button>
                                    </div>
                                </form>
                            }.into_any(),
                        }}
                    }.into_any(),
                }}
            </div>
        </Section>
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Identity {
    id: String,
    provider: String,
    email: String,
    last_login_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Provider {
    id: String,
    display_name: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Me {
    email: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct IdentitiesData {
    my_sso_identities: Vec<Identity>,
    sso_providers: Vec<Provider>,
    my_account_has_password: bool,
    me: Option<Me>,
}

#[component]
fn SignInMethodsSection() -> impl IntoView {
    let toasts = use_toasts();
    let query = use_query_map();
    let data = RwSignal::new(None::<IdentitiesData>);
    let reload = RwSignal::new(0u32);
    let new_email = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let code = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        reload.track();
        spawn_local(async move {
            match gql::<IdentitiesData>(q::MY_IDENTITIES, json!({})).await {
                Ok(d) => data.set(Some(d)),
                Err(e) => error.set(Some(handle_error(e).to_string())),
            }
        });
    });
    Effect::new(move |_| {
        if let Some(p) = query.with(|q| q.get("linked")) {
            toasts.success(
                "Sign-in provider linked",
                format!("You can now sign in with {p}."),
            );
        }
    });
    let unlink = move |id: String| {
        spawn_local(async move {
            match gql::<Value>(q::UNLINK_IDENTITY, json!({ "id": id })).await {
                Ok(_) => reload.update(|r| *r += 1),
                Err(e) => {
                    toasts.error("Couldn't unlink", handle_error(e).to_string());
                }
            }
        });
    };
    let change_email = move || {
        busy.set(true);
        error.set(None);
        let vars = json!({ "input": {
            "newEmail": new_email.get_untracked().trim(),
            "password": password.get_untracked(),
            "code": Some(code.get_untracked()).filter(|c| !c.trim().is_empty()),
        } });
        spawn_local(async move {
            match gql::<Value>(q::CHANGE_EMAIL, vars).await {
                Ok(_) => {
                    toasts.success("Email changed", "Use it the next time you sign in.");
                    new_email.set(String::new());
                    password.set(String::new());
                    code.set(String::new());
                    reload.update(|r| *r += 1);
                }
                Err(e) => error.set(Some(handle_error(e).to_string())),
            }
            busy.set(false);
        });
    };
    view! {
        <Section title="Sign-in methods" description="Your email and password, and linked single sign-on accounts.">
            {move || match data.get() {
                None => view! { <Spinner /> }.into_any(),
                Some(d) => {
                    let linked: Vec<String> = d.my_sso_identities.iter().map(|i| i.provider.clone()).collect();
                    let can_link: Vec<Provider> = d.sso_providers.iter().filter(|p| !linked.contains(&p.id)).cloned().collect();
                    let has_password = d.my_account_has_password;
                    view! {
                        <ul class="pl-sessions" data-testid="SignInMethods">
                            <li class="pl-sessions__item">
                                <div class="pl-sessions__text">
                                    <div class="pl-settings__label">"Email and password"</div>
                                    <div class="pl-settings__hint">
                                        {d.me.as_ref().map(|m| m.email.clone()).unwrap_or_default()}
                                        {(!has_password).then_some(" · no password set (single sign-on only)")}
                                    </div>
                                </div>
                            </li>
                            {d.my_sso_identities.into_iter().map(|i| {
                                let id = i.id.clone();
                                view! {
                                    <li class="pl-sessions__item">
                                        <div class="pl-sessions__text">
                                            <div class="pl-settings__label">{provider_name(&i.provider)}</div>
                                            <div class="pl-settings__hint">
                                                {i.email.clone()}
                                                {i.last_login_at.as_deref().map(|t| format!(" · last used {}", when(t)))}
                                            </div>
                                        </div>
                                        <Button variant=ButtonVariant::Outline size=ButtonSize::Xs on:click=move |_| unlink(id.clone())>"Unlink"</Button>
                                    </li>
                                }
                            }).collect_view()}
                        </ul>
                        {(!can_link.is_empty()).then(|| view! {
                            <div class="pl-settings__actions">
                                {can_link.into_iter().map(|p| view! {
                                    // A POST (not a link): a cross-site page can't start linking.
                                    <form method="post" action=format!("/auth/sso/{}/start", p.id)>
                                        <input type="hidden" name="link" value="1" />
                                        <button type="submit" class="pl-sec-sso__button pl-sec-sso__button--inline">
                                            {format!("Link {}", p.display_name)}
                                        </button>
                                    </form>
                                }).collect_view()}
                            </div>
                        })}
                        {has_password.then(|| view! {
                            <form class="pl-settings__form pl-sec-email" on:submit=move |ev| { ev.prevent_default(); change_email(); }>
                                <p class="pl-settings__label">"Change sign-in email"</p>
                                {move || error.get().map(|e| view! { <p class="pl-settings__error">{e}</p> })}
                                <Field label="New email" label_for="sec-new-email">
                                    <Input id="sec-new-email" r#type="email" autocomplete="email" value=new_email />
                                </Field>
                                <Field label="Current password" label_for="sec-email-password">
                                    <Input id="sec-email-password" r#type="password" autocomplete="current-password" value=password />
                                </Field>
                                <Field label="Two-factor code (if it's on)" label_for="sec-email-code">
                                    <Input id="sec-email-code" autocomplete="one-time-code" value=code />
                                </Field>
                                <div class="pl-settings__actions">
                                    <Button r#type="submit" palette=Palette::Teal size=ButtonSize::Sm loading=busy
                                        disabled=Signal::derive(move || new_email.with(|e| e.trim().is_empty()) || password.with(String::is_empty))>
                                        "Change email"
                                    </Button>
                                </div>
                            </form>
                        })}
                    }.into_any()
                }
            }}
        </Section>
    }
}

fn provider_name(id: &str) -> String {
    match id {
        "google" => "Google".into(),
        "microsoft" => "Microsoft".into(),
        "oidc" => "Company SSO".into(),
        other => other.to_owned(),
    }
}

/// Exports list with progress and download links (shared with the admin tab).
#[component]
pub fn ExportsList(exports: RwSignal<Option<Vec<DataExport>>>) -> impl IntoView {
    view! {
        {move || match exports.get() {
            None => view! { <Spinner /> }.into_any(),
            Some(list) if list.is_empty() => view! { <p class="pl-settings__hint">"No exports yet."</p> }.into_any(),
            Some(list) => view! {
                <ul class="pl-sessions" data-testid="ExportsList">
                    {list.into_iter().map(|e| {
                        let state = match e.status.as_str() {
                            "queued" => "Waiting to start".to_owned(),
                            "running" => format!("Preparing… {}%", e.progress),
                            "done" => format!("Ready · {}", e.size_bytes.map(size_label).unwrap_or_default()),
                            "failed" => format!("Failed{}", e.error.as_deref().map(|x| format!(": {x}")).unwrap_or_default()),
                            _ => "Expired".to_owned(),
                        };
                        view! {
                            <li class="pl-sessions__item">
                                <div class="pl-sessions__text">
                                    <div class="pl-settings__label">{format!("Requested {}", when(&e.created_at))}</div>
                                    <div class="pl-settings__hint">
                                        {state}
                                        {e.expires_at.as_deref().filter(|_| e.download_path.is_some()).map(|x| format!(" · available until {}", when(x)))}
                                    </div>
                                    {(e.status == "running").then(|| view! {
                                        <div class="pl-sec-progress"><span style=format!("width:{}%", e.progress)></span></div>
                                    })}
                                </div>
                                {e.download_path.clone().map(|href| view! {
                                    <a class="pl-sec-download" href=href download="">"Download ZIP"</a>
                                })}
                            </li>
                        }
                    }).collect_view()}
                </ul>
            }.into_any(),
        }}
    }
}

/// Poll an export list while one is queued or running.
pub fn poll_exports(exports: RwSignal<Option<Vec<DataExport>>>, reload: RwSignal<u32>) {
    Effect::new(move |_| {
        let busy = exports.with(|l| {
            l.as_ref().is_some_and(|l| {
                l.iter()
                    .any(|e| e.status == "queued" || e.status == "running")
            })
        });
        if busy {
            spawn_local(async move {
                #[cfg(feature = "hydrate")]
                gloo_timers::future::TimeoutFuture::new(1500).await;
                reload.update(|r| *r += 1);
            });
        }
    });
}

#[component]
fn MyDataSection() -> impl IntoView {
    let toasts = use_toasts();
    let exports = RwSignal::new(None::<Vec<DataExport>>);
    let reload = RwSignal::new(0u32);
    Effect::new(move |_| {
        reload.track();
        spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                my_data_exports: Vec<DataExport>,
            }
            if let Ok(d) = gql::<D>(q::MY_EXPORTS, json!({})).await {
                exports.set(Some(d.my_data_exports));
            }
        });
    });
    poll_exports(exports, reload);
    let request = move |_| {
        spawn_local(async move {
            match gql::<Value>(q::REQUEST_PERSONAL_EXPORT, json!({})).await {
                Ok(_) => reload.update(|r| *r += 1),
                Err(e) => {
                    toasts.error("Couldn't start the export", handle_error(e).to_string());
                }
            }
        });
    };
    view! {
        <Section
            title="Download your data"
            description="A ZIP of your profile, settings, sessions, the tasks you created or are assigned, your comments and messages, and your security activity. The link works for 7 days."
        >
            <ExportsList exports=exports />
            <div class="pl-settings__actions">
                <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=request>"Request my data"</Button>
            </div>
        </Section>
    }
}

#[component]
fn ActivitySection() -> impl IntoView {
    let events = RwSignal::new(Vec::new());
    let cursor = RwSignal::new(None::<String>);
    let loaded = RwSignal::new(false);
    let load = move |before: Option<String>| {
        spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                my_security_activity: AuditPage,
            }
            if let Ok(d) = gql::<D>(q::MY_ACTIVITY, json!({ "before": before })).await {
                let more = before.is_some();
                events.update(|v: &mut Vec<_>| {
                    if !more {
                        v.clear();
                    }
                    v.extend(d.my_security_activity.events);
                });
                cursor.set(d.my_security_activity.next_cursor);
            }
            loaded.set(true);
        });
    };
    Effect::new(move |_| load(None));
    view! {
        <Section title="Security activity" description="Sign-ins and changes to your account's security, newest first.">
            <Show when=move || loaded.get() fallback=|| view! { <Spinner /> }>
                <ul class="pl-sec-activity" data-testid="SecurityActivity">
                    {move || events.get().into_iter().map(|e| {
                        let alert = e.action.ends_with("_failed") || e.action == "auth.login_failed";
                        view! {
                            <li class="pl-sec-activity__item" data-alert=alert.then_some("")>
                                <span class="pl-sec-activity__what">{action_label(&e.action)}</span>
                                <span class="pl-settings__hint">{format!("{} · {}", when(&e.created_at), event_where(&e))}</span>
                            </li>
                        }
                    }).collect_view()}
                </ul>
                <Show when=move || cursor.with(Option::is_some)>
                    <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| load(cursor.get_untracked())>"Show older"</Button>
                </Show>
            </Show>
        </Section>
    }
}
