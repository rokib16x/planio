//! Task detail header: Mark complete, like, attach, add subtask, copy link, more
//! actions, close.

use leptos::prelude::*;

use super::{
    Ctx, Mode,
    attachments::{AttachMenu, upload_files},
    data::Cmd,
};
use crate::features::planning::{
    project_actions::use_planning_ui,
    task_actions::{Pick, TaskKindBadge, TaskPlanning, print_task, set_kind, use_task_planning},
};

/// The task's planning fields (kind, dates), shared by the header's parts.
#[derive(Clone, Copy)]
struct PlanningState(RwSignal<Option<TaskPlanning>>);

use crate::components::ui::{
    Button, ButtonSize, ButtonVariant, Icon, IconButton, IconName, Menu, MenuItem, MenuSeparator,
    MenuSub, MenuTrigger, Palette, Placement, Skeleton, Text, TextSize, Tooltip, TooltipSize,
};

#[component]
pub fn Header(#[prop(into)] loading: Signal<bool>) -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let version = RwSignal::new(0u32);
    let planning = use_task_planning(ctx.task_id, version);
    provide_context(PlanningState(planning));
    view! {
        <div class="pl-td-header">
            <Show
                when=move || !loading.get()
                fallback=|| {
                    view! {
                        <Skeleton style="height:28px;width:117px" />
                        <Skeleton style="height:28px;width:212px;margin-left:auto" />
                    }
                }
            >
                <div class="pl-td-header__left">
                    <Complete />
                    <TaskKindBadge planning=planning />
                </div>
                <div class="pl-td-header__right">
                    <Like />
                    <Attach />
                    <AddSubtask />
                    <CopyLink />
                    <crate::features::notify::task::TaskNotifyMenu task_id=ctx.task_id />
                    <MoreActions />
                </div>
            </Show>
            <IconButton label="Close button" variant=ButtonVariant::Ghost size=ButtonSize::Sm on:click=move |_| ctx.close.run(())>
                <Icon
                    icon=if ctx.mode.get_value() == Mode::Modal || ctx.expanded.get_untracked() { IconName::X } else { IconName::ArrowToRight }
                    color="fg.muted"
                />
            </IconButton>
        </div>
    }
}

/// "Mark complete" toggle.
#[component]
fn Complete() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let completed = move || {
        cmd.e
            .tasks
            .with(&ctx.task_id.get(), |t| t.is_some_and(|t| t.completed))
    };
    let planning = use_context::<PlanningState>().map(|p| p.0);
    // Approvals are completed by approving them.
    let approval = move || {
        planning.is_some_and(|p| p.with(|p| p.as_ref().is_some_and(|p| p.task_kind == "APPROVAL")))
    };
    view! {
        <Button
            variant=ButtonVariant::Outline
            size=ButtonSize::Xs
            palette=Palette::Teal
            class="pl-td-complete"
            attr:data-active=move || completed().then_some("")
            on:click=move |_| {
                let id = ctx.task_id.get_untracked();
                cmd.set_completed(&id, !completed());
            }
        >
            {move || {
                if completed() {
                    view! {
                        <Icon icon=IconName::CheckCircleFilled color="teal.400" class="pl-td-complete__icon" />
                        {move || if approval() { "Approved" } else { "Completed" }}
                    }
                        .into_any()
                } else {
                    view! {
                        <Icon icon=IconName::CheckCircle color="gray.500" class="pl-td-complete__icon" />
                        {move || if approval() { "Approve" } else { "Mark complete" }}
                    }
                        .into_any()
                }
            }}
        </Button>
    }
}

/// "You and Ann liked this".
pub fn likers_label(ids: &[String], me: &str, name_of: impl Fn(&str) -> String) -> String {
    let mut names: Vec<String> = Vec::new();
    if ids.iter().any(|i| i == me) {
        names.push("You".into());
    }
    names.extend(ids.iter().filter(|i| *i != me).map(|i| name_of(i)));
    let names = if names.len() > 2 {
        let mut n = names[..2].to_vec();
        n.push("others".into());
        n
    } else {
        names
    };
    format!("{} liked this", names.join(" and "))
}

/// Like button with its count.
#[component]
pub fn LikeButton(
    #[prop(into)] liker_ids: Signal<Vec<String>>,
    on_toggle: Callback<()>,
    #[prop(into, optional)] label: Option<String>,
) -> impl IntoView {
    let cmd = expect_context::<Cmd>();
    let g = cmd.g;
    let e = cmd.e;
    let name_of = move |id: &str| -> String {
        g.teammates
            .get(id)
            .map(|t| t.name)
            .or_else(|| e.teammates.get(id).map(|t| t.name))
            .unwrap_or_else(|| "Someone".into())
    };
    let tooltip = Signal::derive(move || likers_label(&liker_ids.get(), &cmd.me_id(), name_of));
    let count = move || liker_ids.with(Vec::len);
    let me_liked = move || liker_ids.with(|ids| ids.iter().any(|i| *i == cmd.me_id()));
    view! {
        <IconButton
            label=label.unwrap_or_else(|| "Like this".into())
            variant=ButtonVariant::Ghost
            size=ButtonSize::Sm
            class="pl-like-button"
            attr:data-liked=move || me_liked().then_some("")
            on:click=move |ev| {
                ev.stop_propagation();
                on_toggle.run(());
            }
        >
            // One stable tooltip (no re-created components when the count changes).
            <Tooltip content=tooltip size=TooltipSize::Sm open_delay=300 disabled=Signal::derive(move || count() == 0)>
                <span class="pl-like-button__inner" data-any=move || (count() > 0).then_some("")>
                    <span class="pl-like-button__count">{move || (count() > 0).then(count)}</span>
                    <span class="pl-like-button__filled">
                        <Icon icon=IconName::FillLike color="primary" />
                    </span>
                    <span class="pl-like-button__outline">
                        <Icon icon=IconName::OutlineLike color="fg.muted" />
                    </span>
                </span>
            </Tooltip>
        </IconButton>
    }
}

#[component]
fn Like() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let ids = Signal::derive(move || {
        let id = ctx.task_id.get();
        cmd.e
            .task_likes
            .all()
            .into_iter()
            .filter(|l| l.task_id == id)
            .map(|l| l.teammate_id)
            .collect::<Vec<_>>()
    });
    view! {
        <LikeButton
            liker_ids=ids
            on_toggle=Callback::new(move |_| cmd.toggle_task_like(&ctx.task_id.get_untracked()))
        />
    }
}

/// Attach files to the task (an "attached" story).
#[component]
fn Attach() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    view! {
        <AttachMenu
            label="Add a file to this task."
            placement=Placement::BottomEnd
            on_files=Callback::new(move |files| attach_to_task(ctx, cmd, files))
        >
            <IconButton label="Attachment button" variant=ButtonVariant::Ghost size=ButtonSize::Sm>
                <Icon icon=IconName::Attach color="fg.muted" />
            </IconButton>
        </AttachMenu>
    }
}

/// Create an "attached" story and upload `files` to it (header attach / "+" box).
pub fn attach_to_task(ctx: Ctx, cmd: Cmd, files: Vec<wasm_bindgen::JsValue>) {
    let task_id = ctx.task_id.get_untracked();
    let project_id = ctx.first_project_id();
    let uploads = ctx.uploads;
    let hidden = ctx.hidden_feeds;
    cmd.add_attachment_feed(&task_id.clone(), move |feed| {
        let fid = feed.id.clone();
        hidden.update(|h| h.push(fid.clone()));
        upload_files(
            cmd,
            task_id,
            fid.clone(),
            project_id,
            files,
            uploads,
            move |ids| {
                hidden.update(|h| h.retain(|x| *x != fid));
                // Other tabs get the files through `taskFileCreated` (sent by the upload).
                if ids.is_empty() {
                    // Nothing stored: drop the empty story again.
                    cmd.delete_feed_silently(&fid);
                }
            },
        );
    });
}

/// "Add subtask" button.
#[component]
fn AddSubtask() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    view! {
        <Tooltip
            content="Add a task to this task. SubTasks can have different assignees and due date"
            size=TooltipSize::Md
        >
            <IconButton
                label="Subtasks button"
                variant=ButtonVariant::Ghost
                size=ButtonSize::Sm
                on:click=move |_| {
                    cmd.add_subtask(&ctx.task_id.get_untracked());
                    ctx.scroll_to("pl-td-subtasks");
                }
            >
                <Icon icon=IconName::SubdirectoryRight color="fg.muted" />
            </IconButton>
        </Tooltip>
    }
}

/// Copy the task link.
#[component]
fn CopyLink() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    view! {
        <Tooltip content="Copy task link" size=TooltipSize::Sm>
            <IconButton
                label="Copy button"
                variant=ButtonVariant::Ghost
                size=ButtonSize::Sm
                on:click=move |_| {
                    let url = ctx.task_url(&ctx.task_id.get_untracked(), None);
                    copy_with_toast(cmd, url, "The task link was copied to your clipboard.");
                }
            >
                <Icon icon=IconName::CopyAlt color="fg.muted" />
            </IconButton>
        </Tooltip>
    }
}

/// Copy `url` and confirm with a toast (clipboard API with an `execCommand` fallback).
pub fn copy_with_toast(_cmd: Cmd, url: String, message: &'static str) {
    crate::features::project::commands::copy_with_toast(url, message);
}

/// The "more actions" menu.
#[component]
fn MoreActions() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let is_subtask = move || {
        cmd.e.tasks.with(&ctx.task_id.get(), |t| {
            t.is_some_and(|t| !t.task_parent_id.is_empty())
        })
    };
    let ui = use_planning_ui();
    let planning = expect_context::<PlanningState>().0;
    let kind =
        move || planning.with(|p| p.as_ref().map(|p| p.task_kind.clone()).unwrap_or_default());
    // Tasks only in archived projects are read-only.
    let read_only = Signal::derive(move || {
        let id = ctx.task_id.get();
        let mut projects = cmd
            .e
            .project_tasks
            .all()
            .into_iter()
            .filter(|pt| pt.task_id == id)
            .map(|pt| pt.project_id)
            .peekable();
        projects.peek().is_some() && projects.all(|p| cmd.g.is_archived(&p))
    });
    let toggle_kind = move |k: &'static str| {
        let next = if kind() == k { "TASK" } else { k };
        set_kind(cmd.g, ctx.task_id.get_untracked(), next, planning);
    };
    view! {
        <Menu placement=Placement::BottomEnd content_class="pl-td-more">
            <MenuTrigger slot>
                <Tooltip content="More actions" size=TooltipSize::Sm>
                    <IconButton label="More actions" variant=ButtonVariant::Ghost size=ButtonSize::Sm>
                        <Icon icon=IconName::DotsHorizontalRounded color="fg.muted" />
                    </IconButton>
                </Tooltip>
            </MenuTrigger>
            <MenuItem on_select=move || ctx.expanded.update(|x| *x = !*x)>
                <Icon icon=IconName::FullscreenOutline color="fg.muted" />
                <span class="pl-menu-item__text">
                    {move || if ctx.expanded.get() { "Exit full screen" } else { "Full screen" }}
                </span>
                <span class="pl-menu-item__command">"Tab+X"</span>
            </MenuItem>
            <MenuItem disabled=Signal::derive(is_subtask) on_select=move || ctx.projects_input.set(true)>
                <Icon icon=IconName::BookAdd color="fg.muted" />
                <span class="pl-menu-item__text">"Add to another project"</span>
                <span class="pl-menu-item__command">"Tab+P"</span>
            </MenuItem>
            <MenuItem disabled=read_only on_select=move || toggle_kind("MILESTONE")>
                <Icon icon=IconName::SquareRounded color="fg.muted" />
                <span class="pl-menu-item__text">{move || if kind() == "MILESTONE" { "Unmark as Milestone" } else { "Mark as Milestone" }}</span>
            </MenuItem>
            <MenuItem disabled=read_only on_select=move || toggle_kind("APPROVAL")>
                <Icon icon=IconName::BeenHere color="fg.muted" />
                <span class="pl-menu-item__text">{move || if kind() == "APPROVAL" { "Unmark as Approval" } else { "Mark as Approval" }}</span>
            </MenuItem>
            <MenuItem disabled=read_only on_select=move || ui.tasks.pick.set(Some((Pick::BlockedBy, ctx.task_id.get_untracked())))>
                <Icon icon=IconName::GitPullRequest color="fg.muted" />
                <span class="pl-menu-item__text">"Make dependent"</span>
            </MenuItem>
            <MenuItem on_select=move || ctx.tags_input.set(true)>
                <Icon icon=IconName::Tag color="fg.muted" />
                <span class="pl-menu-item__text">"Add tags"</span>
                <span class="pl-menu-item__command">"Tab+T"</span>
            </MenuItem>
            <MenuSeparator />
            <MenuItem on_select=move || ui.tasks.duplicate.set(Some(ctx.task_id.get_untracked()))>
                <span class="pl-menu-item__text">"Duplicate task"</span>
            </MenuItem>
            <MenuItem on_select=move || ui.tasks.follow_up.set(Some(ctx.task_id.get_untracked()))>
                <span class="pl-menu-item__text">"Create follow-up task"</span>
                <span class="pl-menu-item__command">"⌘+Tab+N"</span>
            </MenuItem>
            <MenuItem on_select=move || print_task(&ctx.task_id.get_untracked())>
                <span class="pl-menu-item__text">"Print"</span>
            </MenuItem>
            <MenuSub label="Advanced actions">
                <MenuItem disabled=read_only on_select=move || ui.tasks.pick.set(Some((Pick::Parent, ctx.task_id.get_untracked())))>"Make a subtask of"</MenuItem>
                <MenuItem disabled=read_only on_select=move || ui.tasks.convert.set(Some(ctx.task_id.get_untracked()))>"Convert to a project"</MenuItem>
                <MenuItem disabled=read_only on_select=move || ui.tasks.pick.set(Some((Pick::MergeInto, ctx.task_id.get_untracked())))>
                    <span class="pl-menu-item__text">"Merge duplicate tasks"</span>
                    <span class="pl-menu-item__command">"⇧+Tab+D"</span>
                </MenuItem>
            </MenuSub>
            <MenuSeparator />
            <MenuItem class="pl-menu-item--alert" on_select=move || cmd.delete_task(&ctx.task_id.get_untracked(), true)>
                <span class="pl-menu-item__text">"Delete task"</span>
                <span class="pl-menu-item__command">"Tab+Del"</span>
            </MenuItem>
        </Menu>
    }
}

/// Placeholder text style used by rows.
#[component]
pub fn Muted(children: Children) -> impl IntoView {
    view! {
        <Text size=TextSize::Sm color="fg.muted" span=true>
            {children()}
        </Text>
    }
}
