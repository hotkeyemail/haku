# Portable mail engine core

`crates/core` and `crates/protocol` contain no Tokio, no sockets and no direct filesystem or database access; all I/O goes through traits implemented in `crates/storage`, `crates/delivery` and the services. CI builds both crates for `wasm32-unknown-unknown` from the first commit. Haku Cloud is meant to run Compute and Worker on WebAssembly runtimes such as Cloudflare Workers, and retrofitting portability into an engine written against Tokio would mean rewriting it.

## Considered Options

- **Native-first, port later**: faster start, but every I/O call written against Tokio would have to be found and redesigned before the managed version could exist.
- **Full Workers runtime from day one**: verifies the managed path early, but slows the self-hosted milestone for a target that is not needed yet.

## Consequences

- Some convenient crates are off-limits in the core if they pull in Tokio or native-only dependencies.
- The core will look unusually abstract for a native server; that is deliberate.
