-- Infrastructure and operations: the cross-instance event bus, shared rate
-- limits, background-job bookkeeping, immediate session revocation and indexes
-- for the hottest queries. See docs/ARCHITECTURE.md ("Operations").

-- Events too large for a NOTIFY payload (8000 bytes): the publishing instance
-- stores the event here and notifies its id (`planio_core::events`). Rows are
-- read once by every other instance right away and pruned after an hour.
-- Unlogged: nothing here needs to survive a crash.
CREATE UNLOGGED TABLE events (
  id bigserial PRIMARY KEY,
  instance_id text NOT NULL,
  payload jsonb NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX events_created_at_idx ON events (created_at);

-- Sliding-window rate limits shared by every instance (log-in throttle, OAuth
-- token endpoint, client registration): one row per counted hit. `key_hash` is
-- the SHA-256 of the limited key (an email address, a client id) so no
-- personal data is stored. Pruned by the cleanup job.
CREATE UNLOGGED TABLE rate_limit_hits (
  bucket text NOT NULL,
  key_hash text NOT NULL,
  hit_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX rate_limit_hits_key_idx ON rate_limit_hits (bucket, key_hash, hit_at);
CREATE INDEX rate_limit_hits_hit_at_idx ON rate_limit_hits (hit_at);

-- Background jobs (`planio_core::repo::ops::jobs`): the last run of each job,
-- so that with several instances a job runs once per interval (an advisory
-- lock keeps two instances from running it at the same time).
CREATE TABLE ops_jobs (
  name text PRIMARY KEY,
  last_started_at timestamptz,
  last_finished_at timestamptz,
  last_ok boolean,
  last_error text,
  runs bigint NOT NULL DEFAULT 0
);

-- Revoking (or deleting) a live session tells every instance at once, so the
-- session's access tokens stop working immediately instead of when they expire
-- (`planio_core::auth::Revocations`, fed by the event bus listener).
CREATE FUNCTION planio_notify_session_revoked() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
  IF TG_OP = 'DELETE' THEN
    IF OLD.revoked_at IS NULL AND OLD.expires_at > now() THEN
      PERFORM pg_notify('planio_events', json_build_object('k', 'revoked', 's', OLD.id)::text);
    END IF;
    RETURN OLD;
  END IF;
  IF NEW.revoked_at IS NOT NULL AND OLD.revoked_at IS NULL THEN
    PERFORM pg_notify('planio_events', json_build_object('k', 'revoked', 's', NEW.id)::text);
  END IF;
  RETURN NEW;
END $$;

CREATE TRIGGER sessions_notify_revoked
  AFTER UPDATE OF revoked_at OR DELETE ON sessions
  FOR EACH ROW EXECUTE FUNCTION planio_notify_session_revoked();
CREATE INDEX sessions_revoked_at_idx ON sessions (revoked_at) WHERE revoked_at IS NOT NULL;

-- Query performance (docs/PERFORMANCE.md; measured with scripts/perf on
-- 50 000 tasks). Search and the quick task search filter with
-- `name ILIKE '%…%'` / `description::text ILIKE '%…%'`, which only a trigram
-- index can serve: a selective search went from 34 ms to 0.4 ms.
CREATE EXTENSION IF NOT EXISTS pg_trgm;
CREATE INDEX tasks_name_trgm_idx ON tasks USING gin (name gin_trgm_ops);
CREATE INDEX tasks_description_trgm_idx ON tasks USING gin ((description::text) gin_trgm_ops);
-- A teammate's My Tasks in one workspace (My Tasks, search, calendar feeds).
CREATE INDEX teammate_tasks_teammate_workspace_idx ON teammate_tasks (teammate_id, workspace_id);
