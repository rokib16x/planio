//! Home: Tasks Due Soon, Favorite Projects and Recent
//! Projects (tiles or list), each in a collapsible section.

pub mod tasks;

use leptos::prelude::*;
use leptos_router::hooks::use_navigate;
use serde::{Deserialize, Serialize};
use serde_json::json;

use self::tasks::{CheckIcon, DueDateText, ProjectChip, set_task_completed, set_task_due_date};
use crate::{
    api::gql,
    components::ui::{
        DatePicker, Icon, IconName, IconSize, Placement, Popover, PopoverBody, PopoverTrigger,
        Skeleton, Tooltip, TooltipSize,
        dates::{end_of_day_utc, parse_local, tz_offset},
        popover::use_popover,
    },
    features::project::{
        ProjectListItem, ProjectListItemNew, ProjectListMenu, ProjectListStatus, ProjectTileItem,
        ProjectTileItemNew,
    },
    state::{
        entities::{EntityState, ProjectTask, Task, TeammateTask},
        global::{GlobalState, Project},
    },
};

/// The `HomePage` query.
pub const HOME_PAGE: &str = "query HomePage($workspaceId: ID!, $teammateId: ID!) {
  tasksDueSoon(workspaceId: $workspaceId, teammateId: $teammateId) {
    id
    taskId
    teammateId
    teammateTaskSectionId
    task {
      id
      name
      description
      assigneeId
      projectTasks {
        id
        taskId
        projectId
        projectTaskSectionId
        project {
          ...ProjectFragment
        }
        createdAt
        updatedAt
      }
      isNew
      taskParentId
      completedAt
      completed
      taskPriorityId
      dueDate
      dueTime
      createdBy
      createdAt
      updatedAt
    }
    workspaceId
    createdAt
    updatedAt
  }
}
fragment ProjectFragment on Project {
  id
  name
  projectBaseColorId
  projectLightColorId
  projectIconId
  description
  descriptionTitle
  projectTeammates {
    ...ProjectTeammateFragment
  }
  dueDate
  createdBy
  createdAt
  updatedAt
}
fragment ProjectTeammateFragment on ProjectTeammate {
  id
  isOwner
  role
  projectId
  teammateId
  teammate {
    ...TeammateFragment
  }
  createdAt
  updatedAt
}
fragment TeammateFragment on Teammate {
  id
  name
  image
  email
  createdAt
  updatedAt
}
";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HomeProjectTask {
    #[serde(flatten)]
    pub project_task: ProjectTask,
    pub project: Option<Project>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HomeTask {
    #[serde(flatten)]
    pub task: Task,
    pub project_tasks: Vec<HomeProjectTask>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DueSoon {
    #[serde(flatten)]
    pub teammate_task: TeammateTask,
    pub task: HomeTask,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeData {
    pub tasks_due_soon: Vec<DueSoon>,
}

/// Run the Home query.
pub async fn load_home(
    teammate_id: Option<String>,
    workspace_id: Option<String>,
) -> Result<HomeData, String> {
    let (Some(t), Some(w)) = (teammate_id, workspace_id) else {
        return Ok(HomeData::default());
    };
    gql::<HomeData>(HOME_PAGE, json!({ "teammateId": t, "workspaceId": w }))
        .await
        .map_err(|e| e.to_string())
}

/// Put the Home data into the shared stores; returns the due-soon task ids.
pub fn seed_home(data: HomeData) -> Vec<String> {
    let e = expect_context::<EntityState>();
    let mut ids = Vec::new();
    for row in data.tasks_due_soon {
        ids.push(row.task.task.id.clone());
        for pt in &row.task.project_tasks {
            e.project_tasks.upsert(pt.project_task.clone());
        }
        e.tasks.upsert(row.task.task);
        e.teammate_tasks.upsert(row.teammate_task);
    }
    ids
}

/// Collapsible section header (`Accordion` with chevron + h4 title).
#[component]
fn Section(
    #[prop(into)] title: Signal<String>,
    #[prop(optional)] right: Option<ViewFn>,
    children: ChildrenFn,
) -> impl IntoView {
    let open = RwSignal::new(true);
    view! {
        <section class="pl-home-section">
            <div class="pl-home-section__header">
                <button
                    type="button"
                    class="pl-home-section__trigger"
                    aria-expanded=move || open.get().to_string()
                    on:click=move |_| open.update(|o| *o = !*o)
                >
                    {move || {
                        view! { <Icon icon=if open.get() { IconName::ChevronDown } else { IconName::ChevronRight } style="margin-top:1px" /> }
                    }}
                    <h4 class="pl-heading pl-heading--sm">{move || title.get()}</h4>
                </button>
                {right.map(|r| view! { <div class="pl-home-section__right">{r.run()}</div> })}
            </div>
            <Show when=move || open.get()>{children()}</Show>
        </section>
    }
}

/// One row of Tasks Due Soon.
#[component]
fn DueSoonItem(task_id: String) -> impl IntoView {
    let e = expect_context::<EntityState>();
    let navigate = use_navigate();
    let id = StoredValue::new(task_id);
    let task = Signal::derive(move || id.with_value(|id| e.tasks.get(id)).unwrap_or_default());
    let project_ids = move || {
        id.with_value(|id| {
            let mut ids: Vec<String> = e
                .project_tasks
                .all()
                .into_iter()
                .filter(|pt| &pt.task_id == id)
                .map(|pt| pt.project_id)
                .collect();
            ids.dedup();
            ids
        })
    };
    let picked = Signal::derive(move || {
        parse_local(&task.with(|t| t.due_date.clone()), tz_offset()).map(|t| t.date_naive())
    });
    view! {
        <div
            class="pl-due-soon-item pl-clickable"
            aria-label="task due soon"
            role="link"
            tabindex="0"
            on:click=move |_| id.with_value(|id| navigate(&format!("/task/{id}"), Default::default()))
        >
            <div class="pl-flex pl-items-center pl-flex-1" style="min-width:0">
                <CheckIcon
                    completed=Signal::derive(move || task.with(|t| t.completed))
                    on_toggle=Callback::new(move |_| id.with_value(|id| set_task_completed(id, !task.with_untracked(|t| t.completed))))
                />
                <span class="pl-text pl-text--sm pl-truncate" style="margin-left:var(--spacing-2)">
                    {move || task.with(|t| t.name.clone())}
                </span>
            </div>
            <div class="pl-flex pl-items-center" style="flex:0 0 auto;gap:var(--spacing-2)">
                <For each=project_ids key=|p| p.clone() let:p>
                    <ProjectChip project_id=p />
                </For>
                <span on:click=|ev| ev.stop_propagation()>
                    <Popover placement=Placement::BottomEnd auto_width=true>
                        <PopoverTrigger slot>
                            <button type="button" class="pl-due-soon-item__due" aria-label="Due date">
                                <DueDateText
                                    due_date=Signal::derive(move || task.with(|t| t.due_date.clone()))
                                    due_time=Signal::derive(move || task.with(|t| t.due_time.clone()))
                                />
                            </button>
                        </PopoverTrigger>
                        {move || {
                            let pop = use_popover();
                            view! {
                                <PopoverBody>
                                    <DatePicker
                                        value=picked
                                        on_change=Callback::new(move |d: Option<chrono::NaiveDate>| {
                                            id.with_value(|id| set_task_due_date(id, d.map(|d| end_of_day_utc(d, tz_offset()))));
                                            if let Some(p) = pop {
                                                p.open.set(false);
                                            }
                                        })
                                    />
                                    <div class="pl-flex pl-justify-end" style="margin-top:var(--spacing-2)">
                                        <button
                                            type="button"
                                            class="pl-text-link pl-text--xs"
                                            on:click=move |_| {
                                                id.with_value(|id| set_task_due_date(id, None));
                                                if let Some(p) = pop {
                                                    p.open.set(false);
                                                }
                                            }
                                        >
                                            "Clear"
                                        </button>
                                    </div>
                                </PopoverBody>
                            }
                        }}
                    </Popover>
                </span>
            </div>
        </div>
    }
}

/// The Tasks Due Soon list.
#[component]
pub fn TasksDueSoon(task_ids: RwSignal<Vec<String>>) -> impl IntoView {
    view! {
        <Section
            title="Tasks Due Soon"
            right=ViewFn::from(|| {
                view! {
                    <Tooltip
                        content="These are your most urgent tasks due in the next five days"
                        size=TooltipSize::Lg
                        open_delay=300
                    >
                        <Icon icon=IconName::Help size=IconSize::Xs color="gray.500" style="margin-top:-1px" />
                    </Tooltip>
                    <a href="/my_tasks/list" class="pl-text-link pl-text--xs" style="margin-left:var(--spacing-1)">
                        "See all my tasks"
                    </a>
                }
            })
        >
            <div class="pl-due-soon-list">
                <For each=move || task_ids.get() key=|id| id.clone() let:id>
                    <DueSoonItem task_id=id />
                </For>
                <Show when=move || task_ids.with(Vec::is_empty)>
                    <p class="pl-home-empty">"You don't have any tasks due in the next five days."</p>
                </Show>
            </div>
        </Section>
    }
}

/// A collapsible section of projects, as tiles or a list.
#[component]
pub fn ProjectsContainer(
    #[prop(into)] title: String,
    #[prop(into)] project_ids: Signal<Vec<String>>,
    show_new: bool,
    #[prop(into)] item_label: String,
) -> impl IntoView {
    let status = RwSignal::new(ProjectListStatus::Tiles);
    let tile_label = StoredValue::new(format!("{item_label} tile item"));
    let list_label = StoredValue::new(format!("{item_label} list item"));
    view! {
        <Section title=title right=ViewFn::from(move || view! { <ProjectListMenu status=status /> })>
            {move || {
                if status.get() == ProjectListStatus::Tiles {
                    view! {
                        <div class="pl-project-tiles pl-project-tiles--home">
                            <For each=move || project_ids.get() key=|id| id.clone() let:id>
                                <ProjectTileItem project_id=id label=tile_label.get_value() />
                            </For>
                            {show_new.then(|| view! { <ProjectTileItemNew /> })}
                        </div>
                    }
                        .into_any()
                } else {
                    view! {
                        <div class="pl-flex-col">
                            <For each=move || project_ids.get() key=|id| id.clone() let:id>
                                <ProjectListItem project_id=id label=list_label.get_value() />
                            </For>
                            {show_new.then(|| view! { <ProjectListItemNew /> })}
                        </div>
                    }
                        .into_any()
                }
            }}
        </Section>
    }
}

/// Loading skeleton of the Home page.
#[component]
pub fn SkeletonHome() -> impl IntoView {
    view! {
        <div class="pl-home-content">
            <div class="pl-home-stack">
                {(0..2)
                    .map(|_| {
                        view! {
                            <div class="pl-flex-col" style="gap:var(--spacing-4)">
                                <Skeleton h="24px" w="200px" />
                                <Skeleton h="40px" />
                                <Skeleton h="40px" />
                            </div>
                        }
                    })
                    .collect_view()}
                <div class="pl-project-tiles">
                    {(0..4).map(|_| view! { <Skeleton h="120px" w="120px" style="border-radius:var(--radii-3xl);margin:16px auto 0" /> }).collect_view()}
                </div>
            </div>
        </div>
    }
}

/// The Home body.
#[component]
pub fn HomeContent(due_soon: RwSignal<Vec<String>>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let favorite_ids = Signal::derive(move || {
        g.favorite_project_ids
            .get()
            .into_iter()
            .filter(|id| g.projects.contains(id))
            .collect::<Vec<_>>()
    });
    view! {
        <div class="pl-home-content">
            <div class="pl-home-stack">
                <TasksDueSoon task_ids=due_soon />
                <Show when=move || favorite_ids.with(|f| !f.is_empty())>
                    <ProjectsContainer title="Favorite Projects" project_ids=favorite_ids show_new=false item_label="favorite project" />
                </Show>
                <ProjectsContainer
                    title="Recent Projects"
                    project_ids=Signal::derive(move || g.projects.ids())
                    show_new=true
                    item_label="recent project"
                />
            </div>
        </div>
    }
}
