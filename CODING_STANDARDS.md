# haku. / coding standards

**The rules every change is written and reviewed against.**

---

## Purpose

This document holds the rules that a person or an agent keeps in mind while writing and reviewing code in Haku. The rules that apply to both languages are written here in full. Each key language rule appears here in one line, and its detail, reasoning and enforcement live in the [TypeScript](docs/typescript.md) and [Rust](docs/rust.md) standards.

Every rule names how it is enforced. A rule enforced by a tool is an error from the first commit, with no baseline of tolerated violations. A rule enforced by review is checked by the reviewer, and a reviewer who finds one broken asks for a change, not a follow-up.

## The domain

### Code uses the glossary's terms

Types, functions, variables, columns and API fields use the terms in the [glossary](GLOSSARY.md), and never the terms it lists under _Avoid_. A mail account is a `MailAccount`, never an `Account` or a `User`; a mailbox is a `Mailbox`, never a `Folder`. When a protocol uses its own word, such as IMAP's "folder" in a client's request, it is translated at the protocol boundary. A concept the glossary does not have gets added to it before it gets a name in code.

Enforced by: review.

### Every access to instance data is scoped to one instance

Each read or write of instance data names exactly one instance, and that instance comes from trusted routing or identity context, never from a value the client sent. Data from two instances is never combined in one query, one cache entry or one response. A shared message object is shared only by mail accounts of the same instance.

Enforced by: review, and tests that check one instance cannot see another's data.

### Secrets and mail content never reach logs

Logs, traces, metrics and error messages never contain message bodies, credentials, raw authorization headers or personal data that the event does not need. Log the identifiers instead: the instance, the mail account and the message ID. Logs are structured, with values in named fields rather than formatted into the message text.

The wrapper types that redact themselves when printed are in [`crates/telemetry/src/redact.rs`](crates/telemetry/src/redact.rs): `Redacted` for credentials, secrets, message headers and bodies, DKIM keys and `AUTH` payloads, and `RedactedEmail` for addresses. The SMTP reply summary for logs is `reply_summary`, in the same module.

Enforced by: types that redact themselves when printed, for credentials, message content and email addresses, and review.

## Behavior

### Configuration is read and checked at startup

A process reads every setting it will need when it starts, and refuses to start if one is missing or invalid, naming the setting in the error. A setting read for the first time deep in a rarely used path turns a missing line in the configuration into a failure that appears only when that path first runs, after other work has already happened.

Enforced by: the one configuration owner in each language ([TypeScript](docs/typescript.md#configuration-has-one-owner), [Rust](docs/rust.md#configuration-has-one-owner)), and review.

### Time, randomness, environment and I/O are passed in

Code that needs the current time, random values, environment variables, the network, the filesystem or a database receives them from its caller as a dependency. It never reaches for a global in the middle of the logic. This keeps the mail engine portable ([ADR 0004](docs/adr/0004-portable-mail-engine-core.md)) and lets tests control time and randomness without mocking Haku's own code.

Enforced by: lints that restrict the global APIs to their owners, and review.

### Matching on a union or enum names every member

A `switch` on a union, or a `match` on an enum, lists every member as its own case, even members that share a branch. A catch-all branch also catches the member someone adds next month, which then takes the fallback without anyone deciding it should. Without a catch-all, adding a member fails the build until every match says what to do with it.

Enforced by: `typescript/switch-exhaustiveness-check` and Clippy's `wildcard_enum_match_arm`.

### Failures are never silently dropped

A failure is handled for the specific case that is expected, or it is passed on to the caller. When dropping a failure really is the intended behavior, the code logs what it drops and says why. Catching every failure and turning it into a normal value also hides the failures nobody foresaw.

Enforced by: the language lints for dropped errors and promises, and review.

### Optional parameters and defaults are justified

Each optional parameter or default value is a place where a caller can get the wrong behavior by forgetting something. Add one only when most callers really do want the default, never to avoid updating existing callers. Correctness comes before backwards compatibility in internal code.

Enforced by: review.

## Structure

### Modules are deep

A module offers a small interface over a large implementation. When designing one, ask whether it could have fewer functions, simpler parameters or more of its complexity hidden inside. A module that mostly passes calls through to another adds an interface without adding behavior. A module receives its dependencies rather than building them, and returns results rather than producing side effects where it can.

Enforced by: review.

### Functions stay simple

No function has a complexity score over 15. A function over the limit is split into named helpers, or its decision moves into a data structure or a state machine. The limit is never suppressed.

Enforced by: oxlint's `complexity` and Clippy's `cognitive_complexity`, both set to 15.

### Every lint suppression gives its reason

A suppressed lint names the rule it turns off and explains, next to it, why the rule is wrong for that line. A suppression without a reason, or one that turns off a whole category, is not accepted.

Enforced by: oxlint's `ban-ts-comment` and directive checks, and Clippy's `allow_attributes` and `allow_attributes_without_reason`.

## Documentation

### Public items and modules are documented

Every public item and every module has a doc comment. Its first sentence fits on one line and says what the item is or does; the rest covers what a caller needs, including errors, panics and limits. Write for a reader who knows the language but not Haku.

Enforced by: Rust's `missing_docs` lint, and review in TypeScript.

### Comments explain why, never what or how it came to be

An inline comment explains something the code cannot say: the RFC section a behavior comes from, a quirk of a real mail client, a limit of a provider. It never restates what the code does or narrates how the code was designed. Decisions and the options that were rejected belong in an [ADR](docs/adr/), not in the code.

Enforced by: review.

## Testing

### Tests check behavior through the public interface

A test exercises a module the way its callers do, so the implementation can change completely without breaking tests unless behavior changed. Mock only at system boundaries: external services, time and randomness, and a database or filesystem only when a real one is impractical. Never mock Haku's own modules; when something is hard to test without that, change its interface. Integration tests run against real services, such as PostgreSQL, SQLite and real SMTP, IMAP and JMAP sessions, and cover client interoperability, concurrent mailbox writes, instance isolation, retries and restore.

Enforced by: review.

### Every test can fail for a bug you can name

Before writing a test, name the plausible bug a user or caller would see that the test catches. A test that restates a constant, or repeats the code's own logic to compute the expected value, passes by construction and only adds noise. Test a property instead, such as an order, a limit or a round trip.

Enforced by: review.

### Test mail is synthetic

Fixtures are written for the test or generated, never copied from real mailboxes, even when anonymized.

Enforced by: review.

## TypeScript

The detail for each rule is in the [TypeScript standards](docs/typescript.md).

- **Effects are run, never dropped.** Yield or return every Effect, and never `await` one.
- **Failures are tagged values in the error channel.** No `throw`, no `try`/`catch` inside an Effect, and no global `Error`.
- **Effects run only at a named boundary.** Anywhere else, return the Effect.
- **Effect does not leak into the SDK's public API.** The public client returns Promises.
- **Every `any` is a leak.** No `any`, no type assertions, no `!` and no `@ts-ignore`.
- **Outside Effect, throw only `Error`s, and handle every promise.**
- **Effect Schema is the only validator.** Outside data is decoded where it enters.
- **Every database client comes from one layer.**
- **Server state lives in TanStack Query.**

## User interfaces

The detail for each rule is in the [design guide](docs/design.md) and the [TypeScript standards](docs/typescript.md#user-interfaces).

- **Every visible string goes through `Text`.** Enforced by: oxlint (`better-tailwindcss/no-restricted-classes`).
- **Only theme values.** No arbitrary values, raw palette colours, `rounded-*` or `shadow-*`, spacing only on the scale, and whole sizing steps. Enforced by: oxlint (`better-tailwindcss`).
- **Only classes that exist.** Enforced by: oxlint (`better-tailwindcss/no-unknown-classes`).
- **Headings have a level.** Enforced by: the type check.
- **Interfaces are accessible.** Enforced by: oxlint (`jsx-a11y`), and review.
- **Blocks are copied, never imported.** Enforced by: review.
- **Reach for an existing component first.** Enforced by: review.

## Rust

The detail for each rule is in the [Rust standards](docs/rust.md).

- **Libraries return error types, binaries use `anyhow`.**
- **A panic means a bug.** No `unwrap`, and an `expect` names the invariant it relies on.
- **`unsafe` is forbidden.**
- **The portable core does no I/O.** No Tokio, filesystem or network in `crates/core` or `crates/protocol`.
- **Identifiers and protocol values are newtypes** whose constructors check their rules.
- **Lint exceptions use `#[expect]` with a reason.**
- **Logs go through `tracing`**, never `println!`.
- **Each public item has one path.**
- **Limits and fixed values are named constants** that say where they come from.

---

**haku.** · Open source. Isolated by design. On demand.
