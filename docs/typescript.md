# haku. / typescript

**TypeScript and Effect, written so failures can't hide.**

---

## Purpose

This document holds the TypeScript rules for Haku's control plane: the console, the management API, the CLI and the SDK. It adds to the shared rules in the [coding standards](../CODING_STANDARDS.md) and gives the reasoning and enforcement behind the TypeScript lines there. Why Haku uses Effect is recorded in [ADR 0001](adr/0001-effect-for-the-control-plane.md); the libraries are listed in the [stack](stack.md).

## Tooling

| Tool | Checks |
| --- | --- |
| oxfmt | Formatting |
| oxlint, with type-aware rules | Correctness, types, promises, complexity, restricted imports and globals |
| `@effect/tsgo` | Effect-specific mistakes, reported by the type check |
| TypeScript | Strict mode, with `noUncheckedIndexedAccess` and `exactOptionalPropertyTypes` |

Every rule named in this document is an error, in tests too. There are no baseline or allowlist files: a violation is fixed, or suppressed on its line with a reason. A false positive from `@effect/tsgo` gets `// @effect-diagnostics-next-line <rule>:off` and the reason on the same line.

## Effects are run, never dropped

An Effect is a description of work, not the work. Building one does nothing until something runs it, so an Effect that is neither yielded nor returned is silently skipped: no error, no log, and the write never happens.

- **Yield or return every Effect.** Inside `Effect.gen`, write `yield* effect`. A bare `effect;` statement is dropped, and `yield effect` without the `*` yields the Effect object instead of its result.
- **Write `return yield* effect`, never `return effect`,** inside a generator. Returning the Effect produces an Effect of an Effect, and the caller usually drops the inner one.
- **Never call `Effect.run*` inside an Effect.** It starts a second, detached run that loses the services, interruption and typed errors of the current one.
- **Never `await` an Effect.** It is not a promise, so `await` returns the Effect object and runs nothing.

```ts
// Wrong: the write is built and dropped
Effect.gen(function* () {
  store.insertMessage(message);
});

// Right
Effect.gen(function* () {
  yield* store.insertMessage(message);
});
```

Enforced by: `@effect/tsgo` (`floatingEffect`, `missingStarInYieldEffectGen`, `returnEffectInGen`, `runEffectInsideEffect`) and oxlint's `typescript/await-thenable`.

## Failures are tagged values in the error channel

Inside Effect, a failure is a value in the error type, not a thrown exception. Code that throws or catches by hand hides the failure from the type that is meant to name it.

- **Every failure is a tagged error.** Define it with `Schema.TaggedError`, or `Data.TaggedError` when it never crosses the API. Never fail with the global `Error`: untagged errors merge into one `Error` that nothing downstream can catch by tag or map to an HTTP status. Keep the underlying error as `cause`.
- **End with `return yield*` a failure.** `return yield* new MailAccountNotFound({ ... })` tells the reader and the type checker that the generator stops there.
- **No `try`/`catch` inside a generator.** Wrap the call that can throw in `Effect.try`, or `Effect.tryPromise` for a promise.
- **No synchronous Schema decoding inside an Effect.** `Schema.decodeUnknownSync` throws; `Schema.decodeUnknownEffect` fails with a typed error.
- **Use `Effect.tryPromise`, never `Effect.promise`, for anything that can reject.** `Effect.promise` turns a rejection into a defect, which no error handler sees and no HTTP status can be mapped from.
- **Catch the tag you expect.** Use `Effect.catchTag`; a broad `Effect.catch` that returns a normal value hides every unforeseen failure. Never catch an Effect that cannot fail, because the handler protects nothing. Write `Effect.catchDefect` only when handling defects is really the intent.

Enforced by: `@effect/tsgo` (`missingReturnYieldStar`, `tryCatchInEffectGen`, `schemaSyncInEffect`, `catchUnfailableEffect`, `globalErrorInEffectFailure`, `globalErrorInEffectCatch`), and review for broad catches.

## Effects run only at a named boundary

An Effect keeps its services, interruption and typed errors only while it stays inside one run. It is run only at these boundaries:

- the management API's HttpApi handlers,
- the CLI's entry point,
- the control plane's seed and registry migration command runner,
- the adapter that mounts Better Auth as a request handler,
- the Promise methods of the SDK's public client,
- the console's server functions.

Everywhere else, a function returns an Effect. A callback that must return a Promise is the usual temptation: change the callback's type, or move the work to a boundary. A new boundary is added to this list in the same change that creates it.

Enforced by: `@effect/tsgo` (`runEffectInsideEffect`), and review against this list.

## Effect does not leak into the SDK's public API

`packages/sdk` is used by applications that may know nothing about Effect. Its main export is a client whose methods return Promises and reject with error classes that callers can check with `instanceof`. The Effect client, derived from the same HttpApi declaration, is a separate export that the CLI and Effect users import by name. No Effect type appears in the main export's signatures.

Enforced by: review, and a type test of the main export.

## Every `any` is a leak

An `any` switches type checking off for every value that flows through it. Write the type you mean:

- A known shape gets a named type.
- An unknown shape is `unknown`, and it is decoded with Effect Schema or narrowed.
- A type that varies by caller is a generic constrained to what it really is (`<E extends HakuError>`, not `<E>`).

A type assertion (`as`, `<T>value`), a non-null assertion (`value!`) and `@ts-ignore` are hidden `any`s; narrow instead. `as const` and `satisfies` are allowed. An `any` coming from a third-party library is narrowed once, where it enters Haku's code.

Enforced by: oxlint's `typescript/no-explicit-any`, `typescript/no-unsafe-type-assertion`, `typescript/consistent-type-assertions`, `typescript/no-non-null-assertion`, `typescript/ban-ts-comment` and the `typescript/no-unsafe-*` rules.

## Outside Effect, throw only `Error`s, and handle every promise

Code outside Effect, such as console components and library glue, follows two rules:

- **Throw an `Error` or a subclass**, never a string or a plain object. Those have no stack trace and fail every `instanceof Error` check downstream.
- **Every promise is awaited, handled or marked `void`.** A promise nobody awaits loses its rejection. When fire-and-forget is the intent, write `void promise` and say why. Never pass an async function where a callback returning `void` is expected, such as an event listener or `forEach`.

Enforced by: oxlint's `typescript/only-throw-error`, `typescript/prefer-promise-reject-errors`, `typescript/no-floating-promises` and `typescript/no-misused-promises`.

## Effect Schema is the only validator

Effect Schema describes every shape that crosses a boundary: API requests and responses, configuration, database rows and responses from other services ([ADR 0001](adr/0001-effect-for-the-control-plane.md)). Data from outside is decoded where it enters, and code past that point works with the decoded type. Haku's code never imports Zod, even where a dependency uses it internally.

Enforced by: oxlint's `no-restricted-imports` for `zod`.

## Configuration has one owner

Each application reads its settings with Effect's `Config` in one layer that is built when the application starts. That layer is the only place that reads `process.env`, so a missing setting stops the process before any work starts. Secrets are read as `Redacted` values, so they never print.

Enforced by: oxlint's `node/no-process-env`, allowed only in the configuration layer.

## Global APIs have one owner

`process.env`, `fetch`, `Date`, timers, `Math.random` and `console` are reached only through Effect's services (`Config`, `HttpClient`, `Clock`, `Random`, `Effect.log*`) or through the one module that owns them. This is what lets tests control time and randomness, as the shared rules require.

Enforced by: oxlint's `no-restricted-globals`, `node/no-process-env` and `no-console`, each allowed only in its owner.

## Every database client comes from one layer

The PostgreSQL connection is built once, in the database layer that wraps Drizzle's Effect client, and everything else asks for that layer. Never create a pool, a Drizzle instance or a connection string by hand. A hand-built client skips the pool limits, logging and test isolation that the layer provides. Tests get their database from the shared test helper, which uses the same layer.

Enforced by: oxlint's `no-restricted-imports` for driver packages outside the database layer.

## Server state lives in TanStack Query

The console reads and changes data on the server through TanStack Query, never with `fetch` in a `useEffect`. A `useEffect` that fetches has no cache, no deduplication and no retry, and its failure is easily lost. Rules for local interface state are deferred ([#132](https://github.com/hotkeyemail/haku/issues/132)).

Enforced by: the `fetch` restriction above, and review.

## User interfaces

These rules apply to every Haku interface: the console, the marketing site and any future app. The visual language and the "Mistakes to avoid" are in the [design guide](design.md).

- **Use `Text` for every visible string.** `variant` picks the role and `level` (1 to 6) is required for `heading` and `kicker`. To change the element, pass `render`, as on every Base UI component. There is no `as` prop.
- **Inside a component, compose `textVariants`,** never raw `text-*` classes. Only the `Text` module writes size and colour classes.
- **Join class names with `cn`.**
- **Build on Base UI** for behaviour and accessibility, and restyle in place.
- **Use theme values only.** The lint rejects arbitrary values, raw palette colours, `rounded-*`, `shadow-*`, spacing off the scale, fractional sizing steps and unknown classes, with or without a Tailwind `!` modifier. Outside `packages/ui/src/components` it also rejects `fg-*`: an app colours text and icons with `<Text tone>`.
- **Suppress a rule only on one line, with the reason:**

```tsx
// oxlint-disable-next-line better-tailwindcss/no-restricted-classes -- width is set by the embed provider
<iframe className="w-[640px]" />
```

Enforced by: oxlint (`better-tailwindcss/no-unknown-classes`, `better-tailwindcss/no-restricted-classes`, `jsx-a11y`), run over `packages/ui` (its `src` and tests) and `apps/www` (its `src`, `test` and configuration), the type check for `level`, and review.

---

**haku.** · Open source. Isolated by design. On demand.
