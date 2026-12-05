# haku. / roadmap

**What comes next, and every decision left for later.**

---

## Purpose

This document is the one place where deferred work and open decisions are tracked. Every "later", "to validate" and "not decided yet" in Haku's documents lives here, under the milestone that has to settle it. Other documents link here instead of keeping their own lists.

How the system behaves today is in the [architecture](architecture.md), the technologies in the [stack](stack.md), and the reasoning behind decisions in the [ADRs](adr/). When an item is settled, delete it here and record the outcome in the document it belongs to, in the same pull request.

## Order

Build the mail engine and the self-hosted experience first, establish reliable isolation and email delivery, then bring the same experience to managed on-demand infrastructure.

## Milestone 1: receive mail

Receive mail end to end: SMTP in, stored in an instance, read over IMAP with IDLE and over JMAP in real mail clients.

- Ships Edge and Compute only. Worker, the queue and the outbox arrive with sending.
- Until the control plane exists, a seed script creates instances and domains in the platform registry, and creates mail accounts through the internal Compute API with its own secret, so routing and lookups use the production path from day one.
- JMAP covers the core protocol, reading and organising mail, blob upload, `Email/import` and EventSource push. Message submission and push subscriptions arrive with sending.
- SPF, DKIM and DMARC are checked in Compute, through `crates/auth`, and recorded in a message header. Edge passes along the sender's IP address and SMTP details, and DNS lookups have a short timeout; a DNS failure is recorded rather than delaying acceptance. Nothing is rejected or spam-filtered on those results.
- Backup and restore are out of scope.

**Done** means Thunderbird and Apple Mail can set up a seeded mail account over IMAP, receive a message from an outside provider and show it through IDLE without a manual refresh; aerc, with meli as a second check, does the same over JMAP. CI runs automated end-to-end tests against Docker Compose, including a Himalaya script and `jmap-test-suite` pinned to a commit with a list of expected failures. CI blocks the outside service its push tests call. Sending comes later, so the clients' outgoing server setup may need a documented workaround.

Open while building it:

- [x] Edge's local routing cache, so it keeps accepting mail during a short PostgreSQL outage ([architecture](architecture.md#routing)).
- [ ] Something that sends Edge `SIGHUP` after a routing change (a new or removed mail account or domain), so Edge refreshes its routing cache before the 1 minute freshness window ends.
- [ ] Health checks for Edge and Compute in Docker Compose, so the seed waits for a ready Compute instead of retrying, and published images so self-hosters need not build them ([Compose setup](../deploy/docker/README.md)).
- [ ] TLS on the JMAP listener through Edge's shared certificate set once the listener exists ([architecture](architecture.md#routing)).
- [ ] TLS on the IMAP listener, implicit and `STARTTLS`, with `LOGINDISABLED` until a connection is protected. Until then Edge serves IMAP in plain text and must listen on a private address ([architecture](architecture.md#imap-access)).
- [ ] Message flags, so `\Seen` and the other system flags are stored and `STORE` works. Until then every message is reported unseen and `PERMANENTFLAGS` is empty.
- [ ] New messages in a selected mailbox: `NOOP` and IDLE report messages delivered after `SELECT` ([architecture](architecture.md#imap-idle)). Until then a client sees them only when it selects the mailbox again.
- [ ] Failed IMAP login limits in Edge by client address and by mail account ([architecture](architecture.md#imap-access)).
- [ ] `SEARCH` and `UID SEARCH` over metadata and headers ([architecture](architecture.md#imap-access)).
- [ ] Stored `ENVELOPE` and `BODYSTRUCTURE`, so listing a mailbox does not read every message object. Until then Edge fetches and parses each message the listing asks about.
- [x] CORS policy on Edge for JMAP clients served from another origin ([ADR 0012](adr/0012-jmap-cors-allows-any-origin.md)).
- [ ] Keywords on messages. Until they are stored, every Email has no keywords and Mailbox unread counts equal the totals.
- [ ] JMAP reads beyond the first slice: the Email `headers` and `header:` properties, the `text`, `from`, `to`, `cc`, `bcc`, `body`, `header` and keyword filter conditions, `/queryChanges`, and `Email/get` or `Thread/get` without `ids`, which answer `requestTooLarge` today.
- [ ] Enforcing `maxConcurrentRequests` and `maxConcurrentUpload`, which the session advertises.
- [ ] The cost of checking a Basic credential on every JMAP request, since Argon2 runs each time; and failed-login limits for JMAP like those for IMAP ([architecture](architecture.md#imap-access)).
- [ ] Serving the upload and EventSource URLs the session already advertises.
- [ ] The `Received` trace header Edge prepends to each message (RFC 5321 section 4.4).
- [ ] A retry whose `Authentication-Results` header differs from the earlier attempt's stores a new message object for the recipients it adds. The delivery fingerprint covers the message as received, so it should then also pick the earlier attempt's object; the same holds once each attempt carries its own trace header.
- [ ] A DNS cache shared across messages for the SPF, DKIM and DMARC checks; today each message queries afresh, bounded by a 2 second timeout per query and 5 seconds per message.
- [ ] Removing `Authentication-Results` headers a sender forged with Haku's own `authserv-id` (RFC 8601 section 5).
- [ ] ARC verification and the `iprev` check, if filtering or forwarding needs them.
- [ ] Memory use of IMAP responses for large messages, since the encoder works on in-memory values ([library research](research/mail-protocol-libraries.md)).
- [ ] IMAP extensions beyond IMAP4rev1 and IDLE: only those Thunderbird and Apple Mail prove to need ([architecture](architecture.md#imap-access)).
- [ ] The documented workaround for the clients' outgoing server while Haku cannot send.
- [ ] The pinned `jmap-test-suite` commit and its list of expected failures. The suite has no license, so it is pinned, not vendored ([JMAP research](research/jmap.md)).

## Before real users

No deployment is offered to real users until these are done.

- [ ] Backup and restore of an instance, its database and message objects, with a tested restore ([stack](stack.md#operations)).
- [ ] Acting on SPF, DKIM and DMARC results: rejection and spam filtering.
- [ ] Release tooling, version numbers, changelogs and issue templates.
- [ ] Make `hotkeyemail/haku` public once Milestone 1 works end to end, then protect `main`: changes only through pull requests with passing checks ([contributing](../CONTRIBUTING.md#branches)). Until then the repository is private, and the free plan gives private repositories no branch protection.

## Milestone 2: sending

- [ ] Worker, the PostgreSQL job queue and the instance outbox ship ([architecture](architecture.md#background-work)), with the sending controls ([architecture](architecture.md#outbound-mail)).
- [ ] JMAP submission (`Identity`, `EmailSubmission`) and push subscriptions. Until push subscriptions ship, Haku does not fully comply with RFC 8621. Decide whether Worker sends them or Edge sends them best-effort, and add VAPID (RFC 9749) with them ([JMAP research](research/jmap.md)).
- [ ] Worker's cleanup of expired uploads and of message objects no mail account refers to ([architecture](architecture.md#instance-data)).
- [ ] Trimming the change log, and how far back a client can resynchronize incrementally ([ADR 0011](adr/0011-one-change-counter-per-mail-account.md)).
- [ ] The outbound SMTP library for the relay: `lettre`, `mail-send` or `smtp-proto`; `mail-builder` once Haku composes messages ([library research](research/mail-protocol-libraries.md)).
- [ ] Relay hosting provider, and the exact bounce and complaint thresholds ([ADR 0005](adr/0005-relay-pool-with-sending-controls.md)).

## Haku Cloud

- [ ] Run the engine in a WebAssembly runtime and on Workers; `crates/core` and `crates/protocol` are only compile-checked ([ADR 0004](adr/0004-portable-mail-engine-core.md)).
- [ ] Validate the D1 and Turso adapters: per-instance database access, transaction semantics, latency, limits and migrations ([ADR 0002](adr/0002-provider-agnostic-instance-metadata.md)).
- [ ] UID allocation and the change counter guard under concurrency on D1 and Turso, including Turso's transaction behavior and conflict rates during bulk delivery. Settled for SQLite ([architecture](architecture.md#instance-data), [ADR 0008](adr/0008-instance-database-is-the-serialization-point.md), [ADR 0011](adr/0011-one-change-counter-per-mail-account.md)).
- [ ] Workers entry points, database access, triggers and PostgreSQL connectivity, chosen through prototypes ([architecture](architecture.md#haku-cloud)).
- [ ] Deployment topology and operational cost ([architecture](architecture.md#haku-cloud)).
- [ ] Which DNS resolver Haku Cloud uses, since its operator can see sender domains.
- [ ] The message size limit checked against managed platform limits ([architecture](architecture.md#inbound-mail)).
- [ ] Confirm Cloudflare R2 for message objects ([stack](stack.md#at-a-glance)).
- [ ] A managed queue instead of PostgreSQL, only if measurements show PostgreSQL is not enough ([ADR 0009](adr/0009-postgresql-job-queue-with-instance-outbox.md)).

## When the need appears

Not tied to a milestone. Each one starts when a user, a client or a measurement asks for it.

### Mail access

- [ ] Custom hostnames for each domain, and built-in ACME ([architecture](architecture.md#routing)).
- [ ] Bearer tokens, OAuth (the `draft-ietf-mailmaint-oauth-public` profile) and app-specific passwords ([architecture](architecture.md#jmap-access), [JMAP research](research/jmap.md)).
- [ ] Full-text body search, which needs its own design ([architecture](architecture.md#imap-access)).
- [ ] `CONDSTORE`, marked unfinished in the IMAP codec ([library research](research/mail-protocol-libraries.md)).
- [ ] JMAP over WebSocket (RFC 8887), `JMAPACCESS` (RFC 9698) and the EmailPush draft ([JMAP research](research/jmap.md)).
- [ ] Failed-login limits shared between Edges, once there is more than one ([architecture](architecture.md#imap-access)).
- [ ] Attachment extraction and indexing ([architecture](architecture.md#storage)).
- [ ] Bulk and marketing mail, as a separate product ([ADR 0005](adr/0005-relay-pool-with-sending-controls.md)).

### Product

- [ ] Public API contracts and CLI distribution.
- [ ] The TypeScript client for the internal Compute API, generated from OpenAPI ([architecture](architecture.md#communication-between-services)).
- [ ] Rules for the console's local interface state ([TypeScript](typescript.md#server-state-lives-in-tanstack-query)).

### Self-hosting

- [ ] Storage placement for multi-host self-hosted deployments ([architecture](architecture.md#self-hosted-haku)).

### Project and tooling

- [ ] Supported protocol extensions and interoperability requirements, in one protocol document ([architecture](architecture.md#protocols)).
- [ ] Required approvals and `CODEOWNERS` once there is a second maintainer ([contributing](../CONTRIBUTING.md#review-and-merging)).
- [ ] Exact pins on Effect's HttpApi and SQL modules and Drizzle 1.0, relaxed once they are stable ([stack](stack.md#control-plane)).
- [ ] Turborepo, only if build orchestration becomes useful.
- [ ] Dependabot or Renovate ([stack](stack.md#operations)).
- [ ] Each library the stack marks Candidate: maintenance, license, protocol coverage and target compatibility reviewed before adoption ([stack](stack.md#purpose)).

## Watching

Outside changes that could reopen a decision.

- Apple Mail: an unverified report of JMAP push for IMAP accounts, which would make OAuth, `JMAPACCESS` and push subscriptions matter sooner ([JMAP research](research/jmap.md)).
- `smtp-proto`: Stalwart moved it in-tree under AGPL, so the permissive crate may stop receiving fixes ([library research](research/mail-protocol-libraries.md)).
- `jmap-test-suite`: unlicensed and quiet since 2026-02 ([JMAP research](research/jmap.md)).

---

**haku.** · Open source. Isolated by design. On demand.
