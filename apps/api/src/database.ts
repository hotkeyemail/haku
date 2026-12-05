/** Shared Effect layer for the control plane's Drizzle client. */

import { PgClient } from "@effect/sql-pg";
import { makeWithDefaults } from "drizzle-orm/effect-postgres";
import { Context, Data, Effect, Layer, Redacted } from "effect";

class RegistryUnavailable extends Data.TaggedError("RegistryUnavailable")<{
  message: string;
  cause: unknown;
}> {}

/** The PostgreSQL client used by control-plane commands. */
export class Registry extends Context.Service<
  Registry,
  Effect.Success<ReturnType<typeof makeWithDefaults>>
>()("haku/Registry") {}

/** Builds one Drizzle client with a scoped PostgreSQL pool. */
export const registryLayer = (url: Redacted.Redacted<string>) =>
  Layer.effect(Registry, makeWithDefaults()).pipe(
    Layer.provide(PgClient.layer({ url })),
    Layer.catch((cause) =>
      Layer.effect(
        Registry,
        Effect.fail(
          new RegistryUnavailable({
            cause,
            message: "Could not connect to PostgreSQL using HAKU_REGISTRY_URL",
          }),
        ),
      ),
    ),
  );
