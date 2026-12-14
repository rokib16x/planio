-- Per-teammate preferences and session activity (settings page).
--
-- `data` is the preferences document (`planio_core::models::Preferences`,
-- camelCase JSON); keys that are missing take their default when read, so a
-- new preference needs no migration. `schema_version` is the document's
-- version; bump it only when a stored field changes meaning.
CREATE TABLE "teammate_preferences" (
  "teammate_id" varchar(64) PRIMARY KEY REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "schema_version" integer NOT NULL DEFAULT 1,
  "data" jsonb NOT NULL DEFAULT '{}'::jsonb,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);

-- When a session last refreshed its access token (the sessions list).
ALTER TABLE "sessions" ADD COLUMN "last_used_at" timestamptz NOT NULL DEFAULT now();
UPDATE "sessions" SET "last_used_at" = "created_at";
CREATE INDEX "sessions_teammate_active_idx" ON "sessions" ("teammate_id") WHERE "revoked_at" IS NULL;
