-- Planio base schema: workspaces, teammates, projects, tasks, sections,
-- comments, likes, tags, files and activity feeds.

CREATE TABLE "activity_types" (
  "id" varchar(64) PRIMARY KEY,
  "name" varchar(255) NOT NULL,
  "type_code" text NOT NULL CHECK ("type_code" IN ('TASK', 'WORKSPACE')),
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE "archived_task_activities" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "activity_type_id" varchar(64) NOT NULL,
  "teammate_id" varchar(64) NOT NULL,
  "workspace_id" varchar(64) NOT NULL
);

CREATE TABLE "archived_task_activity_tasks" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "archived_task_activity_id" varchar(64) NOT NULL,
  "task_id" varchar(64) NOT NULL
);

CREATE TABLE "archived_workspace_activities" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "activity_type_id" varchar(64) NOT NULL,
  "project_id" varchar(64) NOT NULL,
  "teammate_id" varchar(64) NOT NULL,
  "workspace_id" varchar(64) NOT NULL
);

CREATE TABLE "archived_workspace_activity_tasks" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "archived_workspace_activity_id" varchar(64) NOT NULL,
  "task_id" varchar(64) NOT NULL
);

CREATE TABLE "colors" (
  "id" varchar(64) PRIMARY KEY,
  "name" varchar(255) NOT NULL,
  "color" varchar(255) NOT NULL,
  "hex" varchar(255) NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE "deleted_project_tasks" (
  "id" varchar(64) PRIMARY KEY,
  "project_task_section_id" varchar(64) NOT NULL,
  "project_task_id" varchar(64) NOT NULL,
  "project_task_created_at" timestamptz NOT NULL,
  "project_task_updated_at" timestamptz NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "project_id" varchar(64) NOT NULL,
  "task_id" varchar(64) NOT NULL
);

CREATE TABLE "deleted_task_activity_tasks" (
  "id" varchar(64) PRIMARY KEY,
  "task_activity_id" varchar(64) NOT NULL,
  "task_activity_task_id" varchar(64) NOT NULL,
  "task_activity_task_created_at" timestamptz NOT NULL,
  "task_activity_task_updated_at" timestamptz NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "task_id" varchar(64) NOT NULL
);

CREATE TABLE "deleted_tasks" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "task_id" varchar(64) NOT NULL,
  "workspace_id" varchar(64) NOT NULL
);

CREATE TABLE "deleted_teammate_tasks" (
  "id" varchar(64) PRIMARY KEY,
  "teammate_task_section_id" varchar(64) NOT NULL,
  "teammate_task_id" varchar(64) NOT NULL,
  "teammate_task_created_at" timestamptz NOT NULL,
  "teammate_task_updated_at" timestamptz NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "task_id" varchar(64) NOT NULL,
  "teammate_id" varchar(64) NOT NULL,
  "workspace_id" varchar(64) NOT NULL
);

CREATE TABLE "deleted_workspace_activity_tasks" (
  "id" varchar(64) PRIMARY KEY,
  "workspace_activity_id" varchar(64) NOT NULL,
  "workspace_activity_task_id" varchar(64) NOT NULL,
  "workspace_activity_task_created_at" timestamptz NOT NULL,
  "workspace_activity_task_updated_at" timestamptz NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "task_id" varchar(64) NOT NULL
);

CREATE TABLE "favorite_projects" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "project_id" varchar(64) NOT NULL,
  "teammate_id" varchar(64) NOT NULL
);

CREATE TABLE "favorite_workspaces" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "teammate_id" varchar(64) NOT NULL,
  "workspace_id" varchar(64) NOT NULL
);

CREATE TABLE "file_types" (
  "id" varchar(64) PRIMARY KEY,
  "name" varchar(255) NOT NULL,
  "type_code" text NOT NULL CHECK ("type_code" IN ('IMAGE', 'PDF', 'TEXT')),
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE "icons" (
  "id" varchar(64) PRIMARY KEY,
  "name" varchar(255) NOT NULL,
  "icon" varchar(255) NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE "project_base_colors" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "color_id" varchar(64) NOT NULL
);

CREATE TABLE "project_icons" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "icon_id" varchar(64) NOT NULL
);

CREATE TABLE "project_light_colors" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "color_id" varchar(64) NOT NULL
);

CREATE TABLE "project_task_columns" (
  "id" varchar(64) PRIMARY KEY,
  "width" varchar(255) NOT NULL,
  "disabled" boolean NOT NULL,
  "customizable" boolean NOT NULL,
  "order" integer NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "project_id" varchar(64) NOT NULL,
  "task_column_id" varchar(64) NOT NULL
);

CREATE TABLE "project_task_list_status" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "project_id" varchar(64) NOT NULL,
  "task_list_completed_status_id" varchar(64) NOT NULL,
  "task_list_sort_status_id" varchar(64) NOT NULL
);

CREATE TABLE "project_task_sections" (
  "id" varchar(64) PRIMARY KEY,
  "name" varchar(255) NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "project_id" varchar(64) NOT NULL
);

CREATE TABLE "project_tasks" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "project_id" varchar(64) NOT NULL,
  "project_task_section_id" varchar(64) NOT NULL,
  "task_id" varchar(64) NOT NULL
);

CREATE TABLE "project_teammates" (
  "id" varchar(64) PRIMARY KEY,
  "role" varchar(255) NOT NULL,
  "is_owner" boolean NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "project_id" varchar(64) NOT NULL,
  "teammate_id" varchar(64) NOT NULL
);

CREATE TABLE "projects" (
  "id" varchar(64) PRIMARY KEY,
  "name" varchar(255) NOT NULL,
  "description" jsonb NOT NULL,
  "description_title" varchar(255) NOT NULL,
  "due_date" timestamptz,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "project_base_color_id" varchar(64) NOT NULL,
  "project_icon_id" varchar(64) NOT NULL,
  "project_light_color_id" varchar(64) NOT NULL,
  "created_by" varchar(64) NOT NULL,
  "workspace_id" varchar(64) NOT NULL
);

CREATE TABLE "tags" (
  "id" varchar(64) PRIMARY KEY,
  "name" varchar(255) NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "color_id" varchar(64) NOT NULL,
  "workspace_id" varchar(64) NOT NULL
);

CREATE TABLE "task_activities" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "activity_type_id" varchar(64) NOT NULL,
  "teammate_id" varchar(64) NOT NULL,
  "workspace_id" varchar(64) NOT NULL
);

CREATE TABLE "task_activity_tasks" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "task_id" varchar(64) NOT NULL,
  "task_activity_id" varchar(64) NOT NULL
);

CREATE TABLE "task_collaborators" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "task_id" varchar(64) NOT NULL,
  "teammate_id" varchar(64) NOT NULL
);

CREATE TABLE "task_columns" (
  "id" varchar(64) PRIMARY KEY,
  "name" varchar(255) NOT NULL,
  "type" text NOT NULL CHECK ("type" IN ('TASK_NAME', 'ASSIGNEE', 'DUE_DATE', 'PROJECT', 'PROJECTS', 'PRIORITY', 'TAGS', 'CUSTOM')),
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE "task_feed_likes" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "task_id" varchar(64) NOT NULL,
  "task_feed_id" varchar(64) NOT NULL,
  "teammate_id" varchar(64) NOT NULL
);

CREATE TABLE "task_feeds" (
  "id" varchar(64) PRIMARY KEY,
  "description" jsonb NOT NULL,
  "is_first" boolean NOT NULL DEFAULT false,
  "is_pinned" boolean NOT NULL DEFAULT false,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "task_id" varchar(64) NOT NULL,
  "teammate_id" varchar(64) NOT NULL
);

CREATE TABLE "task_files" (
  "id" varchar(64) PRIMARY KEY,
  "name" varchar(255) NOT NULL,
  "src" varchar(255) NOT NULL,
  "attached" boolean NOT NULL DEFAULT false,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "file_type_id" varchar(64) NOT NULL,
  "project_id" varchar(64) NOT NULL,
  "task_id" varchar(64) NOT NULL,
  "task_feed_id" varchar(64) NOT NULL
);

CREATE TABLE "task_likes" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "task_id" varchar(64) NOT NULL,
  "teammate_id" varchar(64) NOT NULL,
  "workspace_id" varchar(64) NOT NULL
);

CREATE TABLE "task_list_completed_status" (
  "id" varchar(64) PRIMARY KEY,
  "name" varchar(255) NOT NULL,
  "status_code" text NOT NULL CHECK ("status_code" IN ('INCOMPLETE', 'COMPLETED', 'COMPLETED_TODAY', 'COMPLETED_YESTERDAY', 'COMPLETED_1_WEEK', 'COMPLETED_2_WEEKS', 'COMPLETED_3_WEEKS', 'ALL')),
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE "task_list_sort_status" (
  "id" varchar(64) PRIMARY KEY,
  "name" varchar(255) NOT NULL,
  "status_code" text NOT NULL CHECK ("status_code" IN ('NONE', 'DUE_DATE', 'LIKES', 'ALPHABETICAL', 'PROJECT', 'ASSIGNEE', 'CREATION_TIME', 'PRIORITY')),
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE "task_priorities" (
  "id" varchar(64) PRIMARY KEY,
  "name" varchar(255) NOT NULL,
  "priority_type" text NOT NULL CHECK ("priority_type" IN ('LOW', 'MEDIUM', 'HIGH')),
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "color_id" varchar(64) NOT NULL
);

CREATE TABLE "task_sections" (
  "id" varchar(64) PRIMARY KEY,
  "name" varchar(255) NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE "task_tags" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "tag_id" varchar(64) NOT NULL,
  "task_id" varchar(64) NOT NULL
);

CREATE TABLE "tasks" (
  "id" varchar(64) PRIMARY KEY,
  "created_by" varchar(64) NOT NULL,
  "completed" boolean NOT NULL DEFAULT false,
  "completed_at" timestamptz,
  "is_new" boolean NOT NULL DEFAULT false,
  "name" varchar(255) NOT NULL,
  "due_date" timestamptz,
  "due_time" timestamptz,
  "description" jsonb NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "task_parent_id" varchar(64),
  "task_priority_id" varchar(64),
  "assignee_id" varchar(64)
);

CREATE TABLE "teammate_task_columns" (
  "id" varchar(64) PRIMARY KEY,
  "width" varchar(255) NOT NULL,
  "disabled" boolean NOT NULL,
  "customizable" boolean NOT NULL,
  "order" integer NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "task_column_id" varchar(64) NOT NULL,
  "teammate_id" varchar(64) NOT NULL,
  "workspace_id" varchar(64) NOT NULL
);

CREATE TABLE "teammate_task_list_status" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "task_list_completed_status_id" varchar(64) NOT NULL,
  "task_list_sort_status_id" varchar(64) NOT NULL,
  "teammate_id" varchar(64) NOT NULL,
  "workspace_id" varchar(64) NOT NULL
);

CREATE TABLE "teammate_task_sections" (
  "id" varchar(64) PRIMARY KEY,
  "name" varchar(255) NOT NULL,
  "assigned" boolean NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "teammate_id" varchar(64) NOT NULL,
  "workspace_id" varchar(64) NOT NULL
);

CREATE TABLE "teammate_task_tab_status" (
  "id" varchar(64) PRIMARY KEY,
  "status_code" text NOT NULL DEFAULT 'LIST' CHECK ("status_code" IN ('LIST', 'BOARD', 'CALENDAR', 'FILES')),
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "teammate_id" varchar(64) NOT NULL,
  "workspace_id" varchar(64) NOT NULL
);

CREATE TABLE "teammate_tasks" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "task_id" varchar(64) NOT NULL,
  "teammate_id" varchar(64) NOT NULL,
  "teammate_task_section_id" varchar(64) NOT NULL,
  "workspace_id" varchar(64) NOT NULL
);

CREATE TABLE "teammates" (
  "id" varchar(64) PRIMARY KEY,
  "name" varchar(255) NOT NULL,
  "image" text NOT NULL,
  "email" text NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE "workspace_activities" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "activity_type_id" varchar(64) NOT NULL,
  "project_id" varchar(64) NOT NULL,
  "teammate_id" varchar(64) NOT NULL,
  "workspace_id" varchar(64) NOT NULL
);

CREATE TABLE "workspace_activity_tasks" (
  "id" varchar(64) PRIMARY KEY,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "task_id" varchar(64) NOT NULL,
  "workspace_activity_id" varchar(64) NOT NULL
);

CREATE TABLE "workspace_teammates" (
  "id" varchar(64) PRIMARY KEY,
  "role" varchar(255) NOT NULL,
  "is_owner" boolean NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "teammate_id" varchar(64) NOT NULL,
  "workspace_id" varchar(64) NOT NULL
);

CREATE TABLE "workspaces" (
  "id" varchar(64) PRIMARY KEY,
  "name" varchar(255) NOT NULL,
  "description" jsonb NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "created_by" varchar(64) NOT NULL
);

ALTER TABLE "archived_task_activities" ADD CONSTRAINT "archived_task_activities_activity_types_archivedTaskActivities" FOREIGN KEY ("activity_type_id") REFERENCES "activity_types" ("id") ON DELETE NO ACTION;
ALTER TABLE "archived_task_activities" ADD CONSTRAINT "archived_task_activities_teammates_archivedTaskActivities" FOREIGN KEY ("teammate_id") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "archived_task_activities" ADD CONSTRAINT "archived_task_activities_workspaces_archivedTaskActivities" FOREIGN KEY ("workspace_id") REFERENCES "workspaces" ("id") ON DELETE NO ACTION;
ALTER TABLE "archived_task_activity_tasks" ADD CONSTRAINT "archived_task_activity_tasks_archived_task_activities_archivedT" FOREIGN KEY ("archived_task_activity_id") REFERENCES "archived_task_activities" ("id") ON DELETE NO ACTION;
ALTER TABLE "archived_task_activity_tasks" ADD CONSTRAINT "archived_task_activity_tasks_tasks_archivedTaskActivityTasks" FOREIGN KEY ("task_id") REFERENCES "tasks" ("id") ON DELETE NO ACTION;
ALTER TABLE "archived_workspace_activities" ADD CONSTRAINT "archived_workspace_activities_activity_types_archivedWorkspaceA" FOREIGN KEY ("activity_type_id") REFERENCES "activity_types" ("id") ON DELETE NO ACTION;
ALTER TABLE "archived_workspace_activities" ADD CONSTRAINT "archived_workspace_activities_projects_archivedWorkspaceActivit" FOREIGN KEY ("project_id") REFERENCES "projects" ("id") ON DELETE NO ACTION;
ALTER TABLE "archived_workspace_activities" ADD CONSTRAINT "archived_workspace_activities_teammates_archivedWorkspaceActivi" FOREIGN KEY ("teammate_id") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "archived_workspace_activities" ADD CONSTRAINT "archived_workspace_activities_workspaces_archivedWorkspaceActiv" FOREIGN KEY ("workspace_id") REFERENCES "workspaces" ("id") ON DELETE NO ACTION;
ALTER TABLE "archived_workspace_activity_tasks" ADD CONSTRAINT "archived_workspace_activity_tasks_archived_workspace_activities" FOREIGN KEY ("archived_workspace_activity_id") REFERENCES "archived_workspace_activities" ("id") ON DELETE NO ACTION;
ALTER TABLE "archived_workspace_activity_tasks" ADD CONSTRAINT "archived_workspace_activity_tasks_tasks_archivedWorkspaceActivi" FOREIGN KEY ("task_id") REFERENCES "tasks" ("id") ON DELETE NO ACTION;
ALTER TABLE "deleted_project_tasks" ADD CONSTRAINT "deleted_project_tasks_projects_deletedProjectTasks" FOREIGN KEY ("project_id") REFERENCES "projects" ("id") ON DELETE NO ACTION;
ALTER TABLE "deleted_project_tasks" ADD CONSTRAINT "deleted_project_tasks_tasks_deletedProjectTasks" FOREIGN KEY ("task_id") REFERENCES "tasks" ("id") ON DELETE NO ACTION;
ALTER TABLE "deleted_task_activity_tasks" ADD CONSTRAINT "deleted_task_activity_tasks_tasks_deletedTaskActivityTasks" FOREIGN KEY ("task_id") REFERENCES "tasks" ("id") ON DELETE NO ACTION;
ALTER TABLE "deleted_tasks" ADD CONSTRAINT "deleted_tasks_tasks_deletedTasksRef" FOREIGN KEY ("task_id") REFERENCES "tasks" ("id") ON DELETE NO ACTION;
ALTER TABLE "deleted_tasks" ADD CONSTRAINT "deleted_tasks_workspaces_deletedTasksRef" FOREIGN KEY ("workspace_id") REFERENCES "workspaces" ("id") ON DELETE NO ACTION;
ALTER TABLE "deleted_teammate_tasks" ADD CONSTRAINT "deleted_teammate_tasks_tasks_deletedTeammateTasks" FOREIGN KEY ("task_id") REFERENCES "tasks" ("id") ON DELETE NO ACTION;
ALTER TABLE "deleted_teammate_tasks" ADD CONSTRAINT "deleted_teammate_tasks_teammates_deletedTeammateTasks" FOREIGN KEY ("teammate_id") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "deleted_teammate_tasks" ADD CONSTRAINT "deleted_teammate_tasks_workspaces_deletedTeammateTasks" FOREIGN KEY ("workspace_id") REFERENCES "workspaces" ("id") ON DELETE NO ACTION;
ALTER TABLE "deleted_workspace_activity_tasks" ADD CONSTRAINT "deleted_workspace_activity_tasks_tasks_deletedWorkspaceActivity" FOREIGN KEY ("task_id") REFERENCES "tasks" ("id") ON DELETE NO ACTION;
ALTER TABLE "favorite_projects" ADD CONSTRAINT "favorite_projects_projects_favoriteProjects" FOREIGN KEY ("project_id") REFERENCES "projects" ("id") ON DELETE NO ACTION;
ALTER TABLE "favorite_projects" ADD CONSTRAINT "favorite_projects_teammates_favoriteProjects" FOREIGN KEY ("teammate_id") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "favorite_workspaces" ADD CONSTRAINT "favorite_workspaces_teammates_favoriteWorkspaces" FOREIGN KEY ("teammate_id") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "favorite_workspaces" ADD CONSTRAINT "favorite_workspaces_workspaces_favoriteWorkspaces" FOREIGN KEY ("workspace_id") REFERENCES "workspaces" ("id") ON DELETE NO ACTION;
ALTER TABLE "project_base_colors" ADD CONSTRAINT "project_base_colors_colors_projectBaseColors" FOREIGN KEY ("color_id") REFERENCES "colors" ("id") ON DELETE NO ACTION;
ALTER TABLE "project_icons" ADD CONSTRAINT "project_icons_icons_projectIcons" FOREIGN KEY ("icon_id") REFERENCES "icons" ("id") ON DELETE NO ACTION;
ALTER TABLE "project_light_colors" ADD CONSTRAINT "project_light_colors_colors_projectLightColors" FOREIGN KEY ("color_id") REFERENCES "colors" ("id") ON DELETE NO ACTION;
ALTER TABLE "project_task_columns" ADD CONSTRAINT "project_task_columns_projects_projectTaskColumns" FOREIGN KEY ("project_id") REFERENCES "projects" ("id") ON DELETE NO ACTION;
ALTER TABLE "project_task_columns" ADD CONSTRAINT "project_task_columns_task_columns_projectTaskColumns" FOREIGN KEY ("task_column_id") REFERENCES "task_columns" ("id") ON DELETE NO ACTION;
ALTER TABLE "project_task_list_status" ADD CONSTRAINT "project_task_list_status_projects_projectTaskListStatuses" FOREIGN KEY ("project_id") REFERENCES "projects" ("id") ON DELETE NO ACTION;
ALTER TABLE "project_task_list_status" ADD CONSTRAINT "project_task_list_status_task_list_completed_status_projectTask" FOREIGN KEY ("task_list_completed_status_id") REFERENCES "task_list_completed_status" ("id") ON DELETE NO ACTION;
ALTER TABLE "project_task_list_status" ADD CONSTRAINT "project_task_list_status_task_list_sort_status_projectTaskListS" FOREIGN KEY ("task_list_sort_status_id") REFERENCES "task_list_sort_status" ("id") ON DELETE NO ACTION;
ALTER TABLE "project_task_sections" ADD CONSTRAINT "project_task_sections_projects_projectTaskSections" FOREIGN KEY ("project_id") REFERENCES "projects" ("id") ON DELETE NO ACTION;
ALTER TABLE "project_tasks" ADD CONSTRAINT "project_tasks_projects_projectTasks" FOREIGN KEY ("project_id") REFERENCES "projects" ("id") ON DELETE NO ACTION;
ALTER TABLE "project_tasks" ADD CONSTRAINT "project_tasks_project_task_sections_projectTasks" FOREIGN KEY ("project_task_section_id") REFERENCES "project_task_sections" ("id") ON DELETE NO ACTION;
ALTER TABLE "project_tasks" ADD CONSTRAINT "project_tasks_tasks_projectTasks" FOREIGN KEY ("task_id") REFERENCES "tasks" ("id") ON DELETE NO ACTION;
ALTER TABLE "project_teammates" ADD CONSTRAINT "project_teammates_projects_projectTeammates" FOREIGN KEY ("project_id") REFERENCES "projects" ("id") ON DELETE NO ACTION;
ALTER TABLE "project_teammates" ADD CONSTRAINT "project_teammates_teammates_projectTeammates" FOREIGN KEY ("teammate_id") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "projects" ADD CONSTRAINT "projects_project_base_colors_projects" FOREIGN KEY ("project_base_color_id") REFERENCES "project_base_colors" ("id") ON DELETE NO ACTION;
ALTER TABLE "projects" ADD CONSTRAINT "projects_project_icons_projects" FOREIGN KEY ("project_icon_id") REFERENCES "project_icons" ("id") ON DELETE NO ACTION;
ALTER TABLE "projects" ADD CONSTRAINT "projects_project_light_colors_projects" FOREIGN KEY ("project_light_color_id") REFERENCES "project_light_colors" ("id") ON DELETE NO ACTION;
ALTER TABLE "projects" ADD CONSTRAINT "projects_teammates_projects" FOREIGN KEY ("created_by") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "projects" ADD CONSTRAINT "projects_workspaces_projects" FOREIGN KEY ("workspace_id") REFERENCES "workspaces" ("id") ON DELETE NO ACTION;
ALTER TABLE "tags" ADD CONSTRAINT "tags_colors_tags" FOREIGN KEY ("color_id") REFERENCES "colors" ("id") ON DELETE NO ACTION;
ALTER TABLE "tags" ADD CONSTRAINT "tags_workspaces_tags" FOREIGN KEY ("workspace_id") REFERENCES "workspaces" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_activities" ADD CONSTRAINT "task_activities_activity_types_taskActivities" FOREIGN KEY ("activity_type_id") REFERENCES "activity_types" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_activities" ADD CONSTRAINT "task_activities_teammates_taskActivities" FOREIGN KEY ("teammate_id") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_activities" ADD CONSTRAINT "task_activities_workspaces_taskActivities" FOREIGN KEY ("workspace_id") REFERENCES "workspaces" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_activity_tasks" ADD CONSTRAINT "task_activity_tasks_tasks_taskActivityTasks" FOREIGN KEY ("task_id") REFERENCES "tasks" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_activity_tasks" ADD CONSTRAINT "task_activity_tasks_task_activities_taskActivityTasks" FOREIGN KEY ("task_activity_id") REFERENCES "task_activities" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_collaborators" ADD CONSTRAINT "task_collaborators_tasks_taskCollaborators" FOREIGN KEY ("task_id") REFERENCES "tasks" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_collaborators" ADD CONSTRAINT "task_collaborators_teammates_taskCollaborators" FOREIGN KEY ("teammate_id") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_feed_likes" ADD CONSTRAINT "task_feed_likes_tasks_taskFeedLikes" FOREIGN KEY ("task_id") REFERENCES "tasks" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_feed_likes" ADD CONSTRAINT "task_feed_likes_task_feeds_taskFeedLikes" FOREIGN KEY ("task_feed_id") REFERENCES "task_feeds" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_feed_likes" ADD CONSTRAINT "task_feed_likes_teammates_taskFeedLikes" FOREIGN KEY ("teammate_id") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_feeds" ADD CONSTRAINT "task_feeds_tasks_taskFeeds" FOREIGN KEY ("task_id") REFERENCES "tasks" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_feeds" ADD CONSTRAINT "task_feeds_teammates_taskFeeds" FOREIGN KEY ("teammate_id") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_files" ADD CONSTRAINT "task_files_file_types_taskFiles" FOREIGN KEY ("file_type_id") REFERENCES "file_types" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_files" ADD CONSTRAINT "task_files_projects_taskFiles" FOREIGN KEY ("project_id") REFERENCES "projects" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_files" ADD CONSTRAINT "task_files_tasks_taskFiles" FOREIGN KEY ("task_id") REFERENCES "tasks" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_files" ADD CONSTRAINT "task_files_task_feeds_taskFiles" FOREIGN KEY ("task_feed_id") REFERENCES "task_feeds" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_likes" ADD CONSTRAINT "task_likes_tasks_taskLikes" FOREIGN KEY ("task_id") REFERENCES "tasks" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_likes" ADD CONSTRAINT "task_likes_teammates_taskLikes" FOREIGN KEY ("teammate_id") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_likes" ADD CONSTRAINT "task_likes_workspaces_taskLikes" FOREIGN KEY ("workspace_id") REFERENCES "workspaces" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_priorities" ADD CONSTRAINT "task_priorities_colors_taskPriorities" FOREIGN KEY ("color_id") REFERENCES "colors" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_tags" ADD CONSTRAINT "task_tags_tags_taskTags" FOREIGN KEY ("tag_id") REFERENCES "tags" ("id") ON DELETE NO ACTION;
ALTER TABLE "task_tags" ADD CONSTRAINT "task_tags_tasks_taskTags" FOREIGN KEY ("task_id") REFERENCES "tasks" ("id") ON DELETE NO ACTION;
ALTER TABLE "tasks" ADD CONSTRAINT "tasks_tasks_subTasks" FOREIGN KEY ("task_parent_id") REFERENCES "tasks" ("id") ON DELETE SET NULL;
ALTER TABLE "tasks" ADD CONSTRAINT "tasks_task_priorities_tasks" FOREIGN KEY ("task_priority_id") REFERENCES "task_priorities" ("id") ON DELETE SET NULL;
ALTER TABLE "tasks" ADD CONSTRAINT "tasks_teammates_tasks" FOREIGN KEY ("assignee_id") REFERENCES "teammates" ("id") ON DELETE SET NULL;
ALTER TABLE "teammate_task_columns" ADD CONSTRAINT "teammate_task_columns_task_columns_teammateTaskColumns" FOREIGN KEY ("task_column_id") REFERENCES "task_columns" ("id") ON DELETE NO ACTION;
ALTER TABLE "teammate_task_columns" ADD CONSTRAINT "teammate_task_columns_teammates_teammateTaskColumns" FOREIGN KEY ("teammate_id") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "teammate_task_columns" ADD CONSTRAINT "teammate_task_columns_workspaces_teammateTaskColumns" FOREIGN KEY ("workspace_id") REFERENCES "workspaces" ("id") ON DELETE NO ACTION;
ALTER TABLE "teammate_task_list_status" ADD CONSTRAINT "teammate_task_list_status_task_list_completed_status_teammateTa" FOREIGN KEY ("task_list_completed_status_id") REFERENCES "task_list_completed_status" ("id") ON DELETE NO ACTION;
ALTER TABLE "teammate_task_list_status" ADD CONSTRAINT "teammate_task_list_status_task_list_sort_status_teammateTaskLis" FOREIGN KEY ("task_list_sort_status_id") REFERENCES "task_list_sort_status" ("id") ON DELETE NO ACTION;
ALTER TABLE "teammate_task_list_status" ADD CONSTRAINT "teammate_task_list_status_teammates_teammateTaskListStatuses" FOREIGN KEY ("teammate_id") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "teammate_task_list_status" ADD CONSTRAINT "teammate_task_list_status_workspaces_teammateTaskListStatuses" FOREIGN KEY ("workspace_id") REFERENCES "workspaces" ("id") ON DELETE NO ACTION;
ALTER TABLE "teammate_task_sections" ADD CONSTRAINT "teammate_task_sections_teammates_teammateTaskSections" FOREIGN KEY ("teammate_id") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "teammate_task_sections" ADD CONSTRAINT "teammate_task_sections_workspaces_teammateTaskSections" FOREIGN KEY ("workspace_id") REFERENCES "workspaces" ("id") ON DELETE NO ACTION;
ALTER TABLE "teammate_task_tab_status" ADD CONSTRAINT "teammate_task_tab_status_teammates_teammateTaskTabStatuses" FOREIGN KEY ("teammate_id") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "teammate_task_tab_status" ADD CONSTRAINT "teammate_task_tab_status_workspaces_teammateTaskTabStatuses" FOREIGN KEY ("workspace_id") REFERENCES "workspaces" ("id") ON DELETE NO ACTION;
ALTER TABLE "teammate_tasks" ADD CONSTRAINT "teammate_tasks_tasks_teammateTasks" FOREIGN KEY ("task_id") REFERENCES "tasks" ("id") ON DELETE NO ACTION;
ALTER TABLE "teammate_tasks" ADD CONSTRAINT "teammate_tasks_teammates_teammateTasks" FOREIGN KEY ("teammate_id") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "teammate_tasks" ADD CONSTRAINT "teammate_tasks_teammate_task_sections_teammateTasks" FOREIGN KEY ("teammate_task_section_id") REFERENCES "teammate_task_sections" ("id") ON DELETE NO ACTION;
ALTER TABLE "teammate_tasks" ADD CONSTRAINT "teammate_tasks_workspaces_teammateTasks" FOREIGN KEY ("workspace_id") REFERENCES "workspaces" ("id") ON DELETE NO ACTION;
ALTER TABLE "workspace_activities" ADD CONSTRAINT "workspace_activities_activity_types_workspaceActivities" FOREIGN KEY ("activity_type_id") REFERENCES "activity_types" ("id") ON DELETE NO ACTION;
ALTER TABLE "workspace_activities" ADD CONSTRAINT "workspace_activities_projects_workspaceActivities" FOREIGN KEY ("project_id") REFERENCES "projects" ("id") ON DELETE NO ACTION;
ALTER TABLE "workspace_activities" ADD CONSTRAINT "workspace_activities_teammates_workspaceActivities" FOREIGN KEY ("teammate_id") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "workspace_activities" ADD CONSTRAINT "workspace_activities_workspaces_workspaceActivities" FOREIGN KEY ("workspace_id") REFERENCES "workspaces" ("id") ON DELETE NO ACTION;
ALTER TABLE "workspace_activity_tasks" ADD CONSTRAINT "workspace_activity_tasks_tasks_workspaceActivityTasks" FOREIGN KEY ("task_id") REFERENCES "tasks" ("id") ON DELETE NO ACTION;
ALTER TABLE "workspace_activity_tasks" ADD CONSTRAINT "workspace_activity_tasks_workspace_activities_workspaceActivity" FOREIGN KEY ("workspace_activity_id") REFERENCES "workspace_activities" ("id") ON DELETE NO ACTION;
ALTER TABLE "workspace_teammates" ADD CONSTRAINT "workspace_teammates_teammates_workspaceTeammates" FOREIGN KEY ("teammate_id") REFERENCES "teammates" ("id") ON DELETE NO ACTION;
ALTER TABLE "workspace_teammates" ADD CONSTRAINT "workspace_teammates_workspaces_workspaceTeammates" FOREIGN KEY ("workspace_id") REFERENCES "workspaces" ("id") ON DELETE NO ACTION;
ALTER TABLE "workspaces" ADD CONSTRAINT "workspaces_teammates_workspaces" FOREIGN KEY ("created_by") REFERENCES "teammates" ("id") ON DELETE NO ACTION;

CREATE INDEX ON "archived_task_activities" ("activity_type_id");
CREATE INDEX ON "archived_task_activities" ("teammate_id");
CREATE INDEX ON "archived_task_activities" ("workspace_id");
CREATE INDEX ON "archived_task_activity_tasks" ("archived_task_activity_id");
CREATE INDEX ON "archived_task_activity_tasks" ("task_id");
CREATE INDEX ON "archived_workspace_activities" ("activity_type_id");
CREATE INDEX ON "archived_workspace_activities" ("project_id");
CREATE INDEX ON "archived_workspace_activities" ("teammate_id");
CREATE INDEX ON "archived_workspace_activities" ("workspace_id");
CREATE INDEX ON "archived_workspace_activity_tasks" ("archived_workspace_activity_id");
CREATE INDEX ON "archived_workspace_activity_tasks" ("task_id");
CREATE INDEX ON "deleted_project_tasks" ("project_id");
CREATE INDEX ON "deleted_project_tasks" ("task_id");
CREATE INDEX ON "deleted_task_activity_tasks" ("task_id");
CREATE INDEX ON "deleted_tasks" ("task_id");
CREATE INDEX ON "deleted_tasks" ("workspace_id");
CREATE INDEX ON "deleted_teammate_tasks" ("task_id");
CREATE INDEX ON "deleted_teammate_tasks" ("teammate_id");
CREATE INDEX ON "deleted_teammate_tasks" ("workspace_id");
CREATE INDEX ON "deleted_workspace_activity_tasks" ("task_id");
CREATE INDEX ON "favorite_projects" ("project_id");
CREATE INDEX ON "favorite_projects" ("teammate_id");
CREATE INDEX ON "favorite_workspaces" ("teammate_id");
CREATE INDEX ON "favorite_workspaces" ("workspace_id");
CREATE INDEX ON "project_base_colors" ("color_id");
CREATE INDEX ON "project_icons" ("icon_id");
CREATE INDEX ON "project_light_colors" ("color_id");
CREATE INDEX ON "project_task_columns" ("project_id");
CREATE INDEX ON "project_task_columns" ("task_column_id");
CREATE INDEX ON "project_task_list_status" ("project_id");
CREATE INDEX ON "project_task_list_status" ("task_list_completed_status_id");
CREATE INDEX ON "project_task_list_status" ("task_list_sort_status_id");
CREATE INDEX ON "project_task_sections" ("project_id");
CREATE INDEX ON "project_tasks" ("project_id");
CREATE INDEX ON "project_tasks" ("project_task_section_id");
CREATE INDEX ON "project_tasks" ("task_id");
CREATE INDEX ON "project_teammates" ("project_id");
CREATE INDEX ON "project_teammates" ("teammate_id");
CREATE INDEX ON "projects" ("project_base_color_id");
CREATE INDEX ON "projects" ("project_icon_id");
CREATE INDEX ON "projects" ("project_light_color_id");
CREATE INDEX ON "projects" ("created_by");
CREATE INDEX ON "projects" ("workspace_id");
CREATE INDEX ON "tags" ("color_id");
CREATE INDEX ON "tags" ("workspace_id");
CREATE INDEX ON "task_activities" ("activity_type_id");
CREATE INDEX ON "task_activities" ("teammate_id");
CREATE INDEX ON "task_activities" ("workspace_id");
CREATE INDEX ON "task_activity_tasks" ("task_id");
CREATE INDEX ON "task_activity_tasks" ("task_activity_id");
CREATE INDEX ON "task_collaborators" ("task_id");
CREATE INDEX ON "task_collaborators" ("teammate_id");
CREATE INDEX ON "task_feed_likes" ("task_id");
CREATE INDEX ON "task_feed_likes" ("task_feed_id");
CREATE INDEX ON "task_feed_likes" ("teammate_id");
CREATE INDEX ON "task_feeds" ("task_id");
CREATE INDEX ON "task_feeds" ("teammate_id");
CREATE INDEX ON "task_files" ("file_type_id");
CREATE INDEX ON "task_files" ("project_id");
CREATE INDEX ON "task_files" ("task_id");
CREATE INDEX ON "task_files" ("task_feed_id");
CREATE INDEX ON "task_likes" ("task_id");
CREATE INDEX ON "task_likes" ("teammate_id");
CREATE INDEX ON "task_likes" ("workspace_id");
CREATE INDEX ON "task_priorities" ("color_id");
CREATE INDEX ON "task_tags" ("tag_id");
CREATE INDEX ON "task_tags" ("task_id");
CREATE INDEX ON "tasks" ("task_parent_id");
CREATE INDEX ON "tasks" ("task_priority_id");
CREATE INDEX ON "tasks" ("assignee_id");
CREATE INDEX ON "teammate_task_columns" ("task_column_id");
CREATE INDEX ON "teammate_task_columns" ("teammate_id");
CREATE INDEX ON "teammate_task_columns" ("workspace_id");
CREATE INDEX ON "teammate_task_list_status" ("task_list_completed_status_id");
CREATE INDEX ON "teammate_task_list_status" ("task_list_sort_status_id");
CREATE INDEX ON "teammate_task_list_status" ("teammate_id");
CREATE INDEX ON "teammate_task_list_status" ("workspace_id");
CREATE INDEX ON "teammate_task_sections" ("teammate_id");
CREATE INDEX ON "teammate_task_sections" ("workspace_id");
CREATE INDEX ON "teammate_task_tab_status" ("teammate_id");
CREATE INDEX ON "teammate_task_tab_status" ("workspace_id");
CREATE INDEX ON "teammate_tasks" ("task_id");
CREATE INDEX ON "teammate_tasks" ("teammate_id");
CREATE INDEX ON "teammate_tasks" ("teammate_task_section_id");
CREATE INDEX ON "teammate_tasks" ("workspace_id");
CREATE INDEX ON "workspace_activities" ("activity_type_id");
CREATE INDEX ON "workspace_activities" ("project_id");
CREATE INDEX ON "workspace_activities" ("teammate_id");
CREATE INDEX ON "workspace_activities" ("workspace_id");
CREATE INDEX ON "workspace_activity_tasks" ("task_id");
CREATE INDEX ON "workspace_activity_tasks" ("workspace_activity_id");
CREATE INDEX ON "workspace_teammates" ("teammate_id");
CREATE INDEX ON "workspace_teammates" ("workspace_id");
CREATE INDEX ON "workspaces" ("created_by");
