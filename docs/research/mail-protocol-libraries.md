# Mail protocol libraries for the Rust mail engine

> Point-in-time evidence, not a decision. What Haku decided is in the [ADRs](../adr/), the [architecture](../architecture.md) and the [stack](../stack.md); what is still open is in the [issues](https://github.com/hotkeyemail/haku/issues).

Research date: 2026-12-04. Scope: IMAP server protocol, SMTP server protocol, MIME / RFC 5322, SPF/DKIM/DMARC. Constraint: `crates/core` and `crates/protocol` have no Tokio, sockets or direct I/O and build for `wasm32-unknown-unknown` ([ADR 0004](../adr/0004-portable-mail-engine-core.md)).

## Summary

| Area | Recommendation | License | In `core` / `protocol`? |
| --- | --- | --- | --- |
| IMAP | `imap-types` + `imap-codec` 2.0 alpha, `imap-next` without default features | MIT OR Apache-2.0 | Yes (compiles for wasm) |
| SMTP server | `smtp-proto` 0.2.5, with our own session state machine | Apache-2.0 OR MIT | Yes |
| MIME parsing | `mail-parser` 1.0 | Apache-2.0 OR MIT | Yes |
| Composition | `mail-builder` 2.0, `default-features = false` | Apache-2.0 OR MIT | Yes, but pulls `wasm-bindgen` on wasm |
| SPF/DKIM/DMARC | `mail-auth` 0.17 | Apache-2.0 OR MIT | **No**: always compiles in a DNS client |

No library found provides a ready-made, portable IMAP or SMTP *server*. Mailbox semantics, session state and storage mapping are Haku code in every option.

`mail-parser` 1.0.4 requires **Rust 1.98**; the Rust 1.89 installed on the research machine refuses to build it.

## How wasm builds were checked

One throwaway crate per candidate or feature set, in a temporary directory outside the repository, each with an exact version pin and an empty `lib.rs`. An isolated toolchain was installed there, leaving the user's toolchain untouched:

```sh
export RUSTUP_HOME=<tmp>/rustup CARGO_HOME=<tmp>/cargo-home
rustup toolchain install stable --profile minimal -t wasm32-unknown-unknown --no-self-update
# rustc 1.100.1 (20ddd0171 2026-11-25), cargo 1.100.1, host aarch64-apple-darwin
cargo build --target wasm32-unknown-unknown                       # in each crate
cargo tree --target wasm32-unknown-unknown -e normal              # dependency check
```

**"Builds" below means it compiles. Nothing was executed in a wasm runtime or in Cloudflare Workers.**

| Crate and version | Features | wasm32 build | Notes from the dependency tree or error |
| --- | --- | --- | --- |
| `imap-types` 2.0.0-alpha.8 | default | Builds | |
| `imap-codec` 2.0.0-alpha.10 | default | Builds | |
| `imap-codec` 2.0.0-alpha.10 | `starttls`, all `ext_*` | Builds | |
| `imap-codec` 1.0.0 | default | Builds | |
| `imap-next` 0.3.4 | default (`stream`) | **Fails** | `mio` (Tokio, rustls) |
| `imap-next` 0.3.4 | `default-features = false` | Builds | no Tokio; resolved `imap-codec` alpha.10 |
| `imap-proto` 0.17.0 | default | Builds | |
| `mailrs-imap-proto` 2.0.1 | default | Builds | no dependencies |
| `mailrs-imap-codec` 1.1.0 | default | Builds | depends on Tokio (codec traits) |
| `smtp-proto` 0.2.5 | default | Builds | 3 crates in tree, including the probe |
| `smtp-codec` 0.2.0 | default | Builds | |
| `mailrs-smtp-proto` 1.2.0 | default | Builds | |
| `mailin` 0.6.5 | default | Builds | |
| `mail-parser` 1.0.4 | default; `full_encoding` + `serde` | Builds (both) | |
| `mail-builder` 2.0.1 | default (`gethostname`) | **Fails** | `errno` via `rustix` via `gethostname` |
| `mail-builder` 2.0.1 | `default-features = false` | Builds | adds `web-time`, `wasm-bindgen` |
| `mailparse` 0.19.0 | default | Builds | |
| `eml-codec` 0.4.2 | default | **Fails** | `getrandom` 0.3 |
| `eml-codec` 0.4.2 | plus `getrandom/wasm_js` and `RUSTFLAGS='--cfg getrandom_backend="wasm_js"'` | Builds | needs `wasm-bindgen` |
| `mail-auth` 0.17.0 | default (`aws-lc-rs`, hickory) | **Fails** | `mio` (Tokio) |
| `mail-auth` 0.17.0 | `aws-lc-rs` only | **Fails** | `mio` (Tokio) |
| `mail-auth` 0.17.0 | none; `rust-crypto` only | **Fails** | `compile_error!`: a DNS backend is required |
| `mail-auth` 0.17.0 | `rust-crypto`, `dns-doh`, `arc` | Builds | `reqwest`, `wasm-bindgen`, `web-time`, `rsa`; no Tokio |
| `mail-send` 0.7.0 | default | **Fails** | `mio` (Tokio) |
| `lettre` 0.11.25 | default | **Fails** | `hostname`, `socket2` (also `native-tls`/`openssl` in tree) |
| `lettre` 0.11.25 | `default-features = false`, with or without `builder` | Builds | message building only |
| `cfdkim` 0.3.0 | default; plus `getrandom/js` | **Fails** (both) | `getrandom`, then `mio` (Tokio) |
| `viadkim` 0.2.0 | default | **Fails** | `getrandom` 0.2 |
| `viadkim` 0.2.0 | plus `getrandom/js` | Builds | still depends on Tokio |
| `viaspf` 0.6.0 | default | Builds | depends on Tokio |

The recommended set also builds together for wasm32: `mail-parser` (`full_encoding`), `mail-builder` (no default features), `smtp-proto`, `imap-codec` (`ext_condstore_qresync`, `ext_id`, `ext_namespace`) and `mail-auth` (`rust-crypto`, `dns-doh`). A native build of `mail-auth` default features with `mail-parser`, `mail-builder`, `smtp-proto`, `imap-codec` and `imap-next` (no default features) also succeeds.

## (a) IMAP server-side protocol

Baseline specs: IMAP4rev1 is [RFC 3501](https://www.rfc-editor.org/rfc/rfc3501), IDLE is [RFC 2177](https://www.rfc-editor.org/rfc/rfc2177), CONDSTORE is [RFC 7162](https://www.rfc-editor.org/rfc/rfc7162). IMAP4rev2 is [RFC 9051](https://www.rfc-editor.org/rfc/rfc9051) and is outside the milestone.

### imap-types and imap-codec

- **Covers:** types, parser and serializer for both directions. There are codecs for greetings, client commands, `AUTHENTICATE` data, server responses and IDLE `DONE` ([codec.rs](https://docs.rs/crate/imap-codec/2.0.0-alpha.10/source/src/codec.rs)). The README states the complete IMAP4rev1 formal syntax is implemented, parsing is streaming, and the library is fuzzed ([repository](https://github.com/duesee/imap-codec)).
- **Literals:** the command decoder stops with `LiteralFound { tag, length, mode }`, so the server decides whether to accept, including `LITERAL+`/`LITERAL-` ([decode.rs](https://docs.rs/crate/imap-codec/2.0.0-alpha.10/source/src/codec/decode.rs)). A `Fragmentizer` splits input into messages with a maximum size and lets a server discard a bad command without losing framing ([README](https://github.com/duesee/imap-codec), [fragmentizer.rs](https://docs.rs/crate/imap-codec/2.0.0-alpha.10/source/src/fragmentizer.rs)).
- **Extensions listed as supported:** non-synchronizing literals (RFC 2088/7888), MOVE, UNSELECT, SASL-IR, COMPRESS, ENABLE, IDLE, QUOTA, UIDPLUS, BINARY, SORT/THREAD. Behind features marked **"Unfinished"**: CONDSTORE/QRESYNC, ID, LIST-EXTENDED, login and mailbox referrals, METADATA ([imap-types lib.rs](https://docs.rs/crate/imap-types/2.0.0-alpha.8/source/src/lib.rs)). `ext_namespace`, `ext_status_size`, `ext_utf8` and `ext_within` features also exist ([Cargo.toml](https://docs.rs/crate/imap-codec/2.0.0-alpha.10/source/Cargo.toml)).
- **Observed gaps** (local native test, with `ext_id`, `ext_namespace`, `ext_condstore_qresync`, `ext_list_extended`, `ext_status_size`): `ID NIL`, `NAMESPACE`, `IDLE`, `ENABLE CONDSTORE`, `SELECT INBOX (CONDSTORE)`, `UID EXPUNGE`, `APPEND` with `{3+}` and `STATUS` parse. `LIST (SPECIAL-USE) "" "*"`, `LIST "" "*" RETURN (SPECIAL-USE)` and `XLIST` fail. No reference to `ext_list_extended` was found in the `imap-codec` sources.
- **Does not cover:** session state, command execution, mailbox semantics.
- **Portability:** `imap-codec` is `no_std` + `alloc` and `forbid(unsafe_code)` ([lib.rs](https://docs.rs/crate/imap-codec/2.0.0-alpha.10/source/src/lib.rs)). MSRV 1.85. No Tokio.
- **License:** MIT OR Apache-2.0.
- **Maintenance:** 2.0.0-alpha.10 / types alpha.8 released 2026-11-02 ([crates.io](https://crates.io/crates/imap-codec)); commits in November 2026, including a breaking change on 2026-11-14 ([commits](https://github.com/duesee/imap-codec/commits/main)). The last stable release is 1.0.0 (2023-08-22). Largely one maintainer ([contributors](https://github.com/duesee/imap-codec/graphs/contributors)).
- **Advisory:** `imap-types` depends on `chrono`, listed as unmaintained in [RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543.html) (2026-09-14, informational).

### imap-next

- **Covers:** a thin sans-I/O layer for literal handling, `AUTHENTICATE` and IDLE, with both client and server ([README](https://github.com/duesee/imap-next)). The server emits `CommandReceived`, `IdleCommandReceived`, `IdleDoneReceived` and authentication events, offers `idle_accept`/`idle_reject`, and limits literal size (default 25 MiB) and command size ([server.rs](https://docs.rs/crate/imap-next/0.3.4/source/src/server.rs)).
- **Does not cover:** IMAP session state, mailbox behavior.
- **Portability:** the default `stream` feature adds Tokio and tokio-rustls; without it neither is present ([Cargo.toml](https://docs.rs/crate/imap-next/0.3.4/source/Cargo.toml)). It enables `imap-codec/quirk_crlf_relaxed`, while its own `Options::crlf_relaxed` defaults to `false`.
- **License:** MIT OR Apache-2.0.
- **Maintenance:** 0.3.4, 2026-02-18 ([crates.io](https://crates.io/crates/imap-next)); no commits seen after that date ([commits](https://github.com/duesee/imap-next/commits/main)). Pre-1.0, small project (22 stars at research time).

### Other IMAP candidates

| Candidate | Assessment | License, latest release |
| --- | --- | --- |
| [`imap-proto`](https://github.com/djc/imap-proto) | Described as IMAP4rev1 types, a parser and builders. Its main use is client-side (the README links to the tokio-imap repository). Not evaluated further as a server codec. | MIT OR Apache-2.0; 0.17.0, 2026-09-28 ([crates.io](https://crates.io/crates/imap-proto)) |
| [`async-imap`](https://crates.io/crates/async-imap), [`imap`](https://crates.io/crates/imap) | Clients only by their own descriptions. Useful for tests at most. | MIT OR Apache-2.0; 0.12.0 (2026-09-30), 3.0.0-alpha.15 / stable 2.4.1 |
| [`mailrs-imap-proto`](https://crates.io/crates/mailrs-imap-proto) + [`mailrs-imap-codec`](https://crates.io/crates/mailrs-imap-codec) | Server-side command parser, sequence sets, SEARCH keys and string-based response formatters, no I/O ([README](https://github.com/goliajp/mailrs/tree/main/crates/imap-proto)). The codec crate is Tokio framing. Repository created 2026-03, about 1k downloads, 8 stars: too young to depend on. | Apache-2.0 OR MIT; proto 2.0.1, 2026-10-22 |
| Stalwart [`crates/imap-proto`](https://github.com/stalwartlabs/stalwart/tree/main/crates/imap-proto) (commit `a0b3c63`) | The broadest server-side coverage seen: its capability list includes IDLE, CONDSTORE, QRESYNC, LITERAL+, UIDPLUS, MOVE, SPECIAL-USE, LIST-EXTENDED, LIST-STATUS, ESEARCH, QUOTA, UTF8=ACCEPT and more ([capability.rs](https://github.com/stalwartlabs/stalwart/blob/main/crates/imap-proto/src/protocol/capability.rs)). It depends on internal `types`, `utils` and `trc` crates; `utils` and `trc` pull in Tokio and other native dependencies ([Cargo.toml](https://github.com/stalwartlabs/stalwart/blob/main/crates/imap-proto/Cargo.toml)). Not usable in `crates/protocol` without forking and cutting those. Wasm build not attempted. | AGPL-3.0-only OR LicenseRef-SEL; v1.2.3, 2026-12-03 |

## (b) SMTP server-side protocol

Baseline spec: [RFC 5321](https://www.rfc-editor.org/rfc/rfc5321).

### smtp-proto (standalone crate)

- **Covers:** server-side request parsing (`EHLO`, `LHLO`, `HELO`, `MAIL`, `RCPT`, `DATA`, `BDAT`, `AUTH`, `STARTTLS`, `RSET`, `QUIT` and others), incremental receivers for request lines, `DATA` (dot unstuffing) and `BDAT`, EHLO and reply generation, and reply parsing for clients ([lib.rs](https://docs.rs/crate/smtp-proto/0.2.5/source/src/lib.rs), [receiver.rs](https://docs.rs/crate/smtp-proto/0.2.5/source/src/request/receiver.rs)). It has flags for SIZE, PIPELINING, 8BITMIME, SMTPUTF8, CHUNKING, BINARYMIME, DSN, REQUIRETLS, enhanced status codes and others; the README claims all IANA-registered extensions ([README](https://github.com/stalwartlabs/smtp-proto)).
- **Does not cover:** session state machine, command ordering, limits on message size, TLS, SASL exchange, delivery. The README says it is "not yet documented".
- **Observed behavior** (local native test of `DataReceiver`):
  - Only `CRLF.CRLF` ended the data. `LF.LF`, `CRLF.LF` and `LF.CRLF` did not, which is the right behavior against SMTP smuggling.
  - A dot at the very start of the data is not treated as following a CRLF: input `.\r\n` (empty message) did not terminate, and a first line `..x` was not unstuffed. [RFC 5321 §4.5.2](https://www.rfc-editor.org/rfc/rfc5321#section-4.5.2) applies transparency to every line. We need a wrapper or an upstream fix, and a test.
  - From source reading, the request parser accepts a bare LF as end of a command line ([parser.rs](https://docs.rs/crate/smtp-proto/0.2.5/source/src/request/parser.rs)). Enforce CRLF in our session layer if we want strictness.
- **Portability:** only `memchr` required. No Tokio.
- **License:** Apache-2.0 OR MIT.
- **Maintenance:** 0.2.5, 2026-10-01 ([crates.io](https://crates.io/crates/smtp-proto)). **Risk:** the Stalwart server now uses an in-tree `crates/smtp-proto` (version follows the server, `publish = false`, **AGPL-3.0-only OR LicenseRef-SEL**) instead of the crates.io crate ([common/Cargo.toml](https://github.com/stalwartlabs/stalwart/blob/main/crates/common/Cargo.toml), [smtp-proto/Cargo.toml](https://github.com/stalwartlabs/stalwart/blob/main/crates/smtp-proto/Cargo.toml)). The earliest commit the GitHub API returned for that path is "v1.0.0", 2026-10-26. I infer the permissive standalone crate may receive little further work; no statement from the authors was found.

### Other SMTP candidates

| Candidate | Assessment | License, latest release |
| --- | --- | --- |
| [`mailin`](https://code.alienscience.org/alienscience/mailin) | Parser, server state machine and replies; caller does all I/O. Builds for wasm. Its EHLO response offers only 8BITMIME, STARTTLS and AUTH, with no SIZE or PIPELINING ([fsm.rs](https://docs.rs/crate/mailin/0.6.5/source/src/fsm.rs)). | MIT OR Apache-2.0; 0.6.5, 2024-08-31 |
| [`mailin-embedded`](https://crates.io/crates/mailin-embedded) | The same author's embeddable server with I/O. Not wasm-tested; wrong layer for us. | MIT OR Apache-2.0; 0.8.3, 2024-08-31 |
| [`mailrs-smtp-proto`](https://github.com/goliajp/mailrs/tree/main/crates/smtp-proto) | No-I/O parser plus session state machine; STARTTLS, AUTH PLAIN/LOGIN, SMTPUTF8, SIZE, 8BITMIME, PIPELINING (README in the [crate](https://crates.io/crates/mailrs-smtp-proto)). Young and little used (about 1k downloads). Worth reading as a design reference. | Apache-2.0 OR MIT; 1.2.0, 2026-10-22 |
| [`smtp-codec`](https://crates.io/crates/smtp-codec) | Low-level codec, builds for wasm, not released since 2022-06-12. | MIT OR Apache-2.0 |
| [`samotop`](https://gitlab.com/BrightOpen/Samotop/) | Server built on async-std; no release since 2022-01-30. Rejected. | MIT OR Apache-2.0 |
| `smtp-server` from [Kannader](https://github.com/Ekleog/kannader) | Crate 0.1.0 from 2022-10-09; repository last pushed 2024-02. Rejected. | crate MIT OR Apache-2.0; repository reports AGPL-3.0 |
| Stalwart [`crates/smtp`](https://github.com/stalwartlabs/stalwart/tree/main/crates/smtp) | A full MTA tied to Stalwart's store, directory, registry, Tokio and rustls ([Cargo.toml](https://github.com/stalwartlabs/stalwart/blob/main/crates/smtp/Cargo.toml)). Contains SEL-only snippets. Reference only. | AGPL-3.0-only OR LicenseRef-SEL |
| [`lettre`](https://github.com/lettre/lettre), [`mail-send`](https://github.com/stalwartlabs/mail-send) | Sending/client libraries, no server side. `lettre` describes itself as a mailer with no email parsing; its default features do not build for wasm. Relevant only for later outbound delivery. | MIT, 0.11.25 (2026-12-02); Apache-2.0 OR MIT, 0.7.0 (2026-11-01) |

## (c) MIME / RFC 5322 parsing and composition

Baseline specs: [RFC 5322](https://www.rfc-editor.org/rfc/rfc5322), [RFC 2045](https://www.rfc-editor.org/rfc/rfc2045)–2049.

### mail-parser

- **Covers:** parsing only. RFC 5322, MIME RFC 2045–2049, 2231, RFC 6532 and more; 41 character sets, with legacy CJK encodings behind `full_encoding`; lazy decoding, zero-copy, fuzzed ([README](https://github.com/stalwartlabs/mail-parser)). Parts expose header, body and end offsets ([view/part.rs](https://docs.rs/crate/mail-parser/1.0.4/source/src/view/part.rs)), which suits IMAP `BODY[section]` fetches. Configurable limits on depth (64), parts (10,000) and encoded nesting (3) ([CHANGELOG](https://github.com/stalwartlabs/mail-parser/blob/main/CHANGELOG.md)).
- **Does not cover:** composing messages. It does not produce IMAP `ENVELOPE`/`BODYSTRUCTURE`; we map to `imap-types` ourselves.
- **Portability:** no Tokio; builds for wasm.
- **License:** Apache-2.0 OR MIT.
- **Maintenance:** 1.0.4, 2026-12-03 ([crates.io](https://crates.io/crates/mail-parser)). 1.0.0 (2026-10-24) was a rewrite with a new API ([CHANGELOG](https://github.com/stalwartlabs/mail-parser/blob/main/CHANGELOG.md)), followed by four patch releases. **MSRV 1.98** ([Cargo.toml](https://docs.rs/crate/mail-parser/1.0.4/source/Cargo.toml)).

### mail-builder

- **Covers:** composing RFC 5322 / MIME messages; no parsing or sending ([README](https://github.com/stalwartlabs/mail-builder)).
- **Portability:** the README states wasm32 support with `default-features = false`, using `web-time` for the clock; confirmed by compile.
- **License:** Apache-2.0 OR MIT. **Maintenance:** 2.0.1, 2026-11-02 ([crates.io](https://crates.io/crates/mail-builder)); the 2.0 line dates from 2026-10-24.

### Other MIME candidates

| Candidate | Assessment | License, latest release |
| --- | --- | --- |
| [`mailparse`](https://github.com/staktrace/mailparse) | Small, lenient MIME parser; accepts bare LF. Builds for wasm. A sound fallback with a narrower feature set. Outside pull requests are currently disabled (README). | 0BSD; 0.19.0, 2026-11-21 |
| [`eml-codec`](https://git.deuxfleurs.fr/Deuxfleurs/eml-codec) | Parser and printer from the Aerogramme IMAP server project, tested at IMAP level. README lists part transfer-decoding as not implemented. Wasm needs a `getrandom` workaround. | GPL-3.0-or-later; 0.4.2, 2026-11-15 |
| [`melib`](https://git.meli-email.org/meli/meli.git) | Library for mail clients; not wasm-tested, not a fit for a server core. | EUPL-1.2 OR GPL-3.0-or-later; 0.9.0, 2026-11-01 |
| `lettre` `builder` | Composition only; builds for wasm without default features. Its `date_now` path calls `SystemTime::now()` ([message/mod.rs](https://docs.rs/crate/lettre/0.11.25/source/src/message/mod.rs)), which I expect to fail at runtime on `wasm32-unknown-unknown` (not tested). | MIT |
| [`rustyknife`](https://crates.io/crates/rustyknife), [`mail-core`](https://crates.io/crates/mail-core) | No release since 2021 and 2019. Rejected. | GPL-3.0+; MIT OR Apache-2.0 |

## (d) SPF, DKIM, DMARC verification

Specs: SPF [RFC 7208](https://www.rfc-editor.org/rfc/rfc7208), DKIM [RFC 6376](https://www.rfc-editor.org/rfc/rfc6376), DMARC [RFC 9989](https://www.rfc-editor.org/rfc/rfc9989) (May 2026, obsoletes RFC 7489 and 9091), Authentication-Results [RFC 8601](https://www.rfc-editor.org/rfc/rfc8601).

### mail-auth

- **Covers:** SPF evaluation, DKIM1 verify and sign, DKIM2 (IETF drafts), DMARC per RFC 9989 using the DNS tree walk, ARC, Authentication-Results headers, reverse IP checks, TLS-RPT record parsing; streaming verification that buffers only headers ([README](https://github.com/stalwartlabs/mail-auth), [dmarc/verify.rs](https://docs.rs/crate/mail-auth/0.17.0/source/src/dmarc/verify.rs)).
- **Backends** ([Cargo.toml](https://docs.rs/crate/mail-auth/0.17.0/source/Cargo.toml), [lib.rs](https://docs.rs/crate/mail-auth/0.17.0/source/src/lib.rs)):
  - Crypto: `aws-lc-rs` (default, C code) or pure-Rust `rust-crypto`.
  - DNS: `dns-hickory` (default, Tokio, native only) or `dns-doh` (`reqwest`, native and wasm). Exactly one; both or neither is a compile error.
- **Fit with ADR 0004:** the verifiers are `async` methods on `MessageAuthenticator`, which owns the resolver ([authenticator.rs](https://docs.rs/crate/mail-auth/0.17.0/source/src/authenticator.rs)). A caller can supply caches (`DnsCache`) but I found no trait for plugging in a resolver ([dns/mod.rs](https://docs.rs/crate/mail-auth/0.17.0/source/src/dns/mod.rs)). So the crate does its own network I/O and **should not be a dependency of `crates/core` or `crates/protocol`**.
- **DoH specifics:** constructors target public resolvers or any given endpoint; the resolver does not validate DNSSEC ([dns/doh.rs](https://docs.rs/crate/mail-auth/0.17.0/source/src/dns/doh.rs)). Using a public DoH service discloses sender domains and, through SPF and reverse lookups, connecting IP data to that operator.
- **License:** Apache-2.0 OR MIT.
- **Maintenance:** 0.17.0, 2026-12-03 ([crates.io](https://crates.io/crates/mail-auth)). That release and 0.16.x fix correctness problems, including a DKIM signature not covering `From` being accepted and several SPF test-suite cases ([CHANGELOG](https://github.com/stalwartlabs/mail-auth/blob/main/CHANGELOG.md)). The API changes often (48 releases; several minor versions in the last two months). Pin and upgrade promptly.
- **Advisory:** the `rust-crypto` backend uses `rsa` 0.9, affected by [RUSTSEC-2023-0071](https://rustsec.org/advisories/RUSTSEC-2023-0071.html) (Marvin timing attack leaking private keys). Milestone verification uses only public keys, so I judge it not exposed; DKIM **signing** with this backend needs a separate decision.

### Other authentication candidates

| Candidate | Assessment | License, latest release |
| --- | --- | --- |
| [`viaspf`](https://codeberg.org/glts/viaspf) | SPF only, with Tokio in the tree. Compiles for wasm. | GPL-3.0-or-later; 0.6.0 (2023-09-12), 0.7.0-alpha.2 (2024-05-06) |
| [`viadkim`](https://codeberg.org/glts/viadkim) | DKIM only, with Tokio in the tree; wasm needs `getrandom/js`. | GPL-3.0-or-later; 0.2.0, 2024-05-17 |
| [`cfdkim`](https://github.com/cloudflare/dkim) | DKIM only; does not build for wasm (Tokio `net`). | MIT; 0.3.0, 2023-09-21 |
| [`dmarc`](https://github.com/cloudflare/dmarc) | DMARC against RFC 7489 per its description, now obsolete. Not tested. | MIT; 0.1.8, 2023-09-21 |
| [`dkim`](https://crates.io/crates/dkim) | No release since 2020. Rejected. | MIT |

## Reusing whole servers

- **Stalwart** is actively developed (v1.2.3, 2026-12-03; [repository](https://github.com/stalwartlabs/stalwart)). Its permissively licensed libraries (`mail-parser`, `mail-builder`, `mail-auth`, `smtp-proto`) are the useful part. Its server crates are `AGPL-3.0-only OR LicenseRef-SEL`, coupled to its own store and runtime. `crates/imap` and `crates/smtp` contain some `LicenseRef-SEL`-only snippets or files ([LICENSES](https://github.com/stalwartlabs/stalwart/tree/main/LICENSES)), which are proprietary and could not be taken. A search found no SEL-only markers in `crates/imap-proto` or `crates/smtp-proto`.
- The [`stalwart`](https://crates.io/crates/stalwart) crate on crates.io points to a third-party repository (`tschk/stalwart-lite`), not Stalwart Labs. Its claim to include "all enterprise features" under AGPL is a reason **not to use it**.
- **mailrs** ([repository](https://github.com/goliajp/mailrs)) publishes small no-I/O crates; young, see above.
- **Aerogramme** (Deuxfleurs) is the project behind `eml-codec` ([README](https://git.deuxfleurs.fr/Deuxfleurs/eml-codec)). Its server code was not examined.

## Licenses

- Apache-2.0, MIT, ISC, 3-clause BSD, Unicode and CC0 are listed by the FSF as GPLv3-compatible ([license list](https://www.gnu.org/licenses/license-list.en.html)). Every recommended crate is MIT and/or Apache-2.0 and places no restriction on an AGPL-3.0 project.
- `cargo metadata` over the recommended trees (wasm and native) showed only permissive licenses: MIT, Apache-2.0, ISC, BSD-3-Clause, Unicode-3.0, Zlib, BSL-1.0, BSD-2-Clause, CC0/MIT-0, Unlicense, mostly as alternatives or combinations. The native tree includes `aws-lc-sys` with a compound expression (ISC, Apache-2.0, MIT, BSD-3-Clause, MIT-0) and `ring` (Apache-2.0 AND ISC). Binary distributions must carry the notices.
- **GPL-3.0-or-later** (`eml-codec`, `viaspf`, `viadkim`): may be combined with AGPL-3.0 code under section 13 of both licenses ([license list, AGPL entry](https://www.gnu.org/licenses/license-list.en.html#AGPLv3.0)). Usable, but those parts stay GPL, and they could not go into a permissive artifact such as the Apache-2.0 SDK.
- **EUPL-1.2 OR GPL-3.0-or-later** (`melib`): take the GPL option.
- **AGPL-3.0-only OR LicenseRef-SEL** (Stalwart server crates): usable under the AGPL option. Copied or linked code would fix that combined work to AGPL version 3 only, and Haku could not relicense it (for example under a future CLA-based dual license). SEL-only material is excluded.
- ADR 0003 says "AGPL-3.0" without saying `-only` or `-or-later`, and no `LICENSE` file was found at the repository root. Worth settling before any copyleft dependency.

## Recommendations

1. **IMAP:** use `imap-types` and `imap-codec`, pinned exactly (`=2.0.0-alpha.8`, `=2.0.0-alpha.10`), in `crates/protocol`. Use `imap-next` with `default-features = false` for literals, `AUTHENTICATE` and IDLE; if it stalls, replace it with our own flows on `Fragmentizer`. Keep both behind a Haku-owned interface. Haku writes the session state machine, mailbox semantics, `SEARCH` evaluation and `ENVELOPE`/`BODYSTRUCTURE` mapping. Advertise only what we implement (`IMAP4rev1`, `IDLE`, plus what Thunderbird and Apple Mail prove to need), and keep `LIST` extensions out until the codec parses them.
2. **SMTP:** use `smtp-proto` 0.2.5 in `crates/protocol` with our own sans-I/O session state machine. Add tests for the leading-dot case, bare-LF commands, smuggling sequences, size limits and `BDAT` if advertised. It is small enough to fork under its permissive license if upstream stops. Do not switch to the AGPL in-tree fork without a deliberate license decision.
3. **MIME:** use `mail-parser` (`full_encoding`) for parsing. Add `mail-builder` with `default-features = false` only when we compose messages. Raise the workspace toolchain to Rust 1.98 or later and set `rust-version`. Keep the raw message as the source of truth and prepend trace and result headers as bytes.
4. **SPF/DKIM/DMARC:** use `mail-auth` in a separate adapter crate or in Compute, with plain Haku result types in `crates/core`. Native: default features (hickory, `aws-lc-rs`). Workers: `default-features = false, features = ["rust-crypto", "dns-doh"]`. Select these per target and make sure no single build enables both DNS backends (Cargo unifies features across a build). CI should compile both variants.
5. **Outbound (later):** nothing to adopt now. Evaluate `lettre`, `mail-send` or `smtp-proto` for the native relay when sending is designed.

## What remains unverified

- No wasm code was run. Clock, randomness, `fetch`-based DoH and `Send` requirements under workers-rs are untested; so is binary size and CPU time on Workers.
- No interoperability test with Thunderbird or Apple Mail. Which extensions they need, and the exact commands they send, are unknown.
- IMAP response serialization (`FETCH`, `BODYSTRUCTURE`, large literals, streaming) was not exercised. The encoder appears to work on in-memory values, so memory use for large messages needs a prototype.
- RFC conformance claims come from the projects themselves. No conformance suite, fuzzing or benchmark was run here.
- `smtp-proto` behavior was tested only for the cases listed; `BDAT`, `AUTH` and long-line handling were not.
- Future of the standalone `smtp-proto` crate: inferred, not confirmed.
- Stalwart crates were read, not compiled. Aerogramme and mailrs server code were not reviewed.
- Security: `cargo audit` could not download the advisory database (timeout). Instead, the 300 locked packages of the two recommended trees were queried against [OSV](https://osv.dev); only `chrono` (unmaintained) and `rsa` (Marvin) were reported. Alternatives that were not recommended were not queried.
- The GNU AGPL license text itself could not be fetched; the combination rule is cited from the FSF license list. This is not legal advice.

## Risks

| Risk | Mitigation |
| --- | --- |
| `imap-codec` 2.0 is a long-running alpha with breaking changes and mainly one maintainer | Exact pins, wrapper interface, upgrade tests |
| CONDSTORE support in the codec is marked unfinished | Prototype it before promising CONDSTORE; contribute upstream |
| `imap-next` is quiet since 2026-02 and pre-1.0 | Isolate it; fallback on `Fragmentizer` |
| Heavy concentration on one vendor (Stalwart Labs) for SMTP, MIME and authentication | All permissive and forkable; keep our own types at boundaries |
| `smtp-proto` standalone may stagnate; leading-dot handling needs work | Own tests, small fork if needed, report upstream |
| Very recent major versions (`mail-parser` 1.0, `mail-builder` 2.0) and frequent `mail-auth` changes | Pin, keep a real-message corpus of synthetic fixtures, track changelogs |
| High MSRV (1.98) | Pin the toolchain in the repository and CI |
| Wasm authentication path differs from native (crypto and DNS backends) | Run the same test vectors on both |
| A build that passes for wasm can still panic at runtime | Add a wasm runtime smoke test to CI, not only `cargo build` |
| Parsing hostile input | Set size, depth and literal limits in our session layer; fuzz our wrappers |

## Watching

Outside changes that could reopen a decision. Re-check them when the related work starts.

- **`smtp-proto`:** Stalwart moved it in-tree under AGPL, so the permissive crate may stop receiving fixes ([smtp-proto](#smtp-proto-standalone-crate)).
