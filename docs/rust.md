# haku. / rust

**A mail engine that says what it means, and fails loudly when it's wrong.**

---

## Purpose

This document holds the Rust rules for Haku's mail engine: the shared crates in `crates/` and the services in `infra/`. It adds to the shared rules in the [coding standards](../CODING_STANDARDS.md) and gives the reasoning and enforcement behind the Rust lines there. The crates and libraries are listed in the [stack](stack.md).

## Tooling

| Tool | Checks |
| --- | --- |
| rustfmt | Formatting |
| Clippy | Correctness, style, complexity and the stricter lints below |
| rustc lints | Missing docs, missing `Debug`, `unsafe` |
| `cargo-deny` | Dependency licenses against the allowlist ([ADR 0003](adr/0003-agpl-with-apache-sdk.md)), security advisories, duplicate and banned crates |
| `cargo-udeps` | Unused dependencies |
| `wasm32-unknown-unknown` build | Portability of `crates/core` and `crates/protocol` |

Every lint is set in the workspace `Cargo.toml` and is an error in CI, in tests too. There are no baseline files.

```toml
[workspace.lints.rust]
unsafe_code = "forbid"
missing_docs = "deny"
missing_debug_implementations = "deny"
unused_lifetimes = "deny"
redundant_lifetimes = "deny"
trivial_numeric_casts = "deny"

[workspace.lints.clippy]
pedantic = { level = "deny", priority = -1 }
cargo = { level = "deny", priority = -1 }
allow_attributes = "deny"
allow_attributes_without_reason = "deny"
unwrap_used = "deny"
wildcard_enum_match_arm = "deny"
cognitive_complexity = "deny"
print_stdout = "deny"
print_stderr = "deny"
dbg_macro = "deny"
map_err_ignore = "deny"
unused_result_ok = "deny"
let_underscore_must_use = "deny"
clone_on_ref_ptr = "deny"
if_then_some_else_none = "deny"
```

`clippy.toml` sets `cognitive-complexity-threshold = 15`.

## Libraries return error types, binaries use `anyhow`

A crate in `crates/` returns errors as types made with `thiserror`, one type for each kind of failure, such as `ParseError` or `StoreError`, rather than one error enum for the whole crate. A caller can then match on the failures that one function can really produce. Each error keeps its underlying error as `source`, and its message says what failed in a sentence, without repeating the source's message.

An error type that crosses a crate boundary to many callers keeps its variants private and exposes `is_*` methods instead, so adding a failure case does not break every caller's `match`.

A service in `infra/` uses `anyhow` for everything that only gets reported, and adds context with `.context(...)` at each layer that knows something new. Library crates never depend on `anyhow`, and the two styles are never mixed in one crate.

```rust
// Wrong: a library returns a type-erased error
pub fn parse_command(line: &[u8]) -> anyhow::Result<Command>;

// Right
pub fn parse_command(line: &[u8]) -> Result<Command, ParseError>;
```

Enforced by: `cargo-deny`'s ban on `anyhow` in library crates, and review.

## A panic means a bug

A panic says that the program found a bug in itself and cannot continue. Anything that can happen with correct code, such as bad input from a client, a full disk or a network failure, is an error the caller receives, never a panic. Protocol input is never trusted to keep an invariant.

`unwrap` is not allowed. `expect` is allowed only where the code itself guarantees the value, and its message names the invariant that was broken (`"UID list is non-empty after the check above"`). Code never catches a panic to carry on.

Enforced by: Clippy's `unwrap_used`, and review of each `expect` message.

## `unsafe` is forbidden

No crate contains `unsafe` code. A need for it, such as a measured performance problem or a system call with no safe wrapper, is decided in an ADR first and isolated in its own small crate.

Enforced by: `unsafe_code = "forbid"`.

## The portable core does no I/O

`crates/core` and `crates/protocol` contain no Tokio, no sockets, no filesystem and no database access ([ADR 0004](adr/0004-portable-mail-engine-core.md)). They depend on traits for storage, time and randomness, which `crates/storage`, `crates/delivery` and the services implement. Protocol code takes bytes in and returns parsed values, responses and the next state; it never reads from or writes to a connection itself. This keeps the engine running on native hosts and on WebAssembly, and lets its tests run without a network.

Enforced by: the `wasm32-unknown-unknown` build in CI, `cargo-deny` bans on Tokio and native I/O crates for these two crates, and Clippy's `disallowed_types` and `disallowed_methods` enabled in both crate roots. The [workspace Clippy configuration](../clippy.toml) lists the restricted filesystem, networking and clock APIs.

## Configuration has one owner

Each service reads its settings into one typed configuration struct when it starts, and passes the parts each component needs down to it. Nothing else reads environment variables. Secrets are held in a type that prints as `[redacted]`.

Enforced by: Clippy's `disallowed_methods` for `std::env::var` outside each service's configuration module.

## Identifiers and protocol values are newtypes

A value with rules of its own gets its own type instead of a bare number or string: `InstanceId`, `MailAccountId`, `MessageId`, `Uid`, `ModSeq`, `EmailAddress`. Its constructor checks those rules, such as a UID never being zero, and returns an error when they don't hold, so every value of the type is valid. The type checker then stops a `Uid` from being passed where a `ModSeq` is expected.

Enforced by: review.

## Lint exceptions use `#[expect]` with a reason

When a lint is wrong for one item, write `#[expect(clippy::lint_name, reason = "...")]` on that item. Unlike `#[allow]`, `#[expect]` fails the build once the lint no longer fires, so stale exceptions disappear. Never turn off a lint for a whole module or crate outside the workspace `Cargo.toml`.

Enforced by: Clippy's `allow_attributes` and `allow_attributes_without_reason`.

## Logs go through `tracing`

Every log line and span goes through `tracing`, with values as named fields and a stable message. Never use `println!`, `eprintln!` or `dbg!`. Name fields consistently across crates (`instance_id`, `mail_account_id`, `message_id`), and follow OpenTelemetry's naming where it has a convention.

```rust
// Wrong: values formatted into the message
tracing::info!("stored message {} for {}", message_id, mail_account_id);

// Right
tracing::info!(%message_id, %mail_account_id, "message stored");
```

Each operational event also carries a stable dot-delimited `event` field, such as `job.claimed`, so queries match names rather than message text. Services install their subscriber through [`haku-telemetry`](../crates/telemetry/src/logging.rs): JSON lines by default, `HAKU_LOG_FORMAT=text` for local use, and `RUST_LOG` defaulting to `info`. Values that must never be printed are wrapped in the types of the [`haku-telemetry` redaction module](../crates/telemetry/src/redact.rs), which print a placeholder.

Enforced by: Clippy's `print_stdout`, `print_stderr` and `dbg_macro`, and review.

## Public types are `Debug`, and readable ones are `Display`

Every public type implements `Debug`, so it can be logged and asserted on. A type a person reads, such as an identifier, an address or an error, also implements `Display`. A type holding a secret implements both by hand, so neither prints the secret.

Enforced by: `missing_debug_implementations`, and review for `Display`.

## Each public item has one path

A public item is reachable through exactly one path. Never re-export an item from a public module at the crate root as well, and never re-export with `*`. Two paths to one type make readers and agents wonder whether they are two types.

Enforced by: Clippy's `wildcard_imports`, and review.

## The workspace owns crate settings

All crates are siblings in `crates/` or `infra/`. The edition, lints and every dependency version are set once in the workspace `Cargo.toml`, and each crate refers to them with `workspace = true`. New crates use the latest edition. The IMAP libraries are pinned to exact versions, because their behavior is part of Haku's protocol behavior; other dependencies follow normal semantic versioning.

Enforced by: Clippy's `cargo` group, and review.

## Tests live where Cargo expects them

Unit tests sit in a `tests` module next to the code. Integration tests sit in the crate's `tests/` folder and use only its public API. Fakes and helpers that other crates use in their tests are behind a `test-util` feature, so they are never compiled into a service.

Enforced by: review.

## Limits and fixed values are named constants

A limit, timeout, size or protocol value is a named constant with a doc comment that says where it comes from: an RFC section, a provider limit or the configuration setting that overrides it. A bare `25 * 1024 * 1024` in the middle of the code gives the reader no way to tell whether it can change.

```rust
/// Largest message Edge accepts by default, overridden by the deployment's settings.
pub const DEFAULT_MAX_MESSAGE_SIZE: u64 = 25 * 1024 * 1024;
```

Enforced by: review.

---

**haku.** · Open source. Isolated by design. On demand.
