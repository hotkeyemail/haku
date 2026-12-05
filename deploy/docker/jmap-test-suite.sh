#!/usr/bin/env bash
# Runs the jmap-test-suite against the self-hosted Docker Compose stack.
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

export HAKU_IMAP_PORT=${HAKU_IMAP_PORT:-1143}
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

# Create the jmap-test-suite config
TEST_TEMP="${RUNNER_TEMP:-$(mktemp -d)}"
cat >"$TEST_TEMP/jmap-config.json" <<JSON
{
  "sessionUrl": "http://127.0.0.1:$HAKU_JMAP_PORT/.well-known/jmap",
  "users": {
    "primary": {
      "username": "$HAKU_SEED_MAIL_ADDRESS",
      "password": "$HAKU_SEED_MAIL_PASSWORD"
    }
  },
  "serverInfo": "haku",
  "authMethod": "basic",
  "timeout": 30000,
  "verbose": false
}
JSON

# Fetch and run jmap-test-suite at the pinned commit
JMAP_TEST_SUITE_COMMIT=0f2c117dc5f3621bfa50cb0b8b4d4ac87a4154be
JMAP_TEST_SUITE_DIR="$TEST_TEMP/jmap-test-suite"
git clone --quiet --depth 1 --branch master https://github.com/jmapio/jmap-test-suite "$JMAP_TEST_SUITE_DIR"
cd "$JMAP_TEST_SUITE_DIR"
git checkout --quiet "$JMAP_TEST_SUITE_COMMIT"
npm install --quiet
npm run build --quiet

# Run the test suite, filtering out capabilities we don't implement yet
# Exclude: submission, vacation, push-subscription (we only have EventSource push)
# Also exclude tests that need a secondary user
node dist/cli.js \
  --config "$TEST_TEMP/jmap-config.json" \
  --filter '!submission*' \
  --filter '!vacation*' \
  --filter '!push/push-subscription*' \
  --filter '!identity*' \
  --filter '!email/set*create*' \
  --filter '!email/set*update*' \
  --filter '!email/set*destroy*' \
  --filter '!email/copy*' \
  --filter '!email/import*' \
  --filter '!email/parse*' \
  --filter '!mailbox/set*' \
  --filter '!binary/upload*' \
  --filter '!binary/download*' \
  --filter '!binary/blob-copy*' \
  --output "$TEST_TEMP/jmap-report.json"

# Check for unexpected failures
python3 - <<'PYTHON'
import json
import sys

with open("$TEST_TEMP/jmap-report.json") as f:
    report = json.load(f)

# Expected failures - tests that we know fail due to missing features
# These are tests that require capabilities we don't implement yet
expected_failures = {
    # Submission tests (capability not implemented)
    "submission/get": "capability not implemented",
    "submission/changes": "capability not implemented",
    "submission/query": "capability not implemented",
    "submission/set": "capability not implemented",
    # Vacation tests (capability not implemented)
    "vacation/get": "capability not implemented",
    "vacation/set": "capability not implemented",
    "vacation/changes": "capability not implemented",
    # PushSubscription tests (not implemented, only EventSource)
    "push/push-subscription/get": "capability not implemented",
    "push/push-subscription/set": "capability not implemented",
    "push/push-subscription/changes": "capability not implemented",
    # Identity tests (capability not implemented)
    "identity/get": "capability not implemented",
    "identity/changes": "capability not implemented",
    "identity/set": "capability not implemented",
    # Email/set create/update/destroy (not implemented yet)
    "email/set/create": "not implemented",
    "email/set/update": "not implemented",
    "email/set/destroy": "not implemented",
    # Email/copy (not implemented)
    "email/copy": "not implemented",
    # Email/import (not implemented)
    "email/import": "not implemented",
    # Email/parse (not implemented)
    "email/parse": "not implemented",
    # Mailbox/set (not implemented)
    "mailbox/set/create": "not implemented",
    "mailbox/set/update": "not implemented",
    "mailbox/set/destroy": "not implemented",
    # Binary upload/download (not implemented)
    "binary/upload": "not implemented",
    "binary/download": "not implemented",
    "binary/blob-copy": "not implemented",
}

unexpected_failures = []
unexpected_passes = []

for result in report["results"]:
    test_name = result["name"]
    status = result["status"]

    # Check if this is an expected failure
    expected = False
    for exp_name in expected_failures:
        if test_name.startswith(exp_name):
            expected = True
            if status == "passed":
                unexpected_passes.append(f"{test_name}: expected to fail but passed")
            break

    if not expected and status == "failed":
        unexpected_failures.append(f"{test_name}: {result.get('error', 'unknown error')}")

if unexpected_failures:
    print("UNEXPECTED FAILURES:")
    for f in unexpected_failures:
        print(f"  {f}")
    sys.exit(1)

if unexpected_passes:
    print("UNEXPECTED PASSES (expected failures that now pass):")
    for p in unexpected_passes:
        print(f"  {p}")
    sys.exit(1)

print(f"JMAP test suite passed: {report['summary']['passed']} passed, {report['summary']['failed']} failed (expected)")
PYTHON

echo "jmap-test-suite completed successfully"