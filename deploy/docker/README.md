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
| `registry-roles` | Gives Compute its read-only `compute_reader` role, then exits |
| `compute` | Mail operations; holds the `compute-data` volume with instance databases and message objects |
| `seed` | Creates the seed instance, its domain and mail account through Compute, then exits |
| `edge` | Inbound SMTP, published on `HAKU_SMTP_PORT` (25 by default), IMAP STARTTLS on `HAKU_IMAP_PORT` (143 by default), implicit TLS IMAP on `HAKU_IMAPS_PORT` (993 by default), and JMAP on loopback at `HAKU_JMAP_PORT` (8080 by default) |

Edge and Compute build from [`services.Dockerfile`](services.Dockerfile) into
separate images. `migrate` and `seed` share the control plane's image, built
from [`api.Dockerfile`](api.Dockerfile). Every setting and secret comes from the
environment or `.env`; Compose refuses to start when a required one is missing.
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
GitHub requires a registry login when the packages are private. Compose still
builds the Bun image that runs the migrations and seed.

## Test

[`test.sh`](test.sh) starts the setup with fresh secrets under its own project
name, sends a message through Edge, waits for an IMAP IDLE update and reads
the message over IMAP. It then removes the containers and volumes. It
needs Docker, OpenSSL, and Python 3.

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

## Outgoing mail (workaround)

Haku Milestone 1 only receives mail; sending is implemented in Milestone 2.
To send mail from clients configured against Haku (Thunderbird, Apple Mail,
aerc, meli, etc.), configure the client's outgoing SMTP server to an external
provider such as Gmail, Fastmail, or a transactional email service. Use the
same email address for the account in Haku and the external SMTP server so
replies thread correctly.

- Thunderbird / Apple Mail: set the outgoing server to your external provider's
  SMTP (e.g., `smtp.gmail.com:587` with STARTTLS) and authenticate with an app
  password.
- aerc: add an `outgoing` section to the account config pointing to the
  external SMTP server.
- meli: configure `smtp_*` settings in the account config for the external
  provider.

The seed mail account created by `seed` uses the password from
`HAKU_SEED_MAIL_PASSWORD` for both IMAP and JMAP authentication.
