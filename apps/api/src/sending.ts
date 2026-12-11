/** Reports sending configuration for Domains from the Platform Registry. */

import { and, eq, sql } from "drizzle-orm";
import { Console, Data, Effect, Schema } from "effect";
import { SecureRandom } from "effect/crypto";
import { FetchHttpClient } from "effect/http";

import { runCommand } from "./command";
import { registryUrl, sendingStaleSeconds, testSendConfig } from "./config";
import { Registry, registryLayer } from "./database";
import { domains, sendingCatalog, sendingReadiness, testSendResults } from "./schema";
import { sendingTest, testSendState } from "./test-send";
import { inspectQueue, queueSummary } from "./sending-diagnostics";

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
    // Null when the Domain has no Sending Activation under its owning Instance.
    readiness: Schema.NullOr(Schema.String),
    verifiedAgeSeconds: Schema.NullOr(Schema.Number),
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

/** Formats an age for an Administrator, such as `45s`, `3m 12s` or `2h 5m`. */
const formatAge = (seconds: number) => {
  if (seconds < 60) {
    return `${seconds}s`;
  }
  if (seconds < 3600) {
    return `${Math.floor(seconds / 60)}m ${seconds % 60}s`;
  }
  return `${Math.floor(seconds / 3600)}h ${Math.floor((seconds % 3600) / 60)}m`;
};

/**
 * Says `ready`, or why the activation is not ready. An age past the threshold is `stale`; a
 * stale activation that is also not ready keeps both reasons.
 */
const readinessText = (
  readiness: string | null,
  ageSeconds: number | null,
  staleSeconds: number,
) => {
  const stale =
    ageSeconds !== null && ageSeconds > staleSeconds ? `stale (${formatAge(ageSeconds)})` : null;
  if (readiness === "ready") {
    return stale ?? "ready";
  }
  return [`not_ready (${readiness ?? "no_activation"})`, stale].filter(Boolean).join(", ");
};

const sendingStatus = Effect.fn("sendingStatus")(function* (staleSeconds: number) {
  const registry = yield* Registry;
  const rows = yield* registry
    .select({
      domain: domains.name,
      active: sendingReadiness.connectionName,
      readiness: sendingReadiness.readiness,
      verifiedAgeSeconds: sql<number | null>`floor(
        extract(epoch FROM clock_timestamp() - ${sendingReadiness.verifiedAt})
      )::integer`,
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
      sendingReadiness,
      and(
        eq(sendingReadiness.domain, domains.name),
        eq(sendingReadiness.instanceId, domains.instanceId),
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

  for (const {
    domain,
    active,
    desired,
    workerReporting,
    readiness,
    verifiedAgeSeconds,
    lastTest,
  } of rows) {
    const assignment = workerReporting ? (desired ?? "none") : "unknown (worker not reporting)";
    const pending = workerReporting && active !== desired ? " (pending_test)" : "";
    const state = readinessText(readiness, verifiedAgeSeconds, staleSeconds);
    const test = lastTest
      ? `  last test: ${lastTest.state} ${lastTest.id}${lastTest.reason ? ` (${lastTest.reason})` : ""}`
      : "";
    yield* Console.log(
      `${domain}  active: ${active ?? "none"}  desired: ${assignment}${pending}  readiness: ${state}${test}`,
    );
  }
  yield* queueSummary();
});

await runCommand(
  Effect.gen(function* () {
    const [command, ...args] = process.argv.slice(2);
    const url = yield* registryUrl;
    if (command === "status" && args.length === 0) {
      // Decoding the threshold before the registry layer connects keeps bad settings out of the registry.
      const staleSeconds = yield* sendingStaleSeconds;
      return yield* sendingStatus(staleSeconds).pipe(Effect.provide(registryLayer(url)));
    }
    if (command === "queue" && args.length === 0) {
      return yield* inspectQueue(null).pipe(Effect.provide(registryLayer(url)));
    }
    if (command === "inspect" && args.length === 1 && args[0] !== undefined) {
      return yield* inspectQueue(args[0]).pipe(Effect.provide(registryLayer(url)));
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
    return yield* new InvalidSendingCommand({
      message: "Usage: sending status | sending queue | sending inspect <id> | sending test",
    });
  }),
);
