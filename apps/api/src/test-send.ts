/** Queues a Test Send through Compute and waits for its durable registry result. */

import { and, eq, sql } from "drizzle-orm";
import { Console, Data, Effect, Schema } from "effect";
import { SecureRandom } from "effect/crypto";
import { FetchHttpClient, HttpClient, HttpClientRequest, HttpClientResponse } from "effect/http";

import { type controlPlaneConfig, domainName, emailAddress, type testSendConfig } from "./config";
import { Registry } from "./database";
import { domains, sendingCatalog, testSendResults } from "./schema";

class TestSendFailed extends Data.TaggedError("TestSendFailed")<{
  message: string;
  cause?: unknown;
}> {}

const usage = "Usage: sending test --domain DOMAIN --from ADDRESS --to ADDRESS [--connection NAME]";
const connectionName = Schema.String.check(Schema.isPattern(/^[A-Za-z0-9_-]+(?![\s\S])/));
const testArguments = Schema.Struct({
  "--domain": domainName,
  "--from": emailAddress,
  "--to": emailAddress,
  "--connection": Schema.optionalKey(connectionName),
});

const testIdSchema = Schema.String.check(Schema.isUUID());
const ticket = Schema.Struct({ test_id: testIdSchema });
const computeRefusal = Schema.Struct({
  error: Schema.Literals([
    "dkim_no_active_selector",
    "dkim_kek_missing",
    "dkim_kek_mismatch",
    "dkim_unavailable",
  ]),
});
const externalSettings = Schema.Struct({
  kind: Schema.Literal("external_smtp"),
  host: Schema.String,
  port: Schema.Number,
  tls: Schema.Literals(["implicit_tls", "starttls"]),
  username: Schema.String,
});
const settings = Schema.Union([
  externalSettings,
  Schema.Struct({ kind: Schema.Literal("haku_relay") }),
]);
const catalogRows = Schema.Array(
  Schema.Struct({
    instanceId: Schema.String.check(Schema.isUUID()),
    workerReporting: Schema.Boolean,
    stale: Schema.Boolean,
    candidate: Schema.NullOr(connectionName),
    settings: Schema.NullOr(settings),
  }),
);

/** All Test Send states shown to the Administrator. */
export const testSendState = Schema.Literals([
  "queued",
  "running",
  "passed",
  "failed",
  "interrupted",
]);

const resultSelection = {
  state: testSendResults.state,
  connection: testSendResults.connectionName,
  settings: testSendResults.connectionSettings,
  stage: testSendResults.failedStage,
  reason: testSendResults.failureReason,
  code: testSendResults.smtpCode,
  enhancedStatus: testSendResults.enhancedStatus,
  summary: testSendResults.smtpReplySummary,
  deliveryUncertain: testSendResults.deliveryUncertain,
  activated: testSendResults.activated,
  activationFailureReason: testSendResults.activationFailureReason,
};

const resultRows = Schema.Array(
  Schema.Struct({
    state: testSendState,
    connection: connectionName,
    settings,
    stage: Schema.NullOr(Schema.String),
    reason: Schema.NullOr(Schema.String),
    code: Schema.NullOr(Schema.Number),
    enhancedStatus: Schema.NullOr(Schema.String),
    summary: Schema.NullOr(Schema.String),
    deliveryUncertain: Schema.Boolean,
    activated: Schema.Boolean,
    activationFailureReason: Schema.NullOr(Schema.String),
  }),
);

const parseTestArgs = Effect.fn("parseTestArgs")(function* (args: readonly string[]) {
  const values = new Map<string, string>();
  for (let index = 0; index < args.length; index += 2) {
    const key = args[index];
    const value = args[index + 1];
    if (!key || !Object.hasOwn(testArguments.fields, key) || !value || values.has(key)) {
      return yield* new TestSendFailed({ message: usage });
    }
    values.set(key, value);
  }
  return yield* Schema.decodeUnknownEffect(testArguments)(Object.fromEntries(values)).pipe(
    Effect.mapError((cause) => new TestSendFailed({ message: usage, cause })),
  );
});

const selectCandidate = Effect.fn("selectCandidate")(function* (
  domain: string,
  requested: string | undefined,
  staleSeconds: number,
) {
  const registry = yield* Registry;
  const candidate = sql<string | null>`coalesce(
    ${requested ?? null}::text,
    ${sendingCatalog.assignments} -> (${domains.instanceId}::text) -> 'domains' ->> ${domains.name},
    ${sendingCatalog.assignments} -> (${domains.instanceId}::text) ->> 'default'
  )`;
  const [row] = yield* registry
    .select({
      instanceId: domains.instanceId,
      workerReporting: sql<boolean>`${sendingCatalog.singleton} IS NOT NULL`,
      stale: sql<boolean>`coalesce(
        ${sendingCatalog.refreshedAt} < clock_timestamp() - make_interval(secs => ${staleSeconds}),
        false
      )`,
      candidate,
      settings: sql<unknown>`${sendingCatalog.connections} -> (${candidate})`,
    })
    .from(domains)
    .leftJoin(sendingCatalog, eq(sendingCatalog.singleton, true))
    .where(eq(domains.name, domain))
    .pipe(
      Effect.flatMap(Schema.decodeUnknownEffect(catalogRows)),
      Effect.mapError(
        (cause) => new TestSendFailed({ message: "Could not read the sending catalog", cause }),
      ),
    );
  if (!row) {
    return yield* new TestSendFailed({ message: "Domain is absent from the Platform Registry" });
  }
  if (!row.workerReporting) {
    return yield* new TestSendFailed({
      message: "Worker has not published a Sending Connection catalog",
    });
  }
  if (!row.candidate) {
    return yield* new TestSendFailed({
      message: "No desired Sending Connection. Specify --connection.",
    });
  }
  if (!row.settings) {
    return yield* new TestSendFailed({ message: `Unknown Sending Connection ${row.candidate}` });
  }
  if (row.settings.kind === "haku_relay") {
    return yield* new TestSendFailed({
      message: "Test Send currently supports external SMTP connections",
    });
  }
  if (row.stale) {
    yield* Effect.logWarning("Sending Connection catalog is stale");
  }
  return { instanceId: row.instanceId, connection: row.candidate };
});

/**
 * Explains why Compute queued nothing. Compute names a refusal that its status does not, so a
 * status shared with a rejected request body is never read as that refusal.
 */
const refused = Effect.fn("refused")(function* (
  testId: string,
  response: HttpClientResponse.HttpClientResponse,
) {
  const code = yield* HttpClientResponse.schemaBodyJson(computeRefusal)(response).pipe(
    Effect.map(({ error }) => error),
    Effect.orElseSucceed(() => null),
  );
  if (code !== null) {
    return yield* new TestSendFailed({
      message: `Domain DKIM signing unavailable (${code})`,
    });
  }
  if (response.status === 404) {
    return yield* new TestSendFailed({ message: "Domain or sending Mail Account was not found" });
  }
  if (response.status === 412) {
    return yield* new TestSendFailed({
      message: "The Domain owner or external SMTP connection changed before queueing",
    });
  }
  return yield* new TestSendFailed({
    message: `Compute could not queue Test Send ${testId} (HTTP ${response.status})`,
  });
});

const queueTest = Effect.fn("queueTest")(function* (
  configuration: Effect.Success<typeof controlPlaneConfig>,
  input: {
    test_id: string;
    expected_instance_id: string;
    domain: string;
    from: string;
    to: string;
    connection: string;
  },
) {
  const client = yield* HttpClient.HttpClient;
  const request = yield* HttpClientRequest.post(
    new URL("/internal/sending/test", configuration.computeUrl),
  ).pipe(
    HttpClientRequest.bearerToken(configuration.secret),
    HttpClientRequest.bodyJson(input),
    Effect.mapError(
      (cause) => new TestSendFailed({ message: "Could not encode the Test Send request", cause }),
    ),
  );
  const response = yield* client.execute(request).pipe(
    Effect.provideService(FetchHttpClient.RequestInit, { redirect: "error" }),
    Effect.timeout("30 seconds"),
    Effect.mapError(
      (cause) =>
        new TestSendFailed({
          message: `Could not confirm queueing Test Send ${input.test_id}`,
          cause,
        }),
    ),
  );
  if (response.status !== 202 && response.status !== 409) {
    return yield* refused(input.test_id, response);
  }
  const { test_id: id } = yield* HttpClientResponse.schemaBodyJson(ticket)(response).pipe(
    Effect.mapError(
      (cause) =>
        new TestSendFailed({ message: `Invalid response for Test Send ${input.test_id}`, cause }),
    ),
  );
  if (response.status === 409) {
    return yield* new TestSendFailed({
      message: `Test Send ${id} is already running for this Domain`,
    });
  }
  return id;
});

const readResult = Effect.fn("readTestResult")(function* (id: string, instanceId: string) {
  const registry = yield* Registry;
  const [result] = yield* registry
    .select(resultSelection)
    .from(testSendResults)
    .where(and(eq(testSendResults.testId, id), eq(testSendResults.instanceId, instanceId)))
    .pipe(
      Effect.flatMap(Schema.decodeUnknownEffect(resultRows)),
      Effect.mapError(
        (cause) => new TestSendFailed({ message: `Could not read Test Send ${id}`, cause }),
      ),
    );
  return result;
});

const waitForTest = Effect.fn("waitForTest")(function* (id: string, instanceId: string) {
  for (;;) {
    const result = yield* readResult(id, instanceId);
    if (result && result.state !== "queued" && result.state !== "running") {
      return result;
    }
    yield* Effect.sleep("1 second");
  }
});

/** Resolves a candidate, queues it as the Administrator, and prints its terminal result. */
export const sendingTest = Effect.fn("sendingTest")(function* (
  args: readonly string[],
  configuration: Effect.Success<typeof testSendConfig>,
) {
  const input = yield* parseTestArgs(args);
  const domain = input["--domain"].toLowerCase();
  const from = input["--from"];
  if (from.slice(from.lastIndexOf("@") + 1).toLowerCase() !== domain) {
    return yield* new TestSendFailed({
      message: "The sending Mail Account must belong to the Domain",
    });
  }
  const { instanceId, connection } = yield* selectCandidate(
    domain,
    input["--connection"],
    configuration.staleSeconds,
  );
  const testId = yield* SecureRandom.SecureRandom.use((random) => random.uuidV4());
  const id = yield* queueTest(configuration.compute, {
    test_id: testId,
    expected_instance_id: instanceId,
    domain,
    from,
    to: input["--to"],
    connection,
  });
  yield* Console.log(`Queued Test Send ${id}`);
  const result = yield* waitForTest(id, instanceId).pipe(
    Effect.timeoutOrElse({
      duration: "60 seconds",
      orElse: () =>
        Effect.fail(new TestSendFailed({ message: `Stopped waiting for Test Send ${id}` })),
    }),
  );
  const { settings: connectionSettings } = result;
  // Output never repeats a configured credential. Worker has already removed both from the summary.
  const diagnosticSettings =
    connectionSettings.kind === "external_smtp"
      ? { ...connectionSettings, username: "[redacted]" }
      : connectionSettings;
  yield* Console.log(JSON.stringify({ testId: id, ...result, settings: diagnosticSettings }));
  if (result.state !== "passed" || !result.activated) {
    return yield* new TestSendFailed({
      message: `Test Send ${id} finished without activating the connection`,
    });
  }
});
