# Self-hosted sending uses external SMTP first and an opt-in direct-to-MX relay service

Self-hosted deployments often run on hosts where outbound port 25 is blocked or clean reverse DNS and IP reputation are unavailable, while deployments that do control port 25 need outbound SMTP isolated onto those hosts without exposing Instance Databases, credentials or the job queue. Self-hosted Haku therefore ships authenticated external SMTP as its primary delivery adapter and isolates direct-to-MX delivery into a separate opt-in fourth service (`infra/relay`) that Worker calls over authenticated internal HTTP. Both adapters share one native SMTP client implementation while Worker keeps the queue, claims, retries and delivery checkpoints.

This refines [ADR 0005](0005-relay-pool-with-sending-controls.md)—which continues to govern Haku Cloud's managed relay pool and sending controls—for self-hosted installs, and adds an opt-in fourth service alongside the three core services in [ADR 0006](0006-separate-worker-without-instance-database-access.md).

## Considered Options

- **Require every self-hosted install to run a direct-to-MX relay pool on its own IPs (ADR 0005's original self-hosted consequence)**: prevents self-hosting on common cloud VMs and residential networks where port 25 is blocked, and forces Administrators to manage IP reputation before sending their first message.
- **Run direct-to-MX inside Worker (keep three services)**: avoids a fourth binary, but couples port-25 network placement and destination-filtering risk to the service that holds PostgreSQL credentials, Message Object read access and external SMTP secrets, and breaks portability to runtimes without outbound port 25.
- **External SMTP only (no direct-to-MX relay)**: drops the option to send from an Administrator's own infrastructure without a third-party SMTP provider.

## Consequences

- Self-hosted Compose runs Edge, Compute and Worker by default; Administrators enable `infra/relay` only when they choose direct-to-MX delivery.
- `infra/relay` has no PostgreSQL, Instance Database or Message Object access; Worker streams prepared Message bytes over authenticated internal HTTP and holds back the final chunk until committing the possible-handoff record.
- External SMTP and the opt-in relay share the same native SMTP client and handoff semantics, while direct-to-MX destination policy (MX resolution, public-address filtering and optional static routes) stays confined to the relay.
- Haku Cloud continues to use the managed relay pool and sending controls in [ADR 0005](0005-relay-pool-with-sending-controls.md).
