/** Reports sending configuration for Domains from the Platform Registry. */

import { and, eq, sql } from "drizzle-orm";
import { Console, Data, Effect, Schema } from "effect";
import { SecureRandom } from "effect/crypto";
import { FetchHttpClient } from "effect/http";

import { runCommand } from "./command";
import { registryUrl, testSendConfig } from "./config";
import { Registry, registryLayer } from "./database";
import { domains, sendingActivations, sendingCatalog, testSendResults } from "./schema";
import { sendingTest, testSendState } from "./test-send";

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
    lastTest: Schema.NullOr(
      Schema.Struct({
        id: Schema.String.check(Schema.isUUID()),
        state: testSendState,
        activated: Schema.Boolean,
        reason: Schema.NullOr(Schema.String),
      }),
    ),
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
      lastTest: sql<unknown>`(
        SELECT jsonb_build_object(
          'id', ${testSendResults.testId}, 'state', ${testSendResults.state},
          'activated', ${testSendResults.activated}, 'reason',
          coalesce(${testSendResults.activationFailureReason}, ${testSendResults.failureReason})
        )
        FROM ${testSendResults}
        WHERE ${testSendResults.domain} = ${domains.name}
          AND ${testSendResults.instanceId} = ${domains.instanceId}
        ORDER BY ${testSendResults.createdAt} DESC, ${testSendResults.testId} DESC LIMIT 1
      )`,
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

  for (const { domain, active, desired, workerReporting, lastTest } of rows) {
    const assignment = workerReporting ? (desired ?? "none") : "unknown (worker not reporting)";
    const pending = workerReporting && active !== desired ? " (pending_test)" : "";
    const test = lastTest
      ? `  last test: ${lastTest.state} ${lastTest.id}${lastTest.reason ? ` (${lastTest.reason})` : ""}`
      : "";
    yield* Console.log(
      `${domain}  active: ${active ?? "none"}  desired: ${assignment}${pending}${test}`,
    );
  }
});

await runCommand(
  Effect.gen(function* () {
    const [command, ...args] = process.argv.slice(2);
    const url = yield* registryUrl;
    if (command === "status" && args.length === 0) {
      return yield* sendingStatus.pipe(Effect.provide(registryLayer(url)));
    }
    if (command === "test") {
      // Building the registry layer connects, so every setting is read before it.
      const configuration = yield* testSendConfig;
      return yield* sendingTest(args, configuration).pipe(
        Effect.provide(registryLayer(url)),
        Effect.provide(FetchHttpClient.layer),
        Effect.provide(SecureRandom.layerWebCrypto),
      );
    }
    return yield* new InvalidSendingCommand({ message: "Usage: sending status | sending test" });
  }),
);
