# syntax=docker/dockerfile:1

FROM --platform=$BUILDPLATFORM node:24-trixie-slim AS web
WORKDIR /src/web
RUN npm install -g pnpm@12.6.0
COPY web/package.json web/pnpm-lock.yaml ./
RUN pnpm install --frozen-lockfile
COPY web ./
RUN pnpm run build

FROM rust:1-trixie AS build
RUN apt-get update && apt-get install -y --no-install-recommends cmake
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY --from=web /src/web/dist web/dist
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p rustycast-server && cp target/release/rustycast /rustycast

FROM debian:trixie-slim
# FFmpeg is only needed for rare formats such as WMA or Musepack, and is ten times larger than
# everything else: docker build --build-arg FFMPEG=1
ARG FFMPEG=
RUN if [ -n "$FFMPEG" ]; then \
      apt-get update && apt-get install -y --no-install-recommends ffmpeg && rm -rf /var/lib/apt/lists/*; \
    fi \
    && useradd --uid 1000 --no-create-home --shell /usr/sbin/nologin rustycast \
    && mkdir /data /media/music && chown rustycast: /data /media/music
COPY LICENSE THIRD-PARTY.md THIRD-PARTY-LICENSES.txt /usr/share/doc/rustycast/
COPY --from=build /rustycast /usr/local/bin/rustycast
USER rustycast
ENV RUSTYCAST_DATA_DIR=/data RUSTYCAST_MEDIA_DIR=/media/music
VOLUME /data /media/music
EXPOSE 8000
HEALTHCHECK --interval=30s --start-period=10s CMD ["rustycast", "healthcheck"]
CMD ["rustycast"]
