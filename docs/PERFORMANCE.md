# Query performance

How the hot queries were measured and what migration `0012_ops.sql` changed.

## Reproduce

```bash
createdb planio_perf    # or: psql … -c 'CREATE DATABASE planio_perf'
DATABASE_URL=postgres://planio:planio@localhost:5433/planio_perf cargo run -p planio-server --bin planio-seed
psql postgres://planio:planio@localhost:5433/planio_perf -f scripts/perf/generate.sql
DATABASE_URL=postgres://planio:planio@localhost:5433/planio_perf scripts/perf/timings.sh   # medians
psql postgres://planio:planio@localhost:5433/planio_perf -f scripts/perf/explain.sql        # full plans
```

`generate.sql` adds to the demo workspace 20 teammates, 40 projects (5
private), 50 000 tasks (40 000 in projects, 10 000 subtasks, ~900 in the demo
teammate's My Tasks), 100 000 comments, 20 000 collaborators, 30 000 task tags
and 10 000 inbox activities. The queries in `explain.sql` are the statements
the server sends (taken from the Postgres log with
`log_min_duration_statement = 0` while loading My Tasks, a project list and
board, the Inbox, Home and search as the demo teammate).

## Results

Postgres 18 (Docker, Apple M-series), warm cache, median of 7 runs, demo teammate:

| Query | Before | After |
|---|---:|---:|
| My Tasks: `teammate_tasks` of the sections (visibility per row) | 5.0 ms | 5.0 ms |
| My Tasks: tasks by id (DataLoader, ~900 ids) | 5.3 ms | 5.1 ms |
| Board: `project_tasks` of the sections | 3.9 ms | 3.9 ms |
| Board cards: comments of 1 000 tasks | 43.9 ms | 44.1 ms |
| Subtasks of 1 000 tasks | 8.0 ms | 8.0 ms |
| Project list | 0.2 ms | 0.2 ms |
| Inbox: activity feed (all 9 500 rows) | 139.6 ms | 139.5 ms |
| Inbox: count of workspace activities | 18.0 ms | 18.1 ms |
| **Search, selective term** (`task 4217`) | **34.5 ms** | **0.4 ms** |
| Search, common term (`deploy`, 6 000 hits) | 123.3 ms | 114.4 ms |
| **Quick search on task names** | **16.6 ms** | **0.7 ms** |
| My Tasks of a teammate in a workspace | 0.9 ms | 0.3 ms |
| Membership check | 0.01 ms | 0.01 ms |
| `planio_task_visible` over 10 000 tasks | 233 ms | 233 ms |

What changed:

- `pg_trgm` GIN indexes on `tasks.name` and `tasks.description::text`, which
  serve the `ILIKE '%…%'` filters of search and the generated `nameContains`
  filters (before: a sequential scan of all tasks).
- `collab::search` filters the workspace's tasks with `EXISTS` semi-joins
  instead of joining a CTE of every task of the workspace, so a selective text
  filter drives the plan (the "before" column is the old query shape without
  the indexes).
- `teammate_tasks (teammate_id, workspace_id)` for My Tasks / search / calendar
  feeds.

Tried and not kept (no measurable gain): covering indexes
`project_tasks (task_id, project_id)` and `task_activity_tasks (task_activity_id,
task_id)`, and a rewrite of `planio_task_visible` folding its probes into fewer
statements (equal results for every teammate, ~10 % slower).

## Where the time goes now

The remaining cost is the per-row visibility check (`planio_task_visible`,
~20 µs per call): it runs once per *row*, so loaders that return several rows
per task (comments, likes, tags) repeat it, and the Inbox feed evaluates it for
every activity of the workspace because the query is not paginated. Two
follow-ups would help more than any index:

1. Inbox: paginate the activity feed (`ORDER BY updated_at DESC LIMIT n` with an
   index on `(workspace_id, updated_at)`), so only one page is checked.
2. Generated loaders: check visibility once per distinct key
   (`task_id = ANY(SELECT k FROM unnest($1) k WHERE planio_task_visible(k, $2))`)
   instead of once per row (`scripts/gen_graphql.py`).

Page loads in a debug build are dominated by server rendering and the
~110 MB debug wasm bundle, not by the database: the slowest page in the run
above spent under 0.6 s in Postgres in total.
