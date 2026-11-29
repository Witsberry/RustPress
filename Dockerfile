# RustPress as a container: Render, Railway, Fly.io, DigitalOcean App Platform, any Docker host.
# Builds a static binary from this repository, then a small image that runs it.
#
#   docker build -t rustpress .
#   docker run -p 8080:8080 -v rustpress:/data -e RP_SECRET_KEY=$(openssl rand -hex 32) rustpress
#
# Everything the site keeps (rp-config.toml, the SQLite database, uploads, themes, plugins, logs)
# lives in /data: mount a persistent volume there, or use an outside database and media storage.

FROM docker.io/library/rust:1-alpine AS build
RUN apk add --no-cache musl-dev build-base
WORKDIR /src
COPY . .
RUN cargo build --release --locked && strip target/release/rp

FROM docker.io/library/alpine:3.20
RUN apk add --no-cache ca-certificates tzdata \
 && adduser -D -u 10001 rustpress \
 && mkdir /data && chown rustpress /data
COPY --from=build /src/target/release/rp /usr/local/bin/rp
USER rustpress
# The site folder. Platforms set PORT; RustPress then listens on 0.0.0.0:$PORT.
ENV RP_ROOT=/data PORT=8080 RP_TRUSTED_PROXIES=private
VOLUME /data
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s CMD wget -qO- "http://127.0.0.1:${PORT}/robots.txt" >/dev/null || exit 1
CMD ["rp", "serve"]
