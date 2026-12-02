# interchouette-chat - WebSocket chat on :8080
# Build context: repo root (needs backend/)

ARG RUST_IMAGE=rust:bookworm
ARG RUNTIME_IMAGE=node:24-bookworm-slim

FROM ${RUST_IMAGE} AS builder

RUN apt-get update \
  && apt-get install -y --no-install-recommends ca-certificates pkg-config binutils \
  && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY backend/Cargo.toml backend/Cargo.lock ./
COPY backend/src ./src
RUN cargo build --release \
  && strip -s target/release/interchouette-chat \
  && cp target/release/interchouette-chat /interchouette-chat

FROM ${RUNTIME_IMAGE} AS runtime

RUN apt-get update \
  && apt-get install -y --no-install-recommends ca-certificates tor chromium chromium-sandbox xvfb xauth tini \
  && rm -rf /var/lib/apt/lists/* \
  && useradd --system --uid 10001 --home /app --shell /usr/sbin/nologin chat

WORKDIR /app
COPY backend/package.json backend/package-lock.json ./
RUN npm ci --omit=dev --ignore-scripts --no-audit --no-fund
COPY --from=builder /interchouette-chat /usr/local/bin/interchouette-chat
COPY db/news.db /app/db/news.db

RUN chown -R chat:chat /app

USER chat
# Do not set CHAT_LISTEN here: Render injects PORT; the binary binds 0.0.0.0:$PORT when CHAT_LISTEN is unset.
ENV CORS_ORIGIN=https://interchouette.net \
    NEWS_DB=/app/db/news.db \
    SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt

EXPOSE 8080
# tini reaps orphaned Chromium/Xvfb children so they do not accumulate as zombies under PID 1.
ENTRYPOINT ["tini", "--"]
CMD ["interchouette-chat"]
