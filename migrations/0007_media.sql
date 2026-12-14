-- Media (Planio-only): stored objects, workspace icons, project covers and link
-- attachments. Rows are read and written by `planio_core::repo::media`; the
-- structs are hand-written there (not generated).

-- Every object written to the storage backend (local disk or S3-compatible) by
-- an upload: task attachments, avatars, workspace icons, project covers and
-- link-preview images. Downloads (`GET /uploads/{key}`) are authorized from
-- this row: avatars for any signed-in teammate, everything else for members of
-- `workspace_id`. `thumbnails` lists the generated variants
-- (`[{ "size": 256, "key": "thumbs/….webp", "contentType": "image/webp", … }]`).
CREATE TABLE "media_objects" (
  "key" varchar(255) PRIMARY KEY,
  "purpose" text NOT NULL CHECK ("purpose" IN ('attachment', 'avatar', 'workspace_icon', 'project_cover', 'link_preview')),
  "workspace_id" varchar(64) REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "uploaded_by" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  "name" varchar(255) NOT NULL DEFAULT '',
  "content_type" varchar(255) NOT NULL,
  "size" bigint NOT NULL,
  "width" integer,
  "height" integer,
  "animated" boolean NOT NULL DEFAULT false,
  "thumbnails" jsonb NOT NULL DEFAULT '[]',
  "created_at" timestamptz NOT NULL DEFAULT now(),
  CHECK ("purpose" = 'avatar' OR "workspace_id" IS NOT NULL)
);
CREATE INDEX ON "media_objects" ("workspace_id");

-- A workspace's icon (an uploaded `workspace_icon` object); the UI falls back to
-- the workspace's initial/color when there is none.
CREATE TABLE "workspace_media" (
  "workspace_id" varchar(64) PRIMARY KEY REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "icon_key" varchar(255) REFERENCES "media_objects" ("key") ON DELETE SET NULL,
  "updated_by" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  "updated_at" timestamptz NOT NULL DEFAULT now()
);

-- A project's cover image (an uploaded `project_cover` object); the UI falls
-- back to the project's color and icon when there is none.
CREATE TABLE "project_media" (
  "project_id" varchar(64) PRIMARY KEY REFERENCES "projects" ("id") ON DELETE CASCADE,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "cover_key" varchar(255) REFERENCES "media_objects" ("key") ON DELETE SET NULL,
  "updated_by" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  "updated_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "project_media" ("workspace_id");

-- Link attachments of a task: any URL ("Attach a link", with a server-side
-- preview) or a file picked in Dropbox, Google Drive, Box or OneDrive/SharePoint
-- (stored as its shareable link). `deleted_at` is set by `deleteTaskLink` so Undo
-- (`undeleteTaskLink`) can bring the row back; the media sweep removes rows
-- deleted more than a day ago, with their stored preview images.
CREATE TABLE "task_links" (
  "id" varchar(64) PRIMARY KEY,
  "task_id" varchar(64) NOT NULL REFERENCES "tasks" ("id") ON DELETE CASCADE,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "url" text NOT NULL,
  "title" varchar(512) NOT NULL DEFAULT '',
  "description" text NOT NULL DEFAULT '',
  "site_name" varchar(255) NOT NULL DEFAULT '',
  "provider" text NOT NULL DEFAULT 'link' CHECK ("provider" IN ('link', 'dropbox', 'google_drive', 'box', 'onedrive')),
  "image_key" varchar(255) REFERENCES "media_objects" ("key") ON DELETE SET NULL,
  "favicon_key" varchar(255) REFERENCES "media_objects" ("key") ON DELETE SET NULL,
  "created_by" varchar(64) NOT NULL REFERENCES "teammates" ("id"),
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "deleted_at" timestamptz
);
CREATE INDEX ON "task_links" ("task_id");
CREATE INDEX ON "task_links" ("workspace_id");

-- A board card's cover image: an image the task has (an attachment or a link
-- attachment's preview). Removed with the image.
CREATE TABLE "task_covers" (
  "task_id" varchar(64) PRIMARY KEY REFERENCES "tasks" ("id") ON DELETE CASCADE,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "media_key" varchar(255) NOT NULL REFERENCES "media_objects" ("key") ON DELETE CASCADE,
  "updated_by" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  "updated_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "task_covers" ("workspace_id");

-- Attachments of tasks that are only in My Tasks: their `task_files.project_id`
-- is '' (the API checks that a non-empty project is in the task's workspace).
ALTER TABLE "task_files" DROP CONSTRAINT "task_files_projects_taskFiles";
