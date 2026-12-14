#!/usr/bin/env bash
# Back up Planio's database (and local uploads) to timestamped files, optionally
# upload them to an S3-compatible bucket, and delete old local backups.
#
#   DATABASE_URL=postgres://… scripts/backup.sh
#
# Environment:
#   DATABASE_URL              required
#   BACKUP_DIR                where files go (default ./backups)
#   BACKUP_RETENTION_DAYS     delete local backups older than this (default 14; 0 keeps all)
#   BACKUP_UPLOADS_DIR        also archive this directory (the local media store,
#                             UPLOAD_DIR) as uploads-<stamp>.tar.gz; skipped when unset
#   BACKUP_S3_BUCKET          upload the files to this bucket (skipped when unset)
#   BACKUP_S3_PREFIX          key prefix (default backups/)
#   BACKUP_S3_ENDPOINT        e.g. https://<account>.r2.cloudflarestorage.com or http://minio:9000
#                             (path-style); unset: AWS S3 (virtual-hosted style)
#   BACKUP_S3_REGION          default us-east-1 ("auto" for R2)
#   BACKUP_S3_ACCESS_KEY_ID / BACKUP_S3_SECRET_ACCESS_KEY
#                             default to S3_ACCESS_KEY_ID / S3_SECRET_ACCESS_KEY, then AWS_*
#   BACKUP_INTERVAL_SECONDS   when set, run forever, backing up every N seconds
#                             (the compose `backup` profile uses this)
#
# The dump is `pg_dump --format=custom` (compressed; restore with pg_restore, see
# docs/DEPLOY.md). Unlogged tables (rate-limit hits, relayed events) are skipped.
# Uploads need curl ≥ 7.75 (AWS SigV4). Remote retention: use a bucket lifecycle rule.
set -euo pipefail

log() { printf '%s backup: %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >&2; }

: "${DATABASE_URL:?DATABASE_URL is required}"
BACKUP_DIR=${BACKUP_DIR:-./backups}
BACKUP_RETENTION_DAYS=${BACKUP_RETENTION_DAYS:-14}
BACKUP_S3_PREFIX=${BACKUP_S3_PREFIX:-backups/}
BACKUP_S3_REGION=${BACKUP_S3_REGION:-${S3_REGION:-us-east-1}}
BACKUP_S3_ACCESS_KEY_ID=${BACKUP_S3_ACCESS_KEY_ID:-${S3_ACCESS_KEY_ID:-${AWS_ACCESS_KEY_ID:-}}}
BACKUP_S3_SECRET_ACCESS_KEY=${BACKUP_S3_SECRET_ACCESS_KEY:-${S3_SECRET_ACCESS_KEY:-${AWS_SECRET_ACCESS_KEY:-}}}

upload() {
  local file=$1 name key url
  name=$(basename "$file")
  key="${BACKUP_S3_PREFIX}${name}"
  if [[ -n "${BACKUP_S3_ENDPOINT:-}" ]]; then
    url="${BACKUP_S3_ENDPOINT%/}/${BACKUP_S3_BUCKET}/${key}"
  else
    url="https://${BACKUP_S3_BUCKET}.s3.${BACKUP_S3_REGION}.amazonaws.com/${key}"
  fi
  if [[ -z "$BACKUP_S3_ACCESS_KEY_ID" || -z "$BACKUP_S3_SECRET_ACCESS_KEY" ]]; then
    log "no S3 credentials; not uploading $name"
    return 1
  fi
  # Credentials go through a curl config on stdin, not the command line.
  printf 'user = "%s:%s"\n' "$BACKUP_S3_ACCESS_KEY_ID" "$BACKUP_S3_SECRET_ACCESS_KEY" |
    curl --fail --silent --show-error --retry 3 --config - \
      --aws-sigv4 "aws:amz:${BACKUP_S3_REGION}:s3" \
      -H "x-amz-content-sha256: UNSIGNED-PAYLOAD" \
      --upload-file "$file" "$url" >/dev/null
  log "uploaded $name to s3://${BACKUP_S3_BUCKET}/${key}"
}

backup_once() {
  local stamp dump tmp
  stamp=$(date -u +%Y%m%dT%H%M%SZ)
  mkdir -p "$BACKUP_DIR"
  dump="$BACKUP_DIR/planio-$stamp.dump"
  tmp="$dump.partial"
  log "dumping the database to $dump"
  pg_dump --format=custom --compress=6 --no-owner --no-privileges \
    --no-unlogged-table-data --file="$tmp" "$DATABASE_URL"
  mv "$tmp" "$dump"
  local files=("$dump")

  if [[ -n "${BACKUP_UPLOADS_DIR:-}" && -d "$BACKUP_UPLOADS_DIR" ]]; then
    local archive="$BACKUP_DIR/uploads-$stamp.tar.gz"
    log "archiving $BACKUP_UPLOADS_DIR to $archive"
    tar -czf "$archive.partial" -C "$BACKUP_UPLOADS_DIR" .
    mv "$archive.partial" "$archive"
    files+=("$archive")
  fi

  if [[ -n "${BACKUP_S3_BUCKET:-}" ]]; then
    for f in "${files[@]}"; do upload "$f"; done
  fi

  if [[ "$BACKUP_RETENTION_DAYS" -gt 0 ]]; then
    find "$BACKUP_DIR" -maxdepth 1 -type f \( -name 'planio-*.dump' -o -name 'uploads-*.tar.gz' \) \
      -mtime "+$BACKUP_RETENTION_DAYS" -print -delete | sed 's/^/removed old backup /' >&2 || true
  fi
  log "done ($(du -h "$dump" | cut -f1) database dump)"
}

if [[ -n "${BACKUP_INTERVAL_SECONDS:-}" ]]; then
  while true; do
    backup_once || log "backup failed; retrying next interval"
    sleep "$BACKUP_INTERVAL_SECONDS"
  done
else
  backup_once
fi
