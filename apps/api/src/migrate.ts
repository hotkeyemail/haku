/** Applies the control plane's Drizzle migrations. */

import { fileURLToPath } from "node:url";
import { migrate } from "drizzle-orm/effect-postgres/migrator";
import { Data, Effect } from "effect";

import { runCommand } from "./command";
import { registryUrl } from "./config";
import { Registry, registryLayer } from "./database";

class RegistryMigrationFailed extends Data.TaggedError("RegistryMigrationFailed")<{
  message: string;
  cause: unknown;
}> {}

const migrateRegistry = Effect.gen(function* () {
  const registry = yield* Registry;
  yield* migrate(registry, {
    migrationsFolder: fileURLToPath(new URL("../drizzle/", import.meta.url)),
  }).pipe(
    Effect.mapError(
      (cause) =>
        new RegistryMigrationFailed({
          cause,
          message: "Could not apply the platform registry migrations",
        }),
    ),
  );
});

await runCommand(
  Effect.gen(function* () {
    const url = yield* registryUrl;
    yield* migrateRegistry.pipe(Effect.provide(registryLayer(url)));
  }),
);
