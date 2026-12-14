# syntax=docker/dockerfile:1.7
#
# Planio production image: the server binary and the site (wasm bundle, CSS,
# static assets) on a distroless base (glibc, CA certificates, no shell),
# running as a non-root user.
#
#   docker build -t planio .
#   docker run -p 8080:8080 -e DATABASE_URL=... -e AUTH_SECRET=... -v planio-uploads:/data/uploads planio
#
# Migrations are embedded in the binary and applied on start. Subcommands:
#   docker run ... planio seed          # demo data (development only)
#   docker run ... planio healthcheck   # what HEALTHCHECK runs
# See docs/DEPLOY.md for Docker Compose (Caddy, MinIO, backups) and Fly.io.

# trixie: the wasm-bindgen CLI cargo-leptos downloads needs glibc ≥ 2.38.
FROM rust:1.100-trixie AS build
RUN rustup target add wasm32-unknown-unknown \
 && cargo install --locked cargo-leptos@0.3.12
WORKDIR /src
COPY . .
# The cache mounts keep the registry and build output between builds.
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    cargo leptos build --release \
 && mkdir -p /out/uploads \
 && cp target/release/planio-server /out/ \
 && strip /out/planio-server \
 && cp -r target/site /out/site

FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=build /out/planio-server /usr/local/bin/planio-server
COPY --from=build /out/site /app/site
COPY --from=build --chown=65532:65532 /out/uploads /data/uploads
WORKDIR /app
ENV APP_ENV=production \
    LEPTOS_OUTPUT_NAME=planio \
    LEPTOS_SITE_ROOT=/app/site \
    LEPTOS_SITE_PKG_DIR=pkg \
    LEPTOS_SITE_ADDR=0.0.0.0:8080 \
    LEPTOS_ENV=PROD \
    UPLOAD_DIR=/data/uploads \
    LOG_FORMAT=json \
    RUST_LOG=planio=info,tower_http=info
USER nonroot
EXPOSE 8080
VOLUME ["/data/uploads"]
HEALTHCHECK --interval=15s --timeout=5s --start-period=30s --retries=3 \
  CMD ["/usr/local/bin/planio-server", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/planio-server"]
