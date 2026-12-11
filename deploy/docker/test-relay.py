"""Exercise Worker and the opt-in Relay against the Compose SMTP receiver."""

import base64
import json
import os
from pathlib import Path
import re
import smtplib
import ssl
import subprocess
import sys
import time

FIXTURES = Path(os.environ["HAKU_SMTP_FIXTURES"])
INSTANCE = os.environ["HAKU_SEED_INSTANCE_ID"]
ADDRESS = os.environ["HAKU_SEED_MAIL_ADDRESS"]
COMPOSE = ["docker", "compose"]
PSQL = COMPOSE + [
    "exec", "-T", "postgres", "psql", "-U", "haku", "-d", "haku", "-XAtq",
    "-v", "ON_ERROR_STOP=1",
]
TEST = COMPOSE + [
    "run", "--rm", "-T", "--no-deps", "seed", "bun", "src/sending.ts", "test",
    "--domain", "example.test", "--from", ADDRESS, "--connection", "relay", "--to",
]


def query(sql):
    return subprocess.check_output(PSQL + ["-c", sql], text=True, timeout=10).strip()


def until(check, description, timeout=20):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if result := check():
            return result
        time.sleep(0.1)
    raise AssertionError(f"Timed out waiting for {description}")


def script(**options):
    (FIXTURES / "relay.json").write_text(json.dumps(options), encoding="utf-8")


def gate_waiting(name):
    until((FIXTURES / f"{name}.waiting").exists, f"SMTP at {name}")


def open_gate(name):
    (FIXTURES / f"{name}.open").touch()


def test_job():
    return query("""
        SELECT j.job_id || ' ' || j.message_object
        FROM jobs j JOIN test_send_results t USING (test_id)
        WHERE t.connection_name = 'relay' AND j.completed_at IS NULL
    """).split()


def prepared(key, test=False):
    assert re.fullmatch(r"[a-f\d]{64}", key), key
    base = "/data/messages/" + ("test-sends/" if test else "")
    volume = f"{os.environ['COMPOSE_PROJECT_NAME']}_compute-data"
    return subprocess.check_output(
        ["docker", "run", "--rm", "--volume", f"{volume}:/data:ro", "python:3.13-slim",
         "cat", f"{base}{INSTANCE}/{key}"],
        timeout=15,
    )


def submit(subject, *recipients, expected=250):
    context = ssl.create_default_context(cafile=os.environ["SSL_CERT_FILE"])
    port = int(os.environ["HAKU_SUBMISSIONS_PORT"])
    with smtplib.SMTP_SSL("127.0.0.1", port, context=context, timeout=10) as smtp:
        smtp.login(ADDRESS, os.environ["HAKU_SEED_MAIL_PASSWORD"])
        assert smtp.mail(ADDRESS)[0] == 250
        for address in recipients:
            assert smtp.rcpt(address)[0] == 250, address
        message = (
            f"From: <{ADDRESS}>\r\nSubject: {subject}\r\n"
            "Bcc: <blind@relay.test>\r\n\r\n.Synthetic relay delivery.\r\n"
        ).encode("ascii")
        code, reply = smtp.data(message)
        assert code == expected, (code, reply)
        if expected != 250:
            return reply
        match = re.fullmatch(rb"2\.0\.0 OK queued as ([a-f0-9-]{36})", reply)
        assert match, reply
        return match[1].decode()


def wait_outcomes(job, *outcomes):
    progress = "jsonb_path_query_array(recipients, '$.progress[*].outcome')"
    until(
        lambda: query(f"SELECT {progress} FROM jobs WHERE job_id = '{job}'"
                      " AND completed_at IS NOT NULL") == json.dumps(list(outcomes)),
        f"{job} outcomes {outcomes}",
    )


def activate():
    script(final_gate="test-final")
    with subprocess.Popen(TEST + ["activation@relay.test"], stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True) as test:
        gate_waiting("test-final")
        job, key = test_job()
        assert query(f"SELECT possible_handoff->'recipients' FROM jobs WHERE job_id = '{job}'") == "[0]"
        captured = (FIXTURES / "relay.eml").read_bytes()
        assert captured == prepared(key, test=True)
        assert captured.startswith(b"DKIM-Signature: ")
        open_gate("test-final")
        output, _ = test.communicate(timeout=20)
        assert test.returncode == 0 and '"state":"passed"' in output and '"activated":true' in output, output
    assert query("SELECT connection_kind FROM sending_activations WHERE domain = 'example.test'") == "haku_relay"
    print("Test Send activated the Relay and delivered its exact signed bytes", flush=True)


def check_saturation():
    script(final_gate="submission-final")
    first = submit("Relay exact bytes", "first@relay.test")
    gate_waiting("submission-final")
    key = query(f"SELECT message_object FROM jobs WHERE job_id = '{first}' AND haku_dkim_signed")
    captured = (FIXTURES / "relay.eml").read_bytes()
    assert captured == prepared(key)
    assert captured.startswith(b"DKIM-Signature: ") and b"\r\nBcc:" not in captured
    assert captured.endswith(b"\r\n.Synthetic relay delivery.\r\n")
    (FIXTURES / "relay-signed.eml").write_bytes(captured)

    other = submit("Relay capacity", "saturated@relay.test")
    until(
        lambda: query(f"""
            SELECT possible_handoff IS NULL AND (recipients->'progress'->0->>'delivery_uncertain')::bool IS NOT TRUE
            FROM jobs WHERE job_id = '{other}'
              AND recipients->'progress'->0->>'outcome' = 'relay_saturated'
        """) == "t",
        "saturation without a handoff or uncertainty",
    )
    open_gate("submission-final")
    wait_outcomes(first, "accepted_by_remote")
    wait_outcomes(other, "accepted_by_remote")
    print("Relay saturation deferred the Job without uncertainty", flush=True)


def attempts(subject):
    records = []
    for path in sorted(FIXTURES.glob("attempt-*.json")):
        record = json.loads(path.read_text())
        record["message"] = base64.b64decode(record["message"])
        if f"\r\nSubject: {subject}\r\n".encode() in record["message"]:
            records.append(record)
    assert len({record["message"] for record in records}) == 1, subject
    assert records[0]["message"].startswith(b"DKIM-Signature: ")
    return [(record["offered"], record["accepted"]) for record in records]


def check_retries():
    script(
        recipient_sequences={
            "later@relay.test": ["451 4.2.1 Try again later"],
            "gone@relay.test": ["250 2.1.5 Accepted", "550 5.1.1 No such user"],
        },
        recipient_replies={"bad@relay.test": "550 5.1.1 No such user"},
        drop_after_data_once=["lost@relay.test"],
    )
    ok, later, bad, other = ("ok@relay.test", "later@relay.test", "bad@relay.test", "other@second.relay.test")
    partial = submit("Relay partial acceptance", ok, other, later, bad)
    wait_outcomes(partial, "accepted_by_remote", "accepted_by_remote", "accepted_by_remote", "confirmed_failed")
    assert attempts("Relay partial acceptance") == [
        ([ok, later, bad], [ok]), ([other], [other]), ([later], [later])
    ]

    lost, gone = "lost@relay.test", "gone@relay.test"
    job = submit("Relay lost reply", lost, gone)
    wait_outcomes(job, "accepted_by_remote", "unconfirmed")
    assert attempts("Relay lost reply") == [([lost, gone], [lost, gone]), ([lost, gone], [lost])]
    logs = subprocess.check_output(COMPOSE + ["logs", "--no-color", "relay"], text=True, timeout=10)
    event = next(line for line in logs.splitlines() if job in line and '"outcome":"unconfirmed"' in line)
    assert '"destination_domain":"relay.test"' in event, event
    assert '"instance_id"' not in event and '"mail_account_id"' not in event, event
    print("Relay delivered by destination and retried temporary and unconfirmed recipients", flush=True)


def cancel_upload():
    script(data_gate="before-upload", observe_upload="cut-off")
    (FIXTURES / "relay.eml").unlink()
    with subprocess.Popen(TEST + ["cancelled@relay.test"], stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True) as test:
        gate_waiting("before-upload")
        job, _ = test_job()
        with subprocess.Popen(PSQL, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              text=True, bufsize=1) as locker:
            try:
                # The Worker can upload the prefix while its handoff write waits on the Job.
                locker.stdin.write(f"BEGIN; SELECT job_id FROM jobs WHERE job_id = '{job}' FOR UPDATE;\n")
                locker.stdin.flush()
                assert locker.stdout.readline().strip() == job
                open_gate("before-upload")
                until((FIXTURES / "cut-off.started").exists, "SMTP to receive the upload prefix")
                assert query(f"SELECT possible_handoff IS NULL FROM jobs WHERE job_id = '{job}'") == "t"
                locker.stdin.write(
                    f"UPDATE jobs SET claim_expires_at = clock_timestamp() WHERE job_id = '{job}'; COMMIT;\n"
                )
            finally:
                locker.stdin.close()
            assert locker.wait(timeout=10) == 0
        until((FIXTURES / "cut-off.incomplete").exists, "SMTP to see the cancelled upload")
        assert not (FIXTURES / "relay.eml").exists(), "SMTP received a DATA terminator"
        output, _ = test.communicate(timeout=20)
        assert test.returncode != 0 and '"state":"interrupted"' in output, output
        assert '"deliveryUncertain":false' in output, output
    print("Expired claim cut off the Relay upload before the SMTP terminator", flush=True)
    script()


if sys.argv[1:] == ["test-no-selector"]:
    test = subprocess.run(TEST + ["no-selector@relay.test"], capture_output=True, text=True, timeout=20)
    output = test.stdout + test.stderr
    assert test.returncode != 0 and "dkim_no_active_selector" in output, output
elif sys.argv[1:] == ["submission-no-selector"]:
    reply = submit("Relay without a selector", "no-selector@relay.test", expected=451)
    assert b"dkim_no_active_selector" in reply, reply
elif len(sys.argv) == 3 and sys.argv[1] == "deliver":
    activate()
    check_saturation()
    check_retries()
    cancel_upload()
    subprocess.run(
        COMPOSE + ["exec", "-T", "-e", "HAKU_RELAY_SECRET", "-e", "HAKU_MAX_MESSAGE_SIZE",
                   "smtp-receiver", "python", "/test-relay-limits.py"],
        check=True,
    )
    subprocess.run(
        ["cargo", "test", "--locked", "-p", "haku-auth", "--test", "dkim_smtp", "--", "--ignored"],
        env={**os.environ, "HAKU_DKIM_TEST_MESSAGE": str(FIXTURES / "relay-signed.eml"),
             "HAKU_DKIM_TEST_DNS_ADDRESS": sys.argv[2], "HAKU_DKIM_TEST_SUBMISSION": "1"},
        check=True,
    )
else:
    raise SystemExit("Expected a Relay test phase")
