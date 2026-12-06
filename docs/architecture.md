# haku. / architecture

**How email moves through Haku, without losing any of it.**

---

## Purpose

This document records how Haku is shaped and how its services behave and work together, as designed now. It holds what stays true whichever library implements it. Terms are defined in the [glossary](../GLOSSARY.md), the product concept in the [README](../README.md), technology choices in the [stack](stack.md), the reasoning behind hard-to-reverse decisions in the [ADRs](adr/), and milestones and open decisions in the [roadmap](roadmap.md).

## Principles

- **Storage is durable, execution is temporary.** No instance has compute of its own while idle; shared Edge, coordination and storage stay up.
- **Isolate data by instance, share execution.** Every instance has its own database and message storage, and the services serve all of them.
- **One mail engine for every deployment.** Self-hosted Haku and Haku Cloud run the same code, and provider-specific code stays at the boundaries.
- **Standard protocols and mature primitives**, and no new service without a clear need.

## Services

| Service | Does | Runs as | Instance databases | Message objects |
| --- | --- | --- | --- | --- |
| Edge | Protocol connections, TLS, routing, IMAP IDLE and JMAP push | Persistent native process | No access | No direct access |
| Compute | Authentication, mailbox operations, ingestion and state changes | Native, or on demand | The only service that opens them | Reads and writes |
| Worker | Delivery, retries, maintenance | Native, or event driven | Through Compute | Reads directly |

Job handlers and retry rules live in `crates/jobs`; `infra/worker` only takes jobs from the queue and runs them ([ADR 0006](adr/0006-separate-worker-without-instance-database-access.md)).

## Code layout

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

`apps` holds the control plane's applications and `packages` its shared libraries. `infra` holds the three services, and `crates` the mail engine they are built from, not more services. `crates/core` and `crates/protocol` do no I/O, so they run natively and on WebAssembly ([ADR 0004](adr/0004-portable-mail-engine-core.md)). `deploy` holds deployment targets.

## Communication between services

- Edge and Worker call Compute over internal HTTP with typed request and response contracts. Raw message data is streamed, not wrapped in JSON.
- The contract is defined once, as Rust types in `crates/contract`. The control plane will call it through a TypeScript client generated from an OpenAPI document derived from them ([roadmap](roadmap.md#product)).
- The control plane changes instance data, such as creating a mail account, through the same internal Compute API.
- Each calling service authenticates with its own secret, sent over TLS whenever the call leaves a private network. Compute limits each caller to the operations it needs: the control-plane secret grants mail account creation, and Edge's secret grants recipient checks and message delivery.
- The instance is resolved from trusted routing and identity context. For mail account creation, Compute looks up the address's canonical domain in the registry's `domain_routes` view. The control-plane credential grants access to the mail account creation operation.
- Mail account creation hashes the initial password with Argon2id and a fresh random salt. Retrying creation for the same address preserves the existing credential.

## Control plane

The console, CLI and public API expose the same resource model. The API is declared once, and the server, the typed client in `packages/sdk` and the OpenAPI document are all derived from that declaration. The CLI shares that client with the console.

Platform sign-in and mail account credentials are separate security domains: platform authentication manages users and organizations, never IMAP, SMTP or JMAP sign-in. The PostgreSQL schema and migrations, including the job queue, are owned by the control plane's Drizzle schema; Rust services only query it. The [seed command](../apps/api/README.md) registers an instance and its domain before calling Compute to create the mail account.

## Domains

Every domain admitted to mail routing has one row in the registry's `domains` table. It references its owning instance, and the routing view projects that relationship.

A domain is verified by at most one instance across the whole platform. Verification is proven through DNS, and when another instance proves ownership of an already verified domain, the domain moves to that instance and the previous one loses it.

## Routing

Edge keeps a local cache of which domains and addresses belong to which instance, so it keeps accepting mail and IMAP logins during a short PostgreSQL outage. Committed domain changes and Compute mail account creation or removal notify the registry. Compute advances its routing revision, and each Edge observes the update through an authenticated long poll and sends itself `SIGHUP`. Edge makes its cached answers stale on receipt and checks the next lookup with Compute. Entries also expire after one minute. While PostgreSQL is unreachable, Edge uses expired entries for up to one hour and then answers with temporary errors.

Every instance in a deployment uses shared hostnames for MX, IMAP, SMTP and JMAP, with one certificate set. Edge loads the certificate chain and key files named by `HAKU_TLS_CERTIFICATE` and `HAKU_TLS_KEY`, refuses to start without a matching pair, and reads them again every minute. Changed files are used for new handshakes, while connections already in TLS keep theirs; files that fail to load are logged and the loaded pair stays in use. SMTP and IMAP offer `STARTTLS` and discard plaintext pipelined after it. IMAP also serves implicit TLS on `HAKU_EDGE_IMAP_TLS_BIND`; plaintext IMAP advertises `LOGINDISABLED` and requires TLS for authentication. Custom hostnames for each domain and built-in ACME are on the [roadmap](roadmap.md#mail-access).

## Inbound mail

- Edge rejects unknown recipients and never relays mail for outsiders. For each `RCPT TO`, Edge asks Compute, which resolves the domain in `domain_routes` and looks the mail account up in that instance's database: an unrouted domain gets `550 5.7.1`, an unknown mail account `550 5.1.1`, and a failed check a temporary `451`.
- Edge rejects messages over 25 MB by default, at `MAIL FROM` when `SIZE` declares more and while the data arrives otherwise. The limit is configurable for each deployment with `HAKU_MAX_MESSAGE_SIZE`, which Edge and Compute both read, and must be checked against managed platform limits.
- Edge streams the message data to Compute as it arrives, with the recipients in a header. A message that grows over the limit or loses its connection aborts the upload, so Compute stores nothing of it.
- Edge replies `250 OK` only after Compute has durably stored the message object and its metadata. Otherwise it replies with a temporary `4xx` so the sender retries. Edge keeps no spool ([ADR 0007](adr/0007-accept-mail-only-after-durable-storage.md)).
- Command lines must end in CRLF; a bare LF gets `500`, which closes one SMTP smuggling path. The data ends only at `CRLF.CRLF`, and dot transparency applies to every line including the first, so `.` alone is an empty message. Haku keeps its own copy of `smtp-proto` with this fix ([stack](stack.md#mail-engine)).
- Compute prepends Edge's `Received` trace header (RFC 5321 section 4.4) and an `Authentication-Results` header (RFC 8601) before storing the message, preserving any earlier trace headers in order below them.
- Compute records SPF, DKIM, DMARC, ARC verification and reverse IP verification (`iprev`). Its DNS resolver shares a bounded cache across messages and respects DNS TTLs. Lookups have a two-second timeout and Compute bounds all authentication checks for a message to five seconds.
- Before adding its own `Authentication-Results` header, Compute removes every incoming `Authentication-Results` header whose **authserv-id** matches the receiving host name Edge sends with the message, so a sender cannot pass off a result as Haku's (RFC 8601 section 5). Headers with any other **authserv-id** are kept.
- If storing succeeds for only some recipients, Edge replies `4xx`. On the retry, Compute recognises recipients that already have the message and does not deliver a second copy. It matches on the recipient and the message's **Delivery Fingerprint**, a SHA-256 hash that skips the `Received`, `Return-Path` and `Authentication-Results` fields, within 5 days of the earlier copy, the longest senders keep retrying (RFC 5321 section 4.5.4.1).

## Storage

| Data | Self-hosted | Haku Cloud |
| --- | --- | --- |
| Organizations, instances, routing, job queue and notifications | PostgreSQL | PostgreSQL |
| Mail accounts, mailboxes, message metadata and change history | SQLite, one database per instance | Cloudflare D1 or Turso, one database per instance |
| Raw messages and attachments | Filesystem or S3-compatible storage | Cloudflare R2 |

The platform registry knows where each instance's data lives; the mail engine does not need to know which provider hosts it.

- Every instance database uses the same SQLite-compatible schema and migrations. Storage operations sit behind a small interface of domain operations and atomic writes, limited to what every backend supports ([ADR 0002](adr/0002-provider-agnostic-instance-metadata.md)).
- A writable SQLite database is never mounted across networked hosts, and object storage is never used as a SQLite filesystem.
- Raw RFC 5322 messages are stored apart from their metadata, behind one object interface for the filesystem and S3-compatible storage. On the filesystem a message object lives at `messages/<instance>/<SHA-256 of its bytes>` under Compute's data directory, and is flushed with its directory entry before its metadata is committed.
- Instance-specific keys organize message storage, but isolation is enforced by authorization and scoped access, not by naming.

## Instance data

- Mail metadata follows the JMAP model: a message has a stable ID, belongs to a thread and can be in several mailboxes, with IMAP UIDs kept for each ([ADR 0010](adr/0010-jmap-shaped-mail-data-model.md)).
- Files uploaded through JMAP go into the instance's message storage and expire after 24 hours if nothing refers to them. Worker removes them.
- Recipients of one message in the same instance share one stored message object, never shared across instances. An object is deleted, by Worker, only when no mail account refers to it.
- Each mail account has one change counter and a change log, written in the same atomic batch as every change, with a guard that fails the batch if the counter moved. JMAP state strings, IMAP modification sequences, IDLE and push all derive from it ([ADR 0011](adr/0011-one-change-counter-per-mail-account.md)).
- Writes are ordered by the instance database alone, through atomic conditional writes with retries on conflict ([ADR 0008](adr/0008-instance-database-is-the-serialization-point.md)). Delivery reads the mail account's change counter, the INBOX's next UID and the thread, then writes one batch whose first statements advance the counter and the next UID only if both still hold the values read. If either moved, the batch is rolled back and the delivery rereads and retries. Concurrent-delivery tests cover this on SQLite.
- A message is placed in a thread when it is stored. It joins the thread of the earliest message of the same mail account that shares one of its Message-IDs (its own, `In-Reply-To` or `References`) and has the same base subject: the subject without leading `Re:`, `Fwd:` or `Fw:`, with whitespace collapsed and case ignored. Otherwise it starts a thread whose ID is its own message ID. Threads are never merged.
- A new mail account gets an INBOX. Each mailbox has a UID validity, set when it is created, and the next UID to assign.
- Migrations are plain SQL in `crates/storage`. Compute applies them the first time it touches an out-of-date instance, so they must be safe to run concurrently. Local SQLite reserves its write lock before reading the schema version and commits the schema changes with the new version.

## Protocols

- SMTP and ESMTP for inbound and outbound transport, and authenticated submission for mail clients.
- JMAP and IMAP, with IDLE, for mailbox access and synchronization. Both are served by Edge from the first release.
- MIME and RFC 5322 for messages.
- SPF, DKIM, DMARC, ARC and iprev for mail authentication.

## JMAP access

Edge passes each HTTP JMAP request whole to Compute, which authenticates it and executes it. Edge terminates HTTPS using its shared certificate set. JMAP parsing lives in the portable `crates/protocol`.

- Clients sign in with HTTP Basic, using the same mail account credentials as IMAP and SMTP. Other sign-in methods are on the [roadmap](roadmap.md#mail-access). Edge passes the client's `Authorization` value to Compute in its own header, and Compute checks it against the mail account in the instance its address routes to; every call reads only that mail account, and any other `accountId` gets `accountNotFound`. Compute caches successful Argon2id verifications using a bounded cache of process-keyed fingerprints. Every request reads the current mail account and password hash, so account removal and password changes invalidate the cached result. An address without a mail account still takes as long to refuse as a wrong password.
- Clients discover the server through `/.well-known/jmap` on the deployment's shared hostname, which serves the session itself rather than redirecting. Edge listens on `HAKU_EDGE_JMAP_BIND` and names `HAKU_EDGE_JMAP_ORIGIN` as the origin of the session's URLs. The session advertises only the Core and Mail capabilities.
- Every JMAP response allows any origin, without credentials, and API requests must be `application/json` ([ADR 0012](adr/0012-jmap-cors-allows-any-origin.md)).
- Compute enforces the session's advertised `maxConcurrentRequests` and `maxConcurrentUpload` limits per mail account, rejecting excess API requests and uploads with HTTP `429` and an RFC 8620 `urn:ietf:params:jmap:error:limit` problem response.
- Mailbox supports `/get`, `/changes`, `/query`, `/queryChanges` and `/set`. Email supports `/get`, `/changes`, `/query`, `/queryChanges`, `/set` (for `keywords`, `mailboxIds` and `destroy`) and `/import`. Thread supports `/get` and `/changes`, as defined in RFC 8621 section 3. Clients can discover threads with `Email/query` using `collapseThreads` and read their IDs with `Email/get`.
- Email and Thread `/get` accept omitted IDs up to the advertised `maxObjectsInGet` limit. `Email/get` projects RFC 8621 `header:` properties. `Email/query` can match message text, addresses, bodies, headers, and message or thread keywords. Query changes use the persisted change log. Mailbox tree queries, collapsed-thread queries and thread-wide keyword filters report that changes cannot be calculated.
- Every state string, for every data type and query, is the mail account's change counter. `/changes` pages cut only between counter values, so each `newState` is a state the client could have been handed. The change log records whether an entry created an object, updated it, changed only its counts or destroyed it, so `Mailbox/changes` returns `updatedProperties` when a delivery or keyword toggle changed only counts.
- A message's blob ID is its message object key; a body part's is that key, `_` and the part number. Blob uploads (`POST` to the session's `uploadUrl`) write to the instance's message storage and record the upload in the instance database with a 24-hour expiry. A download checks that the mail account has a message or an unexpired upload in that object.
- Edge relays authenticated JMAP EventSource connections from Compute. Compute uses the same PostgreSQL hints as IMAP IDLE and reads the persisted change history to generate `StateChange` events and resume from `Last-Event-ID`. Push subscriptions, where the server calls a URL the client registered, are not supported until sending ships ([roadmap](roadmap.md#milestone-2-sending)), so until then Haku does not fully comply with RFC 8621, and this is documented.

## IMAP access

- IMAP `SEARCH` uses SQL for metadata and header filters. JMAP `Email/query` uses SQL for metadata-only filters and scans message objects for text and other content filters. Indexed full-text body search is on the [roadmap](roadmap.md#mail-access).
- Edge advertises IMAP4rev1 with IDLE and MOVE (RFC 6851).
- Change numbers (modification sequences) come from the mail account's change counter, so `CONDSTORE` can be added without a schema change.
- Edge shares failed sign-in limits across IMAP and JMAP. The in-memory limits allow up to 20 attempts per peer address and five per canonical mail account address in a one-minute window. Successful checks and temporary Compute failures release their reservations. If a reverse proxy terminates HTTPS, Edge uses the proxy peer address and still applies the per-mail-account limit.
- Edge checks IMAP credentials through Compute, which names the instance from the registry's route for the address's domain. Edge keeps that mail account for the connection and names it in every later Compute call, so the instance never comes from the client.
- A selected mailbox is served from a snapshot of its UIDs, sizes, receipt times and stored IMAP `ENVELOPE` and `BODYSTRUCTURE`. Delivery, IMAP append and JMAP import compute this metadata once; older messages fall back to reading and parsing their message object. Message content is read from Compute one message at a time, and its sections are written as literals borrowed from that one copy, so a `FETCH` holds at most one message, up to `HAKU_MAX_MESSAGE_SIZE`, per connection. A 10 MiB message fetched as `BODY[]`, `BODY[TEXT]` and `BODY[HEADER]` at once allocates fewer than 256 octets of its own ([memory test](../crates/protocol/src/imap/tests.rs)).

## IMAP IDLE

After storing a message or mailbox change, Compute publishes an instance hint through PostgreSQL `NOTIFY`. Edge watches the selected mailbox through a Compute request scoped to the authenticated mail account. Compute checks the persisted change history before waiting and reads a fresh mailbox snapshot when a hint arrives or after 15 seconds. Edge compares the snapshot with the selected mailbox and sends untagged `EXPUNGE`, `FETCH` (`FLAGS`), and `EXISTS` updates. `NOOP` refreshes the selected mailbox immediately.

## Background work

The PostgreSQL queue is the source of truth for jobs, self-hosted and managed ([ADR 0009](adr/0009-postgresql-job-queue-with-instance-outbox.md)).

1. Compute flags the instance in PostgreSQL. The flag carries a version number, so clearing it cannot erase a newer one.
2. Compute makes the change and records the needed work in the instance's outbox, in one atomic write.
3. The outbox record is copied to the queue until that succeeds, and the flag is cleared.
4. On-demand Worker is woken by a call after queuing. A scheduled check covers anything missed and opens only flagged instances.

A leftover flag is harmless. Operations that create jobs fail while PostgreSQL is down.

Jobs hold references only, never message contents. A job is claimed for a limited time and becomes available again if its owner dies. Handlers must be safe to repeat where possible, job formats stay backward compatible, and concurrency is limited for each instance.

## Outbound mail

Worker owns the delivery queue, retries and sending controls. It sends through a delivery adapter, so the mail engine does not depend on the final SMTP transport, and hands the final SMTP connection to a relay pool on hosts that allow outbound port 25 and reverse DNS ([ADR 0005](adr/0005-relay-pool-with-sending-controls.md)). In Haku Cloud, Worker applies these controls before mail reaches the relay:

- **IP pools:** probation for new instances, with low daily limits on separate IPs; standard after a clean sending history; dedicated IPs as a paid tier.
- **Verified domains only:** an instance sends only from domains it has verified, with DKIM signing required.
- **Rate limits** for each instance and each mail account.
- **Reputation tracking** for each instance: bounces, feedback loops, Google Postmaster Tools and Microsoft SNDS.
- **Automatic pause** of outbound mail when bounce or complaint rates cross a threshold. Receiving, IMAP and JMAP keep working.
- **Suppression lists** for each instance, and outbound spam scoring before relay.

Instance owners see their sending status, rates and any pause reason in the console, and are notified by email and an API event when they approach a threshold or are paused. Self-hosted installs run the same controls with a single pool on the operator's own IPs, with the thresholds off by default.

## Deployments

### Self-hosted Haku

Docker Compose is the default. Edge, Compute and Worker each build their own binary and image and run as separate containers, which Compose packages into one installable unit. CI publishes Edge and Compute images to GitHub Container Registry for [self-hosted Compose deployments](../deploy/docker/README.md#prebuilt-edge-and-compute). PostgreSQL holds the platform registry. On a single host, Compute holds the volume with instance databases and message objects, and Worker only reads message objects. The control plane's applications run alongside them.

```text
Mail clients → Edge → Compute → SQLite + filesystem
                      Worker ↗ (mail data through Compute)
Console / API → PostgreSQL (registry and coordination)
```

A deployment across several hosts uses a remote database backend or explicit storage placement; a shared network mount is not a substitute for safe SQLite replication. `deploy/` also ships an AWS target, so self-hosters are not tied to one provider. Haku Cloud does not use it.

### Haku Cloud

The same services and mail engine, with provider-backed storage and on-demand execution. Cloudflare is the execution provider for Haku Cloud and never a requirement for self-hosting, and the instance databases stay provider-agnostic. A native Compute or Worker deployment remains a fallback. How Compute and Worker run on Workers is still open ([roadmap](roadmap.md#haku-cloud)).

```text
Mail clients → Persistent Edge → Compute (Workers) → D1 or Turso + R2
                         Worker (Workers) ↗ (mail data through Compute)
Console / API → PostgreSQL (registry and coordination)
```

Scale-to-zero means no instance has dedicated compute while idle. Shared Edge, coordination and storage still use resources and cost money.

## Operational access

Access to customer data by operators is restricted and audited. Separate instance databases do not by themselves guarantee that nobody can read mail. What logs may contain is set by the [coding standards](../CODING_STANDARDS.md#secrets-and-mail-content-never-reach-logs).

## Non-goals

No custom actor system, dedicated containers for each instance, mandatory Kubernetes, custom database replication, storage microservice, gRPC, service mesh, dedicated event broker or general-purpose event platform. Each is a non-goal until a measured need says otherwise.

---

**haku.** · Open source. Isolated by design. On demand.
