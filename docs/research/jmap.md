# JMAP: reusable Rust code, specs, test suites and clients

> Point-in-time evidence, not a decision. What Haku decided is in the [ADRs](../adr/), the [architecture](../architecture.md) and the [stack](../stack.md); what is still open is in the [issues](https://github.com/hotkeyemail/haku/issues).

Research date: 2026-12-04. Scope: the JMAP part of the first milestone (core, reading and organising mail, push; submission later). Constraints: `crates/core` and `crates/protocol` have no Tokio, sockets or direct I/O and build for `wasm32-unknown-unknown` ([ADR 0004](../adr/0004-portable-mail-engine-core.md)); the data model follows JMAP ([ADR 0010](../adr/0010-jmap-shaped-mail-data-model.md)); writes are atomic batches ([ADR 0008](../adr/0008-instance-database-is-the-serialization-point.md)). MIME, IMAP, SMTP and mail authentication libraries are covered in [mail-protocol-libraries.md](mail-protocol-libraries.md) and not repeated.

## Summary

| Question | Answer |
| --- | --- |
| Build or reuse | **Build** the JMAP types, envelope, back-reference resolver, patching and state strings in `crates/protocol` and `crates/core`. No library found is a good runtime base. |
| Permissive code worth reading or borrowing | `jmap-tools` 0.1.8 (JSON Pointer and patching), the `jmap-*` workspace (`jmap-types`, `jmap-server`), `jmap-client` (client side, push parsing) |
| Reference only | Everything in the current `stalwart` repository that is `AGPL-3.0-only OR LicenseRef-SEL`, including its in-tree `jmap-tools` additions, `calcard` and `sieve` |
| Test suite | `jmapio/jmap-test-suite`, pinned by commit and filtered, plus our own tests. It has **no license file** and needs `Email/import` and blob upload to seed |
| Client to prove the milestone | **aerc** (EventSource push, SRV discovery, Basic or Bearer), with **meli** as a second. Thunderbird desktop and Apple Mail cannot prove JMAP today |
| Auth for the milestone | Basic with scoped application passwords, plus Bearer-ready design; OAuth public-client profile later |

## 1. Rust code

### 1.1 Stalwart Labs organisation

Checked against the organisation's [repository list](https://github.com/orgs/stalwartlabs/repositories) and clones at the commits linked below.

| Repository | What it is for JMAP | License | State |
| --- | --- | --- | --- |
| [`stalwart`](https://github.com/stalwartlabs/stalwart/tree/a0b3c63) (v1.2.3, 2026-12-03) | Full server: `crates/jmap-proto`, `crates/jmap`, `crates/jmap-tools`, `crates/calcard`, `crates/sieve` | `AGPL-3.0-only OR LicenseRef-SEL`; some JSON files in `jmap-tools` keep `Apache-2.0 OR MIT` or `MIT` headers; some snippets and files elsewhere are SEL only | Active |
| [`jmap-tools`](https://github.com/stalwartlabs/jmap-tools/tree/2b0132b) | JSON object model, JSON Pointer query and patch | **Apache-2.0 OR MIT** | **Archived** 2026-10-26; development moved into `stalwart`; 0.1.8 is the last version published from there |
| [`jmap-client`](https://github.com/stalwartlabs/jmap-client/tree/60874d8) | Client for RFC 8620, 8621, 8887, Sieve draft; EventSource | **Apache-2.0 OR MIT** | Active: 0.4.5, 2026-11-29 |
| [`calcard`](https://github.com/stalwartlabs/calcard/tree/ef896a8) | Calendars and contacts, not needed for this milestone | standalone **Apache-2.0 OR MIT** (0.3.14); in-tree copy AGPL/SEL | Archived 2026-10-26, moved |
| [`sieve`](https://github.com/stalwartlabs/sieve/tree/f213a84) | Sieve interpreter, not needed | standalone `AGPL-3.0-only` (0.7.3); in-tree copy AGPL/SEL | Archived 2026-10-26, moved |
| [`proxy`](https://github.com/stalwartlabs/proxy) | Routing proxy for IMAP, SMTP, HTTP/JMAP and WebSocket; uses `jmap-client` ([Cargo.toml](https://github.com/stalwartlabs/proxy/blob/main/Cargo.toml)). Possible reading for Edge routing | `AGPL-3.0-only OR LicenseRef-SEL`; Tokio | Active (2026-11-21) |
| [`vandelay`](https://github.com/stalwartlabs/vandelay/tree/a987805) | Migration and backup tool with a JMAP side ([engine/src/jmap](https://github.com/stalwartlabs/vandelay/tree/a987805/crates/engine/src/jmap)); not a server library | `AGPL-3.0-only OR LicenseRef-SEL` | Active: 2.0.1 |
| [`cli`](https://github.com/stalwartlabs/cli), [`webui`](https://github.com/stalwartlabs/webui) | Administer Stalwart over JMAP with server-specific schemas | `cli` AGPL/SEL; `webui` has a `LICENSES` directory, not examined | Active |
| [`jmap-server`](https://github.com/stalwartlabs/jmap-server) | The old standalone server | `AGPL-3.0-only` | Archived; README points to `mail-server`, today's `stalwart` |
| [`imap-to-jmap`](https://github.com/stalwartlabs/imap-to-jmap) | IMAP4 to JMAP proxy | AGPL-3.0 | Archived; same pointer |
| [`jmap-test-suite`](https://github.com/stalwartlabs/jmap-test-suite) | Old fork of the Perl suite (last commit 2022-08-19) | not checked | Stale; use upstream |
| [`rfc`](https://github.com/stalwartlabs/rfc) | Stalwart's Internet-Drafts | not checked | Active |

**Learn from, do not copy** (all AGPL/SEL):

- Request parsing with limits on calls and size: [`jmap-proto/src/request/parser.rs`](https://github.com/stalwartlabs/stalwart/blob/a0b3c63/crates/jmap-proto/src/request/parser.rs).
- Result references and creation-id ordering, typed per method: [`references/`](https://github.com/stalwartlabs/stalwart/tree/a0b3c63/crates/jmap-proto/src/references) (`resolve.rs`, `eval.rs`, topological sort in `mod.rs`).
- State strings: [`types/state.rs`](https://github.com/stalwartlabs/stalwart/blob/a0b3c63/crates/jmap-proto/src/types/state.rs) has three forms: initial, exact change id, and intermediate (from, to, items already sent). [`changes/`](https://github.com/stalwartlabs/stalwart/tree/a0b3c63/crates/jmap/src/changes) does paging and `ifInState` assertion.
- Push: [`api/event_source.rs`](https://github.com/stalwartlabs/stalwart/blob/a0b3c63/crates/jmap/src/api/event_source.rs), [`services/src/state_manager`](https://github.com/stalwartlabs/stalwart/tree/a0b3c63/crates/services/src/state_manager) (Web Push, encryption, email push), [`jmap/src/websocket`](https://github.com/stalwartlabs/stalwart/tree/a0b3c63/crates/jmap/src/websocket).
- Stalwart's unit tests are referenced at a path outside the repository (`stalwart-tests`, see the end of `state.rs`) and no public repository of that name is in the organisation list.

`jmap-proto` cannot be a dependency in any case: it depends on internal `utils`, `trc`, `types` and `registry` crates ([Cargo.toml](https://github.com/stalwartlabs/stalwart/blob/a0b3c63/crates/jmap-proto/Cargo.toml)), `utils` and `trc` pull Tokio with `net`, and the wasm build fails in `mio`. The `jmap` crate adds hyper, Tokio, reqwest and the Stalwart store ([Cargo.toml](https://github.com/stalwartlabs/stalwart/blob/a0b3c63/crates/jmap/Cargo.toml)).

**`jmap-tools` 0.1.8** is the permissive piece closest to Haku's needs: a JSON value type with typed keys, `JsonPointer` with wildcard, `eval_jptr` and `patch_jptr` ([pointer/mod.rs](https://github.com/stalwartlabs/jmap-tools/blob/2b0132b/src/pointer/mod.rs)); dependencies are serde, serde_json and hashify; about 2,700 lines. Recent releases fixed pointer parsing bugs (solidus, ids containing digits, leading zeros) ([CHANGELOG](https://github.com/stalwartlabs/jmap-tools/blob/2b0132b/CHANGELOG.md)). It is unmaintained as a permissive crate; later fixes land only in the AGPL tree.

**`jmap-client`** is client-only. Useful in native integration tests. It uses reqwest, and Tokio for WebSockets ([Cargo.toml](https://github.com/stalwartlabs/jmap-client/blob/60874d8/Cargo.toml)); it does not build for wasm. 117k total downloads at research time ([crates.io](https://crates.io/crates/jmap-client)). Note that a client written by the author of one server is a weak independent check of conformance.

### 1.2 Non-Stalwart candidates

Found with a crates.io search for "jmap" and the [jmap.org software list](https://github.com/jmapio/jmap/blob/ae88831/software/software.mdown).

| Candidate | Side and coverage | Dependencies | License | Maintenance and judgement |
| --- | --- | --- | --- | --- |
| [`jmap-*` workspace](https://github.com/MarkAtwood/crate-jmap/tree/81464b8) 0.6.2: `jmap-types`, `jmap-server`, `jmap-mail-types`, `jmap-mail-server`, `jmap-mime`, `jmap-websocket`, `jmap-web-push` | Both. README claims RFC 8620, all 26 RFC 8621 methods, WebSocket and many extensions; storage behind a `Backend` trait | `jmap-types` has no async runtime; `jmap-server` needs Tokio and `http`; `jmap-mail-server` parses with `mime-tree` (on `mail-parser` 0.11, not 1.0) | MIT OR Apache-2.0 | Started 2026-04, one author, 2,721 commits, dozens of crates including speculative extensions; contribution guide welcomes AI-generated work. Low adoption. Broad but unproven |
| [`mailrs-jmap`](https://github.com/goliajp/mailrs/tree/05ed4ad/crates/jmap) 1.1.3 | Server dispatcher, a handful of methods | serde, chrono, async-trait | Apache-2.0 OR MIT | Rejected: integer-id, UID and flag shaped store trait; `sessionState` defaults to `"0"`; `Email/set` cannot create; the dispatcher routes no `/changes` method ([dispatch.rs](https://github.com/goliajp/mailrs/blob/05ed4ad/crates/jmap/src/dispatch.rs)) |
| [`io-jmap`](https://github.com/pimalaya/io-jmap/tree/7459341) 0.11.1 | Client. RFC 8620 including EventSource and PushSubscription, RFC 8621, contacts, calendars; I/O-free coroutines, `no_std` | No runtime unless a TLS feature is chosen | MIT OR Apache-2.0 | Active (one author, [AI policy](https://github.com/pimalaya/.github/blob/master/AI_POLICY.md)). Good model for sans-I/O style; useful for a wasm or native test client |
| [`kernoid-jmap`](https://github.com/kernoid/kernoid/tree/112b0ff/crates/kernoid-jmap) 0.7.0 | Server inside a suite | PostgreSQL via sqlx with Tokio | `AGPL-3.0-or-later` | Public history starts 2026-10; pre-release. Reference only |
| [`melib`](https://git.meli-email.org/meli/meli.git) | Client backend with EventSource | Mail client library | EUPL-1.2 OR GPL-3.0-or-later | Active. Shows what a real client sends |
| [`jmap`](https://crates.io/crates/jmap) 0.0.5, [`jmap-codec`](https://crates.io/crates/jmap-codec) 0.0.0 | Old or placeholder | | | Rejected |

Other languages worth reading for server behaviour: [Cyrus IMAP](https://www.cyrusimap.org/dev/developer/jmap.html) (C, BSD-style), [Apache James](https://james.apache.org/server/config-jmap.html) (Java, Apache), [iNPUTmice/jmap](https://codeberg.org/iNPUTmice/jmap) (Java, Apache, client library). None was examined here.

Observations on `jmap-server`, since it is the most tempting dependency:

- The dispatcher runs every method in `tokio::task::spawn` for panic isolation ([lib.rs](https://github.com/MarkAtwood/crate-jmap/blob/81464b8/crate-jmap-server/src/lib.rs)). It compiles for wasm, but I expect that call to panic without a Tokio runtime (not executed).
- Handler futures must be `Send` (`HandlerFuture` in the same file). JavaScript-backed futures on Workers are generally not `Send`, so a D1 backend would need workarounds (inference, not tested).
- The backend trait writes one object at a time (`create_object`, `update_object`, `destroy_object` in [backend.rs](https://github.com/MarkAtwood/crate-jmap/blob/81464b8/crate-jmap-mail-server/src/backend.rs)), with a separate `begin_set`/`commit` scope for its conditional extension ([conditional.rs](https://github.com/MarkAtwood/crate-jmap/blob/81464b8/crate-jmap-server/src/conditional.rs)). It does not obviously fit "one operation, one atomic batch".
- Worth reading: argument resolution, filter and pointer depth limits ([parse.rs](https://github.com/MarkAtwood/crate-jmap/blob/81464b8/crate-jmap-server/src/parse.rs)), `apply_patch_object` and its tests ([helpers.rs](https://github.com/MarkAtwood/crate-jmap/blob/81464b8/crate-jmap-server/src/helpers.rs)).

### 1.3 wasm32 build results

Isolated toolchain in a temporary directory outside the repository; build commands ran with a cleared environment:

```sh
export RUSTUP_HOME=<tmp>/rustup CARGO_HOME=<tmp>/cargo-home CARGO_TARGET_DIR=<tmp>/target
rustup toolchain install 1.100.1 --profile minimal -t wasm32-unknown-unknown   # rustc 1.100.1 (20ddd0171 2026-11-25)
# one throwaway crate per row, exact version pin, empty lib.rs
cargo build --target wasm32-unknown-unknown --manifest-path <probe>/Cargo.toml
cargo tree  --target wasm32-unknown-unknown -e normal --manifest-path <probe>/Cargo.toml
# Stalwart, on a copy of commit a0b3c63
cargo build --locked --target wasm32-unknown-unknown --manifest-path <copy>/Cargo.toml -p jmap-tools   # and -p jmap_proto
```

**"Builds" means it compiles. Nothing was executed in a wasm runtime.**

| Crate | Features | wasm32 | Notes |
| --- | --- | --- | --- |
| `jmap-tools` 0.1.8 | default; `rkyv` | Builds (both) | 18 crates in tree, no Tokio |
| `jmap-tools` in-tree (Stalwart) | default | Builds | AGPL/SEL |
| `jmap_proto` in-tree (Stalwart) | default | **Fails** | `mio` (Tokio `net`) |
| `jmap-client` 0.4.5 | default | **Fails** | `getrandom` 0.3 (tree has Tokio, mio, aws-lc-sys) |
| `jmap-client` 0.4.5 | no defaults; `async` only | **Fails** (both) | reqwest on wasm lacks `redirect`, `timeout`, `connect_timeout` that the code uses |
| `jmap-types`, `jmap-mail-types` 0.6.2 | default | Builds | pulls `icu_segmenter` and its data |
| `jmap-server`, `jmap-mail-server` 0.6.2 | default | Builds | **Tokio** (`rt`) in tree |
| `jmap-mime` 0.6.2, `mime-tree` 0.6.1 | default | Builds | |
| `jmap-websocket` 0.6.2 | default; `server` | Builds (both) | `server` adds Tokio |
| `jmap-web-push` 0.6.2 | default; plus `getrandom` JS backends | **Fails** (both) | first `getrandom`, then missing `reqwest::redirect` |
| `mailrs-jmap` 1.1.3 | default | Builds | `chrono` with `wasm-bindgen` |
| `io-jmap` 0.11.1 | no defaults; plus `client` | Builds (both) | no Tokio |
| `io-jmap` 0.11.1 | default (`rustls-ring`) | **Fails** | `getrandom` 0.2 via `ring`/rustls |
| `calcard` 0.3.14 | default plus `wasm` | Builds | `wasm-bindgen` |
| `sieve-rs` 0.7.3 | default | **Fails** | `errno` |

The licenses reported by `cargo tree -f '{l}'` for the building `jmap-tools`, `jmap-*` and `io-jmap` trees were permissive only (MIT, Apache-2.0, Unicode-3.0, BSD-3-Clause, 0BSD, Zlib, Unlicense, alone or combined).

## 2. Specifications for the milestone

### 2.1 What is needed

| Spec | Need in milestone | Notes |
| --- | --- | --- |
| [RFC 8620](https://www.rfc-editor.org/rfc/rfc8620) Core | Required | Session resource, request and response, method and request errors, result references (§3.7), creation ids, `/get` `/changes` `/set` `/copy` `/query` `/queryChanges`, `Core/echo`, upload and download (§6), push (§7), limits advertised in the session |
| [RFC 8621](https://www.rfc-editor.org/rfc/rfc8621) Mail | Required, minus submission | `Mailbox`, `Thread`, `Email` (including `/import`, `/parse`), `SearchSnippet`. `Identity`/`EmailSubmission` (`urn:ietf:params:jmap:submission`) and `VacationResponse` are separate capabilities: do not advertise them yet |
| EventSource, RFC 8620 §7.3 | Required | URL template with `types`, `closeafter`, `ping`; clamps must allow 30 to 300 s; event ids and `Last-Event-ID` (SHOULD) |
| PushSubscription, RFC 8620 §7.2 | Required for compliance; can follow EventSource | RFC 8621 §1.5 says Mail servers MUST support the push mechanisms of RFC 8620 §7, which defines both. Needs `https` push URLs, a verification round trip, expiry, [RFC 8291](https://www.rfc-editor.org/rfc/rfc8291) encryption when keys are given, rate and count limits (§8.6) |
| `EmailDelivery` push type, RFC 8621 §1.5 | Required | Its state changes only when a new Email is added |
| [RFC 8887](https://www.rfc-editor.org/rfc/rfc8887) WebSocket | Optional; defer | Own capability, subprotocol `jmap`, authenticated handshake, requests and push with `pushState`. None of the recommended clients needs it |
| [RFC 9749](https://www.rfc-editor.org/rfc/rfc9749) VAPID | With PushSubscription | Capability `urn:ietf:params:jmap:webpush-vapid`; key rotation changes `sessionState` and destroys old subscriptions |
| [draft-ietf-jmap-emailpush-05](https://datatracker.ietf.org/doc/draft-ietf-jmap-emailpush/) | Later, watch | Draft |
| [RFC 9698](https://www.rfc-editor.org/rfc/rfc9698) `JMAPACCESS` in IMAP | Later, cheap | Lets an IMAP client find the equivalent JMAP service. Valid only if both protocols expose the same messages |
| [RFC 9425](https://www.rfc-editor.org/rfc/rfc9425) Quotas, [RFC 9404](https://www.rfc-editor.org/rfc/rfc9404) Blobs, [RFC 9661](https://www.rfc-editor.org/rfc/rfc9661) Sieve, [RFC 9670](https://www.rfc-editor.org/rfc/rfc9670) Sharing, [RFC 9007](https://www.rfc-editor.org/rfc/rfc9007) MDN | Out of scope | |

### 2.2 Autodiscovery

- RFC 8620 §2.2: SRV `_jmap._tcp.<domain>` giving host and port, then `https://host[:port]/.well-known/jmap`, following redirects. §8.3 says servers SHOULD also make `/.well-known/jmap` on the user's mail domain work, because some clients skip SRV (Ltt.rs and meli do, see section 4).
- With shared hostnames ([architecture](../architecture.md#routing)), each customer domain needs the SRV record in the DNS setup Haku asks for. Serving `.well-known` on the bare customer domain is not possible unless the customer redirects it. Clients that only try `.well-known` then need a manually entered server URL.
- [draft-ietf-mailmaint-pacc-05](https://datatracker.ietf.org/doc/draft-ietf-mailmaint-pacc/) (authors from Apple and Beonex, 2026-12-03) defines `https://ua-auto-config.<domain>/.well-known/user-agent-configuration.json`, listing JMAP, IMAP, SMTP and others, with optional DNS digest validation. A draft; a CNAME-able host name suits shared hosting, though TLS certificates per customer domain would then be needed.

### 2.3 Authentication

- RFC 8620 does not fix a scheme. §8.2 says Basic is NOT RECOMMENDED and, if used, strongly recommends per-client app passwords. TLS 1.2 or later is mandatory (§8.1). RFC 8620 §7.2 ties push subscription lifetime to the credential: with Basic, set a bounded expiry; with OAuth, tie it to the grant.
- [draft-ietf-mailmaint-oauth-public-08](https://datatracker.ietf.org/doc/draft-ietf-mailmaint-oauth-public/) (Fastmail and Beonex authors) is an interoperable OAuth profile for native clients: protected resource metadata ([RFC 9728](https://www.rfc-editor.org/rfc/rfc9728)) with `resource_metadata` in `WWW-Authenticate`, authorization server metadata ([RFC 8414](https://www.rfc-editor.org/rfc/rfc8414)), dynamic client registration ([RFC 7591](https://www.rfc-editor.org/rfc/rfc7591)), public clients with PKCE S256 ([RFC 7636](https://www.rfc-editor.org/rfc/rfc7636)); DPoP recommended for servers. It excludes web-based clients.
- Recommendation: milestone ships Basic with generated application passwords (all candidate clients support it) and parses `Authorization` so Bearer API tokens slot in. OAuth is its own piece of work; platform auth (Better Auth) is a separate security domain per [stack.md](../stack.md).
- Browser clients served from another origin need CORS. I found no CORS requirement in RFC 8620; decide it as Edge policy.

### 2.4 Implications for the data model

- **Ids** (RFC 8620 §1.2): 1 to 255 characters from the URL-safe base64 alphabet; avoid a leading dash or digit, all digits, ids differing only in case, and `NIL`. A one-letter type prefix solves it.
- **Immutable Email properties** include `blobId`, `threadId`, `size`, `receivedAt` and the parsed headers and body structure. Only `mailboxIds` and `keywords` change. Parsed metadata can be computed once at ingestion.
- **Threads** (RFC 8621 §3): `threadId` is immutable. Merging threads means destroying Emails and re-creating them with new ids, which would also disturb IMAP mapping. Recommendation: assign at store time and never merge; the RFC allows a user to end up with two related threads. Suggested matching: shared message id and same base subject.
- **Mailbox counts**: `totalEmails`, `unreadEmails`, `totalThreads`, `unreadThreads`, with special treatment of trash for thread counts. Any Email change can change `Mailbox` state. `Mailbox/changes` should return `updatedProperties` when only counts changed, so record that distinction in the change log.
- **Blobs**: raw message and every downloadable MIME part need a `blobId`; encode message object plus part, and authorise per account on every download. Unreferenced uploads must survive at least one hour (§6) and then need cleanup, which in this milestone has no Worker.
- **Query**: `/query` needs stable sorting, declared collations, filters over headers, keywords and full text. `/queryChanges` may be declined per filter and sort (`canCalculateChanges: false`). Full-text and snippet support depend on the open search decision.
- **Session**: `sessionState` must change whenever accounts, capabilities or the VAPID key change.
- **PushSubscription is not account data**: it has no `accountId` and belongs to a credential. Decide where it lives.

### 2.5 State strings and changes on atomic-batch databases

Requirements from RFC 8620:

- `ifInState` must match or the method aborts with `stateMismatch`; `/set` reports `oldState` and `newState` (§5.3).
- Within `/set`, each object change is atomic; committing some objects and not others is allowed. Method calls run in order but other requests may interleave between them (§3.10), so **no transaction across a whole request is needed**.
- `/changes` must honour `maxChanges`, preferably by returning an intermediate state; a record must never appear created after being reported updated or destroyed (§5.2). Servers SHOULD answer for any state handed out in the last 30 days, otherwise `cannotCalculateChanges`.

D1 runs a batch as one transaction and rolls all of it back if a statement fails, and rejects `BEGIN`/`COMMIT` ([D1 database API](https://developers.cloudflare.com/d1/worker-api/d1-database/)). It allows 100 bound parameters per query, 1,000 queries per paid Worker invocation and 2 MB per row ([D1 limits](https://developers.cloudflare.com/d1/platform/limits/)).

Proposed design (my recommendation, to be prototyped with the ADR 0008 UID work):

1. One increasing modification number per mail account, shared by all types, also usable for IMAP `MODSEQ`.
2. A change log keyed by `(account, modseq, ordinal)` with type, id, kind (created, updated, destroyed) and a "counts only" flag. A type's state is its highest logged position; `EmailDelivery` advances only on additions.
3. Read the current number, compute the write, then commit one batch containing a guard that **errors** if the number moved, such as a primary key insert on `(account, modseq)`. An `UPDATE … WHERE modseq = ?` that matches no row does not fail a batch. On conflict, re-read and retry; with `ifInState`, re-check and return `stateMismatch`.
4. One batch per `/set` call where limits allow. Validate per object before writing so ordinary failures become `notCreated`/`notUpdated` rather than a failed batch. Set `maxObjectsInSet` from the worst-case statement count.
5. Read `state` and rows for `/get` and `/query` in one batch, so the state never claims more than the data returned.
6. State strings are opaque and versioned: exact `(modseq)` or intermediate `(position, ordinal)`, because one batch may log more ids than `maxChanges`.
7. Compact the log with a recorded floor; older states get `cannotCalculateChanges`. Keep at least 30 days.
8. For `/queryChanges`, start with `canCalculateChanges: false` unless a client needs it. aerc calls `Email/queryChanges` ([push.go](https://git.sr.ht/~rjarry/aerc/tree/d81c772/item/worker/jmap/push.go)), so test how it recovers or implement it for the simple sorts.

### 2.6 Fit with the architecture

- EventSource connections live on Edge; Compute publishes hints through PostgreSQL `NOTIFY` as for IMAP IDLE, and Edge reads current states through Compute. The same path serves both protocols. The event id should encode all subscribed type states.
- **Gap:** PushSubscription means the server makes outbound HTTPS requests to client-chosen URLs, with retries, encryption and SSRF protection. The milestone ships no Worker, queue or outbox ([roadmap](https://github.com/hotkeyemail/haku/blob/2cbd846/docs/roadmap.md#milestone-1-receive-mail)). Either defer PushSubscription (and state the non-compliance) or decide that Edge sends them best-effort. Push may be dropped by design (RFC 8620 §7), but verification and expiry still need durable state.
- Upload and download must stream through Compute, since Edge has no access to message objects.

## 3. Conformance test suites

| Suite | Coverage | Runs against any server? | License | State | CI fit |
| --- | --- | --- | --- | --- | --- |
| [`jmapio/jmap-test-suite`](https://github.com/jmapio/jmap-test-suite/tree/0f2c117) (TypeScript) | About 300 tests for RFC 8620 and 8621, marked required or recommended; JSON report; exit code 0/1/2 | Yes: session URL, Basic or Bearer, one or two test accounts | **No license file**; GitHub reports none | Last commit 2026-02-18. README says it was largely written by Claude Code | Best fit |
| [`fastmail/JMAP-TestSuite`](https://github.com/fastmail/JMAP-TestSuite/tree/2fa1934) (Perl) | 173 `.t` files: core, mail and many extension types | Through a server adapter that we would write ([guide](https://github.com/fastmail/JMAP-TestSuite/blob/2fa1934/docs/writing-a-server-adapter.md)) | No license reported by GitHub | Active (2026-11-14) | Second stage; heavier setup |
| [`jmap-interop`](https://github.com/MarkAtwood/crate-jmap/tree/81464b8/crate-jmap-interop) | Ignored-by-default Rust tests of that workspace's clients against an external server | Environment variables; written around Stalwart | MIT OR Apache-2.0 | Active | Possible source of ideas |

Facts that affect use of the TypeScript suite:

- Seeding uses `Mailbox/set`, blob upload and `Email/import` ([seed-data.ts](https://github.com/jmapio/jmap-test-suite/blob/0f2c117/src/setup/seed-data.ts)). Those must work before most tests mean anything. It wants an empty account (`-f` cleans it).
- Submission tests skip without a second user; identity and vacation tests skip without their capabilities. `--filter` selects tests by glob.
- Push subscription tests **create a channel on the public service smee.io** at startup ([test-runner.ts](https://github.com/jmapio/jmap-test-suite/blob/0f2c117/src/runner/test-runner.ts), [smee.ts](https://github.com/jmapio/jmap-test-suite/blob/0f2c117/src/helpers/smee.ts)) and skip if it is unreachable. In CI, block that host (I saw no option to disable it), and cover push callbacks with our own local receiver.
- The suite was not run here; there is no Haku server yet, and I did not set up another server.

Recommendation: fetch it in CI at a pinned commit without vendoring it, run it against Docker Compose, keep an explicit expected-failure list, and ask the author to add a license. Write our own tests for what it cannot judge: concurrent writes with `ifInState`, paged `/changes` invariants, tenant isolation, EventSource resume, and malformed or oversized input.

## 4. Clients that could prove the milestone

### 4.1 Thunderbird and Apple Mail

**Thunderbird desktop: no JMAP today.** The [desktop roadmap](https://roadmaps.thunderbird.net/en-US/desktop/) lists JMAP as *planned*, "a priority in 2027". [Bug 1322991](https://bugzilla.mozilla.org/show_bug.cgi?id=1322991) is still `NEW`; a comment of 2026-04-26 says Thundermail accounts use IMAP on desktop for now. The [desktop source mirror](https://github.com/thunderbird/thunderbird-desktop) at `256b5f2` has no file path containing "jmap". A third-party fork ([Kaan88/thunderbird-jmap](https://github.com/Kaan88/thunderbird-jmap)) is not Thunderbird and was not evaluated.

**Thunderbird Android: code present, not usable.** `backend/jmap` exists (Basic auth, `isPushCapable = false // FIXME`, [JmapBackend.kt](https://github.com/thunderbird/thunderbird-android/blob/8b0b850/backend/jmap/src/main/java/com/fsck/k9/backend/jmap/JmapBackend.kt)), but I found no reference to the module from any other module's code or build files beyond `settings.gradle.kts`. The [roadmap](https://roadmaps.thunderbird.net/en-US/android/) lists "JMAP Support Exploration", now planned for 2027.

**Thunderbird iOS: in development.** A JMAP package with Basic and Bearer exists ([Authorization.swift](https://github.com/thunderbird/thunderbird-ios/blob/c59ad0d/Core/Sources/JMAP/Enums/Authorization.swift)); the [roadmap](https://roadmaps.thunderbird.net/en-US/ios/) plans the complete implementation for 2027 and the README says the app is not ready for use.

**Apple Mail: no documented JMAP support.** The published release notes I fetched for [iOS 27](https://developer.apple.com/documentation/ios-ipados-release-notes/ios-ipados-27-release-notes), 27.2 and [27.3 beta 3](https://developer.apple.com/documentation/ios-ipados-release-notes/ios-ipados-27_3-release-notes), and macOS 27 and 27.3 beta 3, do not mention JMAP. **Unverified lead, not a primary source:** a third-party [post](https://x.com/itspdfu/status/2122724150137475094) says iOS 27.3 beta 2 contains flagged code for JMAP *push* for IMAP accounts, requiring OAuth, IMAP `JMAPACCESS`, and the EmailPush and VAPID capabilities. If true, it is not a JMAP mail client, but it would make RFC 9698, OAuth, PushSubscription, RFC 9749 and the emailpush draft valuable for the IMAP milestone later. Do not plan on it.

The milestone's Thunderbird and Apple Mail criterion is therefore met over IMAP only.

### 4.2 Maintained JMAP clients

| Client | Evidence and activity | Auth | Discovery | Push | Fit |
| --- | --- | --- | --- | --- | --- |
| [aerc](https://git.sr.ht/~rjarry/aerc) (Go, MIT, terminal) | [aerc-jmap(5)](https://git.sr.ht/~rjarry/aerc/tree/d81c772/item/doc/aerc-jmap.5.scd), RFC 8620/8621; 0.22.1, 2026-12-02 | Basic, or a supplied Bearer token | Session URL; account wizard uses SRV `_jmap._tcp` ([dns-srv.go](https://git.sr.ht/~rjarry/aerc/tree/d81c772/item/lib/autoconfig/dns-srv.go)) | EventSource | **Primary.** Identities are fetched when sending, so receive-only should work (read from source, untested) |
| [meli](https://git.meli-email.org/meli/meli.git) (Rust, GPL, terminal) | `melib/src/jmap`; 0.9.0; commits on 2026-12-04 | Basic, or Bearer with `use_token` | `/.well-known/jmap` on the configured URL; states SRV is unsupported ([connection.rs](https://git.meli-email.org/meli/meli/src/commit/0054c81/melib/src/jmap/connection.rs)) | EventSource | **Second.** Requires core and mail capabilities; strict parsing makes a useful check |
| [Ltt.rs](https://codeberg.org/iNPUTmice/lttrs-android) (Android, Apache) | Self-described proof of concept; release 0.4.4 (2025-04-08), last commit 2026-09-16 | Basic or Bearer | `https://<domain>/.well-known/jmap` ([WellKnownUtil](https://codeberg.org/iNPUTmice/jmap/src/branch/master/jmap-client/src/main/java/rs/ltt/jmap/client/util/WellKnownUtil.java)), or a given URL | PushSubscription with UnifiedPush or FCM; WebSocket disabled | Best touch client once PushSubscription exists; slow release pace |
| [Twake Mail](https://github.com/linagora/tmail-flutter) (Flutter, AGPL; Android, iOS, web) | Changelog 0.43.0, 2026-11-30 | Basic and OIDC | SRV `_jmap._tcp` ([dns_lookup_manager.dart](https://github.com/linagora/tmail-flutter/blob/75d524f/lib/features/login/data/network/dns_lookup/dns_lookup_manager.dart)) and URL entry | WebSocket on web ([ADR 0055](https://github.com/linagora/tmail-flutter/blob/75d524f/docs/adr/0055-web-socket-data-synchronization.md)); FCM on mobile | Built for James/TMail with vendor capabilities; compatibility with a plain server untested |
| [Himalaya](https://github.com/pimalaya/himalaya) (Rust, MIT/Apache, CLI) | v3.0.0, 2026-11-26, on `io-jmap` | Basic or Bearer ([config.sample.toml](https://github.com/pimalaya/himalaya/blob/4a408dd/config.sample.toml)) | Session URL, or host whose `.well-known` does not redirect | not verified | **Scriptable CI smoke test** |
| [JMAP Webmail](https://github.com/root-fr/jmap-webmail) (MIT, web) | Last commit 2026-09-20; built for Stalwart | Basic and Bearer | server URL plus `/.well-known/jmap` | EventSource | Possible GUI demo; generic compatibility and CORS untested |
| [Bulwark](https://github.com/bulwarkmail/webmail) (AGPL, web) | 1.22.2, 2026-12-02; "for Stalwart" | Basic, OAuth/OIDC with Stalwart scopes | `.well-known`, then SRV ([discover-mail-server.ts](https://github.com/bulwarkmail/webmail/blob/8445e89/lib/auth/discover-mail-server.ts)) | EventSource URL and PushSubscription in code | Not a neutral proof |

Also listed on [jmap.org](https://github.com/jmapio/jmap/blob/ae88831/software/software.mdown) and not examined: Parula, Mailtemi, Boogie, Mailwell, Plume, CitrusMail, mujmap, mjmap, jmap-demo-webmail. [Fastmail](https://www.fastmail.com) clients were not examined.

## 5. Recommendation

**Build vs reuse**

1. Write Haku's own JMAP layer in `crates/protocol` (envelope, errors, session, typed arguments, result references, patching, state encoding) with `serde`/`serde_json` and no async runtime. Put method semantics in `crates/core`, designed around one atomic batch per write. Reasons: the dispatcher and backend shape decide the storage design; no candidate is both proven and portable; the AGPL one that is proven is reference only.
2. For JSON Pointer and patching, either write the small subset JMAP needs or copy from `jmap-tools` 0.1.8 / `jmap-types` keeping their notices. Do not add `jmap-server` or `jmap-mail-server` as dependencies. Never copy from the current Stalwart tree.
3. Use `mail-parser` for `bodyStructure` and header forms, as already decided.
4. Allow `jmap-client` (or `io-jmap`) as a **native dev-dependency** for integration tests only.

**Order of work**

1. Session, Basic app passwords, `Core/echo`, request errors, result references.
2. Modification numbers and change log; `Mailbox`, `Email`, `Thread` get, changes, query.
3. `Mailbox/set`, `Email/set`, upload, download, `Email/import` (the suite needs them).
4. EventSource with `EmailDelivery`; SRV records.
5. `/queryChanges`, `SearchSnippet`, `/copy`, `/parse`.
6. PushSubscription with VAPID, once the delivery question in 2.6 is decided. WebSocket and OAuth later.

**Client:** declare the JMAP milestone proven when aerc, set up from SRV discovery or a session URL, shows a message received from outside through EventSource without manual refresh, and can move, flag and delete it. Check meli by hand. Add a Himalaya script to the Docker Compose end-to-end tests. Revisit Ltt.rs after PushSubscription, and Thunderbird in 2027.

**Test suite:** `jmapio/jmap-test-suite` at a pinned commit, expected-failure list, smee.io blocked, plus our own concurrency, isolation and push tests.

## 6. What remains unverified

- No wasm code was run. "Builds" says nothing about runtime panics, binary size or CPU limits on Workers.
- No client or test suite was run against any server. Client behaviour comes from source and documentation, often by searching rather than full reading.
- Whether aerc, meli or Himalaya work without `submission`, over a self-signed certificate in CI, or against a server without `/queryChanges`.
- RFC coverage of third-party libraries rests on their READMEs. Their native test suites were not run; no security audit or advisory query was done for them.
- The behaviour of `jmap-server` under Workers (spawn, `Send`) is inferred from source.
- Apple Mail's reported JMAP push work.
- The batch guard design in 2.5 on D1, Turso and local SQLite. Turso's transaction and batch semantics were not researched.
- Licensing of both test suites, beyond the absence of a license file or GitHub license metadata. This is not legal advice.
- Whether Stalwart will keep publishing anything permissive for JMAP; the archive notices state only that development moved.

## 7. Risks

| Risk | Mitigation |
| --- | --- |
| Writing JMAP ourselves is a large surface (filters, header forms, body structure, patching) | Follow the order above; lean on the conformance suite; build from the RFC text |
| AGPL/SEL code copied by accident while reading Stalwart | Do not paste from it; record the source of any borrowed permissive code |
| No mainstream JMAP client yet; the proof rests on niche clients | Two independent clients plus the suite; say so in milestone claims |
| Conformance suite is unlicensed, young, AI-written and quiet since 2026-02 | Pin, review failures against the RFC, do not vendor |
| Own tests and a server share the same reading of the RFC | Cross-check behaviour against a reference server or a second suite |
| Account-wide modification counter becomes a contention point during bulk delivery | Prototype conflict rates with the UID work; retry with backoff |
| Large `/set`, import or thread operations exceed D1 batch or parameter limits | Derive advertised limits from measured statement counts |
| Missing PushSubscription leaves the server non-compliant and poor on mobile | Decide the delivery owner early |
| Basic authentication lingers | App passwords only, revocable, rate limited; keep Bearer in the design |
| Drafts (PACC, OAuth profile, emailpush) change | Treat as optional layers; re-check before implementing |

## 8. Watching

Outside changes that could reopen a decision. Re-check them when the related work starts.

- **Apple Mail:** an unverified report of JMAP push for IMAP accounts. If confirmed, OAuth, `JMAPACCESS` and push subscriptions matter sooner ([#120](https://github.com/hotkeyemail/haku/issues/120), [#123](https://github.com/hotkeyemail/haku/issues/123), [#116](https://github.com/hotkeyemail/haku/issues/116)).
- **`jmap-test-suite`:** unlicensed and quiet since 2026-02 ([section 3](#3-conformance-test-suites)).
