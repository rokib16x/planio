-- Synthetic data for query-performance work (docs/PERFORMANCE.md).
--
-- Run on a seeded database (`cargo run -p planio-server --bin planio-seed`):
--   psql "$DATABASE_URL" -v ON_ERROR_STOP=1 -f scripts/perf/generate.sql
--
-- Adds to the demo workspace: 20 teammates, 40 projects (5 private) with 4
-- sections each, 50 000 tasks (40 000 in projects, 10 000 subtasks; ~3 000
-- assigned to the demo teammate's My Tasks: ~900), 100 000 comments, 20 000
-- collaborators, 30 tags on 30 000 tasks, and 5 000 inbox activities.
-- Ids are `<prefix>PERF<n>` so the rows are easy to find and delete.

\set ON_ERROR_STOP on
BEGIN;

CREATE TEMP TABLE ctx AS
SELECT (SELECT id FROM teammates WHERE email = 'demo@planio.dev') AS demo,
       (SELECT w.id FROM workspaces w
        ORDER BY (SELECT count(*) FROM projects p WHERE p.workspace_id = w.id) DESC, w.id LIMIT 1) AS ws;

-- Teammates (no password: they can't log in) with a My Tasks section each.
INSERT INTO teammates (id, name, email, image)
SELECT '0ACPERF' || lpad(g::text, 6, '0'), 'Perf Teammate ' || g, 'perf' || g || '@planio.dev', ''
FROM generate_series(1, 20) g;
INSERT INTO workspace_teammates (id, role, is_owner, teammate_id, workspace_id)
SELECT '0ALPERF' || lpad(g::text, 6, '0'), 'Member', false, '0ACPERF' || lpad(g::text, 6, '0'), ctx.ws
FROM generate_series(1, 20) g, ctx;
INSERT INTO teammate_task_sections (id, name, assigned, teammate_id, workspace_id)
SELECT '0AXPERF' || lpad(g::text, 6, '0'), 'Recently assigned', true, '0ACPERF' || lpad(g::text, 6, '0'), ctx.ws
FROM generate_series(1, 20) g, ctx;

CREATE TEMP TABLE people AS
SELECT row_number() OVER (ORDER BY t.id) - 1 AS n, t.id
FROM teammates t JOIN workspace_teammates wt ON wt.teammate_id = t.id
WHERE wt.workspace_id = (SELECT ws FROM ctx);

-- Projects: 40, every 8th private (the demo teammate is in half of those).
INSERT INTO projects (id, name, description, description_title, project_base_color_id,
                      project_icon_id, project_light_color_id, created_by, workspace_id, is_private)
SELECT '0AGPERF' || lpad(g::text, 6, '0'), 'Perf project ' || g, '{}'::jsonb, '',
       (SELECT id FROM project_base_colors ORDER BY id LIMIT 1),
       (SELECT id FROM project_icons ORDER BY id LIMIT 1),
       (SELECT id FROM project_light_colors ORDER BY id LIMIT 1),
       ctx.demo, ctx.ws, g % 8 = 0
FROM generate_series(1, 40) g, ctx;
INSERT INTO project_teammates (id, role, is_owner, project_id, teammate_id)
SELECT '0AHPERF' || lpad(g::text, 6, '0'), '', true, '0AGPERF' || lpad(g::text, 6, '0'), ctx.demo
FROM generate_series(1, 40) g, ctx WHERE g % 16 <> 0;
INSERT INTO project_task_sections (id, name, project_id)
SELECT '0AYPERF' || lpad(p::text, 3, '0') || s, 'Section ' || s, '0AGPERF' || lpad(p::text, 6, '0')
FROM generate_series(1, 40) p, generate_series(1, 4) s;

-- 50 000 tasks: 1..40 000 in projects, 40 001..50 000 subtasks.
INSERT INTO tasks (id, created_by, name, description, completed, completed_at, due_date,
                   assignee_id, task_parent_id, position, created_at)
SELECT '0BAPERF' || lpad(g::text, 6, '0'),
       (SELECT id FROM people WHERE n = g % (SELECT count(*) FROM people)),
       'Perf task ' || g || ' ' || (ARRAY['design','review','deploy','write','fix','plan','test','ship'])[1 + g % 8],
       '{}'::jsonb,
       g % 3 = 0, CASE WHEN g % 3 = 0 THEN now() - (g % 90) * interval '1 day' END,
       CASE WHEN g % 4 = 0 THEN now() + (g % 60 - 20) * interval '1 day' END,
       CASE WHEN g % 2 = 0 THEN (SELECT id FROM people WHERE n = (g / 2) % (SELECT count(*) FROM people)) END,
       CASE WHEN g > 40000 THEN '0BAPERF' || lpad((1 + (g * 7) % 40000)::text, 6, '0') END,
       g, now() - (g % 365) * interval '1 day'
FROM generate_series(1, 50000) g;

-- Project placements.
INSERT INTO project_tasks (id, project_id, project_task_section_id, task_id, position)
SELECT '0BCPERF' || lpad(g::text, 6, '0'),
       '0AGPERF' || lpad((1 + g % 40)::text, 6, '0'),
       '0AYPERF' || lpad((1 + g % 40)::text, 3, '0') || (1 + (g / 40) % 4),
       '0BAPERF' || lpad(g::text, 6, '0'), g
FROM generate_series(1, 40000) g;

-- My Tasks: every assigned top-level task is in its assignee's My Tasks.
INSERT INTO teammate_tasks (id, task_id, teammate_id, teammate_task_section_id, workspace_id, position)
SELECT '0BBPERF' || lpad(substr(t.id, 8)::text, 6, '0'), t.id, t.assignee_id,
       (SELECT s.id FROM teammate_task_sections s
        WHERE s.teammate_id = t.assignee_id AND s.workspace_id = ctx.ws ORDER BY s.position, s.id LIMIT 1),
       ctx.ws, substr(t.id, 8)::int
FROM tasks t, ctx
WHERE t.id LIKE '0BAPERF%' AND t.assignee_id IS NOT NULL AND t.task_parent_id IS NULL;

-- Comments, collaborators, tags.
INSERT INTO task_feeds (id, task_id, teammate_id, description, created_at)
SELECT '0BHPERF' || lpad(g::text, 7, '0'), '0BAPERF' || lpad((1 + (g * 13) % 50000)::text, 6, '0'),
       (SELECT id FROM people WHERE n = g % (SELECT count(*) FROM people)),
       '{"type":"doc","content":[{"type":"paragraph","content":[{"type":"text","text":"comment"}]}]}'::jsonb,
       now() - (g % 300) * interval '1 hour'
FROM generate_series(1, 100000) g;
INSERT INTO task_collaborators (id, task_id, teammate_id)
SELECT '0BGPERF' || lpad(g::text, 6, '0'), '0BAPERF' || lpad((1 + (g * 17) % 50000)::text, 6, '0'),
       (SELECT id FROM people WHERE n = (g * 3) % (SELECT count(*) FROM people))
FROM generate_series(1, 20000) g;
INSERT INTO tags (id, name, color_id, workspace_id)
SELECT '0BEPERF' || lpad(g::text, 6, '0'), 'perf-tag-' || g, (SELECT id FROM colors ORDER BY id LIMIT 1), ctx.ws
FROM generate_series(1, 30) g, ctx;
INSERT INTO task_tags (id, tag_id, task_id)
SELECT '0BFPERF' || lpad(g::text, 6, '0'), '0BEPERF' || lpad((1 + g % 30)::text, 6, '0'),
       '0BAPERF' || lpad(g::text, 6, '0')
FROM generate_series(1, 30000) g;

-- Inbox: 5 000 workspace activities with 3 tasks each, 5 000 task activities.
INSERT INTO workspace_activities (id, activity_type_id, project_id, teammate_id, workspace_id, created_at)
SELECT '0BPPERF' || lpad(g::text, 6, '0'), (SELECT id FROM activity_types ORDER BY id LIMIT 1),
       '0AGPERF' || lpad((1 + g % 40)::text, 6, '0'),
       (SELECT id FROM people WHERE n = g % (SELECT count(*) FROM people)), ctx.ws,
       now() - g * interval '10 minutes'
FROM generate_series(1, 5000) g, ctx;
INSERT INTO workspace_activity_tasks (id, task_id, workspace_activity_id)
SELECT '0BQPERF' || lpad((g * 3 + k)::text, 6, '0'), '0BAPERF' || lpad((1 + (g * 3 + k) % 40000)::text, 6, '0'),
       '0BPPERF' || lpad(g::text, 6, '0')
FROM generate_series(1, 5000) g, generate_series(0, 2) k;
INSERT INTO task_activities (id, activity_type_id, teammate_id, workspace_id, created_at)
SELECT '0BNPERF' || lpad(g::text, 6, '0'), (SELECT id FROM activity_types ORDER BY id LIMIT 1),
       (SELECT id FROM people WHERE n = g % (SELECT count(*) FROM people)), ctx.ws,
       now() - g * interval '7 minutes'
FROM generate_series(1, 5000) g, ctx;
INSERT INTO task_activity_tasks (id, task_id, task_activity_id)
SELECT '0BOPERF' || lpad(g::text, 6, '0'), '0BAPERF' || lpad((1 + (g * 11) % 50000)::text, 6, '0'),
       '0BNPERF' || lpad(g::text, 6, '0')
FROM generate_series(1, 5000) g;

COMMIT;
ANALYZE;

SELECT (SELECT count(*) FROM tasks) AS tasks, (SELECT count(*) FROM teammate_tasks) AS teammate_tasks,
       (SELECT count(*) FROM teammate_tasks tt JOIN ctx ON tt.teammate_id = ctx.demo) AS demo_my_tasks,
       (SELECT count(*) FROM project_tasks) AS project_tasks, (SELECT count(*) FROM task_feeds) AS comments;
