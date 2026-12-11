#!/usr/bin/env bash
# Sourced by test.sh once the seed and scripted receiver are ready.
# Each [[ ]] check returns explicitly: bash 3.2, as on macOS, ignores its failure under `set -e`.
sending_test() {
  docker compose run --rm --no-deps -T seed bun src/sending.ts test \
    --domain example.test --from "$HAKU_SEED_MAIL_ADDRESS" --to "$1" --connection "$2"
}

refused_test() {
  local script=$1 stage=$2 connection=${3:-implicit}
  printf '%s\n' "$script" > "$HAKU_SMTP_FIXTURES/implicit.json"
  local output
  if output=$(sending_test external-recipient@example.net "$connection" 2>&1); then
    echo "Expected Test Send to fail at $stage" >&2
    return 1
  fi
  if [[ "$output" != *"\"stage\":\"$stage\""* ]]; then
    printf 'Missing %s diagnostic: %s\n' "$stage" "$output" >&2
    return 1
  fi
  printf '%s\n' "$output"
}

# `sending test` reports a bad setting without touching the Platform Registry, here unreachable.
check_sending_settings() {
  local setting outcome
  for setting in HAKU_COMPUTE_URL HAKU_CONTROL_PLANE_SECRET HAKU_SENDING_STALE_SECONDS; do
    if outcome=$(docker compose run --rm --no-deps -T \
      -e HAKU_REGISTRY_URL=postgres://nobody@127.0.0.1:1/none -e "$setting=invalid" \
      seed bun src/sending.ts test --domain example.test --from "$HAKU_SEED_MAIL_ADDRESS" \
      --to external-recipient@example.net 2>&1); then
      echo "A Test Send ran with an invalid $setting" >&2
      return 1
    fi
    if [[ "$outcome" != *"$setting"* ]]; then
      printf 'Missing %s diagnostic: %s\n' "$setting" "$outcome" >&2
      return 1
    fi
  done
}

check_sending() {
  local recipient=external-recipient@example.net
  local outcome
  check_sending_settings
  if outcome=$(sending_test "$recipient" missing 2>&1); then
    echo "An unknown Sending Connection was accepted" >&2
    return 1
  fi
  [[ "$outcome" == *"Unknown Sending Connection"* ]] || return 1

  registry_query "UPDATE sending_catalog SET refreshed_at = clock_timestamp() - interval '1 hour'"
  if ! outcome=$(sending_test "$recipient" implicit 2>&1); then
    printf '%s\n' "$outcome" >&2
    return 1
  fi
  [[ "$outcome" == *"Sending Connection catalog is stale"* ]] || return 1
  [[ "$outcome" == *'"username":"[redacted]"'* && "$outcome" != *"fixture@example.net"* ]] || return 1
  sending_status | grep 'active: implicit.*last test: passed' >/dev/null
  sending_test "$recipient" starttls
  sending_status | grep 'active: starttls.*last test: passed' >/dev/null
  python3 - <<'PYTHON'
import os
from email import policy
from email.parser import BytesParser
from pathlib import Path

root = Path(os.environ["HAKU_SMTP_FIXTURES"])
for mode in ("implicit", "starttls"):
    data = (root / f"{mode}.eml").read_bytes()
    headers, body = data.split(b"\r\n\r\n", 1)
    assert b"\n" not in headers.replace(b"\r\n", b"")
    assert body == b"This is a Haku Test Send.\r\n.No reply is needed.\r\n"
    message = BytesParser(policy=policy.default).parsebytes(data)
    assert message["From"].addresses[0].addr_spec == os.environ["HAKU_SEED_MAIL_ADDRESS"]
    assert message["To"].addresses[0].addr_spec == "external-recipient@example.net"
    assert message["DKIM-Signature"] is None
PYTHON

  outcome=$(refused_test '{"reject_auth": true}' auth)
  [[ "$outcome" == *'"code":535'* && "$outcome" == *'"enhancedStatus":"5.7.8"'* &&
     "$outcome" == *'"summary":null'* ]] || return 1
  outcome=$(refused_test '{"size": 1}' mail)
  [[ "$outcome" == *'"reason":"size_limit"'* && "$outcome" == *'1 octet'* ]] || return 1
  outcome=$(refused_test '{"recipient_replies": {"external-recipient@example.net": "550 5.1.1 rejected"}}' rcpt)
  [[ "$outcome" == *'"code":550'* && "$outcome" == *'"enhancedStatus":"5.1.1"'* ]] || return 1
  outcome=$(refused_test '{}' tls bad-certificate-name)
  [[ "$outcome" == *'"reason":"certificate_name_mismatch"'* ]] || return 1

  outcome=$(refused_test "{\"final_reply\": \"550 5.7.1 denied for $recipient\"}" final_reply)
  [[ "$outcome" == *'"code":550'* &&
     "$outcome" == *'"enhancedStatus":"5.7.1"'* && "$outcome" == *'[redacted]@example.net'* ]] || return 1
  [[ "$outcome" != *"$recipient"* ]] || return 1
  sending_status | grep 'active: starttls.*last test: failed' >/dev/null

  check_redacted_credentials

  outcome=$(refused_test '{"drop_after_data": true}' final_reply)
  [[ "$outcome" == *'"deliveryUncertain":true'* ]] || return 1
  sending_status | grep 'active: starttls.*last test: failed' >/dev/null
}

# No output repeats the configured username or password, whatever form the username takes.
check_redacted_credentials() {
  local password outcome connection
  password=$(<"$HAKU_SMTP_FIXTURES/password")
  outcome=$(refused_test "{\"final_reply\": \"550 5.7.1 fixture@example.net $password denied\"}" final_reply)
  [[ "$outcome" == *'"summary":"[redacted] [redacted] denied"'* &&
     "$outcome" != *"fixture@example.net"* && "$outcome" != *"$password"* ]] || return 1
  for connection in literal-username quoted-username; do
    outcome=$(refused_test '{}' auth "$connection")
    [[ "$outcome" == *'"username":"[redacted]"'* && "$outcome" != *secret* &&
       "$outcome" != *"$password"* ]] || return 1
  done
}

# Worker verifies each activation when it starts, so a restart with another secret file reports it.
wait_for_status() {
  local expected=$1
  for _ in {1..30}; do
    if sending_status | grep "$expected" >/dev/null; then
      return 0
    fi
    sleep 1
  done
  printf 'Sending status never matched %s\n' "$expected" >&2
  return 1
}

check_secret_rotation() {
  local recipient=external-recipient@example.net
  local secret="$HAKU_SENDING_DIRECTORY/rotating-password"
  sending_test "$recipient" rotating
  sending_status | grep 'active: rotating.*readiness: ready' >/dev/null || return 1

  printf 'rotated-%s\n' "$(openssl rand -hex 16)" > "$secret"
  docker compose restart worker
  wait_for_status 'active: rotating.*readiness: not_ready (secret_mismatch)' || return 1

  cp "$HAKU_SENDING_DIRECTORY/password" "$secret"
  docker compose restart worker
  wait_for_status 'active: rotating.*readiness: ready' || return 1
}

registry_query() {
  docker compose exec -T postgres psql --username=haku --dbname=haku \
    --no-psqlrc --tuples-only --no-align --set=ON_ERROR_STOP=1 --command="$1"
}

check_interrupted_test() {
  local recipient=external-recipient@example.net
  local output="$HAKU_SMTP_FIXTURES/interrupted.log"
  local test_id competing test_pid
  echo '{"final_stall_seconds": 90}' > "$HAKU_SMTP_FIXTURES/implicit.json"
  sending_test "$recipient" implicit > "$output" 2>&1 &
  test_pid=$!

  for _ in {1..30}; do
    test_id=$(registry_query "SELECT test_id FROM jobs
      WHERE completed_at IS NULL AND possible_handoff IS NOT NULL")
    if [[ -n "$test_id" ]]; then
      break
    fi
    sleep 1
  done
  [[ "$test_id" =~ ^[0-9a-f-]{36}$ ]] || return 1
  if competing=$(sending_test "$recipient" starttls 2>&1); then
    echo "A concurrent Test Send was accepted for the same Domain" >&2
    return 1
  fi
  [[ "$competing" == *"$test_id is already running"* ]] || return 1

  docker compose kill worker
  registry_query "UPDATE jobs SET claim_expires_at = clock_timestamp() WHERE test_id = '$test_id'"
  docker compose up --detach worker
  if wait "$test_pid"; then
    echo "An interrupted Test Send was accepted" >&2
    return 1
  fi
  grep -q '"state":"interrupted".*"deliveryUncertain":true' "$output"
  sending_status | grep "active: starttls.*last test: interrupted $test_id" >/dev/null

  for _ in {1..10}; do
    if [[ "$(registry_query 'SELECT count(*) FROM jobs WHERE message_object IS NOT NULL')" == 0 ]]; then
      return 0
    fi
    sleep 1
  done
  echo "Completed Test Send objects were not released" >&2
  return 1
}

# Waits for a completed Job whose recipients, in envelope order, ended with the given outcomes.
wait_for_outcomes() {
  local job_id=$1 expected=$2 outcomes
  for _ in {1..60}; do
    outcomes=$(registry_query "SELECT jsonb_path_query_array(recipients, '\$.progress[*].outcome')
      FROM jobs WHERE job_id = '$job_id' AND completed_at IS NOT NULL")
    if [[ -n "$outcomes" ]]; then
      break
    fi
    sleep 1
  done
  [[ "$outcomes" == "$expected" ]] || {
    printf 'Job %s ended %s, not %s\n' "$job_id" "${outcomes:-unfinished}" "$expected" >&2
    return 1
  }
}

# Partial RCPT TO acceptance, a temporary failure and a lost final reply, each followed by a retry
# that carries only the recipients still without a final outcome.
check_retries() {
  local queued retried lost
  # The secret rotation phase left the STARTTLS endpoint active.
  cat > "$HAKU_SMTP_FIXTURES/starttls.json" <<'EOF'
{
  "recipient_sequences": {
    "later@retry.test": ["451 4.2.1 Try again later"],
    "bad@retry.test": ["550 5.1.1 No such user"],
    "gone@retry.test": ["250 2.1.5 Recipient accepted", "550 5.1.1 No such user"]
  },
  "drop_after_data_once": ["lost@retry.test"]
}
EOF
  queued=$(python3 deploy/docker/test-submission.py retries) || return 1
  read -r retried lost <<< "$queued"
  wait_for_outcomes "$retried" '["accepted_by_remote", "accepted_by_remote", "confirmed_failed"]' ||
    return 1
  # The recipient rejected after the lost reply may still have the first copy.
  wait_for_outcomes "$lost" '["accepted_by_remote", "unconfirmed"]' || return 1
  docker compose logs --no-color worker |
    grep -F '"outcome":"handoff_unconfirmed_retrying"' | grep -F "$lost" >/dev/null || return 1

  python3 - <<'PYTHON' || return 1
import base64
import json
import os
from pathlib import Path

records = [
    json.loads(path.read_text())
    for path in sorted(Path(os.environ["HAKU_SMTP_FIXTURES"]).glob("attempt-*.json"))
]


def attempts(subject):
    found = [
        record for record in records
        if f"Subject: {subject}\r\n".encode() in base64.b64decode(record["message"])
    ]
    assert len({record["message"] for record in found}) == 1, "a retry changed the prepared bytes"
    return [(record["offered"], record["accepted"]) for record in found]


assert attempts("Compose retry") == [
    (["ok@retry.test", "later@retry.test", "bad@retry.test"], ["ok@retry.test"]),
    (["later@retry.test"], ["later@retry.test"]),
], attempts("Compose retry")
assert attempts("Compose lost reply") == [
    (["lost@retry.test", "gone@retry.test"], ["lost@retry.test", "gone@retry.test"]),
    (["lost@retry.test", "gone@retry.test"], ["lost@retry.test"]),
], attempts("Compose lost reply")
PYTHON
  rm "$HAKU_SMTP_FIXTURES/starttls.json"
}

NOTICES=(bad@retry.test:confirmed_failed gone@retry.test:unconfirmed)

# While Compute is down, Worker keeps to the retry schedule and holds the Mail Account update. The
# sender gets the notice when Compute returns.
check_compute_outage() {
  local job_id pending= logged=
  cat > "$HAKU_SMTP_FIXTURES/starttls.json" <<'EOF_SCRIPT'
{
  "recipient_sequences": {
    "outage@retry.test": ["451 4.2.1 Later", "451 4.2.1 Later", "451 4.2.1 Later", "550 5.1.1 No"]
  }
}
EOF_SCRIPT
  job_id=$(python3 deploy/docker/test-submission.py outage) || return 1
  for _ in {1..40}; do
    [[ "$(registry_query "SELECT count(*) FROM jobs WHERE job_id = '$job_id'")" == 1 ]] && break
    sleep 0.25
  done
  docker compose kill compute || return 1
  wait_for_outcomes "$job_id" '["confirmed_failed"]' || return 1
  [[ "$(registry_query "SELECT pending_compute_updates <> '[]' FROM jobs
    WHERE job_id = '$job_id'")" == t ]] || return 1
  # An update sent just as Compute went down waits out the Worker's 30 second update timeout
  # before it is logged, so the failure can appear after the Job has ended.
  for _ in {1..45}; do
    docker compose logs --no-color worker | grep -F '"event":"job.compute_update_failed"' |
      grep -F "$job_id" >/dev/null && logged=1 && break
    sleep 1
  done
  [[ -n "$logged" ]] || return 1
  docker compose start compute || return 1
  for _ in {1..60}; do
    pending=$(registry_query "SELECT pending_compute_updates <> '[]' FROM jobs
      WHERE job_id = '$job_id'")
    [[ "$pending" == f ]] && break
    sleep 1
  done
  [[ "$pending" == f ]] || return 1
  python3 deploy/docker/test-notices.py "${NOTICES[@]}" outage@retry.test:confirmed_failed ||
    return 1
  rm "$HAKU_SMTP_FIXTURES/starttls.json"
}
