# One change counter per mail account

Each mail account has one change counter and a change log. Every change writes both in the same atomic batch, with a guard that makes the whole batch fail if the counter moved in the meantime. JMAP state strings, IMAP modification sequences and IDLE and push notifications all derive from this one mechanism.

## Considered Options

- **Separate tracking for each protocol**: each one simpler on its own, but three mechanisms that must agree after every write.
- **A counter for each mailbox or data type**: fewer conflicts between unrelated writes, but more state to keep consistent, and JMAP clients still need a coherent view of the whole account.

## Consequences

- Concurrent writes to one mail account conflict and retry (ADR 0008), so very busy accounts serialize.
- The change log grows and needs trimming; clients older than the oldest entry must resynchronize fully.
- The guard must be prototyped on SQLite, D1 and Turso alongside UID allocation.
