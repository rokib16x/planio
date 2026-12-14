//! Workspace administration UI: the settings section
//! ([`WorkspaceAdminSettings`]), the Admin Console page, and the dialogs of
//! the account menu (create / leave workspace) and the invite dialog.
//! Roles are enforced by the API; the UI only hides what the viewer can't do.

use leptos::{prelude::*, task::spawn_local};
use serde_json::json;

use super::{
    CollabState,
    common::{CollabPage, Empty, fetch, mutate, origin, short_date},
    graphql as q,
    model::{CreatedInvite, DeletedWorkspace, Invite, Member, Usage, is_admin, role_label},
};
use crate::{
    components::ui::{
        AvatarSize, Button, ButtonSize, ButtonVariant, Dialog, DialogBody, DialogCloseButton,
        DialogFooter, DialogHeader, Icon, IconButton, IconName, IconSize, Input, Palette, Spinner,
        Textarea, use_toasts,
    },
    features::{project::commands::copy_with_toast, teammate::TeammateAvatar},
    realtime::request_id,
    state::global::{GlobalState, switch_workspace},
};

const ROLES: [&str; 4] = ["OWNER", "ADMIN", "MEMBER", "GUEST"];

/// Roles `actor` may give a member whose role is `current`.
fn assignable(actor: &str, current: &str) -> Vec<&'static str> {
    match actor {
        "OWNER" => ROLES.to_vec(),
        "ADMIN" if current != "OWNER" => vec!["ADMIN", "MEMBER", "GUEST"],
        _ => vec![],
    }
}

/// Members, invites and the viewer's role for one workspace, kept live.
#[derive(Clone, Copy)]
struct AdminData {
    members: RwSignal<Vec<Member>>,
    invites: RwSignal<Vec<Invite>>,
    loading: RwSignal<bool>,
}

fn load_admin_data(d: AdminData, workspace_id: String, admin: bool) {
    spawn_local(async move {
        let vars = json!({ "workspaceId": workspace_id });
        match fetch::<Vec<Member>>(q::WORKSPACE_MEMBERS, "workspaceMembers", vars.clone()).await {
            Ok(m) => d.members.set(m),
            Err(e) => leptos::logging::warn!("members: {e}"),
        }
        if admin {
            match fetch::<Vec<Invite>>(q::WORKSPACE_INVITES, "workspaceInvites", vars).await {
                Ok(i) => d.invites.set(i),
                Err(e) => leptos::logging::warn!("invites: {e}"),
            }
        }
        d.loading.set(false);
    });
}

/// Workspace administration: details, members and roles, invites, leave,
/// delete and restore. Rendered by the settings page's "Workspace" tab and by
/// the Admin Console.
#[component]
pub fn WorkspaceAdminSettings() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let cs = expect_context::<CollabState>();
    let data = AdminData {
        members: RwSignal::new(Vec::new()),
        invites: RwSignal::new(Vec::new()),
        loading: RwSignal::new(true),
    };
    // Reload when the workspace, the viewer's role or the membership changes.
    Effect::new(move |_| {
        let role = cs.role.get();
        cs.members_rev.track();
        if let Some(ws) = g.workspace_id()
            && !role.is_empty()
        {
            load_admin_data(data, ws, is_admin(&role));
        }
    });
    let role = cs.role;
    let admin = Signal::derive(move || is_admin(&role.get()));
    view! {
        <div class="pl-collab-admin" data-testid="WorkspaceAdminSettings">
            <DetailsSection admin=admin />
            <MembersSection data=data />
            <Show when=move || admin.get()>
                <InviteSection data=data />
            </Show>
            <LeaveSection />
            <Show when=move || role.get() == "OWNER">
                <DeleteSection />
            </Show>
            <DeletedWorkspacesSection />
        </div>
    }
}

#[component]
fn Section(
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

#[component]
fn DetailsSection(#[prop(into)] admin: Signal<bool>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let name = RwSignal::new(untrack(|| g.workspace_name()));
    Effect::new(move |_| name.set(g.workspace_name()));
    let saving = RwSignal::new(false);
    let save = move || {
        let Some(ws) = g.workspace_id() else { return };
        let new = name.get_untracked().trim().to_owned();
        if new.is_empty() || new == g.workspace_name() {
            return;
        }
        let toasts = use_toasts();
        let before = g.workspace.get_untracked();
        // Optimistic rename; rolled back on error.
        g.workspace.update(|w| {
            if let Some(w) = w {
                w.name = new.clone();
            }
        });
        g.workspaces.update(|all| {
            if let Some(w) = all.iter_mut().find(|w| w.id == ws) {
                w.name = new.clone();
            }
        });
        saving.set(true);
        spawn_local(async move {
            let r = fetch::<serde_json::Value>(
                q::RENAME_WORKSPACE,
                "updateWorkspace",
                json!({ "input": { "id": ws, "name": new, "requestId": request_id() } }),
            )
            .await;
            saving.set(false);
            if let Err(e) = r {
                g.workspace.set(before.clone());
                if let Some(b) = before {
                    g.workspaces.update(|all| {
                        if let Some(w) = all.iter_mut().find(|w| w.id == b.id) {
                            w.name = b.name.clone();
                        }
                    });
                }
                toasts.error("Couldn't rename the workspace", e);
            } else {
                toasts.success("", "Workspace renamed.");
            }
        });
    };
    view! {
        <Section title="Workspace details">
            <div class="pl-collab-row">
                <label class="pl-collab-label" for="ws-name">"Name"</label>
                <Input id="ws-name" value=name size=crate::components::ui::InputSize::Sm disabled=Signal::derive(move || !admin.get()) />
                <Show when=move || admin.get()>
                    <Button size=ButtonSize::Sm palette=Palette::Teal loading=saving on:click=move |_| save()>
                        "Save"
                    </Button>
                </Show>
            </div>
            <Show when=move || !admin.get()>
                <p class="pl-collab-section__hint">"Only admins can rename the workspace."</p>
            </Show>
        </Section>
    }
}

#[component]
fn MembersSection(data: AdminData) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let cs = expect_context::<CollabState>();
    let removing = RwSignal::new(None::<Member>);
    let set_role = move |m: Member, role: String| {
        let Some(ws) = g.workspace_id() else { return };
        let toasts = use_toasts();
        let before = data.members.get_untracked();
        data.members.update(|all| {
            if let Some(x) = all.iter_mut().find(|x| x.teammate_id == m.teammate_id) {
                x.role = role.clone();
            }
        });
        spawn_local(async move {
            let r = fetch::<Member>(
                q::SET_ROLE,
                "setWorkspaceMemberRole",
                json!({ "input": { "workspaceId": ws, "teammateId": m.teammate_id, "role": role, "requestId": request_id() } }),
            )
            .await;
            match r {
                Ok(_) => {
                    cs.members_rev.update(|n| *n += 1);
                    if g.me_id().as_deref() == Some(m.teammate_id.as_str()) {
                        cs.role.set(role);
                    }
                }
                Err(e) => {
                    data.members.set(before);
                    toasts.error("Couldn't change the role", e);
                }
            }
        });
    };
    view! {
        <Section title="Members" hint="Owners manage everything; admins manage members and invites; members create projects, portfolios, goals and messages; guests can view, comment and reply.">
            <Show
                when=move || !data.loading.get()
                fallback=|| view! { <div class="pl-collab-loading"><Spinner /></div> }
            >
                <div class="pl-collab-table" role="table" aria-label="Workspace members">
                    <For
                        each=move || data.members.get()
                        key=|m| (m.teammate_id.clone(), m.role.clone(), m.name.clone())
                        let:m
                    >
                        {
                            let mm = StoredValue::new(m.clone());
                            let me = move || g.me_id().as_deref() == Some(mm.with_value(|m| m.teammate_id.clone()).as_str());
                            let options = move || assignable(&cs.role.get(), &mm.with_value(|m| m.role.clone()));
                            view! {
                                <div class="pl-collab-table__row" role="row" data-testid="MemberRow">
                                    <TeammateAvatar teammate_id=m.teammate_id.clone() size=AvatarSize::Sm show_profile=false />
                                    <div class="pl-flex-col pl-flex-1" style="min-width:0">
                                        <span class="pl-text pl-text--sm pl-text--medium pl-truncate">
                                            {m.name.clone()}
                                            {move || me().then_some(" (you)")}
                                        </span>
                                        <span class="pl-text pl-text--xs pl-truncate pl-collab-muted">{m.email.clone()}</span>
                                    </div>
                                    {move || {
                                        let opts = options();
                                        let current = mm.with_value(|m| m.role.clone());
                                        if opts.is_empty() {
                                            view! { <span class="pl-collab-role">{role_label(&current)}</span> }.into_any()
                                        } else {
                                            view! {
                                                <select
                                                    class="pl-collab-select"
                                                    aria-label="Role"
                                                    on:change=move |ev| set_role(mm.get_value(), event_target_value(&ev))
                                                >
                                                    {opts
                                                        .into_iter()
                                                        .map(|r| view! { <option value=r selected=r == current>{role_label(r)}</option> })
                                                        .collect_view()}
                                                </select>
                                            }
                                                .into_any()
                                        }
                                    }}
                                    <Show when=move || !me() && !options().is_empty()>
                                        <IconButton
                                            label="Remove from workspace"
                                            variant=ButtonVariant::Ghost
                                            size=ButtonSize::Sm
                                            on:click=move |_| removing.set(Some(mm.get_value()))
                                        >
                                            <Icon icon=IconName::TrashAlt size=IconSize::Sm color="fg.muted" />
                                        </IconButton>
                                    </Show>
                                </div>
                            }
                        }
                    </For>
                </div>
            </Show>
            <RemoveMemberDialog data=data removing=removing />
        </Section>
    }
}

#[component]
fn RemoveMemberDialog(data: AdminData, removing: RwSignal<Option<Member>>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let open = RwSignal::new(false);
    // Keep `open` and `removing` in step (only write on a change, or the two effects loop).
    Effect::new(move |_| {
        let want = removing.with(Option::is_some);
        if open.get_untracked() != want {
            open.set(want);
        }
    });
    Effect::new(move |_| {
        if !open.get() && removing.with_untracked(Option::is_some) {
            removing.set(None);
        }
    });
    let reassign = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let confirm = move || {
        let (Some(m), Some(ws)) = (removing.get_untracked(), g.workspace_id()) else {
            return;
        };
        let to = reassign.get_untracked();
        let toasts = use_toasts();
        let before = data.members.get_untracked();
        data.members
            .update(|all| all.retain(|x| x.teammate_id != m.teammate_id));
        busy.set(true);
        spawn_local(async move {
            let r = fetch::<serde_json::Value>(
                q::REMOVE_MEMBER,
                "removeWorkspaceMember",
                json!({ "input": {
                    "workspaceId": ws, "teammateId": m.teammate_id,
                    "reassignToId": if to.is_empty() { None } else { Some(to) },
                    "requestId": request_id()
                } }),
            )
            .await;
            busy.set(false);
            match r {
                Ok(_) => {
                    g.teammates.remove(&m.teammate_id);
                    toasts.success("", format!("{} was removed from the workspace.", m.name));
                    open.set(false);
                }
                Err(e) => {
                    data.members.set(before);
                    toasts.error("Couldn't remove the member", e);
                }
            }
        });
    };
    view! {
        <Dialog open=open size="sm">
            <DialogHeader>{move || format!("Remove {}?", removing.with(|m| m.as_ref().map(|m| m.name.clone()).unwrap_or_default()))}</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <p class="pl-text pl-text--sm">"They lose access to this workspace, its projects and portfolios. Their tasks here can go to someone else:"</p>
                <select
                    class="pl-collab-select pl-w-full"
                    style="margin-top:var(--spacing-3)"
                    aria-label="Reassign their tasks to"
                    on:change=move |ev| reassign.set(event_target_value(&ev))
                >
                    <option value="">"Leave their tasks unassigned"</option>
                    {move || {
                        let gone = removing.with(|m| m.as_ref().map(|m| m.teammate_id.clone()).unwrap_or_default());
                        data.members
                            .get()
                            .into_iter()
                            .filter(|m| m.teammate_id != gone)
                            .map(|m| view! { <option value=m.teammate_id.clone()>{format!("Reassign to {}", m.name)}</option> })
                            .collect_view()
                    }}
                </select>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Ghost on:click=move |_| open.set(false)>"Cancel"</Button>
                <Button palette=Palette::Red loading=busy on:click=move |_| confirm()>"Remove"</Button>
            </DialogFooter>
        </Dialog>
    }
}

/// Split a list of addresses typed or pasted (commas, spaces, new lines).
fn split_emails(s: &str) -> Vec<String> {
    s.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Created invites with copyable links.
#[component]
fn InviteLinks(created: RwSignal<Vec<CreatedInvite>>) -> impl IntoView {
    view! {
        <Show when=move || !created.with(Vec::is_empty)>
            <div class="pl-collab-links" data-testid="InviteLinks">
                <p class="pl-text pl-text--xs pl-collab-muted">
                    "Share these links (each works once, for 7 days, for that email address):"
                </p>
                <For each=move || created.get() key=|c| c.token.clone() let:c>
                    {
                        let link = format!("{}{}", origin(), c.path);
                        let copy = link.clone();
                        view! {
                            <div class="pl-collab-link">
                                <span class="pl-text pl-text--sm pl-truncate" style="min-width:7rem">{c.invite.email.clone()}</span>
                                <input class="pl-input pl-input--sm pl-flex-1" readonly=true value=link aria-label="Invite link" />
                                <Button size=ButtonSize::Sm variant=ButtonVariant::Outline on:click=move |_| copy_with_toast(copy.clone(), "The invite link was copied to your clipboard.")>
                                    <Icon icon=IconName::Link size=IconSize::Xs />
                                    "Copy"
                                </Button>
                                {c.email_sent.then(|| view! { <span class="pl-text pl-text--xs pl-collab-muted">"Emailed"</span> })}
                            </div>
                        }
                    }
                </For>
            </div>
        </Show>
    }
}

/// Create invites for every address in `emails`; returns the created ones.
async fn send_invites(
    workspace_id: String,
    emails: Vec<String>,
    role: String,
) -> (Vec<CreatedInvite>, Vec<String>) {
    let mut ok = Vec::new();
    let mut failed = Vec::new();
    for email in emails {
        match fetch::<CreatedInvite>(
            q::CREATE_INVITE,
            "createWorkspaceInvite",
            json!({ "input": { "workspaceId": workspace_id, "email": email, "role": role, "requestId": request_id() } }),
        )
        .await
        {
            Ok(c) => ok.push(c),
            Err(e) => failed.push(format!("{email}: {e}")),
        }
    }
    (ok, failed)
}

#[component]
fn InviteForm(
    created: RwSignal<Vec<CreatedInvite>>,
    #[prop(into, optional)] on_sent: Option<Callback<()>>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let cs = expect_context::<CollabState>();
    let emails = RwSignal::new(String::new());
    let role = RwSignal::new("MEMBER".to_owned());
    let busy = RwSignal::new(false);
    let send = move || {
        let list = split_emails(&emails.get_untracked());
        let Some(ws) = g.workspace_id() else { return };
        if list.is_empty() {
            return;
        }
        let toasts = use_toasts();
        busy.set(true);
        let r = role.get_untracked();
        spawn_local(async move {
            let (ok, failed) = send_invites(ws, list, r).await;
            busy.set(false);
            if !ok.is_empty() {
                emails.set(String::new());
                created.update(|c| {
                    let mut ok = ok;
                    ok.append(c);
                    *c = ok;
                });
                if let Some(cb) = on_sent {
                    cb.run(());
                }
            }
            if !failed.is_empty() {
                toasts.error("Some invites weren't sent", failed.join("\n"));
            }
        });
    };
    view! {
        <div class="pl-flex-col" style="gap:var(--spacing-3)">
            <Textarea value=emails placeholder="name@company.com, name@company.com, …" rows=2 />
            <div class="pl-collab-row">
                <label class="pl-collab-label" for="invite-role">"Role"</label>
                <select id="invite-role" class="pl-collab-select" on:change=move |ev| role.set(event_target_value(&ev))>
                    <Show when=move || cs.role.get() == "OWNER" || cs.role.get() == "ADMIN">
                        <option value="ADMIN">"Admin"</option>
                    </Show>
                    <option value="MEMBER" selected=true>"Member"</option>
                    <option value="GUEST">"Guest"</option>
                </select>
                <div class="pl-flex-1"></div>
                <Button
                    palette=Palette::Teal
                    size=ButtonSize::Sm
                    loading=busy
                    disabled=Signal::derive(move || split_emails(&emails.get()).is_empty())
                    on:click=move |_| send()
                >
                    "Invite"
                </Button>
            </div>
        </div>
    }
}

#[component]
fn InviteSection(data: AdminData) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let cs = expect_context::<CollabState>();
    let created = RwSignal::new(Vec::<CreatedInvite>::new());
    let revoke = move |inv: Invite| {
        let toasts = use_toasts();
        let before = data.invites.get_untracked();
        data.invites.update(|all| all.retain(|i| i.id != inv.id));
        spawn_local(async move {
            let r = fetch::<serde_json::Value>(
                q::REVOKE_INVITE,
                "revokeWorkspaceInvite",
                json!({ "input": { "id": inv.id, "requestId": request_id() } }),
            )
            .await;
            if let Err(e) = r {
                data.invites.set(before);
                toasts.error("Couldn't revoke the invite", e);
            }
        });
    };
    view! {
        <Section title="Invite people" hint="No email server is needed: copy the link and send it yourself. If SMTP is configured, Planio also emails it.">
            <InviteForm created=created on_sent=Callback::new(move |_| cs.members_rev.update(|n| *n += 1)) />
            <InviteLinks created=created />
            <h4 class="pl-collab-subtitle">"Pending invites"</h4>
            <Show
                when=move || !data.invites.with(Vec::is_empty)
                fallback=|| view! { <p class="pl-text pl-text--sm pl-collab-muted">"No pending invites."</p> }
            >
                <div class="pl-collab-table" data-testid="PendingInvites">
                    <For each=move || data.invites.get() key=|i| i.id.clone() let:inv>
                        {
                            let i = StoredValue::new(inv.clone());
                            view! {
                                <div class="pl-collab-table__row">
                                    <Icon icon=IconName::MailOutline size=IconSize::Sm color="fg.muted" />
                                    <span class="pl-text pl-text--sm pl-flex-1 pl-truncate">{inv.email.clone()}</span>
                                    <span class="pl-collab-role">{role_label(&inv.role)}</span>
                                    <span class="pl-text pl-text--xs pl-collab-muted">
                                        {move || {
                                            let expired = i.with_value(|i| i.status == "EXPIRED");
                                            if expired { "Expired".to_owned() } else { format!("Expires {}", short_date(&Some(i.with_value(|i| i.expires_at.clone())), "")) }
                                        }}
                                    </span>
                                    <span class="pl-text pl-text--xs pl-collab-muted">
                                        {format!("by {}", untrack(|| super::common::person_name(g, &inv.invited_by)))}
                                    </span>
                                    <Button size=ButtonSize::Xs variant=ButtonVariant::Outline on:click=move |_| revoke(i.get_value())>
                                        "Revoke"
                                    </Button>
                                </div>
                            }
                        }
                    </For>
                </div>
            </Show>
        </Section>
    }
}

#[component]
fn LeaveSection() -> impl IntoView {
    let cm = expect_context::<super::CollabModals>();
    view! {
        <Section title="Leave workspace" hint="You'll lose access to this workspace. Your assigned tasks here become unassigned. The last owner can't leave.">
            <div>
                <Button size=ButtonSize::Sm variant=ButtonVariant::Outline on:click=move |_| cm.leave.set(true)>
                    "Remove me from this workspace"
                </Button>
            </div>
        </Section>
    }
}

#[component]
fn DeleteSection() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let open = RwSignal::new(false);
    let typed = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let confirm = move || {
        let Some(ws) = g.workspace_id() else { return };
        let toasts = use_toasts();
        busy.set(true);
        let name = typed.get_untracked();
        spawn_local(async move {
            let r = fetch::<DeletedWorkspace>(
                q::DELETE_WORKSPACE,
                "deleteWorkspace",
                json!({ "input": { "workspaceId": ws, "confirmName": name, "requestId": request_id() } }),
            )
            .await;
            busy.set(false);
            match r {
                Ok(_) => {
                    let next = g
                        .workspaces
                        .get_untracked()
                        .into_iter()
                        .find(|w| w.id != ws)
                        .map(|w| w.id)
                        .unwrap_or_default();
                    switch_workspace(&next, "/");
                }
                Err(e) => {
                    toasts.error("Couldn't delete the workspace", e);
                }
            }
        });
    };
    view! {
        <Section title="Delete workspace" hint="Everyone loses access at once. Owners can restore it for 30 days from this page in another workspace.">
            <div>
                <Button size=ButtonSize::Sm palette=Palette::Red variant=ButtonVariant::Outline on:click=move |_| open.set(true)>
                    "Delete this workspace"
                </Button>
            </div>
            <Dialog open=open size="sm">
                <DialogHeader>"Delete workspace?"</DialogHeader>
                <DialogCloseButton />
                <DialogBody>
                    <p class="pl-text pl-text--sm">
                        {move || format!("Type \u{201c}{}\u{201d} to confirm.", g.workspace_name())}
                    </p>
                    <Input value=typed placeholder="Workspace name" style="margin-top:var(--spacing-3)" />
                </DialogBody>
                <DialogFooter>
                    <Button variant=ButtonVariant::Ghost on:click=move |_| open.set(false)>"Cancel"</Button>
                    <Button
                        palette=Palette::Red
                        loading=busy
                        disabled=Signal::derive(move || typed.get().trim() != g.workspace_name().trim())
                        on:click=move |_| confirm()
                    >
                        "Delete workspace"
                    </Button>
                </DialogFooter>
            </Dialog>
        </Section>
    }
}

#[component]
fn DeletedWorkspacesSection() -> impl IntoView {
    let list = RwSignal::new(Vec::<DeletedWorkspace>::new());
    Effect::new(move |_| {
        spawn_local(async move {
            if let Ok(l) = fetch::<Vec<DeletedWorkspace>>(
                q::DELETED_WORKSPACES,
                "deletedWorkspaces",
                json!({}),
            )
            .await
            {
                list.set(l);
            }
        });
    });
    let restore = move |d: DeletedWorkspace| {
        spawn_local(async move {
            let r = mutate::<serde_json::Value>(
                q::RESTORE_WORKSPACE,
                "restoreWorkspace",
                json!({ "input": { "workspaceId": d.id, "requestId": request_id() } }),
                "Couldn't restore the workspace",
            )
            .await;
            if r.is_some() {
                switch_workspace(&d.id, &format!("/workspaces/{}/overview", d.id));
            }
        });
    };
    view! {
        <Show when=move || !list.with(Vec::is_empty)>
            <Section title="Deleted workspaces" hint="Workspaces you owned that can still be restored.">
                <div class="pl-collab-table">
                    <For each=move || list.get() key=|d| d.id.clone() let:d>
                        {
                            let dd = StoredValue::new(d.clone());
                            view! {
                                <div class="pl-collab-table__row">
                                    <Icon icon=IconName::Group size=IconSize::Sm color="fg.muted" />
                                    <span class="pl-text pl-text--sm pl-flex-1">{d.name.clone()}</span>
                                    <span class="pl-text pl-text--xs pl-collab-muted">
                                        {format!("Restorable until {}", short_date(&Some(d.restore_until.clone()), ""))}
                                    </span>
                                    <Button size=ButtonSize::Xs variant=ButtonVariant::Outline on:click=move |_| restore(dd.get_value())>
                                        "Restore"
                                    </Button>
                                </div>
                            }
                        }
                    </For>
                </div>
            </Section>
        </Show>
    }
}

/// `/admin`: workspace usage plus [`WorkspaceAdminSettings`] (admins only).
#[component]
pub fn AdminConsolePage() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let cs = expect_context::<CollabState>();
    let usage = RwSignal::new(None::<Usage>);
    Effect::new(move |_| {
        let role = cs.role.get();
        cs.members_rev.track();
        if let Some(ws) = g.workspace_id()
            && is_admin(&role)
        {
            spawn_local(async move {
                if let Ok(u) = fetch::<Usage>(
                    q::WORKSPACE_USAGE,
                    "workspaceUsage",
                    json!({ "workspaceId": ws }),
                )
                .await
                {
                    usage.set(Some(u));
                }
            });
        }
    });
    let title = Signal::derive(move || format!("Admin Console · {}", g.workspace_name()));
    view! {
        <leptos_meta::Title text=move || format!("Admin Console - {} | Planio", g.workspace_name()) />
        <CollabPage title=title icon=IconName::Customize testid="AdminConsole">
            {move || {
                let role = cs.role.get();
                if role.is_empty() {
                    view! { <div class="pl-collab-loading"><Spinner /></div> }.into_any()
                } else if !is_admin(&role) {
                    view! {
                        <Empty icon=IconName::LockAlt text="Only workspace owners and admins can open the Admin Console.">
                            <a class="pl-text-link" href="/">"Go to Home"</a>
                        </Empty>
                    }
                        .into_any()
                } else {
                    // Tabs: overview (usage + members), security, audit log.
                    let tab = leptos_router::hooks::use_query_map()
                        .with(|q| q.get("tab"))
                        .unwrap_or_default();
                    let tab_link = |key: &'static str, label: &'static str, current: &str| {
                        let href = if key.is_empty() { "/admin".to_owned() } else { format!("/admin?tab={key}") };
                        view! {
                            <a class="pl-sec-tab" href=href aria-current=(current == key).then_some("page")>{label}</a>
                        }
                    };
                    view! {
                        <div class="pl-collab-body">
                            <nav class="pl-sec-tabs" aria-label="Admin Console">
                                {tab_link("", "Overview", &tab)}
                                {tab_link("security", "Security", &tab)}
                                {tab_link("audit", "Audit log", &tab)}
                            </nav>
                            {match tab.as_str() {
                                "security" => view! { <crate::features::security::AdminSecurityPanel /> }.into_any(),
                                "audit" => view! { <crate::features::security::AuditLogPanel /> }.into_any(),
                                _ => view! {
                                    <UsageTiles usage=usage />
                                    <WorkspaceAdminSettings />
                                }.into_any(),
                            }}
                        </div>
                    }
                        .into_any()
                }
            }}
        </CollabPage>
    }
}

#[component]
fn UsageTiles(usage: RwSignal<Option<Usage>>) -> impl IntoView {
    let tile = move |label: &'static str, f: fn(&Usage) -> String| {
        view! {
            <div class="pl-collab-tile">
                <span class="pl-collab-tile__value">{move || usage.with(|u| u.as_ref().map(f).unwrap_or_else(|| "–".into()))}</span>
                <span class="pl-collab-tile__label">{label}</span>
            </div>
        }
    };
    view! {
        <section class="pl-collab-tiles" aria-label="Usage" data-testid="UsageTiles">
            {tile("Members", |u| (u.owners + u.admins + u.members + u.guests).to_string())}
            {tile("Owners / admins", |u| format!("{} / {}", u.owners, u.admins))}
            {tile("Guests", |u| u.guests.to_string())}
            {tile("Pending invites", |u| u.pending_invites.to_string())}
            {tile("Projects", |u| u.projects.to_string())}
            {tile("Tasks done", |u| format!("{} / {}", u.completed_tasks, u.tasks))}
            {tile("Overdue tasks", |u| u.overdue_tasks.to_string())}
            {tile("Portfolios", |u| u.portfolios.to_string())}
            {tile("Goals", |u| u.goals.to_string())}
            {tile("Messages", |u| u.messages.to_string())}
            {tile("Created", |u| short_date(&u.created_at, "–"))}
        </section>
    }
}

/// The invite dialog (sidebar "Invite teammates", header "+ → Invite", …).
#[component]
pub fn InviteDialog(open: RwSignal<bool>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let cs = expect_context::<CollabState>();
    let created = RwSignal::new(Vec::<CreatedInvite>::new());
    Effect::new(move |_| {
        if !open.get() {
            created.set(Vec::new());
        }
    });
    view! {
        <Dialog open=open size="lg">
            <DialogHeader>{move || format!("Invite people to {}", g.workspace_name())}</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <div class="pl-flex-col" style="gap:var(--spacing-4)" data-testid="InviteDialog">
                    {move || {
                        let role = cs.role.get();
                        if is_admin(&role) {
                            view! {
                                <p class="pl-text pl-text--sm">
                                    "Each invite creates a link for that email address. Members can create projects and work; guests can only view, comment and reply."
                                </p>
                                <InviteForm created=created on_sent=Callback::new(move |_| cs.members_rev.update(|n| *n += 1)) />
                                <InviteLinks created=created />
                            }
                                .into_any()
                        } else if role.is_empty() {
                            view! { <Spinner /> }.into_any()
                        } else {
                            view! {
                                <p class="pl-text pl-text--sm">
                                    "Only workspace owners and admins can invite people. Ask one of them to invite your teammates."
                                </p>
                            }
                                .into_any()
                        }
                    }}
                </div>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Ghost on:click=move |_| open.set(false)>"Done"</Button>
            </DialogFooter>
        </Dialog>
    }
}

/// "Create New Workspace" (account menu): creates it and switches to it.
#[component]
pub fn CreateWorkspaceDialog(open: RwSignal<bool>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let name = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let create = move || {
        let n = name.get_untracked().trim().to_owned();
        let Some(me) = g.me_id() else { return };
        if n.is_empty() {
            return;
        }
        busy.set(true);
        spawn_local(async move {
            #[derive(serde::Deserialize)]
            struct Created {
                id: String,
            }
            let r = mutate::<Created>(
                q::CREATE_WORKSPACE,
                "createWorkspace",
                json!({ "input": { "name": n, "createdBy": me, "requestId": request_id() } }),
                "Couldn't create the workspace",
            )
            .await;
            busy.set(false);
            if let Some(c) = r {
                switch_workspace(&c.id, &format!("/workspaces/{}/overview", c.id));
            }
        });
    };
    view! {
        <Dialog open=open size="sm">
            <DialogHeader>"Create a new workspace"</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <form
                    class="pl-flex-col"
                    style="gap:var(--spacing-2)"
                    on:submit=move |ev| {
                        ev.prevent_default();
                        create();
                    }
                >
                    <label class="pl-collab-label" for="new-ws-name">"Workspace name"</label>
                    <Input id="new-ws-name" value=name placeholder="e.g. Acme Inc." />
                    <p class="pl-text pl-text--xs pl-collab-muted">"You'll be its owner and can invite people right away."</p>
                </form>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Ghost on:click=move |_| open.set(false)>"Cancel"</Button>
                <Button
                    palette=Palette::Teal
                    loading=busy
                    disabled=Signal::derive(move || name.get().trim().is_empty())
                    on:click=move |_| create()
                >
                    "Create workspace"
                </Button>
            </DialogFooter>
        </Dialog>
    }
}

/// "Remove me from this Workspace" (account menu / settings).
#[component]
pub fn LeaveWorkspaceDialog(open: RwSignal<bool>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let busy = RwSignal::new(false);
    let leave = move || {
        let Some(ws) = g.workspace_id() else { return };
        busy.set(true);
        spawn_local(async move {
            let r = mutate::<serde_json::Value>(
                q::LEAVE_WORKSPACE,
                "leaveWorkspace",
                json!({ "input": { "workspaceId": ws, "requestId": request_id() } }),
                "Couldn't leave the workspace",
            )
            .await;
            busy.set(false);
            if r.is_some() {
                let next = g
                    .workspaces
                    .get_untracked()
                    .into_iter()
                    .find(|w| w.id != ws)
                    .map(|w| w.id)
                    .unwrap_or_default();
                switch_workspace(&next, "/");
            }
        });
    };
    view! {
        <Dialog open=open size="sm">
            <DialogHeader>{move || format!("Leave {}?", g.workspace_name())}</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <p class="pl-text pl-text--sm">
                    "You'll lose access to its projects, messages, portfolios and goals. Tasks assigned to you here become unassigned. An admin can invite you back."
                </p>
                <Show when=move || g.workspaces.with(|w| w.len() <= 1)>
                    <p class="pl-text pl-text--sm pl-collab-warning">"This is your only workspace: create another one first."</p>
                </Show>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Ghost on:click=move |_| open.set(false)>"Cancel"</Button>
                <Button
                    palette=Palette::Red
                    loading=busy
                    disabled=Signal::derive(move || g.workspaces.with(|w| w.len() <= 1))
                    on:click=move |_| leave()
                >
                    "Leave workspace"
                </Button>
            </DialogFooter>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emails_and_roles() {
        assert_eq!(
            split_emails("a@x.io, b@x.io\nc@x.io;  "),
            vec!["a@x.io", "b@x.io", "c@x.io"]
        );
        assert_eq!(assignable("ADMIN", "OWNER"), Vec::<&str>::new());
        assert_eq!(
            assignable("ADMIN", "MEMBER"),
            vec!["ADMIN", "MEMBER", "GUEST"]
        );
        assert_eq!(assignable("OWNER", "OWNER").len(), 4);
        assert!(assignable("MEMBER", "GUEST").is_empty());
    }
}
