-- API access (Planio-only): personal access tokens and an OAuth 2.1
-- authorization server for MCP clients. Every secret is stored as a SHA-256
-- hash of a 256-bit random value; the plaintext is shown once. Tokens look like
-- `plnio_<kind>_<row id>_<secret>` so a lookup is by primary key and the hash is
-- compared in constant time (`planio_core::repo::access`).

-- Personal access tokens (`plnio_pat_…`).
CREATE TABLE "api_tokens" (
  "id" varchar(64) PRIMARY KEY,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "name" varchar(255) NOT NULL,
  "secret_hash" text NOT NULL,
  -- Last characters of the token, shown in lists so people can tell tokens apart.
  "hint" varchar(16) NOT NULL DEFAULT '',
  "scopes" text[] NOT NULL DEFAULT ARRAY['read']::text[],
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "last_used_at" timestamptz,
  "expires_at" timestamptz,
  "revoked_at" timestamptz
);
CREATE INDEX ON "api_tokens" ("teammate_id");

-- Dynamically registered OAuth clients (RFC 7591).
CREATE TABLE "oauth_clients" (
  "id" varchar(64) PRIMARY KEY,
  "client_name" varchar(255) NOT NULL,
  "client_uri" text,
  "logo_uri" text,
  "redirect_uris" text[] NOT NULL,
  -- `none` (public client, PKCE only), `client_secret_post` or `client_secret_basic`.
  "token_endpoint_auth_method" varchar(32) NOT NULL DEFAULT 'none',
  "secret_hash" text,
  "scope" text NOT NULL DEFAULT 'read write',
  "created_at" timestamptz NOT NULL DEFAULT now()
);

-- A teammate's consent to a client: groups the tokens issued to it, so the
-- settings page can list authorized apps and revoke them in one go.
CREATE TABLE "oauth_grants" (
  "id" varchar(64) PRIMARY KEY,
  "client_id" varchar(64) NOT NULL REFERENCES "oauth_clients" ("id") ON DELETE CASCADE,
  "teammate_id" varchar(64) NOT NULL REFERENCES "teammates" ("id") ON DELETE CASCADE,
  "scopes" text[] NOT NULL,
  "resource" text,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "last_used_at" timestamptz,
  "revoked_at" timestamptz
);
CREATE INDEX ON "oauth_grants" ("teammate_id");
CREATE INDEX ON "oauth_grants" ("client_id");

-- Authorization codes (`plnio_oac_…`): single use, short-lived, PKCE S256.
CREATE TABLE "oauth_codes" (
  "id" varchar(64) PRIMARY KEY,
  "grant_id" varchar(64) NOT NULL REFERENCES "oauth_grants" ("id") ON DELETE CASCADE,
  "secret_hash" text NOT NULL,
  "redirect_uri" text NOT NULL,
  "code_challenge" text NOT NULL,
  "expires_at" timestamptz NOT NULL,
  "used_at" timestamptz,
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "oauth_codes" ("grant_id");

-- Access (`plnio_oat_…`) and refresh (`plnio_ort_…`) tokens. A refresh token is
-- single use: redeeming it rotates it (`replaced_by`); presenting a rotated one
-- again revokes the whole grant (reuse detection).
CREATE TABLE "oauth_tokens" (
  "id" varchar(64) PRIMARY KEY,
  "grant_id" varchar(64) NOT NULL REFERENCES "oauth_grants" ("id") ON DELETE CASCADE,
  "kind" varchar(16) NOT NULL CHECK ("kind" IN ('access', 'refresh')),
  "secret_hash" text NOT NULL,
  "expires_at" timestamptz NOT NULL,
  "replaced_by" varchar(64),
  "revoked_at" timestamptz,
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON "oauth_tokens" ("grant_id");
