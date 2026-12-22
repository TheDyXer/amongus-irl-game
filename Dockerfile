FROM node:22-bookworm-slim AS frontend
WORKDIR /build
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci
COPY frontend/ ./
RUN npm run build

FROM rust:1-bookworm AS server
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY .cargo/ .cargo/
COPY server/ server/
COPY tools/ tools/
# touch: files keep their commit time, so after a rollback cargo would take the cached build for current.
# cp: the cache mount is not part of the image.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/target \
    touch server/src/lib.rs server/src/main.rs \
    && cargo build --release --locked -p aui-server \
    && cp target/release/aui-server /aui-server

FROM debian:bookworm-slim
# The certificates that the push services are checked with.
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=server /aui-server ./
COPY --from=frontend /build/dist/ static/
# A new volume takes over the owner of this folder.
RUN mkdir data && chown 10001:10001 data
USER 10001:10001
CMD ["/app/aui-server"]
