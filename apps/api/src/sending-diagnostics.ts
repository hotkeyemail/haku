/** Redacted sending diagnostics from the Platform Registry. */
import { and, eq, isNotNull, or, sql } from "drizzle-orm";
import { Console, Data, Effect, Schema } from "effect";
import { Registry } from "./database";
import { instanceOutboxFlags, instances, jobs } from "./schema";

/** Maximum number of Jobs printed by a queue command. */
const QUEUE_LIMIT = 100;
class DiagnosticsNotFound extends Data.TaggedError("DiagnosticsNotFound")<{ message: string }> {}
class DiagnosticsFailed extends Data.TaggedError("DiagnosticsFailed")<{
  message: string;
  cause: unknown;
}> {}
const rows = Schema.Array(Schema.Struct({ diagnostic: Schema.String }));
const failed = (cause: unknown) =>
  new DiagnosticsFailed({
    message: "Could not read sending diagnostics from the Platform Registry",
    cause,
  });

/** Prints one queue summary per Instance. */
export const queueSummary = Effect.fn("queueSummary")(function* () {
  const registry = yield* Registry;
  const result = yield* registry
    .select({
      diagnostic: sql<string>`jsonb_build_object(
    'instance_id', ${instances.id},
    'due', count(${jobs.jobId}) FILTER (WHERE ${jobs.completedAt} IS NULL AND (${jobs.claimedBy} IS NULL OR ${jobs.claimExpiresAt} <= clock_timestamp()) AND ${jobs.dueAt} <= clock_timestamp()),
    'claimed', count(${jobs.jobId}) FILTER (WHERE ${jobs.completedAt} IS NULL AND ${jobs.claimedBy} IS NOT NULL AND ${jobs.claimExpiresAt} > clock_timestamp()),
    'deferred', count(${jobs.jobId}) FILTER (WHERE ${jobs.completedAt} IS NULL AND (${jobs.claimedBy} IS NULL OR ${jobs.claimExpiresAt} <= clock_timestamp()) AND ${jobs.dueAt} > clock_timestamp()),
    'pending_compute_updates', count(${jobs.jobId}) FILTER (WHERE ${jobs.pendingComputeUpdates} <> '[]'::jsonb),
    'oldest_active_age_ms', (extract(epoch FROM clock_timestamp() - min(${jobs.createdAt}) FILTER (WHERE ${jobs.completedAt} IS NULL)) * 1000)::bigint,
    'next_retry_at', min(${jobs.dueAt}) FILTER (WHERE ${jobs.completedAt} IS NULL AND (${jobs.claimedBy} IS NULL OR ${jobs.claimExpiresAt} <= clock_timestamp())),
    'outbox_flag_set', ${instanceOutboxFlags.flaggedAt} IS NOT NULL,
    'outbox_flag_age_ms', (extract(epoch FROM clock_timestamp() - ${instanceOutboxFlags.flaggedAt}) * 1000)::bigint
  )::text`,
    })
    .from(instances)
    .leftJoin(
      jobs,
      and(
        eq(jobs.instanceId, instances.id),
        isNotNull(jobs.submissionId),
        or(sql`${jobs.completedAt} IS NULL`, sql`${jobs.pendingComputeUpdates} <> '[]'::jsonb`),
      ),
    )
    .leftJoin(instanceOutboxFlags, eq(instanceOutboxFlags.instanceId, instances.id))
    .groupBy(instances.id, instanceOutboxFlags.flaggedAt)
    .orderBy(instances.id)
    .pipe(Effect.flatMap(Schema.decodeUnknownEffect(rows)), Effect.mapError(failed));
  for (const row of result) yield* Console.log(row.diagnostic);
});

/** Prints redacted Job state, retaining no recipient address in the selected output. */
export const inspectQueue = Effect.fn("inspectQueue")(function* (id: string | null) {
  const registry = yield* Registry;
  const diagnostic = sql<string>`jsonb_build_object(
    'instance_id', ${jobs.instanceId}, 'submission_id', ${jobs.submissionId}, 'job_id', ${jobs.jobId},
    'claim_generation', ${jobs.claimGeneration}, 'claim_expires_at', ${jobs.claimExpiresAt},
    'next_retry_at', CASE WHEN ${jobs.completedAt} IS NULL THEN ${jobs.dueAt} ELSE NULL END,
    'expires_at', ${jobs.expiresAt}, 'completed_at', ${jobs.completedAt},
    'queue_age_ms', (extract(epoch FROM coalesce(${jobs.completedAt}, clock_timestamp()) - ${jobs.createdAt}) * 1000)::bigint,
    'pending_compute_updates', jsonb_array_length(${jobs.pendingComputeUpdates}),
    'state', CASE
      WHEN ${jobs.completedAt} IS NOT NULL AND EXISTS (SELECT 1 FROM jsonb_array_elements(coalesce(${jobs.recipients} -> 'progress', '[]'::jsonb)) AS p WHERE p ->> 'outcome' IN ('confirmed_failed', 'unconfirmed', 'retry_exhausted')) THEN 'failed'
      WHEN ${jobs.completedAt} IS NOT NULL THEN 'completed'
      WHEN ${jobs.claimedBy} IS NOT NULL AND ${jobs.claimExpiresAt} <= clock_timestamp() THEN 'stalled'
      ELSE 'active' END,
    'outcomes', coalesce((SELECT jsonb_agg(grouped.item ORDER BY grouped.item::text)
      FROM (SELECT jsonb_build_object(
        'destination_domain', destination_domain,
        'outcome', progress ->> 'outcome', 'delivery_uncertain', progress -> 'delivery_uncertain',
        'stage', progress ->> 'stage', 'reason', progress ->> 'reason',
        'smtp_code', progress -> 'smtp_code', 'enhanced_status', progress ->> 'enhanced_status',
        'smtp_reply_summary', scrubbed_summary, 'count', count(*)
      ) AS item FROM (
        SELECT entry.progress, regexp_replace(entry.progress ->> 'smtp_reply_summary',
          '[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+', '[redacted]', 'g') AS scrubbed_summary, CASE
          WHEN candidate.domain ~ '^[A-Za-z0-9.-]+$' THEN lower(candidate.domain)
          ELSE NULL END AS destination_domain
        FROM jsonb_array_elements(coalesce(${jobs.recipients} -> 'progress', '[]'::jsonb))
          WITH ORDINALITY AS entry(progress, ordinality)
        CROSS JOIN LATERAL (SELECT coalesce(
          ${jobs.recipients} -> 'destination_domains' ->> (entry.ordinality - 1)::integer,
          split_part(${jobs.recipients} -> 'addresses' ->> (entry.ordinality - 1)::integer, '@', 2)
        ) AS domain) AS candidate
        WHERE entry.progress <> 'null'::jsonb
      ) AS recipient
      GROUP BY destination_domain, progress ->> 'outcome', progress -> 'delivery_uncertain',
        progress ->> 'stage', progress ->> 'reason', progress -> 'smtp_code',
        progress ->> 'enhanced_status', scrubbed_summary) AS grouped), '[]'::jsonb)
  )::text`;
  const query = (filter: ReturnType<typeof sql>, limit: number) =>
    registry
      .select({ diagnostic })
      .from(jobs)
      .where(and(isNotNull(jobs.submissionId), filter))
      .orderBy(sql`${jobs.createdAt} DESC`)
      .limit(limit)
      .pipe(Effect.flatMap(Schema.decodeUnknownEffect(rows)), Effect.mapError(failed));
  let result;
  if (id === null) {
    const active = yield* query(sql`${jobs.completedAt} IS NULL`, QUEUE_LIMIT);
    const recent = yield* query(
      sql`${jobs.completedAt} IS NOT NULL AND ${jobs.completedAt} >= statement_timestamp() - interval '7 days' AND EXISTS (SELECT 1 FROM jsonb_array_elements(coalesce(${jobs.recipients} -> 'progress', '[]'::jsonb)) AS p WHERE p ->> 'outcome' IN ('confirmed_failed', 'unconfirmed', 'retry_exhausted'))`,
      QUEUE_LIMIT - active.length,
    );
    result = [...active, ...recent];
  } else {
    const valid = yield* Schema.decodeUnknownEffect(Schema.String.check(Schema.isUUID()))(id).pipe(
      Effect.mapError(
        () => new DiagnosticsNotFound({ message: "No sending Job found for that ID" }),
      ),
    );
    result = yield* query(
      sql`(${jobs.submissionId} = ${valid} OR ${jobs.jobId} = ${valid}::uuid)`,
      QUEUE_LIMIT,
    );
  }
  if (id !== null && result.length === 0) {
    return yield* new DiagnosticsNotFound({ message: "No sending Job found for that ID" });
  }
  for (const row of result) yield* Console.log(row.diagnostic);
});
