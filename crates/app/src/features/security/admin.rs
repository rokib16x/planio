//! Admin Console tabs: **Security** (require 2FA with a grace period,
//! require SSO for email domains, workspace export, guests and their access
//! end dates) and **Audit log** (filters by actor, action and date, paging,
//! CSV export).

use leptos::{prelude::*, task::spawn_local};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    AuditEvent, AuditPage, DataExport, action_label, event_where, graphql as q,
    settings::{ExportsList, poll_exports},
    text_data_url, when,
};
use crate::{
    api::{gql, handle_error},
    components::ui::{Button, ButtonSize, ButtonVariant, Input, Palette, Spinner, use_toasts},
    state::global::GlobalState,
};

#[component]
fn Panel(
    #[prop(into)] title: String,
    #[prop(into, optional)] hint: String,
    children: Children,
) -> impl IntoView {
    view! {
        <section class="pl-collab-section">
            <h3 class="pl-collab-section__title">{title}</h3>
            {(!hint.is_empty()).then(|| view! { <p class="pl-collab-section__hint">{hint}</p> })}
            {children()}
        </section>
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Policy {
    require_two_factor: bool,
    two_factor_grace_days: i64,
    sso_domains: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Guest {
    teammate_id: String,
    name: String,
    email: String,
    expires_at: Option<String>,
    project_count: i64,
}

/// The Security tab.
#[component]
pub fn AdminSecurityPanel() -> impl IntoView {
    view! {
        <div class="pl-collab-admin" data-testid="AdminSecurity">
            <PolicyPanel />
            <WorkspaceExportPanel />
            <GuestsPanel />
        </div>
    }
}

#[component]
fn PolicyPanel() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let policy = RwSignal::new(None::<Policy>);
    let has_sso = RwSignal::new(false);
    let domains = RwSignal::new(String::new());
    let grace = RwSignal::new(String::new());
    Effect::new(move |_| {
        let Some(ws) = g.workspace_id() else { return };
        spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                workspace_security_policy: Policy,
                sso_providers: Vec<Value>,
            }
            if let Ok(d) = gql::<D>(q::POLICY, json!({ "ws": ws })).await {
                domains.set(d.workspace_security_policy.sso_domains.join(", "));
                grace.set(
                    d.workspace_security_policy
                        .two_factor_grace_days
                        .to_string(),
                );
                has_sso.set(!d.sso_providers.is_empty());
                policy.set(Some(d.workspace_security_policy));
            }
        });
    });
    let save = move |patch: Value| {
        let Some(ws) = g.workspace_id() else { return };
        let mut input = patch;
        input["workspaceId"] = json!(ws);
        spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                update_workspace_security_policy: Policy,
            }
            match gql::<D>(q::UPDATE_POLICY, json!({ "input": input })).await {
                Ok(d) => {
                    domains.set(d.update_workspace_security_policy.sso_domains.join(", "));
                    policy.set(Some(d.update_workspace_security_policy));
                    toasts.success("Security policy saved", "");
                }
                Err(e) => {
                    toasts.error("Couldn't save the policy", handle_error(e).to_string());
                }
            }
        });
    };
    view! {
        <Panel title="Sign-in policy" hint="Applies to every member of this workspace. Changes are recorded in the audit log.">
            {move || match policy.get() {
                None => view! { <Spinner /> }.into_any(),
                Some(p) => view! {
                    <div class="pl-sec-policy">
                        <label class="pl-sec-check">
                            <input
                                type="checkbox"
                                data-testid="RequireTwoFactor"
                                prop:checked=p.require_two_factor
                                on:change=move |ev| save(json!({ "requireTwoFactor": event_target_checked(&ev) }))
                            />
                            <span>
                                <strong>"Require two-factor authentication"</strong>
                                <span class="pl-settings__hint">" Members without it are asked to set it up at their next sign-in, and can skip it during the grace period."</span>
                            </span>
                        </label>
                        <div class="pl-sec-inline">
                            <span class="pl-settings__hint">"Grace period (days)"</span>
                            <Input id="sec-grace" value=grace style="width:5rem" />
                            <Button variant=ButtonVariant::Outline size=ButtonSize::Xs on:click=move |_| {
                                if let Ok(d) = grace.get_untracked().trim().parse::<i64>() {
                                    save(json!({ "twoFactorGraceDays": d }));
                                }
                            }>"Save"</Button>
                        </div>
                        <div class="pl-sec-inline">
                            <span class="pl-settings__hint">"Require single sign-on for email domains"</span>
                            <Input id="sec-domains" value=domains placeholder="example.com" disabled=Signal::derive(move || !has_sso.get()) />
                            <Button variant=ButtonVariant::Outline size=ButtonSize::Xs disabled=Signal::derive(move || !has_sso.get()) on:click=move |_| {
                                let list: Vec<String> = domains.get_untracked().split([',', ' ']).map(str::trim).filter(|d| !d.is_empty()).map(str::to_owned).collect();
                                save(json!({ "ssoDomains": list }));
                            }>"Save"</Button>
                        </div>
                        <p class="pl-settings__hint">
                            {move || if has_sso.get() {
                                "Members with these email domains can't sign in with a password (API tokens keep working). You can only add your own email's domain."
                            } else {
                                "No single sign-on provider is configured on this server (see docs/SECURITY.md)."
                            }}
                        </p>
                    </div>
                }.into_any(),
            }}
        </Panel>
    }
}

#[component]
fn WorkspaceExportPanel() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let exports = RwSignal::new(None::<Vec<DataExport>>);
    let reload = RwSignal::new(0u32);
    Effect::new(move |_| {
        reload.track();
        let Some(ws) = g.workspace_id() else { return };
        spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                workspace_exports: Vec<DataExport>,
            }
            if let Ok(d) = gql::<D>(q::WORKSPACE_EXPORTS, json!({ "ws": ws })).await {
                exports.set(Some(d.workspace_exports));
            }
        });
    });
    poll_exports(exports, reload);
    let request = move |_| {
        let Some(ws) = g.workspace_id() else { return };
        spawn_local(async move {
            match gql::<Value>(q::REQUEST_WORKSPACE_EXPORT, json!({ "ws": ws })).await {
                Ok(_) => reload.update(|r| *r += 1),
                Err(e) => {
                    toasts.error("Couldn't start the export", handle_error(e).to_string());
                }
            }
        });
    };
    view! {
        <Panel
            title="Export workspace data"
            hint="A ZIP with JSON files (projects, sections, tasks with subtasks, comments, likes, tags, members, portfolios, goals, messages…) and the attachments. Other people's private projects you're not a member of are left out. Available for 7 days; only you can download it."
        >
            <ExportsList exports=exports />
            <div class="pl-settings__actions">
                <Button palette=Palette::Teal size=ButtonSize::Sm on:click=request>"Export workspace"</Button>
            </div>
        </Panel>
    }
}

#[component]
fn GuestsPanel() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let guests = RwSignal::new(None::<Vec<Guest>>);
    let reload = RwSignal::new(0u32);
    Effect::new(move |_| {
        reload.track();
        let Some(ws) = g.workspace_id() else { return };
        spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                workspace_guests: Vec<Guest>,
            }
            if let Ok(d) = gql::<D>(q::GUESTS, json!({ "ws": ws })).await {
                guests.set(Some(d.workspace_guests));
            }
        });
    });
    let set = move |teammate: String, date: String| {
        let Some(ws) = g.workspace_id() else { return };
        // End of the chosen day (UTC); empty clears.
        let at = (!date.is_empty()).then(|| format!("{date}T23:59:59Z"));
        spawn_local(async move {
            match gql::<Value>(
                q::SET_GUEST_EXPIRY,
                json!({ "ws": ws, "t": teammate, "at": at }),
            )
            .await
            {
                Ok(_) => reload.update(|r| *r += 1),
                Err(e) => {
                    toasts.error("Couldn't change the end date", handle_error(e).to_string());
                }
            }
        });
    };
    view! {
        <Panel title="Guests" hint="Guests only see the projects they were added to. Give them an end date and they're removed automatically.">
            {move || match guests.get() {
                None => view! { <Spinner /> }.into_any(),
                Some(list) if list.is_empty() => view! { <p class="pl-settings__hint">"No guests in this workspace."</p> }.into_any(),
                Some(list) => view! {
                    <div class="pl-collab-table" data-testid="GuestsTable">
                        {list.into_iter().map(|gu| {
                            let id = gu.teammate_id.clone();
                            let id2 = id.clone();
                            let date = gu.expires_at.as_deref().map(|d| d.chars().take(10).collect::<String>()).unwrap_or_default();
                            view! {
                                <div class="pl-collab-table__row">
                                    <div class="pl-sessions__text">
                                        <div class="pl-settings__label">{gu.name.clone()}</div>
                                        <div class="pl-settings__hint">{format!("{} · {} project{}", gu.email, gu.project_count, if gu.project_count == 1 { "" } else { "s" })}</div>
                                    </div>
                                    <label class="pl-sec-inline">
                                        <span class="pl-settings__hint">"Access ends"</span>
                                        <input type="date" class="pl-input pl-input--sm" value=date on:change=move |ev| set(id.clone(), event_target_value(&ev)) />
                                    </label>
                                    {gu.expires_at.is_some().then(|| view! {
                                        <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| set(id2.clone(), String::new())>"No end date"</Button>
                                    })}
                                </div>
                            }
                        }).collect_view()}
                    </div>
                }.into_any(),
            }}
        </Panel>
    }
}

/// The Audit log tab.
#[component]
pub fn AuditLogPanel() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let events = RwSignal::new(Vec::<AuditEvent>::new());
    let cursor = RwSignal::new(None::<String>);
    let loading = RwSignal::new(true);
    let actor = RwSignal::new(String::new());
    let action = RwSignal::new(String::new());
    let from = RwSignal::new(String::new());
    let to = RwSignal::new(String::new());
    let csv = RwSignal::new(None::<String>);
    let filter = move || {
        let date = |d: String, end: bool| {
            (!d.is_empty()).then(|| format!("{d}T{}Z", if end { "23:59:59" } else { "00:00:00" }))
        };
        json!({
            "actorId": Some(actor.get_untracked()).filter(|a| !a.trim().is_empty()),
            "action": Some(action.get_untracked()).filter(|a| !a.is_empty()),
            "from": date(from.get_untracked(), false),
            "to": date(to.get_untracked(), true),
        })
    };
    let load = move |before: Option<String>| {
        let Some(ws) = g.workspace_id() else { return };
        loading.set(true);
        let f = filter();
        spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                audit_events: AuditPage,
            }
            match gql::<D>(
                q::AUDIT_EVENTS,
                json!({ "ws": ws, "f": f, "before": before }),
            )
            .await
            {
                Ok(d) => {
                    let more = before.is_some();
                    events.update(|v| {
                        if !more {
                            v.clear();
                        }
                        v.extend(d.audit_events.events);
                    });
                    cursor.set(d.audit_events.next_cursor);
                }
                Err(e) => {
                    toasts.error("Couldn't load the audit log", handle_error(e).to_string());
                }
            }
            loading.set(false);
        });
    };
    Effect::new(move |_| {
        g.workspace_id();
        load(None);
    });
    let export = move |_| {
        let Some(ws) = g.workspace_id() else { return };
        let f = filter();
        spawn_local(async move {
            match gql::<Value>(q::AUDIT_CSV, json!({ "ws": ws, "f": f })).await {
                Ok(v) => csv.set(v["auditEventsCsv"].as_str().map(str::to_owned)),
                Err(e) => {
                    toasts.error("Couldn't export", handle_error(e).to_string());
                }
            }
        });
    };
    let actions = [
        ("", "All actions"),
        ("auth.", "Sign-ins"),
        ("two_factor.", "Two-factor"),
        ("sso.", "Single sign-on"),
        ("member.", "Members and roles"),
        ("invite.", "Invites"),
        ("project.", "Projects"),
        ("workspace.", "Workspace"),
        ("api_token.", "API tokens"),
        ("export.", "Exports"),
        ("guest.", "Guests"),
    ];
    view! {
        <div class="pl-collab-admin" data-testid="AuditLog">
            <Panel title="Audit log" hint="Security-relevant activity in this workspace, newest first. Kept for a year by default.">
                <form class="pl-sec-filters" on:submit=move |ev| { ev.prevent_default(); csv.set(None); load(None); }>
                    <select class="pl-input pl-input--sm" aria-label="Action" on:change=move |ev| action.set(event_target_value(&ev))>
                        {actions.into_iter().map(|(v, l)| view! { <option value=v>{l}</option> }).collect_view()}
                    </select>
                    <Input id="audit-actor" placeholder="Actor id" value=actor />
                    <input type="date" class="pl-input pl-input--sm" aria-label="From" on:change=move |ev| from.set(event_target_value(&ev)) />
                    <input type="date" class="pl-input pl-input--sm" aria-label="To" on:change=move |ev| to.set(event_target_value(&ev)) />
                    <Button r#type="submit" variant=ButtonVariant::Outline size=ButtonSize::Sm>"Apply"</Button>
                    <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=export>"Export CSV"</Button>
                    {move || csv.get().map(|c| view! {
                        <a class="pl-sec-download" download="planio-audit-log.csv" href=text_data_url("text/csv", &c)>"Download CSV"</a>
                    })}
                </form>
                <div class="pl-sec-audit" role="table" aria-label="Audit events">
                    <div class="pl-sec-audit__row pl-sec-audit__row--head" role="row">
                        <span role="columnheader">"When"</span>
                        <span role="columnheader">"Who"</span>
                        <span role="columnheader">"What"</span>
                        <span role="columnheader">"Target"</span>
                        <span role="columnheader">"From"</span>
                    </div>
                    {move || events.get().into_iter().map(|e| {
                        let details = e.metadata.to_string();
                        view! {
                            <div class="pl-sec-audit__row" role="row" data-testid="AuditRow">
                                <span role="cell">{when(&e.created_at)}</span>
                                <span role="cell" title=e.actor_id.clone().unwrap_or_default()>{e.actor_email.clone().unwrap_or_else(|| "—".into())}</span>
                                <span role="cell" title=details><strong>{action_label(&e.action)}</strong><code class="pl-sec-audit__code">{e.action.clone()}</code></span>
                                <span role="cell">{format!("{} {}", e.target_type.clone().unwrap_or_default(), e.target_id.clone().unwrap_or_default())}</span>
                                <span role="cell">{event_where(&e)}</span>
                            </div>
                        }
                    }).collect_view()}
                </div>
                <Show when=move || loading.get()><Spinner /></Show>
                <Show when=move || !loading.get() && events.with(Vec::is_empty)>
                    <p class="pl-settings__hint">"No events match."</p>
                </Show>
                <Show when=move || cursor.with(Option::is_some)>
                    <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm on:click=move |_| load(cursor.get_untracked())>"Load older events"</Button>
                </Show>
            </Panel>
        </div>
    }
}
