# haku. / architecture

**How email moves through Haku, without losing any of it.**

---

## Purpose

This document records how Haku's services behave and work together. Terms are defined in the [glossary](../GLOSSARY.md), the product concept in the [README](../README.md), technology choices in the [stack](stack.md), and the reasoning behind hard-to-reverse decisions in the [ADRs](adr/).

## Services

| Service | Does | Instance databases | Message objects |
| --- | --- | --- | --- |
| Edge | Protocol connections, TLS, routing | No access | No direct access |
| Compute | Authentication, mailbox operations, ingestion | The only service that opens them | Reads and writes |
| Worker | Delivery, retries, maintenance | Through Compute | Reads directly |

Job handlers and retry rules live in `crates/jobs`; `infra/worker` only takes jobs from the queue and runs them ([ADR 0006](adr/0006-separate-worker-without-instance-database-access.md)).

## Communication between services

- Edge and Worker call Compute over internal HTTP with typed request and response contracts. Raw message data is streamed, not wrapped in JSON.
- The contract is defined once, as Rust types in `crates/contract`. The TypeScript client for the control plane is later generated from an OpenAPI document derived from them.
- The control plane changes instance data, such as creating a mail account, through the same internal Compute API.
- Each calling service authenticates with its own secret, sent over TLS whenever the call leaves a private network. Compute limits each caller to the operations it needs.
- The instance is resolved from trusted routing and identity context.

## Routing

Edge keeps a local cache of which domains and addresses belong to which instance, so it keeps accepting mail and IMAP logins during a short PostgreSQL outage. Routing changes, such as a domain moving to another instance, refresh the cache explicitly, and entries expire after a short time as a fallback. While PostgreSQL is unreachable, Edge uses expired entries for up to one hour and then answers with temporary errors.

Every instance in a deployment uses shared hostnames for MX, IMAP and SMTP, with one certificate set. Custom hostnames for each domain come later. Edge loads certificate files provided by the operator and reloads them when they change; built-in ACME comes later.

## Inbound mail

- Edge rejects unknown recipients and never relays mail for outsiders.
- Edge rejects messages over 25 MB by default. The limit is configurable for each deployment, and must be checked against managed platform limits.
- Edge replies `250 OK` only after Compute has durably stored the message object and its metadata. Otherwise it replies with a temporary `4xx` so the sender retries. Edge keeps no spool ([ADR 0007](adr/0007-accept-mail-only-after-durable-storage.md)).
- If storing succeeds for only some recipients, Edge replies `4xx`. On the retry, Compute recognises recipients that already have the message and does not deliver a second copy. It matches on the recipient and a hash of the message that ignores headers added on each attempt, within a limited time window.

## Instance data

- Mail metadata follows the JMAP model: a message has a stable ID, belongs to a thread and can be in several mailboxes, with IMAP UIDs kept for each ([ADR 0010](adr/0010-jmap-shaped-mail-data-model.md)).
- Files uploaded through JMAP go into the instance's message storage and expire after 24 hours if nothing refers to them. Cleanup arrives with Worker.
- Recipients of one message in the same instance share one stored message object, never shared across instances. An object is deleted only when no mail account refers to it; cleanup arrives with Worker.
- Each mail account has one change counter and a change log, written in the same atomic batch as every change, with a guard that fails the batch if the counter moved. JMAP state strings, IMAP modification sequences, IDLE and push all derive from it ([ADR 0011](adr/0011-one-change-counter-per-mail-account.md)).
- Writes are ordered by the instance database alone, through atomic conditional writes with retries on conflict ([ADR 0008](adr/0008-instance-database-is-the-serialization-point.md)).
- Migrations are plain SQL in `crates/storage`. Compute applies them the first time it touches an out-of-date instance, so they must be safe to run concurrently.
- The PostgreSQL schema and migrations, including the job queue, are owned by Drizzle. Rust services only query it.

## JMAP access

Edge handles HTTPS, login and push connections, and passes each JMAP request whole to Compute, which executes it. JMAP parsing lives in the portable `crates/protocol`; the JMAP layer is built in this repository.

- Clients sign in with HTTP Basic, using the same mail account credentials as IMAP and SMTP. Bearer tokens can be added later; OAuth and app-specific passwords come later.
- Clients discover the server through `/.well-known/jmap` on the deployment's shared hostname.
- Push uses EventSource, held by Edge. Push subscriptions, where the server calls a URL the client registered, arrive with Worker; until then Haku does not fully comply with RFC 8621, and this is documented.

## IMAP access

- IMAP `SEARCH` and JMAP `Email/query` search metadata and headers with plain SQL. Full-text body search needs its own design.
- The baseline is IMAP4rev1 with IDLE, plus only the extensions real clients turn out to need.
- Change numbers (modification sequences) come from the mail account's change counter, so `CONDSTORE` can be added without a schema change.
- Edge limits failed logins by client address and by mail account. In-memory limits are enough while there is a single Edge.

## IMAP IDLE

After committing a change, Compute publishes a hint through PostgreSQL `NOTIFY`. Edge listens, reads the instance's change history through Compute, and also checks periodically in case a hint was lost. Persisted change history is authoritative.

## Background work

The PostgreSQL queue is the source of truth for jobs, self-hosted and managed ([ADR 0009](adr/0009-postgresql-job-queue-with-instance-outbox.md)).

1. Compute flags the instance in PostgreSQL. The flag carries a version number, so clearing it cannot erase a newer one.
2. Compute makes the change and records the needed work in the instance's outbox, in one atomic write.
3. The outbox record is copied to the queue until that succeeds, and the flag is cleared.
4. On-demand Worker is woken by a call after queuing. A scheduled check covers anything missed and opens only flagged instances.

A leftover flag is harmless. Operations that create jobs fail while PostgreSQL is down.

Jobs hold references only, never message contents. A job is claimed for a limited time and becomes available again if its owner dies. Handlers must be safe to repeat where possible, job formats stay backward compatible, and concurrency is limited for each instance.

## First milestone

Receive mail end to end: SMTP in, stored in an instance, read over IMAP with IDLE and over JMAP in real mail clients.

- Ships Edge and Compute only. Worker, the queue and the outbox arrive with sending.
- A seed script creates instances and domains in the platform registry, and creates mail accounts through the internal Compute API with its own secret.
- JMAP covers the core protocol, reading and organising mail, blob upload, `Email/import` and EventSource push. Message submission and push subscriptions arrive with sending.
- SPF, DKIM and DMARC are checked in Compute, through `crates/auth`, and recorded in a message header. Edge passes along the sender's IP address and SMTP details, and DNS lookups have a short timeout; a DNS failure is recorded rather than delaying acceptance. Nothing is rejected or spam-filtered on those results, so the deployment is not offered to real users yet.
- Backup and restore are out of scope. No deployment is offered to real users until restoring an instance, its database and message objects, has been tested.
- Done means Thunderbird and Apple Mail can set up a seeded mail account over IMAP, receive a message from an outside provider and show it through IDLE without a manual refresh; aerc, with meli as a second check, does the same over JMAP. CI runs automated end-to-end tests against Docker Compose, including a Himalaya script and `jmap-test-suite` pinned to a commit with a list of expected failures. CI blocks the outside service its push tests call. Sending comes later, so the clients' outgoing server setup may need a documented workaround.

## To validate

- [ ] Which DNS resolver Haku Cloud uses, since its operator can see sender domains.
- [ ] UID allocation and the change counter guard under concurrency on SQLite, D1 and Turso, including Turso's transaction behaviour.

---

**haku.** · Open source. Isolated by design. On demand.
