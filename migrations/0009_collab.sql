-- Workspace collaboration and administration (Planio-only, `planio_core::repo::collab`):
-- workspace roles and invites, soft-deleted workspaces, portfolios, goals,
-- saved searches, workspace messages and Inbox read state.

-- Roles: `workspace_teammates.role` is one of Owner / Admin / Member / Guest
-- (an empty or unknown role reads as Member; `is_owner` wins). Normalize the
-- existing rows.
UPDATE "workspace_teammates" SET "role" = 'Owner' WHERE "is_owner";
UPDATE "workspace_teammates" SET "role" = 'Member'
  WHERE NOT "is_owner" AND lower("role") NOT IN ('admin', 'member', 'guest');
UPDATE "workspace_teammates" SET "role" = initcap(lower("role")) WHERE NOT "is_owner";

-- Invites: a link with a random token (only its SHA-256 is stored).
CREATE TABLE "workspace_invites" (
  "id" varchar(64) PRIMARY KEY,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "email" text NOT NULL,
  "role" varchar(32) NOT NULL CHECK ("role" IN ('Admin', 'Member', 'Guest')),
  "token_hash" text NOT NULL UNIQUE,
  "invited_by" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "expires_at" timestamptz NOT NULL,
  "accepted_at" timestamptz,
  "accepted_by" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  "revoked_at" timestamptz,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "workspace_invites" ("workspace_id");
-- At most one pending invite per email and workspace.
CREATE UNIQUE INDEX "workspace_invites_pending_key" ON "workspace_invites" ("workspace_id", lower("email"))
  WHERE "accepted_at" IS NULL AND "revoked_at" IS NULL;

-- Soft-deleted workspaces: the memberships move here (so the workspace
-- disappears for everyone) and come back on restore within 30 days.
CREATE TABLE "workspace_deletions" (
  "workspace_id" varchar(64) PRIMARY KEY REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "deleted_by" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "members" jsonb NOT NULL,
  "deleted_at" timestamptz NOT NULL DEFAULT now(),
  "restore_until" timestamptz NOT NULL
);

-- Portfolios: groups of projects with an owner and a due date.
CREATE TABLE "portfolios" (
  "id" varchar(64) PRIMARY KEY,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "name" varchar(255) NOT NULL,
  "description" text NOT NULL DEFAULT '',
  "color" varchar(64) NOT NULL DEFAULT 'teal.400',
  "owner_id" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  "due_date" timestamptz,
  "created_by" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "portfolios" ("workspace_id");

CREATE TABLE "portfolio_projects" (
  "portfolio_id" varchar(64) NOT NULL REFERENCES "portfolios" ("id") ON DELETE CASCADE,
  "project_id" varchar(64) NOT NULL REFERENCES "projects" ("id") ON DELETE CASCADE,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY ("portfolio_id", "project_id")
);

CREATE TABLE "portfolio_members" (
  "portfolio_id" varchar(64) NOT NULL REFERENCES "portfolios" ("id") ON DELETE CASCADE,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY ("portfolio_id", "teammate_id")
);

-- Goals: owner, time period, status, progress (manual or computed), sub-goals.
CREATE TABLE "goals" (
  "id" varchar(64) PRIMARY KEY,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "parent_goal_id" varchar(64) REFERENCES "goals" ("id") ON DELETE CASCADE,
  "name" varchar(255) NOT NULL,
  "description" text NOT NULL DEFAULT '',
  "owner_id" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  "time_period" varchar(64) NOT NULL DEFAULT '',
  "due_date" timestamptz,
  "status" varchar(32) NOT NULL DEFAULT 'ON_TRACK'
    CHECK ("status" IN ('ON_TRACK', 'AT_RISK', 'OFF_TRACK', 'ACHIEVED', 'PARTIAL', 'MISSED', 'DROPPED')),
  "progress_source" varchar(32) NOT NULL DEFAULT 'MANUAL'
    CHECK ("progress_source" IN ('MANUAL', 'PROJECTS', 'TASKS', 'SUB_GOALS')),
  "manual_progress" double precision NOT NULL DEFAULT 0 CHECK ("manual_progress" BETWEEN 0 AND 100),
  "created_by" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "goals" ("workspace_id");
CREATE INDEX ON "goals" ("parent_goal_id");

CREATE TABLE "goal_projects" (
  "goal_id" varchar(64) NOT NULL REFERENCES "goals" ("id") ON DELETE CASCADE,
  "project_id" varchar(64) NOT NULL REFERENCES "projects" ("id") ON DELETE CASCADE,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY ("goal_id", "project_id")
);

CREATE TABLE "goal_tasks" (
  "goal_id" varchar(64) NOT NULL REFERENCES "goals" ("id") ON DELETE CASCADE,
  "task_id" varchar(64) NOT NULL REFERENCES "tasks" ("id") ON DELETE CASCADE,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY ("goal_id", "task_id")
);

-- Status updates / comments on a goal (`status` NULL: a plain comment).
CREATE TABLE "goal_updates" (
  "id" varchar(64) PRIMARY KEY,
  "goal_id" varchar(64) NOT NULL REFERENCES "goals" ("id") ON DELETE CASCADE,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "status" varchar(32),
  "body" text NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "goal_updates" ("goal_id", "created_at");

-- Saved searches (per teammate and workspace); `filters` is the search input as JSON.
CREATE TABLE "saved_searches" (
  "id" varchar(64) PRIMARY KEY,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "name" varchar(255) NOT NULL,
  "filters" jsonb NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "saved_searches" ("workspace_id", "teammate_id");

-- Workspace messages: threads (`parent_id` NULL, with a title) and their replies.
CREATE TABLE "workspace_messages" (
  "id" varchar(64) PRIMARY KEY,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "parent_id" varchar(64) REFERENCES "workspace_messages" ("id") ON DELETE CASCADE,
  "title" varchar(255) NOT NULL DEFAULT '',
  "body" jsonb NOT NULL,
  "author_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "edited" boolean NOT NULL DEFAULT false,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "workspace_messages" ("workspace_id", "created_at");
CREATE INDEX ON "workspace_messages" ("parent_id", "created_at");

CREATE TABLE "workspace_message_likes" (
  "message_id" varchar(64) NOT NULL REFERENCES "workspace_messages" ("id") ON DELETE CASCADE,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY ("message_id", "teammate_id")
);

-- Inbox: which entries a teammate has read (for "Unread only").
CREATE TABLE "activity_reads" (
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "activity_id" varchar(64) NOT NULL,
  "read_at" timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY ("teammate_id", "activity_id")
);
