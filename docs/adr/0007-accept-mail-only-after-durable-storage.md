# Inbound mail is accepted only after durable storage

Edge replies `250 OK` only after Compute has durably stored both the message object and its metadata. Any other outcome gets a temporary `4xx` reply, so the sending server retries. Edge keeps no spool.

## Considered Options

- **Spool on Edge**: hides Compute and storage outages from senders, but adds a second durable store to operate and recover, and makes Edge stateful.

## Consequences

- A Compute or storage outage delays inbound mail.
- Storing a message is on the SMTP response path, so its latency matters.
