//! API access: personal access tokens and MCP connection setup.
//! Contract: `ApiTokensSettings` is rendered by the settings page's
//! "API & MCP" tab; keep its signature stable.
//!
//! - Tokens: list, create (name, scopes, expiry) with a one-time copy dialog,
//!   revoke with a confirmation.
//! - "Connect Claude": the MCP URL and copyable setup for Claude Code, Claude
//!   Desktop and claude.ai custom connectors.
//! - OAuth apps the teammate has authorized (list + revoke).
//!
//! `consent` is the `/oauth/authorize` page.

pub mod consent;
pub mod graphql;

pub use consent::OAuthConsentPage;

use leptos::{prelude::*, task::spawn_local};
use serde_json::json;

use self::graphql::{
    API_ACCESS, ApiAccessData, ApiToken, AuthorizedApp, CREATE_API_TOKEN, CreateApiTokenData,
    REVOKE_API_TOKEN, REVOKE_AUTHORIZED_APP,
};
use crate::{
    api::{gql, handle_error},
    components::ui::{
        Badge, Button, ButtonSize, ButtonVariant, Dialog, DialogBody, DialogCloseButton,
        DialogFooter, DialogHeader, DialogTitle, Field, Icon, IconName, IconSize, Input, Palette,
        Spinner, use_toasts,
    },
    features::project::commands::copy_with_toast,
};

/// The day of an RFC 3339 timestamp (`2026-11-21T…` → `2026-11-21`).
fn day(ts: &str) -> String {
    ts.get(..10).unwrap_or(ts).to_owned()
}

fn scopes_label(scopes: &[String]) -> &'static str {
    if scopes.iter().any(|s| s == "write") {
        "Read & write"
    } else {
        "Read only"
    }
}

/// Setup snippets for each client, given the server origin and a token (or a placeholder).
pub fn claude_code_command(origin: &str, token: &str) -> String {
    format!(
        "claude mcp add --transport http planio {origin}/mcp --header \"Authorization: Bearer {token}\""
    )
}

pub fn claude_desktop_remote_config(origin: &str, token: &str) -> String {
    format!(
        r#"{{
  "mcpServers": {{
    "planio": {{
      "command": "npx",
      "args": ["-y", "mcp-remote", "{origin}/mcp", "--header", "Authorization:Bearer ${{PLANIO_TOKEN}}"],
      "env": {{ "PLANIO_TOKEN": "{token}" }}
    }}
  }}
}}"#
    )
}

pub fn claude_desktop_stdio_config(origin: &str, token: &str) -> String {
    format!(
        r#"{{
  "mcpServers": {{
    "planio": {{
      "command": "/path/to/planio-mcp-stdio",
      "env": {{ "PLANIO_URL": "{origin}", "PLANIO_TOKEN": "{token}" }}
    }}
  }}
}}"#
    )
}

const TOKEN_PLACEHOLDER: &str = "<your token>";

/// This server's origin (`https://planio.example.com`), known in the browser.
fn use_origin() -> RwSignal<String> {
    let origin = RwSignal::new(String::new());
    Effect::new(move |_| {
        #[cfg(feature = "hydrate")]
        if let Ok(o) = window().location().origin() {
            origin.set(o);
        }
    });
    origin
}

/// Manage personal access tokens and show how to connect MCP clients.
#[component]
pub fn ApiTokensSettings() -> impl IntoView {
    let toasts = use_toasts();
    let tokens = RwSignal::new(Vec::<ApiToken>::new());
    let apps = RwSignal::new(Vec::<AuthorizedApp>::new());
    let loaded = RwSignal::new(false);
    let load_error = RwSignal::new(None::<String>);
    let origin = use_origin();

    // Load in the browser (the lists are per-teammate and change often).
    Effect::new(move |_| {
        spawn_local(async move {
            match gql::<ApiAccessData>(API_ACCESS, json!({})).await {
                Ok(d) => {
                    tokens.set(d.api_tokens);
                    apps.set(d.authorized_apps);
                    load_error.set(None);
                }
                Err(e) => load_error.set(Some(handle_error(e).to_string())),
            }
            loaded.set(true);
        });
    });

    // Create form.
    let name = RwSignal::new(String::new());
    let write = RwSignal::new(true);
    let expiry = RwSignal::new("90".to_owned());
    let creating = RwSignal::new(false);
    let form_error = RwSignal::new(None::<String>);
    // The one-time dialog with the new token's plaintext.
    let created = RwSignal::new(None::<String>);
    let created_open = RwSignal::new(false);
    Effect::new(move |_| {
        if !created_open.get() {
            // Forget the secret as soon as the dialog closes.
            created.set(None);
        }
    });

    let create = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        if creating.get_untracked() {
            return;
        }
        let n = name.get_untracked().trim().to_owned();
        if n.is_empty() {
            form_error.set(Some("Give the token a name.".into()));
            return;
        }
        let scopes = if write.get_untracked() {
            vec!["read", "write"]
        } else {
            vec!["read"]
        };
        let days: Option<i32> = expiry.get_untracked().parse().ok();
        creating.set(true);
        form_error.set(None);
        spawn_local(async move {
            let vars = json!({ "input": { "name": n, "scopes": scopes, "expiresInDays": days } });
            match gql::<CreateApiTokenData>(CREATE_API_TOKEN, vars).await {
                Ok(d) => {
                    tokens.update(|t| t.insert(0, d.create_api_token.api_token));
                    created.set(Some(d.create_api_token.plaintext));
                    created_open.set(true);
                    name.set(String::new());
                }
                Err(e) => form_error.set(Some(handle_error(e).to_string())),
            }
            creating.set(false);
        });
    };

    // Revoke confirmations.
    let confirm_token = RwSignal::new(None::<ApiToken>);
    let confirm_token_open = RwSignal::new(false);
    let confirm_app = RwSignal::new(None::<AuthorizedApp>);
    let confirm_app_open = RwSignal::new(false);
    let revoking = RwSignal::new(false);

    let revoke_token = move |_| {
        let Some(t) = confirm_token.get_untracked() else {
            return;
        };
        revoking.set(true);
        spawn_local(async move {
            let vars = json!({ "input": { "id": t.id } });
            match gql::<serde_json::Value>(REVOKE_API_TOKEN, vars).await {
                Ok(_) => {
                    tokens.update(|list| list.retain(|x| x.id != t.id));
                    toasts.success("", format!("“{}” was revoked.", t.name));
                }
                Err(e) => {
                    toasts.error("Couldn't revoke the token", handle_error(e).to_string());
                }
            }
            revoking.set(false);
            confirm_token_open.set(false);
        });
    };

    let revoke_app = move |_| {
        let Some(a) = confirm_app.get_untracked() else {
            return;
        };
        revoking.set(true);
        spawn_local(async move {
            let vars = json!({ "input": { "id": a.id } });
            match gql::<serde_json::Value>(REVOKE_AUTHORIZED_APP, vars).await {
                Ok(_) => {
                    apps.update(|list| list.retain(|x| x.id != a.id));
                    toasts.success(
                        "",
                        format!("{} can no longer access your account.", a.client_name),
                    );
                }
                Err(e) => {
                    toasts.error("Couldn't revoke access", handle_error(e).to_string());
                }
            }
            revoking.set(false);
            confirm_app_open.set(false);
        });
    };

    // Keyed lists: rows (and their click handlers) are created once per item.
    let no_tokens = Memo::new(move |_| tokens.with(Vec::is_empty));
    let no_apps = Memo::new(move |_| apps.with(Vec::is_empty));

    let mcp_url = move || format!("{}/mcp", origin.get());
    let insecure = move || {
        let o = origin.get();
        !o.starts_with("https://") || o.contains("localhost") || o.contains("127.0.0.1")
    };

    view! {
        <div class="pl-access" data-testid="ApiTokensSettings">
            // ------------------------------------------------------------ tokens
            <section class="pl-access__section">
                <header class="pl-access__header">
                    <h2 class="pl-access__title">"Personal access tokens"</h2>
                    <p class="pl-access__hint">
                        "Tokens let scripts and AI assistants use Planio's API and MCP server as you. "
                        "Treat them like passwords: anyone with a token can act as you within its scopes."
                    </p>
                </header>

                <form class="pl-access__create" on:submit=create novalidate>
                    <Field label="Name" label_for="api-token-name" error=Signal::derive(move || form_error.get())>
                        <Input
                            id="api-token-name"
                            name="name"
                            value=name
                            placeholder="e.g. Claude Code on my laptop"
                            focus_ring=true
                        />
                    </Field>
                    <fieldset class="pl-access__fieldset">
                        <legend class="pl-access__legend">"Access"</legend>
                        <label class="pl-access__radio">
                            <input
                                type="radio"
                                name="scopes"
                                prop:checked=move || write.get()
                                on:change=move |_| write.set(true)
                            />
                            <span>
                                <strong>"Read & write"</strong>
                                " — view and change tasks, comments, projects and sections"
                            </span>
                        </label>
                        <label class="pl-access__radio">
                            <input
                                type="radio"
                                name="scopes"
                                prop:checked=move || !write.get()
                                on:change=move |_| write.set(false)
                            />
                            <span><strong>"Read only"</strong> " — view data, no changes"</span>
                        </label>
                    </fieldset>
                    <label class="pl-access__select-label" for="api-token-expiry">
                        "Expires"
                        <select
                            id="api-token-expiry"
                            class="pl-access__select"
                            prop:value=move || expiry.get()
                            on:change=move |ev| expiry.set(event_target_value(&ev))
                        >
                            <option value="7">"In 7 days"</option>
                            <option value="30">"In 30 days"</option>
                            <option value="90">"In 90 days"</option>
                            <option value="365">"In a year"</option>
                            <option value="never">"Never"</option>
                        </select>
                    </label>
                    <div>
                        <Button r#type="submit" palette=Palette::Teal loading=creating>
                            "Create token"
                        </Button>
                    </div>
                </form>

                {move || {
                    if !loaded.get() {
                        return view! { <div class="pl-access__loading"><Spinner /></div> }.into_any();
                    }
                    if let Some(e) = load_error.get() {
                        return view! { <p class="pl-access__error" role="alert">{e}</p> }.into_any();
                    }
                    if no_tokens.get() {
                        return view! { <p class="pl-access__empty">"You have no tokens yet."</p> }.into_any();
                    }
                    view! {
                        <ul class="pl-access__list" data-testid="ApiTokenList">
                            <For each=move || tokens.get() key=|t| t.id.clone() children=move |t| {
                                let t2 = t.clone();
                                view! {
                                    <li class="pl-access__row" data-testid="ApiTokenRow">
                                        <div class="pl-access__row-main">
                                            <div class="pl-access__row-title">
                                                <Icon icon=IconName::LockAlt size=IconSize::Sm />
                                                <span class="pl-access__name">{t.name.clone()}</span>
                                                <code class="pl-access__hint-code">{format!("plnio_pat_…{}", t.hint)}</code>
                                                <Badge palette=if t.scopes.iter().any(|s| s == "write") { Palette::Orange } else { Palette::Gray }>
                                                    {scopes_label(&t.scopes)}
                                                </Badge>
                                                {t.expired.then(|| view! { <Badge palette=Palette::Red>"Expired"</Badge> })}
                                            </div>
                                            <div class="pl-access__meta">
                                                {format!("Created {}", day(&t.created_at))}
                                                " · "
                                                {match &t.last_used_at {
                                                    Some(u) => format!("Last used {}", day(u)),
                                                    None => "Never used".to_owned(),
                                                }}
                                                " · "
                                                {match &t.expires_at {
                                                    Some(e) if t.expired => format!("Expired {}", day(e)),
                                                    Some(e) => format!("Expires {}", day(e)),
                                                    None => "Never expires".to_owned(),
                                                }}
                                            </div>
                                        </div>
                                        <Button
                                            variant=ButtonVariant::Outline
                                            size=ButtonSize::Sm
                                            palette=Palette::Red
                                            on:click=move |_| {
                                                confirm_token.set(Some(t2.clone()));
                                                confirm_token_open.set(true);
                                            }
                                        >
                                            "Revoke"
                                        </Button>
                                    </li>
                                }
                            } />
                        </ul>
                    }.into_any()
                }}
            </section>

            // ------------------------------------------------------------ connect Claude
            <section class="pl-access__section">
                <header class="pl-access__header">
                    <h2 class="pl-access__title">"Connect Claude"</h2>
                    <p class="pl-access__hint">
                        "Planio is an MCP server: Claude can read and update your tasks, projects and comments "
                        "as you. The server URL is "
                        <code class="pl-access__inline-code" data-testid="McpUrl">{mcp_url}</code>
                        "."
                    </p>
                </header>

                <SetupCard
                    title="Claude Code"
                    hint="Run this in a terminal (replace the token with one created above):"
                    snippet=Signal::derive(move || claude_code_command(&origin.get(), TOKEN_PLACEHOLDER))
                />
                <SetupCard
                    title="Claude Desktop"
                    hint="Add to claude_desktop_config.json (Settings → Developer → Edit Config). Uses mcp-remote (needs Node.js):"
                    snippet=Signal::derive(move || claude_desktop_remote_config(&origin.get(), TOKEN_PLACEHOLDER))
                />
                <SetupCard
                    title="Claude Desktop (stdio binary)"
                    hint="Or run Planio's own bridge, built with `cargo build --release -p planio-mcp`:"
                    snippet=Signal::derive(move || claude_desktop_stdio_config(&origin.get(), TOKEN_PLACEHOLDER))
                />
                <div class="pl-access__card">
                    <div class="pl-access__card-title">"claude.ai (custom connector)"</div>
                    <ol class="pl-access__steps">
                        <li>"In claude.ai open Settings → Connectors → Add custom connector."</li>
                        <li>
                            "Name it Planio and enter the URL "
                            <code class="pl-access__inline-code">{mcp_url}</code>
                            "."
                        </li>
                        <li>"Click Connect, sign in to Planio and allow access. No token needed: it uses OAuth."</li>
                    </ol>
                    <Show when=insecure>
                        <p class="pl-access__warning" role="note">
                            <Icon icon=IconName::InfoCircle size=IconSize::Sm />
                            <span>
                                "claude.ai connects from the internet: Planio must be reachable at a public HTTPS URL "
                                "(set PUBLIC_URL on the server)."
                            </span>
                        </p>
                    </Show>
                </div>
            </section>

            // ------------------------------------------------------------ OAuth apps
            <section class="pl-access__section">
                <header class="pl-access__header">
                    <h2 class="pl-access__title">"Authorized apps"</h2>
                    <p class="pl-access__hint">"Apps you connected with “Allow access” (OAuth)."</p>
                </header>
                {move || {
                    if !loaded.get() {
                        return ().into_any();
                    }
                    if no_apps.get() {
                        return view! { <p class="pl-access__empty">"No apps are connected."</p> }.into_any();
                    }
                    view! {
                        <ul class="pl-access__list" data-testid="AuthorizedAppList">
                            <For each=move || apps.get() key=|a| a.id.clone() children=move |a| {
                                let a2 = a.clone();
                                view! {
                                    <li class="pl-access__row">
                                        <div class="pl-access__row-main">
                                            <div class="pl-access__row-title">
                                                <Icon icon=IconName::LinkExternal size=IconSize::Sm />
                                                <span class="pl-access__name">{a.client_name.clone()}</span>
                                                <Badge palette=if a.scopes.iter().any(|s| s == "write") { Palette::Orange } else { Palette::Gray }>
                                                    {scopes_label(&a.scopes)}
                                                </Badge>
                                            </div>
                                            <div class="pl-access__meta">
                                                {format!("Authorized {}", day(&a.created_at))}
                                                " · "
                                                {match &a.last_used_at {
                                                    Some(u) => format!("Last used {}", day(u)),
                                                    None => "Never used".to_owned(),
                                                }}
                                            </div>
                                        </div>
                                        <Button
                                            variant=ButtonVariant::Outline
                                            size=ButtonSize::Sm
                                            palette=Palette::Red
                                            on:click=move |_| {
                                                confirm_app.set(Some(a2.clone()));
                                                confirm_app_open.set(true);
                                            }
                                        >
                                            "Revoke"
                                        </Button>
                                    </li>
                                }
                            } />
                        </ul>
                    }.into_any()
                }}
            </section>

            // ------------------------------------------------------------ dialogs
            <Dialog open=created_open size="md" keep_open_on_backdrop=true>
                <DialogHeader>
                    <DialogTitle>"Copy your new token"</DialogTitle>
                </DialogHeader>
                <DialogCloseButton />
                <DialogBody>
                    <p class="pl-access__warning" role="note">
                        <Icon icon=IconName::InfoCircle size=IconSize::Sm />
                        <span>"This is the only time the token is shown. Store it somewhere safe."</span>
                    </p>
                    <div class="pl-access__secret">
                        <code data-testid="ApiTokenPlaintext">{move || created.get().unwrap_or_default()}</code>
                        <Button
                            size=ButtonSize::Sm
                            variant=ButtonVariant::Outline
                            on:click=move |_| {
                                if let Some(t) = created.get_untracked() {
                                    copy_with_toast(t, "The token was copied to your clipboard.");
                                }
                            }
                        >
                            <Icon icon=IconName::CopyAlt size=IconSize::Sm />
                            "Copy"
                        </Button>
                    </div>
                    <p class="pl-access__hint">"Connect Claude Code with:"</p>
                    <Snippet text=Signal::derive(move || {
                        claude_code_command(&origin.get(), &created.get().unwrap_or_default())
                    }) />
                </DialogBody>
                <DialogFooter>
                    <Button palette=Palette::Teal on:click=move |_| created_open.set(false)>
                        "Done"
                    </Button>
                </DialogFooter>
            </Dialog>

            <Dialog open=confirm_token_open size="sm">
                <DialogHeader>
                    <DialogTitle>"Revoke token?"</DialogTitle>
                </DialogHeader>
                <DialogCloseButton />
                <DialogBody>
                    <p>
                        {move || confirm_token.get().map(|t| format!("“{}”", t.name)).unwrap_or_default()}
                        " will stop working immediately. Anything using it will lose access. This can't be undone."
                    </p>
                </DialogBody>
                <DialogFooter>
                    <Button variant=ButtonVariant::Outline on:click=move |_| confirm_token_open.set(false)>
                        "Cancel"
                    </Button>
                    <Button palette=Palette::Red loading=revoking on:click=revoke_token>
                        "Revoke token"
                    </Button>
                </DialogFooter>
            </Dialog>

            <Dialog open=confirm_app_open size="sm">
                <DialogHeader>
                    <DialogTitle>"Revoke access?"</DialogTitle>
                </DialogHeader>
                <DialogCloseButton />
                <DialogBody>
                    <p>
                        {move || confirm_app.get().map(|a| a.client_name).unwrap_or_default()}
                        " will be signed out and can't access your account until you connect it again."
                    </p>
                </DialogBody>
                <DialogFooter>
                    <Button variant=ButtonVariant::Outline on:click=move |_| confirm_app_open.set(false)>
                        "Cancel"
                    </Button>
                    <Button palette=Palette::Red loading=revoking on:click=revoke_app>
                        "Revoke access"
                    </Button>
                </DialogFooter>
            </Dialog>
        </div>
    }
}

/// A setup card: title, hint and a copyable snippet.
#[component]
fn SetupCard(
    #[prop(into)] title: String,
    #[prop(into)] hint: String,
    snippet: Signal<String>,
) -> impl IntoView {
    view! {
        <div class="pl-access__card">
            <div class="pl-access__card-title">{title}</div>
            <p class="pl-access__hint">{hint}</p>
            <Snippet text=snippet />
        </div>
    }
}

/// A preformatted snippet with a copy button.
#[component]
fn Snippet(text: Signal<String>) -> impl IntoView {
    view! {
        <div class="pl-access__snippet">
            <pre><code>{move || text.get()}</code></pre>
            <Button
                size=ButtonSize::Xs
                variant=ButtonVariant::Outline
                class="pl-access__copy"
                on:click=move |_| copy_with_toast(text.get_untracked(), "Copied to your clipboard.")
            >
                <Icon icon=IconName::CopyAlt size=IconSize::Sm />
                "Copy"
            </Button>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippets() {
        assert_eq!(
            claude_code_command("https://p.test", "plnio_pat_x"),
            "claude mcp add --transport http planio https://p.test/mcp --header \"Authorization: Bearer plnio_pat_x\""
        );
        let json: serde_json::Value =
            serde_json::from_str(&claude_desktop_remote_config("https://p.test", "t")).unwrap();
        assert_eq!(
            json["mcpServers"]["planio"]["args"][2],
            "https://p.test/mcp"
        );
        let json: serde_json::Value =
            serde_json::from_str(&claude_desktop_stdio_config("https://p.test", "t")).unwrap();
        assert_eq!(
            json["mcpServers"]["planio"]["env"]["PLANIO_URL"],
            "https://p.test"
        );
        assert_eq!(day("2026-11-21T10:00:00Z"), "2026-11-21");
        assert_eq!(scope_label_check(), "Read only");
    }

    fn scope_label_check() -> &'static str {
        scopes_label(&["read".to_owned()])
    }
}
