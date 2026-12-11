# Self-hosted Haku with Docker Compose

[`compose.yaml`](../../compose.yaml) at the repository root runs Haku on one
host. Copy [`.env.example`](../../.env.example) to `.env`, fill it in, then
start it from the repository root.

```sh
docker compose up --build --detach
```

| Service | What it does |
| --- | --- |
| `postgres` | The platform registry, on the `registry-data` volume |
| `migrate` | Applies the registry migrations, then exits |
| `registry-roles` | Grants Compute access to read routes and Worker access to publish the catalog, then exits |
| `compute` | Mail operations; holds the `compute-data` volume with instance databases and message objects |
| `worker` | Publishes the Sending Connection catalog, runs Test Sends and mounts Message Storage read-only |
| `seed` | Creates the seed instance, its domain and mail account through Compute, then exits |
| `edge` | Inbound SMTP, published on `HAKU_SMTP_PORT` (25 by default), SMTP Submission with required STARTTLS on `HAKU_SUBMISSION_PORT` (587) and implicit TLS on `HAKU_SUBMISSIONS_PORT` (465), IMAP STARTTLS on `HAKU_IMAP_PORT` (143 by default), implicit TLS IMAP on `HAKU_IMAPS_PORT` (993 by default), and JMAP on loopback at `HAKU_JMAP_PORT` (8080 by default) |

Edge, Compute and Worker build from [`services.Dockerfile`](services.Dockerfile) into
separate images. `migrate` and `seed` share the control plane's image, built
from [`api.Dockerfile`](api.Dockerfile). Set the required environment variables
in `.env` or the shell before starting Compose. Generate separate values for
`HAKU_WORKER_REGISTRY_PASSWORD` and `HAKU_WORKER_SECRET` when upgrading an existing deployment.
Compose waits for Compute and Edge to accept connections before running the
seed. Health checks verify Compute's HTTP listener and all four Edge listeners.
The one-shot services are safe to rerun, so `docker compose up` after an
upgrade applies new migrations. The seed keeps the first password on reruns.

Set `HAKU_TLS_DIRECTORY` to a directory containing `chain.pem` and `key.pem`
for SMTP, IMAP, and JMAP TLS. Both files must be readable by the Edge
container's non-root user (UID 65532). IMAP authentication requires TLS.

Compute listens only on the Compose network. Point the domain's MX record at the
host and open port 25. Put the SMTP certificate chain and key in
`HAKU_TLS_DIRECTORY` as `chain.pem` and `key.pem`. Edge runs as UID 65532 and
needs read access to both files.

Set `HAKU_EDGE_JMAP_ORIGIN` to the shared hostname's HTTPS origin. Forward
JMAP traffic to the loopback JMAP port using TLS.

## Prebuilt Edge and Compute

CI publishes Linux amd64 images to GitHub Container Registry after pushes to
`main`. Use the prebuilt Compose override from the repository root.

```sh
docker compose -f compose.yaml -f deploy/docker/prebuilt.compose.yaml pull compute edge
docker compose -f compose.yaml -f deploy/docker/prebuilt.compose.yaml up --build --detach
```

Set `HAKU_IMAGE_TAG` to a published commit SHA to pin both images. Use the same
revision of the checkout for the registry migrations and deployment files.
GitHub requires a registry login when the packages are private. Compose builds
the Worker image and the Bun image that runs the migrations and seed.

## DKIM selectors

The Relay requires Haku-managed DKIM. An Administrator can also opt into it
for external SMTP. Setting `HAKU_DKIM_KEY_ENCRYPTION_KEY` in `.env` enables it: generate
the key once with `openssl rand -hex 32` and keep it, because the stored
private keys cannot be opened without it. Compute starts without the key, and
refuses DKIM changes until it is set.

The `dkim` service runs the selector commands against Compute, with
`docker compose --profile tools run --rm dkim <action> --instance <uuid> --domain <domain>`.
`status` shows a domain's selectors and key readiness. `stage` creates a pending
selector and prints the key record to publish, as `<selector>._domainkey.<domain>`.
`activate` promotes it after a fresh DNS lookup finds exactly that record, and
demotes the previous selector. `discard`, `revoke` and `mark-removed` withdraw
selectors, and `mode --mode haku|provider` switches the domain's signing mode.
Each command prints the domain's state after the change.

`status` says `keep_published` for a replaced selector until the longest retry
window plus a transit margin have passed, and `safe_to_remove` afterwards. Both
are optional whole numbers of days in `.env`: `HAKU_MAX_RETRY_WINDOW_DAYS`
(5 by default, at most 365) and `HAKU_DKIM_TRANSIT_MARGIN_DAYS` (7 by default). Compute does
not start with any other value. A change applies to selectors replaced after it.

## Retries

Worker retries mail that a provider has not accepted: first after 30 minutes,
then twice as long each time up to 4 hours, for `HAKU_MAX_RETRY_WINDOW_DAYS`
after submission. Set `HAKU_RETRY_FIRST_DELAY_SECONDS`,
`HAKU_RETRY_MAX_DELAY_SECONDS` or `HAKU_RETRY_SATURATION_DELAY_SECONDS` in
`.env` to change the waits, each a whole number of seconds from 1 to 31536000
(one year). `HAKU_MAX_RETRY_WINDOW_DAYS` is 1 to 365 days; Worker and Compute
do not start with a value outside it. [Retries and recipient outcomes](../../docs/architecture.md#retries-and-recipient-outcomes)
describes the rules.

Worker keeps completed Job diagnostics for at least 7 days after completion and
until Compute acknowledges every update. Set `HAKU_JOB_DIAGNOSTIC_RETENTION_DAYS`
to a whole number from 1 to 365 to change the retention period. The Job ID
tombstone remains for Outbox deduplication.

When Worker stops trying a recipient without a confirmed acceptance, the sender finds a
failure notice in their INBOX. Compute applies it, so while Compute is down delivery
continues and notices arrive once it returns.

JMAP clients read each recipient's progress from `deliveryStatus`. Compute keeps a
Submission while delivery is under way and then for 30 days. Set
`HAKU_SUBMISSION_RETENTION_DAYS` in `.env` to a positive whole number of days to
change that; Compute does not start with any other value. [Client outcomes](../../docs/architecture.md#client-outcomes)
describes what is removed.

Delivery interrupted by a Worker stop or crash resumes once its claim expires,
up to two minutes later. If the provider may already have received the message,
the retry waits like any other and the recipient may get a second copy.

## Test

[`test.sh`](test.sh) starts the setup with fresh secrets under its own project
name. It activates external SMTP over implicit TLS and STARTTLS and the Relay
against a local scripted receiver. It compares the Relay's signed capture with
the prepared Message Object, exercises admission limits and claim loss during
upload, and checks delivery and retries after partial acceptance, temporary
failure and a lost final reply. It also reads `deliveryStatus` over JMAP. It also sends a message through Edge, waits for
an IMAP IDLE update and reads the message over IMAP. The script removes its
containers and volumes afterwards. It needs Docker, OpenSSL and Python 3.

```sh
deploy/docker/test.sh
```

[`jmap-test-suite.sh`](jmap-test-suite.sh) runs [`jmapio/jmap-test-suite`](https://github.com/jmapio/jmap-test-suite)
against the Compose stack and checks the JSON report with [`check-jmap-report.py`](check-jmap-report.py)
against [`jmap-expected-failures.json`](jmap-expected-failures.json), failing on any
unexpected failure or unexpected pass. The suite has no license file, so the script
fetches it at pinned commit `0f2c117dc5f3621bfa50cb0b8b4d4ac87a4154be` instead of
vendoring it. It needs Node.js 22+, npm, Git, Docker, OpenSSL and Python 3. In CI
([`.github/workflows/compose.yml`](../../.github/workflows/compose.yml)), `smee.io`
is mapped to loopback in `/etc/hosts` so the suite skips its external push-webhook
callback tests.

## Sending Connections

Worker reads `connections.json` from `HAKU_SENDING_DIRECTORY`. The default
directory has an empty catalog. Set `HAKU_SENDING_DIRECTORY` to an Administrator-owned
directory outside the checkout to configure sending. For example, with one
provider for the Instance and a different provider for one Domain:

```json
{
  "connections": {
    "primary": {
      "kind": "external_smtp",
      "host": "smtp.example.net",
      "port": 587,
      "tls": "starttls",
      "username": "mailer",
      "password_file": "primary-password"
    },
    "secondary": {
      "kind": "external_smtp",
      "host": "smtp.example.org",
      "port": 465,
      "tls": "implicit_tls",
      "username": "mailer",
      "password_file": "secondary-password"
    }
  },
  "assignments": {
    "ddd38c02-be36-4a2e-a537-b104ddebeea0": {
      "default": "primary",
      "domains": {"example.org": "secondary"}
    }
  }
}
```

Connection names use ASCII letters, digits, hyphens and underscores. The name
`none` is reserved for status output. Use lowercase DNS names for Domain
overrides. A Relay connection is declared as `{"kind": "haku_relay"}`.

Store each provider password on a single line in the file referenced by
`password_file`. Relative paths resolve from `connections.json`. Give the Worker
container's user (UID 65532) read access to these files and traversal access
to the directory. Restart Worker to apply changes to configuration or passwords.

Read the desired and active assignment for each Domain from the Platform Registry.

```sh
docker compose run --rm --no-deps migrate bun src/sending.ts status
```

### Test and activate external SMTP

Register your sending domain with the provider and complete its DNS verification.
Configure the provider's SMTP hostname, port, TLS mode and authentication
username in `connections.json`. Use the provider's SMTP credential in the
password file. Worker verifies the provider's certificate and authenticates
over implicit TLS or required STARTTLS. With provider-managed DKIM, configure
signing with the provider and publish the DNS records it supplies. With
Haku-managed DKIM, Compute signs the Test Send and subsequent Submissions
using the Domain's active selector. Configure the key-encryption key and
publish and verify the selector before running the Test Send.

Run a Test Send from an existing Mail Account to a mailbox you can check.

```sh
docker compose run --rm --no-deps seed bun src/sending.ts test \
  --domain example.test --from seed-mail@example.test --to recipient@example.net \
  --connection primary
```

Omit `--connection` to use the Domain override or the Instance default. A
desired connection shows `pending_test` until a Test Send activates it.
`sending status` shows the active connection, its `readiness` and the latest
Test Send and a per-Instance queue summary. Use `sending queue` for active,
stalled and recent failed Jobs, and `sending inspect <submission_id|job_id>`
for redacted recipient outcomes, claim and retry details. These commands read
only the Platform Registry. A failed replacement leaves the current activation
in effect.

Worker checks each active connection against its secret file and settings
when it starts, and again every 30 seconds. A restart that loads a changed
secret file reports `not_ready (secret_mismatch)`, and a removed connection
reports `not_ready (missing_connection)`. Until a Test Send passes, a Domain
reports `not_ready (no_activation)`. `stale (<age>)` means the last check is
older than `HAKU_SENDING_STALE_SECONDS`.

The test passes when the SMTP provider confirms acceptance after DATA. The
provider may later reject delivery to the destination or report a bounce.
Check its delivery logs, events or bounce reports for failures after
acceptance. Haku does not import provider bounce events in this milestone.

The command prints the test ID as soon as the Job is queued and stops waiting
after 60 seconds. Use `sending status` to see the durable result. Worker
continues the attempt after the command stops waiting. A lost final reply
can mean the provider received the message despite the failed result.
Worker never retries a Test Send. The command warns when the catalog is
older than two minutes. Outside Compose, set `HAKU_SENDING_STALE_SECONDS`
to change that interval. Set `HAKU_WORKER_INSTANCE_CLAIM_LIMIT` to change the
default limit of four live claims per Instance.

### SMTP clients

Configure your mail client with the Edge hostname and port 465 (implicit TLS) or 587 (required STARTTLS). Use your Mail Account address and password. Sending requires a passing Test Send for the Domain. The client can save its own Sent copy over IMAP.

Compute allows 500 envelope recipients per Mail Account and 5,000 across an Instance over a rolling 24-hour window. Set `HAKU_MAIL_ACCOUNT_DAILY_RECIPIENT_LIMIT` and `HAKU_INSTANCE_DAILY_RECIPIENT_LIMIT` to positive integers to override these limits.

## Opt-in direct-to-MX Relay

Enable the Relay on a host that can reach destination MX servers on outbound
TCP port 25. Set the sending IP's reverse DNS (PTR) to a hostname whose A or
AAAA record resolves back to that IP. Use that hostname as
`HAKU_RELAY_HOSTNAME` for SMTP EHLO. Compose defaults it to
`HAKU_EDGE_HOSTNAME`. Set `HAKU_RELAY_SECRET` to a dedicated credential
generated with `openssl rand -hex 32`. Compose gives it to Worker and Relay.

```sh
docker compose --profile relay up -d
```

The Relay listens at `http://relay:8082` on a dedicated Compose network shared
with Worker. Its HTTP port is private. The Relay runs without storage mounts or
database credentials. The default Compose deployment starts without Relay
settings. Outside Compose, give Worker the private listener's host and port in
`HAKU_RELAY_ADDRESS`, along with the same credential as Relay.

Add a named entry such as `"direct": {"kind": "haku_relay"}` to
`connections.json` and restart Worker. Configure the key-encryption key and
publish and verify an active [DKIM selector](#dkim-selectors) for the Domain.
Run a Test Send to activate the connection.

```sh
docker compose run --rm --no-deps seed bun src/sending.ts test \
  --domain example.test --from seed-mail@example.test --to recipient@example.net \
  --connection direct
```

A passing test switches the Domain's outbound delivery to the Relay. Compute
signs the Test Send and subsequent Submissions with the verified selector.

| Setting | Default | Purpose |
| --- | --- | --- |
| `HAKU_RELAY_GLOBAL_CONCURRENCY` | `16` | Simultaneous delivery attempts across all destinations. |
| `HAKU_RELAY_PER_DOMAIN_CONCURRENCY` | `2` | Simultaneous delivery attempts to one destination domain. |
| `HAKU_RELAY_ADDRESS_FAMILIES` | `both` | Select `ipv4`, `ipv6` or `both`. |
| `HAKU_RELAY_MAX_MX_HOSTS` | `5` | Maximum MX hosts considered per attempt. |
| `HAKU_RELAY_MAX_ADDRESSES` | `10` | Maximum addresses tried per attempt. |
| `HAKU_RELAY_STATIC_ROUTES` | empty | Comma-separated routes such as `example.test=receiver:2525,other.test=[2001:db8::5]:25`. |
| `HAKU_MAX_MESSAGE_SIZE` | 25 MiB | Shared submission size limit in bytes. Relay also allows 8 KiB for added headers. |

A static route uses the configured host and port for its destination domain,
bypassing MX lookup and the public-address check. Relay reports active routes
at startup and in `GET /status` alongside the concurrency limits and address
families. Call `http://relay:8082/status` from the private network with
`Authorization: Bearer <HAKU_RELAY_SECRET>`. Restart the Relay to apply settings
changes. A standalone
Relay defaults to `127.0.0.1:8082` and accepts a different bind address through
`HAKU_RELAY_BIND`.

## Outgoing mail workaround

Until [Outbox publication](https://github.com/hotkeyemail/haku/issues/151) is available, a mail client can send directly through an external SMTP provider. Use the same address for incoming mail in Haku and the provider account so replies thread correctly. Configure the provider's outgoing server in Thunderbird or Apple Mail, the `outgoing` account setting in aerc, or the `smtp_*` account settings in meli.

The seed Mail Account uses `HAKU_SEED_MAIL_PASSWORD` for IMAP, JMAP and SMTP Submission.
