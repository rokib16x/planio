# Deploying Planio

Planio ships as one container image (`Dockerfile`): the `planio-server` binary
and the site (wasm bundle, CSS, static assets) on a distroless base, running as
a non-root user (uid 65532), with a `HEALTHCHECK` and migrations applied on
start. Everything an instance needs to share with other instances lives in
Postgres (sessions, rate limits, live updates, job locks), so you can run one or
several behind a load balancer.

## Docker Compose on a VPS (with Caddy for HTTPS)

`docker-compose.prod.yml` runs Postgres 18, Planio and Caddy (automatic
Let's Encrypt certificates, HTTP/3, load balancing), plus optional MinIO and
scheduled backups.

```bash
# On the server (Docker + Compose v2), with DNS for your domain pointing at it:
git clone https://github.com/<you>/planio && cd planio
cp deploy/prod.env.example .env
# Edit .env: PLANIO_DOMAIN, POSTGRES_PASSWORD and AUTH_SECRET (openssl rand -hex 32)
docker compose -f docker-compose.prod.yml up -d --build
```

That's the one command; updates are `git pull && docker compose -f
docker-compose.prod.yml up -d --build` (the container is recreated: a few
seconds of downtime with one instance; migrations run on start, and in-flight
requests finish on SIGTERM).

Options:

| What | How |
|---|---|
| Two (or more) app instances | `docker compose -f docker-compose.prod.yml up -d --scale planio=2` — Caddy balances over all of them (`dynamic a planio 8080`) |
| Nightly backups | `--profile backup` (see [Backups](#backups)) |
| S3 storage in the stack (MinIO) | `--profile s3` and the `S3_*` lines in `.env` (`STORAGE_BACKEND=s3`, `S3_ENDPOINT=http://minio:9000`, path style, plain http) |
| Demo data (never on a public instance) | `docker compose -f docker-compose.prod.yml run --rm planio seed` |
| Error tracking | `SENTRY_DSN=…` |
| Metrics | scrape `http://planio:8080/metrics` from inside the Docker network (Caddy answers 404 for it outside); set `METRICS_TOKEN` to require `Authorization: Bearer …` |

Logs are JSON lines (`LOG_FORMAT=json`, the image default) with a
`request_id` on every line of a request (also sent back as `x-request-id`):
`docker compose -f docker-compose.prod.yml logs -f planio`.

### Without Compose

```bash
docker build -t planio .
docker run -d --name planio -p 8080:8080 \
  -e DATABASE_URL=postgres://planio:…@db-host:5432/planio \
  -e AUTH_SECRET=$(openssl rand -hex 32) \
  -e PUBLIC_URL=https://planio.example.com \
  -v planio-uploads:/data/uploads planio
```

Put a TLS-terminating proxy in front and keep `X-Forwarded-Host`/`Host` intact
(the CSRF check compares `Origin` with them and with `PUBLIC_URL`).

## Fly.io

`fly.toml` is ready (rolling deploys, `/readyz` health checks, media in Tigris
because machines have no shared disk):

```bash
fly launch --no-deploy --copy-config          # choose the app name / region
fly postgres create                           # or any Postgres 16+ (pg_trgm needed)
fly postgres attach <postgres-app>            # sets DATABASE_URL
fly storage create                            # Tigris bucket: sets AWS_* and BUCKET_NAME
fly secrets set AUTH_SECRET=$(openssl rand -hex 32) \
  S3_BUCKET=<BUCKET_NAME> PUBLIC_URL=https://<app>.fly.dev
fly deploy
fly scale count 2                             # optional: more instances
```

## Running several instances

Nothing extra to configure; each instance:

- relays real-time events through Postgres `LISTEN/NOTIFY` (channel
  `planio_events`; payloads over 8 kB go through the `events` table), so a
  WebSocket on instance B receives edits made on instance A;
- checks log-in and OAuth rate limits in Postgres (`rate_limit_hits`);
- learns about revoked sessions immediately (a trigger on `sessions` notifies
  every instance; revoked access tokens are refused at once and their sockets
  closed);
- runs background jobs (sweeps, purges, cleanup) under Postgres advisory locks,
  so each job runs on one instance at a time, about once an hour overall.

Size the pool with `DATABASE_MAX_CONNECTIONS` (default 20; each instance also
holds one connection for LISTEN): `instances × (pool + 1)` must stay below the
server's `max_connections`.

## Health checks

| Endpoint | Meaning |
|---|---|
| `GET /healthz` | liveness: the process answers (`{"status":"ok"}`) |
| `GET /readyz` | readiness: database reachable within 2 s and every migration applied; 503 otherwise |
| `GET /readiness_check` | old plain-text liveness probe (kept) |

The image's `HEALTHCHECK` runs `planio-server healthcheck` (GET `/healthz` on
the container's own port).

## Backups

`scripts/backup.sh` writes `planio-<UTC stamp>.dump` (`pg_dump` custom format,
compressed; unlogged tables skipped) and, with `BACKUP_UPLOADS_DIR`, an
`uploads-<stamp>.tar.gz` of the local media store; uploads both to
`BACKUP_S3_BUCKET` when set (any S3-compatible store, AWS SigV4 via curl);
deletes local backups older than `BACKUP_RETENTION_DAYS` (14). For the remote
copies use a bucket lifecycle rule. With S3 media storage, back up / version that
bucket separately.

- **Compose:** `docker compose -f docker-compose.prod.yml --profile backup up -d`
  starts a `backup` service that runs the script every
  `BACKUP_INTERVAL_SECONDS` (daily) into the `backups` volume.
  Run one now: `docker compose -f docker-compose.prod.yml --profile backup run --rm -e BACKUP_INTERVAL_SECONDS= backup`.
- **cron on the host:** `0 3 * * * cd /srv/planio && DATABASE_URL=… BACKUP_DIR=/var/backups/planio scripts/backup.sh`
  (needs `pg_dump` of the server's major version, 18).

### Restore

```bash
# 1. Stop the app so nothing writes meanwhile.
docker compose -f docker-compose.prod.yml stop planio
# 2. Restore into the (empty or existing) database.
docker compose -f docker-compose.prod.yml exec -T postgres \
  pg_restore --clean --if-exists --no-owner -U planio -d planio < backups/planio-20261122T030000Z.dump
# 3. Local media store: unpack the matching archive into the uploads volume.
docker run --rm -v planio-prod_uploads:/data/uploads -v "$PWD/backups":/b alpine \
  sh -c 'tar -xzf /b/uploads-20261122T030000Z.tar.gz -C /data/uploads && chown -R 65532:65532 /data/uploads'
# 4. Start again; migrations newer than the backup are applied on start.
docker compose -f docker-compose.prod.yml start planio
```

From the backup volume: `docker run --rm -v planio-prod_backups:/b alpine ls -l /b`.
Test a restore regularly (e.g. into a scratch database with `createdb planio_restore_test`).

## Configuration reference (operations)

| Variable | Default | Meaning |
|---|---|---|
| `DATABASE_URL` | — | Postgres connection string (required) |
| `DATABASE_MAX_CONNECTIONS` | 20 | pool size per instance |
| `AUTH_SECRET` | — | ≥ 32 random bytes, same on every instance (required) |
| `APP_ENV` | `development` | `production`: Secure cookies, HSTS, stricter CSP |
| `PUBLIC_URL` / `APP_URL` | request host | public origin (links, OAuth, CSRF allow-list) |
| `ALLOWED_ORIGINS` | — | extra origins (comma separated) allowed to make cookie POSTs |
| `LOG_FORMAT` | text (`json` in the image) | `json` for one JSON object per line |
| `RUST_LOG` | `planio=info,tower_http=info` | log filter |
| `METRICS_TOKEN` | — | bearer token required on `/metrics` |
| `SENTRY_DSN` | — | send errors and panics to Sentry (or GlitchTip…) |
| `SENTRY_ENVIRONMENT` / `SENTRY_RELEASE` | `APP_ENV` / `planio@<version>` | event tags |
| `LEPTOS_SITE_ADDR` | `0.0.0.0:8080` in the image | listen address |
| `UPLOAD_DIR`, `STORAGE_BACKEND`, `S3_*` | | media storage, see ARCHITECTURE.md ("Files") |
