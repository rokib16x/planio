//! `/invite/:token`: what an invite is for (no sign-in needed), then sign in
//! or sign up (both come back here through `?next=`) and join.

use leptos::{prelude::*, task::spawn_local};
use leptos_router::hooks::use_params_map;
use serde::Deserialize;
use serde_json::json;

use super::{
    common::fetch,
    graphql as q,
    model::{InvitePreview, role_label},
};
use crate::{
    auth::{hard_navigate, urlencode, use_session},
    components::ui::{Button, Icon, IconName, IconSize, Logo, Palette, Spinner},
    realtime::request_id,
    state::global::remember_workspace,
};

#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
#[serde(default)]
struct MeEmail {
    email: String,
}

#[component]
pub fn InvitePage() -> impl IntoView {
    let session = use_session();
    let params = use_params_map();
    let token = Memo::new(move |_| params.with(|p| p.get("token")).unwrap_or_default());
    let preview = Resource::new(
        move || token.get(),
        |t| async move {
            fetch::<InvitePreview>(q::INVITE_PREVIEW, "invitePreview", json!({ "token": t })).await
        },
    );
    let me = Resource::new(
        move || session.signed_in.get(),
        |signed_in| async move {
            if signed_in {
                fetch::<Option<MeEmail>>(crate::graphql::ME, "me", json!({}))
                    .await
                    .ok()
                    .flatten()
                    .map(|m| m.email)
            } else {
                None
            }
        },
    );
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let accept = move || {
        busy.set(true);
        error.set(None);
        let t = token.get_untracked();
        spawn_local(async move {
            #[derive(Deserialize)]
            struct Ws {
                id: String,
            }
            match fetch::<Ws>(
                q::ACCEPT_INVITE,
                "acceptWorkspaceInvite",
                json!({ "input": { "token": t, "requestId": request_id() } }),
            )
            .await
            {
                Ok(ws) => {
                    remember_workspace(&ws.id);
                    hard_navigate(&format!("/workspaces/{}/overview", ws.id));
                }
                Err(e) => {
                    busy.set(false);
                    error.set(Some(if e.contains("forbidden") {
                        "This invite is for another email address. Sign in with that address to accept it.".into()
                    } else {
                        e
                    }));
                }
            }
        });
    };
    let next = move || urlencode(&format!("/invite/{}", token.get()));
    view! {
        <leptos_meta::Title text="Join a workspace | Planio" />
        <div class="pl-auth" data-testid="InvitePage">
            <div class="pl-auth__brand">
                <Logo />
            </div>
            <div class="pl-auth__card">
                <Suspense fallback=|| view! { <Spinner /> }>
                    {move || Suspend::new(async move {
                        let p = preview.await;
                        let me = me.await;
                        match p {
                            Err(_) => {
                                view! {
                                    <h1 class="pl-auth__title">"Invite not found"</h1>
                                    <p class="pl-auth__subtitle">"This link is not valid. Ask for a new invite."</p>
                                    <p class="pl-auth__footer"><a href="/">"Go to Planio"</a></p>
                                }
                                    .into_any()
                            }
                            Ok(p) if p.status != "PENDING" => {
                                let msg = match p.status.as_str() {
                                    "ACCEPTED" => "This invite was already used.",
                                    "REVOKED" => "This invite was revoked.",
                                    _ => "This invite has expired.",
                                };
                                view! {
                                    <h1 class="pl-auth__title">{format!("Join {}", p.workspace_name)}</h1>
                                    <p class="pl-auth__subtitle">{msg}" Ask "{p.invited_by_name.clone()}" for a new one."</p>
                                    <p class="pl-auth__footer"><a href="/">"Go to Planio"</a></p>
                                }
                                    .into_any()
                            }
                            Ok(p) => {
                                let wrong = me.as_ref().is_some_and(|m| !m.eq_ignore_ascii_case(&p.email));
                                view! {
                                    <h1 class="pl-auth__title">{format!("Join {}", p.workspace_name)}</h1>
                                    <p class="pl-auth__subtitle">
                                        {format!("{} invited {} as {}.", p.invited_by_name, p.email, role_label(&p.role).to_lowercase())}
                                    </p>
                                    <Show when=move || error.get().is_some()>
                                        <div class="pl-auth__error" role="alert">
                                            <Icon icon=IconName::InfoCircle size=IconSize::Sm />
                                            <span>{move || error.get().unwrap_or_default()}</span>
                                        </div>
                                    </Show>
                                    {match me {
                                        Some(email) if wrong => view! {
                                            <p class="pl-text pl-text--sm">{format!("You're signed in as {email}. Sign in as {} to accept.", p.email)}</p>
                                            <Button palette=Palette::Teal full_width=true on:click=move |_| {
                                                let n = next();
                                                spawn_local(async move {
                                                    let _ = crate::api::post_json("/api/auth/logout", &json!({})).await;
                                                    hard_navigate(&format!("/login?next={n}"));
                                                });
                                            }>"Sign out and switch account"</Button>
                                        }.into_any(),
                                        Some(_) => view! {
                                            <Button palette=Palette::Teal full_width=true loading=busy on:click=move |_| accept()>
                                                "Join workspace"
                                            </Button>
                                        }.into_any(),
                                        None => view! {
                                            <a class="pl-button pl-button--solid pl-palette-teal pl-button--md pl-button--full" href=move || format!("/signup?next={}", next())>
                                                "Sign up to join"
                                            </a>
                                            <p class="pl-auth__footer">
                                                "Already have an account? "
                                                <a href=move || format!("/login?next={}", next())>"Log in"</a>
                                            </p>
                                        }.into_any(),
                                    }}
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
