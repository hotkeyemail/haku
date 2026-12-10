/**
 * Manages a domain's DKIM selectors through Compute: stage, activate, discard, revoke, mark-removed,
 * switch mode and status. Each command prints the domain's state after the change as JSON.
 *
 * Usage: bun src/dkim.ts <action> --instance <uuid> --domain <domain> [--selector <name>]
 *        [--force] [--mode provider|haku]
 */

import { parseArgs } from "node:util";
import { Data, Effect, Redacted, Schema } from "effect";
import { FetchHttpClient, HttpClient, HttpClientRequest, HttpClientResponse } from "effect/http";

import { runCommand } from "./command";
import { computeUrlSetting, controlPlaneSecretSetting, domainName } from "./config";

class InvalidArguments extends Data.TaggedError("InvalidArguments")<{
  message: string;
}> {}

class ComputeRequestFailed extends Data.TaggedError("ComputeRequestFailed")<{
  message: string;
  cause?: unknown;
}> {}

/** The control-plane actions, with the action names Compute's contract uses. */
const actions = {
  status: "status",
  stage: "stage",
  activate: "activate",
  discard: "discard",
  revoke: "revoke",
  "mark-removed": "mark_removed",
  mode: "set_mode",
} as const;

type Action = keyof typeof actions;

/** Actions that name the selector they change. */
const selectorActions: ReadonlySet<Action> = new Set([
  "activate",
  "discard",
  "revoke",
  "mark-removed",
]);

const modes = { provider: "provider_managed", haku: "haku_managed" } as const;

type Mode = keyof typeof modes;

const instanceId = Schema.String.check(Schema.isUUID());

const DkimSelector = Schema.Struct({
  name: Schema.String,
  state: Schema.String,
  dns_name: Schema.String,
  txt_value: Schema.String,
  private_key_present: Schema.Boolean,
  disposition: Schema.NullOr(Schema.String),
  remove_dns_after: Schema.NullOr(Schema.Number),
});

/** The domain's state after a change, as Compute returns it. */
const DkimDomain = Schema.Struct({
  domain: Schema.String,
  mode: Schema.String,
  key_encryption_key: Schema.String,
  selectors: Schema.Array(DkimSelector),
});

const ComputeRefusal = Schema.Struct({ error: Schema.String });

/** Parses the command line, or fails with the reason it cannot be run. */
const parseCommand = Effect.fn("parseCommand")(function* (args: ReadonlyArray<string>) {
  const parsed = yield* Effect.try({
    try: () =>
      parseArgs({
        args: [...args],
        allowPositionals: true,
        strict: true,
        options: {
          instance: { type: "string" },
          domain: { type: "string" },
          selector: { type: "string" },
          mode: { type: "string" },
          force: { type: "boolean", default: false },
        },
      }),
    catch: () => new InvalidArguments({ message: "Unknown or malformed option" }),
  });
  const [action] = parsed.positionals;
  if (!isAction(action)) {
    return yield* new InvalidArguments({
      message:
        "The action must be one of status, stage, activate, discard, revoke, mark-removed or mode",
    });
  }
  const { instance, domain, selector, mode, force } = parsed.values;
  if (instance === undefined || domain === undefined) {
    return yield* new InvalidArguments({ message: "--instance and --domain are required" });
  }
  if (selectorActions.has(action) && selector === undefined) {
    return yield* new InvalidArguments({ message: `${action} needs --selector` });
  }
  const chosenMode = isMode(mode) ? modes[mode] : undefined;
  if (action === "mode" && chosenMode === undefined) {
    return yield* new InvalidArguments({ message: "mode needs --mode provider or --mode haku" });
  }
  const validInstance = yield* Schema.decodeUnknownEffect(instanceId)(instance).pipe(
    Effect.mapError(() => new InvalidArguments({ message: "--instance must be a UUID" })),
  );
  const validDomain = yield* Schema.decodeUnknownEffect(domainName)(domain.toLowerCase()).pipe(
    Effect.mapError(() => new InvalidArguments({ message: "--domain must be a domain name" })),
  );
  return {
    action: actions[action],
    instance_id: validInstance,
    domain: validDomain,
    ...(selector === undefined ? {} : { selector }),
    ...(action === "mark-removed" ? { force } : {}),
    ...(action === "mode" && chosenMode !== undefined ? { mode: chosenMode } : {}),
  };
});

function isAction(value: string | undefined): value is Action {
  return value !== undefined && Object.hasOwn(actions, value);
}

function isMode(value: string | undefined): value is Mode {
  return value !== undefined && Object.hasOwn(modes, value);
}

const sendCommand = Effect.fn("sendCommand")(function* (
  body: Effect.Success<ReturnType<typeof parseCommand>>,
) {
  const computeUrl = yield* computeUrlSetting;
  const secret = yield* controlPlaneSecretSetting;
  const client = yield* HttpClient.HttpClient;
  const request = yield* HttpClientRequest.post(new URL("/internal/dkim", computeUrl)).pipe(
    HttpClientRequest.bearerToken(Redacted.value(secret)),
    HttpClientRequest.bodyJson(body),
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
  if (response.status !== 200) {
    const reason = yield* HttpClientResponse.schemaBodyJson(ComputeRefusal)(response).pipe(
      Effect.map((refusal) => refusal.error),
      Effect.orElseSucceed(() => "unreadable"),
    );
    const detail =
      reason === "unreadable" ? yield* response.text.pipe(Effect.orElseSucceed(() => "")) : "";
    return yield* new ComputeRequestFailed({
      message: `Compute refused the DKIM request: ${reason} ${detail.slice(0, 200)} (HTTP ${response.status})`,
    });
  }
  return yield* HttpClientResponse.schemaBodyJson(DkimDomain)(response).pipe(
    Effect.mapError(
      (cause) => new ComputeRequestFailed({ message: "Invalid Compute API response", cause }),
    ),
  );
});

await runCommand(
  Effect.gen(function* () {
    const body = yield* parseCommand(process.argv.slice(2));
    const domain = yield* sendCommand(body);
    process.stdout.write(`${JSON.stringify(domain, null, 2)}\n`);
  }).pipe(Effect.provide(FetchHttpClient.layer)),
);
