# ---- build ----
FROM rust:1-slim-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release

# ---- run ----
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 nexus \
    && mkdir -p /data && chown nexus /data
WORKDIR /app
COPY --from=build /src/target/release/nexus /app/nexus
COPY static /app/static
ENV HOST=0.0.0.0 \
    PORT=3000 \
    DATA_DIR=/data \
    STATIC_DIR=/app/static
USER nexus
VOLUME /data
EXPOSE 3000
CMD ["/app/nexus"]
