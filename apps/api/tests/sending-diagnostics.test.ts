import { afterAll, beforeAll, expect, test } from "bun:test";

// Run against a migrated, disposable Platform Registry using HAKU_REGISTRY_URL.
const url = process.env.HAKU_REGISTRY_URL;
if (!url) throw new Error("HAKU_REGISTRY_URL is required");
const instance = crypto.randomUUID();
const stalled = crypto.randomUUID();
const failed = crypto.randomUUID();
const deferred = crypto.randomUUID();
const succeeded = crypto.randomUUID();
const submission = crypto.randomUUID();
const address = "private-recipient@example.test";
const progress = {
  outcome: "confirmed_failed",
  delivery_uncertain: false,
  smtp_reply_summary: `550 <${address}> rejected`,
};
const recipients = JSON.stringify({
  addresses: [address, `other@example.test`],
  progress: [progress, { ...progress, smtp_reply_summary: "550 <other@example.test> rejected" }],
});
const sql = (query: string) => {
  const result = Bun.spawnSync(["psql", url, "-v", "ON_ERROR_STOP=1", "-c", query]);
  if (result.exitCode !== 0) throw new Error(result.stderr.toString());
};
const run = (...args: string[]) => {
  const result = Bun.spawnSync([process.execPath, "src/sending.ts", ...args], { env: process.env });
  return { output: result.stdout.toString() + result.stderr.toString(), code: result.exitCode };
};
const records = (output: string) =>
  output
    .split("\n")
    .filter((line) => line.startsWith("{"))
    .map((line) => JSON.parse(line));
beforeAll(() => {
  sql(`INSERT INTO instances(id) VALUES ('${instance}');
    INSERT INTO instance_outbox_flags(instance_id, flagged_at) VALUES ('${instance}', now() - interval '1 minute');
    INSERT INTO jobs(job_id, instance_id, domain, mail_account_id, submission_id, message_object, message_size, envelope_sender, recipients, expires_at, created_at, due_at, claimed_by, claim_expires_at, claim_generation, pending_compute_updates)
    VALUES ('${stalled}', '${instance}', 'sender.test', 'account', '${submission}', 'object', 1, 'sender@sender.test', '${recipients}', now() + interval '1 day', now() - interval '1 hour', now() - interval '1 minute', '${crypto.randomUUID()}', now() - interval '1 second', 3, '[{"retry_at":1}]');
    INSERT INTO jobs(job_id, instance_id, domain, mail_account_id, submission_id, message_object, message_size, envelope_sender, recipients, expires_at, due_at) VALUES ('${deferred}', '${instance}', 'sender.test', 'account', '${crypto.randomUUID()}', 'object', 1, 'sender@sender.test', '${recipients}', now() + interval '1 day', now() + interval '1 hour');
    INSERT INTO jobs(job_id, instance_id, domain, mail_account_id, submission_id, recipients, expires_at, completed_at)
    VALUES ('${failed}', '${instance}', 'sender.test', 'account', '${crypto.randomUUID()}', '${JSON.stringify({ destination_domains: ["example.test"], progress: [progress] })}', now(), now()),
      ('${succeeded}', '${instance}', 'sender.test', 'account', '${crypto.randomUUID()}', '{"progress":[{"outcome":"accepted_by_remote"}]}', now(), now());`);
});
afterAll(() =>
  sql(
    `DELETE FROM jobs WHERE instance_id = '${instance}'; DELETE FROM instance_outbox_flags WHERE instance_id = '${instance}'; DELETE FROM instances WHERE id = '${instance}';`,
  ),
);
test("queue and inspection classify and redact registry jobs", () => {
  const queue = run("queue");
  expect(queue.code).toBe(0);
  expect(queue.output).not.toContain(address);
  const entries = records(queue.output);
  expect(entries.find((entry) => entry.job_id === stalled).state).toBe("stalled");
  expect(entries.find((entry) => entry.job_id === failed).state).toBe("failed");
  expect(entries.find((entry) => entry.job_id === succeeded)).toBeUndefined();
  for (const id of [submission, stalled]) {
    const result = run("inspect", id);
    expect(result.code).toBe(0);
    expect(result.output).not.toContain(address);
    expect(result.output).not.toContain("other@");
    const item = records(result.output)[0];
    expect(item.claim_generation).toBe(3);
    expect(item.pending_compute_updates).toBe(1);
    expect(item.outcomes[0]).toMatchObject({
      destination_domain: "example.test",
      outcome: "confirmed_failed",
      count: 2,
      smtp_reply_summary: "550 <[redacted]> rejected",
    });
  }
  const oldSucceeded = records(run("inspect", succeeded).output)[0];
  expect(oldSucceeded.state).toBe("completed");
  expect(oldSucceeded.outcomes[0].destination_domain).toBeNull();
  expect(run("inspect", "not-a-uuid").code).toBe(1);
  const missing = run("inspect", crypto.randomUUID());
  expect(missing.code).toBe(1);
  expect(missing.output).toContain("No sending Job found");
});
test("status summarizes the instance queue and flag", () => {
  const result = run("status");
  expect(result.code).toBe(0);
  expect(result.output).not.toContain(address);
  const summary = records(result.output).find((row) => row.instance_id === instance);
  expect(summary).toMatchObject({
    due: 1,
    claimed: 0,
    deferred: 1,
    pending_compute_updates: 1,
    outbox_flag_set: true,
  });
  expect(summary.oldest_active_age_ms).toBeGreaterThanOrEqual(3600000);
  expect(summary.outbox_flag_age_ms).toBeGreaterThanOrEqual(60000);
  expect(summary.next_retry_at).toBeTruthy();
});
