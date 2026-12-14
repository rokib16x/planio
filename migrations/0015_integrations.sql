-- Integrations & productivity (Planio-only, `planio_core::repo::integrations`):
-- command-palette recent items, intake forms and their submissions, outgoing
-- webhooks and their delivery log, importer jobs, and project / workspace docs
-- with version history. Ids use the `0I?` prefixes.

-- Command palette: what a teammate opened recently, per workspace.
CREATE TABLE "palette_recent_items" (
  "id" varchar(64) PRIMARY KEY,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  -- task | project | person | portfolio | goal | saved_search | doc | page
  "kind" varchar(32) NOT NULL,
  "target_id" varchar(255) NOT NULL,
  "visited_at" timestamptz NOT NULL DEFAULT now(),
  UNIQUE ("teammate_id", "workspace_id", "kind", "target_id")
);
CREATE INDEX ON "palette_recent_items" ("teammate_id", "workspace_id", "visited_at" DESC);

-- Intake forms: a public (or members-only) form that creates tasks in a project.
CREATE TABLE "intake_forms" (
  "id" varchar(64) PRIMARY KEY,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "project_id" varchar(64) NOT NULL REFERENCES "projects" ("id") ON DELETE CASCADE,
  "title" varchar(255) NOT NULL,
  "description" text NOT NULL DEFAULT '',
  -- [{ id, kind, label, help, required, options[], mapTo }] (see repo docs)
  "fields" jsonb NOT NULL DEFAULT '[]',
  "is_enabled" boolean NOT NULL DEFAULT false,
  "members_only" boolean NOT NULL DEFAULT false,
  -- Defaults for created tasks (a field mapped to the same target wins).
  "section_id" varchar(64) REFERENCES "project_task_sections" ("id") ON DELETE SET NULL,
  "assignee_id" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  "tag_ids" jsonb NOT NULL DEFAULT '[]',
  "confirmation_message" text NOT NULL DEFAULT '',
  "created_by" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "intake_forms" ("project_id");
CREATE INDEX ON "intake_forms" ("workspace_id");

CREATE TABLE "intake_form_submissions" (
  "id" varchar(64) PRIMARY KEY,
  "form_id" varchar(64) NOT NULL REFERENCES "intake_forms" ("id") ON DELETE CASCADE,
  "task_id" varchar(64) REFERENCES "tasks" ("id") ON DELETE SET NULL,
  "submitter_id" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  "submitter_email" text NOT NULL DEFAULT '',
  -- [{ fieldId, label, value, files[] }]
  "answers" jsonb NOT NULL DEFAULT '[]',
  -- SHA-256 of the client address (rate limiting; the address is not stored).
  "client_hash" varchar(64) NOT NULL DEFAULT '',
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "intake_form_submissions" ("form_id", "created_at" DESC);
CREATE INDEX ON "intake_form_submissions" ("client_hash", "created_at");

-- Outgoing webhooks (workspace admins).
CREATE TABLE "webhooks" (
  "id" varchar(64) PRIMARY KEY,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "created_by" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "url" text NOT NULL,
  "description" text NOT NULL DEFAULT '',
  "events" text[] NOT NULL DEFAULT '{}',
  -- HMAC-SHA256 key (`whsec_…`); needed in clear to sign deliveries.
  "secret" text NOT NULL,
  "is_enabled" boolean NOT NULL DEFAULT true,
  "consecutive_failures" integer NOT NULL DEFAULT 0,
  "disabled_reason" text NOT NULL DEFAULT '',
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "webhooks" ("workspace_id");

CREATE TABLE "webhook_deliveries" (
  "id" varchar(64) PRIMARY KEY,
  "webhook_id" varchar(64) NOT NULL REFERENCES "webhooks" ("id") ON DELETE CASCADE,
  "event_type" varchar(64) NOT NULL,
  -- Same event seen by several server instances is enqueued once.
  "dedupe_key" text NOT NULL,
  "payload" jsonb NOT NULL,
  -- pending | sending | succeeded | failed
  "status" varchar(16) NOT NULL DEFAULT 'pending',
  "attempts" integer NOT NULL DEFAULT 0,
  "next_attempt_at" timestamptz NOT NULL DEFAULT now(),
  "locked_until" timestamptz,
  "response_code" integer,
  "response_body" text NOT NULL DEFAULT '',
  "latency_ms" integer,
  "error" text NOT NULL DEFAULT '',
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "delivered_at" timestamptz,
  UNIQUE ("webhook_id", "dedupe_key")
);
CREATE INDEX ON "webhook_deliveries" ("webhook_id", "created_at" DESC);
CREATE INDEX "webhook_deliveries_due" ON "webhook_deliveries" ("next_attempt_at")
  WHERE "status" IN ('pending', 'sending');

-- Importers (Trello, Jira, Asana, Monday CSV and Trello JSON).
CREATE TABLE "import_jobs" (
  "id" varchar(64) PRIMARY KEY,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "project_id" varchar(64) NOT NULL REFERENCES "projects" ("id") ON DELETE CASCADE,
  "created_by" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "source" varchar(32) NOT NULL,
  "file_name" text NOT NULL DEFAULT '',
  "content_hash" varchar(64) NOT NULL,
  -- The uploaded file, cleared once the job has finished.
  "content" text NOT NULL DEFAULT '',
  "mapping" jsonb NOT NULL DEFAULT '{}',
  -- queued | running | succeeded | failed
  "status" varchar(16) NOT NULL DEFAULT 'queued',
  "total" integer NOT NULL DEFAULT 0,
  "processed" integer NOT NULL DEFAULT 0,
  "report" jsonb NOT NULL DEFAULT '{}',
  "error" text NOT NULL DEFAULT '',
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "started_at" timestamptz,
  "finished_at" timestamptz
);
CREATE INDEX ON "import_jobs" ("project_id", "created_at" DESC);
CREATE INDEX ON "import_jobs" ("status", "created_at");

-- Rows already imported into a project (re-runs skip them).
CREATE TABLE "import_items" (
  "project_id" varchar(64) NOT NULL REFERENCES "projects" ("id") ON DELETE CASCADE,
  "source" varchar(32) NOT NULL,
  "external_key" text NOT NULL,
  "task_id" varchar(64) NOT NULL REFERENCES "tasks" ("id") ON DELETE CASCADE,
  "job_id" varchar(64) REFERENCES "import_jobs" ("id") ON DELETE SET NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY ("project_id", "source", "external_key")
);

-- Docs: rich-text pages of a project (`project_id`) or of the workspace.
CREATE TABLE "docs" (
  "id" varchar(64) PRIMARY KEY,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "project_id" varchar(64) REFERENCES "projects" ("id") ON DELETE CASCADE,
  "parent_id" varchar(64) REFERENCES "docs" ("id") ON DELETE CASCADE,
  "title" varchar(255) NOT NULL DEFAULT '',
  "body" jsonb NOT NULL,
  "position" double precision NOT NULL DEFAULT 0,
  "version" integer NOT NULL DEFAULT 1,
  "created_by" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  "updated_by" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "docs" ("workspace_id", "project_id");
CREATE INDEX ON "docs" ("parent_id");

CREATE TABLE "doc_versions" (
  "id" varchar(64) PRIMARY KEY,
  "doc_id" varchar(64) NOT NULL REFERENCES "docs" ("id") ON DELETE CASCADE,
  "version" integer NOT NULL,
  "title" varchar(255) NOT NULL,
  "body" jsonb NOT NULL,
  "created_by" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "doc_versions" ("doc_id", "created_at" DESC);
