#!/usr/bin/env bash
# Starts the Compose setup with fresh secrets, receives a message through Edge
# and checks that Compute stored it in the seeded mail account's INBOX.
set -euo pipefail

cd "$(dirname "$0")/../.."
project=${COMPOSE_PROJECT_NAME:-haku-compose-test}
export COMPOSE_PROJECT_NAME=$project
export HAKU_POSTGRES_PASSWORD HAKU_COMPUTE_REGISTRY_PASSWORD HAKU_CONTROL_PLANE_SECRET \
  HAKU_EDGE_SECRET HAKU_SEED_MAIL_PASSWORD HAKU_WORKER_SECRET HAKU_WORKER_REGISTRY_PASSWORD
HAKU_POSTGRES_PASSWORD=$(openssl rand -hex 32)
HAKU_COMPUTE_REGISTRY_PASSWORD=$(openssl rand -hex 32)
HAKU_CONTROL_PLANE_SECRET=$(openssl rand -hex 32)
HAKU_EDGE_SECRET=$(openssl rand -hex 32)
HAKU_WORKER_SECRET=$(openssl rand -hex 32)
HAKU_WORKER_REGISTRY_PASSWORD=$(openssl rand -hex 32)
HAKU_SEED_MAIL_PASSWORD=$(openssl rand -hex 32)
export HAKU_EDGE_HOSTNAME=mx.example.test
export HAKU_SEED_INSTANCE_ID=ddd38c02-be36-4a2e-a537-b104ddebeea0
export HAKU_SEED_MAIL_ADDRESS=seed-mail@example.test
export HAKU_SMTP_PORT=${HAKU_SMTP_PORT:-2525}

export HAKU_IMAP_PORT=${HAKU_IMAP_PORT:-1143}
export HAKU_IMAPS_PORT=${HAKU_IMAPS_PORT:-1993}
export HAKU_JMAP_PORT=${HAKU_JMAP_PORT:-8080}
export HAKU_EDGE_JMAP_ORIGIN=https://127.0.0.1:$HAKU_JMAP_PORT
HAKU_TLS_DIRECTORY=$(mktemp -d)
export HAKU_TLS_DIRECTORY
HAKU_SENDING_DIRECTORY=$(mktemp -d)
export HAKU_SENDING_DIRECTORY
trap 'docker compose logs --no-color >&2 || true; docker compose down --volumes; rm -f "$HAKU_TLS_DIRECTORY/chain.pem" "$HAKU_TLS_DIRECTORY/key.pem" "$HAKU_SENDING_DIRECTORY/connections.json"; rmdir "$HAKU_TLS_DIRECTORY" "$HAKU_SENDING_DIRECTORY"' EXIT
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -pkeyopt ec_param_enc:named_curve -nodes -days 1 \
  -subj /CN=mx.example.test -addext subjectAltName=DNS:mx.example.test,IP:127.0.0.1 \
  -keyout "$HAKU_TLS_DIRECTORY/key.pem" \
  -out "$HAKU_TLS_DIRECTORY/chain.pem"
# The test key is ephemeral and Edge runs as a non-root container user.
chmod 755 "$HAKU_TLS_DIRECTORY"
chmod 644 "$HAKU_TLS_DIRECTORY/key.pem"
export SSL_CERT_FILE="$HAKU_TLS_DIRECTORY/chain.pem"
export NODE_EXTRA_CA_CERTS="$HAKU_TLS_DIRECTORY/chain.pem"
cat > "$HAKU_SENDING_DIRECTORY/connections.json" <<EOF
{
  "connections": {"relay": {"kind": "haku_relay"}},
  "assignments": {"$HAKU_SEED_INSTANCE_ID": {"default": "relay"}}
}
EOF
chmod 755 "$HAKU_SENDING_DIRECTORY"
docker compose build migrate compute edge worker
docker compose up --detach seed
# The seed runs once Compute is up; wait for it to finish.
seed=$(docker compose ps --all --quiet seed)
test "$(docker wait "$seed")" = 0

sending_status() {
  docker compose run --rm --no-deps migrate bun src/sending.ts status
}

test "$(sending_status)" = 'example.test  active: none  desired: unknown (worker not reporting)'
docker compose up --detach worker
for attempt in {1..30}; do
  if test "$(docker compose exec -T postgres psql --username=haku --dbname=haku \
    --no-psqlrc --tuples-only --no-align --command='SELECT count(*) FROM sending_catalog')" = 1; then
    break
  fi
  sleep 1
done
test "$(sending_status)" = 'example.test  active: none  desired: relay (pending_test)'

python3 - <<'PYTHON'
import base64
import imaplib
import json
import os
import smtplib
import ssl
import time
import urllib.error
import urllib.request

for attempt in range(40):
    try:
        smtp = smtplib.SMTP("127.0.0.1", int(os.environ["HAKU_SMTP_PORT"]), timeout=10)
        break
    except (ConnectionRefusedError, smtplib.SMTPServerDisconnected):
        time.sleep(0.5)
else:
    raise SystemExit("Edge did not accept connections")
credentials = os.environ["HAKU_SEED_MAIL_ADDRESS"] + ":" + os.environ["HAKU_SEED_MAIL_PASSWORD"]
authorization = "Basic " + base64.b64encode(credentials.encode()).decode()
origin = os.environ["HAKU_EDGE_JMAP_ORIGIN"]
context = ssl.create_default_context(cafile=os.environ["SSL_CERT_FILE"])
request = urllib.request.Request(origin + "/.well-known/jmap", headers={"Authorization": authorization})
with urllib.request.urlopen(request, timeout=10, context=context) as response:
    session = json.load(response)
assert session["apiUrl"] == origin + "/jmap/api"

event_url = session["eventSourceUrl"].replace("{types}", "Email").replace("{closeafter}", "state").replace("{ping}", "1")
request = urllib.request.Request(event_url, headers={"Authorization": authorization})
with urllib.request.urlopen(request, timeout=10, context=context) as events:
    assert events.headers.get_content_type() == "text/event-stream"
    assert events.readline() == b"event: ping\n"
    assert json.loads(events.readline().removeprefix(b"data: ")) == {"interval": 1}
    assert events.readline() == b"\n"
    with imaplib.IMAP4("127.0.0.1", int(os.environ["HAKU_IMAP_PORT"]), timeout=10) as imap:
        imap.starttls(ssl_context=ssl._create_unverified_context())
        assert imap.login(os.environ["HAKU_SEED_MAIL_ADDRESS"], os.environ["HAKU_SEED_MAIL_PASSWORD"])[0] == "OK"
        assert imap.select("INBOX") == ("OK", [b"0"])
        imap.send(b"idle-test IDLE\r\n")
        assert imap.readline().startswith(b"+ ")
        message = b"From: <sender@outside.example>\r\nSubject: Hello\r\nMessage-ID: <1@outside.example>\r\n\r\nHello\r\n"
        with smtp:
            smtp.ehlo("client.example")
            smtp.mail("sender@outside.example")
            assert smtp.rcpt("nobody@example.test")[0] == 550
            assert smtp.rcpt("seed-mail@example.test")[0] == 250
            assert smtp.data(message)[0] == 250
        assert imap.readline() == b"* 1 EXISTS\r\n"
        imap.send(b"DONE\r\n")
        assert imap.readline().startswith(b"idle-test OK ")

    while line := events.readline():
        if line == b"event: state\n":
            break
    else:
        raise AssertionError("JMAP push ended before the state update")
    event = {}
    while (line := events.readline().strip()):
        name, value = line.split(b": ", 1)
        event[name] = value
    account = session["primaryAccounts"]["urn:ietf:params:jmap:mail"]
    assert json.loads(event[b"data"]) == {"@type": "StateChange", "changed": {account: {"Email": "1"}}}
    assert event[b"id"].decode() == account + ":1"
    assert events.read() == b""

request = urllib.request.Request(event_url, headers={
    "Authorization": authorization,
    "Last-Event-ID": account + ":0",
})
with urllib.request.urlopen(request, timeout=10, context=context) as replay:
    assert replay.readline() == b"event: state\n"
    assert b"StateChange" in replay.read()

PYTHON

python3 - <<'PYTHON'
import imaplib, os, ssl
with imaplib.IMAP4("127.0.0.1", int(os.environ["HAKU_IMAP_PORT"]), timeout=10) as imap:
    imap.starttls(ssl_context=ssl._create_unverified_context())
    imap.login(os.environ["HAKU_SEED_MAIL_ADDRESS"], os.environ["HAKU_SEED_MAIL_PASSWORD"])
    imap.select("INBOX")
    status, messages = imap.fetch("1", "(RFC822)")
    assert status == "OK" and b"Subject: Hello" in messages[0][1] and b"Hello" in messages[0][1]
PYTHON

python3 - <<'PYTHON'
import base64
import imaplib
import os
import ssl
import urllib.error
import urllib.request

origin = os.environ["HAKU_EDGE_JMAP_ORIGIN"]
context = ssl.create_default_context(cafile=os.environ["SSL_CERT_FILE"])
credentials = os.environ["HAKU_SEED_MAIL_ADDRESS"] + ":" + os.environ["HAKU_SEED_MAIL_PASSWORD"]
authorization = "Basic " + base64.b64encode(credentials.encode()).decode()

def assert_jmap_sign_in_rejected(authorization):
    request = urllib.request.Request(origin + "/.well-known/jmap", headers={"Authorization": authorization})
    try:
        urllib.request.urlopen(request, timeout=10, context=context).close()
    except urllib.error.HTTPError as error:
        assert error.code == 401
    else:
        raise AssertionError("JMAP sign-in unexpectedly succeeded")

address = os.environ["HAKU_SEED_MAIL_ADDRESS"]
bad_authorization = "Basic " + base64.b64encode((address + ":wrong").encode()).decode()
for _ in range(2):
    assert_jmap_sign_in_rejected(bad_authorization)
with imaplib.IMAP4("127.0.0.1", int(os.environ["HAKU_IMAP_PORT"]), timeout=10) as imap:
    imap.starttls(ssl_context=ssl._create_unverified_context())
    for _ in range(3):
        try:
            imap.login(address, "wrong")
        except imaplib.IMAP4.error as error:
            assert "Invalid credentials" in str(error)
        else:
            raise AssertionError("IMAP sign-in unexpectedly succeeded")
assert_jmap_sign_in_rejected(authorization)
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
