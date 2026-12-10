#!/usr/bin/env bash
# Runs the pinned jmap-test-suite against the self-hosted Docker Compose stack.
set -euo pipefail

cd "$(dirname "$0")/../.."
repo_root=$(pwd)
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
export HAKU_SENDING_DIRECTORY=./deploy/docker/sending
HAKU_SEED_MAIL_PASSWORD=$(openssl rand -hex 32)
export HAKU_EDGE_HOSTNAME=mx.example.test
export HAKU_SEED_INSTANCE_ID=ddd38c02-be36-4a2e-a537-b104ddebeea0
export HAKU_SEED_MAIL_ADDRESS=seed-mail@example.test
export HAKU_SMTP_PORT=${HAKU_SMTP_PORT:-2525}
export HAKU_SUBMISSION_PORT=${HAKU_SUBMISSION_PORT:-2587}
export HAKU_SUBMISSIONS_PORT=${HAKU_SUBMISSIONS_PORT:-2465}
export HAKU_IMAP_PORT=${HAKU_IMAP_PORT:-1143}
export HAKU_IMAPS_PORT=${HAKU_IMAPS_PORT:-1993}
export HAKU_JMAP_PORT=${HAKU_JMAP_PORT:-8080}
export HAKU_EDGE_JMAP_ORIGIN=https://127.0.0.1:$HAKU_JMAP_PORT

HAKU_TLS_DIRECTORY=$(mktemp -d)
WORK_DIR=$(mktemp -d)
export HAKU_TLS_DIRECTORY
cleanup() {
  cd "$repo_root"
  docker compose logs --no-color >&2 || true
  docker compose down --volumes || true
  rm -rf "$HAKU_TLS_DIRECTORY" "$WORK_DIR"
}
trap cleanup EXIT

openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -pkeyopt ec_param_enc:named_curve -nodes -days 1 \
  -subj /CN=mx.example.test -addext subjectAltName=DNS:mx.example.test,IP:127.0.0.1 \
  -keyout "$HAKU_TLS_DIRECTORY/key.pem" \
  -out "$HAKU_TLS_DIRECTORY/chain.pem"
# The test key is ephemeral and Edge runs as a non-root container user.
chmod 755 "$HAKU_TLS_DIRECTORY"
chmod 644 "$HAKU_TLS_DIRECTORY/key.pem"
export SSL_CERT_FILE="$HAKU_TLS_DIRECTORY/chain.pem"
export NODE_EXTRA_CA_CERTS="$HAKU_TLS_DIRECTORY/chain.pem"

docker compose up --build --detach

# The seed runs once Compute is up; poll its container state rather than using
# `docker compose wait`, which errors on Compose v5 if seed has already exited.
seed=$(docker compose ps --all --quiet seed)
for _ in $(seq 1 60); do
  state=$(docker inspect --format '{{.State.Status}} {{.State.ExitCode}}' "$seed")
  if [ "$state" = "exited 0" ]; then
    break
  fi
  sleep 0.5
done
test "$(docker inspect --format '{{.State.Status}} {{.State.ExitCode}}' "$seed")" = "exited 0"

# Wait for Edge's JMAP listener before connecting.
python3 - <<'PYTHON'
import os
import ssl
import time
import urllib.error
import urllib.request

url = os.environ["HAKU_EDGE_JMAP_ORIGIN"] + "/.well-known/jmap"
context = ssl.create_default_context(cafile=os.environ["SSL_CERT_FILE"])
for _ in range(40):
    try:
        urllib.request.urlopen(url, timeout=2, context=context).close()
        break
    except urllib.error.HTTPError:
        break
    except OSError:
        time.sleep(0.5)
else:
    raise SystemExit("Edge JMAP listener did not accept connections")
PYTHON

cat >"$WORK_DIR/jmap-config.json" <<JSON
{
  "sessionUrl": "$HAKU_EDGE_JMAP_ORIGIN/.well-known/jmap",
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

# Fetch and build jmap-test-suite at the pinned commit (unlicensed, not vendored).
JMAP_TEST_SUITE_COMMIT=0f2c117dc5f3621bfa50cb0b8b4d4ac87a4154be
JMAP_TEST_SUITE_DIR="$WORK_DIR/jmap-test-suite"
git init --quiet "$JMAP_TEST_SUITE_DIR"
git -C "$JMAP_TEST_SUITE_DIR" remote add origin https://github.com/jmapio/jmap-test-suite
git -C "$JMAP_TEST_SUITE_DIR" fetch --quiet --depth 1 origin "$JMAP_TEST_SUITE_COMMIT"
git -C "$JMAP_TEST_SUITE_DIR" checkout --quiet FETCH_HEAD
cd "$JMAP_TEST_SUITE_DIR"
npm install --quiet
npm run build --quiet

# Exit code 1 means required tests failed (checked below); 2 is a fatal error.
# --unhandled-rejections=warn prevents eventsource-receives-state-change from
# aborting Node when Email/set create fails and leaves streamPromise unawaited.
set +e
node --unhandled-rejections=warn dist/cli.js \
  --config "$WORK_DIR/jmap-config.json" \
  --force \
  --output "$WORK_DIR/jmap-report.json"
suite_status=$?
set -e
if [ "$suite_status" -ne 0 ] && [ "$suite_status" -ne 1 ]; then
  echo "jmap-test-suite exited with fatal status $suite_status" >&2
  exit "$suite_status"
fi

python3 "$repo_root/deploy/docker/check-jmap-report.py" \
  "$WORK_DIR/jmap-report.json" \
  "$repo_root/deploy/docker/jmap-expected-failures.json"

echo "jmap-test-suite completed successfully"
