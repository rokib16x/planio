# Backup runner for the compose `backup` profile: pg_dump (matching the
# server's major version) + curl for S3 uploads + scripts/backup.sh.
FROM postgres:18
RUN apt-get update \
 && apt-get install -y --no-install-recommends curl ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && mkdir -p /backups && chown postgres:postgres /backups
COPY scripts/backup.sh /usr/local/bin/planio-backup
USER postgres
ENTRYPOINT ["/usr/local/bin/planio-backup"]
