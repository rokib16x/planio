-- Custom fields, saved views (planio_core::repo::fields, API domains/fields).
--
-- Fields live in a workspace library (`project_id` NULL, added to projects
-- through `project_custom_fields`) or belong to one project. Values are typed
-- columns of `task_custom_field_values` (one row per task and field; a cleared
-- value has no row), multi-select options in `task_custom_field_value_options`.
-- Values follow the task's privacy (they are only read through
-- `planio_task_visible`).

CREATE TABLE "custom_fields" (
  "id" varchar(64) PRIMARY KEY,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "project_id" varchar(64) REFERENCES "projects" ("id") ON DELETE CASCADE,
  "name" varchar(255) NOT NULL,
  "description" text NOT NULL DEFAULT '',
  "field_type" varchar(32) NOT NULL CHECK ("field_type" IN
    ('TEXT', 'NUMBER', 'CURRENCY', 'PERCENT', 'DATE', 'SINGLE_SELECT', 'MULTI_SELECT', 'PERSON', 'CHECKBOX', 'URL')),
  -- Numbers: `PLAIN` or `GROUPED` (thousands separators).
  "number_format" varchar(16) NOT NULL DEFAULT 'PLAIN' CHECK ("number_format" IN ('PLAIN', 'GROUPED')),
  -- A unit label for numbers (`h`, `pts`), the ISO currency code for currency.
  "unit" varchar(32) NOT NULL DEFAULT '',
  "decimals" smallint NOT NULL DEFAULT 0 CHECK ("decimals" BETWEEN 0 AND 6),
  "created_by" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  "archived_at" timestamptz,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "custom_fields" ("workspace_id");
CREATE INDEX ON "custom_fields" ("project_id");

CREATE TABLE "custom_field_options" (
  "id" varchar(64) PRIMARY KEY,
  "field_id" varchar(64) NOT NULL REFERENCES "custom_fields" ("id") ON DELETE CASCADE,
  "name" varchar(255) NOT NULL,
  "color" varchar(32) NOT NULL DEFAULT 'gray',
  "position" double precision NOT NULL,
  "archived" boolean NOT NULL DEFAULT false,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "custom_field_options" ("field_id", "position");

-- The fields of a project (its own and library fields), in order, with the
-- list column and board card settings.
CREATE TABLE "project_custom_fields" (
  "project_id" varchar(64) NOT NULL REFERENCES "projects" ("id") ON DELETE CASCADE,
  "field_id" varchar(64) NOT NULL REFERENCES "custom_fields" ("id") ON DELETE CASCADE,
  "position" double precision NOT NULL,
  "column_width" varchar(32) NOT NULL DEFAULT '',
  "column_order" integer NOT NULL DEFAULT 100,
  "column_visible" boolean NOT NULL DEFAULT true,
  "board_visible" boolean NOT NULL DEFAULT false,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY ("project_id", "field_id")
);
CREATE INDEX ON "project_custom_fields" ("field_id");

-- My Tasks columns of library fields, per teammate.
CREATE TABLE "teammate_custom_field_columns" (
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "field_id" varchar(64) NOT NULL REFERENCES "custom_fields" ("id") ON DELETE CASCADE,
  "column_width" varchar(32) NOT NULL DEFAULT '',
  "column_order" integer NOT NULL DEFAULT 100,
  "column_visible" boolean NOT NULL DEFAULT true,
  "board_visible" boolean NOT NULL DEFAULT false,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY ("teammate_id", "field_id")
);
CREATE INDEX ON "teammate_custom_field_columns" ("teammate_id", "workspace_id");

CREATE TABLE "task_custom_field_values" (
  "task_id" varchar(64) NOT NULL REFERENCES "tasks" ("id") ON DELETE CASCADE,
  "field_id" varchar(64) NOT NULL REFERENCES "custom_fields" ("id") ON DELETE CASCADE,
  "text_value" text,
  "number_value" double precision,
  "date_value" date,
  "bool_value" boolean,
  "teammate_id" varchar(64) REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "option_id" varchar(64) REFERENCES "custom_field_options" ("id") ON DELETE CASCADE,
  "updated_by" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY ("task_id", "field_id")
);
CREATE INDEX ON "task_custom_field_values" ("field_id");
CREATE INDEX ON "task_custom_field_values" ("option_id");

CREATE TABLE "task_custom_field_value_options" (
  "task_id" varchar(64) NOT NULL,
  "field_id" varchar(64) NOT NULL,
  "option_id" varchar(64) NOT NULL REFERENCES "custom_field_options" ("id") ON DELETE CASCADE,
  PRIMARY KEY ("task_id", "field_id", "option_id"),
  FOREIGN KEY ("task_id", "field_id") REFERENCES "task_custom_field_values" ("task_id", "field_id") ON DELETE CASCADE
);
CREATE INDEX ON "task_custom_field_value_options" ("option_id");

-- Saved views of a project (`project_id`) or of My Tasks (`project_id` NULL,
-- always personal): view type + filters, sort, grouping and columns
-- (`config`, see planio_core::models::fields::ViewConfig). Shared views are
-- visible to everyone who can see the project; personal ones to their owner.
-- `is_default`: the project's default view (shared views only, applied when
-- the project opens on that view type) or the owner's My Tasks default.
CREATE TABLE "saved_views" (
  "id" varchar(64) PRIMARY KEY,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "project_id" varchar(64) REFERENCES "projects" ("id") ON DELETE CASCADE,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "name" varchar(255) NOT NULL,
  "view_kind" varchar(16) NOT NULL CHECK ("view_kind" IN ('list', 'board', 'calendar', 'timeline')),
  "shared" boolean NOT NULL DEFAULT false,
  "is_default" boolean NOT NULL DEFAULT false,
  "config" jsonb NOT NULL,
  "position" double precision NOT NULL DEFAULT 0,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "saved_views" ("project_id");
CREATE INDEX ON "saved_views" ("workspace_id", "teammate_id");
CREATE UNIQUE INDEX "saved_views_project_default" ON "saved_views" ("project_id")
  WHERE "is_default" AND "project_id" IS NOT NULL;
CREATE UNIQUE INDEX "saved_views_my_tasks_default" ON "saved_views" ("workspace_id", "teammate_id")
  WHERE "is_default" AND "project_id" IS NULL;
