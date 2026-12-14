-- Work management: recurring tasks, project rules (automations), time
-- tracking and workload capacity. Logic lives in `planio_core::repo::automation`.
--
-- Rules react to changes through a queue filled by triggers
-- (`automation_events`), so every write path (GraphQL, MCP, imports, bulk
-- actions, other rules) is seen, and a background worker in each server
-- instance drains it with `FOR UPDATE SKIP LOCKED`. Rule actions run with the
-- session settings `planio.automation_rule` (the rule id) and
-- `planio.automation_depth` set, which the triggers copy onto the events they
-- enqueue: the worker skips events a rule caused itself and stops chains at a
-- fixed depth. `planio.actor` (the rule's author) is set too, for notification and history
-- triggers that want to attribute a change.

-- ---------------------------------------------------------------------------
-- Recurring tasks
-- ---------------------------------------------------------------------------

-- The repeat rule of a series, attached to its newest occurrence (`task_id`).
-- `rule` is a `planio_core::models::automation::RepeatRule` (JSON).
CREATE TABLE "task_recurrences" (
  "id" varchar(64) PRIMARY KEY,
  "task_id" varchar(64) NOT NULL UNIQUE REFERENCES "tasks" ("id") ON DELETE CASCADE,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "created_by" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "mode" varchar(16) NOT NULL CHECK ("mode" IN ('ON_COMPLETE', 'SCHEDULE')),
  "rule" jsonb NOT NULL,
  -- IANA name; dates are computed in it (DST-safe), from the creator's preference.
  "time_zone" text NOT NULL DEFAULT 'UTC',
  -- The first date of the series: the phase of "every N" intervals.
  "anchor_date" date NOT NULL,
  "copy_subtasks" boolean NOT NULL DEFAULT true,
  "until_date" date,
  "max_count" integer CHECK ("max_count" IS NULL OR "max_count" > 0),
  -- Occurrences so far, the first task included.
  "occurrences" integer NOT NULL DEFAULT 1,
  -- SCHEDULE mode: when the next occurrence is created.
  "next_run_at" timestamptz,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX "task_recurrences_next_run" ON "task_recurrences" ("next_run_at") WHERE "next_run_at" IS NOT NULL;
CREATE INDEX "task_recurrences_workspace" ON "task_recurrences" ("workspace_id");

-- One row per created occurrence. `source_task_id` is unique, so an
-- occurrence is created exactly once per task, whatever runs concurrently.
CREATE TABLE "task_recurrence_occurrences" (
  "id" varchar(64) PRIMARY KEY,
  "recurrence_id" varchar(64) NOT NULL REFERENCES "task_recurrences" ("id") ON DELETE CASCADE,
  "source_task_id" varchar(64) NOT NULL UNIQUE,
  "task_id" varchar(64) NOT NULL REFERENCES "tasks" ("id") ON DELETE CASCADE,
  "created_at" timestamptz NOT NULL DEFAULT now()
);

-- ---------------------------------------------------------------------------
-- Rules
-- ---------------------------------------------------------------------------

-- "When <trigger> (and <conditions>) then <actions>", per project. The JSON
-- shapes are `planio_core::models::automation::{Trigger, Condition, Action}`.
CREATE TABLE "automation_rules" (
  "id" varchar(64) PRIMARY KEY,
  "project_id" varchar(64) NOT NULL REFERENCES "projects" ("id") ON DELETE CASCADE,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "name" varchar(255) NOT NULL,
  "enabled" boolean NOT NULL DEFAULT true,
  "trigger" jsonb NOT NULL,
  "conditions" jsonb NOT NULL DEFAULT '[]',
  "actions" jsonb NOT NULL DEFAULT '[]',
  "created_by" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "run_count" integer NOT NULL DEFAULT 0,
  "error_count" integer NOT NULL DEFAULT 0,
  "last_run_at" timestamptz,
  "position" double precision NOT NULL DEFAULT 0,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX "automation_rules_project" ON "automation_rules" ("project_id") WHERE "enabled";

-- The run log (the newest runs per rule are kept).
CREATE TABLE "automation_rule_runs" (
  "id" varchar(64) PRIMARY KEY,
  "rule_id" varchar(64) NOT NULL REFERENCES "automation_rules" ("id") ON DELETE CASCADE,
  "task_id" varchar(64),
  "status" varchar(16) NOT NULL CHECK ("status" IN ('SUCCESS', 'ERROR', 'SKIPPED')),
  "event" varchar(32) NOT NULL,
  "message" text NOT NULL DEFAULT '',
  -- Human-readable summaries of the applied actions.
  "changes" jsonb NOT NULL DEFAULT '[]',
  "depth" integer NOT NULL DEFAULT 0,
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX "automation_rule_runs_rule" ON "automation_rule_runs" ("rule_id", "created_at" DESC);
CREATE INDEX "automation_rule_runs_task" ON "automation_rule_runs" ("task_id", "created_at" DESC);

-- Comments posted by rules ("Rule: <name>" instead of the author).
CREATE TABLE "automation_feed_attributions" (
  "task_feed_id" varchar(64) PRIMARY KEY REFERENCES "task_feeds" ("id") ON DELETE CASCADE,
  "rule_id" varchar(64),
  "rule_name" varchar(255) NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now()
);

-- The queue the triggers below fill and the worker drains.
CREATE TABLE "automation_events" (
  "id" bigserial PRIMARY KEY,
  "kind" varchar(32) NOT NULL,
  "task_id" varchar(64) NOT NULL,
  "project_id" varchar(64),
  "data" jsonb NOT NULL DEFAULT '{}',
  -- The rule whose action caused the change, and how deep in a chain it is.
  "rule_id" varchar(64),
  "depth" integer NOT NULL DEFAULT 0,
  "created_at" timestamptz NOT NULL DEFAULT now()
);

-- Due-date triggers fire once per rule, task and due date.
CREATE TABLE "automation_due_fired" (
  "rule_id" varchar(64) NOT NULL REFERENCES "automation_rules" ("id") ON DELETE CASCADE,
  "task_id" varchar(64) NOT NULL REFERENCES "tasks" ("id") ON DELETE CASCADE,
  "due_at" timestamptz NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY ("rule_id", "task_id", "due_at")
);

CREATE FUNCTION "planio_automation_enqueue"(p_kind text, p_task text, p_project text, p_data jsonb)
RETURNS void LANGUAGE plpgsql AS $$
BEGIN
  INSERT INTO "automation_events" ("kind", "task_id", "project_id", "data", "rule_id", "depth")
  VALUES (p_kind, p_task, p_project, COALESCE(p_data, '{}'::jsonb),
          NULLIF(current_setting('planio.automation_rule', true), ''),
          COALESCE(NULLIF(current_setting('planio.automation_depth', true), '')::int, 0));
  PERFORM pg_notify('planio_automation', '');
END $$;

-- Projects of a task that have enabled rules.
CREATE FUNCTION "planio_automation_projects"(p_task text) RETURNS SETOF text
LANGUAGE sql STABLE AS $$
  SELECT DISTINCT pt."project_id" FROM "project_tasks" pt
  WHERE pt."task_id" = p_task
    AND EXISTS (SELECT 1 FROM "automation_rules" r WHERE r."project_id" = pt."project_id" AND r."enabled")
$$;

CREATE FUNCTION "planio_automation_tasks_trg"() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
  p text;
BEGIN
  IF NEW."completed" AND NOT OLD."completed"
     AND EXISTS (SELECT 1 FROM "task_recurrences" r WHERE r."task_id" = NEW."id" AND r."mode" = 'ON_COMPLETE') THEN
    PERFORM "planio_automation_enqueue"('RECUR', NEW."id", NULL, '{}'::jsonb);
  END IF;
  FOR p IN SELECT * FROM "planio_automation_projects"(NEW."id") LOOP
    IF NEW."completed" IS DISTINCT FROM OLD."completed" THEN
      PERFORM "planio_automation_enqueue"(
        CASE WHEN NEW."completed" THEN 'COMPLETED' ELSE 'UNCOMPLETED' END, NEW."id", p, '{}'::jsonb);
    END IF;
    IF NEW."assignee_id" IS DISTINCT FROM OLD."assignee_id" THEN
      PERFORM "planio_automation_enqueue"('ASSIGNEE_CHANGED', NEW."id", p,
        jsonb_build_object('from', OLD."assignee_id", 'to', NEW."assignee_id"));
    END IF;
    IF NEW."task_priority_id" IS DISTINCT FROM OLD."task_priority_id" THEN
      PERFORM "planio_automation_enqueue"('PRIORITY_CHANGED', NEW."id", p,
        jsonb_build_object('from', OLD."task_priority_id", 'to', NEW."task_priority_id"));
    END IF;
  END LOOP;
  RETURN NULL;
END $$;
CREATE TRIGGER "planio_automation_tasks" AFTER UPDATE OF "completed", "assignee_id", "task_priority_id"
  ON "tasks" FOR EACH ROW EXECUTE FUNCTION "planio_automation_tasks_trg"();

CREATE FUNCTION "planio_automation_project_tasks_trg"() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF NOT EXISTS (SELECT 1 FROM "automation_rules" r WHERE r."project_id" = NEW."project_id" AND r."enabled") THEN
    RETURN NULL;
  END IF;
  IF TG_OP = 'INSERT' THEN
    PERFORM "planio_automation_enqueue"('TASK_ADDED', NEW."task_id", NEW."project_id",
      jsonb_build_object('sectionId', NEW."project_task_section_id"));
  ELSIF NEW."project_task_section_id" IS DISTINCT FROM OLD."project_task_section_id" THEN
    PERFORM "planio_automation_enqueue"('MOVED_TO_SECTION', NEW."task_id", NEW."project_id",
      jsonb_build_object('from', OLD."project_task_section_id", 'sectionId', NEW."project_task_section_id"));
  END IF;
  RETURN NULL;
END $$;
CREATE TRIGGER "planio_automation_project_tasks" AFTER INSERT OR UPDATE OF "project_task_section_id"
  ON "project_tasks" FOR EACH ROW EXECUTE FUNCTION "planio_automation_project_tasks_trg"();

CREATE FUNCTION "planio_automation_task_tags_trg"() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
  p text;
BEGIN
  FOR p IN SELECT * FROM "planio_automation_projects"(NEW."task_id") LOOP
    PERFORM "planio_automation_enqueue"('TAG_ADDED', NEW."task_id", p, jsonb_build_object('tagId', NEW."tag_id"));
  END LOOP;
  RETURN NULL;
END $$;
CREATE TRIGGER "planio_automation_task_tags" AFTER INSERT
  ON "task_tags" FOR EACH ROW EXECUTE FUNCTION "planio_automation_task_tags_trg"();

CREATE FUNCTION "planio_automation_task_feeds_trg"() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
  p text;
BEGIN
  IF NEW."is_first" THEN
    RETURN NULL;
  END IF;
  FOR p IN SELECT * FROM "planio_automation_projects"(NEW."task_id") LOOP
    PERFORM "planio_automation_enqueue"('COMMENT_ADDED', NEW."task_id", p,
      jsonb_build_object('feedId', NEW."id", 'teammateId', NEW."teammate_id"));
  END LOOP;
  RETURN NULL;
END $$;
CREATE TRIGGER "planio_automation_task_feeds" AFTER INSERT
  ON "task_feeds" FOR EACH ROW EXECUTE FUNCTION "planio_automation_task_feeds_trg"();

-- ---------------------------------------------------------------------------
-- Time tracking
-- ---------------------------------------------------------------------------

CREATE TABLE "task_time_estimates" (
  "task_id" varchar(64) PRIMARY KEY REFERENCES "tasks" ("id") ON DELETE CASCADE,
  "minutes" integer NOT NULL CHECK ("minutes" >= 0),
  "updated_by" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  "updated_at" timestamptz NOT NULL DEFAULT now()
);

-- Manual entries and timers (a running timer has `running` and `started_at`;
-- stopping it fills `duration_seconds`). One running timer per teammate.
CREATE TABLE "time_entries" (
  "id" varchar(64) PRIMARY KEY,
  "task_id" varchar(64) NOT NULL REFERENCES "tasks" ("id") ON DELETE CASCADE,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "entry_date" date NOT NULL,
  "duration_seconds" integer NOT NULL DEFAULT 0 CHECK ("duration_seconds" >= 0),
  "started_at" timestamptz,
  "running" boolean NOT NULL DEFAULT false,
  "note" text NOT NULL DEFAULT '',
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  CHECK (NOT "running" OR "started_at" IS NOT NULL)
);
CREATE UNIQUE INDEX "time_entries_one_running" ON "time_entries" ("teammate_id") WHERE "running";
CREATE INDEX "time_entries_task" ON "time_entries" ("task_id");
CREATE INDEX "time_entries_workspace_date" ON "time_entries" ("workspace_id", "entry_date");

-- ---------------------------------------------------------------------------
-- Workload
-- ---------------------------------------------------------------------------

-- Weekly capacity per teammate and workspace (tasks or hours); missing rows
-- take the default (`repo::automation::workload::DEFAULT_CAPACITY`).
CREATE TABLE "workload_capacities" (
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "unit" varchar(16) NOT NULL CHECK ("unit" IN ('TASKS', 'HOURS')),
  "per_week" double precision NOT NULL CHECK ("per_week" >= 0),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY ("workspace_id", "teammate_id")
);
