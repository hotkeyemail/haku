# haku. / architecture

**How email moves through Haku, without losing any of it.**

---

## Purpose

This document records how Haku's services behave and work together. It describes the system as designed now. Terms are defined in the [glossary](../GLOSSARY.md), the product concept in the [README](../README.md), technology choices in the [stack](stack.md), the reasoning behind hard-to-reverse decisions in the [ADRs](adr/), and milestones and open decisions in the [roadmap](roadmap.md).

## Services

| Service | Does | Instance databases | Message objects |
| --- | --- | --- | --- |
| Edge | Protocol connections, TLS, routing | No access | No direct access |
| Compute | Authentication, mailbox operations, ingestion | The only service that opens them | Reads and writes |
| Worker | Delivery, retries, maintenance | Through Compute | Reads directly |

Job handlers and retry rules live in `crates/jobs`; `infra/worker` only takes jobs from the queue and runs them ([ADR 0006](adr/0006-separate-worker-without-instance-database-access.md)).

## Communication between services

- Edge and Worker call Compute over internal HTTP with typed request and response contracts. Raw message data is streamed, not wrapped in JSON.
- The contract is defined once, as Rust types in `crates/contract`. The control plane will call it through a TypeScript client generated from an OpenAPI document derived from them ([roadmap](roadmap.md#product)).
- The control plane changes instance data, such as creating a mail account, through the same internal Compute API.
- Each calling service authenticates with its own secret, sent over TLS whenever the call leaves a private network. Compute limits each caller to the operations it needs.
- The instance is resolved from trusted routing and identity context.

## Domains

A domain is verified by at most one instance across the whole platform. Verification is proven through DNS, and when another instance proves ownership of an already verified domain, the domain moves to that instance and the previous one loses it.

## Routing

Edge keeps a local cache of which domains and addresses belong to which instance, so it keeps accepting mail and IMAP logins during a short PostgreSQL outage. Routing changes, such as a domain moving to another instance, refresh the cache explicitly, and entries expire after a short time as a fallback. While PostgreSQL is unreachable, Edge uses expired entries for up to one hour and then answers with temporary errors.

Every instance in a deployment uses shared hostnames for MX, IMAP and SMTP, with one certificate set. Edge loads certificate files provided by the operator and reloads them when they change. Custom hostnames for each domain and built-in ACME are on the [roadmap](roadmap.md#mail-access).

## Inbound mail

- Edge rejects unknown recipients and never relays mail for outsiders.
- Edge rejects messages over 25 MB by default. The limit is configurable for each deployment, and must be checked against managed platform limits.
- Edge replies `250 OK` only after Compute has durably stored the message object and its metadata. Otherwise it replies with a temporary `4xx` so the sender retries. Edge keeps no spool ([ADR 0007](adr/0007-accept-mail-only-after-durable-storage.md)).
- If storing succeeds for only some recipients, Edge replies `4xx`. On the retry, Compute recognises recipients that already have the message and does not deliver a second copy. It matches on the recipient and a hash of the message that ignores headers added on each attempt, within a limited time window.

## Instance data

- Mail metadata follows the JMAP model: a message has a stable ID, belongs to a thread and can be in several mailboxes, with IMAP UIDs kept for each ([ADR 0010](adr/0010-jmap-shaped-mail-data-model.md)).
- Files uploaded through JMAP go into the instance's message storage and expire after 24 hours if nothing refers to them. Worker removes them.
- Recipients of one message in the same instance share one stored message object, never shared across instances. An object is deleted, by Worker, only when no mail account refers to it.
- Each mail account has one change counter and a change log, written in the same atomic batch as every change, with a guard that fails the batch if the counter moved. JMAP state strings, IMAP modification sequences, IDLE and push all derive from it ([ADR 0011](adr/0011-one-change-counter-per-mail-account.md)).
- Writes are ordered by the instance database alone, through atomic conditional writes with retries on conflict ([ADR 0008](adr/0008-instance-database-is-the-serialization-point.md)).
- Migrations are plain SQL in `crates/storage`. Compute applies them the first time it touches an out-of-date instance, so they must be safe to run concurrently.
- The PostgreSQL schema and migrations, including the job queue, are owned by Drizzle. Rust services only query it.

## JMAP access

Edge handles HTTPS, login and push connections, and passes each JMAP request whole to Compute, which executes it. JMAP parsing lives in the portable `crates/protocol`; the JMAP layer is built in this repository.

- Clients sign in with HTTP Basic, using the same mail account credentials as IMAP and SMTP. Other sign-in methods are on the [roadmap](roadmap.md#mail-access).
- Clients discover the server through `/.well-known/jmap` on the deployment's shared hostname.
- Push uses EventSource, held by Edge. Push subscriptions, where the server calls a URL the client registered, are not supported until sending ships ([roadmap](roadmap.md#milestone-2-sending)), so until then Haku does not fully comply with RFC 8621, and this is documented.

## IMAP access

- IMAP `SEARCH` and JMAP `Email/query` search metadata and headers with plain SQL. Full-text body search is on the [roadmap](roadmap.md#mail-access).
- The baseline is IMAP4rev1 with IDLE, plus only the extensions real clients turn out to need.
- Change numbers (modification sequences) come from the mail account's change counter, so `CONDSTORE` can be added without a schema change.
- Edge limits failed logins by client address and by mail account. The limits are kept in memory, which is enough while there is a single Edge.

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

## Outbound mail

Worker owns the delivery queue, retries and sending controls, and hands the final SMTP connection to a relay pool on hosts that allow outbound port 25 and reverse DNS ([ADR 0005](adr/0005-relay-pool-with-sending-controls.md)). In Haku Cloud, Worker applies these controls before mail reaches the relay:

- **IP pools:** probation for new instances, with low daily limits on separate IPs; standard after a clean sending history; dedicated IPs as a paid tier.
- **Verified domains only:** an instance sends only from domains it has verified, with DKIM signing required.
- **Rate limits** for each instance and each mail account.
- **Reputation tracking** for each instance: bounces, feedback loops, Google Postmaster Tools and Microsoft SNDS.
- **Automatic pause** of outbound mail when bounce or complaint rates cross a threshold. Receiving, IMAP and JMAP keep working.
- **Suppression lists** for each instance, and outbound spam scoring before relay.

Instance owners see their sending status, rates and any pause reason in the console, and are notified by email and an API event when they approach a threshold or are paused. Self-hosted installs run the same controls with a single pool on the operator's own IPs, with the thresholds off by default.

---

**haku.** · Open source. Isolated by design. On demand.
