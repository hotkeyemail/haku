# PostgreSQL job queue, fed by an outbox in each instance database

The PostgreSQL queue is the source of truth for jobs, both self-hosted and in Haku Cloud. Any change that requires background work records that need in the same atomic write to the instance database, and the record is then copied to the queue until that succeeds. Jobs hold references only, never message contents.

## Considered Options

- **Managed queue in Haku Cloud, PostgreSQL when self-hosted**: native triggering on demand, but two sets of queue behaviour to build and test. Reconsidered only if measurements show PostgreSQL is not enough.
- **Enqueue directly after writing**: simpler, but a crash between the two writes silently loses accepted work.

## Consequences

- Jobs can run more than once, so handlers must be safe to repeat where possible. A rare duplicate SMTP delivery cannot be ruled out.
- On-demand Worker needs to be woken by a call after queuing, plus a scheduled check for anything missed.
- Compute flags an instance in PostgreSQL before writing work to its outbox, so the scheduled check never opens every instance database. Operations that create jobs fail while PostgreSQL is down.
- Clearing a flag requires closing its version to new writes in the instance database before draining the corresponding outbox entries. Checking the version only when clearing it would let an in-flight writer commit against the same version after the sweep saw an empty outbox. The instance database orders flag closure and job-producing writes using the same [atomic write boundary](0008-instance-database-is-the-serialization-point.md).
