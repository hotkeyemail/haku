# Effect as the foundation of the TypeScript control plane

The control plane (console, API, CLI if TypeScript, SDK) is written with Effect, and Effect Schema is the only validation library in Haku's own code. We chose Effect for typed errors, dependency injection and resource safety across the whole product layer, rather than adopting Zod for validation alone.

## Considered Options

- **Zod only**: the default pairing for Hono and Better Auth, lighter to adopt, but leaves error handling, services and retries untyped and ad hoc.
- **Effect and Zod together**: rejected because Effect Schema overlaps Zod, and two schema languages would mean two ways to describe the same resource model.

## Consequences

- Effect is a codebase-wide style, not a library at the edges: contributors need to know it, and it is expensive to remove later.
- The management API uses Effect HttpApi instead of Hono: one declaration produces the server, the typed SDK client and the OpenAPI document. Hono was the obvious alternative (larger middleware ecosystem, first-class Workers support) and still works with Effect Schema through Standard Schema, but would mean assembling the SDK and OpenAPI generation by hand.
- Better Auth stays, mounted as a plain request handler, with its calls wrapped in Effect.
- Zod may still appear transitively (Better Auth uses it internally), but it is not imported by Haku code.
