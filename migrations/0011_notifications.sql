-- Notifications (Planio-only, `planio_core::repo::notify`): per-recipient Inbox
-- entries, mutes, task reminders, per-task change history and the email outbox.
--
-- Generation lives here, in triggers, so every write path (GraphQL, MCP,
-- importers, automations, background jobs) produces the same notifications and
-- history rows:
--
-- - The actor is the connection setting `planio.actor`, which the API sets for
--   every connection it uses while running a request (`planio_core::db::with_actor`);
--   it is empty for background jobs ("Planio").
-- - `planio.seeding = 'on'` (the demo seed) turns both off.
-- - `planio_notify` is the one place that creates a notification: it skips the
--   actor, non-members, recipients who may not see the task / project
--   (`planio_task_visible` / `planio_project_visible`), event types the recipient
--   turned off (`teammate_preferences.data -> 'inboxNotifications'`) and muted
--   tasks / projects, and coalesces bursts into one entry (`coalesce_key` +
--   window). Every new or changed notification is announced with
--   `pg_notify('planio_notify', …)`; the server turns that into the
--   `notificationEvents` subscription.
-- - Notification triggers are deferred to commit (constraint triggers), so the
--   task is placed in its workspace and projects when they run, and trash
--   moves (which delete and re-insert placements) can be told apart.
-- - Trigger bodies never fail the user's write: errors are logged as warnings.

-- ---------------------------------------------------------------- tables

CREATE TABLE "notifications" (
  "id" varchar(64) PRIMARY KEY,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "recipient_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "actor_id" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  "kind" varchar(32) NOT NULL CHECK ("kind" IN (
    'assigned', 'unassigned', 'mentioned', 'commented', 'liked', 'completed',
    'due_date_changed', 'collaborator_added', 'project_added', 'invite_accepted',
    'due_soon', 'overdue', 'status_update', 'task_added', 'reminder')),
  "task_id" varchar(64) REFERENCES "tasks" ("id") ON DELETE CASCADE,
  "project_id" varchar(64) REFERENCES "projects" ("id") ON DELETE CASCADE,
  -- Comment / message the entry is about (no foreign key: they can be deleted
  -- and restored with the same id).
  "task_feed_id" varchar(64),
  "message_id" varchar(64),
  -- Details: `actorIds`, `taskIds`, `feedIds` (merged when coalescing),
  -- `excerpt`, `source`, `dueDate`, `status`, `note`, …
  "data" jsonb NOT NULL DEFAULT '{}'::jsonb,
  -- Entries with the same key coalesce while unread (see `planio_notify`).
  "coalesce_key" text NOT NULL DEFAULT '',
  "event_count" integer NOT NULL DEFAULT 1,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "read_at" timestamptz,
  "archived_at" timestamptz,
  -- Email outbox state: pending → sending → sent | skipped | failed.
  "email_state" varchar(16) NOT NULL DEFAULT 'pending'
    CHECK ("email_state" IN ('pending', 'sending', 'sent', 'skipped', 'failed')),
  "email_attempts" integer NOT NULL DEFAULT 0,
  "email_next_at" timestamptz NOT NULL DEFAULT now(),
  "emailed_at" timestamptz
);
CREATE INDEX "notifications_inbox" ON "notifications" ("recipient_id", "workspace_id", "updated_at" DESC);
CREATE INDEX "notifications_coalesce" ON "notifications" ("recipient_id", "coalesce_key")
  WHERE "read_at" IS NULL AND "archived_at" IS NULL;
CREATE INDEX "notifications_unread" ON "notifications" ("recipient_id", "workspace_id")
  WHERE "read_at" IS NULL AND "archived_at" IS NULL;
CREATE INDEX "notifications_outbox" ON "notifications" ("email_next_at")
  WHERE "email_state" IN ('pending', 'sending');
CREATE INDEX "notifications_task" ON "notifications" ("task_id") WHERE "task_id" IS NOT NULL;

-- "Mute this task / project": no notifications about it (reminders still fire).
CREATE TABLE "notification_mutes" (
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  -- A task or project id.
  "target_id" varchar(64) NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY ("teammate_id", "target_id")
);

-- "Remind me": a notification (and email, per preferences) at `remind_at`.
CREATE TABLE "task_reminders" (
  "id" varchar(64) PRIMARY KEY,
  "task_id" varchar(64) NOT NULL REFERENCES "tasks" ("id") ON DELETE CASCADE,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "workspace_id" varchar(64) NOT NULL REFERENCES "workspaces" ("id") ON DELETE CASCADE,
  "remind_at" timestamptz NOT NULL,
  "note" text NOT NULL DEFAULT '',
  "fired_at" timestamptz,
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX "task_reminders_due" ON "task_reminders" ("remind_at") WHERE "fired_at" IS NULL;
CREATE INDEX "task_reminders_teammate" ON "task_reminders" ("teammate_id", "task_id");

-- Automatic due-soon / overdue alerts already sent (one per task, assignee,
-- kind and due instant).
CREATE TABLE "notification_due_alerts" (
  "task_id" varchar(64) NOT NULL REFERENCES "tasks" ("id") ON DELETE CASCADE,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "kind" varchar(16) NOT NULL,
  "due_at" timestamptz NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY ("task_id", "teammate_id", "kind", "due_at")
);

-- Hourly / daily digests: when each teammate last got one.
CREATE TABLE "notification_digests" (
  "teammate_id" varchar(64) PRIMARY KEY REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "last_sent_at" timestamptz,
  "attempts" integer NOT NULL DEFAULT 0,
  "next_attempt_at" timestamptz NOT NULL DEFAULT now(),
  "claimed_until" timestamptz NOT NULL DEFAULT '-infinity'
);

-- Every email sent (or logged in dev mode), for support and tests.
CREATE TABLE "notification_emails" (
  "id" varchar(64) PRIMARY KEY,
  "teammate_id" varchar(64) REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "kind" varchar(16) NOT NULL,
  "to_address" text NOT NULL,
  "subject" text NOT NULL,
  "notification_ids" text[] NOT NULL DEFAULT '{}',
  "transport" varchar(16) NOT NULL,
  "error" text,
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "notification_emails" ("teammate_id", "created_at");

-- Who changed what on a task, and when.
CREATE TABLE "task_history" (
  "id" varchar(64) PRIMARY KEY,
  "task_id" varchar(64) NOT NULL REFERENCES "tasks" ("id") ON DELETE CASCADE,
  "actor_id" varchar(64) REFERENCES "teammates" ("id") ON DELETE SET NULL,
  -- created, name, description, assignee, dueDate, startDate, completed,
  -- priority, parent, kind, project, section, tag, deleted, restored, or a
  -- custom field key (see `planio_record_task_change`).
  "field" varchar(64) NOT NULL,
  "old_value" jsonb,
  "new_value" jsonb,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX "task_history_task" ON "task_history" ("task_id", "created_at");

-- ---------------------------------------------------------------- helpers

CREATE FUNCTION "planio_actor"() RETURNS text LANGUAGE sql STABLE AS $$
  SELECT nullif(current_setting('planio.actor', true), '')
$$;

CREATE FUNCTION "planio_notify_off"() RETURNS boolean LANGUAGE sql STABLE AS $$
  SELECT coalesce(current_setting('planio.seeding', true), '') = 'on'
$$;

CREATE FUNCTION "planio_new_id"(p_prefix text) RETURNS text LANGUAGE sql VOLATILE AS $$
  -- Not a ULID, but sortable by time and unique like one (prefix + 26 chars).
  SELECT p_prefix || upper(lpad(to_hex((extract(epoch FROM clock_timestamp()) * 1000)::bigint), 12, '0'))
         || upper(substr(md5(random()::text || clock_timestamp()::text), 1, 14))
$$;

-- The workspace a task belongs to (its placements, its parents', or the trash).
CREATE FUNCTION "planio_task_workspace"(p_task text) RETURNS text LANGUAGE sql STABLE AS $$
  WITH RECURSIVE chain(id, depth) AS (
    SELECT p_task::varchar, 0
    UNION ALL
    SELECT t."task_parent_id", c.depth + 1 FROM "tasks" t JOIN chain c ON t."id" = c.id
    WHERE t."task_parent_id" IS NOT NULL AND t."task_parent_id" <> '' AND c.depth < 32
  )
  SELECT ws FROM (
    SELECT p."workspace_id" AS ws, c.depth, 0 AS o FROM chain c
      JOIN "project_tasks" pt ON pt."task_id" = c.id JOIN "projects" p ON p."id" = pt."project_id"
    UNION ALL
    SELECT tt."workspace_id", c.depth, 1 FROM chain c JOIN "teammate_tasks" tt ON tt."task_id" = c.id
    UNION ALL
    SELECT d."workspace_id", c.depth, 2 FROM chain c JOIN "deleted_tasks" d ON d."task_id" = c.id
  ) x ORDER BY depth, o LIMIT 1
$$;

-- Teammate ids @mentioned in a ProseMirror document.
CREATE FUNCTION "planio_doc_mentions"(p_doc jsonb) RETURNS text[] LANGUAGE sql IMMUTABLE AS $$
  SELECT coalesce(array_agg(DISTINCT m #>> '{}'), '{}')
  FROM jsonb_path_query(coalesce(p_doc, '{}'::jsonb),
    'strict $.** ? (@.type == "mention").attrs.mentionId', '{}', true) m
  WHERE m #>> '{}' <> ''
$$;

-- Plain text of a ProseMirror document (mentions as @label), cut to `p_max`.
CREATE FUNCTION "planio_doc_text"(p_doc jsonb, p_max integer DEFAULT 200) RETURNS text
LANGUAGE sql IMMUTABLE AS $$
  SELECT left(btrim(regexp_replace(coalesce(string_agg(
           CASE WHEN n ->> 'type' = 'text' THEN n ->> 'text'
                ELSE '@' || coalesce(n -> 'attrs' ->> 'label', '') END, '' ORDER BY i), ''),
           '\s+', ' ', 'g')), p_max)
  FROM jsonb_path_query(coalesce(p_doc, '{}'::jsonb),
    'strict $.** ? (@.type == "text" || @.type == "mention")', '{}', true) WITH ORDINALITY AS q(n, i)
$$;

-- Preference group of a notification kind (keys of `InboxNotifications`).
CREATE FUNCTION "planio_notify_category"(p_kind text) RETURNS text LANGUAGE sql IMMUTABLE AS $$
  SELECT CASE p_kind
    WHEN 'assigned' THEN 'assigned' WHEN 'unassigned' THEN 'assigned'
    WHEN 'mentioned' THEN 'mentions'
    WHEN 'commented' THEN 'comments'
    WHEN 'liked' THEN 'likes'
    WHEN 'completed' THEN 'taskUpdates' WHEN 'due_date_changed' THEN 'taskUpdates'
    WHEN 'collaborator_added' THEN 'membership' WHEN 'project_added' THEN 'membership'
    WHEN 'invite_accepted' THEN 'membership'
    WHEN 'due_soon' THEN 'dueSoon' WHEN 'overdue' THEN 'dueSoon'
    WHEN 'status_update' THEN 'projectUpdates' WHEN 'task_added' THEN 'projectUpdates'
    WHEN 'reminder' THEN 'reminders'
    ELSE p_kind END
$$;

-- Whether a teammate wants a category on a channel (`inbox` / `email`).
-- Defaults match `planio_core::models::{InboxNotifications, EmailNotifications}`.
CREATE FUNCTION "planio_notify_pref"(p_teammate text, p_category text, p_channel text) RETURNS boolean
LANGUAGE sql STABLE AS $$
  SELECT coalesce(
    (SELECT (tp."data" -> (CASE p_channel WHEN 'email' THEN 'emailNotifications' ELSE 'inboxNotifications' END)
             ->> p_category)::boolean
     FROM "teammate_preferences" tp WHERE tp."teammate_id" = p_teammate),
    CASE WHEN p_channel = 'email'
         THEN p_category IN ('assigned', 'mentions', 'comments', 'dueSoon', 'membership', 'reminders')
         ELSE true END)
$$;

-- `INSTANT` | `HOURLY` | `DAILY` | `OFF` (`EmailFrequency`).
CREATE FUNCTION "planio_email_frequency"(p_teammate text) RETURNS text LANGUAGE sql STABLE AS $$
  SELECT coalesce((SELECT tp."data" ->> 'emailFrequency' FROM "teammate_preferences" tp
                   WHERE tp."teammate_id" = p_teammate), 'INSTANT')
$$;

CREATE FUNCTION "planio_notify_muted"(p_teammate text, p_task text, p_project text) RETURNS boolean
LANGUAGE sql STABLE AS $$
  SELECT EXISTS (
    SELECT 1 FROM "notification_mutes" m
    WHERE m."teammate_id" = p_teammate AND (
      m."target_id" = p_task OR m."target_id" = p_project
      OR m."target_id" IN (SELECT pt."project_id" FROM "project_tasks" pt WHERE pt."task_id" = p_task)
      OR m."target_id" IN (SELECT t."task_parent_id" FROM "tasks" t WHERE t."id" = p_task)
      OR m."target_id" IN (SELECT pt."project_id" FROM "project_tasks" pt
                           JOIN "tasks" t ON t."task_parent_id" = pt."task_id" WHERE t."id" = p_task)))
$$;

-- Assignee, creator and collaborators of a task ("followers").
CREATE FUNCTION "planio_task_followers"(p_task text) RETURNS SETOF text LANGUAGE sql STABLE AS $$
  SELECT t."assignee_id" FROM "tasks" t WHERE t."id" = p_task AND t."assignee_id" IS NOT NULL AND t."assignee_id" <> ''
  UNION SELECT t."created_by" FROM "tasks" t WHERE t."id" = p_task
  UNION SELECT c."teammate_id" FROM "task_collaborators" c WHERE c."task_id" = p_task
$$;

-- Merge the data of a coalesced entry: later values win, except the id lists
-- (`actorIds`, `taskIds`, `feedIds`, `fields`), which are unioned in order.
CREATE FUNCTION "planio_notification_merge"(p_old jsonb, p_new jsonb) RETURNS jsonb
LANGUAGE plpgsql IMMUTABLE AS $$
DECLARE
  out jsonb := coalesce(p_old, '{}'::jsonb) || coalesce(p_new, '{}'::jsonb);
  k text;
BEGIN
  FOREACH k IN ARRAY ARRAY['actorIds', 'taskIds', 'feedIds', 'fields'] LOOP
    IF jsonb_typeof(p_old -> k) = 'array' OR jsonb_typeof(p_new -> k) = 'array' THEN
      out := jsonb_set(out, ARRAY[k], (
        SELECT coalesce(jsonb_agg(v ORDER BY first_i), '[]'::jsonb) FROM (
          SELECT v, min(i) AS first_i FROM (
            SELECT v, i FROM jsonb_array_elements(CASE WHEN jsonb_typeof(p_old -> k) = 'array'
                                                       THEN p_old -> k ELSE '[]' END) WITH ORDINALITY AS a(v, i)
            UNION ALL
            SELECT v, i + 100000 FROM jsonb_array_elements(CASE WHEN jsonb_typeof(p_new -> k) = 'array'
                                                                THEN p_new -> k ELSE '[]' END) WITH ORDINALITY AS b(v, i)
          ) u GROUP BY v) d));
    END IF;
  END LOOP;
  RETURN out;
END
$$;

CREATE FUNCTION "planio_notification_changed"(p_id text, p_recipient text, p_workspace text, p_action text)
RETURNS void LANGUAGE sql VOLATILE AS $$
  SELECT pg_notify('planio_notify', json_build_object(
    'id', p_id, 'recipient', p_recipient, 'workspace', p_workspace, 'action', p_action)::text)
$$;

-- Create (or coalesce into) one notification. Returns its id, or NULL when
-- it was skipped (see the header). `p_window` > 0 coalesces into the
-- recipient's newest unread, unarchived entry with the same key updated
-- within the window.
CREATE FUNCTION "planio_notify"(
  p_recipient text, p_actor text, p_kind text, p_workspace text,
  p_task text DEFAULT NULL, p_project text DEFAULT NULL,
  p_feed text DEFAULT NULL, p_message text DEFAULT NULL,
  p_data jsonb DEFAULT '{}'::jsonb, p_key text DEFAULT NULL,
  p_window interval DEFAULT interval '0') RETURNS text
LANGUAGE plpgsql VOLATILE AS $$
DECLARE
  key text := coalesce(p_key, p_kind || ':' || coalesce(p_task, p_project, p_message, ''));
  existing text;
  new_id text;
  d jsonb := coalesce(p_data, '{}'::jsonb);
BEGIN
  IF p_recipient IS NULL OR p_recipient = '' OR p_workspace IS NULL OR "planio_notify_off"() THEN
    RETURN NULL;
  END IF;
  IF p_recipient = coalesce(p_actor, '') THEN
    RETURN NULL;
  END IF;
  IF NOT EXISTS (SELECT 1 FROM "workspace_teammates" w
                 WHERE w."workspace_id" = p_workspace AND w."teammate_id" = p_recipient) THEN
    RETURN NULL;
  END IF;
  IF p_task IS NOT NULL AND NOT "planio_task_visible"(p_task, p_recipient) THEN
    RETURN NULL;
  END IF;
  IF p_project IS NOT NULL AND NOT "planio_project_visible"(p_project, p_recipient) THEN
    RETURN NULL;
  END IF;
  IF NOT "planio_notify_pref"(p_recipient, "planio_notify_category"(p_kind), 'inbox') THEN
    RETURN NULL;
  END IF;
  IF p_kind <> 'reminder' AND "planio_notify_muted"(p_recipient, p_task, p_project) THEN
    RETURN NULL;
  END IF;
  IF p_actor IS NOT NULL AND NOT d ? 'actorIds' THEN
    d := d || jsonb_build_object('actorIds', jsonb_build_array(p_actor));
  END IF;
  IF p_window > interval '0' THEN
    SELECT n."id" INTO existing FROM "notifications" n
    WHERE n."recipient_id" = p_recipient AND n."coalesce_key" = key
      AND n."workspace_id" = p_workspace
      AND n."read_at" IS NULL AND n."archived_at" IS NULL
      AND n."updated_at" > now() - p_window
    ORDER BY n."updated_at" DESC LIMIT 1 FOR UPDATE;
    IF existing IS NOT NULL THEN
      UPDATE "notifications" SET
        "event_count" = "event_count" + 1,
        "data" = "planio_notification_merge"("data", d),
        "actor_id" = coalesce(p_actor, "actor_id"),
        "task_feed_id" = coalesce(p_feed, "task_feed_id"),
        "message_id" = coalesce(p_message, "message_id"),
        "updated_at" = clock_timestamp(),
        "email_state" = CASE WHEN "email_state" = 'sending' THEN 'sending' ELSE 'pending' END,
        "email_attempts" = 0,
        "email_next_at" = now()
      WHERE "id" = existing;
      PERFORM "planio_notification_changed"(existing, p_recipient, p_workspace, 'upsert');
      RETURN existing;
    END IF;
  END IF;
  new_id := "planio_new_id"('0NA');
  INSERT INTO "notifications" ("id", "workspace_id", "recipient_id", "actor_id", "kind", "task_id",
    "project_id", "task_feed_id", "message_id", "data", "coalesce_key", "created_at", "updated_at")
  VALUES (new_id, p_workspace, p_recipient, p_actor, p_kind, p_task, p_project, p_feed, p_message, d,
    key, clock_timestamp(), clock_timestamp());
  PERFORM "planio_notification_changed"(new_id, p_recipient, p_workspace, 'upsert');
  RETURN new_id;
END
$$;

-- Remove the recipient's recent unread entry of `p_kind` about a task (e.g.
-- "assigned" when they are unassigned again right away). Returns whether one was removed.
CREATE FUNCTION "planio_notify_cancel"(p_recipient text, p_kind text, p_task text, p_window interval)
RETURNS boolean LANGUAGE plpgsql VOLATILE AS $$
DECLARE
  r record;
  found_one boolean := false;
BEGIN
  FOR r IN DELETE FROM "notifications" n
    WHERE n."recipient_id" = p_recipient AND n."kind" = p_kind AND n."task_id" = p_task
      AND n."read_at" IS NULL AND n."archived_at" IS NULL AND n."created_at" > now() - p_window
    RETURNING n."id", n."workspace_id"
  LOOP
    found_one := true;
    PERFORM "planio_notification_changed"(r."id", p_recipient, r."workspace_id", 'delete');
  END LOOP;
  RETURN found_one;
END
$$;

-- ---------------------------------------------------------------- task history

-- Record a change of `p_field` on a task by the current actor. Changes of the
-- same field by the same actor within 5 minutes coalesce into one entry (the
-- first old value, the last new value); a change back to the original value
-- removes the entry. Other areas (e.g. custom fields) call this from their
-- own triggers or code to appear in the task's History.
CREATE FUNCTION "planio_record_task_change"(p_task text, p_field text, p_old jsonb, p_new jsonb,
  p_coalesce boolean DEFAULT true) RETURNS void
LANGUAGE plpgsql VOLATILE AS $$
DECLARE
  actor text := "planio_actor"();
  h record;
BEGIN
  IF "planio_notify_off"() OR p_task IS NULL THEN
    RETURN;
  END IF;
  IF p_coalesce THEN
    SELECT * INTO h FROM "task_history"
    WHERE "task_id" = p_task AND "field" = p_field AND "actor_id" IS NOT DISTINCT FROM actor
      AND "updated_at" > now() - interval '5 minutes'
    ORDER BY "updated_at" DESC LIMIT 1 FOR UPDATE;
    IF FOUND THEN
      IF h."old_value" IS NOT DISTINCT FROM p_new AND h."field" <> 'created' THEN
        DELETE FROM "task_history" WHERE "id" = h."id";
      ELSE
        UPDATE "task_history" SET "new_value" = p_new, "updated_at" = clock_timestamp() WHERE "id" = h."id";
      END IF;
      PERFORM pg_notify('planio_task_history', p_task);
      RETURN;
    END IF;
  END IF;
  INSERT INTO "task_history" ("id", "task_id", "actor_id", "field", "old_value", "new_value", "created_at", "updated_at")
  VALUES ("planio_new_id"('0NC'), p_task, actor, p_field, p_old, p_new, clock_timestamp(), clock_timestamp());
  PERFORM pg_notify('planio_task_history', p_task);
END
$$;

CREATE FUNCTION "planio_ref"(p_id text, p_name text) RETURNS jsonb LANGUAGE sql IMMUTABLE AS $$
  SELECT CASE WHEN p_id IS NULL OR p_id = '' THEN NULL
              ELSE jsonb_build_object('id', p_id, 'name', coalesce(p_name, '')) END
$$;

CREATE FUNCTION "planio_task_history_trg"() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF "planio_notify_off"() THEN
    RETURN NULL;
  END IF;
  BEGIN
    IF TG_OP = 'INSERT' THEN
      PERFORM "planio_record_task_change"(NEW."id", 'created', NULL, NULL, false);
      RETURN NULL;
    END IF;
    IF NEW."name" IS DISTINCT FROM OLD."name" THEN
      PERFORM "planio_record_task_change"(NEW."id", 'name', to_jsonb(OLD."name"), to_jsonb(NEW."name"));
    END IF;
    IF NEW."description" IS DISTINCT FROM OLD."description"
       AND "planio_doc_text"(NEW."description", 10000) IS DISTINCT FROM "planio_doc_text"(OLD."description", 10000) THEN
      PERFORM "planio_record_task_change"(NEW."id", 'description',
        to_jsonb("planio_doc_text"(OLD."description")), to_jsonb("planio_doc_text"(NEW."description")));
    END IF;
    IF NEW."assignee_id" IS DISTINCT FROM OLD."assignee_id" THEN
      PERFORM "planio_record_task_change"(NEW."id", 'assignee',
        "planio_ref"(OLD."assignee_id", (SELECT "name" FROM "teammates" WHERE "id" = OLD."assignee_id")),
        "planio_ref"(NEW."assignee_id", (SELECT "name" FROM "teammates" WHERE "id" = NEW."assignee_id")));
    END IF;
    IF NEW."due_date" IS DISTINCT FROM OLD."due_date" OR NEW."due_time" IS DISTINCT FROM OLD."due_time" THEN
      PERFORM "planio_record_task_change"(NEW."id", 'dueDate',
        CASE WHEN OLD."due_date" IS NULL AND OLD."due_time" IS NULL THEN NULL
             ELSE jsonb_build_object('dueDate', OLD."due_date", 'dueTime', OLD."due_time") END,
        CASE WHEN NEW."due_date" IS NULL AND NEW."due_time" IS NULL THEN NULL
             ELSE jsonb_build_object('dueDate', NEW."due_date", 'dueTime', NEW."due_time") END);
    END IF;
    IF NEW."start_date" IS DISTINCT FROM OLD."start_date" THEN
      PERFORM "planio_record_task_change"(NEW."id", 'startDate', to_jsonb(OLD."start_date"), to_jsonb(NEW."start_date"));
    END IF;
    IF NEW."completed" IS DISTINCT FROM OLD."completed" THEN
      PERFORM "planio_record_task_change"(NEW."id", 'completed', to_jsonb(OLD."completed"), to_jsonb(NEW."completed"));
    END IF;
    IF NEW."task_priority_id" IS DISTINCT FROM OLD."task_priority_id" THEN
      PERFORM "planio_record_task_change"(NEW."id", 'priority',
        "planio_ref"(OLD."task_priority_id", (SELECT "name" FROM "task_priorities" WHERE "id" = OLD."task_priority_id")),
        "planio_ref"(NEW."task_priority_id", (SELECT "name" FROM "task_priorities" WHERE "id" = NEW."task_priority_id")));
    END IF;
    IF NEW."task_parent_id" IS DISTINCT FROM OLD."task_parent_id" THEN
      PERFORM "planio_record_task_change"(NEW."id", 'parent',
        "planio_ref"(OLD."task_parent_id", (SELECT "name" FROM "tasks" WHERE "id" = OLD."task_parent_id")),
        "planio_ref"(NEW."task_parent_id", (SELECT "name" FROM "tasks" WHERE "id" = NEW."task_parent_id")));
    END IF;
    IF NEW."task_kind" IS DISTINCT FROM OLD."task_kind" THEN
      PERFORM "planio_record_task_change"(NEW."id", 'kind', to_jsonb(OLD."task_kind"), to_jsonb(NEW."task_kind"));
    END IF;
  EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'planio task history: %', SQLERRM;
  END;
  RETURN NULL;
END
$$;

CREATE TRIGGER "tasks_history_insert" AFTER INSERT ON "tasks"
  FOR EACH ROW EXECUTE FUNCTION "planio_task_history_trg"();
CREATE TRIGGER "tasks_history_update" AFTER UPDATE ON "tasks"
  FOR EACH ROW WHEN (
    OLD."name" IS DISTINCT FROM NEW."name" OR OLD."description" IS DISTINCT FROM NEW."description"
    OR OLD."assignee_id" IS DISTINCT FROM NEW."assignee_id" OR OLD."due_date" IS DISTINCT FROM NEW."due_date"
    OR OLD."due_time" IS DISTINCT FROM NEW."due_time" OR OLD."start_date" IS DISTINCT FROM NEW."start_date"
    OR OLD."completed" IS DISTINCT FROM NEW."completed" OR OLD."task_priority_id" IS DISTINCT FROM NEW."task_priority_id"
    OR OLD."task_parent_id" IS DISTINCT FROM NEW."task_parent_id" OR OLD."task_kind" IS DISTINCT FROM NEW."task_kind")
  EXECUTE FUNCTION "planio_task_history_trg"();

CREATE FUNCTION "planio_section_ref"(p_project text, p_section text) RETURNS jsonb LANGUAGE sql STABLE AS $$
  SELECT jsonb_build_object(
    'id', p_project, 'name', coalesce((SELECT "name" FROM "projects" WHERE "id" = p_project), ''),
    'sectionId', p_section,
    'sectionName', coalesce((SELECT "name" FROM "project_task_sections" WHERE "id" = p_section), ''))
$$;

-- Trash moves delete and re-insert a task's project placements; they are
-- flagged here (transaction-local) so the deferred project triggers skip them.
CREATE FUNCTION "planio_trash_move_trg"() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
  t text := CASE WHEN TG_OP = 'DELETE' THEN OLD."task_id" ELSE NEW."task_id" END;
BEGIN
  PERFORM set_config('planio.trash_moves',
    coalesce(current_setting('planio.trash_moves', true), '') || ',' || t, true);
  RETURN NULL;
END
$$;
CREATE TRIGGER "deleted_project_tasks_flag" AFTER INSERT OR DELETE ON "deleted_project_tasks"
  FOR EACH ROW EXECUTE FUNCTION "planio_trash_move_trg"();

CREATE FUNCTION "planio_trash_moved"(p_task text) RETURNS boolean LANGUAGE sql STABLE AS $$
  SELECT position(',' || p_task IN coalesce(current_setting('planio.trash_moves', true), '')) > 0
$$;

CREATE FUNCTION "planio_task_trash_history_trg"() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF "planio_notify_off"() THEN
    RETURN NULL;
  END IF;
  BEGIN
    IF TG_OP = 'INSERT' THEN
      PERFORM "planio_record_task_change"(NEW."task_id", 'deleted', NULL, NULL, false);
    ELSE
      PERFORM "planio_record_task_change"(OLD."task_id", 'restored', NULL, NULL, false);
    END IF;
  EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'planio task history: %', SQLERRM;
  END;
  RETURN NULL;
END
$$;
CREATE TRIGGER "deleted_tasks_history" AFTER INSERT OR DELETE ON "deleted_tasks"
  FOR EACH ROW EXECUTE FUNCTION "planio_task_trash_history_trg"();

-- Project placements: history (added / removed / section moves) and
-- "X added tasks to <project>" for the project's members. Deferred to commit.
CREATE FUNCTION "planio_project_task_trg"() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
  actor text := "planio_actor"();
  r text;
  ws text;
BEGIN
  IF "planio_notify_off"() THEN
    RETURN NULL;
  END IF;
  BEGIN
    IF TG_OP = 'UPDATE' THEN
      IF NEW."project_task_section_id" IS DISTINCT FROM OLD."project_task_section_id"
         AND NEW."project_id" = OLD."project_id" THEN
        PERFORM "planio_record_task_change"(NEW."task_id", 'section',
          "planio_section_ref"(OLD."project_id", OLD."project_task_section_id"),
          "planio_section_ref"(NEW."project_id", NEW."project_task_section_id"));
      ELSIF NEW."project_id" IS DISTINCT FROM OLD."project_id" THEN
        PERFORM "planio_record_task_change"(NEW."task_id", 'project',
          "planio_section_ref"(OLD."project_id", OLD."project_task_section_id"),
          "planio_section_ref"(NEW."project_id", NEW."project_task_section_id"));
      END IF;
      RETURN NULL;
    END IF;
    IF TG_OP = 'DELETE' THEN
      IF NOT "planio_trash_moved"(OLD."task_id") AND EXISTS (SELECT 1 FROM "tasks" WHERE "id" = OLD."task_id") THEN
        PERFORM "planio_record_task_change"(OLD."task_id", 'project',
          "planio_section_ref"(OLD."project_id", OLD."project_task_section_id"), NULL, false);
      END IF;
      RETURN NULL;
    END IF;
    -- INSERT
    IF "planio_trash_moved"(NEW."task_id")
       OR NOT EXISTS (SELECT 1 FROM "project_tasks" WHERE "id" = NEW."id") THEN
      RETURN NULL;
    END IF;
    -- A brand-new task's first placement is part of "created".
    IF NOT EXISTS (SELECT 1 FROM "tasks" t WHERE t."id" = NEW."task_id"
                   AND t."created_at" >= now() - interval '2 seconds') THEN
      PERFORM "planio_record_task_change"(NEW."task_id", 'project', NULL,
        "planio_section_ref"(NEW."project_id", NEW."project_task_section_id"), false);
    END IF;
    SELECT p."workspace_id" INTO ws FROM "projects" p WHERE p."id" = NEW."project_id" AND NOT p."is_template";
    -- Only for something a teammate did (not sign-up provisioning or system jobs).
    IF ws IS NULL OR actor IS NULL THEN
      RETURN NULL;
    END IF;
    FOR r IN SELECT DISTINCT pt."teammate_id" FROM "project_teammates" pt WHERE pt."project_id" = NEW."project_id" LOOP
      PERFORM "planio_notify"(r, actor, 'task_added', ws, NULL, NEW."project_id", NULL, NULL,
        jsonb_build_object('taskIds', jsonb_build_array(NEW."task_id")),
        'task_added:' || NEW."project_id" || ':' || coalesce(actor, ''), interval '1 hour');
    END LOOP;
  EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'planio project task notification: %', SQLERRM;
  END;
  RETURN NULL;
END
$$;
CREATE CONSTRAINT TRIGGER "project_tasks_notify" AFTER INSERT OR UPDATE OR DELETE ON "project_tasks"
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION "planio_project_task_trg"();

CREATE FUNCTION "planio_task_tag_trg"() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF "planio_notify_off"() THEN
    RETURN NULL;
  END IF;
  BEGIN
    IF TG_OP = 'INSERT' THEN
      PERFORM "planio_record_task_change"(NEW."task_id", 'tag', NULL,
        "planio_ref"(NEW."tag_id", (SELECT "name" FROM "tags" WHERE "id" = NEW."tag_id")), false);
    ELSIF EXISTS (SELECT 1 FROM "tasks" WHERE "id" = OLD."task_id") THEN
      PERFORM "planio_record_task_change"(OLD."task_id", 'tag',
        "planio_ref"(OLD."tag_id", (SELECT "name" FROM "tags" WHERE "id" = OLD."tag_id")), NULL, false);
    END IF;
  EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'planio task history: %', SQLERRM;
  END;
  RETURN NULL;
END
$$;
CREATE TRIGGER "task_tags_history" AFTER INSERT OR DELETE ON "task_tags"
  FOR EACH ROW EXECUTE FUNCTION "planio_task_tag_trg"();

-- ---------------------------------------------------------------- notification triggers

-- Tasks: assignment, completion, due date and @mentions in the description.
CREATE FUNCTION "planio_task_notify_trg"() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
  actor text := "planio_actor"();
  ws text;
  r text;
  m text;
  old_mentions text[] := '{}';
  excerpt text;
BEGIN
  IF "planio_notify_off"() THEN
    RETURN NULL;
  END IF;
  BEGIN
    ws := "planio_task_workspace"(NEW."id");
    IF ws IS NULL OR EXISTS (SELECT 1 FROM "deleted_tasks" d WHERE d."task_id" = NEW."id") THEN
      RETURN NULL;
    END IF;
    IF TG_OP = 'INSERT' THEN
      -- Created with an assignee (imports, duplicates): only when someone did it.
      IF actor IS NOT NULL AND NEW."assignee_id" IS NOT NULL AND NEW."assignee_id" <> '' THEN
        PERFORM "planio_notify"(NEW."assignee_id", actor, 'assigned', ws, NEW."id");
      END IF;
    ELSE
      IF NEW."assignee_id" IS DISTINCT FROM OLD."assignee_id" THEN
        IF OLD."assignee_id" IS NOT NULL AND OLD."assignee_id" <> ''
           AND NOT "planio_notify_cancel"(OLD."assignee_id", 'assigned', NEW."id", interval '10 minutes') THEN
          PERFORM "planio_notify"(OLD."assignee_id", actor, 'unassigned', ws, NEW."id");
        END IF;
        IF NEW."assignee_id" IS NOT NULL AND NEW."assignee_id" <> ''
           AND NOT "planio_notify_cancel"(NEW."assignee_id", 'unassigned', NEW."id", interval '10 minutes') THEN
          PERFORM "planio_notify"(NEW."assignee_id", actor, 'assigned', ws, NEW."id", NULL, NULL, NULL,
            '{}'::jsonb, 'assigned:' || NEW."id", interval '10 minutes');
        END IF;
      END IF;
      IF NEW."completed" AND NOT OLD."completed" THEN
        FOR r IN SELECT * FROM "planio_task_followers"(NEW."id") LOOP
          PERFORM "planio_notify"(r, actor, 'completed', ws, NEW."id", NULL, NULL, NULL,
            '{}'::jsonb, 'completed:' || NEW."id", interval '10 minutes');
        END LOOP;
      END IF;
      IF (NEW."due_date" IS DISTINCT FROM OLD."due_date" OR NEW."due_time" IS DISTINCT FROM OLD."due_time")
         AND NOT NEW."completed" THEN
        FOR r IN SELECT * FROM "planio_task_followers"(NEW."id") LOOP
          PERFORM "planio_notify"(r, actor, 'due_date_changed', ws, NEW."id", NULL, NULL, NULL,
            jsonb_build_object('dueDate', NEW."due_date", 'dueTime', NEW."due_time"),
            'due_date_changed:' || NEW."id", interval '10 minutes');
        END LOOP;
      END IF;
      old_mentions := "planio_doc_mentions"(OLD."description");
    END IF;
    IF TG_OP = 'INSERT' AND actor IS NULL THEN
      RETURN NULL;
    END IF;
    IF TG_OP = 'INSERT' OR NEW."description" IS DISTINCT FROM OLD."description" THEN
      excerpt := "planio_doc_text"(NEW."description", 160);
      FOREACH m IN ARRAY "planio_doc_mentions"(NEW."description") LOOP
        IF NOT m = ANY(old_mentions) THEN
          PERFORM "planio_notify"(m, actor, 'mentioned', ws, NEW."id", NULL, NULL, NULL,
            jsonb_build_object('source', 'task', 'excerpt', excerpt),
            'mentioned:task:' || NEW."id", interval '1 day');
        END IF;
      END LOOP;
    END IF;
  EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'planio task notification: %', SQLERRM;
  END;
  RETURN NULL;
END
$$;
CREATE CONSTRAINT TRIGGER "tasks_notify_insert" AFTER INSERT ON "tasks"
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW
  WHEN (NEW."assignee_id" IS NOT NULL OR NEW."description"::text LIKE '%"mention"%')
  EXECUTE FUNCTION "planio_task_notify_trg"();
CREATE CONSTRAINT TRIGGER "tasks_notify_update" AFTER UPDATE ON "tasks"
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN (
    OLD."assignee_id" IS DISTINCT FROM NEW."assignee_id" OR OLD."completed" IS DISTINCT FROM NEW."completed"
    OR OLD."due_date" IS DISTINCT FROM NEW."due_date" OR OLD."due_time" IS DISTINCT FROM NEW."due_time"
    OR OLD."description" IS DISTINCT FROM NEW."description")
  EXECUTE FUNCTION "planio_task_notify_trg"();

-- Comments: @mentions, and "new comment" for the task's followers.
CREATE FUNCTION "planio_task_feed_notify_trg"() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
  actor text := NEW."teammate_id";
  ws text;
  r text;
  m text;
  mentioned text[];
  old_mentions text[] := '{}';
  excerpt text;
BEGIN
  IF "planio_notify_off"() OR NEW."is_first" THEN
    RETURN NULL;
  END IF;
  BEGIN
    IF NOT EXISTS (SELECT 1 FROM "task_feeds" WHERE "id" = NEW."id") THEN
      RETURN NULL;
    END IF;
    excerpt := "planio_doc_text"(NEW."description", 160);
    IF coalesce(excerpt, '') = '' THEN
      RETURN NULL;
    END IF;
    ws := "planio_task_workspace"(NEW."task_id");
    IF ws IS NULL THEN
      RETURN NULL;
    END IF;
    mentioned := "planio_doc_mentions"(NEW."description");
    IF TG_OP = 'UPDATE' THEN
      old_mentions := "planio_doc_mentions"(OLD."description");
    END IF;
    FOREACH m IN ARRAY mentioned LOOP
      IF NOT m = ANY(old_mentions) THEN
        PERFORM "planio_notify"(m, actor, 'mentioned', ws, NEW."task_id", NULL, NEW."id", NULL,
          jsonb_build_object('source', 'comment', 'excerpt', excerpt, 'feedIds', jsonb_build_array(NEW."id")),
          'mentioned:feed:' || NEW."id", interval '1 day');
      END IF;
    END LOOP;
    IF TG_OP = 'INSERT' THEN
      FOR r IN SELECT * FROM "planio_task_followers"(NEW."task_id") LOOP
        -- Mentioned teammates got a mention instead; a restored comment (Undo) is not new.
        CONTINUE WHEN r = ANY(mentioned);
        CONTINUE WHEN EXISTS (SELECT 1 FROM "notifications" n WHERE n."recipient_id" = r
          AND n."task_id" = NEW."task_id" AND n."data" -> 'feedIds' ? NEW."id");
        PERFORM "planio_notify"(r, actor, 'commented', ws, NEW."task_id", NULL, NEW."id", NULL,
          jsonb_build_object('excerpt', excerpt, 'feedIds', jsonb_build_array(NEW."id")),
          'commented:' || NEW."task_id", interval '10 minutes');
      END LOOP;
    END IF;
  EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'planio comment notification: %', SQLERRM;
  END;
  RETURN NULL;
END
$$;
CREATE CONSTRAINT TRIGGER "task_feeds_notify_insert" AFTER INSERT ON "task_feeds"
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION "planio_task_feed_notify_trg"();
CREATE CONSTRAINT TRIGGER "task_feeds_notify_update" AFTER UPDATE ON "task_feeds"
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN (OLD."description" IS DISTINCT FROM NEW."description")
  EXECUTE FUNCTION "planio_task_feed_notify_trg"();

-- Likes on a task (its assignee, else its creator) and on a comment (its author).
CREATE FUNCTION "planio_like_notify_trg"() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
  r text;
  ws text;
BEGIN
  IF "planio_notify_off"() THEN
    RETURN NULL;
  END IF;
  BEGIN
    ws := "planio_task_workspace"(NEW."task_id");
    IF TG_TABLE_NAME = 'task_likes' THEN
      SELECT coalesce(nullif(t."assignee_id", ''), t."created_by") INTO r FROM "tasks" t WHERE t."id" = NEW."task_id";
      PERFORM "planio_notify"(r, NEW."teammate_id", 'liked', coalesce(ws, NEW."workspace_id"), NEW."task_id",
        NULL, NULL, NULL, jsonb_build_object('target', 'task'),
        'liked:task:' || NEW."task_id", interval '1 day');
    ELSE
      SELECT f."teammate_id" INTO r FROM "task_feeds" f WHERE f."id" = NEW."task_feed_id";
      PERFORM "planio_notify"(r, NEW."teammate_id", 'liked', ws, NEW."task_id", NULL, NEW."task_feed_id", NULL,
        jsonb_build_object('target', 'comment',
          'excerpt', (SELECT "planio_doc_text"(f."description", 160) FROM "task_feeds" f WHERE f."id" = NEW."task_feed_id")),
        'liked:feed:' || NEW."task_feed_id", interval '1 day');
    END IF;
  EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'planio like notification: %', SQLERRM;
  END;
  RETURN NULL;
END
$$;
CREATE CONSTRAINT TRIGGER "task_likes_notify" AFTER INSERT ON "task_likes"
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION "planio_like_notify_trg"();
CREATE CONSTRAINT TRIGGER "task_feed_likes_notify" AFTER INSERT ON "task_feed_likes"
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION "planio_like_notify_trg"();

-- Added as a collaborator (follower) of a task.
CREATE FUNCTION "planio_collaborator_notify_trg"() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF "planio_notify_off"() THEN
    RETURN NULL;
  END IF;
  IF "planio_actor"() IS NULL THEN
    RETURN NULL;
  END IF;
  BEGIN
    PERFORM "planio_notify"(NEW."teammate_id", "planio_actor"(), 'collaborator_added',
      "planio_task_workspace"(NEW."task_id"), NEW."task_id", NULL, NULL, NULL, '{}'::jsonb,
      'collaborator_added:' || NEW."task_id", interval '1 day');
  EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'planio collaborator notification: %', SQLERRM;
  END;
  RETURN NULL;
END
$$;
CREATE CONSTRAINT TRIGGER "task_collaborators_notify" AFTER INSERT ON "task_collaborators"
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION "planio_collaborator_notify_trg"();

-- Added to a project.
CREATE FUNCTION "planio_project_member_notify_trg"() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF "planio_notify_off"() THEN
    RETURN NULL;
  END IF;
  -- Only when a teammate added them (not when they create a project or sign up).
  IF "planio_actor"() IS NULL THEN
    RETURN NULL;
  END IF;
  BEGIN
    PERFORM "planio_notify"(NEW."teammate_id", "planio_actor"(), 'project_added',
      (SELECT p."workspace_id" FROM "projects" p WHERE p."id" = NEW."project_id" AND NOT p."is_template"),
      NULL, NEW."project_id", NULL, NULL, jsonb_build_object('role', NEW."role"),
      'project_added:' || NEW."project_id", interval '1 day');
  EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'planio project member notification: %', SQLERRM;
  END;
  RETURN NULL;
END
$$;
CREATE CONSTRAINT TRIGGER "project_teammates_notify" AFTER INSERT ON "project_teammates"
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION "planio_project_member_notify_trg"();

-- An invite was accepted: tell whoever sent it.
CREATE FUNCTION "planio_invite_notify_trg"() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF "planio_notify_off"() THEN
    RETURN NULL;
  END IF;
  BEGIN
    PERFORM "planio_notify"(NEW."invited_by", NEW."accepted_by", 'invite_accepted', NEW."workspace_id",
      NULL, NULL, NULL, NULL, jsonb_build_object('email', NEW."email", 'role', NEW."role"),
      'invite_accepted:' || NEW."id", interval '0');
  EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'planio invite notification: %', SQLERRM;
  END;
  RETURN NULL;
END
$$;
CREATE CONSTRAINT TRIGGER "workspace_invites_notify" AFTER UPDATE ON "workspace_invites"
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW
  WHEN (OLD."accepted_at" IS NULL AND NEW."accepted_at" IS NOT NULL)
  EXECUTE FUNCTION "planio_invite_notify_trg"();

-- A project status update: the project's members.
CREATE FUNCTION "planio_status_update_notify_trg"() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
  r text;
  ws text;
BEGIN
  IF "planio_notify_off"() THEN
    RETURN NULL;
  END IF;
  BEGIN
    SELECT p."workspace_id" INTO ws FROM "projects" p WHERE p."id" = NEW."project_id";
    FOR r IN SELECT DISTINCT pt."teammate_id" FROM "project_teammates" pt WHERE pt."project_id" = NEW."project_id" LOOP
      PERFORM "planio_notify"(r, NEW."author_id", 'status_update', ws, NULL, NEW."project_id", NULL, NULL,
        jsonb_build_object('status', NEW."status", 'title', NEW."title", 'excerpt', left(NEW."note", 160),
                           'statusUpdateId', NEW."id"),
        'status_update:' || NEW."id", interval '0');
    END LOOP;
  EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'planio status update notification: %', SQLERRM;
  END;
  RETURN NULL;
END
$$;
CREATE CONSTRAINT TRIGGER "project_status_updates_notify" AFTER INSERT ON "project_status_updates"
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION "planio_status_update_notify_trg"();

-- @mentions in workspace messages (threads and replies).
CREATE FUNCTION "planio_message_notify_trg"() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
  m text;
  old_mentions text[] := '{}';
  excerpt text;
BEGIN
  IF "planio_notify_off"() THEN
    RETURN NULL;
  END IF;
  BEGIN
    IF NOT EXISTS (SELECT 1 FROM "workspace_messages" WHERE "id" = NEW."id") THEN
      RETURN NULL;
    END IF;
    IF TG_OP = 'UPDATE' THEN
      old_mentions := "planio_doc_mentions"(OLD."body");
    END IF;
    excerpt := "planio_doc_text"(NEW."body", 160);
    FOREACH m IN ARRAY "planio_doc_mentions"(NEW."body") LOOP
      IF NOT m = ANY(old_mentions) THEN
        PERFORM "planio_notify"(m, NEW."author_id", 'mentioned', NEW."workspace_id", NULL, NULL, NULL, NEW."id",
          jsonb_build_object('source', 'message', 'excerpt', excerpt,
            'threadId', coalesce(NEW."parent_id", NEW."id"),
            'title', coalesce((SELECT t."title" FROM "workspace_messages" t
                               WHERE t."id" = coalesce(NEW."parent_id", NEW."id")), '')),
          'mentioned:message:' || NEW."id", interval '1 day');
      END IF;
    END LOOP;
  EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'planio message notification: %', SQLERRM;
  END;
  RETURN NULL;
END
$$;
CREATE CONSTRAINT TRIGGER "workspace_messages_notify_insert" AFTER INSERT ON "workspace_messages"
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION "planio_message_notify_trg"();
CREATE CONSTRAINT TRIGGER "workspace_messages_notify_update" AFTER UPDATE ON "workspace_messages"
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN (OLD."body" IS DISTINCT FROM NEW."body")
  EXECUTE FUNCTION "planio_message_notify_trg"();

-- ---------------------------------------------------------------- scheduled jobs

-- Due-soon (due within 24 hours) and overdue (due within the last 24 hours)
-- alerts for open, assigned tasks; each fires once per task, assignee and due
-- instant. Safe to run concurrently. Returns the number of alerts.
CREATE FUNCTION "planio_run_due_alerts"() RETURNS integer LANGUAGE plpgsql VOLATILE AS $$
DECLARE
  r record;
  n integer := 0;
  ws text;
BEGIN
  FOR r IN
    WITH due AS (
      SELECT t."id", t."assignee_id", coalesce(t."due_time", t."due_date") AS due_at
      FROM "tasks" t
      WHERE NOT t."completed" AND t."assignee_id" IS NOT NULL AND t."assignee_id" <> ''
        AND coalesce(t."due_time", t."due_date") BETWEEN now() - interval '24 hours' AND now() + interval '24 hours'
        AND NOT EXISTS (SELECT 1 FROM "deleted_tasks" d WHERE d."task_id" = t."id")
    )
    INSERT INTO "notification_due_alerts" ("task_id", "teammate_id", "kind", "due_at")
    SELECT d."id", d."assignee_id", CASE WHEN d.due_at <= now() THEN 'overdue' ELSE 'due_soon' END, d.due_at
    FROM due d
    ON CONFLICT DO NOTHING
    RETURNING "task_id", "teammate_id", "kind", "due_at"
  LOOP
    ws := "planio_task_workspace"(r."task_id");
    PERFORM "planio_notify"(r."teammate_id", NULL, r."kind", ws, r."task_id", NULL, NULL, NULL,
      jsonb_build_object('dueAt', r."due_at"), r."kind" || ':' || r."task_id", interval '0');
    n := n + 1;
  END LOOP;
  RETURN n;
END
$$;

-- Fire the reminders that are due, each exactly once (rows are claimed with
-- SKIP LOCKED and marked fired in the same statement). Returns how many fired.
CREATE FUNCTION "planio_fire_reminders"() RETURNS integer LANGUAGE plpgsql VOLATILE AS $$
DECLARE
  r record;
  n integer := 0;
BEGIN
  FOR r IN
    UPDATE "task_reminders" SET "fired_at" = now()
    WHERE "id" IN (SELECT "id" FROM "task_reminders"
                   WHERE "fired_at" IS NULL AND "remind_at" <= now()
                   ORDER BY "remind_at" LIMIT 500 FOR UPDATE SKIP LOCKED)
    RETURNING *
  LOOP
    PERFORM "planio_notify"(r."teammate_id", NULL, 'reminder', r."workspace_id", r."task_id", NULL, NULL, NULL,
      jsonb_build_object('note', r."note", 'remindAt', r."remind_at", 'reminderId', r."id"),
      'reminder:' || r."id", interval '0');
    n := n + 1;
  END LOOP;
  RETURN n;
END
$$;

-- ---------------------------------------------------------------- existing activity

-- Turn the old Inbox activity rows (task activities "Your tasks for …" and
-- workspace activities "X added new tasks") into notifications of their
-- teammate, keeping their times, archive and read state. Idempotent.
CREATE FUNCTION "planio_notifications_from_activities"() RETURNS integer LANGUAGE plpgsql VOLATILE AS $$
DECLARE
  n integer := 0;
  c integer;
BEGIN
  -- Task activities: one "assigned" entry per task.
  INSERT INTO "notifications" ("id", "workspace_id", "recipient_id", "actor_id", "kind", "task_id", "data",
    "coalesce_key", "created_at", "updated_at", "read_at", "archived_at", "email_state")
  SELECT "planio_new_id"('0NA'), a."workspace_id", a."teammate_id",
         nullif(t."created_by", a."teammate_id"), 'assigned', t."id",
         jsonb_build_object('activityId', a."id"), 'assigned:' || t."id", a."created_at", a."updated_at",
         (SELECT r."read_at" FROM "activity_reads" r WHERE r."teammate_id" = a."teammate_id" AND r."activity_id" = a."id"),
         CASE WHEN a.archived THEN a."updated_at" END, 'skipped'
  FROM (SELECT "id", "workspace_id", "teammate_id", "created_at", "updated_at", false AS archived FROM "task_activities"
        UNION ALL
        SELECT "id", "workspace_id", "teammate_id", "created_at", "updated_at", true FROM "archived_task_activities") a
  JOIN (SELECT "task_activity_id" AS aid, "task_id" FROM "task_activity_tasks"
        UNION ALL SELECT "archived_task_activity_id", "task_id" FROM "archived_task_activity_tasks") l ON l.aid = a."id"
  JOIN "tasks" t ON t."id" = l."task_id"
  WHERE NOT EXISTS (SELECT 1 FROM "notifications" x WHERE x."recipient_id" = a."teammate_id"
                    AND x."task_id" = t."id" AND x."data" ->> 'activityId' = a."id");
  GET DIAGNOSTICS c = ROW_COUNT;
  n := n + c;
  -- Workspace activities: one "task_added" entry listing the tasks.
  INSERT INTO "notifications" ("id", "workspace_id", "recipient_id", "actor_id", "kind", "project_id", "data",
    "coalesce_key", "created_at", "updated_at", "read_at", "archived_at", "email_state")
  SELECT "planio_new_id"('0NA'), a."workspace_id", a."teammate_id",
         (SELECT t."created_by" FROM "tasks" t WHERE t."id" = (array_agg(l."task_id" ORDER BY l."task_id"))[1]),
         'task_added', a."project_id",
         jsonb_build_object('activityId', a."id", 'taskIds', to_jsonb(array_agg(l."task_id" ORDER BY l."task_id"))),
         'task_added:' || a."project_id" || ':' || a."id", a."created_at", a."updated_at",
         (SELECT r."read_at" FROM "activity_reads" r WHERE r."teammate_id" = a."teammate_id" AND r."activity_id" = a."id"),
         CASE WHEN a.archived THEN a."updated_at" END, 'skipped'
  FROM (SELECT "id", "workspace_id", "teammate_id", "project_id", "created_at", "updated_at", false AS archived FROM "workspace_activities"
        UNION ALL
        SELECT "id", "workspace_id", "teammate_id", "project_id", "created_at", "updated_at", true FROM "archived_workspace_activities") a
  JOIN (SELECT "workspace_activity_id" AS aid, "task_id" FROM "workspace_activity_tasks"
        UNION ALL SELECT "archived_workspace_activity_id", "task_id" FROM "archived_workspace_activity_tasks") l ON l.aid = a."id"
  WHERE EXISTS (SELECT 1 FROM "projects" p WHERE p."id" = a."project_id")
    AND NOT EXISTS (SELECT 1 FROM "notifications" x WHERE x."recipient_id" = a."teammate_id"
                    AND x."data" ->> 'activityId' = a."id")
  GROUP BY a."id", a."workspace_id", a."teammate_id", a."project_id", a."created_at", a."updated_at", a.archived;
  GET DIAGNOSTICS c = ROW_COUNT;
  RETURN n + c;
END
$$;

SELECT "planio_notifications_from_activities"();
