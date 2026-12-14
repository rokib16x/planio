-- EXPLAIN ANALYZE of the hottest queries (as the server sends them), for the
-- demo teammate on a database filled by scripts/perf/generate.sql:
--   psql "$DATABASE_URL" -f scripts/perf/explain.sql
-- Each query runs 3 times first so the timings are warm-cache.

\set QUIET on
\pset pager off
SELECT id AS demo FROM teammates WHERE email = 'demo@planio.dev' \gset
SELECT w.id AS ws FROM workspaces w
 ORDER BY (SELECT count(*) FROM projects p WHERE p.workspace_id = w.id) DESC, w.id LIMIT 1 \gset
SELECT string_agg(id, ',') AS sections FROM teammate_task_sections
 WHERE teammate_id = :'demo' AND workspace_id = :'ws' \gset
SELECT string_agg(task_id, ',') AS my_task_ids FROM (
  SELECT task_id FROM teammate_tasks WHERE teammate_id = :'demo' AND workspace_id = :'ws' LIMIT 1000) x \gset
SELECT string_agg(id, ',') AS board_sections FROM project_task_sections WHERE project_id = '0AGPERF000001' \gset
SELECT string_agg(task_id, ',') AS board_task_ids FROM (
  SELECT task_id FROM project_tasks WHERE project_id = '0AGPERF000001') x \gset

\echo '== 1. My Tasks: teammate_tasks of the sections (visibility per row)'
EXPLAIN (ANALYZE, BUFFERS, SUMMARY)
SELECT t.* FROM "teammate_tasks" t
WHERE t."teammate_task_section_id" = ANY(string_to_array(:'sections', ','))
  AND planio_task_visible(t."task_id", :'demo')
ORDER BY t."position", t."created_at", t."id";

\echo '== 2. My Tasks: the tasks (DataLoader, ~900 ids)'
EXPLAIN (ANALYZE, BUFFERS, SUMMARY)
SELECT t.* FROM "tasks" t
WHERE t."id" = ANY(string_to_array(:'my_task_ids', ','))
  AND planio_task_visible(t."id", :'demo');

\echo '== 3. Board: project_tasks of the sections'
EXPLAIN (ANALYZE, BUFFERS, SUMMARY)
SELECT t.* FROM "project_tasks" t
WHERE t."project_task_section_id" = ANY(string_to_array(:'board_sections', ','))
  AND planio_project_visible(t."project_id", :'demo')
ORDER BY t."position", t."created_at", t."id";

\echo '== 4. Board cards: comments of 1000 tasks (task_feeds loader)'
EXPLAIN (ANALYZE, BUFFERS, SUMMARY)
SELECT t.* FROM "task_feeds" t
WHERE t."task_id" = ANY(string_to_array(:'board_task_ids', ','))
  AND planio_task_visible(t."task_id", :'demo')
ORDER BY t."id";

\echo '== 5. Subtasks of 1000 tasks'
EXPLAIN (ANALYZE, BUFFERS, SUMMARY)
SELECT t.* FROM "tasks" t
WHERE t."task_parent_id" = ANY(string_to_array(:'board_task_ids', ','))
  AND planio_task_visible(t."id", :'demo')
ORDER BY t."position", t."created_at", t."id";

\echo '== 6. Project list: projects of the workspace'
EXPLAIN (ANALYZE, BUFFERS, SUMMARY)
SELECT t.* FROM "projects" t
WHERE t."workspace_id" = :'ws' AND planio_project_visible(t."id", :'demo')
ORDER BY t."id" ASC LIMIT 101;

\echo '== 7. Inbox: activity feed'
EXPLAIN (ANALYZE, BUFFERS, SUMMARY)
SELECT t1.id, t1.type, t1.updated_at FROM (
  SELECT task_activities.id AS id, activity_types.type_code AS type, task_activities.updated_at AS updated_at
  FROM task_activities
  LEFT JOIN activity_types ON task_activities.activity_type_id = activity_types.id
  WHERE task_activities.workspace_id = :'ws'
    AND EXISTS (SELECT 1 FROM task_activity_tasks
                WHERE task_activity_tasks.task_activity_id = task_activities.id
                  AND planio_task_visible(task_activity_tasks.task_id, :'demo'))
  UNION
  SELECT workspace_activities.id, activity_types.type_code, workspace_activities.updated_at
  FROM workspace_activities
  LEFT JOIN activity_types ON workspace_activities.activity_type_id = activity_types.id
  WHERE workspace_activities.workspace_id = :'ws'
    AND planio_project_visible(workspace_activities.project_id, :'demo')
    AND EXISTS (SELECT 1 FROM workspace_activity_tasks
                WHERE workspace_activity_tasks.workspace_activity_id = workspace_activities.id)
) AS t1
ORDER BY t1.updated_at, t1.id;

\echo '== 8. Inbox: count of workspace activities'
EXPLAIN (ANALYZE, BUFFERS, SUMMARY)
SELECT COUNT(*) FROM "workspace_activities" t
WHERE t."workspace_id" = :'ws' AND planio_project_visible(t."project_id", :'demo');

\echo '== 9. Search: tasks by name (pre-0012 query shape)'
EXPLAIN (ANALYZE, BUFFERS, SUMMARY)
WITH visible AS (
  SELECT pt.task_id FROM project_tasks pt JOIN projects p ON p.id = pt.project_id WHERE p.workspace_id = :'ws'
  UNION SELECT tt.task_id FROM teammate_tasks tt WHERE tt.workspace_id = :'ws' AND tt.teammate_id = :'demo')
SELECT t.* FROM tasks t JOIN visible v ON v.task_id = t.id
WHERE planio_task_visible(t.id, :'demo')
  AND (t.name ILIKE '%deploy%' OR t.description::text ILIKE '%deploy%') AND t.completed = false
ORDER BY t.due_date ASC NULLS LAST, t.created_at, t.id LIMIT 200;

\echo '== 10. Visibility: planio_task_visible over 10 000 tasks'
EXPLAIN (ANALYZE, BUFFERS, SUMMARY)
SELECT count(*) FROM tasks t WHERE t.id LIKE '0BAPERF04%' AND planio_task_visible(t.id, :'demo');

\echo '== 11. Search: a selective term (pre-0012 query shape)'
EXPLAIN (ANALYZE, BUFFERS, SUMMARY)
WITH visible AS (
  SELECT pt.task_id FROM project_tasks pt JOIN projects p ON p.id = pt.project_id WHERE p.workspace_id = :'ws'
  UNION SELECT tt.task_id FROM teammate_tasks tt WHERE tt.workspace_id = :'ws' AND tt.teammate_id = :'demo')
SELECT t.* FROM tasks t JOIN visible v ON v.task_id = t.id
WHERE planio_task_visible(t.id, :'demo')
  AND (t.name ILIKE '%task 4217 %' OR t.description::text ILIKE '%task 4217 %') AND t.completed = false
ORDER BY t.due_date ASC NULLS LAST, t.created_at, t.id LIMIT 200;

\echo '== 12. Quick search: task names'
EXPLAIN (ANALYZE, BUFFERS, SUMMARY)
SELECT t.id, t.name FROM tasks t
WHERE t.name ILIKE '%task 4217%' AND planio_task_visible(t.id, :'demo')
ORDER BY t.name LIMIT 20;

\echo '== 13. Membership check (most requests)'
EXPLAIN (ANALYZE, BUFFERS, SUMMARY)
SELECT EXISTS (SELECT 1 FROM workspace_teammates WHERE teammate_id = :'demo' AND workspace_id = :'ws');

\echo '== 14. My Tasks of a workspace (teammate + workspace)'
EXPLAIN (ANALYZE, BUFFERS, SUMMARY)
SELECT tt.task_id FROM teammate_tasks tt WHERE tt.teammate_id = :'demo' AND tt.workspace_id = :'ws';

\echo '== 15. Search: tasks by name (current query shape)'
EXPLAIN (ANALYZE, BUFFERS, SUMMARY)
SELECT t.* FROM tasks t
WHERE (EXISTS (SELECT 1 FROM project_tasks pt JOIN projects p ON p.id = pt.project_id
               WHERE pt.task_id = t.id AND p.workspace_id = :'ws')
       OR EXISTS (SELECT 1 FROM teammate_tasks tt
                  WHERE tt.task_id = t.id AND tt.workspace_id = :'ws' AND tt.teammate_id = :'demo'))
  AND planio_task_visible(t.id, :'demo')
  AND (t.name ILIKE '%deploy%' OR t.description::text ILIKE '%deploy%') AND t.completed = false
ORDER BY t.due_date ASC NULLS LAST, t.created_at, t.id LIMIT 200;

\echo '== 16. Search: a selective term (current query shape)'
EXPLAIN (ANALYZE, BUFFERS, SUMMARY)
SELECT t.* FROM tasks t
WHERE (EXISTS (SELECT 1 FROM project_tasks pt JOIN projects p ON p.id = pt.project_id
               WHERE pt.task_id = t.id AND p.workspace_id = :'ws')
       OR EXISTS (SELECT 1 FROM teammate_tasks tt
                  WHERE tt.task_id = t.id AND tt.workspace_id = :'ws' AND tt.teammate_id = :'demo'))
  AND planio_task_visible(t.id, :'demo')
  AND (t.name ILIKE '%task 4217 %' OR t.description::text ILIKE '%task 4217 %') AND t.completed = false
ORDER BY t.due_date ASC NULLS LAST, t.created_at, t.id LIMIT 200;
