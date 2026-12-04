# Provider-agnostic instance metadata

Each instance's mail metadata lives in its own SQLite-compatible database, and the storage layer supports Cloudflare D1 and Turso as equal managed backends, alongside local SQLite for self-hosting. We do not prefer a managed provider because the platform must stay portable and neither provider has been validated against Haku's access patterns yet.

## Considered Options

- **D1 as the preferred managed target**: simplest fit with Cloudflare Workers execution, but would tie Haku Cloud's data model to one vendor before validation.
- **Turso only**: portable across execution providers, but drops D1's native integration with Workers.

## Consequences

- The storage interface is limited to what both backends support: shared schema and migrations, domain-level operations, atomic writes. Provider-specific features stay inside adapters.
- Both adapters must be validated for dynamic per-instance database access, transaction semantics, latency, limits and migration workflows before either is used in production.
