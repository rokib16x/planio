-- Email/password authentication: password hashes and refresh sessions.
ALTER TABLE "teammates" ADD COLUMN "password_hash" text;
CREATE UNIQUE INDEX "teammates_email_key" ON "teammates" (lower("email"));

CREATE TABLE "sessions" (
  "id" varchar(64) PRIMARY KEY,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "refresh_token_hash" text NOT NULL,
  "user_agent" text,
  "expires_at" timestamptz NOT NULL,
  "revoked_at" timestamptz,
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "sessions" ("teammate_id");
