#!/usr/bin/env bash
# Starts the Compose setup with fresh secrets, receives a message through Edge
# and checks that Compute stored it in the seeded mail account's INBOX.
set -euo pipefail

cd "$(dirname "$0")/../.."
project=${COMPOSE_PROJECT_NAME:-haku-compose-test}
export COMPOSE_PROJECT_NAME=$project
export HAKU_POSTGRES_PASSWORD HAKU_COMPUTE_REGISTRY_PASSWORD HAKU_CONTROL_PLANE_SECRET \
  HAKU_EDGE_SECRET HAKU_SEED_MAIL_PASSWORD
HAKU_POSTGRES_PASSWORD=$(openssl rand -hex 32)
HAKU_COMPUTE_REGISTRY_PASSWORD=$(openssl rand -hex 32)
HAKU_CONTROL_PLANE_SECRET=$(openssl rand -hex 32)
HAKU_EDGE_SECRET=$(openssl rand -hex 32)
HAKU_SEED_MAIL_PASSWORD=$(openssl rand -hex 32)
export HAKU_EDGE_HOSTNAME=mx.example.test
export HAKU_SEED_INSTANCE_ID=ddd38c02-be36-4a2e-a537-b104ddebeea0
export HAKU_SEED_MAIL_ADDRESS=seed-mail@example.test
export HAKU_SMTP_PORT=${HAKU_SMTP_PORT:-2525}

export HAKU_JMAP_PORT=${HAKU_JMAP_PORT:-8080}
export HAKU_EDGE_JMAP_ORIGIN=http://127.0.0.1:$HAKU_JMAP_PORT
HAKU_TLS_DIRECTORY=$(mktemp -d)
export HAKU_TLS_DIRECTORY
trap 'docker compose logs --no-color >&2 || true; docker compose down --volumes; rm -f "$HAKU_TLS_DIRECTORY/chain.pem" "$HAKU_TLS_DIRECTORY/key.pem"; rmdir "$HAKU_TLS_DIRECTORY"' EXIT
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -pkeyopt ec_param_enc:named_curve -nodes -days 1 \
  -subj /CN=mx.example.test -addext subjectAltName=DNS:mx.example.test \
  -keyout "$HAKU_TLS_DIRECTORY/key.pem" \
  -out "$HAKU_TLS_DIRECTORY/chain.pem"
# The test key is ephemeral and Edge runs as a non-root container user.
chmod 755 "$HAKU_TLS_DIRECTORY"
chmod 644 "$HAKU_TLS_DIRECTORY/key.pem"
docker compose up --build --detach
# The seed runs once Compute is up; wait for it to finish.
docker compose wait seed >/dev/null
seed=$(docker compose ps --all --quiet seed)
test "$(docker inspect --format '{{.State.ExitCode}}' "$seed")" = 0

python3 - <<'PYTHON'
import base64
import json
import os
import smtplib
import time
import urllib.request

for attempt in range(40):
    try:
        smtp = smtplib.SMTP("127.0.0.1", int(os.environ["HAKU_SMTP_PORT"]), timeout=10)
        break
    except (ConnectionRefusedError, smtplib.SMTPServerDisconnected):
        time.sleep(0.5)
else:
    raise SystemExit("Edge did not accept connections")
message = b"From: <sender@outside.example>\r\nSubject: Hello\r\nMessage-ID: <1@outside.example>\r\n\r\nHello\r\n"
with smtp:
    smtp.ehlo("client.example")
    smtp.mail("sender@outside.example")
    assert smtp.rcpt("nobody@example.test")[0] == 550
    assert smtp.rcpt("seed-mail@example.test")[0] == 250
    assert smtp.data(message)[0] == 250

credentials = os.environ["HAKU_SEED_MAIL_ADDRESS"] + ":" + os.environ["HAKU_SEED_MAIL_PASSWORD"]
authorization = "Basic " + base64.b64encode(credentials.encode()).decode()
origin = os.environ["HAKU_EDGE_JMAP_ORIGIN"]
request = urllib.request.Request(origin + "/.well-known/jmap", headers={"Authorization": authorization})
with urllib.request.urlopen(request, timeout=10) as response:
    session = json.load(response)
assert session["apiUrl"] == origin + "/jmap/api"
PYTHON

# Read Compute's volume from a throwaway container: the service image has no shell.
docker run --rm --volume "${project}_compute-data:/data:ro" \
  --env HAKU_SEED_INSTANCE_ID python:3.13-slim python3 - <<'PYTHON'
import os
import sqlite3
from pathlib import Path

data = Path("/data")
instance = os.environ["HAKU_SEED_INSTANCE_ID"]
with sqlite3.connect((data / f"{instance}.sqlite3").as_uri() + "?mode=ro", uri=True) as db:
    [(uid, name, key)] = db.execute(
        "SELECT mm.uid, mb.name, m.message_object FROM mailbox_messages mm"
        " JOIN mailboxes mb ON mb.id = mm.mailbox_id JOIN messages m ON m.id = mm.message_id"
    )
    assert (uid, name) == (1, "INBOX")
assert (data / "messages" / instance / key).read_bytes().endswith(b"Hello\r\n")
PYTHON
echo "Compose setup received a message"
