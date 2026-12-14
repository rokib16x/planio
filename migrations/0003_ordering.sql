-- Persistent, shared manual order for tasks, sections and subtasks.
--
-- Scheme: `position double precision`, ascending, ordered by
-- `(position, created_at, id)` inside a list. Moving an item writes only that
-- row: its new position is the midpoint of its new neighbours (or one past the
-- first/last). When the gap between two neighbours gets too small for a
-- midpoint, the server renumbers that one list 1, 2, 3, ... (see
-- `planio_core::repo::ordering`).
--
-- Lists (the "scope" of a position):
--   teammate_tasks          per teammate_task_section_id
--   project_tasks           per project_task_section_id
--   teammate_task_sections  per (teammate_id, workspace_id)
--   project_task_sections   per project_id
--   tasks                   per task_parent_id (subtask order; top-level tasks
--                           share the NULL list, which nothing displays)

ALTER TABLE "teammate_tasks" ADD COLUMN "position" double precision;
ALTER TABLE "project_tasks" ADD COLUMN "position" double precision;
ALTER TABLE "teammate_task_sections" ADD COLUMN "position" double precision;
ALTER TABLE "project_task_sections" ADD COLUMN "position" double precision;
ALTER TABLE "tasks" ADD COLUMN "position" double precision;

-- Trashed placements remember where they were, so undo puts them back.
ALTER TABLE "deleted_teammate_tasks" ADD COLUMN "teammate_task_position" double precision;
ALTER TABLE "deleted_project_tasks" ADD COLUMN "project_task_position" double precision;

-- Backfill from the order the app showed so far: tasks by the task's creation
-- time, sections and subtasks by their own creation time (ties by id).
UPDATE "teammate_tasks" AS x SET "position" = r.n
FROM (
  SELECT tt.id, row_number() OVER (
    PARTITION BY tt.teammate_task_section_id ORDER BY t.created_at, tt.id) AS n
  FROM "teammate_tasks" tt LEFT JOIN "tasks" t ON t.id = tt.task_id
) AS r
WHERE r.id = x.id;

UPDATE "project_tasks" AS x SET "position" = r.n
FROM (
  SELECT pt.id, row_number() OVER (
    PARTITION BY pt.project_task_section_id ORDER BY t.created_at, pt.id) AS n
  FROM "project_tasks" pt LEFT JOIN "tasks" t ON t.id = pt.task_id
) AS r
WHERE r.id = x.id;

UPDATE "teammate_task_sections" AS x SET "position" = r.n
FROM (
  SELECT id, row_number() OVER (PARTITION BY teammate_id, workspace_id ORDER BY created_at, id) AS n
  FROM "teammate_task_sections"
) AS r
WHERE r.id = x.id;

UPDATE "project_task_sections" AS x SET "position" = r.n
FROM (
  SELECT id, row_number() OVER (PARTITION BY project_id ORDER BY created_at, id) AS n
  FROM "project_task_sections"
) AS r
WHERE r.id = x.id;

UPDATE "tasks" AS x SET "position" = r.n
FROM (
  SELECT id, row_number() OVER (PARTITION BY task_parent_id ORDER BY created_at, id) AS n
  FROM "tasks"
) AS r
WHERE r.id = x.id;

ALTER TABLE "teammate_tasks" ALTER COLUMN "position" SET NOT NULL;
ALTER TABLE "project_tasks" ALTER COLUMN "position" SET NOT NULL;
ALTER TABLE "teammate_task_sections" ALTER COLUMN "position" SET NOT NULL;
ALTER TABLE "project_task_sections" ALTER COLUMN "position" SET NOT NULL;
ALTER TABLE "tasks" ALTER COLUMN "position" SET NOT NULL;

-- Ordered reads of one list, and the max/min lookups of appends.
CREATE INDEX "teammate_tasks_section_position" ON "teammate_tasks" ("teammate_task_section_id", "position");
CREATE INDEX "project_tasks_section_position" ON "project_tasks" ("project_task_section_id", "position");
CREATE INDEX "teammate_task_sections_position" ON "teammate_task_sections" ("teammate_id", "workspace_id", "position");
CREATE INDEX "project_task_sections_position" ON "project_task_sections" ("project_id", "position");
CREATE INDEX "tasks_parent_position" ON "tasks" ("task_parent_id", "position");

-- Every insert that does not set a position goes to the end of its list, so
-- all create paths (API, onboarding, seed, restores) agree without each one
-- computing it. TG_ARGV names the scope columns of the table.
CREATE FUNCTION "planio_append_position"() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
  col text;
  col_is_null boolean;
  cond text := '';
BEGIN
  IF NEW."position" IS NOT NULL THEN
    RETURN NEW;
  END IF;
  FOREACH col IN ARRAY TG_ARGV LOOP
    EXECUTE format('SELECT ($1).%I IS NULL', col) INTO col_is_null USING NEW;
    IF col_is_null THEN
      cond := cond || format(' AND %I IS NULL', col);
    ELSE
      cond := cond || format(' AND %1$I = ($1).%1$I', col);
    END IF;
  END LOOP;
  EXECUTE format('SELECT COALESCE(MAX("position"), 0) + 1 FROM %I.%I WHERE true%s',
                 TG_TABLE_SCHEMA, TG_TABLE_NAME, cond)
    INTO NEW."position" USING NEW;
  RETURN NEW;
END
$$;

CREATE TRIGGER "teammate_tasks_append_position" BEFORE INSERT ON "teammate_tasks"
  FOR EACH ROW EXECUTE FUNCTION "planio_append_position"('teammate_task_section_id');
CREATE TRIGGER "project_tasks_append_position" BEFORE INSERT ON "project_tasks"
  FOR EACH ROW EXECUTE FUNCTION "planio_append_position"('project_task_section_id');
CREATE TRIGGER "teammate_task_sections_append_position" BEFORE INSERT ON "teammate_task_sections"
  FOR EACH ROW EXECUTE FUNCTION "planio_append_position"('teammate_id', 'workspace_id');
CREATE TRIGGER "project_task_sections_append_position" BEFORE INSERT ON "project_task_sections"
  FOR EACH ROW EXECUTE FUNCTION "planio_append_position"('project_id');
CREATE TRIGGER "tasks_append_position" BEFORE INSERT ON "tasks"
  FOR EACH ROW EXECUTE FUNCTION "planio_append_position"('task_parent_id');
