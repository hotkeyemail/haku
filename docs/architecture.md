# haku. / architecture

**How email moves through Haku, without losing any of it.**

---

## Purpose

This document records how Haku is shaped and how its services behave and work together, as designed now. It holds what stays true whichever library implements it. Terms are defined in the [glossary](../GLOSSARY.md), the product concept in the [README](../README.md), technology choices in the [stack](stack.md), the reasoning behind hard-to-reverse decisions in the [ADRs](adr/), and milestones and open decisions in the [issue tracker](https://github.com/hotkeyemail/haku/milestones).

## Principles

- **Storage is durable, execution is temporary.** No instance has compute of its own while idle; shared Edge, coordination and storage stay up.
- **Isolate data by instance, share execution.** Every instance has its own database and message storage, and the services serve all of them.
- **Hexagonal architecture.** Self-hosted Haku and Haku Cloud share one mail engine. The engine defines the interfaces it needs. Storage, delivery, networking and runtime adapters implement those interfaces, and deployment configuration selects the adapters.
- **Deep modules.** Keep interfaces small and put the behavior, invariants and error handling behind them. Test through those same interfaces. A module or adapter can run in an existing process. Give it a separate deployment when operations require independent isolation, scaling or network placement.
- **Standard protocols and mature primitives**, and no new service without a clear need.

## Services

| Service | Does | Runs as | Instance databases | Message objects |
| --- | --- | --- | --- | --- |
| Edge | Protocol connections, TLS, routing, IMAP IDLE and JMAP push | Persistent native process | No access | No direct access |
| Compute | Authentication, mailbox operations, ingestion and state changes | Native, or on demand | The only service that opens them | Reads and writes |
| Worker | Delivery, retries, maintenance | Native, or event driven | Through Compute | Reads directly |
| Relay *(opt-in)* | Direct-to-MX SMTP handoff on hosts with outbound port 25 and reverse DNS | Persistent native process | No access | No direct access *(streamed by Worker)* |

Job handlers and retry rules live in `crates/jobs`; `infra/worker` only takes jobs from the queue and runs them ([ADR 0006](adr/0006-separate-worker-without-instance-database-access.md)). Self-hosted installs send through authenticated external SMTP by default and can enable `infra/relay` for direct-to-MX delivery ([ADR 0013](adr/0013-external-smtp-and-opt-in-direct-relay.md)).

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
│   ├── worker/         # Background work and delivery
│   └── relay/          # Opt-in direct-to-MX SMTP relay
├── crates/
│   ├── core/           # Domain model and mail engine
│   ├── protocol/       # Email protocol implementations
│   ├── storage/        # Persistence and provider adapters
│   ├── delivery/       # Outbound delivery mechanisms
│   ├── jobs/           # Job handlers and retry rules
│   ├── contract/       # Internal Compute API types
│   ├── auth/           # SPF, DKIM and DMARC checks; DKIM keys, sealing, DNS verification and signing
│   ├── smtp-proto/     # Shared SMTP protocol support
│   └── telemetry/      # Logging and redaction
├── deploy/
│   ├── docker/         # Docker Compose, the default self-hosted setup
│   ├── cloudflare/     # Cloudflare target, used by Haku Cloud
│   └── aws/            # AWS target for self-hosters
├── Cargo.toml          # Cargo workspace
├── package.json        # bun workspaces
└── compose.yaml
```

`apps` holds the control plane's applications and `packages` its shared libraries. `infra` holds the core services (`edge`, `compute`, `worker`) and the opt-in `relay` service, and `crates` holds the mail engine they are built from, not more services. `crates/core` and `crates/protocol` do no I/O, so they run natively and on WebAssembly ([ADR 0004](adr/0004-portable-mail-engine-core.md)). `deploy` holds deployment targets.

## Communication between services

- Edge and Worker call Compute over internal HTTP with typed request and response contracts. Raw message data is streamed, not wrapped in JSON.
- The contract is defined once, as Rust types in `crates/contract`. The control plane will call it through a TypeScript client generated from an OpenAPI document derived from them ([#131](https://github.com/hotkeyemail/haku/issues/131)).
- The control plane changes instance data, such as creating a mail account, through the same internal Compute API.
- Each calling service authenticates with its own secret, sent over TLS whenever the call leaves a private network. Compute limits each caller to the operations it needs: the control-plane secret grants mail account creation, DKIM selector management and Test Send preparation; Edge's secret grants recipient checks, inbound delivery, IMAP/JMAP access and authenticated SMTP submission; and Worker's secret grants Test Send Message Object release, Mail Account submission status updates and local failure-notice delivery. Worker authenticates to the opt-in Haku relay (`POST` delivery and `GET /status`) with a separate Worker-to-relay credential, sent over TLS whenever calls leave a private network.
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

Every instance in a deployment uses shared hostnames for MX, IMAP, SMTP and JMAP, with one certificate set. Edge loads the certificate chain and key files named by `HAKU_TLS_CERTIFICATE` and `HAKU_TLS_KEY`, refuses to start without a matching pair, and reads them again every minute. Changed files are used for new handshakes, while connections already in TLS keep theirs; files that fail to load are logged and the loaded pair stays in use. Inbound SMTP and IMAP offer `STARTTLS` and discard plaintext pipelined after it. Edge also serves authenticated SMTP submission over implicit TLS (port `465`) and required `STARTTLS` (port `587`), requiring TLS before authentication. IMAP also serves implicit TLS on `HAKU_EDGE_IMAP_TLS_BIND`; plaintext IMAP advertises `LOGINDISABLED` and requires TLS for authentication. Custom hostnames for each domain and built-in ACME are deferred ([#119](https://github.com/hotkeyemail/haku/issues/119)).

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
- Recipients of one message in the same instance share one stored message object. Message Objects stay within their Instance. An object is eligible for deletion when no mail account refers to it. With sending, it must also have no references from pending delivery work.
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

- Clients sign in with HTTP Basic, using the same mail account credentials as IMAP and SMTP. Other sign-in methods are deferred ([#120](https://github.com/hotkeyemail/haku/issues/120)). Edge passes the client's `Authorization` value to Compute in its own header, and Compute checks it against the mail account in the instance its address routes to; every call reads only that mail account, and any other `accountId` gets `accountNotFound`. Compute caches successful Argon2id verifications using a bounded cache of process-keyed fingerprints. Every request reads the current mail account and password hash, so account removal and password changes invalidate the cached result. An address without a mail account still takes as long to refuse as a wrong password.
- Clients discover the server through `/.well-known/jmap` on the deployment's shared hostname, which serves the session itself rather than redirecting. Edge listens on `HAKU_EDGE_JMAP_BIND` and names `HAKU_EDGE_JMAP_ORIGIN` as the origin of the session's URLs. The session advertises the Core, Mail and Submission (`urn:ietf:params:jmap:submission`, with `maxDelayedSend: 0`) capabilities.
- Every JMAP response allows any origin, without credentials, and API requests must be `application/json` ([ADR 0012](adr/0012-jmap-cors-allows-any-origin.md)).
- Compute enforces the session's advertised `maxConcurrentRequests` and `maxConcurrentUpload` limits per mail account, rejecting excess API requests and uploads with HTTP `429` and an RFC 8620 `urn:ietf:params:jmap:error:limit` problem response.
- Mailbox supports `/get`, `/changes`, `/query`, `/queryChanges` and `/set`. Email supports `/get`, `/changes`, `/query`, `/queryChanges`, `/set` (for draft creation, `keywords`, `mailboxIds` and `destroy`) and `/import`. Thread supports `/get` and `/changes`, as defined in RFC 8621 section 3. Submission exposes read-only `Identity/get` and `EmailSubmission` (`/get`, `/changes` and `/set`, see [Outbound mail](#outbound-mail)); `/query` and `/queryChanges` wait on [#171](https://github.com/hotkeyemail/haku/issues/171). Clients can discover threads with `Email/query` using `collapseThreads` and read their IDs with `Email/get`.
- Email and Thread `/get` accept omitted IDs up to the advertised `maxObjectsInGet` limit. `Email/get` projects RFC 8621 `header:` properties. `Email/query` can match message text, addresses, bodies, headers, and message or thread keywords. Query changes use the persisted change log. Mailbox tree queries, collapsed-thread queries and thread-wide keyword filters report that changes cannot be calculated.
- Every state string, for every data type and query, is the mail account's change counter. `/changes` pages cut only between counter values, so each `newState` is a state the client could have been handed. The change log records whether an entry created an object, updated it, changed only its counts or destroyed it, so `Mailbox/changes` returns `updatedProperties` when a delivery or keyword toggle changed only counts.
- A message's blob ID is its message object key; a body part's is that key, `_` and the part number. Blob uploads (`POST` to the session's `uploadUrl`) write to the instance's message storage and record the upload in the instance database with a 24-hour expiry. A download checks that the mail account has a message or an unexpired upload in that object.
- Edge relays authenticated JMAP EventSource connections from Compute. Compute uses the same PostgreSQL hints as IMAP IDLE and reads the persisted change history to generate `StateChange` events and resume from `Last-Event-ID`. Push subscriptions, where the server calls a URL the client registered, are planned separately ([#116](https://github.com/hotkeyemail/haku/issues/116)). Until they ship, Haku does not fully comply with RFC 8621.

## IMAP access

- IMAP `SEARCH` uses SQL for metadata and header filters. JMAP `Email/query` uses SQL for metadata-only filters and scans message objects for text and other content filters. Indexed full-text body search is deferred ([#121](https://github.com/hotkeyemail/haku/issues/121)).
- Edge advertises IMAP4rev1 with IDLE and MOVE (RFC 6851).
- Change numbers (modification sequences) come from the mail account's change counter, so `CONDSTORE` can be added without a schema change.
- Edge shares failed sign-in limits across IMAP, JMAP and SMTP Submission. The in-memory limits allow up to 20 attempts per peer address and five per canonical mail account address in a one-minute window. If a sign-in names a username that is not an address, Edge applies the same limit to the supplied name. Successful checks and temporary Compute failures release their reservations. If a reverse proxy terminates HTTPS, Edge uses the proxy peer address and still applies the per-mail-account limit.
- Edge checks IMAP credentials through Compute, which names the instance from the registry's route for the address's domain. Edge keeps that mail account for the connection and names it in every later Compute call, so the instance never comes from the client.
- A selected mailbox is served from a snapshot of its UIDs, sizes, receipt times and stored IMAP `ENVELOPE` and `BODYSTRUCTURE`. Delivery, IMAP append and JMAP import compute this metadata once; older messages fall back to reading and parsing their message object. Message content is read from Compute one message at a time, and its sections are written as literals borrowed from that one copy, so a `FETCH` holds at most one message, up to `HAKU_MAX_MESSAGE_SIZE`, per connection. A 10 MiB message fetched as `BODY[]`, `BODY[TEXT]` and `BODY[HEADER]` at once allocates fewer than 256 octets of its own ([memory test](../crates/protocol/src/imap/tests.rs)).

## IMAP IDLE

After storing a message or mailbox change, Compute publishes an instance hint through PostgreSQL `NOTIFY`. Edge watches the selected mailbox through a Compute request scoped to the authenticated mail account. Compute checks the persisted change history before waiting and reads a fresh mailbox snapshot when a hint arrives or after 15 seconds. Edge compares the snapshot with the selected mailbox and sends untagged `EXPUNGE`, `FETCH` (`FLAGS`), and `EXISTS` updates. `NOOP` refreshes the selected mailbox immediately.

## Background work

The PostgreSQL queue is the source of truth for jobs, self-hosted and managed ([ADR 0009](adr/0009-postgresql-job-queue-with-instance-outbox.md)).

1. Compute flags the instance in PostgreSQL and obtains a version that increases for each new flag, including after a flag is cleared.
2. Compute makes the change and records the needed work in the instance's outbox in one atomic write. The write checks that the Instance Database still accepts that flag version. If the version has been closed, Compute obtains a version newer than the Instance Database's closure and retries. It can replace a closed version even while the old flag is still set in PostgreSQL.
3. Before clearing a flag, Compute closes its version and all older versions to new writes in the Instance Database. It publishes committed Outbox entries through that version to the queue, then conditionally clears that exact flag in PostgreSQL. A writer that committed before closure is visible to the drain. A later write must use a newer flag.
4. For self-hosted Haku, a Submission commit signals Compute's publisher, which also sweeps the set Outbox flags on startup and every 30 seconds. Each batch is queued in one PostgreSQL transaction with a notification that wakes Worker on commit. Worker also polls the queue for missed notifications and scheduled work. On-demand deployments use a call to wake Worker after queuing.

A leftover flag is harmless. An operation that creates a Job fails if it cannot obtain a current Outbox flag from PostgreSQL before committing. Once the Instance Database commits, the Outbox can publish later if PostgreSQL is unavailable. Each Outbox entry publishes with a stable Job ID. PostgreSQL retains completed IDs until it can reject stale publishes from the acknowledged Outbox version. A delayed publisher cannot recreate a completed Job after its ID is removed.

Jobs hold references only, never message contents. Compute removes a published Outbox entry only after PostgreSQL acknowledges the queue transaction. The Outbox references the prepared Message Object until then. An active delivery Job holds the reference in PostgreSQL. Completion releases it and writes the completed Job ID tombstone atomically. The Submission keeps the object's key as metadata. Physical cleanup must account for other references to the same bytes. Job formats stay backward compatible.

The Platform Registry stores Outbox flags in `instance_outbox_flags`. A cleared flag keeps its last version and has a null `flagged_at`. PostgreSQL allocates fresh flag versions from `outbox_flag_version`. `jobs` keeps Message Object references, scheduling and claim fields with versioned recipient and delivery state, while `completed_jobs` keeps Job ID tombstones with their originating Outbox versions.

### Job claims and delivery recovery

Each new claim increments the Job's claim generation. A write by a Worker must match the generation of the claim it holds. For writes that require a live claim, PostgreSQL locks the Job row before checking expiry with `clock_timestamp()`. The claim transaction enforces the configured limit on live claims per Instance by taking an exclusive lock for allocation. Renewal takes a shared lock on the same Instance before locking the Job, so allocation cannot count around an uncommitted renewal. The limit is four by default, set with `HAKU_WORKER_INSTANCE_CLAIM_LIMIT`, and Submission and Test Send Jobs count towards the same one. An expired claim no longer counts. Transactions are short. SMTP, relay and Compute calls run outside them.

The claim lasts two minutes by default. Worker renews it every 30 seconds independently of delivery I/O, with a default local safety margin of 10 seconds. Worker calculates its local deadline from the monotonic time immediately before it sent the last acknowledged claim or renewal request, plus the claim duration less the margin. A temporary renewal error leaves the previous deadline in force. A definite rejection or an expired local deadline stops new delivery work and cancels any transfer that has yet to reach the handoff boundary. Worker leaves a cancelled pre-handoff attempt for recovery, without checkpointing recipient progress or counting a failed attempt. A late renewal cannot restart work after cancellation.

Worker records which recipients might receive the Message in PostgreSQL just before crossing the handoff boundary. The write requires a live claim, and Worker must confirm the commit and still have authority to proceed before releasing the bytes.

- For external SMTP, record the recipients that the server accepted at `RCPT TO` before writing the final `DATA` terminator.
- For the Haku relay, record the whole batch before releasing the final HTTP body bytes. The relay can write the SMTP `DATA` terminator only after it receives the complete request body.

Worker checks Domain ownership in the Platform Registry before each batch. At handoff it locks the Job and the Domain, then commits the possible-handoff record under a live claim before granting permission. If the Registry cannot confirm ownership at either check, Worker defers delivery within the retry window. Confirmed ownership loss ends the remaining delivery. Worker preserves confirmed outcomes and ends each affected recipient as `confirmed_failed`, or as `unconfirmed` if an earlier handoff remains uncertain. The checkpoint queues the status update that Compute uses to record failure notices for the submitting Mail Account. A Domain move after the record commits can still race with handoff.

After releasing the bytes, Worker can wait for the final reply within the delivery timeout even if the claim expires. It can checkpoint that reply while it still holds the same claim generation. A takeover or release prevents the old Worker from writing the result. Starting another batch or crossing its handoff boundary requires a live claim. For the Relay, Worker claims and checkpoints each destination batch independently. Progress and retry times are kept by envelope position so the next due batch can proceed even when another batch is waiting to retry. The checkpoint closes the possible-handoff record and saves recipient outcomes, pending Mail Account updates and the next due time atomically. If the checkpoint acknowledgement is lost, Worker checks the durable attempt state before repeating the write.

Worker looks for expired claims each time it polls the queue and takes them over, which increments the claim generation. On takeover, a batch interrupted before the possible-handoff record was committed adds no uncertainty, and the Job is due at once if its retry window remains open. An unresolved record marks its recipients as unconfirmed and schedules any eligible retry using the normal backoff. A Test Send is [never retried](#sending-configuration-and-test-sends). A crash between committing the record and releasing the bytes can leave an unconfirmed outcome even when the Message was never accepted. Retrying after a possible or unconfirmed handoff can produce a duplicate.

Worker records pending Mail Account updates in the same PostgreSQL write as recipient progress. It retries applying them through Compute until Compute acknowledges them. Compute applies status updates by version and deduplicates failure notice creation. When Compute is unavailable, client-visible updates wait while Worker follows the recorded SMTP outcome.

An update carries the whole Submission status as of one version, so a newer one replaces any that is still pending. It names recipients by envelope position, which Compute resolves against the Submission, so a completed Job needs no addresses to report. Worker offers a pending update again every 5 seconds and logs `job.compute_update_failed` while Compute does not acknowledge it. Sending updates never changes a Job's claim or schedule.

## Outbound mail

The [Milestone 3 design](https://github.com/hotkeyemail/haku/milestone/3) uses one Submission path for authenticated SMTP and JMAP. SMTP clients use implicit TLS on port 465 or required STARTTLS on port 587. Edge offers SASL PLAIN after TLS and shares the failed sign-in limits with IMAP and JMAP. Malformed SASL PLAIN framing or base64 gets `501`. A well-formed exchange with a different authorization identity or a sign-in name that is not an address gets `535` and counts against the sign-in limit for that name. Edge reports the authenticated SMTP session's `ESMTPSA` protocol so Compute can use it in the outbound Message's `Received` trace header. [SMTP trace information](https://www.rfc-editor.org/rfc/rfc5321.html#section-4.4)

Every prepared outbound Message ends in CRLF. Compute appends the CRLF when the source lacks one, before DKIM signing, calculating length, charging quota or storing the Message Object. The delivery path preserves the prepared bytes after the receiver undoes SMTP dot-stuffing. [RFC 5321 §4.1.1.4](https://www.rfc-editor.org/rfc/rfc5321.html#section-4.1.1.4)

A source Message with a CR not followed by LF, or an LF not preceded by CR, is refused anywhere in its headers or body, never normalized: a receiver that accepts bare line endings could end `DATA` early and read the rest as new commands (SMTP smuggling). Compute checks the source before adding trace headers or a signature, and before storing the Message, charging quota or writing an Outbox entry. SMTP Submission answers `550 5.6.0` and `EmailSubmission/set` returns `invalidEmail`. The DATA writer checks again: no bare byte reaches the wire, it writes no terminator and the failure is permanent. [RFC 5321 §2.3.8](https://www.rfc-editor.org/rfc/rfc5321.html#section-2.3.8)

### Submission validation and replies

For SMTP, validate the envelope sender at `MAIL FROM` and each recipient at `RCPT TO`. Check the Message's `From` after `DATA`. Require the envelope sender and the single `From` address to match the authenticated Mail Account. The SMTP client can continue with the recipients accepted at `RCPT TO`.

JMAP exposes one read-only `Identity` with a stable ID and the Mail Account address. It supports creating a draft with `Email/set` and sending it with `EmailSubmission/set`, and advertises `maxDelayedSend: 0`. The Identity uses the Mail Account ID, and the session advertises an empty `submissionExtensions` map. When the client supplies an envelope, validate it. When it omits the envelope or sends null, derive recipients from `To`, `Cc` and `Bcc`. Derive the envelope sender from `Sender` if present, or from `From`. Use the Identity address if the derived sender is disallowed. The Message still needs one `From` address that matches the Mail Account. An invalid recipient prevents acceptance of that Submission. Drafts use 7-bit-compatible MIME: body values get CRLF line endings, uploaded parts are base64-encoded so their octets survive, and an attached `message/rfc822` must already be 7-bit, since MIME forbids encoding it. Haku hands a Submission off at once, so cancelling one returns `cannotUnsend`. [JMAP submission rules](https://www.rfc-editor.org/rfc/rfc8621.html#section-7)

A recipient written with an address literal (`user@[192.0.2.1]`) is invalid. Deduplicate valid envelope recipients using the canonical domain and case-sensitive local part before applying the 100-recipient limit. Use these replies when Haku knows it did not accept the affected Submission. [SMTP submission replies](https://www.rfc-editor.org/rfc/rfc6409.html#section-5.1) · [JMAP Submission errors](https://www.rfc-editor.org/rfc/rfc8621.html#section-7.5) · [JMAP method and set errors](https://www.rfc-editor.org/rfc/rfc8620.html#section-3.6.2)

| Reason | SMTP | JMAP |
| --- | --- | --- |
| Sender does not match the Mail Account | `550` | `forbiddenMailFrom` or `forbiddenFrom` |
| Invalid recipient | `501` at `RCPT TO` | `invalidRecipients` with the invalid addresses |
| No accepted recipients | `503` at `DATA` | `noRecipients` for an empty envelope |
| More than 100 distinct recipients | `452` for each excess recipient | `tooManyRecipients` with `maxRecipients` |
| Message exceeds the size limit | `552` | `tooLarge` with `maxSize` |
| Bare CR or LF in the Message | `550 5.6.0` | `invalidEmail` with a description |
| Rolling sending limit reached | `451` | `rateLimit` |
| Domain sending setup is incomplete | `451` with the reason | `forbiddenToSend` with the reason |
| Dependency fails before acceptance | `451` | `serverUnavailable` if the method made no changes |

### Durable Submission acceptance

Compute checks Domain sending readiness and both rolling 24-hour recipient limits before writing the outbound Message Object. The self-hosted defaults are 500 recipients per Mail Account and 5,000 per Instance. Set `HAKU_MAIL_ACCOUNT_DAILY_RECIPIENT_LIMIT` and `HAKU_INSTANCE_DAILY_RECIPIENT_LIMIT` on Compute to override them. Compute removes Bcc from the outbound copy before signing it when Haku handles DKIM. The envelope retains Bcc recipients. The client copy keeps its headers and Mailbox membership until the client requests a change.

Once the immutable Message Object is durable, Compute commits its reference, the Submission and its recipients, both quota charges, the Outbox entry and any JMAP creation change in one guarded Instance Database write. The write rechecks both limits, including the Instance limit across concurrent Mail Accounts. A single `EmailSubmission/set` call commits all eligible creates in one guarded write—evaluating both rolling 24-hour recipient limits cumulatively across eligible creates in deterministic order and rejecting any item that would push either running total over its limit with `rateLimit`—and reports validation failures per item. Compute processes creation IDs in lexicographic order and re-evaluates the batch only when a concurrent Submission changes which creates fit between preflight and the guarded write. SQLite stores the recipient charge on the Submission and uses the Submission ID as the stable Outbox Job ID. Once the write commits, Haku can acknowledge acceptance while the Outbox publishes separately. Edge includes the opaque `submission_id` in the SMTP `250` acceptance reply (for example, `250 2.0.0 OK queued as <submission_id>`), matching JMAP's `EmailSubmission` ID for end-to-end correlation. [Background work](#background-work) · [Instance write boundary](adr/0008-instance-database-is-the-serialization-point.md)

Edge bounds each DATA upload step to Compute. If an upload stalls before Edge can send the end marker, Edge aborts the upload and replies `451` after the client finishes DATA. If Edge times out awaiting the final response from Compute, Edge cancels the HTTP request and closes SMTP without a final reply.

If the commit reply is lost, Compute looks up the result by stable internal Submission ID before repeating the write or charging quota. If Compute still cannot determine whether the write committed, Edge closes the SMTP connection without a final reply. For JMAP, Compute returns `serverPartialFail` so the client can resynchronize. A new client send gets a new Submission ID even if the bytes or Message-ID match an earlier send.

A failed or uncertain write can leave a Message Object without a committed reference. Leave it for coordinated cleanup, since another Message or Submission can share the bytes. A filesystem write or reuse must confirm that the object and its directory entries are durable before the database commit, including when another writer has just made the object visible. Worker reuses the prepared bytes on retry. The object becomes eligible for cleanup once delivery work and all other references release it. [Storage](#storage) · [Instance data](#instance-data)

### Client outcomes

After JMAP accepts a Submission, Compute applies the requested Mailbox and draft-flag changes through `Email/set`. It retries write conflicts against current Mail Account state. Compute returns a separate `Email/set` response after `EmailSubmission/set`, including when the draft or destination Mailbox has been deleted. A failure to apply the requested changes leaves the accepted send in place. SMTP clients manage their own Sent copies. [JMAP follow-up changes](https://www.rfc-editor.org/rfc/rfc8621.html#section-7.5)

For each JMAP `deliveryStatus` entry, `delivered` is `queued` while Haku can retry, including after a lost reply. After retries stop, it is `no` for `confirmed_failed` and `retry_exhausted` (`delivery_uncertain: false`), or `unknown` for `unconfirmed` (`delivery_uncertain: true`) when an earlier attempt may have succeeded. Confirmed `250 OK` acceptance by either an external SMTP server or a direct-to-MX destination ends Haku retries (`accepted_by_remote`) and leaves `delivered` as `unknown` unless Haku can confirm receipt by the recipient's mail store. Only that confirmation yields `yes`. The entry includes the SMTP reply in `smtpReply` when it is available. [JMAP delivery status](https://www.rfc-editor.org/rfc/rfc8621.html#section-7)

Compute stores one local failure notice per Submission and recipient when delivery ends in failure or Haku stops retrying an unconfirmed attempt. It uses a stable notice ID and stores the notice in the submitting Mail Account's INBOX. The plain-text and structured status parts identify the original Message, recipient and reason. The notice follows normal mail retention and carries no copy of the original body. It is a `multipart/report` that names the original Message by its `Subject` and `Message-ID`, which Compute keeps on the Submission until delivery ends or the Mail Account is removed. The notice ID is its own `Message-ID`, `<submission_id.position.notice@domain>`. A certain failure reports a `5.x.x` status, while an exhausted retry window or an unconfirmed ending reports `4.x.x`. Compute records that it wrote the notice apart from the Email, so deleting the Email does not bring it back. A removed Mail Account gets no notice. [Delivery status report format](https://www.rfc-editor.org/rfc/rfc3464.html#section-2)

Record JMAP Submission creation, client-visible status updates and expiry in the Mail Account's existing Change Counter and change log. Clients see these changes through `EmailSubmission/changes` and EventSource. Expiry appears as a removal. Keep the record while delivery is active and for a configurable period after Compute applies the terminal status, defaulting to 30 days. Replaying a Worker update must never recreate an expired Submission or a deleted failure notice. [Change Counter ADR](adr/0011-one-change-counter-per-mail-account.md)

A status update is an `EmailSubmission` change only when a recipient's `delivered` or `smtpReply` differs. Compute sends a change hint when the update records that change or stores a failure notice. `HAKU_SUBMISSION_RETENTION_DAYS` sets the period as a positive whole number of days, and an invalid value stops the start. Compute expires Submissions at startup and then every hour, from every Instance Database it holds, including SMTP Submissions, which have no client-visible record to report as removed. Expiry removes the Submission, its recipients and their status from the Instance Database. It waits until the Submission no longer counts towards the rolling 24-hour limits and its Outbox entry is published. Compute reports each committed batch before trying the next one. The delivery Job in the Platform Registry follows its own [retention](#sending-diagnostics-and-redaction), and the Message Object is left for [coordinated cleanup](https://github.com/hotkeyemail/haku/issues/118).

### DKIM signing and selector rotation

Compute requires a verified `active` selector to prepare a Relay Test Send or Submission. It records when it signed the prepared copy. If the Sending Activation later changes to the Relay, Worker defers any queued Submission whose copy lacks that record (`dkim_required_for_relay`). For external SMTP, each Domain chooses between **provider-managed DKIM** (default) and **Haku-managed DKIM**. Under provider-managed DKIM, setup generates no Haku key, requires no Haku DKIM DNS record and Compute leaves the Message unsigned so the external provider signs it.

Compute stores DKIM selector metadata and encrypted private keys in each Instance Database, encrypted at rest using authenticated encryption bound to `(instance_id, domain, selector)` with a deployment-configured Compute key-encryption key (KEK) and stored `kek_id`. Because keys stay inside the Instance Database, moving a Domain to another Instance isolates the previous Instance's keys; the new Instance creates and verifies its own selector. Compute may start without a KEK when no Domain uses Haku-managed DKIM, and refuses Haku DKIM operations or Haku-signed Submissions (`451` / `forbiddenToSend`) if the KEK is missing or does not match the active key's `kek_id`.

Online KEK rotation and re-encryption are tracked in [#134](https://github.com/hotkeyemail/haku/issues/134).

Compute generates selector names in the form `haku-<yyyymmdd>-<short-random>` unless the Administrator supplies a name. Each name is unique and never reused for that Domain within the Instance. Each selector records its key algorithm, with RSA-2048 as the default and SPKI DER in DNS `p=` for RSA. When Compute signs, it strips `Bcc` first, uses `relaxed/relaxed` canonicalization, includes `t=`, omits `x=` so retries and delayed transit do not expire valid signatures, and signs standard headers with oversigning for critical single-value headers (`From`, `Subject`, `Date`, `Message-ID`). The other standard headers are signed only when the Message has them, so a later hop can add one that is absent without breaking the signature.

Both Submission and Test Send use the same preparation path in Compute. Compute normalizes the final CRLF before signing and refuses a prepared copy that grows by more than 8 KiB. It records the size and stores the bytes after adding the signature. A missing active selector returns `dkim_no_active_selector`, a missing KEK returns `dkim_kek_missing`, and an active selector sealed with a different KEK returns `dkim_kek_mismatch`. The SMTP response is `451`, and the Test Send command reports the reason from Compute's `503` response.

Manual rotation and mode changes run through Compute's internal HTTP API, authorized only by the Control Plane secret after checking Domain ownership in the Platform Registry:

- **States:** Each Domain allows at most one `pending` selector (staged, never signs) and at most one `active` selector (signs all new Submissions), plus prior selectors in `retiring`, `revoked`, or `removed`.
- **DNS verification:** Explicit activation requires a fresh, uncached TXT lookup for `<selector>._domainkey.<domain>` through Compute's DNS resolver interface. The name is looked up as absolute, so no resolver search domain applies to it. Rejoin the character strings within each TXT record and require one valid DKIM record with `v=DKIM1` as its first tag if `v=` is present, a matching `k=`, a non-empty `p=` that decodes to the staged public key, and no `t=y` testing flag. A DNS error or failed verification leaves the current `active` selector untouched. Seeded Compose CI uses a local DNS fixture through the same required verification path. [DKIM key records](https://www.rfc-editor.org/rfc/rfc6376.html#section-3.6.2.2)
- **Cutover:** After verification, activation atomically promotes `pending` to `active`, demotes any previous `active` selector to `retiring` and immediately deletes the demoted selector's private key. Discarding an unactivated `pending` selector deletes its private key and reserves its name permanently. The discarded selector is kept in the `revoked` state, so its record is reported as removable at once. An in-flight Submission already signed by the just-demoted selector may still commit normally because that selector's DNS record stays published through the grace window.
- **Mode switches:** Enabling Haku-managed DKIM or switching to the Haku relay requires a verified `active` selector first; Submissions fail with `451` / `forbiddenToSend` until one is active. Switching from Haku-managed DKIM to provider-managed external SMTP atomically demotes `active` to `retiring`, deletes its private key and starts the normal DNS grace window.
- **Safe DNS removal window:** Because Worker retries the original signed Message Object bytes for up to `max_retry_window` (default 5 days) and external providers or intermediate MTAs can add further transit delay after acceptance, a `retiring` selector computes `remove_dns_after = retired_at + max_retry_window + transit_margin` (configurable `transit_margin`, default 7 days, giving 12 days by default). Both are optional whole numbers of days, `HAKU_MAX_RETRY_WINDOW_DAYS` (which Worker's retry policy reads too) and `HAKU_DKIM_TRANSIT_MARGIN_DAYS`; an invalid value stops the start. Selector status reports `keep_published` until `remove_dns_after` and `safe_to_remove` afterward, remaining visible until an explicit mark-removed action checks that the DNS record is gone (unless forced) and transitions it to `removed` while preserving the selector name in history.
- **Emergency compromise:** An explicit `revoke` action immediately demotes `active` to `revoked` and deletes its private key (halting Haku-signed Submissions with `451` / `forbiddenToSend` until a replacement is activated). Status reports `remove_immediately` (`remove_dns_after = revoked_at`) so the Administrator can remove the DNS record or publish `v=DKIM1; p=` right away, accepting that in-flight mail signed by the compromised key will fail DKIM.

### Sending configuration and test sends

Deployment configuration declares named **Sending Connections**: `external_smtp` with host, port, `implicit_tls` or `starttls`, username and a password secret file reference, or `haku_relay`. It also states the desired assignment, one Instance default plus optional Domain overrides. Only Worker reads the secret values. Worker loads Sending Connections, desired assignments and secret files at startup only (keeping them immutable for the process lifetime so config or secret changes take effect on Worker restart), and publishes one deployment-scoped non-secret catalog and desired-assignment snapshot (connection names, kinds and non-secret settings—never secrets or secret file paths or contents—plus `refreshed_at` and `worker_id`) to the Platform Registry.

Worker replaces the singleton `sending_catalog` row as one write on startup and every 30 seconds. The `assignments` JSON object is keyed by Instance ID, with each Instance’s `domains` overriding its `default`. The control-plane CLI derives the desired connection against current Domain ownership in the same query that reads the active connection. See the [Compose configuration](../deploy/docker/README.md#sending-connections).

Which connection a Domain sends through is a **Sending Activation**, a row in the Platform Registry keyed by Domain and owning Instance. It records the connection name and kind, the non-secret settings, a credential fingerprint, the activation generation and time, and a deployment-scoped verification state (`verified_generation`, `verified_status` of `ready`, `missing_connection`, `settings_mismatch` or `secret_mismatch`, `verified_at` and `verified_worker_id`). The fingerprint covers the non-secret settings and for external SMTP, an Argon2id hash of the provider password with a stored random salt. Worker uses a deployment-wide credential to reach the Relay. A passing Test Send creates or replaces the activation. The Registry deletes the activation in the same transaction that moves or removes the Domain. The new owner needs its own Test Send, including when a Domain returns to a previous owner. When the desired connection differs from the active one, the Domain keeps sending through the active one and status reports it as pending test. Changing the Instance default or a Domain override changes only the desired assignment, and each affected Domain needs its own Test Send. A credential is replaced by declaring a new named connection alongside the old one, testing and activating it, then removing the old one.

On startup, before claiming normal delivery Jobs, Worker publishes the non-secret catalog snapshot and verifies every active Sending Activation against its loaded config. The verification cache uses the Domain, Instance, activation generation and credential salt, so Argon2id runs once per activation per Worker start. The salt distinguishes a recreated activation even if its generation starts again at one. Every 30 seconds Worker refreshes the catalog's `refreshed_at` and each activation's `verified_at`. Each activation write checks the same four fields. Timestamps older than 2 minutes (configurable) are stale. Compute reads the Sending Activation and its verification state at submission: it refuses new Submissions (`451` / `forbiddenToSend` with the reason) when there is no activation (`no_activation`), when `verified_generation` does not match `activation_generation` (`not_verified`), or when `verified_status` is `missing_connection`, `settings_mismatch` or `secret_mismatch`. When `verified_status` is `ready` for the current `activation_generation`, Compute continues accepting Submissions into the Instance Outbox even if `verified_at` is stale, preserving Outbox decoupling and on-demand Worker compatibility. The `sending_readiness` view derives that decision from the verification columns, and both Compute and `sending status` read it, so they cannot disagree. Before each batch, Worker checks the active Sending Activation against its in-memory cache (verifying and updating PostgreSQL on a cache miss) and defers queued Jobs (`deferred_not_ready` with the reason) within the normal retry window when the activation is missing or not ready.

An Administrator runs a Test Send headlessly with the control plane's `sending test` command (domain, sending Mail Account, one explicit recipient, optional connection name), authorized like `seed`. The command resolves and validates the candidate connection against Worker's latest published catalog in the Platform Registry so Compute knows its kind before preparing the test Message: it fails fast if no catalog exists yet or the connection name is absent, and warns before queueing and waiting if the catalog is stale. Compute prepares a fixed test Message from that Mail Account using the same DKIM signing rule as a Submission for the candidate connection's kind and the Domain's DKIM mode: requiring a verified `active` selector (and matching KEK) and signing when using `haku_relay` or Haku-managed DKIM, and leaving the test Message unsigned (requiring no Haku key or KEK) when using `external_smtp` under provider-managed DKIM. The Haku relay also applies its destination rules. Compute stores it as a Message Object released after the test. Compute queues the test Job and result together in the Platform Registry after making the Message Object durable. The command prints the Test Send ID and waits for the registry result. Worker requests release from Compute after checkpoint or recovery. A completed Job retains the release reference until Compute has removed the isolated Test Send object, so Worker can resume cleanup after a restart. A Test Send charges no quota, saves no Sent copy, writes no notice in the Mail Account and never retries.

- **Pass:** only a confirmed final `DATA` acceptance for the test recipient. A lost final reply, a rejection, a TLS or authentication error, a `SIZE` or `8BITMIME` mismatch or a timeout fails the test.
- **Activation:** Worker commits the passing result, the Sending Activation and its initial `verified_generation = activation_generation`, `verified_status = 'ready'` and `verified_at` in one PostgreSQL transaction that checks the Domain still belongs to the Instance, the candidate fingerprint is unchanged since the test started and the activation generation the test started from is still current (and caches the verified generation in memory). Otherwise it records a pass that was not activated, with the reason.
- **Overlap:** one running Test Send per Domain. Another request is refused with the running test's ID.
- **Interruption:** a test Job whose claim is lost or taken over fails as `interrupted` and is not retried. If the claim was lost after crossing the handoff boundary, delivery is unconfirmed (`delivery_uncertain: true`): the test Message may still arrive despite failing as `interrupted`, and running `sending test` again sends a separate test Message. Results persist in PostgreSQL across restarts. If the command stops waiting, it prints the test ID.
- **Administrator view:** `sending status` reads only the Platform Registry and lists each Domain's active and desired connection (`pending_test` when they differ, or `desired: unknown (worker not reporting)` when no catalog snapshot exists yet), connection/activation readiness (`ready`, `stale (<age>)` when last verified `ready` past the staleness threshold, or `not_ready` with `no_activation`, `not_verified`, `missing_connection`, `settings_mismatch` or `secret_mismatch`, noting `stale (<age>)` if also past 2 minutes), the last test result and a live Platform Registry queue summary (see [Sending diagnostics and redaction](#sending-diagnostics-and-redaction)). DKIM selector and KEK readiness remain on Compute's DKIM `status` command. A failed test exits non-zero and reports the failed stage (connect, TLS, AUTH, MAIL, RCPT, DATA, final reply), the SMTP reply code, enhanced status and redacted summary text, and the connection name with its non-secret settings. It follows the same redaction rules as sending logs and never shows secrets, `AUTH` text, full recipient addresses or the test Message body.

`seed` activates nothing. Seeded Compose sends only after a Test Send, and the acceptance test activates each adapter by running `sending test` against the scripted receiver. The console and API reuse the same operation in [Milestone 2](https://github.com/hotkeyemail/haku/milestone/2).

### Delivery adapters

Worker submits directly to an external SMTP provider or calls the opt-in Haku relay through a delivery adapter. Each adapter takes one batch with its envelope, the prepared Message stream and its exact length, a cancellation signal and a way to ask Worker for permission at the [handoff boundary](#job-claims-and-delivery-recovery). External SMTP requests permission for the indices of the recipients accepted at `RCPT TO`. Each adapter returns recipient outcomes in request order or reports that the relay deferred the batch because it was at capacity. Worker owns the claim, checkpoint and retry schedule. The adapter owns the network exchange. With the external SMTP adapter, Worker opens the Message Object read-only and sends one transaction for the eligible recipients. A completed Job releases the Message Object and removes the envelope addresses.

The external SMTP adapter and the Haku relay share the native SMTP implementation in `crates/delivery`. Haku's DATA writer dot-stuffs the stream and writes the final terminator only after permission. The SMTP receiver recovers the prepared Message bytes after undoing dot-stuffing. Prepared Messages end in CRLF. A missing final CRLF or a length mismatch is an internal error, and either closes the connection before the terminator. A bare CR or LF also closes it there, as a permanent failure ([why](#outbound-mail)). Cancellation before handoff also closes the connection, including while a DATA write or permission is pending. When an SMTP reply starts while permission is pending, the adapter reads it as a DATA outcome and closes without sending the terminator.

The SMTP implementation keeps each `RCPT TO` result with its recipient. The final `DATA` reply applies only to recipients accepted at `RCPT TO`. A `4xx` reply is temporary and a `5xx` reply is permanent, with a temporary outcome for the legacy `552` that signals a recipient limit. If the connection drops before the terminator, recipients without a permanent rejection can be retried. Once writing the terminator starts, a missing or invalid final reply leaves acceptance unconfirmed for the recipients accepted at `RCPT TO`. Confirmed acceptance ends Haku retries for those recipients. SMTP timeouts apply to individual steps and follow the recommended minimums where [RFC 5321](https://www.rfc-editor.org/rfc/rfc5321.html#section-4.5.3) specifies them.

Worker retries TLS and authentication failures within the delivery window and records the reason. External SMTP connects to the configured socket address and verifies the certificate against the separate TLS server name. It uses implicit TLS or required STARTTLS before authentication. After STARTTLS it issues EHLO again and uses the capabilities from the encrypted session. EHLO belongs to the connect stage in both TLS modes. External SMTP supports AUTH PLAIN and AUTH LOGIN. If the encrypted session advertises neither, the adapter reports authentication as unavailable. The Haku relay uses STARTTLS when the destination advertises it, allows plaintext when it is absent and treats failed negotiation as temporary. The relay can try another MX host only before streaming the Message. If every allowed destination is unable to receive the prepared Message because of advertised `SIZE` limits or missing `8BITMIME` support, record a permanent failure. Retries reuse the prepared bytes.

### Retries and recipient outcomes

Worker follows one retry policy whichever adapter carries the mail. The first retry waits 30 minutes, each later one twice as long up to 4 hours, and no attempt starts five days after submission. A batch deferred because its activation is not ready waits the first delay, and a saturated relay waits 60 seconds; neither lengthens the backoff. `HAKU_RETRY_FIRST_DELAY_SECONDS`, `HAKU_RETRY_MAX_DELAY_SECONDS`, `HAKU_RETRY_SATURATION_DELAY_SECONDS` and `HAKU_MAX_RETRY_WINDOW_DAYS` override these on Worker, and an invalid value stops the start: the window is 1 to 365 days (Compute reads the same bound) and each delay 1 to 31,536,000 seconds, so the values stay inside PostgreSQL's interval range. Each Job keeps the end of the window that Compute recorded when it queued it, so a longer Worker setting does not extend queued mail, while a shorter one applies to it.

The Job keeps the progress of each recipient in envelope order: an [outcome](#sending-diagnostics-and-redaction), whether delivery is uncertain, why Haku stopped and the last redacted diagnostic. An attempt carries only the recipients without a final outcome. After an unconfirmed handoff, a later temporary failure or deferral stays `handoff_unconfirmed_retrying`, and a permanent failure or the end of the window gives `unconfirmed`. Only a confirmed acceptance clears the uncertainty. When the window ends, Worker gives every remaining recipient its final outcome. A Job completes once every recipient has one.

### Worker to Haku relay

The opt-in relay runs on hosts with outbound port 25 and reverse DNS. Worker calls `POST /deliver` with the dedicated Worker-to-relay Bearer credential. The raw body is the prepared Message Object for one destination domain. `X-Haku-Envelope-Sender` holds the sender's address or `<>` for the null reverse-path. `X-Haku-Destination-Domain` names the recipient domain, `X-Haku-Recipients` lists the validated addresses in request order, separated by commas, and `X-Haku-8bit-Body` carries `true` or `false`. Each recipient must belong to that destination. `X-Haku-Submission-Id`, `X-Haku-Job-Id` and `X-Haku-Attempt-Id` carry opaque correlation tokens of up to 128 ASCII letters, digits, periods, hyphens or underscores.

Before starting SMTP, the Relay rejects malformed metadata or a missing `Content-Length` with HTTP 400. It rejects limits exceeded with HTTP 413. A request can carry at most 100 recipients and 32 KiB of envelope and correlation header lines, including header names and framing. The body limit allows 8 KiB above `HAKU_MAX_MESSAGE_SIZE` for added headers. The relay defaults to 16 concurrent attempts globally and two per canonical destination domain, both configurable.

The HTTP/1.1 request carries the exact `Content-Length` and `Expect: 100-continue`. Worker starts uploading when the Relay first reads the body, which follows admission and SMTP setup through the `DATA` reply. Worker can receive an early final response during upload and keeps the read half open briefly if writing fails. It holds the final byte until it confirms the possible-handoff record and closes the upload if authority ends before handoff. The Relay requires a complete body before writing the SMTP terminator. Worker uses one connection per attempt with automatic retries and redirects disabled.

HTTP 200 returns complete JSON with `attempt_id` and `outcomes`, an array in request order. Each entry has an `outcome` of `accepted`, `temporary`, `permanent` or `unconfirmed`. A failure also includes `stage`, `reason`, `smtp_code`, `enhanced_status` and `smtp_reply_summary`. The shared Rust [Relay contract](../crates/delivery/src/relay.rs) defines the schema. HTTP 429 with an empty body is reserved for saturation and guarantees that the Relay started no SMTP attempt. Worker briefly defers the batch on that response. If the relay returns an explicit saturation response or an early pre-handoff failure while Worker is still holding back the final chunk (including when the upload stream sees a reset or broken pipe), Worker reads the HTTP response cleanly and, on explicit saturation, records no uncertainty and commits no possible-handoff record. After the adapter releases the final chunk, a timeout, connection loss or invalid result leaves the whole batch unconfirmed. Worker can wait for the bounded relay result even if the claim expires. The 14-minute deadline after final byte release leaves three minutes for the last SMTP DATA block and ten minutes for the final SMTP reply, plus time for the HTTP response.

### Direct-to-MX destinations

The Haku relay picks where to connect with a destination policy module, kept separate from the SMTP client. The external SMTP adapter never applies it, so an Administrator can still point it at an explicitly configured private host.

- **Candidates:** look up MX records for the destination domain, sort them by preference and shuffle equal preferences. Fall back to the domain's A/AAAA records only when it has no MX records ([RFC 5321](https://www.rfc-editor.org/rfc/rfc5321.html#section-5.1)). A null MX ([RFC 7505](https://www.rfc-editor.org/rfc/rfc7505.html)), a single MX record with preference 0 and target `.`, means the domain accepts no mail. A `.` target in any other shape is skipped. Skip MX targets written as IP addresses. A host named by several MX records counts once, at its best preference. Each request tries at most 5 MX hosts and 10 addresses, both configurable, and moves on only before streaming starts.
- **Public addresses only:** accept an address only when the IANA IPv4 and IPv6 special-purpose registries mark it globally reachable, and an IPv6 address only inside the global unicast block `2000::/3`. That excludes private, loopback, link-local, carrier-grade NAT, benchmarking, documentation, multicast, broadcast, unspecified, unique local and site-local addresses. Treat an IPv4-mapped IPv6 address as the IPv4 address it wraps, for this check, the address-family setting and deduplication. For NAT64 IPv6 addresses, check the embedded IPv4 address. Skip non-public candidates. Submission refuses recipients with address literals, so they never reach the relay.
- **No re-resolution:** resolve each candidate once per request, check every address, and hand the SMTP client the checked address, never a host name. The MX host name is used only for SNI. Each request resolves again through a TTL-respecting cache configured like Compute's.
- **Address families:** a relay setting allows `ipv4`, `ipv6` or both (the default). Addresses alternate between the two families, and each failed connection counts against the address limit.
- **Outcomes:** every recipient in a request shares the destination outcome. A DNS timeout or `SERVFAIL` is temporary. The A and AAAA lookups of a host count on their own: usable addresses from one are tried even when the other fails, and without any, the failed lookup keeps the outcome temporary. `NXDOMAIN` is permanent (`5.1.2`). A null MX is permanent (`5.1.10`). When resolution yields no usable address, record permanent `5.1.2` with the reason `no_usable_address`. When public candidates exist but all are excluded solely by the relay's local address-family setting, record permanent `5.1.2` with the reason `no_address_for_family`. When every candidate is non-public, the result is permanent with the reason `destination_not_public`. When no checked candidate establishes a usable SMTP session, the result is temporary. DNS unavailability reports `4.4.3`. Exhausted connection attempts report `4.4.1` with `all_candidates_failed`. A STARTTLS failure keeps its TLS diagnostic if no later candidate succeeds. An established session reports its envelope and DATA results directly, while an advertised capability mismatch lets the Relay try another candidate before sending the envelope.
- **Static routes:** `HAKU_RELAY_STATIC_ROUTES` maps a destination domain to a host and port, skipping the MX lookup and the public-address check for that domain. It is off by default, and the relay logs the routes at startup and reports them on its read-only authenticated `GET /status` endpoint (using the Worker-to-relay credential, alongside concurrency limits and the address-family setting, never credentials), while `sending status` stays strictly Platform-Registry-only. Seeded Compose CI uses it to reach the scripted receiver.

Direct-to-MX uses opportunistic STARTTLS without certificate verification. MTA-STS and DANE are deferred ([#127](https://github.com/hotkeyemail/haku/issues/127)).

### Sending diagnostics and redaction

Edge, Compute, Worker and the opt-in Haku relay emit one-line JSON events by default (`HAKU_LOG_FORMAT=json`), with `HAKU_LOG_FORMAT=text` available for local use. `RUST_LOG` defaults to `info`. Each operational sending log carries a stable dot-delimited `event` field.

- **Diagnostic names:** Stages are `connect`, `tls`, `auth`, `mail`, `rcpt`, `data` and `final_reply`. Delivery reasons are `dns_unavailable`, `no_such_domain`, `null_mx`, `no_usable_address`, `no_address_for_family`, `destination_not_public`, `all_candidates_failed`, `rejected`, `invalid_reply`, `io`, `timeout`, `starttls_unavailable`, `certificate_name_mismatch`, `certificate_invalid`, `tls_failed`, `authentication_failed`, `authentication_unavailable`, `size_limit`, `8bitmime_unavailable`, `message_length_mismatch`, `message_missing_final_crlf`, `message_bare_line_ending`, `handoff_denied` and `cancelled`.
- **Cross-service correlation:** Edge sends `X-Haku-Request-Id` to Compute and generates the stable internal `submission_id` for each SMTP `DATA` transaction (Compute generates it for JMAP `EmailSubmission/set` creates). Compute logs `request_id`, `instance_id`, `mail_account_id`, `submission_id` and `job_id`. Worker carries `instance_id`, `submission_id` and `job_id` on every Job event, plus `claim_generation`, `attempt_id` and `destination_domain` when applicable. Worker passes opaque `X-Haku-Submission-Id`, `X-Haku-Job-Id` and `X-Haku-Attempt-Id` headers to the opt-in Haku relay alongside `destination_domain`, keeping `instance_id` and `mail_account_id` off the relay. SMTP `250` replies carry `submission_id` so client logs tie back to Haku diagnostics.
- **Minimum event set:** Compute (and Edge for pre-Compute rejections) emits `submission.accepted`, `submission.rejected` and `outbox.publish_failed` (`outbox.published` at `debug`). Every refused JMAP create is a `submission.rejected`, and so is each envelope Edge refuses to a signed-in SMTP client before `DATA`, which has no `submission_id`. Worker emits `job.claimed`, `job.claim_lost` (recording stage and whether transfer stopped before handoff), `job.takeover_recovered` (recording whether an unresolved possible-handoff record added uncertainty), `delivery.attempt`, `job.deferred` (with `next_retry_at`, `retry_delay_s`, `expires_at` and `queue_age_ms`), `job.compute_update_failed` and `job.completed` (with terminal outcome counts and `queue_age_ms`). The opt-in Haku relay emits `relay.attempt` with `mx_host` when resolved. Delivery and relay attempts emit one event per distinct `(outcome, stage, smtp_code, enhanced_status, reason)` group in the batch with `recipient_count`, keeping partial acceptance visible without logging one line per recipient.
- **Confirmed failure vs. uncertainty:** Logs and CLI inspection pair a closed `outcome` enum with a `delivery_uncertain` boolean and `terminal_reason`:
  - Non-terminal: `temporary_failed`, `deferred_not_ready`, `relay_saturated`, `handoff_unconfirmed_retrying` (`delivery_uncertain: true`).
  - Terminal: `accepted_by_remote` (`delivery_uncertain: false`, confirmed `250 OK` acceptance from either an external SMTP server or a direct-to-MX destination), `confirmed_failed` (`delivery_uncertain: false`, permanent `5xx`, policy rejection, capability mismatch or Domain ownership loss with no prior uncertain handoff), `retry_exhausted` (`delivery_uncertain: false`, retry window expired after only pre-handoff temporary errors) and `unconfirmed` (`delivery_uncertain: true`, terminal stop after any attempt crossed the handoff boundary without confirmation, even if a later retry hit a permanent error, ownership loss or expiry).
- **Test Send outcomes:** `delivery.attempt` uses `accepted_by_remote`, `failed` or `unconfirmed` for a Test Send. A failed Test Send does not distinguish temporary from permanent failures.
- **Live queue inspection:** The control-plane CLI reads only the Platform Registry (no Worker HTTP endpoint and no Instance Database access). `sending status` reports connection/activation readiness (from Worker's published verification state and non-secret catalog snapshot, leaving DKIM selector and KEK readiness on Compute's DKIM `status` command) alongside a per-Instance queue summary (due, in-flight/claimed, deferred/retrying and pending-Compute-update counts, oldest active Job age, earliest `next_retry_at`, and whether the Outbox flag is set with its age). `sending queue` lists active, stalled and recently failed Jobs, and `sending inspect <submission_id|job_id>` shows claim generation and expiry, per-destination-domain outcome counts, `delivery_uncertain`, `next_retry_at`, `expires_at`, pending Compute updates and the redacted `smtp_reply_summary`.
- **Diagnostic retention:** A Job strips raw recipient addresses from its Platform Registry row as soon as it reaches a terminal state, since pending Mail Account updates name envelope positions. Worker retains the redacted diagnostic summary until Compute acknowledges all updates and at least the configured period has elapsed since completion (`HAKU_JOB_DIAGNOSTIC_RETENTION_DAYS`, 7 days by default, bounded to 1–365). It keeps the completed `job_id` tombstone longer for Outbox deduplication.
- **Redaction contract:** Across all service logs and `sending` CLI output (including Test Send), Message bodies, MIME parts, Message headers including `Subject`, credentials, secret file contents, DKIM private keys, `Authorization` / `AUTH` payloads and full email addresses are never logged at any level (enforced by self-redacting wrapper types). Remote SMTP reply text (`smtp_reply_summary`) is omitted entirely for the `AUTH` stage. For other stages, the external SMTP adapter replaces exact occurrences of the configured username and password with `[redacted]`, after removing invisible characters and before scrubbing addresses. `sending` CLI output shows a connection's username setting as `[redacted]`. In the summary, email-like tokens (`local@domain` or `<local@domain>`) are scrubbed to `[redacted]@<domain>`, control characters and newlines are collapsed to single spaces, non-printable bytes are stripped and text is truncated to 160 UTF-8 bytes. Database, HTTP, SMTP, TLS and DNS errors are mapped at the adapter boundary into Haku's bounded `stage`, `reason` and safe cause category without printing raw driver strings, credential-bearing URLs, SQL parameters or wire buffers. Recipient-address redaction applies to logs and `sending` CLI output; the submitting Mail Account's own INBOX failure notice and JMAP `deliveryStatus` still name the recipient while excluding credentials and `AUTH` text ([coding standards](../CODING_STANDARDS.md#secrets-and-mail-content-never-reach-logs)).

### Haku Cloud sending controls

In Haku Cloud, Worker applies these controls before mail reaches the [Relay Pool](adr/0005-relay-pool-with-sending-controls.md):

- **IP pools:** probation for new instances, with low daily limits on separate IPs; standard after a clean sending history; dedicated IPs as a paid tier.
- **Verified domains only:** an instance sends only from domains it has verified, with DKIM signing required.
- **Rate limits** for each instance and each mail account.
- **Reputation tracking** for each instance: bounces, feedback loops, Google Postmaster Tools and Microsoft SNDS.
- **Automatic pause** of outbound mail when bounce or complaint rates cross a threshold. Receiving, IMAP and JMAP keep working.
- **Suppression lists** for each instance, and outbound spam scoring before relay.

Instance owners see their sending status, rates and any pause reason in the console, and are notified by email and an API event when they approach a threshold or are paused. Self-hosted installs can use a single pool on the Administrator's own IPs, with reputation thresholds off by default.

## Deployments

### Self-hosted Haku

Docker Compose is the default. Edge, Compute, Worker and the opt-in Relay each build their own binary and image and run as separate containers, which Compose packages into one installable unit (with Relay enabled only when direct-to-MX delivery is used). CI publishes Edge and Compute images to GitHub Container Registry for [self-hosted Compose deployments](../deploy/docker/README.md#prebuilt-edge-and-compute). PostgreSQL holds the platform registry. On a single host, Compute holds the volume with instance databases and message objects, and Worker only reads message objects. The control plane's applications run alongside them.

```text
Mail clients → Edge → Compute → SQLite + filesystem
                      Worker ↗ (mail data through Compute)
Console / API → PostgreSQL (registry and coordination)
```

A deployment across several hosts uses a remote database backend or explicit storage placement; a shared network mount is not a substitute for safe SQLite replication. Docker Compose is the implemented deployment target. The [Deployment targets milestone](https://github.com/hotkeyemail/haku/milestone/4) tracks AWS, Cloudflare and hosted templates.

### Haku Cloud

The same services and mail engine, with provider-backed storage and on-demand execution. Cloudflare is the execution provider for Haku Cloud and never a requirement for self-hosting, and the instance databases stay provider-agnostic. A native Compute or Worker deployment remains a fallback. How Compute and Worker run on Workers is still open ([#105](https://github.com/hotkeyemail/haku/issues/105)).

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
