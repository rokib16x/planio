//! Project dialogs: project details, share and create.

use std::time::Duration;

use leptos::{
    leptos_dom::helpers::{TimeoutHandle, set_timeout_with_handle},
    prelude::*,
    task::spawn_local,
};
use leptos_router::hooks::use_navigate;

use super::{
    commands::{
        ProjectPatch, add_project_members, copy_project_link, create_project, remove_project_owner,
        set_project_owner, update_project,
    },
    components::{ColorPicker, IconPicker},
    due_date::ProjectDueDate,
};
use crate::{
    api::handle_error,
    components::{
        layout::use_modals,
        ui::{
            Avatar, AvatarSize, Button, ButtonSize, ButtonVariant, Dialog, DialogBody,
            DialogCloseButton, DialogFooter, DialogHeader, Field, Icon, IconName, IconSize, Input,
            Menu, MenuItem, MenuTrigger, Palette, Placement, Separator, Tab, TabList, Tabs,
            Textarea, description_field::DescriptionField, token, use_toasts,
        },
    },
    features::teammate::{AvatarGroup, TeammateAvatar, TeammatePicker},
    state::global::{GlobalState, Person},
};

/// The share dialog's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareTab {
    Share,
    Members,
}

/// A text input that saves `on_save` 500ms after typing stops and on blur.
#[component]
pub fn DebouncedInput(
    #[prop(into)] value: Signal<String>,
    #[prop(into)] on_save: Callback<String>,
    #[prop(into, optional)] placeholder: String,
    #[prop(into, optional)] class: String,
    #[prop(optional)] autofocus: bool,
    #[prop(into, optional)] aria_label: String,
) -> impl IntoView {
    let text = RwSignal::new(value.get_untracked());
    let focused = RwSignal::new(false);
    let timer = StoredValue::new(None::<TimeoutHandle>);
    Effect::new(move |_| {
        let v = value.get();
        if !focused.get_untracked() {
            text.set(v);
        }
    });
    // `blur` also fires while the input is being removed (dialog closing), when the
    // owner may already be disposed: use the `try_` accessors.
    let flush = move || {
        if let Some(Some(h)) = timer.try_get_value() {
            h.clear();
        }
        timer.try_set_value(None);
        let (Some(t), Some(v)) = (text.try_get_untracked(), value.try_get_untracked()) else {
            return;
        };
        if t != v {
            on_save.run(t);
        }
    };
    let input_ref = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        if autofocus && let Some(el) = input_ref.get() {
            let _ = el.focus();
        }
    });
    view! {
        <input
            node_ref=input_ref
            class=crate::components::ui::cx(["pl-input pl-input--md", &class])
            placeholder=placeholder
            aria-label=aria_label
            prop:value=move || text.get()
            on:focus=move |_| focused.set(true)
            on:input=move |ev| {
                text.set(event_target_value(&ev));
                if let Some(h) = timer.get_value() {
                    h.clear();
                }
                if let Ok(h) = set_timeout_with_handle(flush, Duration::from_millis(500)) {
                    timer.set_value(Some(h));
                }
            }
            on:keydown=move |ev| {
                if ev.key() == "Enter" {
                    flush();
                }
            }
            on:blur=move |_| {
                focused.try_set(false);
                flush();
            }
        />
    }
}

/// Description title: borderless input ("How we'll collaborate").
#[component]
pub fn DescriptionTitleInput(
    #[prop(into)] project_id: Signal<String>,
    #[prop(optional)] large: bool,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let value = Signal::derive(move || {
        g.projects
            .with(&project_id.get(), |p| {
                p.map(|p| p.description_title.clone())
            })
            .unwrap_or_default()
    });
    view! {
        <DebouncedInput
            value=value
            on_save=Callback::new(move |t: String| {
                update_project(g, &project_id.get_untracked(), ProjectPatch { description_title: Some(t), ..Default::default() })
            })
            placeholder="How we'll collaborate"
            aria_label="Description title"
            class=if large { "pl-description-title pl-description-title--lg" } else { "pl-description-title" }
        />
    }
}

/// The project description (plain-text stand-in for the editor; see `DescriptionField`).
#[component]
pub fn ProjectDescription(
    #[prop(into)] project_id: Signal<String>,
    #[prop(optional)] min_height: Option<u32>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let value = Signal::derive(move || {
        g.projects
            .with(&project_id.get(), |p| p.map(|p| p.description.clone()))
            .unwrap_or_default()
    });
    view! {
        <DescriptionField
            value=value
            on_change=Callback::new(move |doc| {
                update_project(g, &project_id.get_untracked(), ProjectPatch { description: Some(doc), ..Default::default() })
            })
            placeholder="Write project details..."
            min_height=min_height.unwrap_or(80)
        />
    }
}

/// Project owner: avatar + owner name ("No Owner"); click to pick an owner, ✕ to remove.
#[component]
pub fn ProjectOwner(#[prop(into)] project_id: Signal<String>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let editing = RwSignal::new(false);
    let query = RwSignal::new(String::new());
    let owner = Signal::derive(move || {
        g.project_teammates(&project_id.get())
            .into_iter()
            .find(|pt| pt.is_owner)
    });
    let owner_person = move || owner.get().and_then(|o| g.person(&o.teammate_id));
    view! {
        <div
            class="pl-owner-button"
            data-focused=move || editing.get().then_some("")
            role="button"
            tabindex="0"
            on:click=move |_| editing.set(true)
        >
            <TeammateAvatar
                teammate_id=Signal::derive(move || owner.get().map(|o| o.teammate_id).unwrap_or_default())
                size=AvatarSize::Xs
                show_profile=false
            />
            {move || {
                if editing.get() {
                    view! {
                        <TeammatePicker
                            query=query
                            placeholder="Name or email"
                            unstyled=true
                            autofocus=true
                            on_select=Callback::new(move |p: Person| {
                                set_project_owner(g, &project_id.get_untracked(), p.id);
                                editing.set(false);
                            })
                            on_escape=Callback::new(move |_| editing.set(false))
                            on_blur=Callback::new(move |_| editing.set(false))
                        />
                    }
                        .into_any()
                } else {
                    match owner_person() {
                        Some(p) => {
                            view! {
                                <span class="pl-text pl-text--sm">{p.name}</span>
                                <span
                                    class="pl-owner-button__clear pl-clickable-light"
                                    role="button"
                                    aria-label="Remove owner"
                                    on:click=move |ev| {
                                        ev.stop_propagation();
                                        if let Some(o) = owner.get_untracked() {
                                            remove_project_owner(g, &project_id.get_untracked(), o.id);
                                        }
                                    }
                                >
                                    <Icon icon=IconName::X size=IconSize::Sm color="fg.muted" />
                                </span>
                            }
                                .into_any()
                        }
                        None => view! { <span class="pl-text pl-text--sm" style="color:var(--fg-muted)">"No Owner"</span> }.into_any(),
                    }
                }
            }}
        </div>
    }
}

/// "Project details" dialog: name, owner, due date, description.
#[component]
pub fn ProjectDetailModal() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let modals = use_modals();
    let open = RwSignal::new(false);
    // Keep `open` and the modal state in sync without feedback loops (signals
    // notify on every `set`, so only write on change).
    Effect::new(move |_| {
        let want = modals.project_detail.with(Option::is_some);
        if open.get_untracked() != want {
            open.set(want);
        }
    });
    Effect::new(move |_| {
        if !open.get() && modals.project_detail.with_untracked(Option::is_some) {
            modals.project_detail.set(None);
        }
    });
    let project_id = Signal::derive(move || modals.project_detail.get().unwrap_or_default());
    let name = Signal::derive(move || {
        g.projects
            .with(&project_id.get(), |p| p.map(|p| p.name.clone()))
            .unwrap_or_default()
    });
    view! {
        <Dialog open=open size="lg">
            <DialogHeader>"Project details"</DialogHeader>
            <DialogCloseButton />
            <Separator />
            <DialogBody>
                <div class="pl-project-details">
                    <div class="pl-flex-col">
                        <label class="pl-detail-label">"Name"</label>
                        <DebouncedInput
                            value=name
                            autofocus=true
                            aria_label="Project name"
                            on_save=Callback::new(move |v: String| {
                                if !v.trim().is_empty() {
                                    update_project(g, &project_id.get_untracked(), ProjectPatch { name: Some(v), ..Default::default() })
                                }
                            })
                        />
                        <div class="pl-flex" style="margin-top:var(--spacing-4)">
                            <div class="pl-flex-col pl-flex-1">
                                <label class="pl-detail-label">"Owner"</label>
                                <ProjectOwner project_id=project_id />
                            </div>
                            <div class="pl-flex-col pl-flex-1">
                                <label class="pl-detail-label">"Due date"</label>
                                <ProjectDueDate project_id=project_id />
                            </div>
                        </div>
                    </div>
                    <Separator />
                    <div class="pl-flex-col">
                        <DescriptionTitleInput project_id=project_id />
                        <ProjectDescription project_id=project_id min_height=150 />
                    </div>
                </div>
            </DialogBody>
        </Dialog>
    }
}

/// Permission menu ("Can edit" / "Can comment"; local only, not saved).
#[component]
pub fn PermissionMenu() -> impl IntoView {
    let status = RwSignal::new(1u8);
    let items: [(u8, &'static str, &'static str); 2] = [
        (
            1,
            "Can edit",
            "The team can add, edit, and delete anything in the project.",
        ),
        (
            2,
            "Can comment",
            "The team can comment, but can't edit anything in the project.",
        ),
    ];
    view! {
        <Menu placement=Placement::BottomStart content_style="max-width:250px">
            <MenuTrigger slot>
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs class="pl-text--medium">
                    {move || items.iter().find(|i| i.0 == status.get()).map(|i| i.1).unwrap_or_default()}
                    <Icon icon=IconName::ChevronDown size=IconSize::Sm />
                </Button>
            </MenuTrigger>
            {items
                .into_iter()
                .map(|(v, text, sub)| {
                    view! {
                        <MenuItem on_select=move || status.set(v) class="pl-permission-item">
                            <span class="pl-flex-col pl-flex-1">
                                <span class="pl-text--medium">{text}</span>
                                <span class="pl-text pl-text--xs" style="color:var(--fg-muted)">{sub}</span>
                            </span>
                            <Show when=move || status.get() == v>
                                <Icon icon=IconName::Check size=IconSize::Sm />
                            </Show>
                        </MenuItem>
                    }
                })
                .collect_view()}
        </Menu>
    }
}

/// "Share <project>" dialog with Share / Members tabs.
#[component]
pub fn ShareProjectModal() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let modals = use_modals();
    let toasts = use_toasts();
    let open = RwSignal::new(false);
    let invited = RwSignal::new(Vec::<Person>::new());
    let sending = RwSignal::new(false);
    // Keep `open` and the modal state in sync without feedback loops (signals
    // notify on every `set`, so only write on change).
    Effect::new(move |_| {
        let want = modals.share_project.with(Option::is_some);
        if open.get_untracked() != want {
            open.set(want);
        }
    });
    Effect::new(move |_| {
        if !open.get() && modals.share_project.with_untracked(Option::is_some) {
            modals.share_project.set(None);
            invited.update(Vec::clear);
        }
    });
    let project_id = Signal::derive(move || {
        modals
            .share_project
            .get()
            .map(|(id, _)| id)
            .unwrap_or_default()
    });
    let tab = Signal::derive(move || {
        match modals.share_project.get().map(|(_, t)| t) {
            Some(ShareTab::Members) => "members",
            _ => "share",
        }
        .to_owned()
    });
    let set_tab = move |t: ShareTab| {
        modals.share_project.update(|s| {
            if let Some(s) = s {
                s.1 = t;
            }
        })
    };
    let name = move || {
        g.projects
            .with(&project_id.get(), |p| p.map(|p| p.name.clone()))
            .unwrap_or_default()
    };
    let member_ids = Signal::derive(move || g.project_teammate_ids(&project_id.get()));
    let send = move || {
        let ids: Vec<String> = invited.get_untracked().into_iter().map(|p| p.id).collect();
        let pid = project_id.get_untracked();
        sending.set(true);
        spawn_local(async move {
            match add_project_members(g, pid, ids).await {
                Ok(n) => {
                    if n > 0 {
                        toasts.success(
                            "",
                            format!(
                                "{n} member{} added to the project.",
                                if n == 1 { "" } else { "s" }
                            ),
                        );
                    }
                    open.set(false);
                }
                Err(e) => {
                    let e = handle_error(e);
                    toasts.error("Couldn't share the project", e.to_string());
                }
            }
            sending.set(false);
        });
    };

    view! {
        <Dialog open=open size="lg">
            <DialogHeader>{move || format!("Share {}", name())}</DialogHeader>
            <DialogCloseButton />
            <div class="pl-share-modal">
                <Tabs
                    value=tab
                    on_change=Callback::new(move |t: String| set_tab(if t == "members" { ShareTab::Members } else { ShareTab::Share }))
                >
                    <div class="pl-share-modal__tabs">
                        <TabList>
                            <Tab value="share">"Share"</Tab>
                            <Tab value="members">"Members"</Tab>
                        </TabList>
                    </div>
                </Tabs>
                <div class="pl-share-modal__body">
                    {move || {
                        if tab.get() == "members" {
                            view! { <ShareMembers project_id=project_id member_ids=member_ids on_share=Callback::new(move |_| set_tab(ShareTab::Share)) /> }
                                .into_any()
                        } else {
                            view! { <ShareInvite project_id=project_id member_ids=member_ids invited=invited on_members=Callback::new(move |_| set_tab(ShareTab::Members)) /> }
                                .into_any()
                        }
                    }}
                </div>
            </div>
            <Separator />
            <DialogFooter>
                {move || {
                    if tab.get() == "share" && invited.with(|i| !i.is_empty()) {
                        view! {
                            <Button palette=Palette::Teal size=ButtonSize::Sm loading=sending class="pl-mr-auto" on:click=move |_| send()>
                                "Send"
                            </Button>
                        }
                            .into_any()
                    } else {
                        view! {
                            <Button
                                variant=ButtonVariant::Outline
                                size=ButtonSize::Xs
                                on:click=move |_| copy_project_link(&project_id.get_untracked())
                            >
                                <Icon icon=IconName::Link color="fg.muted" />
                                "Copy project link"
                            </Button>
                        }
                            .into_any()
                    }
                }}
            </DialogFooter>
        </Dialog>
    }
}

#[component]
fn ShareInvite(
    project_id: Signal<String>,
    member_ids: Signal<Vec<String>>,
    invited: RwSignal<Vec<Person>>,
    on_members: Callback<()>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let query = RwSignal::new(String::new());
    let exclude = Signal::derive(move || {
        let mut ids = member_ids.get();
        ids.extend(invited.get().into_iter().map(|p| p.id));
        ids
    });
    let add = Callback::new(move |p: Person| {
        invited.update(|v| {
            if !v.iter().any(|x| x.id == p.id) {
                v.push(p);
            }
        })
    });
    let members_text = move || {
        let ids = member_ids.get();
        let first = ids
            .first()
            .and_then(|id| g.person(id))
            .map(|p| p.name)
            .unwrap_or_default();
        if ids.len() > 2 {
            format!("{first} and {} others", ids.len() - 1)
        } else {
            first
        }
    };
    let _ = project_id;
    view! {
        <div class="pl-share-modal__stack">
            <h5 class="pl-heading pl-heading--sm">"Invite with email"</h5>
            {move || {
                if invited.with(Vec::is_empty) {
                    view! {
                        <TeammatePicker query=query on_select=add exclude=exclude placeholder="Add project members by name or email..." autofocus=true />
                        <div class="pl-flex pl-items-center">
                            <AvatarGroup>
                                {move || {
                                    member_ids
                                        .get()
                                        .into_iter()
                                        .take(3)
                                        .map(|id| view! { <TeammateAvatar teammate_id=id size=AvatarSize::Xs /> })
                                        .collect_view()
                                }}
                            </AvatarGroup>
                            <span class="pl-text pl-text--xs pl-text--medium" style="margin-left:var(--spacing-2)">
                                {members_text}
                            </span>
                            <button type="button" class="pl-text-link pl-text--xs pl-text--medium pl-ml-auto" on:click=move |_| on_members.run(())>
                                "View all members"
                            </button>
                        </div>
                    }
                        .into_any()
                } else {
                    view! {
                        <div class="pl-chip-box">
                            <div class="pl-chip-box__chips">
                                <For each=move || invited.get() key=|p| p.id.clone() let:p>
                                    {
                                        let pid = p.id.clone();
                                        view! {
                                            <span class="pl-chip">
                                                <Avatar name=p.name.clone() src=p.image.clone() size=AvatarSize::Xs2 />
                                                <span class="pl-text pl-text--xs">{p.name.clone()}</span>
                                                <button
                                                    type="button"
                                                    class="pl-chip__remove"
                                                    aria-label="Remove"
                                                    on:click=move |_| invited.update(|v| v.retain(|x| x.id != pid))
                                                >
                                                    <Icon icon=IconName::X size=IconSize::Xs />
                                                </button>
                                            </span>
                                        }
                                    }
                                </For>
                                <TeammatePicker query=query on_select=add exclude=exclude unstyled=true autofocus=true />
                            </div>
                            <PermissionMenu />
                        </div>
                        <Textarea placeholder="Add message (optional)" class="pl-share-modal__message" />
                    }
                        .into_any()
                }
            }}
        </div>
    }
}

#[component]
fn ShareMembers(
    project_id: Signal<String>,
    member_ids: Signal<Vec<String>>,
    on_share: Callback<()>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    view! {
        <div class="pl-share-modal__stack pl-share-modal__stack--flush">
            <div class="pl-flex pl-items-center" style="padding:0 var(--spacing-6)">
                <h5 class="pl-heading pl-heading--sm">{move || format!("{} members", member_ids.with(Vec::len))}</h5>
                <button type="button" class="pl-text-link pl-text--xs pl-text--medium pl-ml-auto" on:click=move |_| on_share.run(())>
                    "Share project"
                </button>
            </div>
            <div class="pl-flex-col">
                <div class="pl-member-row">
                    <Avatar size=AvatarSize::Sm />
                    <span class="pl-text pl-text--xs pl-text--medium pl-flex-1">
                        {move || {
                            if g.projects.with(&project_id.get(), |p| p.is_some_and(|p| p.is_private)) {
                                "Only the members below and task collaborators".to_owned()
                            } else {
                                format!("Members of {} and task collaborators", g.workspace_name())
                            }
                        }}
                    </span>
                    <crate::features::planning::privacy::PrivacyMenu project_id=project_id />
                </div>
                <For each=move || member_ids.get() key=|id| id.clone() let:id>
                    {
                        let tid = StoredValue::new(id.clone());
                        let person = move || tid.with_value(|id| g.person(id)).unwrap_or_default();
                        view! {
                            <div class="pl-member-row pl-clickable">
                                <TeammateAvatar teammate_id=id.clone() size=AvatarSize::Sm />
                                <div class="pl-flex-col pl-flex-1">
                                    <span class="pl-text pl-text--xs pl-text--medium">{move || person().name}</span>
                                    <span class="pl-text pl-text--xs" style="color:var(--fg-muted)">{move || person().email}</span>
                                </div>
                                <crate::features::planning::privacy::MemberMenu project_id=project_id teammate_id=id.clone() />
                            </div>
                        }
                    }
                </For>
            </div>
        </div>
    }
}

/// "New project" dialog: name, color, icon and privacy; creates the project with
/// `createProject` and opens it.
#[component]
pub fn CreateProjectModal() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let modals = use_modals();
    let toasts = use_toasts();
    let navigate = use_navigate();
    let open = modals.create_project;
    let name = RwSignal::new(String::new());
    let color = RwSignal::new(String::new());
    let icon = RwSignal::new(String::new());
    let private = RwSignal::new(false);
    let submitted = RwSignal::new(false);
    let saving = RwSignal::new(false);
    Effect::new(move |_| {
        if open.get() {
            name.set(String::new());
            private.set(false);
            submitted.set(false);
            // Defaults: a random-ish color and the first icon.
            let colors = g.project_base_colors.ids();
            let n = colors.len().max(1);
            let pick = (js_now_ms() as usize / 1000) % n;
            color.set(colors.get(pick).cloned().unwrap_or_default());
            icon.set(g.project_icons.ids().into_iter().next().unwrap_or_default());
        }
    });
    let error = Signal::derive(move || {
        (submitted.get() && name.with(|n| n.trim().is_empty()))
            .then(|| "Project name is required".to_owned())
    });
    let preview_color = move || token(&g.base_color(&color.get()));
    let preview_icon = move || g.icon(&icon.get());
    let create = move || {
        submitted.set(true);
        if error.get_untracked().is_some() || saving.get_untracked() {
            return;
        }
        saving.set(true);
        let navigate = navigate.clone();
        spawn_local(async move {
            match create_project(
                g,
                name.get_untracked().trim().to_owned(),
                color.get_untracked(),
                icon.get_untracked(),
                private.get_untracked(),
            )
            .await
            {
                Ok(p) => {
                    open.set(false);
                    navigate(&format!("/projects/{}/list", p.id), Default::default());
                }
                Err(e) => {
                    let e = handle_error(e);
                    toasts.error("Couldn't create the project", e.to_string());
                }
            }
            saving.set(false);
        });
    };
    let create = StoredValue::new(create);
    let name_input = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        if let Some(el) = name_input.get() {
            leptos::leptos_dom::helpers::request_animation_frame(move || {
                let _ = el.focus();
            });
        }
    });
    view! {
        <Dialog open=open size="lg">
            <DialogHeader>"New project"</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <form
                    class="pl-create-project"
                    on:submit=move |ev| {
                        ev.prevent_default();
                        create.with_value(|c| c());
                    }
                >
                    <Field label="Project name" label_for="new-project-name" error=error>
                        <Input
                            id="new-project-name"
                            value=name
                            placeholder="e.g. Website launch"
                            invalid=Signal::derive(move || error.get().is_some())
                            node_ref=name_input
                            attr:maxlength="200"
                        />
                    </Field>
                    <div class="pl-create-project__appearance">
                        <div class="pl-create-project__preview" style=move || format!("background:{}", preview_color())>
                            {move || view! { <Icon icon=preview_icon() size=IconSize::Xl3 color="white" /> }}
                        </div>
                        <div class="pl-flex-col pl-flex-1" style="min-width:0">
                            <label class="pl-field__label">"Color"</label>
                            <ColorPicker value=color on_pick=Callback::new(move |c| color.set(c)) />
                            <label class="pl-field__label">"Icon"</label>
                            <IconPicker value=icon base_color_id=color on_pick=Callback::new(move |i| icon.set(i)) />
                        </div>
                    </div>
                    <fieldset class="pl-create-project__privacy">
                        <legend class="pl-field__label">"Privacy"</legend>
                        <label class="pl-radio">
                            <input type="radio" name="privacy" prop:checked=move || !private.get() on:change=move |_| private.set(false) />
                            <span>
                                <Icon icon=IconName::Group size=IconSize::Sm color="fg.muted" />
                                {move || format!("Public to {}", g.workspace_name())}
                            </span>
                        </label>
                        <label class="pl-radio">
                            <input type="radio" name="privacy" prop:checked=move || private.get() on:change=move |_| private.set(true) />
                            <span>
                                <Icon icon=IconName::LockAlt size=IconSize::Sm color="fg.muted" />
                                "Private to project members"
                            </span>
                        </label>
                    </fieldset>
                    <button type="submit" hidden=true></button>
                </form>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=move |_| open.set(false)>
                    "Cancel"
                </Button>
                <Button palette=Palette::Teal size=ButtonSize::Sm loading=saving on:click=move |_| create.with_value(|c| c())>
                    "Create project"
                </Button>
            </DialogFooter>
        </Dialog>
    }
}

fn js_now_ms() -> f64 {
    #[cfg(feature = "hydrate")]
    {
        js_sys::Date::now()
    }
    #[cfg(not(feature = "hydrate"))]
    {
        0.0
    }
}
