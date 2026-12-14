# Image du serveur Causerie (API + interface web), pour Coolify ou tout hôte Docker.
# La base MariaDB est fournie à part (variable DATABASE_URL).

# 1. Interface Vue
FROM node:22-bookworm-slim AS web
WORKDIR /src/app
COPY app/package.json app/package-lock.json ./
RUN npm ci
COPY app/ ./
RUN npm run build

# 2. Serveur Rust
FROM rust:1-bookworm AS server
WORKDIR /src/server
COPY server/ ./
RUN cargo build --release

# 3. Image finale
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
    && useradd --system --home /data causerie && mkdir -p /data && chown causerie /data
COPY --from=server /src/server/target/release/causerie /usr/local/bin/causerie
COPY --from=web /src/app/dist /srv/web
ENV PORT=3000 DATA_DIR=/data WEB_DIR=/srv/web
USER causerie
VOLUME /data
EXPOSE 3000
HEALTHCHECK --interval=30s --timeout=5s CMD ["/bin/bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/3000 && printf 'GET /healthz HTTP/1.0\\r\\n\\r\\n' >&3 && grep -q ok <&3"]
CMD ["causerie"]
