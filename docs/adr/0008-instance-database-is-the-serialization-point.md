# The instance database is the only serialization point

Several Compute executions can write to one instance at once, while IMAP needs strictly increasing UIDs in each mailbox. Writes are ordered by the instance database alone, through atomic conditional writes with retries on conflict. There is no per-instance lock service or actor.

## Considered Options

- **One actor per instance (such as Durable Objects)**: simple ordering, but ties the engine to one provider and has no direct self-hosted equivalent.
- **Lock service**: another dependency to operate, and locks can expire while their owner is still writing.

## Consequences

- Each operation must fit in one atomic batch, because D1 has no interactive transactions.
- UID allocation under concurrency needs an early prototype on SQLite, D1 and Turso.
