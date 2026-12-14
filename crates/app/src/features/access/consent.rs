//! `/oauth/authorize`: the OAuth consent page MCP clients (claude.ai, Claude
//! Code, …) send people to. Signed-out visitors go through `/login?next=…` and
//! come back. The page shows the app, the requested scopes and the signed-in
//! teammate; Allow / Deny is a plain form post to
//! `/oauth/authorize/decision`, which re-validates everything server-side.

use leptos::prelude::*;
use leptos_meta::Title;
use leptos_router::hooks::use_query_map;
use serde_json::json;

use super::graphql::{ConsentData, OAUTH_AUTHORIZATION_REQUEST};
use crate::{
    api::gql,
    auth::{urlencode, use_session},
    components::ui::{Icon, IconName, IconSize, Logo, Spinner},
};

/// The authorization request's parameters, forwarded unchanged to the decision.
const PARAMS: [&str; 8] = [
    "client_id",
    "redirect_uri",
    "response_type",
    "scope",
    "state",
    "code_challenge",
    "code_challenge_method",
    "resource",
];

/// What each scope lets the app do.
pub fn scope_description(scope: &str) -> &'static str {
    match scope {
        "read" => "See your workspaces, projects, tasks, comments, attachments and Inbox",
        "write" => "Create, change and delete tasks, comments, tags, projects and sections as you",
        _ => "Unknown permission",
    }
}

#[component]
pub fn OAuthConsentPage() -> impl IntoView {
    view! {
        <Title text="Authorize access | Planio" />
        <RequireSession>
            <ConsentCard />
        </RequireSession>
    }
}

/// Like `RequireAuth`, but keeps the whole query string (the authorization
/// request) in `next` so the visitor comes back to this page after logging in.
#[component]
fn RequireSession(children: ChildrenFn) -> impl IntoView {
    let session = use_session();
    let location = leptos_router::hooks::use_location();
    let children = StoredValue::new(children);
    move || {
        if session.signed_in.get() {
            children.with_value(|c| c()).into_any()
        } else {
            let search = location.search.get_untracked();
            let search = search.trim_start_matches('?');
            let here = if search.is_empty() {
                location.pathname.get_untracked()
            } else {
                format!("{}?{search}", location.pathname.get_untracked())
            };
            let path = format!("/login?next={}", urlencode(&here));
            view! { <leptos_router::components::Redirect path=path /> }.into_any()
        }
    }
}

#[component]
fn ConsentCard() -> impl IntoView {
    let query = use_query_map();
    let params: Vec<(&'static str, String)> = query.with_untracked(|q| {
        PARAMS
            .iter()
            .map(|k| (*k, q.get(k).unwrap_or_default()))
            .collect()
    });
    let vars = {
        let get = |k: &str| {
            params
                .iter()
                .find(|(p, _)| *p == k)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        json!({ "input": {
            "clientId": get("client_id"),
            "redirectUri": get("redirect_uri"),
            "responseType": get("response_type"),
            "codeChallenge": get("code_challenge"),
            "codeChallengeMethod": get("code_challenge_method"),
            "scope": Some(get("scope")).filter(|s| !s.is_empty()),
        } })
    };
    let data = Resource::new(
        move || vars.clone(),
        |vars| async move {
            gql::<ConsentData>(OAUTH_AUTHORIZATION_REQUEST, vars)
                .await
                .map_err(|e| e.to_string())
        },
    );
    let params = StoredValue::new(params);

    view! {
        <div class="pl-auth pl-consent">
            <div class="pl-auth__brand">
                <Logo />
            </div>
            <div class="pl-auth__card">
                <Suspense fallback=|| {
                    view! {
                        <div class="pl-consent__loading">
                            <Spinner />
                        </div>
                    }
                }>
                    {move || Suspend::new(async move {
                        match data.await {
                            Err(e) => view! { <ConsentError message=e /> }.into_any(),
                            Ok(d) => {
                                let req = d.oauth_authorization_request;
                                if let Some(error) = req.error.clone() {
                                    return view! { <ConsentError message=error /> }.into_any();
                                }
                                let me = d.me;
                                let scopes = req.scopes.clone();
                                let writes = scopes.iter().any(|s| s == "write");
                                view! {
                                    <h1 class="pl-auth__title">"Connect " {req.client_name.clone()}</h1>
                                    <p class="pl-auth__subtitle">
                                        {req.client_name.clone()}
                                        " wants to access your Planio account."
                                    </p>
                                    {me.map(|m| view! {
                                        <div class="pl-consent__account">
                                            <Icon icon=IconName::User size=IconSize::Sm />
                                            <span>
                                                "Signed in as " <strong>{m.name}</strong> " (" {m.email} ")"
                                            </span>
                                        </div>
                                    })}
                                    <div class="pl-consent__scopes">
                                        <p class="pl-consent__label">"It will be able to:"</p>
                                        <ul>
                                            {scopes.into_iter().map(|s| view! {
                                                <li class="pl-consent__scope">
                                                    <Icon icon=IconName::Check size=IconSize::Sm />
                                                    <span>{scope_description(&s)}</span>
                                                </li>
                                            }).collect_view()}
                                        </ul>
                                        {writes.then(|| view! {
                                            <p class="pl-consent__note">
                                                "Changes it makes show up as yours and are visible to your teammates."
                                            </p>
                                        })}
                                    </div>
                                    <p class="pl-consent__redirect">
                                        "After you choose, you'll be sent back to "
                                        <strong>{req.redirect_host.clone()}</strong>
                                        ". You can revoke access any time in Settings → API & MCP."
                                    </p>
                                    <form class="pl-consent__form" method="post" action="/oauth/authorize/decision">
                                        {params.get_value().into_iter().map(|(k, v)| view! {
                                            <input type="hidden" name=k value=v />
                                        }).collect_view()}
                                        <button
                                            type="submit"
                                            name="decision"
                                            value="deny"
                                            class="pl-button pl-button--outline pl-button--md pl-palette-gray"
                                        >
                                            <span class="pl-button__label">"Deny"</span>
                                        </button>
                                        <button
                                            type="submit"
                                            name="decision"
                                            value="allow"
                                            class="pl-button pl-button--solid pl-button--md pl-palette-teal"
                                            data-testid="ConsentAllow"
                                        >
                                            <span class="pl-button__label">"Allow access"</span>
                                        </button>
                                    </form>
                                }
                                .into_any()
                            }
                        }
                    })}
                </Suspense>
            </div>
            <p class="pl-auth__legal">"Planio · open-source project management"</p>
        </div>
    }
}

#[component]
fn ConsentError(#[prop(into)] message: String) -> impl IntoView {
    view! {
        <h1 class="pl-auth__title">"Can't connect this app"</h1>
        <div class="pl-auth__error" role="alert">
            <Icon icon=IconName::InfoCircle size=IconSize::Sm />
            <span>{message}</span>
        </div>
        <p class="pl-auth__footer">
            <a href="/">"Back to Planio"</a>
        </p>
    }
}
