//! Project-level planning: timeline and dashboard reads, archive, trash,
//! privacy and members, duplication, exports, calendar feeds, status
//! updates, brief and links, and the CSV import.

use async_graphql::{Context, ID, InputObject, Object};
use planio_core::{
    models,
    repo::{
        planning::{self as repo, export, projects as prj, views},
        util::find,
    },
};

use super::{
    emit_assignment, emit_planning, emit_project, emit_project_access,
    types::{
        ProjectCalendarFeed, ProjectDashboard, ProjectExportFile, ProjectExportFormat,
        ProjectImportResult, ProjectKeyResources, ProjectLink, ProjectStatus, ProjectStatusUpdate,
        ProjectTimeline, TrashedProject,
    },
};
use crate::{
    context::{CtxExt, GqlResult},
    generated::objects::{Project, ProjectTeammate},
};

#[derive(Default)]
pub struct PlanningProjectQuery;

#[Object]
impl PlanningProjectQuery {
    /// Sections, tasks (with start and due dates), dependencies and the latest
    /// status update of a project, for the Timeline tab.
    async fn project_timeline(
        &self,
        ctx: &Context<'_>,
        project_id: ID,
    ) -> async_graphql::Result<ProjectTimeline> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::project_access(db, &viewer, &project_id).await.gql()?;
        let sections = views::sections(db, &project_id).await.gql()?;
        let tasks = views::timeline_tasks(db, &project_id).await.gql()?;
        let dependencies = views::project_dependencies(db, &project_id).await.gql()?;
        let status = views::status_updates(db, &project_id).await.gql()?;
        Ok(ProjectTimeline {
            project_id,
            sections: sections.into_iter().map(Into::into).collect(),
            tasks: tasks.into_iter().map(Into::into).collect(),
            dependencies: dependencies.into_iter().map(Into::into).collect(),
            status_update: status.into_iter().next().map(Into::into),
        })
    }

    /// Chart data of the Dashboard tab. `today` (`YYYY-MM-DD`, the viewer's
    /// local date) defaults to the server's date (UTC).
    async fn project_dashboard(
        &self,
        ctx: &Context<'_>,
        project_id: ID,
        today: Option<String>,
    ) -> async_graphql::Result<ProjectDashboard> {
        let viewer = ctx.viewer_id()?;
        repo::project_access(ctx.db(), &viewer, &project_id)
            .await
            .gql()?;
        let today = match today {
            Some(t) => chrono::NaiveDate::parse_from_str(&t, "%Y-%m-%d").map_err(|_| {
                crate::context::gql_error(planio_core::Error::Invalid(
                    "today must be YYYY-MM-DD".into(),
                ))
            })?,
            None => chrono::Utc::now().date_naive(),
        };
        let d = views::dashboard(ctx.db(), &project_id, today).await.gql()?;
        Ok(ProjectDashboard::new(project_id.0, today, d))
    }

    /// Status updates of a project, newest first.
    async fn project_status_updates(
        &self,
        ctx: &Context<'_>,
        project_id: ID,
    ) -> async_graphql::Result<Vec<ProjectStatusUpdate>> {
        let viewer = ctx.viewer_id()?;
        repo::project_access(ctx.db(), &viewer, &project_id)
            .await
            .gql()?;
        let rows = views::status_updates(ctx.db(), &project_id).await.gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// The project brief and links.
    async fn project_key_resources(
        &self,
        ctx: &Context<'_>,
        project_id: ID,
    ) -> async_graphql::Result<ProjectKeyResources> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::project_access(db, &viewer, &project_id).await.gql()?;
        let brief = views::brief(db, &project_id).await.gql()?;
        let links = views::links(db, &project_id).await.gql()?;
        Ok(ProjectKeyResources::new(project_id.0, brief, links))
    }

    /// Archived projects of a workspace that the viewer may see.
    async fn archived_projects(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<Vec<Project>> {
        let viewer = ctx.viewer_id()?;
        let rows = prj::archived(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        Ok(rows.into_iter().map(Project).collect())
    }

    /// Projects of a workspace in the trash (restorable for 30 days).
    async fn trashed_projects(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<Vec<TrashedProject>> {
        let viewer = ctx.viewer_id()?;
        let rows = prj::trashed(ctx.db(), &viewer, &workspace_id).await.gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// The project as a file (CSV: one row per task and subtask; JSON:
    /// sections with nested tasks and subtasks).
    async fn export_project(
        &self,
        ctx: &Context<'_>,
        project_id: ID,
        format: ProjectExportFormat,
    ) -> async_graphql::Result<ProjectExportFile> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        repo::project_access(db, &viewer, &project_id).await.gql()?;
        let project = find::<models::Project>(db, &project_id).await.gql()?;
        let file = match format {
            ProjectExportFormat::Csv => export::csv(db, &viewer, &project).await,
            ProjectExportFormat::Json => export::json(db, &viewer, &project).await,
        }
        .gql()?;
        Ok(file.into())
    }

    /// The viewer's calendar feed of the project, if they created one.
    async fn project_calendar_feed(
        &self,
        ctx: &Context<'_>,
        project_id: ID,
    ) -> async_graphql::Result<Option<ProjectCalendarFeed>> {
        let viewer = ctx.viewer_id()?;
        let row = prj::calendar_feed(ctx.db(), &viewer, &project_id)
            .await
            .gql()?;
        Ok(row.map(Into::into))
    }
}

#[derive(InputObject)]
pub struct ProjectActionInput {
    pub id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct SetProjectPrivacyInput {
    pub id: ID,
    pub is_private: bool,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct SetProjectTemplateInput {
    pub id: ID,
    pub is_template: bool,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct SetProjectDefaultViewInput {
    pub id: ID,
    pub view: String,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteProjectTeammateInput {
    /// The `ProjectTeammate` id.
    pub id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DuplicateProjectInput {
    pub id: ID,
    pub name: String,
    #[graphql(default)]
    pub tasks: bool,
    #[graphql(default)]
    pub sections: bool,
    #[graphql(default)]
    pub members: bool,
    #[graphql(default)]
    pub descriptions: bool,
    /// Task and project dates, moved by `shiftDays`.
    #[graphql(default)]
    pub dates: bool,
    #[graphql(default)]
    pub shift_days: i32,
    #[graphql(default)]
    pub assignees: bool,
    #[graphql(default)]
    pub subtasks: bool,
    #[graphql(default)]
    pub tags: bool,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateProjectStatusUpdateInput {
    pub project_id: ID,
    pub status: ProjectStatus,
    #[graphql(default)]
    pub title: String,
    #[graphql(default)]
    pub note: String,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteProjectStatusUpdateInput {
    pub id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct SetProjectBriefInput {
    pub project_id: ID,
    pub brief: String,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateProjectLinkInput {
    pub project_id: ID,
    #[graphql(default)]
    pub title: String,
    pub url: String,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteProjectLinkInput {
    pub id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct ProjectCalendarFeedInput {
    pub project_id: ID,
}

#[derive(InputObject)]
pub struct ImportProjectCsvInput {
    pub project_id: ID,
    /// The CSV text (header row first; see `importProjectCsv`).
    pub csv: String,
    pub request_id: String,
}

/// Most bytes of CSV one import accepts.
const MAX_CSV_BYTES: usize = 2 * 1024 * 1024;

#[derive(Default)]
pub struct PlanningProjectMutation;

#[Object]
impl PlanningProjectMutation {
    /// Archive a project: it leaves the sidebar, shows under "Archived
    /// projects" and becomes read-only.
    async fn archive_project(
        &self,
        ctx: &Context<'_>,
        input: ProjectActionInput,
    ) -> async_graphql::Result<Project> {
        let viewer = ctx.viewer_id()?;
        let row = prj::set_archived(ctx.db(), &viewer, &input.id, true)
            .await
            .gql()?;
        emit_project(ctx, &row, &input.request_id);
        emit_project_access(ctx, &row, "ARCHIVED", &input.request_id);
        Ok(Project(row))
    }

    async fn unarchive_project(
        &self,
        ctx: &Context<'_>,
        input: ProjectActionInput,
    ) -> async_graphql::Result<Project> {
        let viewer = ctx.viewer_id()?;
        let row = prj::set_archived(ctx.db(), &viewer, &input.id, false)
            .await
            .gql()?;
        emit_project(ctx, &row, &input.request_id);
        emit_project_access(ctx, &row, "UNARCHIVED", &input.request_id);
        Ok(Project(row))
    }

    /// Move a project to the trash (Undo: `undeleteProject`). It is deleted
    /// for good after 30 days.
    async fn delete_project(
        &self,
        ctx: &Context<'_>,
        input: ProjectActionInput,
    ) -> async_graphql::Result<TrashedProject> {
        let viewer = ctx.viewer_id()?;
        let row = prj::trash(ctx.db(), &viewer, &input.id).await.gql()?;
        emit_project_access(ctx, &row, "TRASHED", &input.request_id);
        Ok(row.into())
    }

    /// Restore a project from the trash.
    async fn undelete_project(
        &self,
        ctx: &Context<'_>,
        input: ProjectActionInput,
    ) -> async_graphql::Result<Project> {
        let viewer = ctx.viewer_id()?;
        let row = prj::restore(ctx.db(), &viewer, &input.id).await.gql()?;
        emit_project(ctx, &row, &input.request_id);
        emit_project_access(ctx, &row, "RESTORED", &input.request_id);
        Ok(Project(row))
    }

    /// Make a project private to its members, or public to the workspace.
    async fn set_project_privacy(
        &self,
        ctx: &Context<'_>,
        input: SetProjectPrivacyInput,
    ) -> async_graphql::Result<Project> {
        let viewer = ctx.viewer_id()?;
        let row = prj::set_private(ctx.db(), &viewer, &input.id, input.is_private)
            .await
            .gql()?;
        emit_project(ctx, &row, &input.request_id);
        emit_project_access(ctx, &row, "PRIVACY", &input.request_id);
        Ok(Project(row))
    }

    /// "Remove from Project".
    async fn delete_project_teammate(
        &self,
        ctx: &Context<'_>,
        input: DeleteProjectTeammateInput,
    ) -> async_graphql::Result<ProjectTeammate> {
        let viewer = ctx.viewer_id()?;
        let row = prj::remove_member(ctx.db(), &viewer, &input.id)
            .await
            .gql()?;
        let project = find::<models::Project>(ctx.db(), &row.project_id)
            .await
            .gql()?;
        emit_project(ctx, &project, &input.request_id);
        emit_project_access(ctx, &project, "MEMBERS", &input.request_id);
        Ok(ProjectTeammate(row))
    }

    /// "Convert to template" (or back to a project).
    async fn set_project_template(
        &self,
        ctx: &Context<'_>,
        input: SetProjectTemplateInput,
    ) -> async_graphql::Result<Project> {
        let viewer = ctx.viewer_id()?;
        let row = prj::set_template(ctx.db(), &viewer, &input.id, input.is_template)
            .await
            .gql()?;
        emit_project(ctx, &row, &input.request_id);
        Ok(Project(row))
    }

    /// "Save layout as default": the tab (`overview`, `list`, `board`,
    /// `timeline`, `calendar`, `dashboard`, `files`) the project opens on.
    async fn set_project_default_view(
        &self,
        ctx: &Context<'_>,
        input: SetProjectDefaultViewInput,
    ) -> async_graphql::Result<Project> {
        let viewer = ctx.viewer_id()?;
        let row = prj::set_default_view(ctx.db(), &viewer, &input.id, &input.view)
            .await
            .gql()?;
        emit_project(ctx, &row, &input.request_id);
        Ok(Project(row))
    }

    /// Copy a project (the chosen parts) into a new project the viewer owns.
    async fn duplicate_project(
        &self,
        ctx: &Context<'_>,
        input: DuplicateProjectInput,
    ) -> async_graphql::Result<Project> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        let out = prj::duplicate(
            db,
            &viewer,
            &input.id,
            prj::DuplicateProject {
                name: input.name,
                tasks: input.tasks,
                sections: input.sections,
                members: input.members,
                descriptions: input.descriptions,
                dates: input.dates,
                shift_days: i64::from(input.shift_days),
                assignees: input.assignees,
                subtasks: input.subtasks,
                tags: input.tags,
            },
        )
        .await
        .gql()?;
        let ws = out.project.workspace_id.clone();
        for (task_id, assignee) in &out.assignments {
            emit_assignment(ctx, task_id, assignee, &ws, &input.request_id).await;
        }
        emit_project(ctx, &out.project, &input.request_id);
        Ok(Project(out.project))
    }

    async fn create_project_status_update(
        &self,
        ctx: &Context<'_>,
        input: CreateProjectStatusUpdateInput,
    ) -> async_graphql::Result<ProjectStatusUpdate> {
        let viewer = ctx.viewer_id()?;
        let row = prj::create_status_update(
            ctx.db(),
            &viewer,
            &input.project_id,
            input.status.as_str(),
            &input.title,
            &input.note,
        )
        .await
        .gql()?;
        emit_planning(
            ctx,
            &input.project_id,
            "projectStatusUpdated",
            &input.request_id,
        )
        .await;
        Ok(row.into())
    }

    /// Delete one of your status updates.
    async fn delete_project_status_update(
        &self,
        ctx: &Context<'_>,
        input: DeleteProjectStatusUpdateInput,
    ) -> async_graphql::Result<ProjectStatusUpdate> {
        let viewer = ctx.viewer_id()?;
        let row = prj::delete_status_update(ctx.db(), &viewer, &input.id)
            .await
            .gql()?;
        emit_planning(
            ctx,
            &row.project_id,
            "projectStatusUpdated",
            &input.request_id,
        )
        .await;
        Ok(row.into())
    }

    async fn set_project_brief(
        &self,
        ctx: &Context<'_>,
        input: SetProjectBriefInput,
    ) -> async_graphql::Result<ProjectKeyResources> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db();
        let brief = prj::set_brief(db, &viewer, &input.project_id, &input.brief)
            .await
            .gql()?;
        let links = views::links(db, &input.project_id).await.gql()?;
        emit_planning(
            ctx,
            &input.project_id,
            "projectKeyResourcesUpdated",
            &input.request_id,
        )
        .await;
        Ok(ProjectKeyResources::new(
            input.project_id.0,
            Some(brief),
            links,
        ))
    }

    async fn create_project_link(
        &self,
        ctx: &Context<'_>,
        input: CreateProjectLinkInput,
    ) -> async_graphql::Result<ProjectLink> {
        let viewer = ctx.viewer_id()?;
        let row = prj::create_link(
            ctx.db(),
            &viewer,
            &input.project_id,
            &input.title,
            &input.url,
        )
        .await
        .gql()?;
        emit_planning(
            ctx,
            &input.project_id,
            "projectKeyResourcesUpdated",
            &input.request_id,
        )
        .await;
        Ok(row.into())
    }

    async fn delete_project_link(
        &self,
        ctx: &Context<'_>,
        input: DeleteProjectLinkInput,
    ) -> async_graphql::Result<ProjectLink> {
        let viewer = ctx.viewer_id()?;
        let row = prj::delete_link(ctx.db(), &viewer, &input.id).await.gql()?;
        emit_planning(
            ctx,
            &row.project_id,
            "projectKeyResourcesUpdated",
            &input.request_id,
        )
        .await;
        Ok(row.into())
    }

    /// Create the viewer's secret calendar feed of a project, or replace its
    /// URL with a new one (the old URL stops working).
    async fn regenerate_project_calendar_feed(
        &self,
        ctx: &Context<'_>,
        input: ProjectCalendarFeedInput,
    ) -> async_graphql::Result<ProjectCalendarFeed> {
        let viewer = ctx.viewer_id()?;
        let row = prj::regenerate_calendar_feed(ctx.db(), &viewer, &input.project_id)
            .await
            .gql()?;
        Ok(row.into())
    }

    /// Turn the viewer's calendar feed off. True when there was one.
    async fn revoke_project_calendar_feed(
        &self,
        ctx: &Context<'_>,
        input: ProjectCalendarFeedInput,
    ) -> async_graphql::Result<bool> {
        let viewer = ctx.viewer_id()?;
        prj::revoke_calendar_feed(ctx.db(), &viewer, &input.project_id)
            .await
            .gql()
    }

    /// Create tasks from CSV. Columns (header names, any case): `Name`
    /// (required), `Section`, `Assignee` (email or name), `Start Date`, `Due
    /// Date`, `Description`, `Completed`. Unknown sections are created; the
    /// CSV export imports back.
    async fn import_project_csv(
        &self,
        ctx: &Context<'_>,
        input: ImportProjectCsvInput,
    ) -> async_graphql::Result<ProjectImportResult> {
        let viewer = ctx.viewer_id()?;
        if input.csv.len() > MAX_CSV_BYTES {
            return Err(crate::context::gql_error(planio_core::Error::Invalid(
                "the CSV file is larger than 2 MB".into(),
            )));
        }
        let db = ctx.db();
        let out = prj::import_csv(db, &viewer, &input.project_id, &input.csv)
            .await
            .gql()?;
        let ws = repo::project_access(db, &viewer, &input.project_id)
            .await
            .gql()?;
        let rid = &input.request_id;
        for s in &out.sections {
            ctx.bus().emit("projectTaskSectionCreated", &ws, rid, "", s);
        }
        for (t, pt) in &out.tasks {
            ctx.bus().emit("taskUpdated", &ws, rid, "", t);
            ctx.bus().emit("projectTaskCreated", &ws, rid, "", pt);
        }
        for (task_id, assignee) in &out.assignments {
            emit_assignment(ctx, task_id, assignee, &ws, rid).await;
        }
        Ok(ProjectImportResult {
            project_id: input.project_id,
            tasks_created: i32::try_from(out.tasks.len()).unwrap_or(i32::MAX),
            sections_created: i32::try_from(out.sections.len()).unwrap_or(i32::MAX),
        })
    }
}
