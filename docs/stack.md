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

This document lists the technologies Haku uses and how settled each choice is. It is not a locked dependency manifest. How the system behaves is in the [architecture](architecture.md), and open decisions are in the [roadmap](roadmap.md).

- **Decided** means recorded in an ADR, and changed only by a new ADR.
- **Direction** means an established preference that has not needed an ADR.
- **Candidate** means a suggested implementation, reviewed before adoption.

## At a glance

| Layer | Technology | Status |
| --- | --- | --- |
| Mail engine | Rust, with a portable core | Decided ([ADR 0004](adr/0004-portable-mail-engine-core.md)) |
| Control plane | TypeScript with Effect | Decided ([ADR 0001](adr/0001-effect-for-the-control-plane.md)) |
| Console | React, TanStack Start | Candidate |
| Management API | Effect HttpApi | Decided ([ADR 0001](adr/0001-effect-for-the-control-plane.md)) |
| Platform authentication | Better Auth | Direction |
| Platform database and job queue | PostgreSQL | Decided ([ADR 0009](adr/0009-postgresql-job-queue-with-instance-outbox.md)) |
| Instance databases | SQLite-compatible SQL | Decided ([ADR 0002](adr/0002-provider-agnostic-instance-metadata.md)) |
| Managed instance databases | Cloudflare D1 and Turso, provider-agnostic | Decided ([ADR 0002](adr/0002-provider-agnostic-instance-metadata.md)), not yet validated |
| Message storage | Filesystem / S3-compatible storage | Direction |
| Managed message storage | Cloudflare R2 | Direction |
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

`apps` contains the control plane's applications. `packages` contains shared TypeScript libraries. `infra` contains independently deployable Haku services. `crates` contains reusable Rust libraries, not additional services. `deploy` contains deployment targets. The exact application workspace layout remains flexible.

## Control plane

The control plane manages organizations, instances, domains, mail accounts, access and usage. It does not process raw mail traffic.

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

TypeScript, Effect and Effect HttpApi are decided in [ADR 0001](adr/0001-effect-for-the-control-plane.md); the rest are candidates. Effect 4 merged the former platform, CLI and SQL packages into `effect`; its HttpApi and SQL modules are still marked unstable, and Drizzle's Effect 4 client ships with Drizzle 1.0, which is a release candidate, so these versions are pinned exactly. A plain bun workspace is enough for now.

The console, CLI and public API should expose the same resource model. The API is declared once with Effect HttpApi; the server, the typed client in `packages/sdk` and the OpenAPI document are all derived from that declaration. Better Auth is mounted as a plain request handler alongside it. Platform identities and mailbox credentials are separate security domains. Better Auth manages platform users and organizations, not IMAP or SMTP authentication.

The CLI is TypeScript so it shares the generated SDK with the console instead of maintaining a second API client; `bun build --compile` produces standalone binaries for distribution. Better Auth uses its Drizzle adapter against the same PostgreSQL schema.

Drizzle owns the PostgreSQL schema and migrations ([architecture](architecture.md#instance-data)).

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

Prefer mature parsers and protocol libraries where they meet Haku's needs. Implement the Haku-specific session and mailbox behavior around them. The supported extensions and interoperability requirements will be written in one protocol document ([roadmap](roadmap.md#project-and-tooling)).

## Storage

**Storage is durable. Compute is temporary.**

Every instance owns an independent mail database and a scoped message namespace. The platform registry knows where that data lives; the mail engine does not need to know which provider hosts it.

| Data | Self-hosted | Managed |
| --- | --- | --- |
| Organizations, instances, routing, provisioning | PostgreSQL | PostgreSQL |
| Mail accounts, mailbox state, message metadata | SQLite per instance | Cloudflare D1 or Turso |
| Raw messages and attachments | Local filesystem or S3-compatible storage | Cloudflare R2 |
| Change history | Instance database | Instance database |
| Shared scheduling and notification references | PostgreSQL | PostgreSQL |

### Metadata

Use a common SQLite-compatible mail schema and shared migrations. Keep storage operations behind a small interface based on domain operations and atomic writes. Avoid building a general-purpose database framework.

The storage layer is provider-agnostic: Cloudflare D1 and Turso are both supported managed targets behind the same interface, and neither is preferred. Each adapter still needs validation ([roadmap](roadmap.md#haku-cloud)). Local SQLite should not depend on any managed provider. Do not mount writable SQLite databases across networked hosts or treat object storage as a writable SQLite filesystem.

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

Cloudflare is the preferred execution provider for Haku Cloud, not a requirement for self-hosting. The metadata database stays provider-agnostic. How Compute and Worker run on Workers is still open ([roadmap](roadmap.md#haku-cloud)). A native Compute or Worker deployment remains a fallback.

Scale-to-zero refers to the absence of dedicated idle instance compute. Shared ingress, coordination and storage may still consume resources and incur costs.

### Outbound delivery

Use a delivery adapter so the mail engine is independent of the final SMTP transport. The final SMTP connection is made by a relay pool ([ADR 0005](adr/0005-relay-pool-with-sending-controls.md)); the sending controls Worker applies are in the [architecture](architecture.md#outbound-mail).

## Security and operations

| Concern | Direction / candidate |
| --- | --- |
| Mail credentials | Argon2id password hashing; scoped application credentials |
| Transport security | TLS; automated certificate lifecycle, ACME where appropriate |
| Internal service access | Authenticated requests and least privilege |
| Instance isolation | Independent databases, authorized object namespaces |
| Secrets | Deployment secret store; no credentials in repository |
| Observability | OpenTelemetry, structured tracing, Prometheus-compatible metrics where useful |
| Backups | Consistent instance snapshots, message manifests and restore tests |
| CI | GitHub Actions; Cargo and bun checks |
| Packaging | OCI images, multi-stage builds |
| Dependency maintenance | Dependabot or Renovate |

What logs may contain is set by the [coding standards](../CODING_STANDARDS.md#secrets-and-mail-content-never-reach-logs). Operational access to customer data should be restricted and audited. Independent databases do not by themselves guarantee zero-access privacy.

## Development workflow

- Cargo workspace for Rust services and libraries; bun workspace for TypeScript applications.
- Docker Compose for local integration environments.
- GitHub Actions for CI. What it checks is in [CONTRIBUTING.md](../CONTRIBUTING.md#checks); how code is written and tested is in [CODING_STANDARDS.md](../CODING_STANDARDS.md).
- Integration tests cover real SMTP, IMAP and JMAP client interoperability, concurrent mailbox writes, instance isolation, retry behavior and restore workflows.

## What we are not building

No custom actor system, dedicated containers for each instance, mandatory Kubernetes, custom database replication, storage microservice or general-purpose event platform. These are non-goals for the initial architecture, not permanent restrictions.

---

**haku.** · Open source. Isolated by design. On demand.
