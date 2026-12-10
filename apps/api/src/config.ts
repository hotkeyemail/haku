/** Validated deployment settings for the control-plane commands. */

import { Config, Data, Effect, Schema } from "effect";

class InvalidSetting extends Data.TaggedError("InvalidSetting")<{
  message: string;
  cause: unknown;
}> {}

const setting = <A>(name: string, schema: Schema.ConstraintCodec<A, unknown>) =>
  Config.schema(schema, name).pipe(
    Effect.mapError(
      (cause) => new InvalidSetting({ message: `Missing or invalid setting ${name}`, cause }),
    ),
  );

/** The registry connection URL, including any credentials. */
export const registryUrl = setting(
  "HAKU_REGISTRY_URL",
  Schema.Redacted(Schema.String.check(Schema.isPattern(/^postgres(?:ql)?:\/\//))),
);

const atom = "[A-Za-z0-9!#$%&'*+/=?^_`{|}~-]+";
const label = "[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?";
const domain = `${label}(?:\\.${label})*`;
const emailAddress = Schema.String.check(
  Schema.isMaxLength(254),
  Schema.isPattern(new RegExp(`^(?=.{1,64}@)${atom}(?:\\.${atom})*@${domain}(?![\\s\\S])`)),
);

/** A domain name in its ASCII form, so an internationalized label is written as `xn--`. */
export const domainName = Schema.String.check(
  Schema.isMaxLength(253),
  Schema.isPattern(new RegExp(`^${domain}(?![\\s\\S])`)),
);

const computeUrl = Schema.URLFromString.check(
  Schema.makeFilter(
    (url) =>
      (url.protocol === "http:" || url.protocol === "https:") && !url.username && !url.password,
  ),
);

/** The private origin of Compute, which the control-plane commands call. */
export const computeUrlSetting = setting("HAKU_COMPUTE_URL", computeUrl);

/** The control-plane token that Compute accepts for mail account and DKIM operations. */
export const controlPlaneSecretSetting = setting(
  "HAKU_CONTROL_PLANE_SECRET",
  Schema.Redacted(Schema.String.check(Schema.isPattern(/^[a-fA-F0-9]{64}(?![\s\S])/))),
);

/** All seed inputs, decoded before the registry transaction starts. */
export const seedConfig = Effect.all({
  instanceId: setting("HAKU_SEED_INSTANCE_ID", Schema.String.check(Schema.isUUID())),
  address: setting("HAKU_SEED_MAIL_ADDRESS", emailAddress),
  computeUrl: computeUrlSetting,
  secret: controlPlaneSecretSetting,
  password: setting(
    "HAKU_SEED_MAIL_PASSWORD",
    Schema.Redacted(
      Schema.String.check(
        Schema.isMinLength(1),
        Schema.makeFilter((password) => new TextEncoder().encode(password).length <= 1024),
      ),
    ),
  ),
});
