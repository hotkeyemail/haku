# Relay pool with sending controls

Cloudflare Workers cannot open outbound SMTP connections on port 25, so Worker keeps the delivery queue and retries and hands the final SMTP connection to a relay pool that Haku runs on hosts that allow port 25 and reverse DNS. In Haku Cloud every instance shares those IPs, so Worker enforces sending controls before mail reaches the relay: instances are placed in probation, standard or dedicated IP pools; an instance can only send from domains it has verified, with DKIM signing required; and sending is paused automatically when bounce or complaint rates cross a threshold. Bulk and marketing mail is out of scope at launch.

## Considered Options

- **External sending provider (SES or similar)**: removes the port 25 problem, but Haku would be a single customer under the provider's limits, so one abusive instance could get the whole account suspended and stop sending for every instance. It also weakens the "send from your own infrastructure" promise for self-hosted installs.
- **Relay pool without controls**: simplest, but one instance could get shared IPs blocklisted and damage delivery for everyone else.

## Consequences

- [ADR 0013](0013-external-smtp-and-opt-in-direct-relay.md) revises the original plan for self-hosted installs to run a single pool on their own IPs. It defines external SMTP as the default and an opt-in service for direct-to-MX delivery.
- Relay hosting is restricted to providers that allow outbound port 25 and let Haku set reverse DNS. GCP is excluded, and AWS EC2 needs the port 25 restriction removed on request.
- A sending pause stops outbound mail only. Receiving and IMAP keep working.
- Pauses and approaching thresholds must be communicated clearly to instance owners: the console shows the sending status, the measured rates, the reason for any pause and how to resume, and owners are notified by email and through an API event.
- Bulk sending would need its own pools, unsubscribe handling and stricter controls, and would be built later as a separate product.
