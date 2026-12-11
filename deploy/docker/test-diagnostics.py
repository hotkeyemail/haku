"""Exercise correlated, redacted sending diagnostics through Compose."""
import json
import os
from pathlib import Path
import smtplib
import ssl
import subprocess
import sys
import time

FIXTURES = Path(os.environ["HAKU_SMTP_FIXTURES"])
SENTINELS = ["sentinel-body-164", "sentinel-subject-164", "sentinel-rcpt-164",
             "sentinel-lost-164", (FIXTURES / "password").read_text().strip(),
             *[os.environ[name] for name in (
                 "HAKU_SEED_MAIL_PASSWORD", "HAKU_POSTGRES_PASSWORD", "HAKU_WORKER_SECRET",
                 "HAKU_RELAY_SECRET", "HAKU_EDGE_SECRET", "HAKU_CONTROL_PLANE_SECRET",
                 "HAKU_DKIM_KEY_ENCRYPTION_KEY", "HAKU_COMPUTE_REGISTRY_PASSWORD",
                 "HAKU_WORKER_REGISTRY_PASSWORD")]]


def clean(output):
    for value in SENTINELS:
        assert value not in output, "A sentinel or secret appeared in diagnostic output"


def compose(*args):
    result = subprocess.run(["docker", "compose", *args], capture_output=True, text=True, check=True)
    clean(result.stdout + result.stderr)
    return result.stdout


if sys.argv[1:] == ["logs"]:
    compose("logs", "--no-color")
    sys.exit(0)

assert not sys.argv[1:]
rejected = "sentinel-rcpt-164@recipient.test"
lost = "sentinel-lost-164@recipient.test"
(FIXTURES / "starttls.json").write_text(json.dumps({
    "recipient_replies": {rejected: f"550 5.1.1 <{rejected}>", lost: "550 5.1.1 unavailable"},
    "recipient_sequences": {lost: ["250 2.1.5 accepted"]},
    "drop_after_data_once": [lost],
}))
address = os.environ["HAKU_SEED_MAIL_ADDRESS"]
message = f"From: <{address}>\r\nSubject: sentinel-subject-164\r\n\r\nsentinel-body-164\r\n"
submissions = []
with smtplib.SMTP_SSL("127.0.0.1", int(os.environ["HAKU_SUBMISSIONS_PORT"]),
                      context=ssl.create_default_context(cafile=os.environ["SSL_CERT_FILE"]), timeout=10) as smtp:
    smtp.login(address, os.environ["HAKU_SEED_MAIL_PASSWORD"])
    for recipient in (rejected, lost):
        assert smtp.mail(address)[0] == 250
        assert smtp.rcpt(recipient)[0] == 250
        code, reply = smtp.data(message)
        assert code == 250
        submissions.append(reply.decode().split()[-1])


def cli(*args):
    return compose("run", "--rm", "-T", "--no-deps", "seed", "bun", "src/sending.ts", *args)


results = []
for submission in submissions:
    for _ in range(60):
        result = json.loads(cli("inspect", submission))
        if result["completed_at"]:
            break
        time.sleep(1)
    else:
        raise AssertionError("Diagnostic Job did not complete")
    assert result["submission_id"] == submission and result["job_id"]
    assert result["queue_age_ms"] >= 0 and "next_retry_at" in result
    assert json.loads(cli("inspect", result["job_id"]))["submission_id"] == submission
    results.append(result)

first, second = (item["outcomes"][0] for item in results)
assert first["outcome"] == "confirmed_failed" and first["delivery_uncertain"] is False
assert first["destination_domain"] == "recipient.test" and "[redacted]@recipient.test" in first["smtp_reply_summary"]
assert second["outcome"] == "unconfirmed" and second["delivery_uncertain"] is True
assert second["destination_domain"] == "recipient.test"
status = cli("status")
assert '"instance_id"' in status and '"next_retry_at"' in status
queue = cli("queue")
for result in results:
    assert result["submission_id"] in queue and result["job_id"] in queue
logs = compose("logs", "--no-color")
for result in results:
    assert any(result["submission_id"] in line and result["job_id"] in line for line in logs.splitlines())
assert '"queue_age_ms"' in logs and '"next_retry_at"' in logs
(FIXTURES / "starttls.json").unlink()
print("Compose diagnostics correlate Jobs and redact synthetic secrets")
