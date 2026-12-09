# Worker is a separate service that goes through Compute

Edge, Compute and Worker are the three core services. [ADR 0013](0013-external-smtp-and-opt-in-direct-relay.md) adds an opt-in Relay alongside them for self-hosted direct-to-MX delivery. Compute is the only service that opens instance databases: Worker reads message objects directly, but reads and changes mail metadata through Compute's internal API. Job handlers and retry rules live in `crates/jobs`, and `infra/worker` only takes jobs from the queue and runs them. Schema rules, migrations and change notifications therefore stay in one place.

## Considered Options

- **Compute with `serve` and `jobs` roles in one binary**: one artifact and no version skew between request and job code, but "Compute" would mean two things, with mixed settings and secrets, several role combinations to test and a boundary that wiring could bypass. Compute needs an internal API for Edge and the control plane anyway, so a separate Worker adds little to it.
- **Worker writes instance databases itself**: one hop less and no dependency on Compute being up, but two services would have to agree on schema versions and both remember to send change notifications.

## Consequences

- Job progress depends on both Worker and Compute being up.
- The internal API must stay compatible between Compute and Worker versions during a deploy.
- Self-hosted installs run one more container.
