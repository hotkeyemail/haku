# haku. / stack

**The technology behind email infrastructure, without the infrastructure.**

---

## Purpose

This document is the register of the technologies Haku uses, how settled each choice is, and the constraints on it. It answers one question: may I use this, and can it change? How the system is shaped is in the [architecture](architecture.md), and open decisions are [issues](https://github.com/hotkeyemail/haku/issues).

- **Decided** means recorded in an ADR, and changed only by a new ADR.
- **Direction** means an established preference that has not needed an ADR.
- **Candidate** means a suggested implementation, reviewed before adoption for maintenance, license, protocol coverage and target compatibility.

Once a workspace exists, its manifest is the source of truth for versions. This register keeps only what a manifest cannot say: the status, the reason and the constraints.

## At a glance

| Layer | Technology | Status |
| --- | --- | --- |
| Mail engine | Rust, with a portable core | Decided ([ADR 0004](adr/0004-portable-mail-engine-core.md)) |
| Control plane | TypeScript with Effect | Decided ([ADR 0001](adr/0001-effect-for-the-control-plane.md)) |
| Management API | Effect HttpApi | Decided ([ADR 0001](adr/0001-effect-for-the-control-plane.md)) |
| Console | React, TanStack Start | Candidate |
| Platform authentication | Better Auth | Direction |
| Platform registry and job queue | PostgreSQL | Decided ([ADR 0009](adr/0009-postgresql-job-queue-with-instance-outbox.md)) |
| Instance databases | SQLite; Cloudflare D1 and Turso as equal managed backends | Decided ([ADR 0002](adr/0002-provider-agnostic-instance-metadata.md)), managed backends not yet validated |
| Message storage | Filesystem or S3-compatible storage | Direction |
| Managed message storage | Cloudflare R2 | Direction |
| Managed execution | Cloudflare Workers | Candidate |
| Native execution | Tokio, containers | Direction |
| Self-hosting | Docker Compose | Direction |
| Outbound delivery | Authenticated external SMTP first and opt-in direct-to-MX relay for self-hosted Haku; managed relay pool with sending controls for Haku Cloud | Decided ([ADR 0005](adr/0005-relay-pool-with-sending-controls.md), [ADR 0013](adr/0013-external-smtp-and-opt-in-direct-relay.md)) |
| License | AGPL-3.0-only; Apache-2.0 for `packages/sdk` | Decided ([ADR 0003](adr/0003-agpl-with-apache-sdk.md)) |

## Control plane

| Concern | Technology | Status |
| --- | --- | --- |
| Effects, errors and validation | Effect 4, including Effect Schema | Decided |
| Management API | Effect HttpApi (`effect/http-api`) | Decided |
| UI | React | Candidate |
| Routing and application framework | TanStack Start | Candidate |
| Server state | TanStack Query | Candidate |
| UI primitives | Base UI | Candidate |
| Styling | Tailwind CSS | Candidate |
| Authentication | Better Auth, mounted as a plain request handler, with its Drizzle adapter | Direction |
| Database access | Drizzle ORM's Effect client: schema and migrations in Drizzle, queries through `@effect/sql-pg` | Direction |
| CLI | Effect CLI (`effect/cli`) on `packages/sdk`, compiled with `bun build --compile` | Candidate |
| Package management | bun workspaces | Direction |
| Formatting | oxfmt | Direction |
| Linting | oxlint with type-aware rules, and `@effect/tsgo` | Direction |

Constraints:

- The control plane pins Effect, its PostgreSQL adapter and the matching Drizzle ORM and Drizzle Kit releases exactly while their integration matures.
- Zod is never imported by Haku code ([ADR 0001](adr/0001-effect-for-the-control-plane.md)).
- The CLI is TypeScript so it shares the generated SDK with the console instead of keeping a second API client.
- A plain bun workspace is enough; no build orchestrator.

## Mail engine

| Concern | Technology | Status |
| --- | --- | --- |
| Toolchain | Rust, pinned in `rust-toolchain.toml` | Decided |
| Dependency checks | `cargo-deny`, pinned in the [Rust workflow](../.github/workflows/rust.yml) | Direction |
| IMAP | `imap-types` and `imap-codec`, with Haku's own session; `imap-next` is not needed | Direction |
| SMTP protocol | Haku's own copy of `smtp-proto` 0.2.5, keeping its notices | Direction |
| JMAP | Built in this repository | Direction |
| MIME parsing | `mail-parser` | Direction |
| Mail composition | `mail-builder`, once Haku composes messages | Candidate |
| Unicode normalization | `unicode-normalization` | Direction; NFC for JMAP header text |
| SPF, DKIM, DMARC, ARC and iprev | `mail-auth` (`aws-lc-rs`, `arc`) in `crates/auth`, paired directly with `aws-lc-rs` for RSA key generation and RFC 5280 SPKI export and `rustls-pki-types` for PEM/DER decoding | Direction ([native DKIM trial](https://github.com/hotkeyemail/haku/issues/64#issuecomment-7542463803)) |
| Unix signals | rustix for Edge to raise SIGHUP in its own process | Direction |
| Native async runtime | Tokio | Direction |
| Native HTTP services | Axum | Direction |
| HTTP client | reqwest for Edge's calls to Compute, or a target-specific fetch adapter | Direction |
| TLS | rustls with the aws-lc-rs provider, for Compute’s PostgreSQL connection and, through tokio-rustls, Edge’s protocol services | Direction |
| Test certificates | rcgen 0.13, in tests only; 0.14 would add a second `base64` | Direction |
| Serialization | serde and JSON for the internal Compute API | Direction |
| Credential cache fingerprints | HMAC-SHA-256 from RustCrypto in Compute | Direction |
| Errors | thiserror in libraries, anyhow in services | Direction |
| Logging and tracing | tracing, tracing-subscriber (`json` and `env-filter`) | Direction |
| Databases | sqlx for PostgreSQL and bundled SQLite | Direction |
| Relay DNS resolution | `hickory-resolver` for MX and address lookups with TTL-respecting caching | Direction |
| Outbound SMTP | `mail-send` for native SMTP commands, replies, TLS and authentication, shared by Worker's external SMTP adapter and the opt-in Haku relay with Haku's own streaming DATA writer | Direction ([scripted trial](https://github.com/hotkeyemail/haku/issues/60#issuecomment-7526058718)) |
| Cloudflare execution | workers-rs | Candidate |

The protocol choices come from the [library research](research/mail-protocol-libraries.md) and the [JMAP research](research/jmap.md).

Constraints:

- The IMAP libraries are pinned exactly, because their behavior is Haku's protocol behavior, and they stay behind Haku's own interfaces.
- `crates/core` and `crates/protocol` take no dependency on Tokio, native networking, TLS or database drivers, and CI builds them for `wasm32-unknown-unknown` ([ADR 0004](adr/0004-portable-mail-engine-core.md)). WebAssembly support is checked by compiling only, not yet by running.
- Every dependency has a license compatible with AGPL-3.0 ([ADR 0003](adr/0003-agpl-with-apache-sdk.md)).
- Haku uses mature parsers and protocol libraries where they meet its needs, and writes the session and mailbox behavior around them.
- Keep `mail-send` inside the shared native SMTP implementation. Haku controls the DATA terminator so Worker can record a possible handoff before the SMTP server can accept the Message. [Delivery adapters](architecture.md#delivery-adapters)
- Native DKIM signing on Compute uses `mail-auth` with `default-features = false, features = ["aws-lc-rs", "arc"]`, `aws-lc-rs` for RSA key generation and RFC 5280 SPKI export for DNS `p=`, and `rustls-pki-types` for PEM/DER decoding. Keep `mail-auth`'s `generate` and `rust-crypto` features disabled on native Compute so `rsa 0.9` stays out of the dependency tree. [Native DKIM trial](https://github.com/hotkeyemail/haku/issues/64#issuecomment-7542463803) · [RUSTSEC-2023-0071](https://rustsec.org/advisories/RUSTSEC-2023-0071)

## Operations

| Concern | Technology | Status |
| --- | --- | --- |
| Mail credentials | Argon2id password hashing | Direction |
| Transport security | TLS, with certificate files the Administrator provides | Direction |
| Secrets | The deployment's secret store; none in the repository | Direction |
| Observability | OpenTelemetry, structured logs, Prometheus-compatible metrics where useful | Candidate |
| Backups | Consistent instance snapshots and message manifests | Candidate |
| Packaging | OCI images, multi-stage builds | Candidate |
| CI | GitHub Actions ([checks](../CONTRIBUTING.md#checks)) | Direction |
| JMAP conformance | `jmapio/jmap-test-suite`, pinned in [`jmap-test-suite.sh`](../deploy/docker/jmap-test-suite.sh) (unlicensed, not vendored) | Direction |
| Local integration | Docker Compose | Direction |
| Dependency updates | Dependabot or Renovate | Candidate |

---

**haku.** · Open source. Isolated by design. On demand.
