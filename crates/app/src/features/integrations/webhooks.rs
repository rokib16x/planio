//! Settings → Webhooks (workspace Admins and Owners): create webhooks for
//! chosen events, see the signing secret once, enable / disable, send a test
//! event, rotate the secret, and the delivery log with redeliver. Payload and
//! signature docs are inline (and in `docs/WEBHOOKS.md`).

use leptos::{prelude::*, task::spawn_local};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{copy_text, fetch, graphql as q, when};
use crate::{
    components::ui::{
        Badge, Button, ButtonSize, ButtonVariant, Checkbox, Icon, IconName, IconSize, Palette,
        Spinner, Switch, use_toasts,
    },
    features::collab::common::use_my_role,
    state::global::GlobalState,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hook {
    id: String,
    url: String,
    description: String,
    events: Vec<String>,
    is_enabled: bool,
    consecutive_failures: i32,
    disabled_reason: String,
    secret_hint: String,
    created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct EventType {
    #[serde(rename = "type")]
    kind: String,
    description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HooksData {
    webhooks: Vec<Hook>,
    webhook_event_types: Vec<EventType>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WithSecret {
    secret: String,
    webhook: Hook,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Delivery {
    id: String,
    event_type: String,
    status: String,
    attempts: i32,
    next_attempt_at: String,
    response_code: Option<i32>,
    response_body: String,
    latency_ms: Option<i32>,
    error: String,
    payload: Value,
    created_at: String,
}

const EXAMPLE: &str = r#"POST /your/endpoint
Content-Type: application/json
X-Planio-Event: task.created
X-Planio-Delivery: 0ID01J…
X-Planio-Signature: t=1764400000,v1=5f2b…

{
  "id": "evt_3c4f…",
  "type": "task.created",
  "createdAt": "2026-11-22T10:15:00.000Z",
  "workspaceId": "0AD01J…",
  "data": { "task": { "id": "0BA01J…", "name": "Fix login", … }, "projectIds": ["0AT01J…"] }
}"#;

const VERIFY: &str = r#"// Node.js
const [t, v1] = header.split(",").map(p => p.split("=")[1]);
const expected = crypto.createHmac("sha256", secret).update(`${t}.${rawBody}`).digest("hex");
const ok = crypto.timingSafeEqual(Buffer.from(v1), Buffer.from(expected))
  && Math.abs(Date.now() / 1000 - Number(t)) < 300;"#;

/// The settings tab.
#[component]
pub fn WebhooksSettings() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let role = use_my_role();
    let toasts = use_toasts();
    let refresh = RwSignal::new(0u32);
    let data = Resource::new(
        move || (g.workspace_id(), refresh.get(), role.get()),
        |(ws, _, role)| async move {
            match ws {
                Some(w) if matches!(role.as_str(), "OWNER" | "ADMIN") => {
                    crate::api::gql::<HooksData>(q::WEBHOOKS, json!({ "w": w }))
                        .await
                        .map(Some)
                        .map_err(|e| crate::api::handle_error(e).to_string())
                }
                _ => Ok(None),
            }
        },
    );
    let secret = RwSignal::new(None::<(String, String)>);
    let creating = RwSignal::new(false);
    let url = RwSignal::new(String::new());
    let description = RwSignal::new(String::new());
    let events = RwSignal::new(vec!["task.created".to_owned(), "task.completed".to_owned()]);
    let create = move || {
        let Some(ws) = g.workspace_id() else { return };
        creating.set(true);
        let vars = json!({ "i": { "workspaceId": ws, "url": url.get_untracked().trim(), "description": description.get_untracked(), "events": events.get_untracked() } });
        spawn_local(async move {
            match fetch::<WithSecret>(q::CREATE_WEBHOOK, "createWebhook", vars).await {
                Ok(w) => {
                    secret.set(Some((w.webhook.url.clone(), w.secret)));
                    url.set(String::new());
                    description.set(String::new());
                    refresh.update(|n| *n += 1);
                }
                Err(e) => {
                    toasts.error("Couldn't add the webhook", e);
                }
            }
            creating.set(false);
        });
    };
    view! {
        <section class="pl-settings__section" data-testid="WebhooksSettings">
            <header class="pl-settings__section-header">
                <h2 class="pl-settings__section-title">"Webhooks"</h2>
                <p class="pl-settings__hint">
                    "Send workspace events to your own services as signed JSON POSTs. A webhook only hears about what the admin who saved it can see: tasks in private projects reach it only when that admin is a member."
                </p>
            </header>
            <div class="pl-settings__section-body">
                <Suspense fallback=|| view! { <Spinner /> }>
                    {move || Suspend::new(async move {
                        let d = match data.await {
                            Ok(Some(d)) => d,
                            Ok(None) => return view! { <p class="pl-settings__hint">"Only workspace admins and owners can manage webhooks."</p> }.into_any(),
                            Err(e) => return view! { <p class="pl-collab-warning">{e}</p> }.into_any(),
                        };
                        let types = StoredValue::new(d.webhook_event_types.clone());
                        view! {
                            {move || secret.get().map(|(u, s)| {
                                let s2 = s.clone();
                                view! {
                                    <div class="pl-webhooks__secret" role="status">
                                        <p class="pl-text--sm">{format!("Signing secret for {u}. Copy it now; it won't be shown again.")}</p>
                                        <div class="pl-collab-row">
                                            <code class="pl-webhooks__code">{s.clone()}</code>
                                            <Button size=ButtonSize::Xs variant=ButtonVariant::Outline on:click=move |_| copy_text(&s2, "The secret was copied to your clipboard.")>"Copy"</Button>
                                            <Button size=ButtonSize::Xs variant=ButtonVariant::Ghost on:click=move |_| secret.set(None)>"Done"</Button>
                                        </div>
                                    </div>
                                }
                            })}
                            <div class="pl-webhooks__list">
                                {if d.webhooks.is_empty() {
                                    view! { <p class="pl-settings__hint">"No webhooks yet."</p> }.into_any()
                                } else {
                                    d.webhooks.into_iter().map(|h| view! {
                                        <HookCard hook=h on_changed=Callback::new(move |_| refresh.update(|n| *n += 1)) on_secret=Callback::new(move |s| secret.set(Some(s))) />
                                    }).collect_view().into_any()
                                }}
                            </div>
                            <form class="pl-webhooks__new" on:submit=move |ev| { ev.prevent_default(); create(); }>
                                <h3 class="pl-collab-subtitle">"Add a webhook"</h3>
                                <label class="pl-collab-label" for="pl-hook-url">"Endpoint URL"</label>
                                <input id="pl-hook-url" class="pl-input pl-input--sm" type="url" required placeholder="https://example.com/planio-webhook"
                                    prop:value=move || url.get() on:input=move |ev| url.set(event_target_value(&ev)) />
                                <label class="pl-collab-label" for="pl-hook-desc">"Description"</label>
                                <input id="pl-hook-desc" class="pl-input pl-input--sm" placeholder="What receives these events"
                                    prop:value=move || description.get() on:input=move |ev| description.set(event_target_value(&ev)) />
                                <span class="pl-collab-label">"Events"</span>
                                <div class="pl-webhooks__events">
                                    {types.get_value().into_iter().map(|t| {
                                        let (k, k2) = (t.kind.clone(), t.kind.clone());
                                        view! {
                                            <Checkbox size="sm" checked=Signal::derive(move || events.with(|e| e.contains(&k)))
                                                on_change=Callback::new(move |v: bool| events.update(|e| { e.retain(|x| *x != k2); if v { e.push(k2.clone()); } }))>
                                                <span><code>{t.kind.clone()}</code>" "<span class="pl-collab-muted">{t.description.clone()}</span></span>
                                            </Checkbox>
                                        }
                                    }).collect_view()}
                                </div>
                                <div>
                                    <Button r#type="submit" size=ButtonSize::Sm palette=Palette::Teal loading=creating>"Add webhook"</Button>
                                </div>
                            </form>
                            <details class="pl-webhooks__docs">
                                <summary>"Payloads and signature verification"</summary>
                                <p class="pl-settings__hint">
                                    "Each delivery is a POST with a JSON body. Verify X-Planio-Signature: HMAC-SHA256 of \"<t>.<raw body>\" with your secret, hex-encoded, and reject old timestamps. Failed deliveries (non-2xx, timeouts) are retried with exponential backoff (30 s, 1 min, 2 min, … up to 8 attempts); 20 failures in a row disable the webhook."
                                </p>
                                <pre class="pl-webhooks__pre">{EXAMPLE}</pre>
                                <pre class="pl-webhooks__pre">{VERIFY}</pre>
                            </details>
                        }
                        .into_any()
                    })}
                </Suspense>
            </div>
        </section>
    }
}

#[component]
fn HookCard(
    hook: Hook,
    on_changed: Callback<()>,
    on_secret: Callback<(String, String)>,
) -> impl IntoView {
    let toasts = use_toasts();
    let id = StoredValue::new(hook.id.clone());
    let enabled = RwSignal::new(hook.is_enabled);
    let show_log = RwSignal::new(false);
    let log_refresh = RwSignal::new(0u32);
    let set_enabled = move |v: bool| {
        enabled.set(v);
        spawn_local(async move {
            if let Err(e) = fetch::<Value>(
                q::UPDATE_WEBHOOK,
                "updateWebhook",
                json!({ "i": { "id": id.get_value(), "isEnabled": v } }),
            )
            .await
            {
                enabled.set(!v);
                toasts.error("Couldn't update the webhook", e);
            } else {
                on_changed.run(());
            }
        });
    };
    let action = move |doc: &'static str, field: &'static str, done: &'static str| {
        spawn_local(async move {
            match fetch::<Value>(doc, field, json!({ "id": id.get_value() })).await {
                Ok(v) => {
                    if field == "rotateWebhookSecret" {
                        on_secret.run((
                            v["webhook"]["url"].as_str().unwrap_or_default().to_owned(),
                            v["secret"].as_str().unwrap_or_default().to_owned(),
                        ));
                    }
                    if !done.is_empty() {
                        toasts.success("", done);
                    }
                    if field == "sendTestWebhook" {
                        // Show the log; refresh it again once the worker sent it.
                        show_log.set(true);
                        log_refresh.update(|n| *n += 1);
                        #[cfg(feature = "hydrate")]
                        set_timeout(
                            move || log_refresh.update(|n| *n += 1),
                            std::time::Duration::from_millis(2500),
                        );
                    } else {
                        on_changed.run(());
                    }
                }
                Err(e) => {
                    toasts.error("The webhook action failed", e);
                }
            }
        });
    };
    let delete = move || {
        #[cfg(feature = "hydrate")]
        if !window()
            .confirm_with_message("Delete this webhook and its delivery log?")
            .unwrap_or(false)
        {
            return;
        }
        action(
            q::DELETE_WEBHOOK,
            "deleteWebhook",
            "The webhook was deleted.",
        );
    };
    view! {
        <div class="pl-webhooks__card" data-testid="WebhookCard">
            <div class="pl-collab-row">
                <code class="pl-webhooks__url pl-truncate">{hook.url.clone()}</code>
                <span class="pl-flex-1"></span>
                <span class="pl-form-editor__switch">
                    <Switch checked=enabled label="Enabled" on_change=Callback::new(set_enabled) />
                    <span aria-hidden="true">{move || if enabled.get() { "Enabled" } else { "Disabled" }}</span>
                </span>
            </div>
            {(!hook.description.is_empty()).then(|| view! { <p class="pl-settings__hint">{hook.description.clone()}</p> })}
            <div class="pl-collab-row">
                {hook.events.clone().into_iter().map(|e| view! { <Badge size="sm">{e}</Badge> }).collect_view()}
            </div>
            {(!hook.disabled_reason.is_empty()).then(|| view! { <p class="pl-collab-warning pl-text--sm">{hook.disabled_reason.clone()}</p> })}
            <div class="pl-collab-row pl-webhooks__meta">
                <span>{format!("Secret {}", hook.secret_hint)}</span>
                <span>{format!("Added {}", when(&hook.created_at))}</span>
                {(hook.consecutive_failures > 0).then(|| view! { <span class="pl-collab-overdue">{format!("{} failed attempts in a row", hook.consecutive_failures)}</span> })}
            </div>
            <div class="pl-collab-row">
                <Button size=ButtonSize::Xs variant=ButtonVariant::Outline on:click=move |_| action(q::SEND_TEST, "sendTestWebhook", "A test event was queued.")>"Send test event"</Button>
                <Button size=ButtonSize::Xs variant=ButtonVariant::Outline on:click=move |_| show_log.update(|v| *v = !*v)>
                    {move || if show_log.get() { "Hide deliveries" } else { "Deliveries" }}
                </Button>
                <Button size=ButtonSize::Xs variant=ButtonVariant::Ghost on:click=move |_| action(q::ROTATE_SECRET, "rotateWebhookSecret", "")>"Rotate secret"</Button>
                <span class="pl-flex-1"></span>
                <Button size=ButtonSize::Xs variant=ButtonVariant::Ghost palette=Palette::Red on:click=move |_| delete()>"Delete"</Button>
            </div>
            <Show when=move || show_log.get()>
                <DeliveryLog webhook_id=id.get_value() refresh=log_refresh />
            </Show>
        </div>
    }
}

#[component]
fn DeliveryLog(webhook_id: String, refresh: RwSignal<u32>) -> impl IntoView {
    let toasts = use_toasts();
    let id = StoredValue::new(webhook_id);
    let open_row = RwSignal::new(None::<String>);
    let rows = Resource::new(
        move || (id.get_value(), refresh.get()),
        |(id, _)| async move {
            fetch::<Vec<Delivery>>(q::DELIVERIES, "webhookDeliveries", json!({ "id": id })).await
        },
    );
    let redeliver = move |did: String| {
        spawn_local(async move {
            match fetch::<Value>(
                q::REDELIVER,
                "redeliverWebhookDelivery",
                json!({ "id": did }),
            )
            .await
            {
                Ok(_) => {
                    toasts.success("", "The delivery was queued again.");
                    refresh.update(|n| *n += 1);
                }
                Err(e) => {
                    toasts.error("Couldn't redeliver", e);
                }
            }
        });
    };
    view! {
        <div class="pl-webhooks__log" data-testid="WebhookDeliveries">
            <div class="pl-collab-row">
                <span class="pl-collab-label">"Recent deliveries"</span>
                <Button size=ButtonSize::Xs variant=ButtonVariant::Ghost on:click=move |_| refresh.update(|n| *n += 1)>
                    <Icon icon=IconName::Time size=IconSize::Xs />
                    "Refresh"
                </Button>
            </div>
            <Suspense fallback=|| view! { <Spinner /> }>
                {move || Suspend::new(async move {
                    let list = rows.await.unwrap_or_default();
                    if list.is_empty() {
                        return view! { <p class="pl-settings__hint">"No deliveries yet."</p> }.into_any();
                    }
                    list.into_iter().map(|d| {
                        let (did, did2) = (d.id.clone(), d.id.clone());
                        let palette = match d.status.as_str() {
                            "succeeded" => Palette::Green,
                            "failed" => Palette::Red,
                            _ => Palette::Orange,
                        };
                        let payload = serde_json::to_string_pretty(&d.payload).unwrap_or_default();
                        let status = d.status.clone();
                        let status_label = d.status.clone();
                        let error = d.error.clone();
                        let next = (d.status == "pending").then(|| format!("Next attempt {}", when(&d.next_attempt_at)));
                        let response = d.response_body.clone();
                        let rid = d.id.clone();
                        view! {
                            <div class="pl-webhooks__delivery" data-status=status.clone()>
                                <button type="button" class="pl-webhooks__delivery-row" on:click=move |_| open_row.update(|o| *o = if o.as_deref() == Some(did.as_str()) { None } else { Some(did.clone()) })>
                                    <Badge palette=palette size="sm">{status_label}</Badge>
                                    <code>{d.event_type.clone()}</code>
                                    <span class="pl-collab-muted">{when(&d.created_at)}</span>
                                    <span>{d.response_code.map(|c| format!("HTTP {c}")).unwrap_or_else(|| "—".into())}</span>
                                    <span class="pl-collab-muted">{d.latency_ms.map(|l| format!("{l} ms")).unwrap_or_default()}</span>
                                    <span class="pl-collab-muted">{format!("{} attempt{}", d.attempts, if d.attempts == 1 { "" } else { "s" })}</span>
                                </button>
                                <Show when=move || open_row.get().as_deref() == Some(did2.as_str())>
                                    <div class="pl-webhooks__delivery-detail">
                                        {(!error.is_empty()).then(|| view! { <p class="pl-collab-warning pl-text--sm">{error.clone()}</p> })}
                                        {next.clone().map(|n| view! { <p class="pl-settings__hint">{n}</p> })}
                                        <span class="pl-collab-label">"Payload"</span>
                                        <pre class="pl-webhooks__pre">{payload.clone()}</pre>
                                        {(!response.is_empty()).then(|| view! {
                                            <span class="pl-collab-label">"Response"</span>
                                            <pre class="pl-webhooks__pre">{response.clone()}</pre>
                                        })}
                                        <div>
                                            {
                                                let rid = rid.clone();
                                                view! { <Button size=ButtonSize::Xs variant=ButtonVariant::Outline on:click=move |_| redeliver(rid.clone())>"Redeliver"</Button> }
                                            }
                                        </div>
                                    </div>
                                </Show>
                            </div>
                        }
                    }).collect_view().into_any()
                })}
            </Suspense>
        </div>
    }
}
