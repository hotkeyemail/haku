# Seed a mail account

Run `bun install` from the repository root. Start a PostgreSQL database and set
`HAKU_REGISTRY_URL` to its URL with a role that can create tables and views.
Apply the registry migrations from the repository root.

```sh
bun run --filter @haku/api db:migrate
```

Start Compute in another terminal. Its PostgreSQL role needs `SELECT` on
`domain_routes` and access to the PostgreSQL database and schema.

| Compute setting | Value |
| --- | --- |
| `HAKU_REGISTRY_URL` | PostgreSQL URL for Compute's read-only role |
| `HAKU_COMPUTE_BIND` | Private listener address, for example `127.0.0.1:8081` |
| `HAKU_INSTANCE_DIRECTORY` | Path to a private, persistent data directory writable by Compute |
| `HAKU_CONTROL_PLANE_SECRET` | Shared random token, generated with `openssl rand -hex 32` |
| `HAKU_EDGE_SECRET` | Edge's own random token, generated the same way |
| `HAKU_WORKER_SECRET` | A separate random token shared with Worker, generated the same way |
| `HAKU_MAX_MESSAGE_SIZE` | Optional; largest message in octets, 25 MB by default |
| `HAKU_MAIL_ACCOUNT_DAILY_RECIPIENT_LIMIT` | Optional, rolling per-Mail Account recipient quota. Defaults to 500. |
| `HAKU_INSTANCE_DAILY_RECIPIENT_LIMIT` | Optional, rolling per-Instance recipient quota. Defaults to 5,000. |
| `HAKU_DKIM_KEY_ENCRYPTION_KEY` | Optional; 64 hexadecimal digits that seal DKIM private keys. DKIM changes are refused without it |
| `HAKU_DKIM_DNS_SERVER` | Optional; `address:port` of the name server for DKIM record checks instead of the system's |
| `HAKU_MAX_RETRY_WINDOW_DAYS` | Optional; longest a Message is retried, 5 days by default |
| `HAKU_DKIM_TRANSIT_MARGIN_DAYS` | Optional; extra days a replaced DKIM record stays published, 7 by default |

```sh
cargo run --bin haku-compute
```

In the seed terminal, keep the same PostgreSQL database in `HAKU_REGISTRY_URL`,
with a role that can select and insert instances and domains. Set these
additional variables before running the seed.

| Seed setting | Value |
| --- | --- |
| `HAKU_COMPUTE_URL` | Private HTTP origin or HTTPS origin terminating TLS for Compute |
| `HAKU_CONTROL_PLANE_SECRET` | Same token as Compute |
| `HAKU_SEED_INSTANCE_ID` | UUID for the instance, reused on retries |
| `HAKU_SEED_MAIL_ADDRESS` | Mail account address on a domain the operator controls |
| `HAKU_SEED_MAIL_PASSWORD` | Initial mail password, up to 1024 UTF-8 bytes |

```sh
bun run --filter @haku/api seed
```

The operator admits the seed domain to routing. Compute creates the local
instance database on first use. If Compute is unavailable after the registry
write, rerun with the same instance and address once it is available. The seed
keeps the original password on retries and rejects domains owned by another
instance.

## Receive a message

Start Edge in another terminal with the same `HAKU_EDGE_SECRET` as Compute.

| Edge setting | Value |
| --- | --- |
| `HAKU_EDGE_SMTP_BIND` | Inbound SMTP listener address, for example `127.0.0.1:2525` |
| `HAKU_EDGE_SUBMISSION_BIND` | SMTP Submission STARTTLS listener address, for example `127.0.0.1:2587` |
| `HAKU_EDGE_SUBMISSIONS_BIND` | SMTP Submission implicit TLS listener address, for example `127.0.0.1:2465` |
| `HAKU_EDGE_IMAP_TLS_BIND` | Implicit TLS IMAP listener address, for example `127.0.0.1:1993` |
| `HAKU_EDGE_IMAP_BIND` | IMAP listener address, for example `127.0.0.1:1143` |
| `HAKU_EDGE_JMAP_BIND` | JMAP HTTP listener address, for example `127.0.0.1:8080` |
| `HAKU_EDGE_JMAP_ORIGIN` | Public JMAP origin, for example `https://mx.example.com` |
| `HAKU_EDGE_HOSTNAME` | The name Edge announces, for example `mx.example.test` |
| `HAKU_COMPUTE_URL` | Private HTTP origin of Compute |
| `HAKU_EDGE_SECRET` | Same token as Compute |
| `HAKU_MAX_MESSAGE_SIZE` | Optional; the same limit as Compute |
| `HAKU_TLS_CERTIFICATE` | PEM certificate chain for the deployment's shared hostnames |
| `HAKU_TLS_KEY` | PEM private key of that certificate |

For local testing, a self-signed pair will do:

```sh
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -pkeyopt ec_param_enc:named_curve -nodes -days 30 \
  -subj /CN=mx.example.test -addext subjectAltName=DNS:mx.example.test \
  -keyout key.pem -out chain.pem
```

```sh
cargo run --bin haku-edge
```

Mail sent over SMTP to the seed address is stored in its INBOX. Compute keeps
the message object under `messages/` in `HAKU_INSTANCE_DIRECTORY`.

## Read it over IMAP

Sign in over implicit TLS at `HAKU_EDGE_IMAP_TLS_BIND` with the seed address and password. Use a hostname covered by a trusted certificate. With Himalaya:

```sh
HAKU_SEED_MAIL_PASSWORD=... scripts/himalaya-read-inbox.sh mx.example.test:1993 seed-mail@example.test Hello Hello
```

## Manage DKIM selectors

The `dkim` command changes a domain's DKIM selectors through Compute. It needs
the same `HAKU_CONTROL_PLANE_SECRET` as the seed and Compute's private URL, and
it does not read the registry: Compute checks that the domain is routed to the
instance named with `--instance`.

| DKIM setting | Value |
| --- | --- |
| `HAKU_COMPUTE_URL` | Private HTTP origin of Compute |
| `HAKU_CONTROL_PLANE_SECRET` | Same token as Compute |

```sh
bun run --filter @haku/api dkim stage --instance <uuid> --domain example.com
bun run --filter @haku/api dkim activate --instance <uuid> --domain example.com --selector <name>
```

Actions are `status`, `stage` (optionally with `--selector` for your own name),
`activate`, `discard`, `revoke`, `mark-removed` (with `--force` to skip the DNS
check) and `mode --mode haku|provider`. The commands that change one selector
take `--selector`. Each prints the domain's state as JSON. A refused command
exits non-zero with the reason, such as `dns_missing` or `pending_selector_exists`.
