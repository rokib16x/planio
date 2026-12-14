-- Deleted task files (Planio-only). Deleting a `task_files` row (deleteTaskFile,
-- deleteTaskFeed, or any cascade) keeps the uploaded bytes so Undo can restore
-- the row; a trigger records what was removed here, re-inserting the row (Undo)
-- clears the record, and the server's sweep removes the bytes of files whose row
-- has been gone for more than a day (`planio_core::repo::social::files::sweep_deleted`).
CREATE TABLE "deleted_task_files" (
  "task_file_id" varchar(64) PRIMARY KEY,
  "src" varchar(255) NOT NULL,
  "task_id" varchar(64) NOT NULL,
  "task_feed_id" varchar(64) NOT NULL,
  "project_id" varchar(64) NOT NULL,
  "deleted_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "deleted_task_files" ("deleted_at");

CREATE FUNCTION "planio_task_file_deleted"() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  INSERT INTO "deleted_task_files" ("task_file_id", "src", "task_id", "task_feed_id", "project_id")
  VALUES (OLD."id", OLD."src", OLD."task_id", OLD."task_feed_id", OLD."project_id")
  ON CONFLICT ("task_file_id") DO UPDATE SET
    "src" = EXCLUDED."src",
    "task_id" = EXCLUDED."task_id",
    "task_feed_id" = EXCLUDED."task_feed_id",
    "project_id" = EXCLUDED."project_id",
    "deleted_at" = now();
  RETURN OLD;
END
$$;

CREATE FUNCTION "planio_task_file_restored"() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  DELETE FROM "deleted_task_files" WHERE "task_file_id" = NEW."id";
  RETURN NEW;
END
$$;

CREATE TRIGGER "task_files_deleted" AFTER DELETE ON "task_files"
  FOR EACH ROW EXECUTE FUNCTION "planio_task_file_deleted"();
CREATE TRIGGER "task_files_restored" AFTER INSERT ON "task_files"
  FOR EACH ROW EXECUTE FUNCTION "planio_task_file_restored"();
