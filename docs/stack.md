# haku. / stack

**The technology behind email infrastructure, without the infrastructure.**

---

## Philosophy

Haku should be built on a small, dependable set of technologies. The stack should make the product easier to operate, not become a product in itself.

- Prefer standard protocols and mature primitives.
- Share the mail engine between native and managed deployments.
- Keep provider-specific code at the boundaries.
- Isolate data by instance; share execution infrastructure.
- Introduce new services only when a clear need exists.
- Prefer boring infrastructure and excellent developer experience.

This document describes the intended stack, not a locked dependency manifest. **Direction** means an established architectural preference; **Candidate** means a suggested implementation to evaluate; **Open** means intentionally undecided.

## At a glance

| Layer | Technology | Status |
| --- | --- | --- |
| Mail engine | Rust | Direction |
| Product applications | TypeScript | Candidate |
| Console | React, TanStack Start | Candidate |
| Management API | Effect HttpApi | Candidate |
| Platform authentication | Better Auth | Direction |
| Platform database | PostgreSQL | Direction |
| Mail metadata | SQLite-compatible SQL | Direction |
| Managed mail metadata | Cloudflare D1 and Turso, provider-agnostic | Candidate |
| Message objects | Filesystem / S3-compatible storage | Direction |
| Managed message objects | Cloudflare R2 | Preferred direction |
| Native execution | Tokio, containers | Candidate |
| Managed execution | Cloudflare Workers | Candidate |
| Persistent ingress | Native Rust service | Direction |
| Self-hosting | Docker Compose | Direction |
| Observability | OpenTelemetry, structured logs | Candidate |
| CI/CD | GitHub Actions, OCI images | Candidate |

## Repository

```text
haku/
├── apps/
│   ├── console/        # Management experience
│   ├── api/            # Public management API
│   ├── cli/            # Developer tooling
│   └── www/            # Website and documentation
├── packages/
│   ├── ui/             # Shared UI components for console and www
│   └── sdk/            # TypeScript client for the management API
├── infra/
│   ├── edge/           # Persistent protocol connections
│   ├── compute/        # Mail operations
│   └── worker/         # Background work and delivery
├── crates/
│   ├── core/           # Domain model and mail engine
│   ├── protocol/       # Email protocol implementations
│   ├── storage/        # Persistence and provider adapters
│   ├── delivery/       # Outbound delivery mechanisms
│   ├── jobs/           # Job handlers and retry rules
│   ├── contract/       # Internal Compute API types
│   └── auth/           # SPF, DKIM and DMARC checks
├── deploy/
│   ├── docker/         # Docker Compose, the default self-hosted setup
│   ├── cloudflare/     # Cloudflare target, used by Haku Cloud
│   └── aws/            # AWS target for self-hosters
├── Cargo.toml          # Cargo workspace
├── package.json        # bun workspaces
└── compose.yaml
```

`apps` contains product-facing applications. `packages` contains shared TypeScript libraries. `infra` contains independently deployable Haku services. `crates` contains reusable Rust libraries, not additional services. `deploy` contains deployment targets. The CLI language and exact application workspace layout remain flexible.

## Product layer

The control plane manages organizations, instances, domains, mail accounts, access and usage. It does not process raw mail traffic.

A domain is verified by at most one instance across the whole platform. Verification is proven through DNS, and when another instance proves ownership of an already verified domain, the domain moves to that instance and the previous one loses it.

| Concern | Proposed technology |
| --- | --- |
| Language | TypeScript |
| Effects, errors and validation | Effect 4, including Effect Schema |
| UI | React |
| Routing and application framework | TanStack Start |
| Server state | TanStack Query |
| UI primitives | Base UI |
| Styling | Tailwind CSS |
| Management API | Effect HttpApi (`effect/http-api`) |
| Authentication | Better Auth |
| Database access | Drizzle ORM's own Effect client (schema and migrations in Drizzle, queries in Effect) |
| CLI | Effect CLI (`effect/cli`) on `packages/sdk`, compiled with `bun build --compile` |
| Package management | bun with workspaces |
| Formatting | oxfmt |
| Linting | oxlint with type-aware rules, and `@effect/tsgo` for Effect-specific checks |

These are candidates rather than requirements. Effect 4 merged the former platform, CLI and SQL packages into `effect`; its HttpApi and SQL modules are still marked unstable, and Drizzle's Effect 4 client ships with Drizzle 1.0, which is a release candidate, so these versions are pinned exactly. A lightweight workspace is enough initially; add Turborepo only if build orchestration becomes useful.

The console, CLI and public API should expose the same resource model. The API is declared once with Effect HttpApi; the server, the typed client in `packages/sdk` and the OpenAPI document are all derived from that declaration. Better Auth is mounted as a plain request handler alongside it. Platform identities and mailbox credentials are separate security domains. Better Auth manages platform users and organizations, not IMAP or SMTP authentication.

The CLI is TypeScript so it shares the generated SDK with the console instead of maintaining a second API client; `bun build --compile` produces standalone binaries for distribution. Better Auth uses its Drizzle adapter against the same PostgreSQL schema.

Drizzle owns the PostgreSQL schema and migrations, including the job queue, from the first milestone. Rust services only query it, and CI checks their queries against the migrated schema.

## Mail infrastructure

Rust is the foundation of the mail engine. It provides predictable resource usage, strong types and a path to both native and WebAssembly execution.

| Service | Responsibility | Execution |
| --- | --- | --- |
| Edge | TCP, TLS, protocol sessions, routing and IMAP IDLE | Persistent native process |
| Compute | Authentication, mailbox operations, message ingestion and state changes | Native or on demand |
| Worker | Delivery, retries, maintenance and background processing | Native or event driven |

### Rust ecosystem

| Concern | Candidate |
| --- | --- |
| Native async runtime | Tokio |
| Native HTTP services | Axum |
| HTTP client | reqwest, or target-specific fetch adapter |
| TLS | rustls / tokio-rustls |
| Serialization | serde / serde_json |
| Error handling | thiserror; anyhow at executable boundaries |
| Logging and tracing | tracing / tracing-subscriber |
| Databases | sqlx |
| MIME parsing | mail-parser |
| Mail composition | mail-builder |
| Mail authentication | mail-auth |
| SMTP delivery | lettre or a dedicated transport adapter |
| Cloudflare execution | workers-rs |
| Tests | cargo test; integration tests against real services |

IMAP uses `imap-types`, `imap-codec` and `imap-next`, pinned exactly and kept behind Haku's own interfaces. MIME uses `mail-parser`, and `mail-builder` once Haku composes messages. SPF, DKIM and DMARC use `mail-auth` in `crates/auth`. The JMAP layer is built in this repository (see the [JMAP research](research/jmap.md)). SMTP protocol code starts as a copy of `smtp-proto` 0.2.5, keeping its notices, and is maintained in this repository. See the [library research](research/mail-protocol-libraries.md). The toolchain is pinned in `rust-toolchain.toml`.

Other library selections are provisional. Review maintenance, licenses, protocol completeness and target compatibility before adoption. Native networking, Tokio-specific APIs, TLS and database drivers should remain outside the portable core where necessary. WASM support is a design constraint, not an already verified property of this stack: `crates/core` and `crates/protocol` stay free of Tokio and direct I/O, and CI checks that they build for `wasm32-unknown-unknown`.

### Protocols

- SMTP / ESMTP for inbound and outbound transport.
- Authenticated SMTP submission for mail clients.
- IMAP for mailbox access and synchronization, including IDLE.
- MIME and RFC 5322 for message representation.
- SPF, DKIM and DMARC for mail authentication and policy.
- JMAP for mailbox access, supported from the start and served by Edge.

Prefer mature parsers and protocol libraries where they meet Haku's needs. Implement the Haku-specific session and mailbox behavior around them. The exact supported extensions and interoperability requirements belong in a separate protocol RFC.

## Storage

**Storage is durable. Compute is temporary.**

Every instance owns an independent mail database and a scoped message namespace. The platform registry knows where that data lives; the mail engine does not need to know which provider hosts it.

| Data | Self-hosted | Managed |
| --- | --- | --- |
| Organizations, instances, routing, provisioning | PostgreSQL | PostgreSQL |
| Mail accounts, mailbox state, message metadata | SQLite per instance | Cloudflare D1 or Turso |
| Raw messages and attachments | Local filesystem | S3 Compatible providers |
| Change history | Instance database | Instance database |
| Shared scheduling and notification references | PostgreSQL | PostgreSQL |

### Metadata

Use a common SQLite-compatible mail schema and shared migrations. Keep storage operations behind a small interface based on domain operations and atomic writes. Avoid building a general-purpose database framework.

The storage layer is provider-agnostic: Cloudflare D1 and Turso are both supported managed targets behind the same interface, and neither is preferred. Each adapter still needs validation of dynamic database access, transaction semantics, latency, limits and migration workflows. Local SQLite should not depend on any managed provider. Do not mount writable SQLite databases across networked hosts or treat object storage as a writable SQLite filesystem.

Migrations are plain SQL in `crates/storage`. How they are applied and how writes are ordered is described in the [architecture](architecture.md#instance-data).

### Message objects

Store raw RFC 5322 messages separately from metadata. The filesystem and S3-compatible adapters should expose the same object-oriented interface. Keep attachment extraction and indexing optional until required.

Instance-specific keys are useful for organization, but isolation must be enforced by authorization and scoped access, not by naming alone.

### Coordination

PostgreSQL provides the durable job queue and IMAP change notifications through LISTEN/NOTIFY, self-hosted and managed. See [background work](architecture.md#background-work) and [IMAP IDLE](architecture.md#imap-idle).

## Communication

Internal HTTP with typed request and response contracts. See [communication between services](architecture.md#communication-between-services).

Avoid introducing gRPC, a service mesh, a dedicated event broker or an actor runtime before there is a measured need.

## Deployment

### Self-hosted Haku

Docker Compose is the default deployment experience. Edge, Compute and Worker each build their own binary and image and run as separate containers; Compose is what packages them into one installable unit. PostgreSQL handles platform state and coordination. On a single host, Compute holds the volume with instance databases and message objects, and Worker only reads message objects. Product applications are deployed alongside them as needed.

```text
Mail clients → Edge → Compute → SQLite + filesystem
                      Worker ↗ (mail metadata through Compute)
Console / API → PostgreSQL (registry and coordination)
```

Use a remote database backend or explicit storage placement for multi-host deployments; a shared network mount is not a substitute for safe SQLite replication.

Docker Compose is the default, not the only option. `deploy/` also ships an AWS target for operators who want to run Haku on their own AWS account. Haku Cloud does not use AWS; the target exists so self-hosters are not locked into one provider.

### Haku Cloud

The managed deployment uses the same service boundaries and mail engine, with provider-backed storage and on-demand execution.

```text
Mail clients → Persistent Edge → Compute (Workers) → D1 or Turso + R2
                         Worker (Workers) ↗ (mail metadata through Compute)
Console / API → PostgreSQL (registry and coordination)
```

Cloudflare is the preferred execution provider for Haku Cloud, not a requirement for self-hosting. The metadata database stays provider-agnostic. The exact Workers entry points, database access mechanism, triggers and PostgreSQL connectivity will be selected through prototypes. A native Compute or Worker deployment remains a fallback.

Scale-to-zero refers to the absence of dedicated idle instance compute. Shared ingress, coordination and storage may still consume resources and incur costs.

### Outbound delivery

Use a delivery adapter so the mail engine is independent of the final SMTP transport. Worker owns the delivery queue, retries and sending controls. The final SMTP connection is made by a relay pool on hosts that allow outbound port 25 and reverse DNS (see ADR 0005).

In Haku Cloud, Worker applies these controls before mail reaches the relay:

- **IP pools:** probation for new instances, with low daily limits on separate IPs; standard after a clean sending history; dedicated IPs as a paid tier.
- **Verified domains only:** an instance sends only from domains it has verified, with DKIM signing required.
- **Rate limits** for each instance and each mail account.
- **Reputation tracking** for each instance: bounces, feedback loops, Google Postmaster Tools and Microsoft SNDS.
- **Automatic pause** of outbound mail when bounce or complaint rates cross a threshold. Receiving and IMAP keep working.
- **Suppression lists** for each instance, and outbound spam scoring before relay.

Instance owners see their sending status, rates and any pause reason in the console, and are notified by email and an API event when they approach a threshold or are paused. Bulk and marketing mail is out of scope at launch.

## Security and operations

| Concern | Direction / candidate |
| --- | --- |
| Mail credentials | Argon2id password hashing; scoped application credentials |
| Transport security | TLS; automated certificate lifecycle, ACME where appropriate |
| Internal service access | Authenticated requests and least privilege |
| Tenant isolation | Independent databases, authorized object namespaces |
| Secrets | Deployment secret store; no credentials in repository |
| Observability | OpenTelemetry, structured tracing, Prometheus-compatible metrics where useful |
| Backups | Consistent instance snapshots, message manifests and restore tests |
| CI | GitHub Actions; Cargo and bun checks |
| Packaging | OCI images, multi-stage builds |
| Dependency maintenance | Dependabot or Renovate |

Logs and telemetry should avoid message bodies, credentials, raw authorization headers and unnecessary personal data. Operational access to customer data should be restricted and audited. Independent databases do not by themselves guarantee zero-access privacy.

## Development workflow

- Cargo workspace for Rust services and libraries; bun workspace for TypeScript applications.
- CI stays simple, clear and easy to extend. From the first commit it runs `rustfmt`, Clippy and Cargo tests, the `wasm32-unknown-unknown` build of `crates/core` and `crates/protocol`, oxfmt, oxlint and the TypeScript type check, Drizzle migrations with the Rust queries checked against them, and dependency licenses against an allowlist. End-to-end tests are added once the services exist. Code standards are in [CODING_STANDARDS.md](../CODING_STANDARDS.md); commit and pull request conventions are defined separately.
- Docker Compose for local integration environments.
- Test real SMTP and IMAP client interoperability, concurrent mailbox writes, tenant isolation, retry behavior and restore workflows.
- Use synthetic email fixtures instead of real customer mail.
- Keep shared configuration and protocol contracts small and explicit.

## What we are not building

No custom actor system, dedicated tenant containers, mandatory Kubernetes, custom database replication, storage microservice or general-purpose event platform. These are non-goals for the initial architecture, not permanent restrictions.

## To triage later

- [ ] Run the engine in a WebAssembly runtime and on Workers; the libraries are only compile-checked.
- [ ] Relay hosting provider and exact bounce and complaint thresholds.
- [ ] Public API contracts and CLI distribution.
- [ ] Full-text search, backups and restore guarantees.
- [ ] Cloud deployment topology and operational cost.

Keep these decisions in focused RFCs as the project matures. The stack should evolve in service of the vision, not the other way around.

---

**haku.** · Open source. Isolated by design. On demand.
