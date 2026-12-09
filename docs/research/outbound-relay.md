# Outbound SMTP relay for Milestone 3: Edge vs. separate relay service

> Point-in-time evidence from December 8, 2026. The settled design uses authenticated external SMTP by default and offers a separate opt-in direct-to-MX relay. [ADR 0013](../adr/0013-external-smtp-and-opt-in-direct-relay.md)

This research considered whether a bundled outbound SMTP relay should live inside Edge (`infra/edge`) or ship separately, and whether a separate service should wrap an existing MTA or be Haku code. It assumed that self-hosted Docker Compose would ship a bundled relay by default and add external SMTP later. Worker owns the delivery queue and retries in PostgreSQL ([ADR 0005](../adr/0005-relay-pool-with-sending-controls.md), [ADR 0009](../adr/0009-postgresql-job-queue-with-instance-outbox.md)), Edge keeps no spool ([ADR 0007](../adr/0007-accept-mail-only-after-durable-storage.md)), `crates/core` and `crates/protocol` stay portable to `wasm32-unknown-unknown` ([ADR 0004](../adr/0004-portable-mail-engine-core.md)), and Haku code is `AGPL-3.0-only` ([ADR 0003](../adr/0003-agpl-with-apache-sdk.md)).

## Summary

| Question | Finding |
| --- | --- |
| Reuse Edge or separate service? | **Separate relay service** (`infra/relay`, binary `haku-relay`). Reusing Edge conflicts with [ADR 0006](../adr/0006-separate-worker-without-instance-database-access.md)'s single-purpose service rule, mixes ingress secrets and connections with untrusted outbound port 25 traffic, and blocks IP-pool isolation in Haku Cloud ([ADR 0005](../adr/0005-relay-pool-with-sending-controls.md)). |
| Existing MTA or Haku code? | **Haku code** for the bundled default relay: a small, stateless HTTP-to-SMTP forwarder built from Haku's Mail Engine crates (`crates/smtp-proto`, `hickory-resolver`, `tokio-rustls`). Existing MTAs (Postfix, Exim, OpenSMTPD, Haraka, KumoMTA) run their own spools, breaking Worker's retry, Domain-ownership, pause, and per-recipient failure-notice rules. |
| Worker-to-Relay interface | **Authenticated HTTP (`POST`)** streaming the DKIM-signed RFC 5322 message and returning synchronous per-recipient outcomes (`2xx` / `4xx` / `5xx` + diagnostic). Plain SMTP `DATA` cannot return per-recipient post-data status synchronously and forces Cloudflare Workers onto raw sockets. |
| Custom relay later | Keep `crates/delivery` behind a transport trait: default to the HTTP `haku-relay` adapter, and add an external SMTP smart-host adapter (ports 587/465, `lettre` or `mail-send`) later when self-hosters need to bypass blocked port 25. |
| Docker Compose impact | One additional stateless distroless container (`relay`) built from the same workspace stage in [`services.Dockerfile`](../../deploy/docker/services.Dockerfile), with no persistent volume, no PostgreSQL role, and no TLS certificate files required on a private Compose network. |

## 1. Ground truth in Haku today

### 1.1 Architecture and ADR baseline

Haku's [architecture](../architecture.md#services) and [glossary](../../GLOSSARY.md) already separate ingress from outbound SMTP transport:

- **Edge** (`infra/edge`) is the always-running ingress service: *"Protocol connections, TLS, routing, IMAP IDLE and JMAP push"*, with no access to Instance Databases or Message Objects ([architecture](../architecture.md#services), [GLOSSARY.md](../../GLOSSARY.md#infrastructure)).
- **Compute** (`infra/compute`) runs mail operations on demand and is the only service that opens Instance Databases ([ADR 0006](../adr/0006-separate-worker-without-instance-database-access.md)).
- **Worker** (`infra/worker`, currently an empty directory outside `Cargo.toml` workspace members) owns background Jobs, the delivery queue, retries, and sending controls ([architecture](../architecture.md#outbound-mail), [ADR 0005](../adr/0005-relay-pool-with-sending-controls.md)).
- **Relay Pool** is defined in [GLOSSARY.md](../../GLOSSARY.md#infrastructure) as *"The hosts that make the final outbound SMTP connections for Worker"*, explicitly distinct from Edge. Worker *"sends through a delivery adapter, so the mail engine does not depend on the final SMTP transport, and hands the final SMTP connection to a relay pool on hosts that allow outbound port 25 and reverse DNS"* ([architecture](../architecture.md#outbound-mail)).

The [architecture baseline](https://github.com/hotkeyemail/haku/blob/2cbd846d979e0809cf6b01446d664badd812b78c/docs/architecture.md#principles) stated *"no new service without a clear need"* and listed three services. The open question at the time was whether the relay would run in Edge or as a separate service.

### 1.2 Existing codebase and Docker Compose setup

Inspection of the current repository shows how clean Edge's ingress boundary currently is:

- **Edge listeners and callers:** [`infra/edge/src/main.rs`](../../infra/edge/src/main.rs) binds four inbound/client listeners (`HAKU_EDGE_SMTP_BIND` on `2525`, `HAKU_EDGE_IMAP_BIND` on `1143`, `HAKU_EDGE_IMAP_TLS_BIND` on `1993`, `HAKU_EDGE_JMAP_BIND` on `8080`). [`infra/edge/src/config.rs`](../../infra/edge/src/config.rs) configures only those binds, `HAKU_EDGE_JMAP_ORIGIN`, `HAKU_EDGE_HOSTNAME`, `HAKU_COMPUTE_URL`, `HAKU_EDGE_SECRET`, `HAKU_MAX_MESSAGE_SIZE`, and `HAKU_TLS_CERTIFICATE`/`HAKU_TLS_KEY`.
- **Edge dependencies and isolation:** [`infra/edge/Cargo.toml`](../../infra/edge/Cargo.toml) has no `sqlx`, no `haku-storage`, no `haku-auth`, and no DNS resolver (`hickory-resolver` is only pulled in by `mail-auth` inside [`crates/auth/Cargo.toml`](../../crates/auth/Cargo.toml), used by Compute). Edge holds no `HAKU_REGISTRY_URL`; [`deploy/docker/registry-roles.sql`](../../deploy/docker/registry-roles.sql) creates only the `compute_reader` PostgreSQL role.
- **In-tree SMTP protocol building blocks:** Haku already maintains a permissive (`Apache-2.0 OR MIT`) fork of `smtp-proto` 0.2.5 in [`crates/smtp-proto`](../../crates/smtp-proto/src/lib.rs), which already includes client-side `EhloResponse`, `Response`, `Severity`, `Category`, enhanced status codes (`esc`), and `response::parser` alongside server-side request parsing.
- **Internal service communication pattern:** [`crates/contract/src/lib.rs`](../../crates/contract/src/lib.rs) and [`infra/compute/src/delivery.rs`](../../infra/compute/src/delivery.rs) stream raw message bytes as HTTP request/response bodies with typed metadata in headers, authenticated by per-caller secrets.
- **Docker Compose packaging:** [`compose.yaml`](../../compose.yaml) runs `postgres`, `compute`, and `edge` persistently (plus one-shot `migrate`, `registry-roles`, `seed`). [`deploy/docker/services.Dockerfile`](../../deploy/docker/services.Dockerfile) compiles `haku-edge` and `haku-compute` in a single Rust build stage and copies each binary into its own `gcr.io/distroless/cc-debian13:nonroot` image.

## 2. Protocol and deployment facts (primary sources)

### 2.1 What direct-to-MX outbound SMTP delivery requires

An internet-delivering outbound relay cannot reuse a smart-host submission client unchanged:

1. **DNS MX lookup and fallback ([RFC 5321 §5.1](https://www.rfc-editor.org/rfc/rfc5321#section-5.1)):** For each recipient domain, the sender must query DNS `MX` records and try exchanges in ascending preference order. Only if the `MX` query succeeds with an empty answer (NO-DATA) may it fall back to `A`/`AAAA` (implicit MX preference 0). If `MX` records exist, it must not fall back to `A`/`AAAA`; `NXDOMAIN` is a permanent failure; DNS timeouts or `SERVFAIL` are temporary failures.
2. **SMTP client session ([RFC 5321 §4.1.1.1](https://www.rfc-editor.org/rfc/rfc5321#section-4.1.1.1), [§4.5.2](https://www.rfc-editor.org/rfc/rfc5321#section-4.5.2), [RFC 3207](https://www.rfc-editor.org/rfc/rfc3207)):** The relay identifies itself with `EHLO <domain>` matching its forward-confirmed reverse DNS (`PTR` -> `A`/`AAAA`), upgrades with opportunistic `STARTTLS` when advertised, checks `SIZE` / `8BITMIME` / `SMTPUTF8` extensions, applies `DATA` transparency dot-stuffing on every line including the first, and parses single- or multi-line replies and enhanced status codes ([RFC 3463](https://www.rfc-editor.org/rfc/rfc3463)).
3. **Per-recipient failure tracking vs. SMTP `DATA` semantics:** Under RFC 5321, a receiving MX can reject one recipient at `RCPT TO` (`550 5.1.1`) while accepting another (`250 2.1.5`), and then return a single reply code after `DATA` (`CRLF.CRLF`) for all accepted recipients. When a message targets multiple domains (or needs per-recipient tracking per the [Milestone 3](https://github.com/hotkeyemail/haku/milestone/3)), grouping attempts per destination domain and returning structured per-recipient results over HTTP preserves exact per-recipient status without generating out-of-band bounce loops.
4. **Submission vs. relay separation ([RFC 6409](https://www.rfc-editor.org/rfc/rfc6409), [RFC 8621 §7](https://www.rfc-editor.org/rfc/rfc8621#section-7)):** Clients submit mail to Edge/Compute via authenticated SMTP submission (ports 587/465) or JMAP `EmailSubmission`, where Haku enforces sender identity, creates the Message Object, and enqueues a delivery Job. Only the final MX hop uses outbound port 25.

### 2.2 Cloud and deliverability constraints

- **Cloudflare Workers blocks port 25:** Cloudflare Workers' [`connect()` TCP sockets documentation](https://developers.cloudflare.com/workers/runtime-apis/tcp-sockets/) states explicitly: *"Connections to port 25 are prohibited... Workers cannot create outbound connections on port 25."* Outbound `fetch()` calls wait on network I/O without consuming Workers CPU time ([Cloudflare Workers Limits](https://developers.cloudflare.com/workers/platform/limits/)), though intermediate proxies or Cron/Queue execution windows impose practical request timeouts.
- **IaaS port 25 and PTR rules:** Google Cloud Compute Engine blocks outbound TCP port 25 to external destinations upstream of VPC firewall rules ([Google Cloud Compute Engine sending mail docs](https://cloud.google.com/compute/docs/tutorials/sending-mail)). AWS EC2 throttles/blocks outbound port 25 by default and requires a root-account support request ([AWS EC2 Email Limitations](https://aws.amazon.com/support/eds/email-limitations)) plus an Elastic IP with matching forward `A` and reverse `PTR` records (`modify-address-attribute`).
- **Receiver requirements:** Major inbox providers enforce sender DNS and authentication hygiene: Google's [Email sender guidelines](https://support.google.com/a/answer/81126) require valid forward and reverse DNS (`PTR`), TLS transmission, and SPF or DKIM for all senders (both SPF and DKIM plus DMARC for >5,000 messages/day); Microsoft enforces SPF, DKIM, and DMARC alignment for high-volume Outlook senders ([Microsoft high-volume sender update](https://techcommunity.microsoft.com/blog/microsoftdefenderforoffice365blog/strengthening-email-ecosystem-outlook%E2%80%99s-new-requirements-for-high-volume-senders/4399730)).

## 3. Comparison: Edge reuse vs. separate relay service

### 3.1 Boundaries

- **Reusing Edge:** Turns Edge into a bidirectional system with two unrelated trust boundaries:
  1. Untrusted public clients and remote MTAs -> Edge (SMTP/IMAP/JMAP) -> Compute (`HAKU_EDGE_SECRET`).
  2. Internal Worker -> Edge (internal HTTP or SMTP relay listener) -> remote internet MX servers on port 25.
  Edge would gain a new internal listener (since its existing ports `25`/`143`/`993`/`8080` are publicly reachable or reverse-proxied), a DNS resolver for MX records, outbound TLS client configuration, and outbound `EHLO`/IP settings unrelated to `HAKU_EDGE_JMAP_ORIGIN` or inbound TLS server certificates.
- **Separate relay service (`infra/relay`):** Keeps Edge strictly ingress-only. Worker calls `infra/relay` over an authenticated HTTP contract (`crates/contract`, e.g., `HAKU_RELAY_URL` + `HAKU_RELAY_SECRET`). `infra/relay` has **zero** access to Compute, PostgreSQL, Instance Databases, Message Storage, or DKIM private keys: Compute or Worker constructs and DKIM-signs the message (or passes the signed byte stream) and `infra/relay` performs only MX lookup and port 25 SMTP transmission.
  - *Note on DKIM signing boundary:* As recorded in [mail-protocol-libraries.md](mail-protocol-libraries.md#d-spf-dkim-dmarc-verification), `mail-auth`'s `rust-crypto` backend (needed for `wasm32`) uses `rsa` 0.9, which carries [RUSTSEC-2023-0071](https://rustsec.org/advisories/RUSTSEC-2023-0071.html) (Marvin timing attack on private keys), whereas native `aws-lc-rs` does not. Keeping DKIM signing inside Compute (or native Worker) with `aws-lc-rs`—or revisiting signing placement in a dedicated prototype if Compute/Worker runs on Workers—still leaves `infra/relay` completely free of per-Instance key material.

### 3.2 Queue and retry ownership

Milestone 3's [Milestone 3](https://github.com/hotkeyemail/haku/milestone/3) specifies behaviors that **require Worker + PostgreSQL to retain complete ownership of every retry**:

1. *"Track delivery for each recipient. Retry temporary failures for the affected recipients."*
2. *"Deliver a failure notice to the sender's Mail Account for permanent rejections and exhausted retries."*
3. *"Check Domain ownership before each delivery attempt. If the sending Instance lost ownership, stop delivery and notify the sender's Mail Account."*
4. *"Keep a Message Object while a delivery Job needs it, including during retries."*

If either Edge or a separate relay kept a disk queue, Worker would lose control on retry: a downstream spool would keep retrying after Domain ownership moved, after an Instance was paused for bounce/complaint thresholds ([ADR 0005](../adr/0005-relay-pool-with-sending-controls.md)), or while Worker believed delivery had finished and freed the Message Object. Therefore, **the bundled relay must be stateless and synchronous per delivery attempt**, whether hosted in Edge or separately. Once stateless, reusing Edge saves no queue code—all retry scheduling lives in `crates/jobs` and `infra/worker` either way—while a separate HTTP-to-SMTP `infra/relay` cleanly returns a per-recipient result map so Worker updates PostgreSQL state atomically.

### 3.3 Isolation

| Isolation axis | Reusing Edge | Separate `infra/relay` |
| --- | --- | --- |
| **Credentials and secrets** | Process holding `HAKU_EDGE_SECRET` (Compute access across all Instances) and `HAKU_TLS_KEY` (inbound/client TLS identity) also talks to arbitrary untrusted remote MX servers and arbitrary DNS responses. | `infra/relay` holds only `HAKU_RELAY_SECRET` (or mTLS client trust) to verify Worker callers. Compromise of the relay yields zero access to Compute, PostgreSQL, Instance Databases, Message Storage, or Edge's TLS keys. |
| **Resource and socket failure domain** | Slow/tarpitted outbound port 25 connections (RFC 5321 §4.5.3.2 allows multi-minute command/data waits) and outbound DNS stalls share file descriptors, Tokio tasks, and memory limits with long-lived IMAP IDLE, JMAP EventSource, and inbound MX sessions. | Outbound socket limits, connection pools, per-destination concurrency caps, and DNS timeouts are tuned and bounded independently without risking dropped client IDLE/EventSource connections. |
| **IP reputation and pools ([ADR 0005](../adr/0005-relay-pool-with-sending-controls.md))** | In Haku Cloud, probation/standard/dedicated outbound IPs would either share hosts/IPs with inbound MX/IMAP/JMAP Edge (risking blocklist/throttle blast radius on Edge) or force deploying `haku-edge` in stripped relay-only mode. | Each Relay Pool in Haku Cloud deploys `haku-relay` on its own IP/host pool (probation, standard, dedicated) with independent FCrDNS `PTR` records; Edge IPs never send untrusted tenant outbound mail. |

### 3.4 Default self-hosted Docker Compose setup

In Milestone 3, Docker Compose already adds `worker` ([ADR 0006](../adr/0006-separate-worker-without-instance-database-access.md)). Comparing the two Compose topologies:

- **With Edge reuse:** 4 persistent containers (`postgres`, `compute`, `edge`, `worker`). Edge must expose an internal-only HTTP/SMTP relay port on the Compose network (`8082`) separate from its published ports (`25`, `143`, `993`, `8080`), plus new relay-specific environment variables in Edge's `Config` (including `HAKU_RELAY_SECRET` distinct from `HAKU_EDGE_SECRET`).
- **With separate `infra/relay`:** 5 persistent containers (`postgres`, `compute`, `edge`, `worker`, `relay`). Because `deploy/docker/services.Dockerfile` builds workspace binaries in a single Rust stage onto `gcr.io/distroless/cc-debian13:nonroot`, adding `relay` adds negligible image-build overhead, **zero** new volumes (stateless), **zero** PostgreSQL roles, and **zero** TLS certificate mounts on a private Compose network. On a single self-hosted VPS, `edge` and `relay` still share the host's public IP for outbound/inbound traffic, which is expected for single-host self-hosting ([ADR 0005](../adr/0005-relay-pool-with-sending-controls.md): *"a single pool on the operator's own IPs"*), while preserving process and secret isolation and identical container topology to Haku Cloud.

### 3.5 Self-hosted Haku vs. Haku Cloud, and custom relays later

Haku's [architecture](../architecture.md#principles) commits to *"One mail engine for every deployment. Self-hosted Haku and Haku Cloud run the same code, and provider-specific code stays at the boundaries."*

- **Parity between Self-hosted and Cloud:** With `infra/relay`, self-hosted Worker calls `http://relay:8082` and Haku Cloud Worker (on Cloudflare Workers) calls `https://<pool-relay-endpoint>` through the **same** HTTP delivery adapter in `crates/delivery`. Only the base URL, TLS/auth transport, and pool selection differ at the boundary. If Milestone 3 instead put the relay in Edge, Haku Cloud would immediately diverge—either overloading inbound Edge servers with probation outbound IPs or running Edge in a split-personality "relay-only" mode.
- **Custom operator-configured relay later ([#92](https://github.com/hotkeyemail/haku/issues/92)):** Many self-hosters run on residential connections, GCP, or un-approved EC2 instances where outbound port 25 is blocked. Supporting an operator-configured external relay (smart host on port 587/465 with SMTP `AUTH`, e.g., SES, Postmark, or an ISP relay) plugs cleanly into `crates/delivery` as an alternative delivery adapter selected by configuration—without altering Edge, Worker's PostgreSQL queue, or `infra/relay`. Note that in this external-relay mode, handing the message to a third-party smart host delegates downstream MX retries to that relay, because SMTP submission returns a single outcome at handoff.

## 4. ADR and architecture conflicts

| Document | Finding |
| --- | --- |
| **[ADR 0006](../adr/0006-separate-worker-without-instance-database-access.md)** | **Conflicts with reusing Edge.** ADR 0006 rejected a single binary with `serve` and `jobs` roles because the service *"would mean two things, with mixed settings and secrets, several role combinations to test and a boundary that wiring could bypass."* Putting outbound relay into Edge creates that exact dual-role anti-pattern (especially if Haku Cloud would later run Edge in "relay-only" mode). |
| **[ADR 0005](../adr/0005-relay-pool-with-sending-controls.md)** | **Conflicts with Edge reuse in Cloud and with spooled MTAs.** Requires Worker to own the delivery queue and retries, and Haku Cloud to isolate probation, standard, and dedicated IP pools on port-25/rDNS hosts. Reusing Edge couples those pools to Edge unless split later; using a spooled third-party MTA removes retry and pause control from Worker. |
| **[ADR 0007](../adr/0007-accept-mail-only-after-durable-storage.md) & [ADR 0009](../adr/0009-postgresql-job-queue-with-instance-outbox.md)** | **Conflict with any spooled relay (including third-party MTAs).** ADR 0007 rejects operating and recovering a second spool on Edge; ADR 0009 makes the PostgreSQL queue the single source of truth for Jobs. A spooled relay duplicates queue state and risks split-brain retries or orphaned Message Objects. |
| **[Architecture](../architecture.md#principles)** | **Minor tension with adding `infra/relay`:** states *"no new service without a clear need"* and describes `infra` as holding *"the three services"*. However, Relay Pool is **already** a named separate component in [GLOSSARY.md](../../GLOSSARY.md#infrastructure), [architecture](../architecture.md#outbound-mail), and [ADR 0005](../adr/0005-relay-pool-with-sending-controls.md), and the isolation/port-25/IP-pool requirements provide the clear need. Accepting `infra/relay` requires updating `architecture.md`'s service table and layout diagram (and [CONTRIBUTING.md](../../CONTRIBUTING.md#commits) scopes if `relay` is a workspace). |
| **[ADR 0004](../adr/0004-portable-mail-engine-core.md)** | **Compatible with `infra/relay`:** any sans-I/O outbound SMTP client state machine built on `crates/smtp-proto` stays portable in `crates/protocol` (`wasm32-unknown-unknown`), while Tokio sockets, `tokio-rustls`, and `hickory-resolver` live in `crates/delivery` (native feature/target) and `infra/relay`. Worker's HTTP relay client stays portable to Workers `fetch()`. |
| **[ADR 0003](../adr/0003-agpl-with-apache-sdk.md)** | **Constrains bundled crates and containers:** Rust workspace dependencies must pass [`deny.toml`](../../deny.toml) (`AGPL-3.0-only`-compatible permissive/AGPL licenses). Using an existing non-Haku MTA over the network as a separate container avoids binary linking, though license friction still arises if Haku bundles/modifies GPLv2-only or IPL/EPL code closely, and operational/architectural conflicts disqualify existing MTAs anyway. |

## 5. Separate service: existing MTA vs. Haku code

### 5.1 Existing open-source MTAs and relays

| Candidate (source) | License | Queue / interface | Assessment for Haku's default bundled relay |
| --- | --- | --- | --- |
| **Postfix** ([`postfix.org`](https://www.postfix.org/OVERVIEW.html), [`LICENSE`](https://www.postfix.org/LICENSE)) | IPL 1.0 / EPL 2.0 (v3.3+) | Disk queues (`incoming`/`active`/`deferred`/`bounce`); SMTP ingestion only. | **Poor fit.** Owns its own retry/bounce spool (`defer`/`bounce`); SMTP `DATA` cannot return per-recipient post-data status synchronously; requires Postfix config/master.cf management and separate non-Rust operational surface; IPL 1.0 / EPL 1.0 are GPL-incompatible per [FSF](https://www.gnu.org/licenses/license-list.en.html). |
| **Exim** ([`exim.org`](https://www.exim.org/)) | GPL-2.0-or-later | Disk spool (`spool_directory`); SMTP ingestion only. | **Poor fit.** Same dual-spool and SMTP-only limitations as Postfix; GPLv2 is incompatible with AGPLv3 for combined code ([FSF](https://www.gnu.org/licenses/license-list.en.html)). |
| **OpenSMTPD** ([`opensmtpd.org`](https://www.opensmtpd.org/)) | ISC | Local mail queue managed by `smtpctl`; SMTP ingestion only. | **Poor fit.** Permissive license, but still a traditional queued SMTP daemon requiring `smtpd.conf` templating and providing no synchronous per-recipient HTTP API. |
| **Haraka** ([`haraka.github.io`](https://haraka.github.io/)) | MIT | Disk queue (`queue/deliver`) for outbound MX delivery; Node.js plugin architecture. | **Poor fit.** Adds Node.js runtime to Rust/Bun stack and uses disk queueing for MX outbound delivery (`queue/smtp_forward` is smart-host only). |
| **KumoMTA** ([`docs.kumomta.com`](https://docs.kumomta.com/)) | Apache-2.0 | RocksDB persistent spool + Lua policy engine; HTTP injection (`/api/inject/v1`) and SMTP. | **Overkill & wrong ownership.** Rust + HTTP API are attractive, but KumoMTA is designed around its own RocksDB spool and Lua traffic shaping, and its docs specify a 4-CPU / 8 GB RAM baseline—far too heavy for a default self-hosted Compose sidecar and incompatible with Worker owning retries. |
| **Stalwart (`crates/smtp` / `proxy`)** ([`stalwartlabs/proxy`](https://github.com/stalwartlabs/proxy)) | `AGPL-3.0-only OR LicenseRef-SEL` | `proxy` is an inbound/submission migration proxy, not an outbound MX relay; `crates/smtp` is a full spooled MTA. | **Rejected.** `proxy` does not solve outbound MX delivery; `stalwart` server contains proprietary `LicenseRef-SEL` snippets ([mail-protocol-libraries.md](mail-protocol-libraries.md#reusing-whole-servers)). |

### 5.2 Haku-written stateless relay (`infra/relay`) and Rust crates

Building `infra/relay` in Haku's workspace avoids every dual-spool and impedance-mismatch problem while reusing crates already present or vetted in the repository:

- **SMTP framing and reply parsing:** [`crates/smtp-proto`](../../crates/smtp-proto/src/lib.rs) (`Apache-2.0 OR MIT`) is already in the workspace and provides `EhloResponse` parsing, `Response` / enhanced status code parsing, and `Request` definitions; the outbound client state machine (command generation, response framing, dot-stuffing) is small and testable sans-I/O in `crates/protocol`.
- **What `lettre` and `mail-send` actually cover:** Per [`lettre::transport::smtp`](https://docs.rs/lettre/latest/lettre/transport/smtp/) (`MIT`) and [`mail-send`](https://github.com/stalwartlabs/mail-send) (`Apache-2.0 OR MIT`), **neither library performs DNS MX lookups**—both are SMTP submission/relay clients targeting a single configured host. Either can assist with single-host smart-host submission later (for operator-configured external relays on ports 587/465), or even drive individual TCP+STARTTLS transactions once Haku resolves MX hosts, though building directly on `crates/smtp-proto` + `tokio-rustls` avoids pulling a second SMTP stack (`lettre` also adds dependencies and failed wasm default-feature checks in [mail-protocol-libraries.md](mail-protocol-libraries.md#how-wasm-builds-were-checked)).
- **DNS MX resolution:** `hickory-resolver` (`MIT OR Apache-2.0`, [crates.io](https://crates.io/crates/hickory-resolver)) is already pulled into the workspace via `mail-auth` in [`crates/auth`](../../crates/auth/Cargo.toml) (no new third-party dependency family) and directly supports `RecordType::MX` and `A`/`AAAA` fallback queries per RFC 5321 §5.1.
- **TLS:** `tokio-rustls` with `aws-lc-rs` is already in [`Cargo.toml`](../../Cargo.toml) and used by Edge for `STARTTLS` server connections; `infra/relay` uses the client side (`TlsConnector`) for opportunistic `STARTTLS` against remote MX servers.

## 6. Recommendation

**Ship a separate, stateless, Haku-written relay service (`infra/relay`, binary `haku-relay`) in Milestone 3, rather than reusing Edge or bundling an existing third-party MTA.**

Concrete shape implied by the evidence:

1. **Contract (`crates/contract`):** Define an internal authenticated HTTP endpoint on `haku-relay` (Worker -> Relay) that accepts the envelope (`MAIL FROM`, target domain, recipient list), `EHLO`/identity parameters if multi-pool, and the streamed DKIM-signed RFC 5322 message bytes, and returns a synchronous JSON response with per-recipient outcomes (`Delivered`, `TemporaryFailure` with SMTP code / enhanced status code / diagnostic, `PermanentFailure` with SMTP code / enhanced status code / diagnostic).
2. **Protocol and I/O split (`ADR 0004`):** Place the sans-I/O outbound SMTP client state machine (building on `crates/smtp-proto`) in `crates/protocol`; place the `Delivery` trait, the HTTP `haku-relay` client adapter (portable via `reqwest` / Workers `fetch`), and the native MX-resolving SMTP transport (`hickory-resolver` + `tokio-rustls`) in `crates/delivery`; keep `infra/relay` as a thin Tokio/Axum service binary reading typed startup configuration.
3. **Worker ownership preserved (`ADR 0005`, `ADR 0006`, `ADR 0009`):** Worker groups delivery attempts per destination domain, verifies Domain ownership and Instance pause/rate-limit state before each attempt, enforces retry backoff and delivery windows in PostgreSQL, retains Message Objects until all recipients conclude, and delivers failure notices directly to the sender's Mail Account.
4. **Docker Compose & Cloud parity:** Add `relay` as a distroless container in [`compose.yaml`](../../compose.yaml) and [`services.Dockerfile`](../../deploy/docker/services.Dockerfile) alongside `worker`, listening only on the private Compose network (`HAKU_RELAY_URL` / `HAKU_RELAY_SECRET`). In Haku Cloud, the same `haku-relay` image deploys onto port-25/FCrDNS-enabled hosts per IP pool (probation, standard, dedicated) while Edge remains strictly ingress-only.
5. **External SMTP in the original proposal:** Add a second `crates/delivery` adapter for operator-configured external SMTP submission relays (ports 587/465, `STARTTLS`/`SMTPS`, `AUTH`, via `mail-send` or `lettre`) for self-hosters behind blocked port 25. [#92](https://github.com/hotkeyemail/haku/issues/92) tracks the external SMTP adapter under the settled design.

## 7. What remains unverified

- **Remote MX TLS certificate policy:** Opportunistic `STARTTLS` (RFC 3207) against real-world MX servers often encounters expired, self-signed, or hostname-mismatched certificates, and servers may drop connections after `STARTTLS`; exact TLS verification vs. plaintext fallback policy (and later MTA-STS / DANE) was not designed or tested here.
- **Outbound connection/timeout bounds under Cloudflare Workers:** While Cloudflare Workers allows unlimited wall-clock duration on HTTP-triggered `fetch()` subrequests, Cron/Queue consumers cap at 15 minutes and intermediate gateways may enforce idle timeouts; per-request domain/MX timeout budgets between Cloudflare Workers and `haku-relay` need prototyping.
- **DKIM signing location in Haku Cloud:** `mail-auth` 0.17's `rust-crypto` feature carries `RUSTSEC-2023-0071` on RSA signing ([mail-protocol-libraries.md](mail-protocol-libraries.md#d-spf-dkim-dmarc-verification)). Whether Haku Cloud signs messages in native Compute, native Worker, Ed25519 keys, or an isolated signer was not evaluated here, though keeping signing upstream of `infra/relay` guarantees `infra/relay` holds no Instance keys.
- **Binary size and memory footprint:** `infra/relay` was not prototyped or benchmarked; actual distroless image size and RSS alongside `edge`, `compute`, and `worker` in Compose are inferred from `haku-edge` and `haku-compute`.
