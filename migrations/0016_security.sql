-- Security and administration (Planio-only, `planio_core::repo::security`):
-- two-factor authentication, single sign-on identities, workspace security
-- policies, the audit log, data exports, guest access expiry, and tenant
-- isolation in the visibility functions. Rows are read and written by
-- hand-written repo code, not generated.

-- ---------------------------------------------------------------------------
-- Two-factor authentication (TOTP, RFC 6238)
-- ---------------------------------------------------------------------------

-- One authenticator per teammate. `secret` is the TOTP key encrypted with a
-- key derived from AUTH_SECRET (`security::crypto`). `enabled_at` is NULL while
-- an enrollment waits for its first code. `last_step` is the last accepted
-- 30-second time step, so a code can't be used twice.
CREATE TABLE "two_factor_totp" (
  "teammate_id" varchar(64) PRIMARY KEY REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "secret" text NOT NULL,
  "enabled_at" timestamptz,
  "last_step" bigint NOT NULL DEFAULT 0,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);

-- One-time recovery codes (SHA-256 of the normalized code).
CREATE TABLE "two_factor_recovery_codes" (
  "id" varchar(64) PRIMARY KEY,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "code_hash" text NOT NULL,
  "used_at" timestamptz,
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "two_factor_recovery_codes" ("teammate_id");

-- "Remember this device for 30 days": a random cookie token, hashed.
CREATE TABLE "two_factor_trusted_devices" (
  "id" varchar(64) PRIMARY KEY,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "token_hash" text NOT NULL UNIQUE,
  "user_agent" text,
  "expires_at" timestamptz NOT NULL,
  "last_used_at" timestamptz,
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "two_factor_trusted_devices" ("teammate_id");

-- Failed second-factor attempts (rate limiting, per teammate).
CREATE TABLE "two_factor_failures" (
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "two_factor_failures" ("teammate_id", "created_at");

-- ---------------------------------------------------------------------------
-- Single sign-on (OpenID Connect)
-- ---------------------------------------------------------------------------

-- A teammate's linked identity at a provider (`google`, `microsoft`, `oidc`).
CREATE TABLE "sso_identities" (
  "id" varchar(64) PRIMARY KEY,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "provider" varchar(32) NOT NULL,
  "subject" text NOT NULL,
  "email" text NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "last_login_at" timestamptz,
  UNIQUE ("provider", "subject")
);
CREATE INDEX ON "sso_identities" ("teammate_id");

-- A pending authorization request: one-time `state` (hashed), the nonce and
-- PKCE verifier, where to continue, and the teammate who asked to link.
CREATE TABLE "sso_login_states" (
  "state_hash" text PRIMARY KEY,
  "provider" varchar(32) NOT NULL,
  "nonce" text NOT NULL,
  "pkce_verifier" text NOT NULL,
  "next" text,
  "link_teammate_id" varchar(64) REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "expires_at" timestamptz NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now()
);

-- ---------------------------------------------------------------------------
-- Workspace security policies
-- ---------------------------------------------------------------------------

-- `require_two_factor`: members without 2FA must enroll at their next log-in
-- (they may skip until `two_factor_grace_days` after the policy was turned on).
-- `sso_domains`: lower-case email domains whose members must sign in with SSO
-- (password log-in is refused for them; API tokens keep working).
CREATE TABLE "workspace_security_policies" (
  "workspace_id" varchar(64) PRIMARY KEY REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "require_two_factor" boolean NOT NULL DEFAULT false,
  "two_factor_required_since" timestamptz,
  "two_factor_grace_days" integer NOT NULL DEFAULT 7 CHECK ("two_factor_grace_days" BETWEEN 0 AND 90),
  "sso_domains" text[] NOT NULL DEFAULT '{}',
  "updated_by" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  "updated_at" timestamptz NOT NULL DEFAULT now()
);

-- ---------------------------------------------------------------------------
-- Audit log (append-only)
-- ---------------------------------------------------------------------------

-- No foreign keys: events outlive the actor, the target and the workspace.
-- `actor_email` is a snapshot (accounts can be deleted and anonymized).
CREATE TABLE "audit_events" (
  "id" varchar(64) PRIMARY KEY,
  "workspace_id" varchar(64),
  "actor_id" varchar(64),
  "actor_email" text,
  "action" varchar(64) NOT NULL,
  "target_type" varchar(64),
  "target_id" varchar(64),
  "ip" text,
  "user_agent" text,
  "metadata" jsonb NOT NULL DEFAULT '{}',
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "audit_events" ("workspace_id", "created_at" DESC);
CREATE INDEX ON "audit_events" ("actor_id", "created_at" DESC);
CREATE INDEX ON "audit_events" ("created_at");

-- Rows can't be changed, and only the retention purge (which sets
-- `planio.audit_purge`) may delete them.
CREATE FUNCTION "planio_audit_append_only"() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
  IF TG_OP = 'DELETE' AND current_setting('planio.audit_purge', true) = 'on' THEN
    RETURN OLD;
  END IF;
  RAISE EXCEPTION 'audit_events is append-only';
END
$$;
CREATE TRIGGER "audit_events_append_only" BEFORE UPDATE OR DELETE ON "audit_events"
  FOR EACH ROW EXECUTE FUNCTION "planio_audit_append_only"();

-- ---------------------------------------------------------------------------
-- Data exports (workspace export for admins, personal "download my data")
-- ---------------------------------------------------------------------------

CREATE TABLE "data_exports" (
  "id" varchar(64) PRIMARY KEY,
  "kind" varchar(16) NOT NULL CHECK ("kind" IN ('workspace', 'personal')),
  "workspace_id" varchar(64) REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "requested_by" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "status" varchar(16) NOT NULL DEFAULT 'queued'
    CHECK ("status" IN ('queued', 'running', 'done', 'failed', 'expired')),
  "progress" integer NOT NULL DEFAULT 0,
  "storage_key" text,
  "size_bytes" bigint,
  "error" text,
  "expires_at" timestamptz,
  "started_at" timestamptz,
  "finished_at" timestamptz,
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "data_exports" ("requested_by", "created_at" DESC);
CREATE INDEX ON "data_exports" ("status") WHERE "status" IN ('queued', 'running');

-- ---------------------------------------------------------------------------
-- Guest access expiry
-- ---------------------------------------------------------------------------

-- A guest's access to a workspace ends at `expires_at` (removed by a job).
CREATE TABLE "guest_access_expirations" (
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "expires_at" timestamptz NOT NULL,
  "set_by" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY ("workspace_id", "teammate_id")
);
CREATE INDEX ON "guest_access_expirations" ("expires_at");

-- The expiry a guest invite carries; copied when the invite is accepted.
CREATE TABLE "workspace_invite_guest_expirations" (
  "invite_id" varchar(64) PRIMARY KEY REFERENCES "workspace_invites" ("id") ON DELETE CASCADE,
  "expires_at" timestamptz NOT NULL
);

CREATE FUNCTION "planio_copy_invite_guest_expiry"() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
  IF NEW."accepted_at" IS NOT NULL AND OLD."accepted_at" IS NULL
     AND NEW."role" = 'Guest' AND NEW."accepted_by" IS NOT NULL THEN
    INSERT INTO "guest_access_expirations" ("workspace_id", "teammate_id", "expires_at", "set_by")
    SELECT NEW."workspace_id", NEW."accepted_by", e."expires_at", NEW."invited_by"
      FROM "workspace_invite_guest_expirations" e WHERE e."invite_id" = NEW."id"
    ON CONFLICT ("workspace_id", "teammate_id")
      DO UPDATE SET "expires_at" = EXCLUDED."expires_at", "updated_at" = now();
  END IF;
  RETURN NEW;
END
$$;
CREATE TRIGGER "workspace_invites_guest_expiry" AFTER UPDATE ON "workspace_invites"
  FOR EACH ROW EXECUTE FUNCTION "planio_copy_invite_guest_expiry"();

-- An expiry only applies while the teammate is a member.
CREATE FUNCTION "planio_drop_guest_expiry"() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
  DELETE FROM "guest_access_expirations"
   WHERE "workspace_id" = OLD."workspace_id" AND "teammate_id" = OLD."teammate_id";
  RETURN OLD;
END
$$;
CREATE TRIGGER "workspace_teammates_drop_guest_expiry" AFTER DELETE ON "workspace_teammates"
  FOR EACH ROW EXECUTE FUNCTION "planio_drop_guest_expiry"();

-- ---------------------------------------------------------------------------
-- Tenant isolation in the visibility functions
-- ---------------------------------------------------------------------------

CREATE INDEX IF NOT EXISTS "workspace_teammates_workspace_teammate"
  ON "workspace_teammates" ("workspace_id", "teammate_id");

-- Is `p_viewer` a member of the workspace?
CREATE FUNCTION "planio_workspace_member"(p_workspace text, p_viewer text) RETURNS boolean
LANGUAGE sql STABLE AS $$
  SELECT EXISTS (SELECT 1 FROM "workspace_teammates" wt
                 WHERE wt."workspace_id" = p_workspace AND wt."teammate_id" = p_viewer)
$$;

-- May `p_viewer` see the teammate's profile? Themselves and anyone they share
-- a workspace with.
CREATE FUNCTION "planio_teammate_visible"(p_teammate text, p_viewer text) RETURNS boolean
LANGUAGE sql STABLE AS $$
  SELECT p_teammate = p_viewer OR EXISTS (
    SELECT 1 FROM "workspace_teammates" a
      JOIN "workspace_teammates" b ON b."workspace_id" = a."workspace_id"
     WHERE a."teammate_id" = p_teammate AND b."teammate_id" = p_viewer)
$$;

-- Projects are hidden from non-members of their workspace, and from guests
-- unless they were added to the project (`project_teammates`); otherwise as
-- before (trash, private projects).
CREATE OR REPLACE FUNCTION "planio_project_hidden"(p_project text, p_viewer text) RETURNS boolean
LANGUAGE sql STABLE AS $$
  SELECT EXISTS (
    SELECT 1 FROM "projects" p
    LEFT JOIN "workspace_teammates" wt
      ON wt."workspace_id" = p."workspace_id" AND wt."teammate_id" = p_viewer
    WHERE p."id" = p_project
      AND (p."deleted_at" IS NOT NULL
           OR wt."id" IS NULL
           OR ((p."is_private" OR (lower(wt."role") = 'guest' AND NOT wt."is_owner"))
               AND NOT EXISTS (
                 SELECT 1 FROM "project_teammates" pt
                 WHERE pt."project_id" = p."id" AND pt."teammate_id" = p_viewer))))
$$;

-- As before, except that a task not placed in any project (a My Tasks-only
-- task) is visible only to members (not guests) of a workspace it belongs to,
-- besides its assignee, creator and collaborators.
CREATE OR REPLACE FUNCTION "planio_task_visible"(p_task text, p_viewer text) RETURNS boolean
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
    -- Not in a project: members of a workspace the task is in.
    IF EXISTS (SELECT 1 FROM "teammate_tasks" tt WHERE tt."task_id" = cur)
       OR EXISTS (SELECT 1 FROM "deleted_tasks" d WHERE d."task_id" = cur)
       OR EXISTS (SELECT 1 FROM "deleted_teammate_tasks" d WHERE d."task_id" = cur) THEN
      RETURN EXISTS (
        SELECT 1 FROM "workspace_teammates" wt
        WHERE wt."teammate_id" = p_viewer
          AND (wt."is_owner" OR lower(wt."role") <> 'guest')
          AND wt."workspace_id" IN (
            SELECT tt."workspace_id" FROM "teammate_tasks" tt WHERE tt."task_id" = cur
            UNION SELECT d."workspace_id" FROM "deleted_tasks" d WHERE d."task_id" = cur
            UNION SELECT d."workspace_id" FROM "deleted_teammate_tasks" d WHERE d."task_id" = cur));
    END IF;
    SELECT "task_parent_id" INTO cur FROM "tasks" WHERE "id" = cur;
    depth := depth + 1;
    IF cur IS NULL OR depth > 64 THEN
      -- Placed nowhere: only its assignee, creator and collaborators (above).
      RETURN false;
    END IF;
  END LOOP;
END
$$;
