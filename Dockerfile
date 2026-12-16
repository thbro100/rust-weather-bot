FROM rust:1.100-slim-bookworm AS builder
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --locked --release

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates libgcc-s1 \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home-dir /nonexistent --shell /usr/sbin/nologin app \
    && install --directory --owner=10001 --group=10001 /data
COPY --from=builder /build/target/release/window-weather-notifications /usr/local/bin/window-weather-notifications
USER 10001:10001
ENV RUST_LOG=info
VOLUME ["/data"]
ENTRYPOINT ["/usr/local/bin/window-weather-notifications"]
