-- My Tasks calendar feeds and images in workspace messages (Planio-only;
-- rows are read and written by hand-written repo code, not generated).

-- A teammate's secret iCalendar feed of their My Tasks in one workspace
-- (`GET /ical/<token>.ics`, like `project_calendar_feeds`): the tasks assigned
-- to them there that have a due date and that they may see.
CREATE TABLE "my_tasks_calendar_feeds" (
  "id" varchar(64) PRIMARY KEY,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "token" varchar(128) NOT NULL UNIQUE,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  CONSTRAINT "my_tasks_calendar_feeds_unique" UNIQUE ("teammate_id", "workspace_id")
);

-- Images pasted or dropped into workspace messages (threads, replies, edits)
-- are stored as `message_image` objects of the workspace: only its members may
-- download them (`media::access`).
ALTER TABLE "media_objects" DROP CONSTRAINT IF EXISTS "media_objects_purpose_check";
ALTER TABLE "media_objects" ADD CONSTRAINT "media_objects_purpose_check"
  CHECK ("purpose" IN ('attachment', 'avatar', 'workspace_icon', 'project_cover', 'link_preview', 'message_image'));
