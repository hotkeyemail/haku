/** Provisions a local instance, its route and a mail account through Compute. */

import { eq } from "drizzle-orm";
import { Data, Effect, Redacted, Schema } from "effect";
import { FetchHttpClient, HttpClient, HttpClientRequest, HttpClientResponse } from "effect/http";

import { runCommand } from "./command";
import { registryUrl, seedConfig } from "./config";
import { Registry, registryLayer } from "./database";
import { domains, instances } from "./schema";

class DomainOwnedByAnotherInstance extends Data.TaggedError("DomainOwnedByAnotherInstance")<{
  message: string;
}> {}

class RegistryWriteFailed extends Data.TaggedError("RegistryWriteFailed")<{
  message: string;
  cause?: unknown;
}> {}

class ComputeRequestFailed extends Data.TaggedError("ComputeRequestFailed")<{
  message: string;
  cause?: unknown;
}> {}

const domainOwners = Schema.Array(
  Schema.Struct({
    instanceId: Schema.String.check(Schema.isUUID()),
  }),
);

const registerDomain = Effect.fn("registerDomain")(function* (instanceId: string, domain: string) {
  const registry = yield* Registry;
  yield* registry
    .transaction((transaction) =>
      Effect.gen(function* () {
        yield* transaction.insert(instances).values({ id: instanceId }).onConflictDoNothing();
        yield* transaction
          .insert(domains)
          .values({ name: domain, instanceId })
          .onConflictDoNothing();

        const rows = yield* transaction
          .select({ instanceId: domains.instanceId })
          .from(domains)
          .where(eq(domains.name, domain));
        const [owner] = yield* Schema.decodeUnknownEffect(domainOwners)(rows);

        if (owner?.instanceId !== instanceId) {
          return yield* new DomainOwnedByAnotherInstance({
            message: "The seed domain already belongs to another instance",
          });
        }
      }),
    )
    .pipe(
      Effect.mapError((cause) =>
        cause instanceof DomainOwnedByAnotherInstance
          ? cause
          : new RegistryWriteFailed({
              message: "Could not write the seed instance and domain",
              cause,
            }),
      ),
    );
});

const createMailAccount = Effect.fn("createMailAccount")(function* (
  configuration: Effect.Success<typeof seedConfig>,
) {
  const client = yield* HttpClient.HttpClient;
  const request = yield* HttpClientRequest.post(
    new URL("/internal/mail-accounts", configuration.computeUrl),
  ).pipe(
    HttpClientRequest.bearerToken(configuration.secret),
    HttpClientRequest.bodyJson({
      address: configuration.address,
      password: Redacted.value(configuration.password),
    }),
    Effect.mapError(
      (cause) =>
        new ComputeRequestFailed({ message: "Could not encode the Compute request", cause }),
    ),
  );
  const response = yield* client.execute(request).pipe(
    Effect.provideService(FetchHttpClient.RequestInit, { redirect: "error" }),
    Effect.timeout("30 seconds"),
    Effect.mapError(
      (cause) => new ComputeRequestFailed({ message: "Could not reach the Compute API", cause }),
    ),
  );

  if (response.status !== 200 && response.status !== 201) {
    return yield* new ComputeRequestFailed({
      message: `Compute rejected mail account creation (HTTP ${response.status})`,
    });
  }
  return yield* HttpClientResponse.schemaBodyJson(Schema.Struct({ created: Schema.Boolean }))(
    response,
  ).pipe(
    Effect.mapError(
      (cause) => new ComputeRequestFailed({ message: "Invalid Compute API response", cause }),
    ),
  );
});

await runCommand(
  Effect.gen(function* () {
    const configuration = yield* seedConfig;
    const url = yield* registryUrl;
    const separator = configuration.address.lastIndexOf("@");
    const domain = configuration.address.slice(separator + 1).toLowerCase();

    yield* registerDomain(configuration.instanceId.toLowerCase(), domain).pipe(
      Effect.provide(registryLayer(url)),
    );

    const result = yield* createMailAccount(configuration);
    yield* Effect.logInfo(
      result.created ? "Created the seed mail account" : "Seed mail account already exists",
    );
  }).pipe(Effect.provide(FetchHttpClient.layer)),
);
