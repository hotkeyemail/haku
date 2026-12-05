# Builds Edge and Compute in one stage; each runs from its own image.
FROM rust:1.100.1-slim-trixie AS build
WORKDIR /src
# The toolchain file asks for components and the WebAssembly target that
# release binaries do not need.
ENV RUSTUP_TOOLCHAIN=1.100.1
COPY Cargo.toml Cargo.lock clippy.toml ./
COPY crates crates
COPY infra infra
# Git worktrees can supply source files older than artifacts in the cache.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target,sharing=locked \
    find crates infra -type f -exec touch {} + \
    && cargo build --locked --release --bin haku-edge --bin haku-compute \
    && mkdir -p /out/instances \
    && cp target/release/haku-edge target/release/haku-compute /out/

FROM gcr.io/distroless/cc-debian13:nonroot AS edge
COPY --from=build /out/haku-edge /usr/local/bin/haku-edge
ENTRYPOINT ["/usr/local/bin/haku-edge"]

FROM gcr.io/distroless/cc-debian13:nonroot AS compute
# A new named volume copies this directory and its nonroot owner.
COPY --from=build --chown=nonroot:nonroot /out/instances /var/lib/haku/instances
COPY --from=build /out/haku-compute /usr/local/bin/haku-compute
ENTRYPOINT ["/usr/local/bin/haku-compute"]
