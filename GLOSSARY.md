# Haku

Haku is an email infrastructure platform: organizations create isolated email environments and manage domains, mail accounts and mail inside them.

## Platform

**Organization**:
The top-level owner of **Instances**, to which **Users** belong.
_Avoid_: Team, workspace, tenant

**User**:
A person who signs in to the console, API or CLI on behalf of an **Organization**.
_Avoid_: Member, account

**Instance**:
An independent email environment owned by an **Organization**, with its own **Domains**, **Mail Accounts**, settings and isolated data.
_Avoid_: Server, tenant, environment

**Control Plane**:
The console, management API, CLI and SDK, through which **Users** manage **Organizations**, **Instances**, **Domains** and **Mail Accounts**.
_Avoid_: Product layer, management layer, dashboard

**Platform Registry**:
The PostgreSQL database that holds **Organizations**, **Instances**, their routing and the job queue.
_Avoid_: Platform metadata, control database

**Haku Cloud**:
The managed deployment of Haku, operated by the Haku project.
_Avoid_: SaaS, hosted Haku

**Self-hosted Haku**:
A deployment of Haku run by an **Administrator** on their own infrastructure, with the same **Mail Engine** as **Haku Cloud**.
_Avoid_: On-premise, native deployment

**Administrator**:
The **User** who administers a **Self-hosted Haku** deployment, across all its **Organizations**.
_Avoid_: Operator, superuser, root

**Transactional Email**:
Email the **Control Plane** sends to **Users**, such as sign-in links, over an SMTP server the deployment configures. It never passes through the **Relay Pool**.
_Avoid_: Notification email, system mail

## Mail

**Domain**:
An internet domain connected to and verified for one **Instance**, under which **Mail Accounts** have addresses.

**Mail Account**:
An email address with credentials that a mail client or application uses to send and receive over JMAP, IMAP and SMTP, belonging to one **Instance**.
_Avoid_: Account, user, mailbox

**Message**:
A single email held by a **Mail Account**, which keeps one identity while it is in one or more **Mailboxes**.

**Submission**:
An accepted request by a **Mail Account** to send an email to one or more envelope recipients.

**Delivery Adapter**:
The native interface **Worker** calls to hand off a prepared **Message** batch and obtain an outcome for each recipient.

**Claim**:
One **Worker**'s time-limited right to work on a Job, numbered so that a takeover fences whoever held it before.
_Avoid_: Lease, lock

**Handoff Permission**:
**Worker**'s authorization to release the bytes that can complete delivery after confirming **Domain** ownership and durably recording the recipients that might receive the **Message**.

**Delivery outcome**:
Where one envelope recipient of a **Submission** stands, one of a closed set that keeps confirmed failure apart from delivery that may have happened.
_Avoid_: Delivery status (except JMAP's `deliveryStatus`), bounce state

**Submission status**:
The **Delivery outcome** and last diagnostic of each envelope recipient of a **Submission**, in versions that **Worker** reports and **Compute** applies.
_Avoid_: Delivery status (except JMAP's `deliveryStatus`)

**Failure notice**:
The report **Compute** stores in the submitting **Mail Account**'s INBOX for a recipient **Haku** stopped trying without confirming acceptance.
_Avoid_: Bounce, DSN, NDR

**Retry window**:
The time after a **Submission** is accepted during which **Worker** can start another delivery attempt.
_Avoid_: TTL, queue lifetime

**Sending Connection**:
A named way for **Worker** to hand off outbound mail, either through an external SMTP provider or through **Relay**, declared in deployment configuration.
_Avoid_: Smart host, transport, provider config

**Sending Activation**:
The record of which **Sending Connection** a **Domain**'s owning **Instance** proved through a passing **Test Send**. It ends when the **Instance** loses the **Domain**.
_Avoid_: Active config, current relay

**Sending readiness**:
Whether a **Domain**'s **Sending Activation** can accept **Submissions** now, as **Worker** last verified its current generation against the loaded **Sending Connection**. It is `ready`, or `not_ready` with the reason.
_Avoid_: Health, activation status

**Test Send**:
An **Administrator**'s check that a **Sending Connection** can hand off a **Message** from a **Mail Account** on a **Domain** to one explicit recipient. It is not a **Submission**.
_Avoid_: Test Submission, probe

**DKIM selector**:
A named DKIM key of a **Domain**, published at `<selector>._domainkey.<domain>`, moving through pending, active, retiring, revoked and removed.
_Avoid_: DKIM key, DKIM record, key pair

**Key-encryption key**:
The deployment secret that seals each stored DKIM private key in its **Instance Database**.
_Avoid_: Master key, signing key, DKIM secret

**Thread**:
The **Messages** of one **Mail Account** that belong to the same conversation.
_Avoid_: Conversation

**Mailbox**:
A named collection of **Messages** inside a **Mail Account**, such as INBOX or Sent.
_Avoid_: Folder, inbox (except for INBOX itself)

## Infrastructure

**Mail Engine**:
The shared Rust code in `crates/` that **Edge**, **Compute**, **Worker** and **Relay** are built from.
_Avoid_: Mail server, backend

**Edge**:
The always-running service that holds protocol connections and routes each request to its **Instance**.
_Avoid_: Gateway, ingress, proxy

**Compute**:
The service that runs mail operations on demand and is the only one that opens **Instance Databases**.
_Avoid_: Engine, backend, API server

**Worker**:
The service that runs **Jobs**: outgoing delivery, retries and maintenance.
_Avoid_: Queue runner, background service

**Relay**:
The opt-in service in **Self-hosted Haku** that receives prepared mail from **Worker** and makes the SMTP connection to the destination mail server.

**Destination Policy**:
The rules **Relay** applies to a destination domain's MX and address records to choose the public addresses it may connect to, or to report why none is usable.
_Avoid_: Routing rules, MX logic

**Static Route**:
An **Administrator**'s configured host and port for one destination domain, which **Relay** uses instead of MX lookup and the public-address check.
_Avoid_: Override, route table

**Instance Database**:
The SQLite-compatible database that holds one **Instance**'s **Mail Accounts**, **Mailboxes**, **Message** metadata and change history.
_Avoid_: Mail metadata store, tenant database

**Message Storage**:
Where an **Instance** keeps its **Message Objects**: a filesystem or S3-compatible bucket.
_Avoid_: Blob store, object store

**Message Object**:
The raw stored bytes of one email. Copies within one **Instance** can refer to the same **Message Object**.
_Avoid_: Blob (except in JMAP), raw message file

**Delivery Fingerprint**:
A hash of a received message that ignores the trace header fields added on each delivery attempt, used to recognise a sender's retry.
_Avoid_: Dedupe key, message hash

**Change Counter**:
The number in each **Mail Account** that every change increments, from which JMAP states, IMAP modification sequences and push notifications derive.
_Avoid_: Version, revision, modseq (except in IMAP)

**Job**:
A unit of background work held in the queue in the **Platform Registry**, referring to data without containing it.
_Avoid_: Task, event

**Outbox**:
The table in an **Instance Database** that records the **Jobs** a change needs, written in the same atomic write as the change.
_Avoid_: Pending jobs, event log

**Relay Pool**:
The hosts that make the final outbound SMTP connections for **Worker**.
_Avoid_: Mail transfer agent, smart host

**Request ID**:
The ID **Edge** gives each call it makes to **Compute**, which **Compute** logs so one request can be followed across both services.

**Event name**:
The stable dot-delimited name in the `event` field of an operational log line, such as `job.claimed`.
_Avoid_: Log message, event (for a **Job**)
