-- Planning (Planio-only): timeline dates, task kinds and dependencies; project
-- privacy, archive and trash; status updates, briefs and links; calendar feeds.
--
-- Visibility: a project is hidden from a teammate when it is in the trash, or
-- private and they are not one of its members (`project_teammates`). A task is
-- hidden when the first task up its parent chain that is placed in a project
-- is only placed in hidden projects, unless the teammate is the task's
-- assignee, creator or a collaborator. The generated API applies these to every
-- `x`/`xs`/`node` query and edge (see scripts/gen_graphql.py, `VISIBILITY`).

ALTER TABLE "tasks" ADD COLUMN "start_date" timestamptz;
ALTER TABLE "tasks" ADD COLUMN "task_kind" varchar(32) NOT NULL DEFAULT 'TASK';
ALTER TABLE "tasks" ADD CONSTRAINT "tasks_task_kind_check" CHECK ("task_kind" IN ('TASK', 'MILESTONE', 'APPROVAL'));

ALTER TABLE "projects" ADD COLUMN "is_private" boolean NOT NULL DEFAULT false;
ALTER TABLE "projects" ADD COLUMN "archived_at" timestamptz;
ALTER TABLE "projects" ADD COLUMN "deleted_at" timestamptz;
-- Templates are projects to start new projects from ("Use a template").
ALTER TABLE "projects" ADD COLUMN "is_template" boolean NOT NULL DEFAULT false;
-- The tab a project opens on ("Save layout as default"): list, board, timeline, ...
ALTER TABLE "projects" ADD COLUMN "default_view" varchar(32);
CREATE INDEX "projects_deleted_at" ON "projects" ("deleted_at") WHERE "deleted_at" IS NOT NULL;
CREATE INDEX "project_teammates_project_teammate" ON "project_teammates" ("project_id", "teammate_id");
CREATE INDEX "task_collaborators_task_teammate" ON "task_collaborators" ("task_id", "teammate_id");

-- True when the project exists and `p_viewer` may not see it.
CREATE FUNCTION "planio_project_hidden"(p_project text, p_viewer text) RETURNS boolean
LANGUAGE sql STABLE AS $$
  SELECT EXISTS (
    SELECT 1 FROM "projects" p
    WHERE p."id" = p_project
      AND (p."deleted_at" IS NOT NULL
           OR (p."is_private" AND NOT EXISTS (
                 SELECT 1 FROM "project_teammates" pt
                 WHERE pt."project_id" = p."id" AND pt."teammate_id" = p_viewer))))
$$;

CREATE FUNCTION "planio_project_visible"(p_project text, p_viewer text) RETURNS boolean
LANGUAGE sql STABLE AS $$
  SELECT NOT "planio_project_hidden"(p_project, p_viewer)
$$;

-- True unless the task exists and `p_viewer` may not see it (see above).
CREATE FUNCTION "planio_task_visible"(p_task text, p_viewer text) RETURNS boolean
LANGUAGE plpgsql STABLE AS $$
DECLARE
  cur text := p_task;
  depth int := 0;
  t record;
BEGIN
  SELECT "assignee_id", "created_by" INTO t FROM "tasks" WHERE "id" = p_task;
  IF NOT FOUND THEN
    RETURN true;
  END IF;
  IF t."assignee_id" = p_viewer OR t."created_by" = p_viewer THEN
    RETURN true;
  END IF;
  IF EXISTS (SELECT 1 FROM "task_collaborators" c WHERE c."task_id" = p_task AND c."teammate_id" = p_viewer) THEN
    RETURN true;
  END IF;
  LOOP
    IF EXISTS (SELECT 1 FROM "project_tasks" pt WHERE pt."task_id" = cur) THEN
      RETURN EXISTS (
        SELECT 1 FROM "project_tasks" pt
        WHERE pt."task_id" = cur AND NOT "planio_project_hidden"(pt."project_id", p_viewer));
    END IF;
    -- A task in the trash keeps the privacy of the projects it was in.
    IF EXISTS (SELECT 1 FROM "deleted_project_tasks" d WHERE d."task_id" = cur) THEN
      RETURN EXISTS (
        SELECT 1 FROM "deleted_project_tasks" d
        WHERE d."task_id" = cur AND NOT "planio_project_hidden"(d."project_id", p_viewer));
    END IF;
    SELECT "task_parent_id" INTO cur FROM "tasks" WHERE "id" = cur;
    depth := depth + 1;
    IF cur IS NULL OR depth > 64 THEN
      RETURN true;
    END IF;
  END LOOP;
END
$$;

-- "Task A depends on task B" (B blocks A).
CREATE TABLE "task_dependencies" (
  "id" varchar(64) PRIMARY KEY,
  "task_id" varchar(64) NOT NULL REFERENCES "tasks" ("id") ON DELETE CASCADE,
  "depends_on_task_id" varchar(64) NOT NULL REFERENCES "tasks" ("id") ON DELETE CASCADE,
  "created_by" varchar(64) NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  CONSTRAINT "task_dependencies_not_self" CHECK ("task_id" <> "depends_on_task_id"),
  CONSTRAINT "task_dependencies_unique" UNIQUE ("task_id", "depends_on_task_id")
);
CREATE INDEX ON "task_dependencies" ("depends_on_task_id");

CREATE TABLE "project_status_updates" (
  "id" varchar(64) PRIMARY KEY,
  "project_id" varchar(64) NOT NULL REFERENCES "projects" ("id") ON DELETE CASCADE,
  "author_id" varchar(64) NOT NULL,
  "status" varchar(32) NOT NULL CHECK ("status" IN ('ON_TRACK', 'AT_RISK', 'OFF_TRACK', 'ON_HOLD', 'COMPLETE')),
  "title" varchar(255) NOT NULL DEFAULT '',
  "note" text NOT NULL DEFAULT '',
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "project_status_updates" ("project_id", "created_at");

CREATE TABLE "project_briefs" (
  "project_id" varchar(64) PRIMARY KEY REFERENCES "projects" ("id") ON DELETE CASCADE,
  "body" text NOT NULL DEFAULT '',
  "updated_by" varchar(64) NOT NULL,
  "updated_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE "project_links" (
  "id" varchar(64) PRIMARY KEY,
  "project_id" varchar(64) NOT NULL REFERENCES "projects" ("id") ON DELETE CASCADE,
  "title" varchar(255) NOT NULL,
  "url" text NOT NULL,
  "created_by" varchar(64) NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "project_links" ("project_id", "created_at");

-- Secret iCalendar feed URLs (`/ical/<token>.ics`), one per teammate and project.
CREATE TABLE "project_calendar_feeds" (
  "id" varchar(64) PRIMARY KEY,
  "project_id" varchar(64) NOT NULL REFERENCES "projects" ("id") ON DELETE CASCADE,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "token" varchar(128) NOT NULL UNIQUE,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  CONSTRAINT "project_calendar_feeds_unique" UNIQUE ("project_id", "teammate_id")
);
