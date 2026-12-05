# The instance database follows the JMAP data model

JMAP is supported from the start alongside IMAP, so mail metadata is modelled the JMAP way: a message has a stable ID, belongs to a thread and can be in several mailboxes. IMAP UIDs are kept for each mailbox a message is in.

## Considered Options

- **IMAP-shaped folders, JMAP added later**: simpler for the first protocol, but stable message identity, threads and membership in several mailboxes are very hard to retrofit once data exists.

## Consequences

- IMAP behaviour is mapped onto this model, including copy, move and expunge.
- Threads have to be assigned when a message is stored.
- UID allocation (ADR 0008) happens each time a message enters a mailbox.
