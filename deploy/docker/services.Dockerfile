# Builds Edge, Compute, Worker and Relay in one stage for their separate images.
FROM rust:1.100.1-slim-trixie AS build
WORKDIR /src
# The toolchain file asks for components and the WebAssembly target that
# release binaries do not need.
ENV RUSTUP_TOOLCHAIN=1.100.1
COPY Cargo.toml Cargo.lock clippy.toml ./
COPY crates crates
COPY infra infra
COPY deploy/docker/healthcheck.rs /src/healthcheck.rs
# Git worktrees can supply source files older than artifacts in the cache.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target,sharing=locked \
    find crates infra -type f -exec touch {} + \
    && cargo build --locked --release --bin haku-edge --bin haku-compute --bin haku-worker --bin haku-relay \
    && rustc -O /src/healthcheck.rs -o /out-healthcheck \
    && mkdir -p /out/instances \
    && cp /out-healthcheck /out/healthcheck \
    && cp target/release/haku-edge target/release/haku-compute target/release/haku-worker target/release/haku-relay /out/

FROM gcr.io/distroless/cc-debian13:nonroot AS edge
COPY --from=build /out/healthcheck /usr/local/bin/healthcheck
COPY --from=build /out/haku-edge /usr/local/bin/haku-edge
ENTRYPOINT ["/usr/local/bin/haku-edge"]

FROM gcr.io/distroless/cc-debian13:nonroot AS compute
COPY --from=build /out/healthcheck /usr/local/bin/healthcheck
# A new named volume copies this directory and its nonroot owner.
COPY --from=build --chown=nonroot:nonroot /out/instances /var/lib/haku/instances
COPY --from=build /out/haku-compute /usr/local/bin/haku-compute
ENTRYPOINT ["/usr/local/bin/haku-compute"]


FROM gcr.io/distroless/cc-debian13:nonroot AS worker
COPY --from=build /out/haku-worker /usr/local/bin/haku-worker
ENTRYPOINT ["/usr/local/bin/haku-worker"]

FROM gcr.io/distroless/cc-debian13:nonroot AS relay
COPY --from=build /out/healthcheck /usr/local/bin/healthcheck
COPY --from=build /out/haku-relay /usr/local/bin/haku-relay
ENTRYPOINT ["/usr/local/bin/haku-relay"]
