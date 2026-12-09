/** Reports sending configuration for Domains from the Platform Registry. */

import { and, eq, sql } from "drizzle-orm";
import { Console, Data, Effect, Schema } from "effect";

import { runCommand } from "./command";
import { registryUrl } from "./config";
import { Registry, registryLayer } from "./database";
import { domains, sendingActivations, sendingCatalog } from "./schema";

class SendingStatusFailed extends Data.TaggedError("SendingStatusFailed")<{
  message: string;
  cause: unknown;
}> {}

class InvalidSendingCommand extends Data.TaggedError("InvalidSendingCommand")<{
  message: string;
}> {}

const statusRows = Schema.Array(
  Schema.Struct({
    domain: Schema.String,
    active: Schema.NullOr(Schema.String),
    desired: Schema.NullOr(Schema.String),
    workerReporting: Schema.Boolean,
  }),
);

const sendingStatus = Effect.gen(function* () {
  const registry = yield* Registry;
  const rows = yield* registry
    .select({
      domain: domains.name,
      active: sendingActivations.connectionName,
      desired: sql<string | null>`coalesce(
        ${sendingCatalog.assignments} -> (${domains.instanceId}::text) -> 'domains' ->> ${domains.name},
        ${sendingCatalog.assignments} -> (${domains.instanceId}::text) ->> 'default'
      )`,
      workerReporting: sql<boolean>`${sendingCatalog.singleton} IS NOT NULL`,
    })
    .from(domains)
    .leftJoin(
      sendingActivations,
      and(
        eq(sendingActivations.domain, domains.name),
        eq(sendingActivations.instanceId, domains.instanceId),
      ),
    )
    .leftJoin(sendingCatalog, eq(sendingCatalog.singleton, true))
    .orderBy(domains.name)
    .pipe(
      Effect.flatMap(Schema.decodeUnknownEffect(statusRows)),
      Effect.mapError(
        (cause) =>
          new SendingStatusFailed({
            message: "Could not read sending status from the Platform Registry",
            cause,
          }),
      ),
    );

  for (const { domain, active, desired, workerReporting } of rows) {
    const assignment = workerReporting ? (desired ?? "none") : "unknown (worker not reporting)";
    const pending = workerReporting && active !== desired ? " (pending_test)" : "";
    yield* Console.log(`${domain}  active: ${active ?? "none"}  desired: ${assignment}${pending}`);
  }
});

await runCommand(
  Effect.gen(function* () {
    const [command, ...args] = process.argv.slice(2);
    if (command !== "status" || args.length !== 0) {
      return yield* new InvalidSendingCommand({ message: "Usage: sending status" });
    }
    const url = yield* registryUrl;
    yield* sendingStatus.pipe(Effect.provide(registryLayer(url)));
  }),
);
