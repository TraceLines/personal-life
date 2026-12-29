FROM node:24-slim AS web
WORKDIR /build/web
COPY web/package.json web/package-lock.json* ./
RUN npm install --no-audit --no-fund
COPY web/ ./
RUN npm run build

FROM rust:1-slim AS server
WORKDIR /build
COPY server/Cargo.toml server/
COPY server/src server/src
COPY migrations migrations
RUN cd server && cargo build --release

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=server /build/server/target/release/personal-life-server /app/server
COPY --from=web /build/web/dist /app/web/dist
ENV STATIC_DIR=/app/web/dist PORT=8787
EXPOSE 8787
CMD ["/app/server"]
